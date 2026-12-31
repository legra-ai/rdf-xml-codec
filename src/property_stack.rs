//! The state of the open property elements, kept apart from the frames.

use std::collections::BTreeMap;

use iri_rfc3987::Iri;

use crate::context::Context;
use crate::frame::{Property, PropertyValue, StatementIdentity};

/// Open property elements, innermost last.
///
/// Each [`Frame::Property`](crate::frame::Frame::Property) frame owns the
/// innermost entry. Keeping the entries in one reused list means opening a
/// property element allocates nothing once the list has reached the
/// document's property nesting.
pub(crate) struct PropertyStack {
    // bounded: one entry per property nesting level reached, at most the element depth limit.
    entries: Vec<Property>,
    /// The open entries, a prefix of `entries`; the rest are closed and
    /// wait for reuse.
    open: usize,
}

impl PropertyStack {
    /// Room for a property holding a nested node's property, the most
    /// common nesting.
    pub(crate) fn new() -> Self {
        Self {
            entries: Vec::with_capacity(2),
            open: 0,
        }
    }

    /// Entries whose allocation is worth keeping for another document.
    pub(crate) const KEPT_ENTRIES: usize = 4;

    /// No entries, in this allocation unless it grew large.
    pub(crate) fn emptied(mut self) -> Self {
        self.entries.clear();
        self.entries.shrink_to(Self::KEPT_ENTRIES);
        self.open = 0;
        self
    }

    /// Open the entry of a new innermost property element, reusing a
    /// closed entry when one is left at this depth.
    #[inline]
    pub(crate) fn open(
        &mut self,
        identity: StatementIdentity,
        predicate: Iri<String>,
        context: Option<Context>,
        value: PropertyValue,
        attributes: BTreeMap<Iri<String>, String>,
    ) {
        match self.entries.get_mut(self.open) {
            Some(entry) => entry.reopen(identity, predicate, context, value, attributes),
            None => {
                self.entries.reserve_exact(1);
                self.entries.push(Property::new(
                    identity, predicate, context, value, attributes,
                ));
            }
        }
        self.open += 1;
    }

    /// Close the innermost entry and lend it out so its parts are taken in
    /// place, as [`Property`] describes.
    pub(crate) fn close(&mut self) -> &mut Property {
        self.open = self
            .open
            .checked_sub(1)
            .expect("a property frame owns an entry");
        // The entry that closed inside this one is not looked at any more.
        if let Some(inner) = self.entries.get_mut(self.open + 1) {
            inner.context = None;
        }
        &mut self.entries[self.open]
    }

    /// The entry that [`Self::close`] closed last, before another opens.
    pub(crate) fn closed(&self) -> &Property {
        &self.entries[self.open]
    }

    pub(crate) fn closed_mut(&mut self) -> &mut Property {
        &mut self.entries[self.open]
    }

    pub(crate) fn innermost(&mut self) -> &mut Property {
        let innermost = self
            .open
            .checked_sub(1)
            .expect("a property frame owns an entry");
        &mut self.entries[innermost]
    }

    pub(crate) fn last(&self) -> Option<&Property> {
        self.entries[..self.open].last()
    }
}
