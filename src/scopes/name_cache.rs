//! Expanded prefixed names, reused while the namespace bindings are unchanged.

use crate::xml_name::ExpandedName;

/// Distinct prefixed names remembered between namespace changes.
const CAPACITY: usize = 32;
/// Pointers to entries that the list grows by.
const GROWTH: usize = 4;

/// Prefixed XML names already validated and expanded under the current
/// bindings, so a repeated name is neither re-validated nor re-parsed.
///
/// An entry is keyed by the name as written: while the bindings are
/// unchanged, the same prefixed name always has the same expansion. Every
/// change to the in-scope bindings inside a document clears the cache. A
/// lookup compares a hash of the written name before its bytes.
#[derive(Default)]
pub(super) struct NameCache {
    // bounded: at most CAPACITY entries and `max_bytes`; a full cache stops
    // remembering.
    // Each entry is boxed so that growing the list moves pointers only and
    // never holds two copies of every entry at once.
    #[expect(
        clippy::vec_box,
        reason = "boxed entries keep growth from copying every entry"
    )]
    entries: Vec<Box<Entry>>,
    /// Heap bytes the entries hold, without the pointers to them.
    entry_bytes: usize,
    /// Heap bytes the cache may hold.
    max_bytes: usize,
}

struct Entry {
    key: WrittenName,
    name: ExpandedName,
}

impl Entry {
    /// Heap bytes of one entry: the entry itself and its two texts.
    fn heap_bytes(text: &str, name: &ExpandedName) -> usize {
        size_of::<Self>() + text.len() + name.len()
    }
}

/// A prefixed name as written in a start tag, with its hash.
struct WrittenName {
    hash: u64,
    // bounded: one XML name, capped by the per-event input budget.
    text: Box<str>,
}

impl WrittenName {
    /// The length mixed with the first and last eight bytes: the hash only
    /// filters candidates before their bytes are compared, and prefixed
    /// names differ in their prefix or local-name ends.
    fn hash(text: &str) -> u64 {
        let bytes = text.as_bytes();
        let (head, tail) = match bytes.first_chunk::<8>().zip(bytes.last_chunk::<8>()) {
            Some((head, tail)) => (u64::from_le_bytes(*head), u64::from_le_bytes(*tail)),
            // Short names fold in byte by byte; fixed-size loads above need
            // no copy call.
            None => {
                let word = bytes
                    .iter()
                    .fold(0, |word: u64, &byte| word << 8 | u64::from(byte));
                (word, word)
            }
        };
        (head ^ tail.rotate_left(29) ^ bytes.len() as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
    }

    fn is(&self, hash: u64, text: &str) -> bool {
        self.hash == hash && *self.text == *text
    }
}

impl NameCache {
    /// This cache, holding at most `max_bytes` heap bytes from now on; it
    /// forgets everything if it holds more.
    pub(super) fn limited(self, max_bytes: usize) -> Self {
        let held = self.entry_bytes + self.entries.capacity() * size_of::<Box<Entry>>();
        if held > max_bytes {
            return Self {
                max_bytes,
                ..Self::default()
            };
        }
        Self { max_bytes, ..self }
    }

    /// Keep the names for which `keep` accepts the prefix, the local name
    /// and the expansion.
    pub(super) fn retain(&mut self, keep: impl Fn(&str, &str, &ExpandedName) -> bool) {
        self.entries.retain(|entry| {
            let text = &*entry.key.text;
            text.split_once(':')
                .is_some_and(|(prefix, local)| keep(prefix, local, &entry.name))
        });
        self.entry_bytes = self
            .entries
            .iter()
            .map(|entry| Entry::heap_bytes(&entry.key.text, &entry.name))
            .sum();
    }

    /// The entry for the prefixed name written as `text`.
    pub(super) fn position(&self, text: &str) -> Option<usize> {
        let hash = WrittenName::hash(text);
        self.entries
            .iter()
            .position(|entry| entry.key.is(hash, text))
    }

    pub(super) fn at(&self, index: usize) -> &ExpandedName {
        &self.entries[index].name
    }

    /// Remember the expansion of the name written as `text` and return its
    /// index, or `None` once full.
    pub(super) fn insert(&mut self, text: &str, name: &ExpandedName) -> Option<usize> {
        let count = self.entries.len();
        let entry_bytes = self.entry_bytes + Entry::heap_bytes(text, name);
        let capacity = match self.entries.capacity() {
            full if full == count => count + GROWTH,
            capacity => capacity,
        };
        let pointers = capacity * size_of::<Box<Entry>>();
        if count == CAPACITY || entry_bytes + pointers > self.max_bytes {
            return None;
        }
        self.entry_bytes = entry_bytes;
        let key = WrittenName {
            hash: WrittenName::hash(text),
            text: text.into(),
        };
        self.entries.reserve_exact(capacity - count);
        self.entries.push(Box::new(Entry {
            key,
            name: name.clone(),
        }));
        Some(count)
    }

    pub(super) fn clear(&mut self) {
        self.entries.clear();
        self.entry_bytes = 0;
    }
}
