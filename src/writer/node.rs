//! The node element left open between writes, so that consecutive
//! statements about one subject share it.
//!
//! The writer keeps only the newest node open. Its state is bounded: the
//! subject and the bound namespace are capped by the fragment limit that
//! admitted them, and at most [`MAX_ATTRIBUTES`] attribute names are kept.

use iri_namespace::QNameSplit;
use rdf_structural_model::{BlankNodeId, Subject};

/// Property attributes remembered on one open start tag; later plain
/// literals of the subject become property elements.
const MAX_ATTRIBUTES: usize = 16;

/// The prefix a node element binds for its type and property attributes.
pub(super) const NODE_PREFIX: &str = "n";

/// The subject of the open node, compared without allocating.
#[derive(Default)]
struct SubjectKey {
    blank: bool,
    // bounded: one IRI or blank scope, capped by the fragment limit.
    text: String,
    // bounded: one blank label, capped by the fragment limit.
    label: String,
}

impl SubjectKey {
    fn matches(&self, subject: &Subject) -> bool {
        match subject {
            Subject::Iri(iri) => !self.blank && self.text == iri.as_str(),
            Subject::BlankNode(blank) => self.matches_blank(blank),
            Subject::Extension(never) => match *never {},
        }
    }

    fn matches_blank(&self, blank: &BlankNodeId) -> bool {
        self.blank && self.text == blank.scope().as_str() && self.label == blank.label()
    }

    fn set(&mut self, subject: &Subject) {
        self.text.clear();
        self.label.clear();
        match subject {
            Subject::Iri(iri) => {
                self.blank = false;
                self.text.push_str(iri.as_str());
            }
            Subject::BlankNode(blank) => {
                self.blank = true;
                self.text.push_str(blank.scope().as_str());
                self.label.push_str(blank.label());
            }
            Subject::Extension(never) => match *never {},
        }
    }
}

/// The open node element.
#[derive(Default)]
pub(super) struct OpenNode {
    open: bool,
    subject: SubjectKey,
    /// The local name of a typed node element; empty for `rdf:Description`.
    // bounded: one NCName, capped by the fragment limit.
    type_local: String,
    /// Whether the start tag still accepts attributes.
    start_tag_open: bool,
    /// Whether [`NODE_PREFIX`] is bound on the start tag.
    bound: bool,
    /// The namespace bound to [`NODE_PREFIX`], kept for reuse when unbound.
    // bounded: one namespace, capped by the fragment limit.
    namespace: String,
    // bounded: at most MAX_ATTRIBUTES NCNames, each capped by the fragment limit.
    attributes: Vec<String>,
}

/// What the next statement does to the open node, decided before any of
/// its bytes are committed.
pub(super) enum NodeUpdate<'t> {
    /// A property element follows inside the open node.
    Element,
    /// A plain literal joins the open start tag as a property attribute.
    Attribute(QNameSplit<'t>),
    /// A different subject opens a new node.
    Open {
        subject: &'t Subject,
        typed: Option<QNameSplit<'t>>,
        first: FirstStatement<'t>,
    },
}

/// How the statement that opened a node is written.
pub(super) enum FirstStatement<'t> {
    /// Its `rdf:type` became the node element name.
    Type,
    /// A property attribute on the new start tag.
    Attribute(QNameSplit<'t>),
    /// A property element inside the new node.
    Element,
}

impl OpenNode {
    /// Whether `subject` is the open node's subject.
    pub(super) fn holds(&self, subject: &Subject) -> bool {
        self.open && self.subject.matches(subject)
    }

    pub(super) const fn is_open(&self) -> bool {
        self.open
    }

    pub(super) const fn start_tag_open(&self) -> bool {
        self.open && self.start_tag_open
    }

    /// The local name of the typed node element, if it is typed.
    pub(super) fn type_local(&self) -> Option<&str> {
        Some(self.type_local.as_str()).filter(|local| !local.is_empty())
    }

    /// The namespace bound to [`NODE_PREFIX`] on the open node.
    pub(super) fn namespace(&self) -> Option<&str> {
        (self.open && self.bound).then_some(self.namespace.as_str())
    }

    /// Whether the open start tag can take `name` as a property attribute,
    /// binding [`NODE_PREFIX`] when it is still free.
    pub(super) fn accepts_attribute(&self, name: QNameSplit<'_>) -> bool {
        self.start_tag_open()
            && self.attributes.len() < MAX_ATTRIBUTES
            && (!self.bound || self.namespace == name.namespace())
            && !self.attributes.iter().any(|local| local == name.local())
    }

    /// Commits a rendered statement's effect.
    pub(super) fn apply(&mut self, update: NodeUpdate<'_>) {
        match update {
            NodeUpdate::Element => self.start_tag_open = false,
            NodeUpdate::Attribute(name) => self.add_attribute(name),
            NodeUpdate::Open {
                subject,
                typed,
                first,
            } => {
                self.open = true;
                self.subject.set(subject);
                self.type_local.clear();
                self.bound = false;
                self.attributes.clear();
                self.start_tag_open = true;
                if let Some(typed) = typed {
                    self.type_local.push_str(typed.local());
                    self.bind(typed.namespace());
                }
                match first {
                    FirstStatement::Type => {}
                    FirstStatement::Attribute(name) => self.add_attribute(name),
                    FirstStatement::Element => self.start_tag_open = false,
                }
            }
        }
    }

    fn add_attribute(&mut self, name: QNameSplit<'_>) {
        if !self.bound {
            self.bind(name.namespace());
        }
        self.attributes.push(name.local().to_owned());
    }

    fn bind(&mut self, namespace: &str) {
        self.namespace.clear();
        self.namespace.push_str(namespace);
        self.bound = true;
    }

    /// Marks the node closed after its end tag was written.
    pub(super) fn close(&mut self) {
        self.open = false;
    }
}
