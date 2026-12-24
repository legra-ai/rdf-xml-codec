//! Borrowed triples.

use rdf_structural_model::Triple;

use super::{BlankNodeView, IriView, LiteralView};

/// A borrowed subject.
#[derive(Clone, Copy, Debug)]
pub enum SubjectView<'a> {
    Iri(IriView<'a>),
    BlankNode(BlankNodeView<'a>),
}

/// A borrowed object.
#[derive(Clone, Copy, Debug)]
pub enum ObjectView<'a> {
    Iri(IriView<'a>),
    BlankNode(BlankNodeView<'a>),
    Literal(LiteralView<'a>),
    /// An RDF 1.2 triple term.
    Triple(NestedView<'a>),
}

/// A borrowed triple.
#[derive(Clone, Copy, Debug)]
pub struct TripleView<'a> {
    pub(crate) subject: SubjectView<'a>,
    pub(crate) predicate: IriView<'a>,
    pub(crate) object: ObjectView<'a>,
}

impl<'a> TripleView<'a> {
    #[must_use]
    pub const fn new(
        subject: SubjectView<'a>,
        predicate: IriView<'a>,
        object: ObjectView<'a>,
    ) -> Self {
        Self {
            subject,
            predicate,
            object,
        }
    }
}

/// A borrowed triple term: a [`TripleView`] or a structural triple, viewed
/// one nesting level at a time so that no level is allocated.
#[derive(Clone, Copy, Debug)]
pub struct NestedView<'a>(pub(super) Nested<'a>);

#[derive(Clone, Copy, Debug)]
pub(super) enum Nested<'a> {
    View(&'a TripleView<'a>),
    Owned(&'a Triple<String>),
    Lent(&'a Triple<&'a str>),
}

impl<'a> NestedView<'a> {
    /// The triple itself, whose object may nest further.
    #[must_use]
    pub fn triple(self) -> TripleView<'a> {
        match self.0 {
            Nested::View(triple) => *triple,
            Nested::Owned(triple) => triple.into(),
            Nested::Lent(triple) => triple.into(),
        }
    }
}

impl<'a> From<&'a TripleView<'a>> for NestedView<'a> {
    fn from(triple: &'a TripleView<'a>) -> Self {
        Self(Nested::View(triple))
    }
}
