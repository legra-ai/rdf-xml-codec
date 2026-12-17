//! Expanded prefixed names, reused while the namespace bindings are unchanged.

use crate::xml_name::ExpandedName;

/// Distinct prefixed names remembered between namespace changes.
const CAPACITY: usize = 32;

/// Prefixed XML names already validated and expanded under the current
/// bindings, so a repeated name is neither re-validated nor re-parsed.
///
/// An entry records the declaration its prefix resolved to instead of the
/// name as written: the prefix is that declaration's label and the local
/// name is the expansion's suffix. Every change to the in-scope bindings
/// clears the cache, so the recorded declarations stay valid.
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
    name: ExpandedName,
    /// The index of the declaration the prefix resolved to; it shares the
    /// padding after the name's 32-bit local offset.
    declaration: u32,
}

impl NameCache {
    /// The entry for `local` under the declaration that `prefix_is` accepts.
    pub(super) fn position(&self, local: &str, prefix_is: impl Fn(usize) -> bool) -> Option<usize> {
        self.entries
            .iter()
            .position(|entry| entry.name.local() == local && prefix_is(entry.declaration as usize))
    }

    pub(super) fn at(&self, index: usize) -> &ExpandedName {
        &self.entries[index].name
    }

    /// Remember `name` and return its index, or `None` once full.
    pub(super) fn insert(&mut self, name: ExpandedName, declaration: usize) -> Option<usize> {
        if self.entries.len() == CAPACITY {
            return None;
        }
        // A declaration index beyond 32 bits is simply not remembered.
        let declaration = u32::try_from(declaration).ok()?;
        self.entries.reserve_exact(1);
        self.entries.push(Box::new(Entry { name, declaration }));
        Some(self.entries.len() - 1)
    }

    pub(super) fn clear(&mut self) {
        self.entries.clear();
    }
}
