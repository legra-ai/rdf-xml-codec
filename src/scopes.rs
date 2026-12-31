//! In-scope XML namespace declarations, held as a stack of typed bindings.

mod declaration;
mod declarations;
mod declared;
mod name_cache;
mod scoped;

use std::borrow::Cow;

use iri_namespace::{ExpansionError, NameSyntax, PrefixLabel};
use iri_rfc3987::{Iri, IriRef};
use quick_xml::events::BytesStart;
use quick_xml::name::QName;

use self::declaration::NamespaceDeclaration;
use self::declarations::Declarations;
use self::declared::DeclaredPrefixes;
use self::name_cache::NameCache;
pub(crate) use self::scoped::Scoped;
use crate::base::Base;
use crate::held::HeldText;
use crate::local_entities::LocalEntities;
use crate::xml_name::{ExpandedName, QualifiedName};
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
    declarations: Declarations,
    depth: usize,
    /// The document base, for relative namespaces and shared by the document
    /// context.
    base: Base,
    names: NameCache,
    /// The document's prefixes, when the caller asked for them.
    declared: Option<DeclaredPrefixes>,
    /// What the open elements hold, their declarations among it.
    pub(crate) held: HeldText,
    /// Whether `names` may hold names of a document element that is closed
    /// or not yet open, possibly of an earlier document. The next start tag
    /// forgets those that its bindings expand differently.
    names_unverified: bool,
}

/// The allocations that the scopes of one document leave for the next.
pub(crate) struct ScopeBuffers {
    // bounded: the predeclared binding, and room for `KEPT_DECLARATIONS`.
    declarations: Vec<Scoped>,
    names: NameCache,
}

impl ScopeBuffers {
    /// The binding of the `xml` prefix, which every document starts with.
    const PREDECLARED: usize = 1;
    pub(crate) const KEPT_DECLARATIONS: usize = 16;
}

impl Default for ScopeBuffers {
    fn default() -> Self {
        let xml = PrefixLabel::try_new("xml".to_owned()).expect("xml is an NCName");
        let namespace = IriRef::parse_owned(XML.to_owned()).expect("the XML namespace is an IRI");
        Self {
            declarations: vec![Scoped::new(0, xml, Some(namespace))],
            names: NameCache::default(),
        }
    }
}

impl NamespaceScopes {
    /// Relative namespace names resolve against the document `base`; the
    /// name cache holds at most `name_cache` bytes, and the document's
    /// prefixes are kept in at most `declared` bytes, if at all.
    pub(crate) fn new(
        base: Base,
        name_cache: usize,
        declared: Option<usize>,
        held: HeldText,
        buffers: ScopeBuffers,
    ) -> Self {
        Self {
            declarations: Declarations::new(buffers.declarations),
            depth: 0,
            base,
            names: buffers.names.limited(name_cache),
            declared: declared.map(DeclaredPrefixes::new),
            held,
            names_unverified: true,
        }
    }

    /// The allocations and remembered names, for another document.
    pub(crate) fn into_buffers(self) -> ScopeBuffers {
        let mut declarations = self.declarations.into_stack(ScopeBuffers::PREDECLARED);
        declarations.shrink_to(ScopeBuffers::KEPT_DECLARATIONS);
        ScopeBuffers {
            declarations,
            names: self.names,
        }
    }

    /// The document base.
    pub(crate) fn base(&self) -> Base {
        self.base.clone()
    }

    /// Enter an element, applying its namespace declarations.
    pub(crate) fn enter(
        &mut self,
        element: &BytesStart<'_>,
        entities: &LocalEntities,
    ) -> Result<(), Error> {
        self.depth += 1;
        self.held.enter();
        // The tokenizer keeps the name for the end tag.
        self.held.hold(element.name().as_ref().len())?;
        // Most elements declare no namespaces; a byte search of the raw
        // attributes avoids decoding them a second time.
        let raw = element.attributes_raw().as_bytes();
        if !memchr::memchr_iter(b'x', raw).any(|at| raw[at..].starts_with(b"xmlns")) {
            if self.names_unverified {
                self.verify_names();
            }
            return Ok(());
        }
        let outer = self.declarations.len();
        for attr in element.attributes() {
            let attr = attr.map_err(|_| Error::Syntax("invalid attribute"))?;
            let Some(prefix) = attr.key.as_namespace_binding() else {
                continue;
            };
            let declaration = NamespaceDeclaration::parse(prefix, &attr, entities)?;
            if let (Some(declared), Some(namespace)) = (&mut self.declared, &declaration.namespace)
            {
                declared.record(&declaration.label, namespace)?;
            }
            let namespace = declaration.namespace.as_ref();
            self.held.hold(
                HeldText::ENTRY
                    + declaration.label.as_str().len()
                    + namespace.map_or(0, |it| it.as_str().len()),
            )?;
            self.declarations.push(Scoped::new(
                self.depth,
                declaration.label,
                declaration.namespace,
            ));
        }
        if self.names_unverified {
            self.verify_names();
        } else if self.declarations.len() > outer {
            self.names.clear();
        }
        Ok(())
    }

    /// The first binding of every prefix so far, in document order; none
    /// unless the caller asked for them.
    pub(crate) fn declared(&self) -> impl Iterator<Item = (&PrefixLabel<String>, &IriRef<String>)> {
        self.declared.iter().flat_map(DeclaredPrefixes::first)
    }

    /// Every distinct binding of a prefix so far, in document order; none
    /// unless the caller asked for them.
    pub(crate) fn every_declared(
        &self,
    ) -> impl Iterator<Item = (&PrefixLabel<String>, &IriRef<String>)> {
        self.declared.iter().flat_map(DeclaredPrefixes::iter)
    }

    /// Forget the remembered names that the current bindings expand
    /// differently.
    #[inline(never)]
    fn verify_names(&mut self) {
        self.names_unverified = false;
        let declarations = &self.declarations;
        self.names.retain(|prefix, local, name| {
            declarations
                .find(prefix)
                .map(|index| declarations.at(index))
                .filter(|scoped| scoped.is_absolute())
                .and_then(Scoped::namespace)
                .is_some_and(|namespace| name.is_expansion(namespace, local))
        });
    }

    /// Leave the innermost open element.
    pub(crate) fn leave(&mut self) {
        if self.depth > 0 && self.declarations.leave(self.depth) {
            if self.depth == 1 {
                // No further name of this document uses the cache; the
                // next document may.
                self.names_unverified = true;
            } else {
                self.names.clear();
            }
        }
        self.depth = self.depth.saturating_sub(1);
        self.held.leave();
    }

    /// The index of the innermost declaration of `prefix`, if it binds it.
    fn binding(&self, prefix: &str) -> Option<usize> {
        let index = self.declarations.find(prefix)?;
        self.declarations.at(index).namespace().map(|_| index)
    }

    /// In-scope bindings not declared on the innermost element, excluding
    /// the predeclared `xml` prefix, in first-declaration order.
    pub(crate) fn inherited(&self) -> impl Iterator<Item = &Scoped> {
        self.declarations
            .inherited(self.depth)
            .filter(|binding| binding.label().as_str() != "xml")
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
            && self.declarations.at(declaration).is_absolute()
        {
            self.names.insert(name.into_inner(), &expanded);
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
        if !self.declarations.at(declaration).is_absolute() {
            return Ok(AttributeName::Qualified(Cow::Owned(expanded)));
        }
        Ok(AttributeName::Qualified(
            match self.names.insert(key.into_inner(), &expanded) {
                Some(index) => Cow::Borrowed(self.names.at(index)),
                None => Cow::Owned(expanded),
            },
        ))
    }

    /// The declaration that an element name of an XML literal uses, which must
    /// expand to an IRI. A name without a prefix uses the innermost one of the
    /// default namespace, also if that undeclares it.
    pub(crate) fn element_declaration(&self, name: QName<'_>) -> Result<Option<usize>, Error> {
        let name = QualifiedName::parse(name)?;
        match name.prefix() {
            Some(prefix) => self.name_declaration(prefix, name.local()).map(Some),
            None if self.binding("").is_some() => self.name_declaration("", name.local()).map(Some),
            None => Ok(self.declarations.find("")),
        }
    }

    /// The declaration that the name `prefix:local` of an XML literal uses,
    /// both parts checked as `NCName`s before. The IRI of the two is only made
    /// when it could be invalid or must be resolved.
    pub(crate) fn name_declaration(&self, prefix: &str, local: &str) -> Result<usize, Error> {
        if let Some(index) = self.declarations.find(prefix)
            && self
                .declarations
                .at(index)
                .namespace_before(local)
                .is_some()
        {
            return Ok(index);
        }
        self.expand_at(prefix, local).map(|(_, index)| index)
    }

    /// The namespace name of a declaration as it is written, or `None` if it
    /// undeclares the default namespace.
    pub(crate) fn namespace_of(&self, declaration: usize) -> Option<&str> {
        self.declarations.at(declaration).namespace()
    }

    /// The prefix of a declaration; empty for the default namespace.
    pub(crate) fn label_of(&self, declaration: usize) -> &str {
        self.declarations.at(declaration).label().as_str()
    }

    /// Whether a declaration is one of the `xml` prefix, which needs none.
    pub(crate) fn is_predeclared(&self, declaration: usize) -> bool {
        self.label_of(declaration) == "xml"
    }

    /// Expand a name and report the index of the declaration it used.
    fn expand_at(&self, prefix: &str, local: &str) -> Result<(ExpandedName, usize), Error> {
        let declaration = self
            .binding(prefix)
            .ok_or(Error::Syntax("undeclared namespace prefix"))?;
        let scoped = self.declarations.at(declaration);
        let namespace = scoped.namespace().expect("a binding has a namespace");
        let grammar = NameSyntax::RdfXml
            .local_grammar()
            .expect("RDF/XML has prefixed names");
        let suffix = grammar
            .unescape(local)
            .map_err(|error| Error::Name(error.into()))?;
        let length = namespace.len() + suffix.as_str().len();
        // The colon counts too, except in a name without a prefix.
        let written = prefix.len() + usize::from(!prefix.is_empty()) + local.len();
        self.base.check_length(length, written)?;
        let mut text = String::with_capacity(length);
        text.push_str(namespace);
        text.push_str(suffix.as_str());
        let iri = if scoped.is_absolute() {
            Iri::parse_owned(text).map_err(|(_, text)| ExpansionError::InvalidIri { text })?
        } else {
            self.resolve(text, written)?
        };
        Ok((ExpandedName::expanded(iri, local)?, declaration))
    }

    /// Resolve a namespace-relative name against the document base.
    fn resolve(&self, text: String, written: usize) -> Result<Iri<String>, Error> {
        self.base
            .resolve_written(&text, written)
            .map_err(|error| match error {
                Error::RelativeIri { .. } | Error::IriLimit { .. } | Error::BaseLimit { .. } => {
                    error
                }
                _ => ExpansionError::InvalidIri { text }.into(),
            })
    }
}
