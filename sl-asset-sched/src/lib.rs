//! Generic, level-of-detail-agnostic asset fetch scheduling and caching
//! primitives shared by the Second Life / OpenSim asset stores (`sl-asset`,
//! `sl-texture`, `sl-mesh`).
//!
//! Everything here is deliberately domain-free — it knows nothing about
//! textures, meshes, discard levels, or mesh LODs. Each higher-level store keeps
//! its own concrete entry, decoded representation, disk-cache file format, and
//! LOD flow, and builds them on top of these shared pieces:
//!
//! - [`priority`] — the opaque [`Priority`] urgency and the diminishing
//!   [`popularity_boost`].
//! - [`gate`] — the bounded, priority-ordered [`PriorityGate`] admission gate.
//! - [`fetcher`] — the runtime-agnostic [`AssetFetcher`] network abstraction.
//! - [`cpu`] — the [`run_cpu`] rayon bridge for CPU-bound decode/downsample work.
//! - [`stats`] — the [`StoreStats`] / [`GateStats`] pipeline-status snapshots.
//! - [`screen`] — the [`ScreenMetrics`] on-screen pixel-area computation the
//!   viewer drives fetch priority / LOD selection by.
//! - [`live`] — the [`WeakRegistry`] of live entries each store hands out.
//! - [`purge`] — the [`CacheLimits`] and [`LruIndex`] every disk cache purges by.
//! - [`file_cache`] — the sharded, atomically written per-asset [`FileCache`]
//!   and its parts.
//!
//! The per-store `Requesters` set and progress enums are *not* here — they carry
//! the store's LOD type, so each store defines its own (each calling the shared
//! [`popularity_boost`]). Each store maps its own progress enum onto the shared
//! [`StoreStats`] buckets when building its snapshot.

pub mod cpu;
pub mod fetcher;
pub mod file_cache;
pub mod gate;
pub mod live;
pub mod priority;
pub mod purge;
pub mod screen;
pub mod stats;

pub use cpu::run_cpu;
pub use fetcher::{AssetFetcher, FetchChunk, FetchError};
pub use file_cache::{AtomicWriter, FileCache, get_u32_le, now_unix, put_u32_le, shard_path};
pub use gate::{GatePermit, PriorityGate};
pub use live::WeakRegistry;
pub use priority::{
    FULL_RESOLUTION_PIXEL_AREA, POPULARITY_BOOST_SCALE, Priority, popularity_boost,
};
pub use purge::{CacheLimits, LruEntry, LruIndex, PURGE_TARGET_PERCENT};
pub use screen::ScreenMetrics;
pub use stats::{GateStats, StoreStats};
