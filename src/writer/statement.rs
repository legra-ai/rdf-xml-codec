//! Rendering one statement into the fragment, against the open node.

use rdf_structural_model::XSD_STRING;

use super::WriteError;
use super::fragment::{Escape, Fragment};
use super::names::{Names, XmlQName};
use super::node::{FirstStatement, NodeUpdate, OpenNode};
use crate::RDF_TYPE;
use crate::view::{IriView, LiteralAnnotation, ObjectView, SubjectView, TripleView};

/// The `xml` prefix is predeclared by XML and never bound in the writer's
/// prefix map, whose RDF/XML syntax refuses reserved `xml` labels.
const XML_LANG: &str = "xml:lang";
/// How deep triple terms and anonymous nodes nest unless the caller decides.
// The wrapper and two element levels per description must fit the default
// reader's 64-element depth budget.
pub(super) const DEFAULT_NESTING: usize = 30;

/// How a property element is named: under a prefix in scope, or unprefixed
/// with its own default namespace declaration.
#[derive(Clone, Copy)]
struct ElementName<'a> {
    prefix: Option<&'a str>,
    local: &'a str,
    default_namespace: Option<&'a str>,
}

impl<'a> ElementName<'a> {
    /// The name of `property` inside a node that binds `node_prefix` to
    /// `node_namespace`.
    fn of(property: XmlQName<'a>, node_prefix: &'a str, node_namespace: Option<&str>) -> Self {
        match property {
            XmlQName::Declared { prefix, local } => Self {
                prefix: Some(prefix),
                local,
                default_namespace: None,
            },
            XmlQName::Split(split) if node_namespace == Some(split.namespace()) => Self {
                prefix: Some(node_prefix),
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

    /// The name as the start and end tags spell it.
    fn qualified(self) -> String {
        match self.prefix {
            Some(prefix) => format!("{prefix}:{}", self.local),
            None => self.local.to_owned(),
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
    nesting: usize,
}

impl<'w> Renderer<'w> {
    pub(super) const fn new(
        fragment: &'w mut Fragment,
        names: &'w Names,
        rdf12: bool,
        nesting: usize,
    ) -> Self {
        Self {
            fragment,
            names,
            rdf12,
            nesting,
        }
    }

    /// Renders `triple` after the open `node` and reports how the node changes.
    pub(super) fn statement<'t>(
        &mut self,
        triple: &TripleView<'t>,
        node: &OpenNode,
    ) -> Result<NodeUpdate<'t>, WriteError>
    where
        'w: 't,
    {
        let predicate = triple.predicate.as_str();
        self.fragment.ensure(predicate.len())?;
        let property = self.names.property(predicate)?;
        let attribute = Self::attribute_name(&triple.object, property);
        if node.holds(triple.subject) {
            if let Some(name) = attribute.filter(|name| node.accepts_attribute(*name)) {
                self.property_attribute(name, node.namespace().is_none(), &triple.object)?;
                return Ok(NodeUpdate::Attribute(name));
            }
            if node.start_tag_open() {
                self.fragment.put(">")?;
            }
            self.property(property, &triple.object, node.namespace(), 0)?;
            return Ok(NodeUpdate::Element);
        }
        if node.is_open() {
            self.close_node(node);
        }
        let typed = match &triple.object {
            ObjectView::Iri(object) if predicate == RDF_TYPE => {
                self.names.node_type(object.as_str())
            }
            _ => None,
        };
        self.fragment.put("<")?;
        match typed {
            Some(typed) => {
                let (prefix, local) = match typed {
                    XmlQName::Declared { prefix, local } => (prefix, local),
                    XmlQName::Split(split) => (self.names.node_prefix.as_str(), split.local()),
                };
                self.fragment.put(prefix)?;
                self.fragment.put(":")?;
                self.fragment.put(local)?;
                if let Some(split) = typed.split() {
                    self.namespace_declaration(split.namespace())?;
                }
            }
            None => self.fragment.put(&self.names.description)?,
        }
        self.subject(triple.subject)?;
        let first = if typed.is_some() {
            FirstStatement::Type
        } else if let Some(name) = attribute {
            self.property_attribute(name, true, &triple.object)?;
            FirstStatement::Attribute(name)
        } else {
            self.fragment.put(">")?;
            self.property(property, &triple.object, None, 0)?;
            FirstStatement::Element
        };
        Ok(NodeUpdate::Open {
            subject: triple.subject,
            typed,
            first,
        })
    }

    /// Renders the start of a statement whose object is an anonymous node.
    /// Reports how the open node changes, and the name of the property element
    /// that holds the anonymous node.
    pub(super) fn begin_anonymous<'t>(
        &mut self,
        subject: SubjectView<'t>,
        predicate: IriView<'_>,
        node: &OpenNode,
    ) -> Result<(NodeUpdate<'t>, String), WriteError> {
        if node.holds(subject) {
            if node.start_tag_open() {
                self.fragment.put(">")?;
            }
            let element = self.anonymous_property(predicate, node.namespace())?;
            return Ok((NodeUpdate::Element, element));
        }
        if node.is_open() {
            self.close_node(node);
        }
        self.fragment.put("<")?;
        self.fragment.put(&self.names.description)?;
        self.subject(subject)?;
        self.fragment.put(">")?;
        let element = self.anonymous_property(predicate, None)?;
        let update = NodeUpdate::Open {
            subject,
            typed: None,
            first: FirstStatement::Element,
        };
        Ok((update, element))
    }

    /// The start tag of a property element that holds an anonymous node.
    /// Returns the element's name.
    pub(super) fn anonymous_property(
        &mut self,
        predicate: IriView<'_>,
        node_namespace: Option<&str>,
    ) -> Result<String, WriteError> {
        self.fragment.ensure(predicate.as_str().len())?;
        let property = self.names.property(predicate.as_str())?;
        let name = ElementName::of(property, &self.names.node_prefix, node_namespace);
        self.fragment.put("<")?;
        name.put(self.fragment)?;
        if let Some(namespace) = name.default_namespace {
            self.fragment.attribute("xmlns", namespace)?;
        }
        self.fragment
            .attribute(&self.names.parse_type, "Resource")?;
        self.fragment.put(">")?;
        Ok(name.qualified())
    }

    /// A property of an anonymous node, `depth` nodes deep.
    pub(super) fn nested_property(
        &mut self,
        predicate: IriView<'_>,
        object: &ObjectView<'_>,
        node_namespace: Option<&str>,
        depth: usize,
    ) -> Result<(), WriteError> {
        self.fragment.ensure(predicate.as_str().len())?;
        let property = self.names.property(predicate.as_str())?;
        self.property(property, object, node_namespace, depth)
    }

    /// Ends the open node: an empty element while its start tag is open.
    /// The end tag is never refused: it is no larger than the start tag the
    /// fragment limit admitted.
    pub(super) fn close_node(&mut self, node: &OpenNode) {
        if node.start_tag_open() {
            return self.fragment.put_exempt("/>\n");
        }
        self.fragment.put_exempt("</");
        self.fragment
            .put_exempt(node.type_name().unwrap_or(&self.names.description));
        self.fragment.put_exempt(">\n");
    }

    /// The name of a plain literal statement that may be written as a
    /// property attribute: no language, `xsd:string`, and a predicate that
    /// is no name of the RDF/XML syntax.
    fn attribute_name<'t>(object: &ObjectView<'_>, property: XmlQName<'t>) -> Option<XmlQName<'t>> {
        let ObjectView::Literal(literal) = object else {
            return None;
        };
        match literal.annotation() {
            LiteralAnnotation::String => property.ordinary(),
            LiteralAnnotation::Datatype(datatype) if datatype.as_str() == XSD_STRING => {
                property.ordinary()
            }
            _ => None,
        }
    }

    /// `bind` declares the node prefix when the name needs it.
    fn property_attribute(
        &mut self,
        name: XmlQName<'_>,
        bind: bool,
        object: &ObjectView<'_>,
    ) -> Result<(), WriteError> {
        let ObjectView::Literal(literal) = object else {
            unreachable!("only literals become property attributes");
        };
        let (prefix, local) = match name {
            XmlQName::Declared { prefix, local } => (prefix, local),
            XmlQName::Split(split) => {
                if bind {
                    self.namespace_declaration(split.namespace())?;
                }
                (self.names.node_prefix.as_str(), split.local())
            }
        };
        self.fragment
            .prefixed_attribute(prefix, local, literal.lexical())
    }

    fn namespace_declaration(&mut self, namespace: &str) -> Result<(), WriteError> {
        self.fragment.put(" xmlns:")?;
        self.fragment.put(&self.names.node_prefix)?;
        self.fragment.put("=\"")?;
        self.fragment.escape(namespace, Escape::Attribute)?;
        self.fragment.put("\"")
    }

    fn subject(&mut self, subject: SubjectView<'_>) -> Result<(), WriteError> {
        match subject {
            SubjectView::Iri(iri) => self.fragment.attribute(&self.names.about, iri.as_str()),
            SubjectView::BlankNode(blank) => self.fragment.blank(&self.names.node_id, blank),
        }
    }

    /// A property element with its object.
    fn property(
        &mut self,
        property: XmlQName<'_>,
        object: &ObjectView<'_>,
        node_namespace: Option<&str>,
        depth: usize,
    ) -> Result<(), WriteError> {
        let name = ElementName::of(property, &self.names.node_prefix, node_namespace);
        self.fragment.put("<")?;
        name.put(self.fragment)?;
        if let Some(namespace) = name.default_namespace {
            self.fragment.attribute("xmlns", namespace)?;
        }
        match object {
            ObjectView::Iri(iri) => {
                self.fragment
                    .attribute(&self.names.resource, iri.as_str())?;
                return self.fragment.put("/>");
            }
            ObjectView::BlankNode(blank) => {
                self.fragment.blank(&self.names.node_id, *blank)?;
                return self.fragment.put("/>");
            }
            ObjectView::Literal(literal) => {
                match literal.annotation() {
                    LiteralAnnotation::String => {}
                    LiteralAnnotation::Datatype(datatype) if datatype.as_str() == XSD_STRING => {}
                    LiteralAnnotation::Datatype(datatype) => self
                        .fragment
                        .attribute(&self.names.datatype, datatype.as_str())?,
                    LiteralAnnotation::Language(language) => {
                        self.fragment.attribute(XML_LANG, language.as_str())?;
                    }
                    LiteralAnnotation::Directional(language, direction) if self.rdf12 => {
                        self.fragment.attribute(XML_LANG, language.as_str())?;
                        self.fragment
                            .attribute(&self.names.its_dir, direction.as_str())?;
                    }
                    LiteralAnnotation::Directional(..) => {
                        return Err(WriteError::Unsupported("directional literal"));
                    }
                }
                self.fragment.put(">")?;
                self.fragment.escape(literal.lexical(), Escape::Text)?;
            }
            ObjectView::Triple(inner) if self.rdf12 => {
                if depth >= self.nesting {
                    return Err(WriteError::NestingLimit {
                        limit: self.nesting,
                    });
                }
                self.fragment.attribute(&self.names.parse_type, "Triple")?;
                self.fragment.put(">")?;
                self.triple_term(&inner.triple(), depth + 1)?;
            }
            ObjectView::Triple(_) => return Err(WriteError::Unsupported("triple term")),
        }
        self.fragment.put("</")?;
        name.put(self.fragment)?;
        self.fragment.put(">")
    }

    /// The one-statement description inside a `rdf:parseType="Triple"`
    /// property.
    fn triple_term(&mut self, triple: &TripleView<'_>, depth: usize) -> Result<(), WriteError> {
        let predicate = triple.predicate.as_str();
        self.fragment.ensure(predicate.len())?;
        let property = self.names.property(predicate)?;
        self.fragment.put("<")?;
        self.fragment.put(&self.names.description)?;
        self.subject(triple.subject)?;
        self.fragment.put(">")?;
        self.property(property, &triple.object, None, depth)?;
        self.fragment.put("</")?;
        self.fragment.put(&self.names.description)?;
        self.fragment.put(">")
    }
}
