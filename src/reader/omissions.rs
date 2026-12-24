//! [`Omissions`] — what a reader leaves out.

use rdf_structural_model::DocumentPosition;

/// The comments and processing instructions that a reader has passed over.
/// They are not part of the graph, so a program that writes the document
/// again loses them. Those in an XML literal are part of the literal, and
/// those in a document type declaration are not counted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Omissions {
    comments: u64,
    instructions: u64,
    first: Option<DocumentPosition>,
}

/// One of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Omission {
    Comment,
    Instruction,
}

impl Omissions {
    #[cold]
    pub(super) fn add(&mut self, omission: Omission, position: DocumentPosition) {
        match omission {
            Omission::Comment => self.comments += 1,
            Omission::Instruction => self.instructions += 1,
        }
        self.first.get_or_insert(position);
    }

    /// The number of comments.
    #[must_use]
    pub const fn comments(self) -> u64 {
        self.comments
    }

    /// The number of processing instructions.
    #[must_use]
    pub const fn instructions(self) -> u64 {
        self.instructions
    }

    /// Where the first of them starts.
    #[must_use]
    pub const fn first(self) -> Option<DocumentPosition> {
        self.first
    }
}
