//! The number of a top-level node element in its document.

/// Which top-level node element of the document a triple came from, counted
/// from zero in document order.
///
/// That is a child of `rdf:RDF`, or the document element itself. All triples
/// that anything inside it stands for have its ordinal. A blank node that
/// the document's syntax implied occurs only in triples of one ordinal, so a
/// consumer that keeps such nodes together with what they describe knows
/// when it has seen all of one. Some ordinals may have no triple.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeOrdinal(u64);

impl NodeOrdinal {
    /// The ordinal of the node element started last, of `started` so far.
    pub(crate) const fn latest(started: u64) -> Self {
        Self(started.saturating_sub(1))
    }

    /// The ordinal as a number; the first node element has 0.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}
