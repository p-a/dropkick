//! Bucket ordering for KickAssembler-compatible Hashtable iteration.
use super::Value;
use std::borrow::Cow;
use std::collections::{hash_map::Entry, HashMap};

#[derive(Debug, Clone)]
struct Item {
    value: Value,
    hash: u32,
    order: u64,
}

/// Lookups use Rust's hash table. Only keys() needs Java's bucket and insertion order.
#[derive(Debug, Clone)]
pub struct JavaMap {
    entries: HashMap<String, Item>,
    next_slot: u64,
    /// Number of entries in each Java bucket.
    buckets: Vec<u32>,
}

impl Default for JavaMap {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
            next_slot: 0,
            buckets: vec![0; 16],
        }
    }
}

impl JavaMap {
    /// Returns the value that was replaced, so the caller can drop it after releasing the map.
    pub fn insert(&mut self, key: String, value: Value) -> Option<Value> {
        let slot = match self.entries.entry(key) {
            Entry::Occupied(mut entry) => {
                return Some(std::mem::replace(&mut entry.get_mut().value, value));
            }
            Entry::Vacant(slot) => slot,
        };
        let hash = java_hash(slot.key());
        let bucket = hash as usize & (self.buckets.len() - 1);
        self.buckets[bucket] += 1;
        slot.insert(Item {
            value,
            hash,
            order: self.next_slot,
        });
        self.next_slot += 1;
        // Java also grows a small table when many keys end up in one bucket.
        if (self.buckets[bucket] > 8 && self.buckets.len() < 64)
            || self.entries.len() > self.buckets.len() / 4 * 3
        {
            let capacity = self.buckets.len() * 2;
            self.buckets = vec![0; capacity];
            for item in self.entries.values() {
                self.buckets[item.hash as usize & (capacity - 1)] += 1;
            }
        }
        None
    }

    /// Like `insert`, but only copies the key if it is new.
    pub fn put(&mut self, key: Cow<'_, str>, value: Value) -> Option<Value> {
        match self.entries.get_mut(&*key) {
            Some(item) => Some(std::mem::replace(&mut item.value, value)),
            None => self.insert(key.into_owned(), value),
        }
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        self.entries.get(key).map(|item| &item.value)
    }

    pub fn contains_key(&self, key: &str) -> bool {
        self.entries.contains_key(key)
    }

    pub fn remove(&mut self, key: &str) -> Option<Value> {
        let item = self.entries.remove(key)?;
        let bucket = item.hash as usize & (self.buckets.len() - 1);
        self.buckets[bucket] -= 1;
        Some(item.value)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Replacing a value keeps its place. Reinserting a removed key gives it a new place.
    pub fn iter_ordered(&self) -> Vec<(&str, &Value)> {
        let mut ordered: Vec<_> = self.entries.iter().collect();
        let mask = self.buckets.len() - 1;
        ordered.sort_unstable_by_key(|(_, item)| (item.hash as usize & mask, item.order));
        ordered
            .into_iter()
            .map(|(key, item)| (key.as_str(), &item.value))
            .collect()
    }

    pub(super) fn entries(&self) -> impl Iterator<Item = (&str, &Value)> {
        self.entries
            .iter()
            .map(|(key, item)| (key.as_str(), &item.value))
    }

    pub(super) fn take_values(&mut self) -> Vec<Value> {
        std::mem::take(&mut self.entries)
            .into_values()
            .map(|item| item.value)
            .collect()
    }
}

fn java_hash(key: &str) -> u32 {
    let hash = key
        .encode_utf16()
        .fold(0u32, |h, unit| h.wrapping_mul(31).wrapping_add(unit as u32));
    hash ^ (hash >> 16)
}
