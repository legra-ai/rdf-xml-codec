//! XML qualified names and their expansion to IRIs.

use iri_namespace::LocalGrammar;
use iri_rfc3987::Iri;
use quick_xml::name::QName;

use crate::Error;

/// The lexical parts of an XML qualified name, each a validated `NCName`.
#[derive(Clone, Copy)]
pub(crate) struct QualifiedName<'a> {
    prefix: Option<&'a str>,
    local: &'a str,
}

impl<'a> QualifiedName<'a> {
    pub(crate) fn parse(name: QName<'a>) -> Result<Self, Error> {
        let text: &'a str = name.0;
        let (prefix, local) = match text.split_once(':') {
            Some((prefix, local)) => (Some(prefix), local),
            None => (None, text),
        };
        let valid = prefix.is_none_or(|prefix| LocalGrammar::NcName.validate(prefix).is_ok())
            && LocalGrammar::NcName.validate(local).is_ok();
        if !valid {
            return Err(Error::Syntax("invalid XML qualified name"));
        }
        Ok(Self { prefix, local })
    }

    pub(crate) const fn prefix(&self) -> Option<&'a str> {
        self.prefix
    }

    pub(crate) const fn local(&self) -> &'a str {
        self.local
    }

    /// Whether the name starts with the reserved `xml` letters, compared
    /// case-insensitively, which RDF/XML ignores on attributes.
    pub(crate) fn is_xml_reserved(&self) -> bool {
        self.prefix
            .unwrap_or(self.local)
            .get(..3)
            .is_some_and(|start| start.eq_ignore_ascii_case("xml"))
    }
}

/// A namespace-qualified XML name expanded to the IRI `namespace + local`.
#[derive(Clone)]
pub(crate) struct ExpandedName {
    iri: Iri<String>,
    /// Where the local name starts; names are capped by the per-event
    /// input budget, and a name beyond 4 GiB is refused.
    local_start: u32,
}

impl ExpandedName {
    /// Wrap the IRI that a prefix map expanded from `local`.
    pub(crate) fn expanded(iri: Iri<String>, local: &str) -> Result<Self, Error> {
        let local_start = u32::try_from(iri.as_str().len() - local.len())
            .map_err(|_| Error::Syntax("expanded XML name exceeds 4 GiB"))?;
        Ok(Self { iri, local_start })
    }

    fn local_start(&self) -> usize {
        self.local_start as usize
    }

    pub(crate) fn as_str(&self) -> &str {
        self.iri.as_str()
    }

    pub(crate) fn namespace(&self) -> &str {
        &self.iri.as_str()[..self.local_start()]
    }

    pub(crate) fn local(&self) -> &str {
        &self.iri.as_str()[self.local_start()..]
    }

    pub(crate) fn into_iri(self) -> Iri<String> {
        self.iri
    }
}

/// The result of resolving a qualified name against the in-scope namespaces.
pub(crate) enum XmlName<'a> {
    Qualified(ExpandedName),
    /// A name with no namespace: an unprefixed attribute, or an unprefixed
    /// element without a default namespace.
    Unqualified(&'a str),
}
