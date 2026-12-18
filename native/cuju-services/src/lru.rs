//! Small, bounded O(1) LRU cache used internally by the typography service.

use std::borrow::Borrow;
use std::collections::HashMap;
use std::hash::Hash;

struct Node<K, V> {
    key: K,
    value: V,
    previous: Option<usize>,
    next: Option<usize>,
}

/// Fixed-capacity least-recently-used cache with O(1) lookup, insertion, and eviction.
pub(crate) struct LruCache<K, V> {
    capacity: usize,
    map: HashMap<K, usize>,
    nodes: Vec<Node<K, V>>,
    head: Option<usize>,
    tail: Option<usize>,
}

impl<K: Eq + Hash + Clone, V> LruCache<K, V> {
    /// Creates an empty LRU cache with at most `capacity` entries (`0` disables caching).
    pub(crate) fn new(capacity: usize) -> Self {
        Self {
            capacity,
            map: HashMap::with_capacity(capacity.min(256)),
            nodes: Vec::with_capacity(capacity.min(256)),
            head: None,
            tail: None,
        }
    }

    /// Returns the number of cached entries.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.map.len()
    }

    /// Looks up `key`, promoting it to most-recently-used on hit.
    pub(crate) fn get<Q>(&mut self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        let index = *self.map.get(key)?;
        self.move_to_front(index);
        Some(&self.nodes[index].value)
    }

    /// Inserts or updates `key`, evicting the least-recently-used entry if at capacity.
    pub(crate) fn insert(&mut self, key: K, value: V) {
        if self.capacity == 0 {
            return;
        }
        if let Some(&index) = self.map.get(&key) {
            self.nodes[index].value = value;
            self.move_to_front(index);
            return;
        }

        if self.nodes.len() < self.capacity {
            let index = self.nodes.len();
            self.nodes.push(Node {
                key: key.clone(),
                value,
                previous: None,
                next: self.head,
            });
            if let Some(old_head) = self.head {
                self.nodes[old_head].previous = Some(index);
            } else {
                self.tail = Some(index);
            }
            self.head = Some(index);
            self.map.insert(key, index);
        } else if let Some(evict_index) = self.tail {
            // Reuse the tail slot in place to avoid allocations or holes.
            let old_key = std::mem::replace(&mut self.nodes[evict_index].key, key.clone());
            self.map.remove(&old_key);
            self.nodes[evict_index].value = value;
            self.map.insert(key, evict_index);
            self.move_to_front(evict_index);
        }
    }

    fn move_to_front(&mut self, index: usize) {
        if self.head == Some(index) {
            return;
        }
        let previous = self.nodes[index].previous;
        let next = self.nodes[index].next;

        if let Some(previous_index) = previous {
            self.nodes[previous_index].next = next;
        }
        if let Some(next_index) = next {
            self.nodes[next_index].previous = previous;
        } else {
            self.tail = previous;
        }

        self.nodes[index].previous = None;
        self.nodes[index].next = self.head;
        if let Some(old_head) = self.head {
            self.nodes[old_head].previous = Some(index);
        }
        self.head = Some(index);
        if self.tail.is_none() {
            self.tail = Some(index);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::LruCache;

    #[test]
    fn lru_evicts_least_recently_used() {
        let mut cache = LruCache::new(2);
        cache.insert(1u32, "a");
        cache.insert(2u32, "b");
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.get(&1), Some(&"a"));
        // 2 is now LRU; inserting 3 evicts 2.
        cache.insert(3u32, "c");
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.get(&2), None);
        assert_eq!(cache.get(&1), Some(&"a"));
        assert_eq!(cache.get(&3), Some(&"c"));
    }

    #[test]
    fn lru_single_capacity_and_updates() {
        let mut cache = LruCache::new(1);
        cache.insert("k1", 10);
        assert_eq!(cache.get(&"k1"), Some(&10));
        cache.insert("k1", 20);
        assert_eq!(cache.get(&"k1"), Some(&20));
        cache.insert("k2", 30);
        assert_eq!(cache.get(&"k1"), None);
        assert_eq!(cache.get(&"k2"), Some(&30));
    }
}
