//! The base IRI in force, and resolution against it.

use std::sync::Arc;

use iri_rfc3987::{Iri, IriRef};

use crate::Error;

/// The base IRI of an element without its fragment, shared by every element
/// that inherits it, or none.
#[derive(Clone, Eq, PartialEq)]
pub(crate) struct Base(Option<Arc<Iri<String>>>);

impl Base {
    /// The base that `iri` gives: `iri` without its fragment.
    pub(crate) fn of(iri: Iri<String>) -> Result<Self, Error> {
        let iri = match iri.as_str().split_once('#') {
            Some((fragment_free, _)) => Iri::parse_owned(fragment_free.to_owned())
                .map_err(|_| Error::Syntax("invalid base IRI"))?,
            None => iri,
        };
        Ok(Self(Some(Arc::new(iri))))
    }

    /// The base of a document that the caller gave none, or `base`.
    pub(crate) fn of_document(base: Option<Iri<String>>) -> Self {
        base.map_or(Self(None), |base| {
            Self::of(base).expect("an IRI without its fragment is an IRI")
        })
    }

    /// Whether both are the same base. A shared one is not compared.
    pub(crate) fn is_same(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Some(one), Some(another)) => Arc::ptr_eq(one, another) || one == another,
            (None, None) => true,
            _ => false,
        }
    }

    /// The IRI that `reference` means here. An absolute IRI is kept as it is
    /// written, dot segments included: RDF compares IRIs by their characters,
    /// so another spelling would be another node.
    ///
    /// # Errors
    ///
    /// [`Error::RelativeIri`] for a relative reference when there is no base.
    pub(crate) fn resolve(&self, reference: &str) -> Result<Iri<String>, Error> {
        match Iri::parse(reference) {
            Ok(absolute) => Ok(absolute.to_owned()),
            Err(_) => self.resolve_relative(reference),
        }
    }

    fn resolve_relative(&self, reference: &str) -> Result<Iri<String>, Error> {
        let parsed =
            IriRef::parse(reference).map_err(|_| Error::Syntax("invalid IRI reference"))?;
        let Some(base) = &self.0 else {
            return Err(Error::RelativeIri {
                reference: reference.into(),
            });
        };
        parsed
            .resolve_against(&**base)
            .map_err(|_| Error::Syntax("IRI reference could not be resolved"))
    }
}
