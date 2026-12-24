//! Whole documents in one canonical layout.
//!
//! The layout is that of rdf-toolkit 2.0 with the options
//! `--use-dtd-subset --inline-blank-nodes --omit-xmlns-namespace`. Its rules
//! were read from the source of
//! [rdf-toolkit](https://github.com/edmcouncil/rdf-toolkit), copyright (c)
//! 2015 Enterprise Data Management Council, and checked against its output.
//! See `NOTICE.md` for its licence.

use std::borrow::Cow;

use iri_namespace::RdfToolkitNameError;
use iri_rfc3987::Iri;
use rdf_canonical_form::{NodeId, Property, SubjectTree, Value};
use rdf_structural_model::Subject;

use crate::RDF_TYPE;

mod error;
mod escape;
mod indented;
mod prefixes;
mod terms;

use self::indented::IndentedXml;
pub use self::{
    error::{DocumentError, NameRole},
    prefixes::{DocumentPrefixes, PropertyNamespaces},
};

const RDF_DESCRIPTION: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#Description";
const OWL_THING: &str = "http://www.w3.org/2002/07/owl#Thing";

/// The types that name the element of a subject even if it has others.
const ELEMENT_TYPES: [&str; 3] = [
    "http://www.w3.org/2002/07/owl#NamedIndividual",
    "http://www.w3.org/2002/07/owl#DatatypeProperty",
    "http://www.w3.org/2002/07/owl#ObjectProperty",
];

/// Writes a graph as one RDF/XML document in the canonical layout.
///
/// Call [`Self::start`], then [`Self::subject`] for each subject of an
/// [`OrderedGraph`](rdf_canonical_form::OrderedGraph) in its order, and then
/// [`Self::end`]. The writer does no I/O. It appends to a buffer, which
/// [`Self::take`] hands over. Take it after every subject, or whenever
/// [`Self::is_full`], and wait for your sink before going on; then the buffer
/// holds little more than one subject.
///
/// After an error the document cannot be completed.
#[derive(Debug)]
pub struct DocumentWriter<'a> {
    table: &'a DocumentPrefixes,
    /// The prefix of the RDF namespace.
    rdf: String,
    xml: IndentedXml,
}

/// The element of a subject.
struct Element<'t> {
    name: Cow<'static, str>,
    /// The type that the name stands for.
    kind: Option<&'t str>,
}

/// Something that is left to write.
#[derive(Debug, Clone, Copy)]
enum Task<'t> {
    Node(NodeId),
    /// The values of a property of `node` from `next` on, except for the type
    /// `hidden`, which the element name says.
    Property {
        node: NodeId,
        property: &'t Property,
        hidden: Option<&'t str>,
        next: usize,
    },
    /// A member of a collection.
    Member(&'t Value),
    /// The end of the innermost element.
    End,
    /// The end of the element of a top-level subject.
    EndSubject,
}

impl<'a> DocumentWriter<'a> {
    /// When to hand the buffer over.
    const FULL: usize = 64 * 1024;

    /// A writer for a document that declares the prefixes in `table`.
    #[must_use]
    pub fn new(table: &'a DocumentPrefixes) -> Self {
        Self {
            table,
            rdf: String::new(),
            xml: IndentedXml::default(),
        }
    }

    /// Write everything before the first subject. Pass a `base` to have the
    /// document set it with `xml:base`; its IRIs stay absolute.
    ///
    /// # Errors
    ///
    /// [`DocumentError::Name`] when the RDF namespace has no usable prefix, and
    /// [`DocumentError::Character`].
    pub fn start(&mut self, base: Option<&Iri<String>>) -> Result<(), DocumentError> {
        let table = self.table;
        let root = format!("{}RDF", DocumentPrefixes::RDF);
        let root = self.element_name(&root, NameRole::Type)?;
        let rdf = root.prefix().to_owned();
        let root = Self::qualified(root);
        self.rdf = rdf;
        self.xml.raw("<?xml version=\"1.0\" encoding=\"UTF-8\"?>");
        self.xml.end_line();
        self.xml.raw("<!DOCTYPE rdf:RDF [");
        self.xml.deeper();
        for (prefix, namespace) in table.declarations() {
            self.xml.end_line();
            self.xml.raw("<!ENTITY ");
            self.xml.raw(prefix);
            self.xml.raw(" \"");
            self.xml.escaped(namespace)?;
            self.xml.raw("\">");
        }
        self.xml.shallower();
        self.xml.end_line();
        self.xml.raw("]>");
        self.xml.start_element(root);
        if let Some(base) = base {
            self.xml.attribute(&["xml:base"], None, base.as_str())?;
        }
        for (prefix, namespace) in table.declarations() {
            self.xml.end_line();
            self.xml.raw("xmlns:");
            self.xml.raw(prefix);
            self.xml.raw("=\"");
            self.xml.escaped(namespace)?;
            self.xml.raw("\"");
        }
        self.xml.characters("")?;
        self.xml.end_line();
        Ok(())
    }

    /// Write a top-level subject with everything nested in it.
    ///
    /// # Errors
    ///
    /// Every variant of [`DocumentError`] but those about prefixes: what the
    /// layout would change or leave out is an error.
    pub fn subject(&mut self, tree: &SubjectTree) -> Result<(), DocumentError> {
        // Nodes nest as deep as the input has them, so what is left to do is on
        // the heap.
        // bounded: a few per property and list member of the subject.
        let mut open = vec![Task::Node(tree.top())];
        while let Some(task) = open.pop() {
            let start = open.len();
            self.write(tree, task, &mut open)?;
            // They were added in the order of the text, and the last is next.
            open[start..].reverse();
        }
        Ok(())
    }

    /// Write everything after the last subject.
    pub fn end(&mut self) {
        self.xml.end_element();
    }

    /// Whether the buffer has 64 KiB or more.
    #[must_use]
    pub const fn is_full(&self) -> bool {
        self.xml.len() >= Self::FULL
    }

    /// Take what was written since the last call.
    #[must_use]
    pub fn take(&mut self) -> String {
        self.xml.take()
    }

    fn write<'t>(
        &mut self,
        tree: &'t SubjectTree,
        task: Task<'t>,
        open: &mut Vec<Task<'t>>,
    ) -> Result<(), DocumentError> {
        match task {
            Task::Node(node) => self.node(tree, node, open)?,
            Task::Property { .. } => self.property(tree, task, open)?,
            Task::Member(member) => self.member(tree, member, open)?,
            Task::End => self.xml.end_element(),
            Task::EndSubject => {
                self.xml.end_element();
                self.xml.end_line();
            }
        }
        Ok(())
    }

    fn node<'t>(
        &mut self,
        tree: &'t SubjectTree,
        node: NodeId,
        open: &mut Vec<Task<'t>>,
    ) -> Result<(), DocumentError> {
        let element = self.element(tree, node)?;
        self.xml.start_element(element.name);
        let subject = tree.subject(node);
        if let Subject::Iri(iri) = subject {
            let name = self.table.names().subject(iri.as_str());
            self.reference("about", iri, NameRole::Subject, name)?;
        }
        open.extend(tree.properties(node).iter().map(|property| {
            let hidden = match property.predicate().as_str() {
                RDF_TYPE => element.kind,
                _ => None,
            };
            Task::Property {
                node,
                property,
                hidden,
                next: 0,
            }
        }));
        open.push(match subject {
            Subject::Iri(_) => Task::EndSubject,
            _ => Task::End,
        });
        Ok(())
    }

    /// The type that names the element of a subject: one of the three
    /// special ones, or else the only one.
    fn element<'t>(
        &self,
        tree: &'t SubjectTree,
        node: NodeId,
    ) -> Result<Element<'t>, DocumentError> {
        let types = tree
            .properties(node)
            .iter()
            .find(|property| property.predicate().as_str() == RDF_TYPE)
            .map_or(&[][..], Property::values);
        let is =
            |value: &Value, iri: &str| matches!(value, Value::Iri(value) if value.as_str() == iri);
        if types.iter().any(|value| is(value, RDF_DESCRIPTION)) {
            let subject = Self::named(tree.subject(node));
            return Err(DocumentError::DescriptionType { subject });
        }
        let special = ELEMENT_TYPES
            .into_iter()
            .find(|iri| types.iter().any(|value| is(value, iri)));
        let only = || {
            let mut others = types
                .iter()
                .filter(|value| types.len() < 2 || !is(value, OWL_THING));
            match (others.next(), others.next()) {
                (Some(Value::Iri(only)), None) => Some(only.as_str()),
                _ => None,
            }
        };
        if let Some(kind) = special.or_else(only) {
            match self.table.names().element(kind) {
                Ok(name) => {
                    let name = Self::qualified(name);
                    return Ok(Element {
                        name,
                        kind: Some(kind),
                    });
                }
                // Without a prefix the type is written as a property.
                Err(RdfToolkitNameError::NoPrefix) => {}
                Err(reason) => {
                    return Err(Self::name_error(NameRole::Type, kind, reason));
                }
            }
        }
        Ok(Element {
            name: self.description(),
            kind: None,
        })
    }

    /// Write one element per value, up to and including the first one that
    /// has something nested in it.
    fn property<'t>(
        &mut self,
        tree: &'t SubjectTree,
        task: Task<'t>,
        open: &mut Vec<Task<'t>>,
    ) -> Result<(), DocumentError> {
        let Task::Property {
            node,
            property,
            hidden,
            next,
        } = task
        else {
            return Ok(());
        };
        let subject = || Self::named(tree.subject(node));
        let predicate = property.predicate().as_str();
        let name = self.element_name(predicate, NameRole::Property)?;
        let name = Self::qualified(name);
        for (at, value) in property.values().iter().enumerate().skip(next) {
            match value {
                Value::Label(_) | Value::Triple(_) => {
                    return Err(DocumentError::NotInLayout {
                        subject: subject(),
                        property: predicate.to_owned(),
                    });
                }
                Value::Iri(iri) if hidden == Some(iri.as_str()) => {}
                Value::Iri(iri) => {
                    self.xml.empty_element(name.clone());
                    let object = self.table.names().attribute(iri.as_str());
                    self.reference("resource", iri, NameRole::Object, object)?;
                    self.xml.end_element();
                }
                Value::Literal(literal) => {
                    self.xml.start_element(name.clone());
                    self.literal(literal)?;
                    self.xml.end_element();
                }
                Value::Node(nested) => {
                    self.xml.start_element(name);
                    match tree.collection(*nested) {
                        None => open.push(Task::Node(*nested)),
                        Some(Ok(members)) => {
                            let rdf = self.rdf.clone();
                            self.xml
                                .attribute(&[&rdf, ":parseType"], None, "Collection")?;
                            open.extend(members.into_iter().map(Task::Member));
                        }
                        Some(Err(loss)) => {
                            return Err(DocumentError::Collection {
                                subject: subject(),
                                property: predicate.to_owned(),
                                loss,
                            });
                        }
                    }
                    let next = at + 1;
                    open.extend([
                        Task::End,
                        Task::Property {
                            node,
                            property,
                            hidden,
                            next,
                        },
                    ]);
                    return Ok(());
                }
            }
        }
        Ok(())
    }

    fn member<'t>(
        &mut self,
        tree: &SubjectTree,
        member: &'t Value,
        open: &mut Vec<Task<'t>>,
    ) -> Result<(), DocumentError> {
        match member {
            Value::Node(node) => open.push(Task::Node(*node)),
            Value::Iri(iri) => {
                self.xml.start_element(self.description());
                let name = self.table.names().attribute(iri.as_str());
                self.reference("about", iri, NameRole::Object, name)?;
                self.xml.end_element();
            }
            Value::Literal(_) | Value::Label(_) | Value::Triple(_) => {
                return Err(DocumentError::NotInLayout {
                    subject: Self::named(tree.subject(tree.top())),
                    property: format!("{}first", DocumentPrefixes::RDF),
                });
            }
        }
        Ok(())
    }
}
