//! [`Names`] — IRIs as XML names.

use std::collections::{BTreeMap, BTreeSet};

use iri_namespace::{NameSyntax, PrefixMap, QNameSplit};
use iri_rfc3987::Iri;

use super::{Form1Error, xml::Xml};
use crate::{ITS, RDF, Syntax, attributes::reserved_rdf_name};

/// The prefixes of a document, and which of them are in use.
#[derive(Debug)]
pub(super) struct Names<'a> {
    rdf: &'a str,
    // bounded: the prefixes that the caller holds.
    declared: Vec<(&'a str, &'a str)>,
    // bounded: one per declared prefix.
    labels: BTreeMap<&'a str, &'a str>,
    // bounded: some of the declared namespaces.
    used: BTreeSet<&'a str>,
}

impl<'a> Names<'a> {
    pub(super) fn new(prefixes: &'a PrefixMap) -> Result<Self, Form1Error> {
        let declared: Vec<_> = prefixes
            .in_block_order()
            .into_iter()
            .filter(|binding| NameSyntax::RdfXml.accepts_prefix(binding.label()))
            .map(|binding| (binding.label().as_str(), binding.namespace().as_str()))
            .collect();
        let mut labels = BTreeMap::new();
        for (label, namespace) in &declared {
            // The first one in block order counts.
            labels.entry(*namespace).or_insert(*label);
        }
        let rdf = labels.get(RDF).ok_or_else(|| Self::no_prefix(RDF))?;
        Ok(Self {
            rdf,
            declared,
            labels,
            used: BTreeSet::from([RDF]),
        })
    }

    /// Where an IRI splits into a namespace and an XML name. The name is as
    /// long as it can be, which is what follows the last `#` or `/` if that is
    /// a name.
    pub(super) fn split(iri: &str) -> Option<(&str, &str)> {
        QNameSplit::of(iri).map(|split| (split.namespace(), split.local()))
    }

    /// A name of the RDF namespace.
    pub(super) fn rdf(&self, local: &str) -> String {
        format!("{}:{local}", self.rdf)
    }

    /// Append an attribute of the RDF namespace to `tag`.
    pub(super) fn reference(
        &self,
        tag: &mut String,
        attribute: &str,
        value: &str,
    ) -> Result<(), Form1Error> {
        Xml::append(tag, &self.rdf(attribute), value)
    }

    /// The prefix of the ITS namespace, if the document uses it.
    pub(super) fn its(&self) -> Option<&'a str> {
        self.labels.get(ITS).copied()
    }

    /// The prefix for `namespace`, which is then in use.
    pub(super) fn prefix(&mut self, namespace: &str) -> Result<&'a str, Form1Error> {
        let Some((namespace, label)) = self.labels.get_key_value(namespace) else {
            return Err(Self::no_prefix(namespace));
        };
        self.used.insert(namespace);
        Ok(label)
    }

    /// The name of a property element.
    pub(super) fn property(&mut self, property: &Iri<String>) -> Result<String, Form1Error> {
        let property = property.as_str();
        let Some((namespace, local)) = Self::split(property) else {
            let property = property.to_owned();
            return Err(Form1Error::UnnamedProperty { property });
        };
        if namespace == RDF && Self::is_reserved(local) {
            let property = property.to_owned();
            return Err(Form1Error::ReservedProperty { property });
        }
        Ok(format!("{}:{local}", self.prefix(namespace)?))
    }

    /// The name of a node element of type `kind`, if it can be one.
    pub(super) fn element(&mut self, kind: &Iri<String>) -> Result<Option<String>, Form1Error> {
        let Some((namespace, local)) = Self::split(kind.as_str()) else {
            return Ok(None);
        };
        if namespace == RDF && Self::is_reserved(local) {
            return Ok(None);
        }
        Ok(Some(format!("{}:{local}", self.prefix(namespace)?)))
    }

    /// The prefixes in use with their namespaces, in block order.
    pub(super) fn used(&self) -> impl Iterator<Item = (&'a str, &'a str)> {
        self.declared.iter().copied().filter(|(label, namespace)| {
            self.used.contains(namespace) && self.labels.get(namespace) == Some(label)
        })
    }

    fn is_reserved(local: &str) -> bool {
        matches!(local, "li" | "Description") || reserved_rdf_name(local, Syntax::Rdf12)
    }

    fn no_prefix(namespace: &str) -> Form1Error {
        Form1Error::NoPrefix {
            namespace: namespace.to_owned(),
        }
    }
}
