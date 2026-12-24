//! Reuse of the most recently resolved `rdf:datatype` IRI.

use iri_rfc3987::Iri;

use crate::Error;
use crate::base::Base;

/// Documents usually repeat a handful of datatypes; remembering the last
/// one resolves each repetition without parsing the reference again.
#[derive(Default)]
pub(crate) struct LastDatatype {
    entry: Option<Entry>,
}

struct Entry {
    reference: Box<str>,
    base: Base,
    resolved: Iri<String>,
}

impl LastDatatype {
    /// Resolve `reference` against `base`, reusing the previous result when
    /// both are unchanged.
    pub(crate) fn resolve(&mut self, reference: &str, base: &Base) -> Result<Iri<String>, Error> {
        if let Some(entry) = &self.entry
            && entry.reference.as_ref() == reference
            && entry.base.is_same(base)
        {
            return Ok(entry.resolved.clone());
        }
        let resolved = base.resolve(reference)?;
        self.entry = Some(Entry {
            reference: reference.into(),
            base: base.clone(),
            resolved: resolved.clone(),
        });
        Ok(resolved)
    }
}
