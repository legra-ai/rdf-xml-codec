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
    local_start: usize,
}

impl ExpandedName {
    /// Wrap the IRI that a prefix map expanded from `local`.
    pub(crate) fn expanded(iri: Iri<String>, local: &str) -> Self {
        let local_start = iri.as_str().len() - local.len();
        Self { iri, local_start }
    }

    /// Concatenate a namespace and a validated `NCName` local part.
    pub(crate) fn join(namespace: &Iri<String>, local: &str) -> Result<Self, Error> {
        let text = format!("{}{local}", namespace.as_str());
        let iri = Iri::parse_owned(text).map_err(|_| Error::Syntax("invalid expanded IRI"))?;
        Ok(Self::expanded(iri, local))
    }

    pub(crate) fn as_str(&self) -> &str {
        self.iri.as_str()
    }

    pub(crate) fn namespace(&self) -> &str {
        &self.iri.as_str()[..self.local_start]
    }

    pub(crate) fn local(&self) -> &str {
        &self.iri.as_str()[self.local_start..]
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

impl XmlName<'_> {
    pub(crate) fn qualified(self) -> Result<ExpandedName, Error> {
        match self {
            Self::Qualified(name) => Ok(name),
            Self::Unqualified(_) => Err(Error::Syntax("expected a namespace-qualified name")),
        }
    }
}
