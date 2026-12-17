//! Expanded prefixed names, reused while the namespace bindings are unchanged.

use crate::xml_name::ExpandedName;

/// Distinct prefixed names remembered between namespace changes.
const CAPACITY: usize = 32;

/// Prefixed XML names already validated and expanded under the current
/// bindings, so a repeated name is neither re-validated nor re-parsed.
///
/// Every change to the in-scope bindings clears the cache.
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

/// One prefixed name as written and its expansion.
struct Entry {
    qualified: Box<str>,
    name: ExpandedName,
}

impl NameCache {
    pub(super) fn position(&self, qualified: &str) -> Option<usize> {
        self.entries
            .iter()
            .position(|entry| entry.qualified.as_ref() == qualified)
    }

    pub(super) fn at(&self, index: usize) -> &ExpandedName {
        &self.entries[index].name
    }

    /// Remember `name` and return its index, or `None` once full.
    pub(super) fn insert(&mut self, qualified: &str, name: ExpandedName) -> Option<usize> {
        if self.entries.len() == CAPACITY {
            return None;
        }
        self.entries.push(Box::new(Entry {
            qualified: qualified.into(),
            name,
        }));
        Some(self.entries.len() - 1)
    }

    pub(super) fn clear(&mut self) {
        self.entries.clear();
    }
}
