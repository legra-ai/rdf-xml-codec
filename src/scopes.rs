//! In-scope XML namespace declarations, held as a stack of typed bindings.

mod declaration;
mod name_cache;

use std::borrow::Cow;

use iri_namespace::{ExpansionError, NameSyntax, PrefixBinding, PrefixLabel};
use iri_rfc3987::{Iri, IriRef};
use quick_xml::events::BytesStart;
use quick_xml::name::QName;

use self::declaration::NamespaceDeclaration;
use self::name_cache::NameCache;
use crate::local_entities::LocalEntities;
use crate::terms::fragment_free;
use crate::xml_name::{ExpandedName, QualifiedName, XmlName};
use crate::{Error, XML};

/// One declaration of an open element: a binding, or the default namespace
/// undeclared with `xmlns=""`.
enum Declared {
    Bound(PrefixBinding),
    Unbound(PrefixLabel<String>),
}

impl Declared {
    fn label(&self) -> &PrefixLabel<String> {
        match self {
            Self::Bound(binding) => binding.label(),
            Self::Unbound(label) => label,
        }
    }
}

/// A declaration and the depth of the element that made it.
struct Scoped {
    depth: usize,
    declared: Declared,
}

/// The classification of one attribute name of an RDF/XML element.
pub(crate) enum AttributeName<'a> {
    XmlBase,
    XmlLang,
    /// Another name starting with the letters `xml`, which RDF/XML ignores.
    XmlReserved,
    Unqualified,
    Qualified(Cow<'a, ExpandedName>),
}

/// The namespace bindings of the open elements.
///
/// Declarations are pushed in document order and popped at the end tag of
/// the element that made them, so the innermost binding of a prefix is the
/// last one pushed. Prefix lookup, element names and attribute names never
/// copy the bindings.
pub(crate) struct NamespaceScopes {
    // bounded: the declarations of the open elements, each capped by the
    // per-event input budget, and the open elements by the depth limit.
    declarations: Vec<Scoped>,
    depth: usize,
    /// The document base without its fragment, for relative namespaces.
    base: Iri<String>,
    names: NameCache,
}

impl NamespaceScopes {
    /// Relative namespace names resolve against the document `base`.
    pub(crate) fn new(base: &Iri<String>) -> Self {
        let xml = PrefixLabel::try_new("xml".to_owned()).expect("xml is an NCName");
        let namespace = Iri::parse_owned(XML.to_owned()).expect("the XML namespace is an IRI");
        Self {
            declarations: vec![Scoped {
                depth: 0,
                declared: Declared::Bound(PrefixBinding::new(xml, namespace)),
            }],
            depth: 0,
            base: fragment_free(base).expect("an IRI without its fragment is an IRI"),
            names: NameCache::default(),
        }
    }

    /// Enter an element, applying its namespace declarations.
    pub(crate) fn enter(
        &mut self,
        element: &BytesStart<'_>,
        entities: &LocalEntities,
    ) -> Result<(), Error> {
        self.depth += 1;
        // Most elements declare no namespaces; a byte search of the raw
        // attributes avoids decoding them a second time.
        if !element.attributes_raw().contains("xmlns") {
            return Ok(());
        }
        for attr in element.attributes() {
            let attr = attr.map_err(|_| Error::Syntax("invalid attribute"))?;
            let Some(prefix) = attr.key.as_namespace_binding() else {
                continue;
            };
            let declaration = NamespaceDeclaration::parse(prefix, &attr, entities)?;
            let declared = match declaration.namespace {
                Some(namespace) => {
                    Declared::Bound(PrefixBinding::new(declaration.label, namespace))
                }
                None => Declared::Unbound(declaration.label),
            };
            self.names.clear();
            self.declarations.push(Scoped {
                depth: self.depth,
                declared,
            });
        }
        Ok(())
    }

    /// Leave the innermost open element.
    pub(crate) fn leave(&mut self) {
        while self
            .declarations
            .last()
            .is_some_and(|scoped| self.depth > 0 && scoped.depth == self.depth)
        {
            self.declarations.pop();
            self.names.clear();
        }
        self.depth = self.depth.saturating_sub(1);
    }

    /// The innermost binding of `prefix`, if it is bound.
    fn binding(&self, prefix: &str) -> Option<&PrefixBinding> {
        let scoped = self
            .declarations
            .iter()
            .rev()
            .find(|scoped| scoped.declared.label().as_str() == prefix)?;
        match &scoped.declared {
            Declared::Bound(binding) => Some(binding),
            Declared::Unbound(_) => None,
        }
    }

    /// In-scope bindings not declared on the innermost element, excluding
    /// the predeclared `xml` prefix, in first-declaration order.
    pub(crate) fn inherited(&self) -> impl Iterator<Item = &PrefixBinding> {
        // bounded: one entry per in-scope prefix label.
        let mut bindings: Vec<&PrefixBinding> = Vec::new();
        for scoped in &self.declarations {
            let label = scoped.declared.label();
            let position = bindings.iter().position(|b| b.label() == label);
            match (&scoped.declared, position) {
                (Declared::Bound(binding), Some(position)) => bindings[position] = binding,
                (Declared::Bound(binding), None) => bindings.push(binding),
                (Declared::Unbound(_), Some(position)) => drop(bindings.remove(position)),
                (Declared::Unbound(_), None) => {}
            }
        }
        let innermost = self.depth;
        bindings.into_iter().filter(move |binding| {
            binding.label().as_str() != "xml"
                && !self.declarations.iter().any(|scoped| {
                    scoped.depth == innermost && scoped.declared.label() == binding.label()
                })
        })
    }

    /// The expanded name of a node or property element.
    pub(crate) fn element_iri(&mut self, name: QName<'_>) -> Result<Iri<String>, Error> {
        let raw = name.into_inner();
        if let Some(index) = self.names.position(raw) {
            return Ok(self.names.at(index).clone().into_iri());
        }
        match self.element(name)? {
            XmlName::Qualified(expanded) => {
                if raw.contains(':') && !QualifiedName::parse(name)?.is_xml_reserved() {
                    self.names.insert(raw, expanded.clone());
                }
                Ok(expanded.into_iri())
            }
            XmlName::Unqualified(_) => Err(Error::Syntax("expected a namespace-qualified name")),
        }
    }

    /// Classify an attribute name of a node or property element, expanding
    /// each distinct prefixed name once while the bindings are unchanged.
    pub(crate) fn rdf_attribute<'a>(
        &'a mut self,
        key: QName<'_>,
    ) -> Result<AttributeName<'a>, Error> {
        let raw = key.into_inner();
        if let Some(index) = self.names.position(raw) {
            return Ok(AttributeName::Qualified(Cow::Borrowed(
                self.names.at(index),
            )));
        }
        let name = QualifiedName::parse(key)?;
        let prefix = match (name.prefix(), name.local()) {
            (Some("xml"), "base") => return Ok(AttributeName::XmlBase),
            (Some("xml"), "lang") => return Ok(AttributeName::XmlLang),
            _ if name.is_xml_reserved() => return Ok(AttributeName::XmlReserved),
            (None, _) => return Ok(AttributeName::Unqualified),
            (Some(prefix), _) => prefix,
        };
        let expanded = self.expand(prefix, name.local())?;
        Ok(AttributeName::Qualified(
            match self.names.insert(raw, expanded.clone()) {
                Some(index) => Cow::Borrowed(self.names.at(index)),
                None => Cow::Owned(expanded),
            },
        ))
    }

    /// Resolve an element name; unprefixed names take the default namespace.
    pub(crate) fn element<'a>(&self, name: QName<'a>) -> Result<XmlName<'a>, Error> {
        let name = QualifiedName::parse(name)?;
        match name.prefix() {
            Some(prefix) => self.expand(prefix, name.local()).map(XmlName::Qualified),
            None if self.binding("").is_some() => {
                self.expand("", name.local()).map(XmlName::Qualified)
            }
            None => Ok(XmlName::Unqualified(name.local())),
        }
    }

    /// Resolve an attribute name; unprefixed attributes have no namespace.
    pub(crate) fn attribute<'a>(&self, name: QualifiedName<'a>) -> Result<XmlName<'a>, Error> {
        match name.prefix() {
            Some(prefix) => self.expand(prefix, name.local()).map(XmlName::Qualified),
            None => Ok(XmlName::Unqualified(name.local())),
        }
    }

    fn expand(&self, prefix: &str, local: &str) -> Result<ExpandedName, Error> {
        let binding = self
            .binding(prefix)
            .ok_or(Error::Syntax("undeclared namespace prefix"))?;
        let grammar = NameSyntax::RdfXml
            .local_grammar()
            .expect("RDF/XML has prefixed names");
        let suffix = grammar
            .unescape(local)
            .map_err(|error| Error::Name(error.into()))?;
        let namespace = binding.namespace();
        let mut text = String::with_capacity(namespace.as_str().len() + suffix.as_str().len());
        text.push_str(namespace.as_str());
        text.push_str(suffix.as_str());
        let iri = if namespace.has_scheme() {
            Iri::parse_owned(text).map_err(|(_, text)| ExpansionError::InvalidIri { text })?
        } else {
            self.resolve(text)?
        };
        Ok(ExpandedName::expanded(iri, local))
    }

    /// Resolve a namespace-relative name against the document base.
    fn resolve(&self, text: String) -> Result<Iri<String>, ExpansionError> {
        IriRef::parse(text.as_str())
            .ok()
            .and_then(|reference| reference.resolve_against(&self.base).ok())
            .ok_or(ExpansionError::InvalidIri { text })
    }
}
