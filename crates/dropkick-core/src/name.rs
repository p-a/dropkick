//! Interned identifiers. Equal names have equal ids, so the evaluator compares and hashes
//! numbers instead of text.
use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt;
use std::hash::{BuildHasherDefault, Hash, Hasher};
use std::rc::Rc;

/// An identifier from the source. Cheap to clone, compare and hash.
#[derive(Clone)]
pub struct Name {
    id: u32,
    text: Rc<str>,
}

/// Number of names, and bytes in their text, at which unused names are first looked for.
const FIRST_PRUNE: usize = 1024;
const FIRST_PRUNE_BYTES: usize = 64 * 1024;

struct Interner {
    /// Hashes untrusted source text, so this keeps the default hasher.
    ids: HashMap<Rc<str>, u32>,
    /// Ids whose names are gone. Reusing them keeps ids small.
    free: Vec<u32>,
    bytes: usize,
    prune_at: usize,
    prune_at_bytes: usize,
}

thread_local! {
    static NAMES: RefCell<Interner> = RefCell::new(Interner {
        ids: HashMap::new(),
        free: Vec::new(),
        bytes: 0,
        prune_at: FIRST_PRUNE,
        prune_at_bytes: FIRST_PRUNE_BYTES,
    });
}

impl Interner {
    fn intern(&mut self, text: &str) -> Name {
        if let Some((text, &id)) = self.ids.get_key_value(text) {
            return Name {
                id,
                text: text.clone(),
            };
        }
        if self.ids.len() >= self.prune_at || self.bytes >= self.prune_at_bytes {
            self.prune();
        }
        // Every id below the number of ids handed out is either in use or free
        let id = self.free.pop().unwrap_or(self.ids.len() as u32);
        let text: Rc<str> = text.into();
        self.bytes += text.len();
        self.ids.insert(text.clone(), id);
        Name { id, text }
    }

    /// Forget names that only this table still holds. Hosts such as the editor and `--watch`
    /// assemble many programs on one thread. Waiting until the table has doubled keeps the
    /// cost per new name constant.
    fn prune(&mut self) {
        let (free, bytes) = (&mut self.free, &mut self.bytes);
        self.ids.retain(|text, &mut id| {
            let used = Rc::strong_count(text) > 1;
            if !used {
                free.push(id);
                *bytes -= text.len();
            }
            used
        });
        // The lowest id is reused first, because tables are indexed by id
        free.sort_unstable_by_key(|&id| std::cmp::Reverse(id));
        self.prune_at = FIRST_PRUNE.max(2 * self.ids.len());
        self.prune_at_bytes = FIRST_PRUNE_BYTES.max(2 * self.bytes);
        self.ids.shrink_to(self.prune_at);
    }
}

impl Name {
    pub fn new(text: &str) -> Self {
        NAMES.with_borrow_mut(|names| names.intern(text))
    }

    /// The name with this text if there is one. Text made by a script need not become a name.
    pub(crate) fn find(text: &str) -> Option<Self> {
        NAMES.with_borrow(|names| {
            names.ids.get_key_value(text).map(|(text, &id)| Self {
                id,
                text: text.clone(),
            })
        })
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// A small number that no other name has while this one exists.
    pub(crate) fn index(&self) -> usize {
        self.id as usize
    }
}

impl std::ops::Deref for Name {
    type Target = str;

    fn deref(&self) -> &str {
        &self.text
    }
}

impl PartialEq for Name {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for Name {}

impl Hash for Name {
    fn hash<H: Hasher>(&self, state: &mut H) {
        state.write_u32(self.id);
    }
}

impl fmt::Debug for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.text, f)
    }
}

impl fmt::Display for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.text, f)
    }
}

impl From<&str> for Name {
    fn from(text: &str) -> Self {
        Self::new(text)
    }
}

impl From<String> for Name {
    fn from(text: String) -> Self {
        Self::new(&text)
    }
}

/// Ids are distinct small numbers that a source file cannot choose freely, so one
/// multiplication spreads them well enough.
#[derive(Default)]
pub(crate) struct IdHasher(u64);

impl Hasher for IdHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, _: &[u8]) {
        unreachable!("a name hashes only its id")
    }

    fn write_usize(&mut self, id: usize) {
        // The lowest bits of an address are always 0
        self.0 = (id as u64 >> 3).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }

    fn write_u32(&mut self, id: u32) {
        self.0 = u64::from(id).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }
}

/// For keys that are spread like the ids of names, such as addresses.
pub(crate) type IdMap<K, V> = HashMap<K, V, BuildHasherDefault<IdHasher>>;
pub(crate) type NameMap<V> = HashMap<Name, V, BuildHasherDefault<IdHasher>>;

#[cfg(test)]
mod tests {
    use super::*;

    fn table_size() -> usize {
        NAMES.with_borrow(|names| names.ids.len())
    }

    #[test]
    fn equal_text_gives_equal_names() {
        assert_eq!(Name::new("loop"), Name::from("loop".to_string()));
        assert_ne!(Name::new("loop"), Name::new("Loop"));
        assert_eq!(Name::new("å").as_str(), "å");
    }

    #[test]
    fn long_names_are_forgotten_before_there_are_many() {
        (0..200).for_each(|i| drop(Name::new(&format!("{i}{}", "x".repeat(100_000)))));
        assert!(NAMES.with_borrow(|names| names.bytes) <= FIRST_PRUNE_BYTES + 100_003);
    }

    #[test]
    fn unused_names_are_forgotten_and_ids_stay_distinct() {
        let kept: Vec<Name> = (0..500).map(|i| Name::new(&format!("kept{i}"))).collect();
        let highest = (0..100_000)
            .map(|i| Name::new(&format!("dropped{i}")).index())
            .max()
            .unwrap();
        assert!(table_size() <= 2 * FIRST_PRUNE);
        assert!(highest <= 2 * FIRST_PRUNE);

        // More names than the table held, so that every free id is handed out again
        let new: Vec<Name> = (0..5000).map(|i| Name::new(&format!("new{i}"))).collect();
        let ids: std::collections::HashSet<_> = kept.iter().chain(&new).map(Name::index).collect();
        assert_eq!(ids.len(), kept.len() + new.len());
        assert!(kept
            .iter()
            .enumerate()
            .all(|(i, name)| *name == Name::new(&format!("kept{i}"))));
    }
}
