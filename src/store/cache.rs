//! Bounded in-memory cache with an LRU policy.
//!
//! The deployment image has no `moka` in its offline registry, so the store
//! ships its own implementation behind the same small surface: a dual limit
//! (entry count and weight), LRU eviction and observable hit/miss/eviction
//! counters. Swapping in `moka::sync::Cache` later only touches this file.

use parking_lot::Mutex;
use std::collections::{BTreeMap, HashMap};
use std::hash::Hash;
use std::sync::atomic::{AtomicU64, Ordering};

struct Entry<V> {
    value: V,
    weight: u64,
    tick: u64,
}

struct Inner<K, V> {
    map: HashMap<K, Entry<V>>,
    order: BTreeMap<u64, K>,
    tick: u64,
    weight: u64,
    max_entries: usize,
    max_weight: u64,
}

/// Thread-safe LRU cache bounded by entry count and total weight.
pub struct BoundedCache<K, V> {
    inner: Mutex<Inner<K, V>>,
    hits: AtomicU64,
    misses: AtomicU64,
    evictions: AtomicU64,
}

impl<K, V> BoundedCache<K, V>
where
    K: Eq + Hash + Clone,
    V: Clone,
{
    /// Create a cache limited by both entry count and weight.
    ///
    /// `max_weight == 0` disables the weight limit.
    pub fn new(max_entries: usize, max_weight: u64) -> Self {
        Self {
            inner: Mutex::new(Inner {
                map: HashMap::new(),
                order: BTreeMap::new(),
                tick: 0,
                weight: 0,
                max_entries: max_entries.max(1),
                max_weight,
            }),
            hits: AtomicU64::new(0),
            misses: AtomicU64::new(0),
            evictions: AtomicU64::new(0),
        }
    }

    /// Look up a value and mark it as most recently used.
    pub fn get(&self, key: &K) -> Option<V> {
        let mut inner = self.inner.lock();
        let tick = next_tick(&mut inner);
        let Some(old_tick) = inner.map.get(key).map(|entry| entry.tick) else {
            self.misses.fetch_add(1, Ordering::Relaxed);
            return None;
        };
        let value = inner.map.get(key).map(|entry| entry.value.clone())?;
        inner.order.remove(&old_tick);
        if let Some(entry) = inner.map.get_mut(key) {
            entry.tick = tick;
        }
        inner.order.insert(tick, key.clone());
        self.hits.fetch_add(1, Ordering::Relaxed);
        Some(value)
    }

    /// Insert or replace a value with an explicit weight (for example bytes).
    pub fn insert(&self, key: K, value: V, weight: u64) {
        let mut inner = self.inner.lock();
        let tick = next_tick(&mut inner);
        if let Some(previous) = inner.map.remove(&key) {
            inner.order.remove(&previous.tick);
            inner.weight = inner.weight.saturating_sub(previous.weight);
        }
        inner.weight = inner.weight.saturating_add(weight);
        inner.map.insert(
            key.clone(),
            Entry {
                value,
                weight,
                tick,
            },
        );
        inner.order.insert(tick, key);
        self.evict_locked(&mut inner);
    }

    /// Get a cached value or compute, insert and return it.
    pub fn get_or_insert_with(&self, key: K, weight: u64, make: impl FnOnce() -> V) -> V {
        if let Some(value) = self.get(&key) {
            return value;
        }
        let value = make();
        self.insert(key, value.clone(), weight);
        value
    }

    /// Remove one entry.
    pub fn remove(&self, key: &K) -> Option<V> {
        let mut inner = self.inner.lock();
        let entry = inner.map.remove(key)?;
        inner.order.remove(&entry.tick);
        inner.weight = inner.weight.saturating_sub(entry.weight);
        Some(entry.value)
    }

    /// Drop every entry.
    pub fn clear(&self) {
        let mut inner = self.inner.lock();
        inner.map = HashMap::new();
        inner.order.clear();
        inner.weight = 0;
    }

    /// Update the limits and remove the least recently used entries immediately.
    pub fn resize(&self, max_entries: usize, max_weight: u64) {
        let mut inner = self.inner.lock();
        let max_entries = max_entries.max(1);
        if inner.max_entries == max_entries && inner.max_weight == max_weight {
            return;
        }
        inner.max_entries = max_entries;
        inner.max_weight = max_weight;
        self.evict_locked(&mut inner);
        let len = inner.map.len();
        if inner.map.capacity() > len.saturating_mul(4).max(64) {
            inner.map.shrink_to_fit();
        }
    }

    /// Current number of entries.
    pub fn len(&self) -> usize {
        self.inner.lock().map.len()
    }

    /// Whether the cache is empty.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Current total weight.
    pub fn weight(&self) -> u64 {
        self.inner.lock().weight
    }

    /// `(hits, misses, evictions)` since creation.
    pub fn stats(&self) -> (u64, u64, u64) {
        (
            self.hits.load(Ordering::Relaxed),
            self.misses.load(Ordering::Relaxed),
            self.evictions.load(Ordering::Relaxed),
        )
    }

    fn evict_locked(&self, inner: &mut Inner<K, V>) {
        while inner.map.len() > inner.max_entries
            || (inner.max_weight > 0 && inner.weight > inner.max_weight)
        {
            let Some((_, oldest)) = inner.order.pop_first() else {
                break;
            };
            if let Some(entry) = inner.map.remove(&oldest) {
                inner.weight = inner.weight.saturating_sub(entry.weight);
                self.evictions.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

fn next_tick<K, V>(inner: &mut Inner<K, V>) -> u64 {
    inner.tick = inner.tick.wrapping_add(1);
    inner.tick
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evicts_least_recently_used_by_count() {
        let cache = BoundedCache::new(2, 0);
        cache.insert("a", 1, 1);
        cache.insert("b", 2, 1);
        assert_eq!(cache.get(&"a"), Some(1));
        cache.insert("c", 3, 1);
        assert_eq!(cache.get(&"b"), None);
        assert_eq!(cache.get(&"a"), Some(1));
        assert_eq!(cache.get(&"c"), Some(3));
        let (hits, misses, evictions) = cache.stats();
        assert_eq!((hits, misses, evictions), (3, 1, 1));
    }

    #[test]
    fn evicts_by_weight() {
        let cache = BoundedCache::new(10, 10);
        cache.insert("a", vec![0u8; 6], 6);
        cache.insert("b", vec![0u8; 6], 6);
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.get(&"a"), None);
        assert_eq!(cache.weight(), 6);
    }

    #[test]
    fn reducing_limits_evicts_existing_entries_in_lru_order() {
        let cache = BoundedCache::new(4, 24);
        cache.insert("first", 1, 8);
        cache.insert("second", 2, 8);
        cache.insert("third", 3, 8);
        assert_eq!(cache.get(&"first"), Some(1));
        cache.resize(2, 8);
        assert_eq!(cache.weight(), 8);
        assert_eq!(cache.get(&"first"), Some(1));
        assert_eq!(cache.get(&"second"), None);
        assert_eq!(cache.get(&"third"), None);
    }
}
