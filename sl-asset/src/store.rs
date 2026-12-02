//! The asset store: a weak-reference cache that fetches and keeps generic
//! assets, never fetching one twice while it is still referenced.
//!
//! A generic asset (sound, animation, landmark, notecard, gesture, body part,
//! clothing, …) is opaque and fetched whole over the `ViewerAsset` capability —
//! there is no progressive codestream and no level of detail, so the store's job
//! is caching and de-duplication, not decoding. It hands out `Arc<AssetEntry>`
//! and keeps only `Weak` references, so an asset is collectible once the last
//! external `Arc` drops. Concurrent requests for the same asset share one
//! fetch (single-flight) and one shared entry; an on-disk cache serves repeats
//! across runs.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use bytes::Bytes;
use sl_asset_sched::{Priority, PriorityGate, StoreStats, WeakRegistry, now_unix};
use sl_proto::{AssetKey, AssetType};

use crate::disk::{AssetDiskCache, CacheLimits};
use crate::entry::AssetEntry;
use crate::fetcher::{AssetRef, BlobFetcher, FetchError};
use crate::progress::AssetProgress;
use crate::static_assets::StaticAssetLibrary;

/// Maximum number of assets fetching at once; the rest queue behind the gate.
const DEFAULT_INFLIGHT: usize = 16;

/// The admission priority the store fetches at. Generic assets have no
/// level-of-detail urgency to differentiate, so every fetch competes equally.
const FETCH_PRIORITY: Priority = Priority::new(1);

/// A failure to obtain a generic asset.
#[derive(Debug, thiserror::Error)]
pub enum AssetError {
    /// The asset could not be fetched.
    #[error(transparent)]
    Fetch(#[from] FetchError),
}

/// The shared inner state of an [`AssetStore`].
#[derive(Debug)]
struct StoreInner {
    /// Live assets, held only weakly so pointer counts drive collection.
    entries: WeakRegistry<AssetRef, AssetEntry>,
    /// The frontend-supplied network fetcher.
    fetcher: Arc<dyn BlobFetcher>,
    /// The optional on-disk cache (our own dedicated directory).
    disk: Option<AssetDiskCache>,
    /// The viewer-shipped assets consulted ahead of the cache and the network,
    /// snapshotted from the process-wide library at construction so a store's
    /// behaviour cannot change under it later.
    static_assets: Option<Arc<StaticAssetLibrary>>,
    /// The priority-ordered admission gate bounding in-flight fetches.
    gate: PriorityGate,
    /// Monotonic source of unique gate request ids.
    request_counter: AtomicU64,
    /// Cumulative disk-cache hits (assets served from disk).
    cache_hits: AtomicU64,
}

/// A cloneable handle to a generic-asset fetch/cache store.
///
/// The store hands out `Arc<AssetEntry>`; it keeps only `Weak` references, so an
/// asset is collectible once the last external `Arc` drops. Requests for an
/// asset already in memory or in flight share it — an asset is never fetched
/// twice while referenced.
#[expect(
    clippy::module_name_repetitions,
    reason = "re-exported at the crate root, where `AssetStore` reads clearly"
)]
#[derive(Clone, Debug)]
pub struct AssetStore(Arc<StoreInner>);

impl AssetStore {
    /// Builds a store over `fetcher`, optionally backed by an on-disk cache at
    /// `disk_dir`.
    ///
    /// # Errors
    ///
    /// Returns an error if `disk_dir` is given but its cache cannot be opened.
    pub fn new(
        fetcher: Arc<dyn BlobFetcher>,
        disk_dir: Option<std::path::PathBuf>,
        limits: CacheLimits,
    ) -> std::io::Result<Self> {
        Self::with_static_assets(fetcher, disk_dir, limits, crate::static_assets::installed())
    }

    /// Builds a store as [`new`](Self::new) does but over an explicit
    /// `static_assets` library rather than the process-wide one, so a caller
    /// that has its own — a test, or a tool serving a different library — does
    /// not have to install anything globally.
    ///
    /// # Errors
    ///
    /// Returns an error if `disk_dir` is given but its cache cannot be opened.
    pub fn with_static_assets(
        fetcher: Arc<dyn BlobFetcher>,
        disk_dir: Option<std::path::PathBuf>,
        limits: CacheLimits,
        static_assets: Option<Arc<StaticAssetLibrary>>,
    ) -> std::io::Result<Self> {
        let disk = match disk_dir {
            Some(dir) => Some(AssetDiskCache::open(dir, limits)?),
            None => None,
        };
        Ok(Self(Arc::new(StoreInner {
            entries: WeakRegistry::new(),
            fetcher,
            disk,
            static_assets,
            gate: PriorityGate::new(DEFAULT_INFLIGHT),
            request_counter: AtomicU64::new(0),
            cache_hits: AtomicU64::new(0),
        })))
    }

    /// Returns the live entry for `id` of class `asset_type` without fetching
    /// anything, or `None` if it is not currently in memory.
    #[must_use]
    pub fn peek(&self, id: AssetKey, asset_type: AssetType) -> Option<Arc<AssetEntry>> {
        self.0.entries.peek(&AssetRef::new(id, asset_type))
    }

    /// Whether the store's static library ships `id`, so a
    /// [`get`](Self::get) for it will be answered locally and needs no
    /// `ViewerAsset` capability.
    ///
    /// This is what lets a caller that would otherwise park a request until the
    /// region's capability arrives issue it straight away.
    #[must_use]
    pub fn holds_static(&self, id: AssetKey) -> bool {
        self.0
            .static_assets
            .as_ref()
            .is_some_and(|library| library.contains(id))
    }

    /// Drops dead weak references from the map. Cheap; call periodically.
    pub fn sweep(&self) {
        self.0.entries.sweep();
    }

    /// A point-in-time snapshot of the store's fetch pipeline: its live entries
    /// bucketed by progress, the in-memory byte footprint, and the cumulative
    /// cache-hit and garbage-collected counters. A generic asset has no decode
    /// step and no cancellation, so those buckets stay zero.
    #[must_use]
    pub fn stats(&self) -> StoreStats {
        let mut stats = StoreStats::default();
        self.0.entries.for_each_live(|entry| {
            stats.in_memory = stats.in_memory.saturating_add(1);
            let bucket = match entry.progress() {
                AssetProgress::Queued => &mut stats.queued,
                AssetProgress::ReadingDisk => &mut stats.reading_disk,
                AssetProgress::Downloading { .. } => &mut stats.downloading,
                AssetProgress::Ready(_len) => &mut stats.ready,
                AssetProgress::Failed => &mut stats.failed,
            };
            *bucket = bucket.saturating_add(1);
            let bytes = entry
                .data
                .load()
                .as_ref()
                .map_or(0, |data| as_u64(data.len()));
            stats.bytes = stats.bytes.saturating_add(bytes);
        });
        stats.cache_hits = self.0.cache_hits.load(Ordering::Relaxed);
        stats.collected = self.0.entries.collected();
        stats
    }

    /// A snapshot of the store's admission gate (capacity / in-flight / waiting).
    #[must_use]
    pub fn gate_stats(&self) -> sl_asset_sched::GateStats {
        self.0.gate.stats()
    }

    /// Fetches `id`'s asset of class `asset_type`, returning the shared entry
    /// (from memory, the on-disk cache, or a fresh `ViewerAsset` download). A
    /// second `get` for a still-referenced asset returns the same `Arc` without
    /// re-fetching.
    ///
    /// # Errors
    ///
    /// Returns [`AssetError::Fetch`] if the asset is missing (`404`) or the
    /// download fails.
    pub async fn get(
        &self,
        id: AssetKey,
        asset_type: AssetType,
    ) -> Result<Arc<AssetEntry>, AssetError> {
        let asset_ref = AssetRef::new(id, asset_type);
        let entry = self.resolve_entry(asset_ref);

        // Fast path: already fetched and held in memory.
        if entry.data.load().is_some() {
            return Ok(entry);
        }

        // Single-flight: the first getter fetches; the rest wait here and find
        // the bytes already present when they take the lock.
        let guard = entry.fetch_lock.lock().await;
        if entry.data.load().is_some() {
            drop(guard);
            return Ok(entry);
        }

        // Bound concurrent fetches behind the shared admission gate.
        let request_id = self.0.request_counter.fetch_add(1, Ordering::Relaxed);
        let permit = self.0.gate.acquire(request_id, FETCH_PRIORITY).await;

        let bytes = self.load_bytes(&entry, asset_ref).await;
        drop(permit);

        match bytes {
            Ok(bytes) => {
                let len = bytes.len();
                entry.data.store(Some(Arc::new(bytes)));
                entry.set_progress(AssetProgress::Ready(len));
                drop(guard);
                Ok(entry)
            }
            Err(error) => {
                entry.set_progress(AssetProgress::Failed);
                drop(guard);
                Err(error)
            }
        }
    }

    /// Loads the asset bytes for `asset_ref`: a viewer-shipped static asset if
    /// the library holds one, else the on-disk cache when it holds them,
    /// otherwise a whole-asset `ViewerAsset` download (which is written back to
    /// the cache on success).
    ///
    /// The static library comes first because its assets are the fixed-UUID
    /// ones a grid could only answer with the same bytes — reading one locally
    /// is what the reference viewer's seeded, never-purged cache amounts to.
    /// A static hit is a local read that avoided a download, so it counts
    /// towards [`StoreStats::cache_hits`], and it is not written to the disk
    /// cache: the bytes are already on disk, permanently.
    async fn load_bytes(
        &self,
        entry: &AssetEntry,
        asset_ref: AssetRef,
    ) -> Result<Bytes, AssetError> {
        if let Some(library) = self.0.static_assets.as_ref() {
            entry.set_progress(AssetProgress::ReadingDisk);
            if let Some(bytes) = library.read(asset_ref.id) {
                self.0.cache_hits.fetch_add(1, Ordering::Relaxed);
                return Ok(bytes);
            }
        }

        if let Some(disk) = self.0.disk.as_ref() {
            entry.set_progress(AssetProgress::ReadingDisk);
            if let Some(bytes) = disk.read(asset_ref.id.uuid()) {
                self.0.cache_hits.fetch_add(1, Ordering::Relaxed);
                return Ok(bytes);
            }
        }

        entry.set_progress(AssetProgress::Downloading { covered: 0 });
        // A generic asset is opaque and fetched whole: `0..usize::MAX` is the
        // fetcher's "entire asset" convention (it sends no `Range` header).
        let chunk = self.0.fetcher.fetch_range(asset_ref, 0, usize::MAX).await?;
        let bytes = chunk.bytes;

        if let Some(disk) = self.0.disk.as_ref()
            && let Err(error) = disk.write(asset_ref.id.uuid(), &bytes, now_unix())
        {
            tracing::debug!(%asset_ref, %error, "asset disk cache write failed");
        }
        Ok(bytes)
    }

    /// Returns the shared entry for `asset_ref`, creating (and weakly recording)
    /// a fresh one if none is currently live.
    fn resolve_entry(&self, asset_ref: AssetRef) -> Arc<AssetEntry> {
        self.0.entries.resolve(asset_ref, || {
            AssetEntry::new(asset_ref.id, asset_ref.asset_type)
        })
    }
}

/// A `usize` widened to `u64` for a stats counter, saturating on the (only
/// theoretically possible, on a >64-bit target) overflow.
fn as_u64(value: usize) -> u64 {
    u64::try_from(value).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::AssetStore;
    use crate::disk::CacheLimits;
    use crate::fetcher::{AssetRef, BlobFetcher};
    use bytes::Bytes;
    use pretty_assertions::assert_eq;
    use sl_asset_sched::{FetchChunk, FetchError};
    use sl_proto::{AssetKey, AssetType, Uuid};
    use std::pin::Pin;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::task::{Context, Poll, Waker};

    /// A fetcher that returns a fixed byte blob for any asset (a `200` whole
    /// response), for exercising the store without a network.
    #[derive(Debug)]
    struct BlobbyFetcher {
        /// The bytes returned for any fetch.
        blob: Bytes,
    }

    #[async_trait::async_trait]
    impl sl_asset_sched::AssetFetcher<AssetRef> for BlobbyFetcher {
        async fn fetch_range(
            &self,
            _id: AssetRef,
            _start: usize,
            _end: usize,
        ) -> Result<FetchChunk, FetchError> {
            Ok(FetchChunk {
                bytes: self.blob.clone(),
                whole: true,
                total: None,
            })
        }
    }

    /// A store over a fetcher serving `blob`, with no disk cache.
    fn store_with(blob: Bytes) -> AssetStore {
        let fetcher: Arc<dyn BlobFetcher> = Arc::new(BlobbyFetcher { blob });
        AssetStore::new(fetcher, None, CacheLimits::default())
            .unwrap_or_else(|_error| unreachable!("no disk cache cannot fail"))
    }

    /// A fetcher that refuses every fetch and records that it was asked, so a
    /// test can prove an asset never reached the network.
    #[derive(Debug, Default)]
    struct NeverFetcher {
        /// How many fetches were attempted.
        calls: AtomicU64,
    }

    #[async_trait::async_trait]
    impl sl_asset_sched::AssetFetcher<AssetRef> for NeverFetcher {
        async fn fetch_range(
            &self,
            _id: AssetRef,
            _start: usize,
            _end: usize,
        ) -> Result<FetchChunk, FetchError> {
            self.calls.fetch_add(1, Ordering::Relaxed);
            Err(FetchError::NotFound)
        }
    }

    /// An asset the static library holds is served from it, ahead of the
    /// network — which is what lets a viewer play a built-in animation against
    /// a grid whose library does not have it (and before any capability has
    /// arrived at all). An id the library does not hold still goes out to the
    /// fetcher.
    #[test]
    fn a_static_asset_is_served_without_a_fetch() -> Result<(), Box<dyn core::error::Error>> {
        let dir = std::env::temp_dir().join(format!("sl-asset-shipped-{}", std::process::id()));
        let _removed = fs_err::remove_dir_all(&dir);
        fs_err::create_dir_all(&dir)?;
        let shipped = AssetKey::from(Uuid::from_u128(0x5747));
        fs_err::write(
            dir.join(format!("{}.animatn", shipped.uuid())),
            b"a-built-in-motion",
        )?;
        let library = Arc::new(crate::StaticAssetLibrary::load([&dir]));

        let fetcher = Arc::new(NeverFetcher::default());
        let concrete = Arc::clone(&fetcher);
        let blob: Arc<dyn BlobFetcher> = concrete;
        let store =
            AssetStore::with_static_assets(blob, None, CacheLimits::default(), Some(library))?;
        pollster::block_on(async {
            let entry = store.get(shipped, AssetType::Animation).await?;
            assert_eq!(
                entry.data().as_deref(),
                Some(b"a-built-in-motion".as_slice())
            );
            assert_eq!(
                fetcher.calls.load(Ordering::Relaxed),
                0,
                "a shipped asset went to the network"
            );
            // The local read counts as a cache hit: a download was avoided.
            assert_eq!(store.stats().cache_hits, 1);

            // An id the library does not hold is fetched as before.
            let missing = AssetKey::from(Uuid::from_u128(0x404));
            if store.get(missing, AssetType::Animation).await.is_ok() {
                return Err("an id the library does not hold was served".into());
            }
            assert_eq!(fetcher.calls.load(Ordering::Relaxed), 1);
            Ok::<(), Box<dyn core::error::Error>>(())
        })?;
        let _removed = fs_err::remove_dir_all(&dir);
        Ok(())
    }

    /// A fetcher that counts its fetches and holds each one until the test
    /// releases `hold`, so a test can have several getters in flight at once.
    #[derive(Debug, Default)]
    struct HeldFetcher {
        /// Taken by the test while fetches must wait; each fetch passes it.
        hold: async_lock::Mutex<()>,
        /// How many fetches reached the fetcher.
        calls: AtomicU64,
    }

    #[async_trait::async_trait]
    impl sl_asset_sched::AssetFetcher<AssetRef> for HeldFetcher {
        async fn fetch_range(
            &self,
            _id: AssetRef,
            _start: usize,
            _end: usize,
        ) -> Result<FetchChunk, FetchError> {
            self.calls.fetch_add(1, Ordering::Relaxed);
            let _passed = self.hold.lock().await;
            Ok(FetchChunk {
                bytes: Bytes::from_static(b"fetched-once"),
                whole: true,
                total: None,
            })
        }
    }

    /// Polls `future` once with a waker that does nothing, so a test can step
    /// several getters by hand in a fixed order.
    fn poll_once<F: Future>(future: &mut Pin<Box<F>>) -> Poll<F::Output> {
        let mut context = Context::from_waker(Waker::noop());
        future.as_mut().poll(&mut context)
    }

    /// Getters that overlap share one fetch and one entry: the first fetches,
    /// the rest wait on the entry's lock and find the bytes there.
    #[test]
    fn concurrent_gets_share_one_fetch() {
        let fetcher = Arc::new(HeldFetcher::default());
        let concrete = Arc::clone(&fetcher);
        let blob: Arc<dyn BlobFetcher> = concrete;
        let store = AssetStore::with_static_assets(blob, None, CacheLimits::default(), None)
            .unwrap_or_else(|_error| unreachable!("no disk cache cannot fail"));
        let id = AssetKey::from(Uuid::from_u128(0x51F));
        let Some(hold) = fetcher.hold.try_lock() else {
            unreachable!("nothing else holds the fetcher yet");
        };

        let mut getters: Vec<_> =
            std::iter::repeat_with(|| Box::pin(store.get(id, AssetType::Sound)))
                .take(3)
                .collect();
        for getter in &mut getters {
            assert!(poll_once(getter).is_pending());
        }
        assert_eq!(fetcher.calls.load(Ordering::Relaxed), 1);

        drop(hold);
        let entries: Vec<_> = getters
            .iter_mut()
            .filter_map(|getter| match poll_once(getter) {
                Poll::Ready(Ok(entry)) => Some(entry),
                Poll::Ready(Err(_)) | Poll::Pending => None,
            })
            .collect();
        assert_eq!(
            entries.len(),
            3,
            "every getter resolves once the fetch does"
        );
        assert!(entries.iter().all(|entry| {
            entries
                .first()
                .is_some_and(|first| Arc::ptr_eq(first, entry))
        }));
        assert_eq!(fetcher.calls.load(Ordering::Relaxed), 1);
        assert_eq!(
            entries.first().and_then(|entry| entry.data()).as_deref(),
            Some(b"fetched-once".as_slice())
        );
    }

    #[test]
    fn stats_bucket_a_ready_asset_and_count_collection() {
        let store = store_with(Bytes::from_static(b"an-opaque-asset"));
        let id = AssetKey::from(Uuid::from_u128(1));
        pollster::block_on(async {
            let entry = store
                .get(id, AssetType::Notecard)
                .await
                .unwrap_or_else(|_error| unreachable!("whole fetch succeeds"));
            // One ready entry, held in memory, with its bytes accounted for.
            let ready = store.stats();
            assert_eq!(ready.in_memory, 1);
            assert_eq!(ready.ready, 1);
            assert_eq!(ready.bytes, 15);
            assert_eq!(ready.collected, 0);
            // Dropping the entry and sweeping collects it and counts one GC.
            drop(entry);
            store.sweep();
            let swept = store.stats();
            assert_eq!(swept.in_memory, 0);
            assert_eq!(swept.collected, 1);
        });
    }
}
