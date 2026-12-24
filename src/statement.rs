//! A triple on its way to the caller.

use rdf_structural_model::{DatatypeOrigin, Term, Triple};

/// A triple, and how its literal got its datatype: the literal that is its
/// object, or the object of its innermost triple term.
pub(crate) struct Statement {
    pub(crate) triple: Triple,
    /// `None` without a literal.
    pub(crate) datatype: Option<DatatypeOrigin>,
}

impl Statement {
    /// A triple about a resource, not a literal.
    pub(crate) fn resource(triple: Triple) -> Self {
        debug_assert!(matches!(triple.object(), Term::Iri(_) | Term::BlankNode(_)));
        Self {
            triple,
            datatype: None,
        }
    }

    /// A triple with a literal that has no `rdf:datatype`.
    pub(crate) const fn implied(triple: Triple) -> Self {
        Self {
            triple,
            datatype: Some(DatatypeOrigin::Implied),
        }
    }
}
