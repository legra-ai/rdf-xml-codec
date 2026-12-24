//! Reading comments with what they belong to.

use std::num::NonZeroUsize;

use rdf_canonical_form::{Comment, DocumentPlace};

use super::{Omission, RdfXmlReader};
use crate::Error;

impl<R> RdfXmlReader<R> {
    /// Keep the comments, for [`Self::take_comments`]. Set this before
    /// reading. At most `limit` bytes of them may wait until it is known what
    /// they belong to, or until they are taken; more is
    /// [`Error::CommentLimit`].
    ///
    /// This makes a copy of the terms of every statement, so it costs time.
    #[must_use]
    pub fn with_comments(mut self, limit: NonZeroUsize) -> Self {
        self.document.keep_comments(limit.get());
        self
    }

    /// The comments whose place is known and that were not taken yet. Call it
    /// after every triple, and after the last one; then none is missing.
    ///
    /// A comment with a line of its own belongs to what comes next: a
    /// subject, a statement or a member of a collection, or the end of the
    /// element that it is in. A comment at the end of a line belongs to what
    /// stands there. Comments before `rdf:RDF` belong to the document. A
    /// comment inside a triple term belongs to the statement that has it, and
    /// one inside an XML literal is a part of that literal.
    ///
    /// The terms are those of the triples: a blank node has the same label.
    #[must_use]
    pub fn take_comments(&mut self) -> Vec<(DocumentPlace, Comment)> {
        self.document.take_comments()
    }

    pub(super) fn keep(&mut self, omission: Omission) -> Result<(), Error> {
        match omission {
            Omission::Comment => {
                let position = self.source.position();
                self.document.comment(self.source.event_text(), position)
            }
            Omission::Instruction => Ok(()),
        }
    }
}
