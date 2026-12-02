//! The weak-reference map every asset store keeps its live entries in.
//!
//! A store hands out `Arc<Entry>` and keeps only a `Weak` to each, so an asset
//! is collectible once its last consumer drops it, and two requests for an
//! asset still referenced resolve to the same entry — the de-duplication half
//! of single-flight (the entry's own lock is the other half, and differs per
//! store). [`WeakRegistry`] is that map plus the count of entries collected
//! from it.

use std::hash::Hash;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};

use dashmap::DashMap;
use dashmap::mapref::entry::Entry as MapEntry;

/// A concurrent map of weakly-held live entries, keyed by asset id.
#[derive(Debug)]
pub struct WeakRegistry<K, E>
where
    K: Eq + Hash,
{
    /// The live entries, held only weakly so pointer counts drive collection.
    map: DashMap<K, Weak<E>>,
    /// Cumulative dead references removed by [`sweep`](Self::sweep).
    collected: AtomicU64,
}

impl<K, E> Default for WeakRegistry<K, E>
where
    K: Eq + Hash,
{
    fn default() -> Self {
        Self {
            map: DashMap::new(),
            collected: AtomicU64::new(0),
        }
    }
}

impl<K, E> WeakRegistry<K, E>
where
    K: Copy + Eq + Hash,
{
    /// An empty registry.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The live entry for `key`, or `None` if none is currently referenced.
    #[must_use]
    pub fn peek(&self, key: &K) -> Option<Arc<E>> {
        self.map
            .get(key)
            .and_then(|reference| reference.value().upgrade())
    }

    /// The live entry for `key`, or a fresh one from `create` — recorded
    /// weakly, replacing a dead reference — if none is referenced.
    ///
    /// Race-free against concurrent callers: two resolving the same key at once
    /// get the same entry, and `create` runs for at most one of them.
    pub fn resolve(&self, key: K, create: impl FnOnce() -> Arc<E>) -> Arc<E> {
        if let Some(live) = self.peek(&key) {
            return live;
        }
        match self.map.entry(key) {
            MapEntry::Occupied(mut occupied) => {
                if let Some(live) = occupied.get().upgrade() {
                    return live;
                }
                let fresh = create();
                let _dead = occupied.insert(Arc::downgrade(&fresh));
                fresh
            }
            MapEntry::Vacant(vacant) => {
                let fresh = create();
                let _inserted = vacant.insert(Arc::downgrade(&fresh));
                fresh
            }
        }
    }

    /// Drops dead references from the map, counting them as collected. Cheap;
    /// call periodically.
    pub fn sweep(&self) {
        let before = self.map.len();
        self.map.retain(|_key, weak| weak.strong_count() > 0);
        let removed = before.saturating_sub(self.map.len());
        let removed = u64::try_from(removed).unwrap_or(u64::MAX);
        self.collected.fetch_add(removed, Ordering::Relaxed);
    }

    /// The cumulative number of dead references [`sweep`](Self::sweep) has
    /// removed.
    #[must_use]
    pub fn collected(&self) -> u64 {
        self.collected.load(Ordering::Relaxed)
    }

    /// Calls `visit` with every live entry (in no particular order), for a
    /// stats snapshot. Holds a shard lock per visit, so `visit` must not touch
    /// the registry.
    pub fn for_each_live(&self, mut visit: impl FnMut(&E)) {
        for reference in &self.map {
            if let Some(entry) = reference.value().upgrade() {
                visit(&entry);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::WeakRegistry;
    use pretty_assertions::assert_eq;
    use std::sync::Arc;

    #[test]
    fn a_referenced_entry_is_resolved_not_recreated() {
        let registry = WeakRegistry::<u32, String>::new();
        let first = registry.resolve(1, || Arc::new("first".to_owned()));
        let second = registry.resolve(1, || Arc::new("second".to_owned()));
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(
            registry.peek(&1).as_deref().map(String::as_str),
            Some("first")
        );
        assert!(registry.peek(&2).is_none());
    }

    #[test]
    fn a_dropped_entry_is_replaced_and_swept() {
        let registry = WeakRegistry::<u32, String>::new();
        let first = registry.resolve(1, || Arc::new("first".to_owned()));
        drop(first);
        assert!(registry.peek(&1).is_none());
        // The dead reference is replaced in place rather than resurrected.
        let second = registry.resolve(1, || Arc::new("second".to_owned()));
        assert_eq!(second.as_str(), "second");
        assert_eq!(registry.collected(), 0);
        let other = registry.resolve(2, || Arc::new("other".to_owned()));
        drop(other);
        drop(second);
        registry.sweep();
        assert_eq!(registry.collected(), 2);
        let mut live = 0_u32;
        registry.for_each_live(|_entry| live = live.saturating_add(1));
        assert_eq!(live, 0);
    }

    #[test]
    fn concurrent_resolvers_share_one_entry() {
        let registry = Arc::new(WeakRegistry::<u32, u32>::new());
        let created = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let handles: Vec<_> = std::iter::repeat_with(|| {
            let registry = Arc::clone(&registry);
            let created = Arc::clone(&created);
            std::thread::spawn(move || {
                registry.resolve(7, || {
                    created.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    Arc::new(7)
                })
            })
        })
        .take(8)
        .collect();
        let entries: Vec<Arc<u32>> = handles
            .into_iter()
            .filter_map(|handle| handle.join().ok())
            .collect();
        assert_eq!(entries.len(), 8);
        assert!(entries.iter().all(|entry| {
            entries
                .first()
                .is_some_and(|first| Arc::ptr_eq(first, entry))
        }));
        assert_eq!(created.load(std::sync::atomic::Ordering::Relaxed), 1);
    }
}
