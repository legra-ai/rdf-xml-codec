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
    first_comment: Option<DocumentPosition>,
    first_instruction: Option<DocumentPosition>,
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
        let (count, first) = match omission {
            Omission::Comment => (&mut self.comments, &mut self.first_comment),
            Omission::Instruction => (&mut self.instructions, &mut self.first_instruction),
        };
        *count += 1;
        first.get_or_insert(position);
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
        match (self.first_comment, self.first_instruction) {
            (Some(comment), Some(instruction))
                if instruction.byte_offset() < comment.byte_offset() =>
            {
                Some(instruction)
            }
            (Some(comment), _) => Some(comment),
            (None, instruction) => instruction,
        }
    }

    /// Where the first processing instruction starts.
    #[must_use]
    pub const fn first_instruction(self) -> Option<DocumentPosition> {
        self.first_instruction
    }
}
