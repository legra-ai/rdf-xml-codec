//! The base IRI in force, and resolution against it.

use std::sync::Arc;

use iri_rfc3987::{Iri, IriRef};

use crate::Error;

/// The base IRI of an element without its fragment, shared by every element
/// that inherits it, or none.
#[derive(Clone)]
pub(crate) struct Base {
    iri: Option<Arc<Iri<String>>>,
    /// The most bytes that an IRI may have.
    longest: usize,
}

impl Base {
    /// The base that `iri` gives: `iri` without its fragment.
    fn of(iri: Iri<String>, longest: usize) -> Result<Self, Error> {
        let iri = match iri.as_str().split_once('#') {
            Some((fragment_free, _)) => Iri::parse_owned(fragment_free.to_owned())
                .map_err(|_| Error::Syntax("invalid base IRI"))?,
            None => iri,
        };
        Ok(Self {
            iri: Some(Arc::new(iri)),
            longest,
        })
    }

    /// The base of an element with this one around it that states `reference`:
    /// this one itself if it is the same.
    pub(crate) fn inner(&self, reference: &str) -> Result<Self, Error> {
        let inner = Self::of(self.resolve(reference)?, self.longest)?;
        Ok(if inner.is_same(self) {
            self.clone()
        } else {
            inner
        })
    }

    /// The bytes that this base takes in an element with `outer` around it.
    pub(crate) fn added_to(&self, outer: &Self) -> usize {
        match (&self.iri, &outer.iri) {
            (Some(iri), Some(shared)) if Arc::ptr_eq(iri, shared) => 0,
            (Some(iri), _) => iri.as_str().len(),
            (None, _) => 0,
        }
    }

    /// The base of a document that the caller gave none, or `base`. No IRI in
    /// the document may resolve to more than `longest` bytes.
    pub(crate) fn of_document(base: Option<Iri<String>>, longest: usize) -> Self {
        base.map_or(Self { iri: None, longest }, |base| {
            Self::of(base, longest).expect("an IRI without its fragment is an IRI")
        })
    }

    /// Whether both are the same base. A shared one is not compared.
    pub(crate) fn is_same(&self, other: &Self) -> bool {
        match (&self.iri, &other.iri) {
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
    /// [`Error::RelativeIri`] for a relative reference when there is no base,
    /// and [`Error::IriLimit`] for an IRI that is too long.
    pub(crate) fn resolve(&self, reference: &str) -> Result<Iri<String>, Error> {
        match Iri::parse(reference) {
            Ok(absolute) => {
                self.check_length(reference.len())?;
                Ok(absolute.to_owned())
            }
            Err(_) => self.resolve_relative(reference),
        }
    }

    fn resolve_relative(&self, reference: &str) -> Result<Iri<String>, Error> {
        let parsed =
            IriRef::parse(reference).map_err(|_| Error::Syntax("invalid IRI reference"))?;
        let Some(base) = &self.iri else {
            return Err(Error::RelativeIri {
                reference: reference.into(),
            });
        };
        // The two are no longer than `longest` each, so what is made here for
        // a moment is bounded also when it turns out to be too long.
        let resolved = parsed
            .resolve_against(&**base)
            .map_err(|_| Error::Syntax("IRI reference could not be resolved"))?;
        self.check_length(resolved.as_str().len())?;
        // Dot segments leave a part of the buffer unused.
        if resolved.capacity() > resolved.as_str().len() {
            return Ok(resolved.to_owned());
        }
        Ok(resolved)
    }

    /// Refuse an IRI of `bytes` bytes that is too long.
    #[inline]
    pub(crate) const fn check_length(&self, bytes: usize) -> Result<(), Error> {
        if bytes > self.longest {
            return Err(Error::IriLimit {
                limit: self.longest,
            });
        }
        Ok(())
    }
}
