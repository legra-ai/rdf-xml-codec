//! Reuse of the most recently resolved `rdf:datatype` IRI.

use std::sync::Arc;

use iri_rfc3987::Iri;

use crate::Error;
use crate::terms::resolve;

/// Documents usually repeat a handful of datatypes; remembering the last
/// one resolves each repetition without parsing the reference again.
#[derive(Default)]
pub(crate) struct LastDatatype {
    entry: Option<Entry>,
}

struct Entry {
    reference: Box<str>,
    base: Arc<Iri<String>>,
    resolved: Iri<String>,
}

impl LastDatatype {
    /// Resolve `reference` against `base`, reusing the previous result when
    /// both are unchanged.
    pub(crate) fn resolve(
        &mut self,
        reference: &str,
        base: &Arc<Iri<String>>,
    ) -> Result<Iri<String>, Error> {
        if let Some(entry) = &self.entry
            && entry.reference.as_ref() == reference
            && (Arc::ptr_eq(&entry.base, base) || entry.base == *base)
        {
            return Ok(entry.resolved.clone());
        }
        let resolved = resolve(reference, base)?;
        self.entry = Some(Entry {
            reference: reference.into(),
            base: Arc::clone(base),
            resolved: resolved.clone(),
        });
        Ok(resolved)
    }
}
