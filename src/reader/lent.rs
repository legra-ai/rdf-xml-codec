//! The handle a pull lends: the triple stays in the reader until it is read.

use borrow_or_share::Bos;
use rdf_structural_model::{BlankNodeId, BlankNodeOrigin, Triple};

use crate::document::Document;
use crate::terms::blank_origin;

/// One triple lent by [`super::RdfXmlReader::lend_triple`], valid until the
/// next pull.
///
/// The handle is a reference; [`LentTriple::triple`] views the terms as
/// borrowed model values, built only when asked for.
#[derive(Clone, Copy)]
pub struct LentTriple<'a> {
    document: &'a Document,
}

impl<'a> LentTriple<'a> {
    pub(super) const fn new(document: &'a Document) -> Self {
        Self { document }
    }

    /// The triple as borrowed model values.
    #[must_use]
    pub fn triple(&self) -> Triple<&'a str> {
        self.document.lent()
    }

    /// Whether the document labelled `blank`, a node of this triple, or its
    /// syntax implied it. See [`super::RdfXmlReader::blank_node_origin`].
    pub fn blank_node_origin<T>(&self, blank: &BlankNodeId<T>) -> BlankNodeOrigin
    where
        T: Bos<str> + AsRef<str>,
    {
        blank_origin(blank.label())
    }
}
