//! The namespace prefixes a document declares, kept on request.

use std::collections::HashSet;

use iri_namespace::PrefixLabel;
use iri_rfc3987::IriRef;

use crate::Error;

/// The first binding of every prefix of one document, in document order.
///
/// RDF/XML may bind a prefix again on an inner element. A consumer that
/// writes the document's prefixes once, on the document element, can keep
/// one binding for each; this keeps the first.
pub(crate) struct DeclaredPrefixes {
    // bounded: labels and namespaces are capped by `limit` bytes.
    bindings: Vec<(PrefixLabel<String>, IriRef<String>)>,
    // bounded: one entry per binding, counted with it.
    labels: HashSet<Box<str>>,
    bytes: usize,
    limit: usize,
}

impl DeclaredPrefixes {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            bindings: Vec::new(),
            labels: HashSet::new(),
            bytes: 0,
            limit,
        }
    }

    /// Keep `label` unless the document bound it before.
    pub(super) fn record(
        &mut self,
        label: &PrefixLabel<String>,
        namespace: &IriRef<String>,
    ) -> Result<(), Error> {
        let text = label.as_str();
        if text == "xml" || self.labels.contains(text) {
            return Ok(());
        }
        // The label is held twice.
        let size = Self::ENTRY + 2 * text.len() + namespace.as_str().len();
        if size > self.limit - self.bytes {
            return Err(Error::PrefixLimit { limit: self.limit });
        }
        self.bytes += size;
        self.labels.insert(text.into());
        self.bindings.push((label.clone(), namespace.clone()));
        Ok(())
    }

    /// The fixed part of one binding in both collections.
    const ENTRY: usize = size_of::<(PrefixLabel<String>, IriRef<String>)>() + size_of::<Box<str>>();

    pub(crate) fn iter(&self) -> impl Iterator<Item = (&PrefixLabel<String>, &IriRef<String>)> {
        self.bindings
            .iter()
            .map(|(label, namespace)| (label, namespace))
    }
}
