//! Expanded prefixed names, reused while the namespace bindings are unchanged.

use crate::xml_name::ExpandedName;

/// Distinct prefixed names remembered between namespace changes.
const CAPACITY: usize = 32;

/// Prefixed XML names already validated and expanded under the current
/// bindings, so a repeated name is neither re-validated nor re-parsed.
///
/// An entry is keyed by the name as written: while the bindings are
/// unchanged, the same prefixed name always has the same expansion. Every
/// change to the in-scope bindings clears the cache. A lookup compares a
/// hash of the written name before its bytes.
#[derive(Default)]
pub(super) struct NameCache {
    // bounded: at most CAPACITY entries; a full cache stops remembering.
    // Each entry is boxed so that growing the list moves pointers only and
    // never holds two copies of every entry at once.
    #[expect(
        clippy::vec_box,
        reason = "boxed entries keep growth from copying every entry"
    )]
    entries: Vec<Box<Entry>>,
}

struct Entry {
    key: WrittenName,
    name: ExpandedName,
}

/// A prefixed name as written in a start tag, with its hash.
struct WrittenName {
    hash: u64,
    // bounded: one XML name, capped by the per-event input budget.
    text: Box<str>,
}

impl WrittenName {
    /// FNV-1a over the name's bytes: names are short, and the hash only
    /// filters candidates before their bytes are compared.
    fn hash(text: &str) -> u64 {
        text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        })
    }

    fn is(&self, hash: u64, text: &str) -> bool {
        self.hash == hash && *self.text == *text
    }
}

impl NameCache {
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
    pub(super) fn insert(&mut self, text: &str, name: ExpandedName) -> Option<usize> {
        if self.entries.len() == CAPACITY {
            return None;
        }
        let key = WrittenName {
            hash: WrittenName::hash(text),
            text: text.into(),
        };
        self.entries.reserve_exact(1);
        self.entries.push(Box::new(Entry { key, name }));
        Some(self.entries.len() - 1)
    }

    pub(super) fn clear(&mut self) {
        self.entries.clear();
    }
}
