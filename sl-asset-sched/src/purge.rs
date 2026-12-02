//! The least-recently-written accounting every asset disk cache purges by.
//!
//! Each store's on-disk cache keeps, per cached asset, how many bytes it
//! occupies and when it was last written; when the cache exceeds its byte or
//! entry ceiling it evicts the oldest assets until it is back under the entry
//! ceiling *and* down to [`PURGE_TARGET_PERCENT`] of the byte budget — headroom,
//! so a cache that is full does not purge on every single write (the viewer's
//! `1 - TEXTURE_CACHE_PURGE_AMOUNT`). [`LruIndex`] is that accounting, with no
//! I/O: the cache that owns it removes the evicted files itself.

use std::collections::HashMap;
use std::hash::Hash;

/// The percentage of the byte budget a purge evicts down to.
pub const PURGE_TARGET_PERCENT: u64 = 80;

/// Size ceilings for an asset disk cache; when either is exceeded, the
/// least-recently written assets are purged down to [`PURGE_TARGET_PERCENT`] of
/// the byte budget (and under the entry ceiling).
///
/// [`Default`] is the generic-asset and mesh caches' 2 GiB and 256 Ki entries;
/// the texture cache holds many more, smaller files and starts from
/// [`CacheLimits::TEXTURE`] instead.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CacheLimits {
    /// Maximum number of cached assets.
    pub max_entries: usize,
    /// Maximum total cached bytes.
    pub max_bytes: u64,
}

impl CacheLimits {
    /// The default byte budget of every asset disk cache: 2 GiB.
    pub const DEFAULT_MAX_BYTES: u64 = 2 * 1024 * 1024 * 1024;

    /// The texture cache's defaults: the viewer's `sCacheMaxEntries` (~1M
    /// textures) and the common 2 GiB byte budget.
    pub const TEXTURE: Self = Self {
        max_entries: 1024 * 1024,
        max_bytes: Self::DEFAULT_MAX_BYTES,
    };

    /// No ceiling at all: a cache that must keep everything written to it, such
    /// as a captured replay bundle, where an eviction would lose part of the
    /// capture.
    pub const UNBOUNDED: Self = Self {
        max_entries: usize::MAX,
        max_bytes: u64::MAX,
    };

    /// The byte count a purge evicts down to: [`PURGE_TARGET_PERCENT`] of
    /// [`max_bytes`](Self::max_bytes).
    #[must_use]
    pub fn purge_target(&self) -> u64 {
        // Widened, because `max_bytes` may be `u64::MAX` (an unbounded cache).
        let target = u128::from(self.max_bytes)
            .saturating_mul(u128::from(PURGE_TARGET_PERCENT))
            .checked_div(100)
            .unwrap_or(0);
        u64::try_from(target).unwrap_or(u64::MAX)
    }
}

impl Default for CacheLimits {
    fn default() -> Self {
        Self {
            max_entries: 256 * 1024,
            max_bytes: Self::DEFAULT_MAX_BYTES,
        }
    }
}

/// One cached asset's accounting: its byte count, its last-write time, and
/// whatever the cache needs to find it again (a slot number, or nothing).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct LruEntry<V> {
    /// The bytes the asset occupies in the cache.
    pub bytes: u64,
    /// The last-write time (unix seconds), the LRU key.
    pub time: u32,
    /// The cache's own per-asset value.
    pub value: V,
}

/// The least-recently-written accounting of an asset disk cache: per-key byte
/// counts and write times, their running total, and the eviction order.
#[derive(Clone, Debug)]
pub struct LruIndex<K, V = ()> {
    /// Per-asset accounting, keyed by asset id.
    entries: HashMap<K, LruEntry<V>>,
    /// Running sum of all entries' byte counts.
    total: u64,
}

impl<K, V> Default for LruIndex<K, V> {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
            total: 0,
        }
    }
}

impl<K, V> LruIndex<K, V>
where
    K: Copy + Eq + Hash + Ord,
{
    /// The number of cached assets.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether nothing is cached.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The total bytes of every cached asset.
    #[must_use]
    pub const fn total_bytes(&self) -> u64 {
        self.total
    }

    /// The accounting for `key`, if it is cached.
    #[must_use]
    pub fn get(&self, key: &K) -> Option<&LruEntry<V>> {
        self.entries.get(key)
    }

    /// Records `key` at `bytes` written at `time`, replacing (and returning) any
    /// earlier record of it.
    pub fn insert(&mut self, key: K, bytes: u64, time: u32, value: V) -> Option<LruEntry<V>> {
        let previous = self.entries.insert(key, LruEntry { bytes, time, value });
        if let Some(previous) = previous.as_ref() {
            self.total = self.total.saturating_sub(previous.bytes);
        }
        self.total = self.total.saturating_add(bytes);
        previous
    }

    /// Forgets `key`, returning its record.
    pub fn remove(&mut self, key: &K) -> Option<LruEntry<V>> {
        let removed = self.entries.remove(key)?;
        self.total = self.total.saturating_sub(removed.bytes);
        Some(removed)
    }

    /// Whether the cache is over either of `limits`' ceilings.
    #[must_use]
    pub fn is_over(&self, limits: &CacheLimits) -> bool {
        self.total > limits.max_bytes || self.entries.len() > limits.max_entries
    }

    /// Evicts the least-recently written assets when the cache is over either
    /// of `limits`' ceilings, until it is under the entry ceiling and down to
    /// the [purge target](CacheLimits::purge_target), returning what was
    /// evicted oldest first. Nothing is evicted while under both ceilings.
    ///
    /// Assets written in the same second go in key order, so the choice is
    /// deterministic.
    pub fn evict(&mut self, limits: &CacheLimits) -> Vec<(K, LruEntry<V>)> {
        if !self.is_over(limits) {
            return Vec::new();
        }
        let target = limits.purge_target();
        let mut order: Vec<(u32, K)> = self
            .entries
            .iter()
            .map(|(key, entry)| (entry.time, *key))
            .collect();
        order.sort_unstable();
        let mut evicted = Vec::new();
        for (_time, key) in order {
            if self.total <= target && self.entries.len() <= limits.max_entries {
                break;
            }
            if let Some(entry) = self.remove(&key) {
                evicted.push((key, entry));
            }
        }
        evicted
    }
}

#[cfg(test)]
mod tests {
    use super::{CacheLimits, LruIndex};
    use pretty_assertions::assert_eq;

    /// The keys of an eviction, in the order they were evicted.
    fn keys<V>(evicted: &[(u32, super::LruEntry<V>)]) -> Vec<u32> {
        evicted.iter().map(|(key, _entry)| *key).collect()
    }

    #[test]
    fn nothing_is_evicted_under_both_ceilings() {
        let mut index = LruIndex::<u32>::default();
        let _previous = index.insert(1, 1000, 10, ());
        let limits = CacheLimits {
            max_entries: 1,
            max_bytes: 1000,
        };
        // Exactly at both ceilings is not over them.
        assert!(index.evict(&limits).is_empty());
        assert_eq!(index.len(), 1);
    }

    #[test]
    fn eviction_goes_oldest_first_down_to_the_purge_target() {
        let mut index = LruIndex::<u32>::default();
        // Written out of key order, so the order is the times'.
        let _previous = index.insert(3, 300, 30, ());
        let _previous = index.insert(1, 300, 10, ());
        let _previous = index.insert(4, 300, 40, ());
        let _previous = index.insert(2, 300, 20, ());
        let limits = CacheLimits {
            max_entries: 100,
            max_bytes: 1000,
        };
        // 1200 bytes over a 1000-byte budget purges to 800: two must go, and
        // they are the two oldest, oldest first.
        let evicted = index.evict(&limits);
        assert_eq!(keys(&evicted), vec![1, 2]);
        assert_eq!(index.total_bytes(), 600);
        assert!(index.get(&1).is_none());
        assert!(index.get(&3).is_some());
    }

    #[test]
    fn the_entry_ceiling_alone_triggers_and_bounds_eviction() {
        let mut index = LruIndex::<u32>::default();
        for key in 0..5_u32 {
            let _previous = index.insert(key, 1, key, ());
        }
        let limits = CacheLimits {
            max_entries: 3,
            max_bytes: u64::MAX,
        };
        // Far under the byte target, so only the entry count decides.
        let evicted = index.evict(&limits);
        assert_eq!(keys(&evicted), vec![0, 1]);
        assert_eq!(index.len(), 3);
    }

    #[test]
    fn same_second_writes_evict_in_key_order() {
        let mut index = LruIndex::<u32>::default();
        let _previous = index.insert(9, 600, 5, ());
        let _previous = index.insert(7, 600, 5, ());
        let limits = CacheLimits {
            max_entries: 100,
            max_bytes: 1000,
        };
        assert_eq!(keys(&index.evict(&limits)), vec![7]);
    }

    #[test]
    fn rewriting_a_key_replaces_its_bytes_and_refreshes_its_age() {
        let mut index = LruIndex::<u32, usize>::default();
        let _previous = index.insert(1, 500, 10, 0);
        let _previous = index.insert(2, 500, 20, 1);
        // Key 1 is written again, larger and newer.
        let previous = index.insert(1, 700, 30, 0);
        assert_eq!(previous.map(|entry| entry.bytes), Some(500));
        assert_eq!(index.total_bytes(), 1200);
        let limits = CacheLimits {
            max_entries: 100,
            max_bytes: 1000,
        };
        // Key 2 is now the oldest; evicting it alone reaches 700 <= 800.
        let evicted = index.evict(&limits);
        assert_eq!(keys(&evicted), vec![2]);
        assert_eq!(evicted.first().map(|(_key, entry)| entry.value), Some(1));
    }

    #[test]
    fn removing_a_key_takes_its_bytes_off_the_total() {
        let mut index = LruIndex::<u32>::default();
        let _previous = index.insert(1, 400, 10, ());
        let _previous = index.insert(2, 100, 10, ());
        assert_eq!(index.remove(&1).map(|entry| entry.bytes), Some(400));
        assert_eq!(index.total_bytes(), 100);
        assert!(index.remove(&1).is_none());
    }

    #[test]
    fn an_unbounded_budget_has_a_finite_purge_target() {
        let limits = CacheLimits {
            max_entries: usize::MAX,
            max_bytes: u64::MAX,
        };
        assert!(limits.purge_target() > u64::MAX / 2);
        assert_eq!(CacheLimits::default().purge_target(), 1_717_986_918);
    }
}
