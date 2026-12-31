//! The base IRI in force, and resolution against it.

use std::sync::Arc;

use iri_rfc3987::{Iri, IriRef};

use crate::Error;

/// How long an IRI may be.
#[derive(Clone, Copy)]
pub(crate) struct IriLimits {
    /// The most bytes of any.
    longest: usize,
    /// The most bytes of one that is longer than it is written.
    resolved: usize,
}

impl IriLimits {
    pub(crate) const fn new(longest: usize, resolved: usize) -> Self {
        Self {
            longest,
            // A higher limit than that for any IRI has no effect.
            resolved: if resolved < longest {
                resolved
            } else {
                longest
            },
        }
    }

    /// Refuse an IRI of `bytes` bytes, written as `written` ones, that is too
    /// long.
    #[inline]
    const fn check(self, bytes: usize, written: usize) -> Result<(), Error> {
        let limit = if bytes > written {
            self.resolved
        } else {
            self.longest
        };
        if bytes > limit {
            return Err(Error::IriLimit { limit });
        }
        Ok(())
    }
}

/// The base IRI of an element without its fragment, shared by every element
/// that inherits it, or none.
#[derive(Clone)]
pub(crate) struct Base {
    iri: Option<Arc<Iri<String>>>,
    limits: IriLimits,
}

impl Base {
    /// The base that `iri` gives: `iri` without its fragment.
    fn of(iri: Iri<String>, limits: IriLimits) -> Result<Self, Error> {
        let iri = match iri.as_str().split_once('#') {
            Some((fragment_free, _)) => Iri::parse_owned(fragment_free.to_owned())
                .map_err(|_| Error::Syntax("invalid base IRI"))?,
            None => iri,
        };
        Ok(Self {
            iri: Some(Arc::new(iri)),
            limits,
        })
    }

    /// The base of an element with this one around it that states `reference`:
    /// this one itself if it is the same.
    pub(crate) fn inner(&self, reference: &str) -> Result<Self, Error> {
        let inner = Self::of(self.resolve(reference)?, self.limits)?;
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

    /// The base of a document that the caller gave none, or `base`. The IRIs
    /// of the document are within `limits`.
    pub(crate) fn of_document(base: Option<Iri<String>>, limits: IriLimits) -> Self {
        base.map_or(Self { iri: None, limits }, |base| {
            Self::of(base, limits).expect("an IRI without its fragment is an IRI")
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
    /// [`Error::BaseLimit`] for one when the base is too long, and
    /// [`Error::IriLimit`] for an IRI that is too long.
    pub(crate) fn resolve(&self, reference: &str) -> Result<Iri<String>, Error> {
        self.resolve_written(reference, reference.len())
    }

    /// [`Self::resolve`] for a reference that the document has as `written`
    /// bytes.
    pub(crate) fn resolve_written(
        &self,
        reference: &str,
        written: usize,
    ) -> Result<Iri<String>, Error> {
        match Iri::parse(reference) {
            Ok(absolute) => {
                self.check_length(reference.len(), written)?;
                Ok(absolute.to_owned())
            }
            Err(_) => self.resolve_relative(reference, written),
        }
    }

    fn resolve_relative(&self, reference: &str, written: usize) -> Result<Iri<String>, Error> {
        let parsed =
            IriRef::parse(reference).map_err(|_| Error::Syntax("invalid IRI reference"))?;
        let Some(base) = &self.iri else {
            return Err(Error::RelativeIri {
                reference: reference.into(),
            });
        };
        // Each reference would read all of the base again, also one that leaves
        // most of it out.
        if self.limits.resolved < self.limits.longest && base.as_str().len() > self.limits.resolved
        {
            return Err(Error::BaseLimit {
                limit: self.limits.resolved,
            });
        }
        // The two are no longer than `longest` each, so what is made here for
        // a moment is bounded also when it turns out to be too long.
        let resolved = parsed
            .resolve_against(&**base)
            .map_err(|_| Error::Syntax("IRI reference could not be resolved"))?;
        self.check_length(resolved.as_str().len(), written)?;
        // Dot segments leave a part of the buffer unused.
        if resolved.capacity() > resolved.as_str().len() {
            return Ok(resolved.to_owned());
        }
        Ok(resolved)
    }

    /// Refuse an IRI of `bytes` bytes, written as `written` ones, that is too
    /// long.
    #[inline]
    pub(crate) const fn check_length(&self, bytes: usize, written: usize) -> Result<(), Error> {
        self.limits.check(bytes, written)
    }
}
