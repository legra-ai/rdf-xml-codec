//! Rendering one statement into the fragment, against the open node.

use iri_namespace::QNameSplit;
use rdf_structural_model::{LiteralFacets, Subject, Term, Triple, XSD_STRING};

use super::WriteError;
use super::fragment::{Escape, Fragment};
use super::names::{Names, XmlQName};
use super::node::{FirstStatement, NODE_PREFIX, NodeUpdate, OpenNode};
use crate::{ITS, RDF, RDF_TYPE};

/// The `xml` prefix is predeclared by XML and never bound in the writer's
/// prefix map, whose RDF/XML syntax refuses reserved `xml` labels.
const XML_LANG: &str = "xml:lang";
// The wrapper and two element levels per description must fit the default
// reader's 64-element depth budget.
const MAX_TRIPLE_TERM_DEPTH: usize = 30;

/// How a property element is named: under a prefix in scope, or unprefixed
/// with its own default namespace declaration.
#[derive(Clone, Copy)]
struct ElementName<'a> {
    prefix: Option<&'a str>,
    local: &'a str,
    default_namespace: Option<&'a str>,
}

impl<'a> ElementName<'a> {
    /// The name of `property` inside a node that binds [`NODE_PREFIX`] to
    /// `node_namespace`.
    fn of(property: XmlQName<'a>, node_namespace: Option<&str>) -> Self {
        match property {
            XmlQName::Declared { prefix, local } => Self {
                prefix: Some(prefix),
                local,
                default_namespace: None,
            },
            XmlQName::Split(split) if node_namespace == Some(split.namespace()) => Self {
                prefix: Some(NODE_PREFIX),
                local: split.local(),
                default_namespace: None,
            },
            XmlQName::Split(split) => Self {
                prefix: None,
                local: split.local(),
                default_namespace: Some(split.namespace()),
            },
        }
    }

    fn put(self, fragment: &mut Fragment) -> Result<(), WriteError> {
        if let Some(prefix) = self.prefix {
            fragment.put(prefix)?;
            fragment.put(":")?;
        }
        fragment.put(self.local)
    }
}

/// Renders statements with one writer's vocabulary.
pub(super) struct Renderer<'w> {
    fragment: &'w mut Fragment,
    names: &'w Names,
    rdf12: bool,
}

impl<'w> Renderer<'w> {
    pub(super) const fn new(fragment: &'w mut Fragment, names: &'w Names, rdf12: bool) -> Self {
        Self {
            fragment,
            names,
            rdf12,
        }
    }

    /// Renders `triple` after the open `node` and reports how the node changes.
    pub(super) fn statement<'t>(
        &mut self,
        triple: &'t Triple,
        node: &OpenNode,
    ) -> Result<NodeUpdate<'t>, WriteError> {
        let predicate = triple.predicate().as_str();
        self.fragment.ensure(predicate.len())?;
        let property = self.names.property(predicate)?;
        let attribute = Self::attribute_name(triple, property);
        if node.holds(triple.subject()) {
            if let Some(name) = attribute.filter(|name| node.accepts_attribute(*name)) {
                self.property_attribute(name, node.namespace().is_none(), triple.object())?;
                return Ok(NodeUpdate::Attribute(name));
            }
            if node.start_tag_open() {
                self.fragment.put(">")?;
            }
            self.property(property, triple.object(), node.namespace(), 0)?;
            return Ok(NodeUpdate::Element);
        }
        if node.is_open() {
            self.close_node(node);
        }
        let typed = match triple.object() {
            Term::Iri(object) if predicate == RDF_TYPE => self.names.node_type(object.as_str()),
            _ => None,
        };
        self.fragment.put("<")?;
        match typed {
            Some(typed) => {
                self.fragment.put(NODE_PREFIX)?;
                self.fragment.put(":")?;
                self.fragment.put(typed.local())?;
                self.namespace_declaration(typed.namespace())?;
            }
            None => self.fragment.put(&self.names.description)?,
        }
        self.subject(triple.subject())?;
        let first = if typed.is_some() {
            FirstStatement::Type
        } else if let Some(name) = attribute {
            self.property_attribute(name, true, triple.object())?;
            FirstStatement::Attribute(name)
        } else {
            self.fragment.put(">")?;
            self.property(property, triple.object(), None, 0)?;
            FirstStatement::Element
        };
        Ok(NodeUpdate::Open {
            subject: triple.subject(),
            typed,
            first,
        })
    }

    /// Ends the open node: an empty element while its start tag is open.
    /// The end tag is never refused: it is no larger than the start tag the
    /// fragment limit admitted.
    pub(super) fn close_node(&mut self, node: &OpenNode) {
        if node.start_tag_open() {
            return self.fragment.put_exempt("/>\n");
        }
        self.fragment.put_exempt("</");
        match node.type_local() {
            Some(local) => {
                self.fragment.put_exempt(NODE_PREFIX);
                self.fragment.put_exempt(":");
                self.fragment.put_exempt(local);
            }
            None => self.fragment.put_exempt(&self.names.description),
        }
        self.fragment.put_exempt(">\n");
    }

    /// The name of a plain literal statement that may be written as a
    /// property attribute: no language, `xsd:string`, and a predicate in a
    /// namespace the writer binds itself.
    fn attribute_name<'t>(triple: &'t Triple, property: XmlQName<'t>) -> Option<QNameSplit<'t>> {
        let Term::Literal(literal) = triple.object() else {
            return None;
        };
        let metadata = literal.metadata();
        if !matches!(metadata.facets(), LiteralFacets::None)
            || metadata.datatype().as_str() != XSD_STRING
        {
            return None;
        }
        property
            .split()
            .filter(|split| split.namespace() != RDF && split.namespace() != ITS)
    }

    fn property_attribute(
        &mut self,
        name: QNameSplit<'_>,
        bind: bool,
        object: &Term,
    ) -> Result<(), WriteError> {
        let Term::Literal(literal) = object else {
            unreachable!("only literals become property attributes");
        };
        if bind {
            self.namespace_declaration(name.namespace())?;
        }
        self.fragment
            .prefixed_attribute(NODE_PREFIX, name.local(), literal.lexical())
    }

    fn namespace_declaration(&mut self, namespace: &str) -> Result<(), WriteError> {
        self.fragment.put(" xmlns:")?;
        self.fragment.put(NODE_PREFIX)?;
        self.fragment.put("=\"")?;
        self.fragment.escape(namespace, Escape::Attribute)?;
        self.fragment.put("\"")
    }

    fn subject(&mut self, subject: &Subject) -> Result<(), WriteError> {
        match subject {
            Subject::Iri(iri) => self.fragment.attribute(&self.names.about, iri.as_str()),
            Subject::BlankNode(blank) => self.fragment.blank(&self.names.node_id, blank),
            Subject::Extension(never) => match *never {},
        }
    }

    /// A property element with its object.
    fn property(
        &mut self,
        property: XmlQName<'_>,
        object: &Term,
        node_namespace: Option<&str>,
        depth: usize,
    ) -> Result<(), WriteError> {
        let name = ElementName::of(property, node_namespace);
        self.fragment.put("<")?;
        name.put(self.fragment)?;
        if let Some(namespace) = name.default_namespace {
            self.fragment.attribute("xmlns", namespace)?;
        }
        match object {
            Term::Iri(iri) => {
                self.fragment
                    .attribute(&self.names.resource, iri.as_str())?;
                return self.fragment.put("/>");
            }
            Term::BlankNode(blank) => {
                self.fragment.blank(&self.names.node_id, blank)?;
                return self.fragment.put("/>");
            }
            Term::Literal(literal) => {
                match literal.metadata().facets() {
                    LiteralFacets::None if literal.metadata().datatype().as_str() == XSD_STRING => {
                    }
                    LiteralFacets::None => self
                        .fragment
                        .attribute(&self.names.datatype, literal.metadata().datatype().as_str())?,
                    LiteralFacets::Language(language) => {
                        self.fragment.attribute(XML_LANG, language.as_str())?;
                    }
                    LiteralFacets::Directional {
                        language,
                        direction,
                    } if self.rdf12 => {
                        self.fragment.attribute(XML_LANG, language.as_str())?;
                        self.fragment
                            .attribute(&self.names.its_dir, direction.as_str())?;
                    }
                    LiteralFacets::Directional { .. } => {
                        return Err(WriteError::Unsupported("directional literal"));
                    }
                }
                self.fragment.put(">")?;
                self.fragment.escape(literal.lexical(), Escape::Text)?;
            }
            Term::Triple(inner) if self.rdf12 => {
                if depth == MAX_TRIPLE_TERM_DEPTH {
                    return Err(WriteError::Unsupported("triple term nesting exceeds 30"));
                }
                self.fragment.attribute(&self.names.parse_type, "Triple")?;
                self.fragment.put(">")?;
                self.triple_term(inner, depth + 1)?;
            }
            Term::Triple(_) => return Err(WriteError::Unsupported("triple term")),
            Term::Extension(never) => match *never {},
        }
        self.fragment.put("</")?;
        name.put(self.fragment)?;
        self.fragment.put(">")
    }

    /// The one-statement description inside a `rdf:parseType="Triple"`
    /// property.
    fn triple_term(&mut self, triple: &Triple, depth: usize) -> Result<(), WriteError> {
        let predicate = triple.predicate().as_str();
        self.fragment.ensure(predicate.len())?;
        let property = self.names.property(predicate)?;
        self.fragment.put("<")?;
        self.fragment.put(&self.names.description)?;
        self.subject(triple.subject())?;
        self.fragment.put(">")?;
        self.property(property, triple.object(), None, depth)?;
        self.fragment.put("</")?;
        self.fragment.put(&self.names.description)?;
        self.fragment.put(">")
    }
}
