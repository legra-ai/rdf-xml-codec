//! The prefixes of the document that is written.

use std::collections::BTreeSet;

use iri_namespace::{PrefixLabel, RdfToolkitPrefixes};
use iri_rfc3987::{Iri, IriRef};

use super::DocumentError;

/// The namespaces of the properties of a graph. Each needs a prefix, because a
/// property is an element name.
#[derive(Debug, Clone)]
pub struct PropertyNamespaces {
    // bounded: the bytes are capped by `limit`.
    namespaces: BTreeSet<String>,
    bytes: usize,
    limit: usize,
}

impl PropertyNamespaces {
    /// Keep namespaces of `limit` bytes together.
    #[must_use]
    pub const fn new(limit: usize) -> Self {
        Self {
            namespaces: BTreeSet::new(),
            bytes: 0,
            limit,
        }
    }

    /// Note the namespace of a property of the graph.
    ///
    /// # Errors
    ///
    /// [`DocumentError::Namespaces`] when the limit is reached.
    pub fn observe(&mut self, property: &Iri<String>) -> Result<(), DocumentError> {
        let namespace = RdfToolkitPrefixes::property_namespace(property.as_str());
        let Some(namespace) = namespace else {
            return Ok(());
        };
        if self.namespaces.contains(namespace) {
            return Ok(());
        }
        let bytes = size_of::<String>() + namespace.len();
        if bytes > self.limit - self.bytes {
            return Err(DocumentError::Namespaces { limit: self.limit });
        }
        self.bytes += bytes;
        self.namespaces.insert(namespace.to_owned());
        Ok(())
    }
}

/// Every prefix that a document declares, and the names they give.
#[derive(Debug, Clone)]
pub struct DocumentPrefixes {
    /// In the order of the declarations.
    // bounded: by the limits on declared prefixes and property namespaces.
    bindings: Vec<(PrefixLabel<String>, IriRef<String>)>,
    names: RdfToolkitPrefixes,
}

impl DocumentPrefixes {
    /// The namespaces that get a prefix when the source has none for them.
    const DEFAULTS: [(&str, &str); 4] = [
        ("rdf", Self::RDF),
        ("rdfs", "http://www.w3.org/2000/01/rdf-schema#"),
        ("owl", "http://www.w3.org/2002/07/owl#"),
        ("xs", "http://www.w3.org/2001/XMLSchema#"),
    ];
    pub(super) const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";

    /// Add to the prefixes that are `declared` those that the document needs:
    /// `rdf`, `rdfs`, `owl` and `xs` if nothing is bound to their namespaces,
    /// and `zzzns0001` and so on for the other `properties`.
    ///
    /// # Errors
    ///
    /// [`DocumentError::EntityValue`] for a namespace that no entity can have
    /// as value.
    ///
    /// # Panics
    ///
    /// Never: the labels and the namespaces that are added are valid.
    pub fn new<'a>(
        declared: impl Iterator<Item = (&'a PrefixLabel<String>, &'a IriRef<String>)>,
        properties: &PropertyNamespaces,
    ) -> Result<Self, DocumentError> {
        let mut bindings: Vec<_> = declared
            .map(|(label, namespace)| (label.clone(), namespace.clone()))
            .collect();
        for (label, namespace) in Self::DEFAULTS {
            if !Self::binds(&bindings, namespace) {
                // Another namespace under this label loses it.
                bindings.retain(|(bound, _)| bound.as_str() != label);
                bindings.push(Self::binding(label.to_owned(), namespace));
            }
        }
        let mut number = 0;
        for namespace in &properties.namespaces {
            if Self::binds(&bindings, namespace) {
                continue;
            }
            let label = loop {
                number += 1;
                let label = format!("zzzns{number:04}");
                if !bindings.iter().any(|(bound, _)| bound.as_str() == label) {
                    break label;
                }
            };
            bindings.push(Self::binding(label, namespace));
        }
        bindings.sort_by(|(left, _), (right, _)| {
            left.as_str()
                .encode_utf16()
                .cmp(right.as_str().encode_utf16())
        });
        for (label, namespace) in &bindings {
            if !label.is_default() && namespace.as_str().contains('%') {
                return Err(DocumentError::EntityValue {
                    prefix: label.as_str().to_owned(),
                    namespace: namespace.as_str().to_owned(),
                });
            }
        }
        let names = bindings.iter().cloned().collect();
        Ok(Self { bindings, names })
    }

    /// The prefixes to declare. The layout leaves the default namespace out.
    pub(super) fn declarations(&self) -> impl Iterator<Item = (&str, &str)> {
        self.bindings
            .iter()
            .filter(|(label, _)| !label.is_default())
            .map(|(label, namespace)| (label.as_str(), namespace.as_str()))
    }

    pub(super) const fn names(&self) -> &RdfToolkitPrefixes {
        &self.names
    }

    fn binds(bindings: &[(PrefixLabel<String>, IriRef<String>)], namespace: &str) -> bool {
        bindings
            .iter()
            .any(|(_, bound)| bound.as_str() == namespace)
    }

    fn binding(label: String, namespace: &str) -> (PrefixLabel<String>, IriRef<String>) {
        (
            PrefixLabel::try_new(label).expect("the label is an NCName"),
            IriRef::parse_owned(namespace.to_owned())
                .expect("a part of an IRI up to a separator is a reference"),
        )
    }
}
