//! A Firestorm-compatible on-disk asset cache in a dedicated directory.
//!
//! Each asset is cached as one `<hex>/<uuid>.asset` file (the subdirectory named
//! by the first character of the id, as the viewer's disk cache shards its
//! `sl_cache_<uuid>_0.asset` files). A generic asset is opaque and fetched
//! whole, so — unlike the mesh cache, which prepends a preamble to track fetched
//! blocks — the file holds the raw asset bytes and nothing else.
//!
//! The cache is purged least-recently-written-first when it exceeds its byte or
//! entry ceiling; the LRU order uses each file's modification time, rebuilt by a
//! directory scan when the cache is opened. All of that is the shared
//! [`FileCache`] of `sl-asset-sched`; this type only names the extension and
//! hands out [`Bytes`].

use std::path::PathBuf;

use bytes::Bytes;
pub use sl_asset_sched::CacheLimits;
use sl_asset_sched::FileCache;
use sl_proto::Uuid;

/// The `.asset` cache file extension.
const ASSET_EXTENSION: &str = "asset";

/// A Firestorm-compatible per-UUID on-disk asset cache in a dedicated directory.
#[derive(Debug)]
pub struct AssetDiskCache(FileCache<Uuid>);

impl AssetDiskCache {
    /// Opens (or creates) a cache in `dir`, rebuilding the LRU index from any
    /// existing `.asset` files.
    ///
    /// # Errors
    ///
    /// Returns an error if `dir` cannot be created.
    pub fn open(dir: PathBuf, limits: CacheLimits) -> std::io::Result<Self> {
        FileCache::open(dir, ASSET_EXTENSION, limits).map(Self)
    }

    /// Returns the cached bytes for `id`, or `None` on a miss or any read error
    /// (treated as a miss, so a corrupt file just re-fetches).
    #[must_use]
    pub fn read(&self, id: Uuid) -> Option<Bytes> {
        self.0.read(id).map(Bytes::from)
    }

    /// Stores `data` for `id`, stamped with `now_unix` for LRU, then purges if
    /// over a ceiling.
    ///
    /// # Errors
    ///
    /// Returns an error if writing the cache file fails.
    pub fn write(&self, id: Uuid, data: &[u8], now_unix: u32) -> std::io::Result<()> {
        self.0.write(id, data, now_unix)
    }
}

#[cfg(test)]
mod tests {
    use super::{AssetDiskCache, CacheLimits};
    use bytes::Bytes;
    use pretty_assertions::assert_eq;
    use sl_proto::Uuid;

    /// A boxed error so tests can use `?` instead of disallowed `unwrap`/`expect`.
    type TestError = Box<dyn core::error::Error>;

    #[test]
    fn write_then_read_round_trips() -> Result<(), TestError> {
        let dir = std::env::temp_dir().join(format!("sl-asset-disk-{}", std::process::id()));
        let _removed = fs_err::remove_dir_all(&dir);
        let cache = AssetDiskCache::open(dir.clone(), CacheLimits::default())?;
        let id = Uuid::from_u128(0xABCD);
        let data: Vec<u8> = (0..500_u32)
            .map(|n| u8::try_from(n & 0xFF).unwrap_or(0))
            .collect();
        cache.write(id, &data, 1_700_000_000)?;
        let got = cache.read(id).ok_or("cache hit")?;
        assert_eq!(got, Bytes::from(data));
        // A fresh cache opened on the same dir reloads the entry (index scan).
        let reopened = AssetDiskCache::open(dir.clone(), CacheLimits::default())?;
        assert!(reopened.read(id).is_some());
        let _removed = fs_err::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn purge_evicts_oldest_over_byte_budget() -> Result<(), TestError> {
        let dir = std::env::temp_dir().join(format!("sl-asset-disk-purge-{}", std::process::id()));
        let _removed = fs_err::remove_dir_all(&dir);
        let limits = CacheLimits {
            max_entries: 1024,
            max_bytes: 2000,
        };
        let cache = AssetDiskCache::open(dir.clone(), limits)?;
        let old = Uuid::from_u128(0x01);
        let new = Uuid::from_u128(0x02);
        cache.write(old, &vec![1_u8; 1500], 100)?;
        cache.write(new, &vec![2_u8; 1500], 200)?;
        assert!(cache.read(old).is_none(), "oldest should be purged");
        assert!(cache.read(new).is_some(), "newest should remain");
        let _removed = fs_err::remove_dir_all(&dir);
        Ok(())
    }
}
