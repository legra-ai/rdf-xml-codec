//! In-scope XML namespace declarations, held as typed prefix maps.

use std::borrow::Cow;

use iri_namespace::{
    ExpansionError, NameSyntax, PrefixBinding, PrefixLabel, PrefixMap, RedeclarationPolicy,
};
use iri_rfc3987::Iri;
use quick_xml::XmlVersion;
use quick_xml::events::BytesStart;
use quick_xml::events::attributes::Attribute;
use quick_xml::name::{PrefixDeclaration, QName};

use crate::terms::check_text;
use crate::xml_name::{ExpandedName, QualifiedName, XmlName};
use crate::{Error, XML};

const XMLNS: &str = "http://www.w3.org/2000/xmlns/";

/// One `xmlns` attribute: a label bound to a namespace, or the default
/// namespace undeclared with `xmlns=""`.
struct NamespaceDeclaration {
    label: PrefixLabel<String>,
    namespace: Option<Iri<String>>,
}

impl NamespaceDeclaration {
    fn parse(prefix: PrefixDeclaration<'_>, raw: &str) -> Result<Self, Error> {
        let namespace = normalize_namespace(raw)?;
        let is_xml = prefix == PrefixDeclaration::Named("xml");
        if is_xml != (namespace == XML)
            || prefix == PrefixDeclaration::Named("xmlns")
            || namespace == XMLNS
        {
            return Err(Error::Syntax(
                "invalid namespace binding of a reserved XML name",
            ));
        }
        let label = match prefix {
            PrefixDeclaration::Default => String::new(),
            PrefixDeclaration::Named(name) => name.to_owned(),
        };
        let label =
            PrefixLabel::try_new(label).map_err(|_| Error::Syntax("invalid namespace prefix"))?;
        if namespace.is_empty() {
            if !label.is_default() {
                return Err(Error::Syntax("empty namespace binding of a prefix"));
            }
            return Ok(Self {
                label,
                namespace: None,
            });
        }
        let namespace = Iri::parse_owned(namespace.into_owned())
            .map_err(|_| Error::Unsupported("relative namespace name"))?;
        Ok(Self {
            label,
            namespace: Some(namespace),
        })
    }
}

/// Bindings introduced by one element, in effect until its end tag.
struct Scope {
    depth: usize,
    map: PrefixMap,
    // bounded: the declarations of one start tag, capped by the per-event input budget.
    declared: Vec<PrefixLabel<String>>,
}

/// The namespace scopes of the open elements.
///
/// Only elements that declare namespaces push a scope, so the stack is
/// capped by the element depth limit.
pub(crate) struct NamespaceScopes {
    // bounded: one scope per open element that declares namespaces.
    scopes: Vec<Scope>,
    depth: usize,
}

impl NamespaceScopes {
    pub(crate) fn new() -> Self {
        let mut map = PrefixMap::new(RedeclarationPolicy::Replace);
        map.declare(
            PrefixLabel::try_new("xml".to_owned()).expect("xml is an NCName"),
            Iri::parse_owned(XML.to_owned()).expect("the XML namespace is an IRI"),
        )
        .expect("an empty map accepts the xml binding");
        Self {
            scopes: vec![Scope {
                depth: 0,
                map,
                declared: Vec::new(),
            }],
            depth: 0,
        }
    }

    /// Enter an element, applying its namespace declarations.
    pub(crate) fn enter(&mut self, element: &BytesStart<'_>) -> Result<(), Error> {
        self.depth += 1;
        // bounded: the declarations of one start tag, capped by the per-event input budget.
        let mut declarations = Vec::new();
        for attr in element.attributes() {
            let attr = attr.map_err(|_| Error::Syntax("invalid attribute"))?;
            if let Some(prefix) = attr.key.as_namespace_binding() {
                declarations.push(NamespaceDeclaration::parse(prefix, &attr.value)?);
            }
        }
        if declarations.is_empty() {
            return Ok(());
        }
        let mut map = PrefixMap::new(RedeclarationPolicy::Replace);
        for binding in self.current().iter() {
            if !declarations.iter().any(|d| &d.label == binding.label()) {
                Self::declare(&mut map, binding.clone())?;
            }
        }
        let mut declared = Vec::with_capacity(declarations.len());
        for declaration in declarations {
            if let Some(namespace) = declaration.namespace {
                Self::declare(
                    &mut map,
                    PrefixBinding::new(declaration.label.clone(), namespace),
                )?;
            }
            declared.push(declaration.label);
        }
        self.scopes.push(Scope {
            depth: self.depth,
            map,
            declared,
        });
        Ok(())
    }

    /// Leave the innermost open element.
    pub(crate) fn leave(&mut self) {
        if self.depth > 0 && self.scopes.last().is_some_and(|s| s.depth == self.depth) {
            self.scopes.pop();
        }
        self.depth = self.depth.saturating_sub(1);
    }

    fn declare(map: &mut PrefixMap, binding: PrefixBinding) -> Result<(), Error> {
        map.declare_binding(binding)
            .map(drop)
            .map_err(|_| Error::Syntax("conflicting namespace declaration"))
    }

    fn current(&self) -> &PrefixMap {
        &self.scopes.last().expect("the document scope remains").map
    }

    /// In-scope bindings not declared on the innermost element, excluding
    /// the predeclared `xml` prefix.
    pub(crate) fn inherited(&self) -> impl Iterator<Item = &PrefixBinding> {
        let scope = self.scopes.last().expect("the document scope remains");
        let declared: &[PrefixLabel<String>] = if scope.depth == self.depth {
            &scope.declared
        } else {
            &[]
        };
        scope
            .map
            .iter()
            .filter(move |b| b.label().as_str() != "xml" && !declared.contains(b.label()))
    }

    /// Resolve an element name; unprefixed names take the default namespace.
    pub(crate) fn element<'a>(&self, name: QName<'a>) -> Result<XmlName<'a>, Error> {
        let name = QualifiedName::parse(name)?;
        match name.prefix() {
            Some(prefix) => self.prefixed(prefix, name.local()).map(XmlName::Qualified),
            None => match self.current().get("") {
                Some(default) => {
                    ExpandedName::join(default.namespace(), name.local()).map(XmlName::Qualified)
                }
                None => Ok(XmlName::Unqualified(name.local())),
            },
        }
    }

    /// Resolve an attribute name; unprefixed attributes have no namespace.
    pub(crate) fn attribute<'a>(&self, name: QualifiedName<'a>) -> Result<XmlName<'a>, Error> {
        match name.prefix() {
            Some(prefix) => self.prefixed(prefix, name.local()).map(XmlName::Qualified),
            None => Ok(XmlName::Unqualified(name.local())),
        }
    }

    fn prefixed(&self, prefix: &str, local: &str) -> Result<ExpandedName, Error> {
        if let Some(reserved) = self.current().get(prefix).filter(|_| prefix == "xml") {
            return ExpandedName::join(reserved.namespace(), local);
        }
        let iri = self
            .current()
            .expand(prefix, local, NameSyntax::RdfXml)
            .map_err(|error| match error {
                ExpansionError::UnknownPrefix { .. } => {
                    Error::Syntax("undeclared namespace prefix")
                }
                error => Error::Name(error),
            })?;
        Ok(ExpandedName::expanded(iri, local))
    }
}

/// Normalize a namespace attribute value and check its XML characters.
pub(crate) fn normalize_namespace(raw: &str) -> Result<Cow<'_, str>, Error> {
    let namespace = Attribute {
        key: QName("xmlns"),
        value: Cow::Borrowed(raw),
    }
    .normalized_value(XmlVersion::Explicit1_0)?;
    check_text(&namespace)?;
    Ok(namespace)
}
