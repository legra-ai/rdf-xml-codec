//! In-scope XML namespace declarations, held as a stack of typed bindings.

mod declaration;
mod name_cache;
mod scoped;

use std::borrow::Cow;
use std::sync::Arc;

use iri_namespace::{ExpansionError, NameSyntax, PrefixLabel};
use iri_rfc3987::{Iri, IriRef};
use quick_xml::events::BytesStart;
use quick_xml::name::QName;

use self::declaration::NamespaceDeclaration;
use self::name_cache::NameCache;
pub(crate) use self::scoped::Scoped;
use crate::local_entities::LocalEntities;
use crate::terms::fragment_free;
use crate::xml_name::{ExpandedName, QualifiedName, XmlName};
use crate::{Error, XML};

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
    /// The document base without its fragment, for relative namespaces and
    /// shared by the document context.
    base: Arc<Iri<String>>,
    names: NameCache,
}

impl NamespaceScopes {
    /// Relative namespace names resolve against the document `base`.
    pub(crate) fn new(base: &Iri<String>) -> Self {
        let xml = PrefixLabel::try_new("xml".to_owned()).expect("xml is an NCName");
        let namespace = IriRef::parse_owned(XML.to_owned()).expect("the XML namespace is an IRI");
        Self {
            declarations: vec![Scoped::new(0, xml, Some(namespace))],
            depth: 0,
            base: Arc::new(fragment_free(base).expect("an IRI without its fragment is an IRI")),
            names: NameCache::default(),
        }
    }

    /// The document base without its fragment.
    pub(crate) fn base(&self) -> Arc<Iri<String>> {
        Arc::clone(&self.base)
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
        let raw = element.attributes_raw().as_bytes();
        if !memchr::memchr_iter(b'x', raw).any(|at| raw[at..].starts_with(b"xmlns")) {
            return Ok(());
        }
        for attr in element.attributes() {
            let attr = attr.map_err(|_| Error::Syntax("invalid attribute"))?;
            let Some(prefix) = attr.key.as_namespace_binding() else {
                continue;
            };
            let declaration = NamespaceDeclaration::parse(prefix, &attr, entities)?;
            self.names.clear();
            self.declarations.push(Scoped::new(
                self.depth,
                declaration.label,
                declaration.namespace,
            ));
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

    /// The index of the innermost declaration of `prefix`, if it binds it.
    fn binding(&self, prefix: &str) -> Option<usize> {
        let index = self
            .declarations
            .iter()
            .rposition(|scoped| scoped.label().as_str() == prefix)?;
        self.declarations[index].namespace().map(|_| index)
    }

    /// In-scope bindings not declared on the innermost element, excluding
    /// the predeclared `xml` prefix, in first-declaration order.
    pub(crate) fn inherited(&self) -> impl Iterator<Item = &Scoped> {
        // bounded: one entry per in-scope prefix label.
        let mut bindings: Vec<&Scoped> = Vec::new();
        for scoped in &self.declarations {
            let position = bindings.iter().position(|b| b.label() == scoped.label());
            match (scoped.namespace(), position) {
                (Some(_), Some(position)) => bindings[position] = scoped,
                (Some(_), None) => bindings.push(scoped),
                (None, Some(position)) => drop(bindings.remove(position)),
                (None, None) => {}
            }
        }
        let innermost = self.depth;
        bindings.into_iter().filter(move |binding| {
            binding.label().as_str() != "xml"
                && !self
                    .declarations
                    .iter()
                    .any(|scoped| scoped.depth == innermost && scoped.label() == binding.label())
        })
    }

    /// The cached expansion of a prefixed name written as `raw`.
    fn cached(&self, raw: &str) -> Option<usize> {
        self.names.position(raw)
    }

    /// The expanded name of a node or property element. A remembered name
    /// is cloned in place of the caller's; only a new one is expanded.
    #[inline]
    pub(crate) fn element_name(&mut self, name: QName<'_>) -> Result<ExpandedName, Error> {
        match self.cached(name.into_inner()) {
            Some(index) => Ok(self.names.at(index).clone()),
            None => self.expand_element_name(name),
        }
    }

    /// Expand an element name not yet remembered, and remember it.
    #[inline(never)]
    fn expand_element_name(&mut self, name: QName<'_>) -> Result<ExpandedName, Error> {
        let qualified = QualifiedName::parse(name)?;
        let prefix = match qualified.prefix() {
            Some(prefix) => prefix,
            None if self.binding("").is_some() => "",
            None => return Err(Error::Syntax("expected a namespace-qualified name")),
        };
        let (expanded, declaration) = self.expand_at(prefix, qualified.local())?;
        if qualified.prefix().is_some()
            && !qualified.is_xml_reserved()
            && self.declarations[declaration].is_absolute()
        {
            self.names.insert(name.into_inner(), expanded.clone());
        }
        Ok(expanded)
    }

    /// Classify an attribute name of a node or property element, expanding
    /// each distinct prefixed name once while the bindings are unchanged.
    pub(crate) fn rdf_attribute<'a>(
        &'a mut self,
        key: QName<'_>,
    ) -> Result<AttributeName<'a>, Error> {
        match key.into_inner() {
            "xml:lang" => return Ok(AttributeName::XmlLang),
            "xml:base" => return Ok(AttributeName::XmlBase),
            raw => {
                if let Some(index) = self.cached(raw) {
                    return Ok(AttributeName::Qualified(Cow::Borrowed(
                        self.names.at(index),
                    )));
                }
            }
        }
        let name = QualifiedName::parse(key)?;
        let prefix = match (name.prefix(), name.local()) {
            (Some("xml"), "base") => return Ok(AttributeName::XmlBase),
            (Some("xml"), "lang") => return Ok(AttributeName::XmlLang),
            _ if name.is_xml_reserved() => return Ok(AttributeName::XmlReserved),
            (None, _) => return Ok(AttributeName::Unqualified),
            (Some(prefix), _) => prefix,
        };
        let (expanded, declaration) = self.expand_at(prefix, name.local())?;
        if !self.declarations[declaration].is_absolute() {
            return Ok(AttributeName::Qualified(Cow::Owned(expanded)));
        }
        Ok(AttributeName::Qualified(
            match self.names.insert(key.into_inner(), expanded.clone()) {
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
        self.expand_at(prefix, local).map(|(name, _)| name)
    }

    /// Expand a name and report the index of the declaration it used.
    fn expand_at(&self, prefix: &str, local: &str) -> Result<(ExpandedName, usize), Error> {
        let declaration = self
            .binding(prefix)
            .ok_or(Error::Syntax("undeclared namespace prefix"))?;
        let scoped = &self.declarations[declaration];
        let namespace = scoped.namespace().expect("a binding has a namespace");
        let grammar = NameSyntax::RdfXml
            .local_grammar()
            .expect("RDF/XML has prefixed names");
        let suffix = grammar
            .unescape(local)
            .map_err(|error| Error::Name(error.into()))?;
        let mut text = String::with_capacity(namespace.len() + suffix.as_str().len());
        text.push_str(namespace);
        text.push_str(suffix.as_str());
        let iri = if scoped.is_absolute() {
            Iri::parse_owned(text).map_err(|(_, text)| ExpansionError::InvalidIri { text })?
        } else {
            self.resolve(text)?
        };
        Ok((ExpandedName::expanded(iri, local)?, declaration))
    }

    /// Resolve a namespace-relative name against the document base.
    fn resolve(&self, text: String) -> Result<Iri<String>, ExpansionError> {
        IriRef::parse(text.as_str())
            .ok()
            .and_then(|reference| reference.resolve_against(&self.base).ok())
            .ok_or(ExpansionError::InvalidIri { text })
    }
}
