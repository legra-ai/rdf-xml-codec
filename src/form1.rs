//! Whole documents in canonical form 1.

use iri_namespace::PrefixMap;
use rdf_canonical_form::{NodeId, Property, SubjectTree, Value};
use rdf_structural_model::Subject;

use crate::{RDF, RDF_TYPE};

mod error;
mod names;
mod terms;
mod xml;

pub use error::Form1Error;
use names::Names;
use xml::Xml;

const RDF_NIL: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#nil";

/// Writes a graph as one RDF/XML document in canonical form 1.
///
/// Call [`Self::subject`] for each subject of an
/// [`OrderedGraph`](rdf_canonical_form::OrderedGraph) in the order
/// [`Form1`](rdf_canonical_form::DocumentOrder::Form1), and then
/// [`Self::end`]. The writer does no I/O. It appends to a buffer, which
/// [`Self::take`] hands over. Take it after every subject, or whenever
/// [`Self::is_full`], and wait for your sink before going on; then the buffer
/// holds little more than one subject.
///
/// The document starts with [`Self::header`], which is known last: it declares
/// only the prefixes that the text uses. So keep the subjects somewhere, in a
/// temporary file if there are many, until the header is written.
///
/// After an error the document cannot be completed.
#[derive(Debug)]
pub struct Form1Writer<'a> {
    names: Names<'a>,
    xml: Xml,
    is_empty: bool,
    has_rdf12: bool,
    has_direction: bool,
}

/// Something that is left to write.
#[derive(Debug, Clone, Copy)]
enum Task<'t> {
    Node(NodeId),
    /// The values of a property from `next` on, except for the type `hidden`,
    /// which the element name says.
    Property {
        property: &'t Property,
        hidden: Option<&'t str>,
        next: usize,
    },
    /// A member of a collection of resources.
    Member(&'t Value),
    /// The first value of a cell.
    First(&'t Value),
    /// The start of the next cell.
    Rest,
    /// The end of the last cell.
    Nil,
    /// The end of the innermost element.
    End,
}

impl<'a> Form1Writer<'a> {
    /// When to hand the buffer over.
    const FULL: usize = 64 * 1024;
    /// How deep the elements of a document may nest. A list with literals
    /// takes one level per member. A reader needs
    /// [`Config::with_max_depth`](crate::Config::with_max_depth) with this
    /// value to read every document back.
    pub const MAX_DEPTH: usize = 64 * 1024;
    /// The namespace that every document needs a prefix for.
    pub const RDF_NAMESPACE: &'static str = RDF;

    /// A writer for a document that may use `prefixes`.
    ///
    /// # Errors
    ///
    /// [`Form1Error::NoPrefix`] if [`Self::RDF_NAMESPACE`] has no prefix that
    /// XML can use.
    pub fn new(prefixes: &'a PrefixMap) -> Result<Self, Form1Error> {
        Ok(Self {
            names: Names::new(prefixes)?,
            xml: Xml::default(),
            is_empty: true,
            has_rdf12: false,
            has_direction: false,
        })
    }

    /// Write a top-level subject with everything nested in it.
    ///
    /// # Errors
    ///
    /// [`Form1Error`] for what RDF/XML cannot say.
    pub fn subject(&mut self, tree: &SubjectTree) -> Result<(), Form1Error> {
        self.is_empty = false;
        self.xml.blank_line();
        self.xml.set_level(1);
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
        if !self.is_empty {
            self.xml.blank_line();
            self.xml.set_level(0);
            self.xml.line(&format!("</{}>", self.names.rdf("RDF")));
        }
    }

    /// What comes before the first subject: the XML declaration, and the root
    /// with the prefixes of all names that were written so far.
    ///
    /// # Errors
    ///
    /// [`Form1Error::Character`] if XML cannot hold a namespace.
    pub fn header(&self) -> Result<String, Form1Error> {
        let mut xml = Xml::default();
        xml.line("<?xml version=\"1.0\" encoding=\"UTF-8\"?>");
        xml.line(&format!("<{}", self.names.rdf("RDF")));
        xml.set_level(1);
        let mut lines = Vec::new();
        for (label, namespace) in self.used_prefixes() {
            lines.push(format!("xmlns:{label}=\"{}\"", Xml::attribute(namespace)?));
        }
        if self.has_rdf12 {
            lines.push(format!("{}=\"1.2\"", self.names.rdf("version")));
        }
        if self.has_direction
            && let Some(its) = self.names.its()
        {
            lines.push(format!("{its}:version=\"2.0\""));
        }
        if let Some(last) = lines.last_mut() {
            last.push_str(if self.is_empty { "/>" } else { ">" });
        }
        for line in lines {
            xml.line(&line);
        }
        Ok(xml.take())
    }

    /// The prefixes of all names that were written so far with their
    /// namespaces, in block order: those that [`Self::header`] declares.
    pub fn used_prefixes(&self) -> impl Iterator<Item = (&'a str, &'a str)> {
        self.names.used()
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
    ) -> Result<(), Form1Error> {
        match task {
            Task::Node(node) => self.node(tree, node, open),
            Task::Property {
                property,
                hidden,
                next,
            } => self.property(tree, property, hidden, next, open),
            Task::Member(member) => self.member(member, open),
            Task::First(member) => {
                let first = self.names.rdf("first");
                self.value(tree, &first, member, open)
            }
            Task::Rest => {
                let rest = self.names.rdf("rest");
                let mut tag = rest.clone();
                self.names.reference(&mut tag, "parseType", "Resource")?;
                self.xml.start_level(&tag, rest)
            }
            Task::Nil => {
                let rest = self.names.rdf("rest");
                self.leaf(&rest, "resource", RDF_NIL)
            }
            Task::End => {
                self.xml.end();
                Ok(())
            }
        }
    }

    /// Write a node element.
    fn node<'t>(
        &mut self,
        tree: &'t SubjectTree,
        node: NodeId,
        open: &mut Vec<Task<'t>>,
    ) -> Result<(), Form1Error> {
        let kind = self.element_type(tree, node)?;
        let name = match kind {
            Some((_, ref name)) => name.clone(),
            None => self.names.rdf("Description"),
        };
        let mut tag = name.clone();
        match (tree.subject(node), tree.label(node)) {
            (Subject::Iri(iri), _) => self.names.reference(&mut tag, "about", iri.as_str())?,
            (_, Some(label)) => self.names.reference(&mut tag, "nodeID", label)?,
            (_, None) => {}
        }
        let hidden = kind.map(|(iri, _)| iri);
        let mut rest = tree
            .properties(node)
            .iter()
            .filter(|property| !Self::is_only(property, hidden))
            .peekable();
        if rest.peek().is_none() {
            self.xml.line(&format!("<{tag}/>"));
            return Ok(());
        }
        self.xml.start(&tag, name)?;
        open.extend(rest.map(|property| Task::Property {
            property,
            hidden,
            next: 0,
        }));
        open.push(Task::End);
        Ok(())
    }

    /// Write the values of a property from `next` on, up to and including the
    /// first one that has something nested in it.
    fn property<'t>(
        &mut self,
        tree: &'t SubjectTree,
        property: &'t Property,
        hidden: Option<&'t str>,
        next: usize,
        open: &mut Vec<Task<'t>>,
    ) -> Result<(), Form1Error> {
        let is_type = property.predicate().as_str() == RDF_TYPE;
        let name = self.names.property(property.predicate())?;
        for (at, value) in property.values().iter().enumerate().skip(next) {
            if let Value::Iri(iri) = value
                && is_type
                && hidden == Some(iri.as_str())
            {
                continue;
            }
            self.value(tree, &name, value, open)?;
            if matches!(value, Value::Node(_)) {
                open.push(Task::Property {
                    property,
                    hidden,
                    next: at + 1,
                });
                break;
            }
        }
        Ok(())
    }

    /// The type that names the element of a node: the first one in the order
    /// of the document that XML can use as a name. The others are properties.
    /// This is the only place that decides it.
    fn element_type<'t>(
        &mut self,
        tree: &'t SubjectTree,
        node: NodeId,
    ) -> Result<Option<(&'t str, String)>, Form1Error> {
        let types = tree
            .properties(node)
            .iter()
            .filter(|property| property.predicate().as_str() == RDF_TYPE)
            .flat_map(Property::values);
        for value in types {
            if let Value::Iri(iri) = value
                && let Some(name) = self.names.element(iri)?
            {
                return Ok(Some((iri.as_str(), name)));
            }
        }
        Ok(None)
    }

    /// Whether the element name says all that `property` does.
    fn is_only(property: &Property, hidden: Option<&str>) -> bool {
        let [Value::Iri(iri)] = property.values() else {
            return false;
        };
        property.predicate().as_str() == RDF_TYPE && hidden == Some(iri.as_str())
    }

    /// Write one property element.
    fn value<'t>(
        &mut self,
        tree: &'t SubjectTree,
        name: &str,
        value: &'t Value,
        open: &mut Vec<Task<'t>>,
    ) -> Result<(), Form1Error> {
        match value {
            Value::Iri(iri) => self.leaf(name, "resource", iri.as_str()),
            Value::Label(node) => self.leaf(name, "nodeID", node.label()),
            Value::Literal(literal) => self.literal(name, literal),
            Value::Triple(triple) => self.triple(name, triple),
            Value::Node(node) => match tree.collection(*node) {
                Some(Ok(members)) if members.iter().any(|it| Self::needs_cell(it)) => {
                    self.cells(name, &members, open)
                }
                Some(Ok(members)) => {
                    self.start_as(name, "Collection")?;
                    open.extend(members.into_iter().map(Task::Member));
                    open.push(Task::End);
                    Ok(())
                }
                _ => {
                    self.xml.start(name, name.to_owned())?;
                    open.extend([Task::Node(*node), Task::End]);
                    Ok(())
                }
            },
        }
    }

    /// Whether `rdf:parseType="Collection"` has no place for a member.
    const fn needs_cell(member: &Value) -> bool {
        matches!(member, Value::Literal(_) | Value::Triple(_))
    }

    /// Write a member of a list of resources.
    fn member<'t>(
        &mut self,
        member: &'t Value,
        open: &mut Vec<Task<'t>>,
    ) -> Result<(), Form1Error> {
        let description = self.names.rdf("Description");
        match member {
            Value::Iri(iri) => self.leaf(&description, "about", iri.as_str()),
            Value::Label(node) => self.leaf(&description, "nodeID", node.label()),
            Value::Node(node) => {
                open.push(Task::Node(*node));
                Ok(())
            }
            Value::Literal(_) | Value::Triple(_) => unreachable!("such a list has cells"),
        }
    }

    /// A list with literals: every cell is written, but without more
    /// indentation, so that one more member is one more pair of lines and one
    /// more end tag.
    fn cells<'t>(
        &mut self,
        name: &str,
        members: &[&'t Value],
        open: &mut Vec<Task<'t>>,
    ) -> Result<(), Form1Error> {
        self.start_as(name, "Resource")?;
        for (at, member) in members.iter().enumerate() {
            if at > 0 {
                open.push(Task::Rest);
            }
            open.push(Task::First(member));
        }
        open.push(Task::Nil);
        open.extend(members.iter().map(|_| Task::End));
        Ok(())
    }
}
