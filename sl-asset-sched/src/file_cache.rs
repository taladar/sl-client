//! The on-disk half every asset disk cache shares: one file per asset in a
//! sharded directory, written atomically, purged least-recently-written first.
//!
//! The viewer's disk caches shard their per-asset files into subdirectories
//! named by the first character of the asset id (`<dir>/<c>/<id>.<ext>`). The
//! generic-asset and mesh caches are exactly that and nothing more — a
//! [`FileCache`] — while the texture cache, whose layout also has a shared
//! index and head file, uses the pieces separately: [`shard_path`] for its body
//! files, an [`AtomicWriter`] for every whole-file write, and an
//! [`LruIndex`] for its purge.

use std::fmt::Display;
use std::hash::Hash;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use parking_lot::Mutex;

use crate::purge::{CacheLimits, LruIndex};

/// The current time in whole unix seconds (0 on error), for LRU stamping.
#[must_use]
pub fn now_unix() -> u32 {
    unix_seconds(SystemTime::now()).unwrap_or(0)
}

/// `when` in whole unix seconds, or `None` before the epoch or past 2106.
fn unix_seconds(when: SystemTime) -> Option<u32> {
    let elapsed = when.duration_since(UNIX_EPOCH).ok()?;
    u32::try_from(elapsed.as_secs()).ok()
}

/// The sharded path of `id`'s file in `dir`: `<dir>/<first-char>/<id>.<ext>`.
#[must_use]
pub fn shard_path(dir: &Path, id: &impl Display, extension: &str) -> PathBuf {
    let name = id.to_string();
    let shard = name.get(..1).unwrap_or("0");
    dir.join(shard).join(format!("{name}.{extension}"))
}

/// Writes whole files atomically: to a temp file beside the target, synced,
/// then renamed over it, so a reader sees the old file or the new one and never
/// half of either.
///
/// Each temp name carries the process id and a per-writer sequence number, so
/// two writes in flight at once — one asset written from two tasks, or two
/// processes sharing a cache directory — never share, and race to rename, one
/// temp file.
#[derive(Debug, Default)]
pub struct AtomicWriter {
    /// The next temp-file sequence number.
    seq: AtomicU64,
}

impl AtomicWriter {
    /// A writer whose temp names start from sequence number zero.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            seq: AtomicU64::new(0),
        }
    }

    /// Writes `data` to `path` atomically, creating its parent directory.
    ///
    /// # Errors
    ///
    /// Returns an error if the directory, the temp file or the rename fails.
    pub fn write(&self, path: &Path, data: &[u8]) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs_err::create_dir_all(parent)?;
        }
        let tmp = self.tmp_path(path);
        let written = Self::write_synced(&tmp, data).and_then(|()| fs_err::rename(&tmp, path));
        if written.is_err() {
            let _removed = fs_err::remove_file(&tmp);
        }
        written
    }

    /// A unique temp path beside `path`: `<path>.<pid>.<seq>.tmp`.
    fn tmp_path(&self, path: &Path) -> PathBuf {
        let seq = self.seq.fetch_add(1, Ordering::Relaxed);
        let mut name = path.as_os_str().to_owned();
        name.push(format!(".{}.{seq}.tmp", std::process::id()));
        PathBuf::from(name)
    }

    /// Creates `path`, writes `data` and syncs it to disk.
    fn write_synced(path: &Path, data: &[u8]) -> std::io::Result<()> {
        let mut file = fs_err::File::create(path)?;
        file.write_all(data)?;
        file.sync_all()
    }
}

/// A per-asset file cache in a dedicated directory: one sharded
/// `<c>/<id>.<ext>` file per asset holding whatever bytes the owning cache
/// encodes, purged least-recently-written first when over its
/// [`CacheLimits`].
///
/// The LRU order uses each file's modification time, rebuilt by a directory
/// scan when the cache is opened, so it survives restarts with no index file.
#[derive(Debug)]
pub struct FileCache<K> {
    /// The cache directory holding the shard subdirectories.
    dir: PathBuf,
    /// The file extension naming this cache's files.
    extension: &'static str,
    /// The LRU accounting of the cached files.
    index: Mutex<LruIndex<K>>,
    /// The configured size ceilings.
    limits: CacheLimits,
    /// The atomic writer for the cache files.
    writer: AtomicWriter,
}

impl<K> FileCache<K>
where
    K: Copy + Eq + Hash + Ord + Display + FromStr,
{
    /// Opens (or creates) a cache of `.<extension>` files in `dir`, rebuilding
    /// the LRU index from the files already there.
    ///
    /// # Errors
    ///
    /// Returns an error if `dir` cannot be created.
    pub fn open(
        dir: PathBuf,
        extension: &'static str,
        limits: CacheLimits,
    ) -> std::io::Result<Self> {
        fs_err::create_dir_all(&dir)?;
        let index = scan_index(&dir, extension);
        Ok(Self {
            dir,
            extension,
            index: Mutex::new(index),
            limits,
            writer: AtomicWriter::new(),
        })
    }

    /// The path of `id`'s cache file.
    #[must_use]
    pub fn path(&self, id: K) -> PathBuf {
        shard_path(&self.dir, &id, self.extension)
    }

    /// The cached bytes of `id`, or `None` on a miss or any read error (treated
    /// as a miss, so a corrupt file just re-fetches).
    #[must_use]
    pub fn read(&self, id: K) -> Option<Vec<u8>> {
        fs_err::read(self.path(id)).ok()
    }

    /// Stores `data` as `id`'s file, stamped `now_unix` for the LRU order, then
    /// purges if the cache is over a ceiling.
    ///
    /// # Errors
    ///
    /// Returns an error if writing the cache file fails.
    pub fn write(&self, id: K, data: &[u8], now_unix: u32) -> std::io::Result<()> {
        self.writer.write(&self.path(id), data)?;
        let bytes = u64::try_from(data.len()).unwrap_or(u64::MAX);
        let victims = {
            let mut index = self.index.lock();
            let _previous = index.insert(id, bytes, now_unix, ());
            index.evict(&self.limits)
        };
        for (victim, _entry) in victims {
            let _removed = fs_err::remove_file(self.path(victim));
        }
        Ok(())
    }

    /// The number of cached assets the index accounts for.
    #[must_use]
    pub fn len(&self) -> usize {
        self.index.lock().len()
    }

    /// Whether the index accounts for no cached asset.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.index.lock().is_empty()
    }

    /// The total bytes of the cached files the index accounts for.
    #[must_use]
    pub fn total_bytes(&self) -> u64 {
        self.index.lock().total_bytes()
    }
}

/// Rebuilds the LRU index from the `<c>/<id>.<extension>` files in `dir`.
fn scan_index<K>(dir: &Path, extension: &str) -> LruIndex<K>
where
    K: Copy + Eq + Hash + Ord + FromStr,
{
    let mut index = LruIndex::default();
    let Ok(shards) = fs_err::read_dir(dir) else {
        return index;
    };
    for shard in shards.flatten() {
        let Ok(files) = fs_err::read_dir(shard.path()) else {
            continue;
        };
        for file in files.flatten() {
            if let Some((id, bytes, time)) = scan_file::<K>(&file.path(), extension) {
                let _previous = index.insert(id, bytes, time, ());
            }
        }
    }
    index
}

/// One cache file's id (from its name), byte length and modification time, or
/// `None` if it is not one of this cache's files.
fn scan_file<K: FromStr>(path: &Path, extension: &str) -> Option<(K, u64, u32)> {
    if path.extension().and_then(std::ffi::OsStr::to_str) != Some(extension) {
        return None;
    }
    let stem = path.file_stem().and_then(std::ffi::OsStr::to_str)?;
    let id = K::from_str(stem).ok()?;
    let metadata = fs_err::metadata(path).ok()?;
    let time = metadata.modified().ok().and_then(unix_seconds).unwrap_or(0);
    Some((id, metadata.len(), time))
}

/// Appends `value` to `out` as four little-endian bytes.
///
/// The cache formats are little-endian; this assembles the bytes with shifts
/// because the workspace lints forbid the `to_le_bytes` family.
pub fn put_u32_le(out: &mut Vec<u8>, value: u32) {
    for shift in [0_u32, 8, 16, 24] {
        out.push(u8::try_from(value.wrapping_shr(shift) & 0xFF).unwrap_or(0));
    }
}

/// Reads a little-endian `u32` at `offset` in `data`, or `None` if out of range.
#[must_use]
pub fn get_u32_le(data: &[u8], offset: usize) -> Option<u32> {
    let bytes = data.get(offset..offset.checked_add(4)?)?;
    Some(bytes.iter().rev().fold(0_u32, |value, byte| {
        value.wrapping_shl(8) | u32::from(*byte)
    }))
}

#[cfg(test)]
mod tests {
    use super::{AtomicWriter, FileCache, get_u32_le, put_u32_le, shard_path};
    use crate::purge::CacheLimits;
    use pretty_assertions::assert_eq;
    use std::path::{Path, PathBuf};

    /// A boxed error so tests can use `?` instead of disallowed `unwrap`/`expect`.
    type TestError = Box<dyn core::error::Error>;

    /// A fresh, empty scratch directory for one test.
    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("sl-asset-sched-{name}-{}", std::process::id()));
        let _removed = fs_err::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn now_unix_is_nonzero() {
        assert!(super::now_unix() > 0);
    }

    #[test]
    fn little_endian_round_trips_and_is_bounds_checked() {
        let mut out = vec![0xEE];
        put_u32_le(&mut out, 0x1234_5678);
        assert_eq!(out, vec![0xEE, 0x78, 0x56, 0x34, 0x12]);
        assert_eq!(get_u32_le(&out, 1), Some(0x1234_5678));
        assert_eq!(get_u32_le(&out, 2), None);
        assert_eq!(get_u32_le(&out, usize::MAX), None);
    }

    #[test]
    fn files_are_sharded_by_the_first_character_of_the_id() {
        let path = shard_path(Path::new("/cache"), &"ab12", "mesh");
        assert_eq!(path, PathBuf::from("/cache/a/ab12.mesh"));
    }

    #[test]
    fn an_atomic_write_leaves_no_temp_file() -> Result<(), TestError> {
        let dir = scratch("atomic");
        let writer = AtomicWriter::new();
        let path = dir.join("x").join("file.bin");
        writer.write(&path, b"first")?;
        writer.write(&path, b"second")?;
        assert_eq!(fs_err::read(&path)?, b"second");
        let names = fs_err::read_dir(dir.join("x"))?.count();
        assert_eq!(names, 1, "a temp file was left behind");
        let _removed = fs_err::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn write_read_and_reopen_round_trip() -> Result<(), TestError> {
        let dir = scratch("file-cache");
        let cache = FileCache::<u32>::open(dir.clone(), "blob", CacheLimits::default())?;
        assert!(cache.read(17).is_none());
        cache.write(17, b"seventeen", 1_700_000_000)?;
        assert_eq!(cache.read(17).as_deref(), Some(b"seventeen".as_slice()));
        assert_eq!(cache.total_bytes(), 9);
        // A cache opened on the same directory rebuilds its index from the
        // files, ignoring anything that is not one of its own.
        fs_err::write(dir.join("1").join("17.other"), b"not ours")?;
        fs_err::write(dir.join("1").join("not-a-number.blob"), b"not ours")?;
        let reopened = FileCache::<u32>::open(dir.clone(), "blob", CacheLimits::default())?;
        assert_eq!(reopened.len(), 1);
        assert_eq!(reopened.total_bytes(), 9);
        let _removed = fs_err::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn a_write_over_budget_purges_the_oldest_files() -> Result<(), TestError> {
        let dir = scratch("file-cache-purge");
        let limits = CacheLimits {
            max_entries: 1024,
            max_bytes: 2000,
        };
        let cache = FileCache::<u32>::open(dir.clone(), "blob", limits)?;
        cache.write(1, &[1; 700], 100)?;
        cache.write(2, &[2; 700], 300)?;
        cache.write(3, &[3; 700], 200)?;
        // 2100 bytes over 2000 purges to 1600: the oldest file, 1, goes.
        assert!(cache.read(1).is_none(), "the oldest file should be purged");
        assert!(cache.read(2).is_some());
        assert!(cache.read(3).is_some());
        assert_eq!(cache.len(), 2);
        let _removed = fs_err::remove_dir_all(&dir);
        Ok(())
    }
}
