//! Bucket ordering for KickAssembler-compatible Hashtable iteration.
use super::Value;
use std::collections::{BTreeMap, HashMap};

/// String-keyed map that iterates in the same order as the `java.util.HashMap` behind
/// KickAssembler's `Hashtable`, so `keys()` is both deterministic and compatible.
#[derive(Debug, Clone)]
pub struct JavaMap {
    slots: HashMap<String, u64>,
    entries: BTreeMap<u64, (String, Value)>,
    next_slot: u64,
    /// Number of entries in each bucket; its length is the capacity.
    buckets: Vec<u32>,
}

impl Default for JavaMap {
    fn default() -> Self {
        Self {
            slots: HashMap::new(),
            entries: BTreeMap::new(),
            next_slot: 0,
            buckets: vec![0; 16],
        }
    }
}

impl JavaMap {
    /// Returns the value that was replaced, so the caller can drop it after releasing the map.
    pub fn insert(&mut self, key: String, value: Value) -> Option<Value> {
        if let Some(entry) = self.slots.get(&key).and_then(|s| self.entries.get_mut(s)) {
            return Some(std::mem::replace(&mut entry.1, value));
        }
        let bucket = java_bucket(&key, self.buckets.len());
        self.buckets[bucket] += 1;
        // Java also grows a small table when many keys end up in one bucket
        let crowded = self.buckets[bucket] > 8 && self.buckets.len() < 64;
        self.slots.insert(key.clone(), self.next_slot);
        self.entries.insert(self.next_slot, (key, value));
        self.next_slot += 1;
        if crowded {
            self.double_capacity();
        }
        if self.entries.len() > self.buckets.len() / 4 * 3 {
            self.double_capacity();
        }
        None
    }

    fn double_capacity(&mut self) {
        let capacity = self.buckets.len() * 2;
        self.buckets = self
            .entries
            .values()
            .fold(vec![0; capacity], |mut counts, (k, _)| {
                counts[java_bucket(k, capacity)] += 1;
                counts
            });
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        self.entries.get(self.slots.get(key)?).map(|(_, v)| v)
    }

    pub fn contains_key(&self, key: &str) -> bool {
        self.slots.contains_key(key)
    }

    pub fn remove(&mut self, key: &str) -> Option<Value> {
        let slot = self.slots.remove(key)?;
        let bucket = java_bucket(key, self.buckets.len());
        self.buckets[bucket] -= 1;
        self.entries.remove(&slot).map(|(_, v)| v)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Entries in bucket order; within a bucket Java keeps insertion order.
    pub fn iter_ordered(&self) -> Vec<(&str, &Value)> {
        let mut ordered: Vec<_> = self
            .entries
            .values()
            .map(|(k, v)| (java_bucket(k, self.buckets.len()), k.as_str(), v))
            .collect();
        ordered.sort_by_key(|&(bucket, _, _)| bucket);
        ordered.into_iter().map(|(_, k, v)| (k, v)).collect()
    }

    pub(super) fn entries(&self) -> impl Iterator<Item = (&str, &Value)> {
        self.entries
            .values()
            .map(|(key, value)| (key.as_str(), value))
    }

    pub(super) fn take_values(&mut self) -> Vec<Value> {
        self.slots.clear();
        std::mem::take(&mut self.entries)
            .into_values()
            .map(|(_, v)| v)
            .collect()
    }
}

fn java_bucket(key: &str, capacity: usize) -> usize {
    let hash = key
        .encode_utf16()
        .fold(0u32, |h, unit| h.wrapping_mul(31).wrapping_add(unit as u32));
    ((hash ^ (hash >> 16)) as usize) & (capacity - 1)
}
