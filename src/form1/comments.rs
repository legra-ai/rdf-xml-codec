//! Comments in a document.

use rdf_canonical_form::{Comment, NodeId, SubjectTree, Value};

use super::{Form1Error, Form1Writer, Kind, PropertyTask, Task, xml::Xml};
use crate::RDF_TYPE;

/// The comments at one property element or one member.
#[derive(Default)]
pub(super) struct Notes<'t> {
    // bounded: both by the comments of one subject.
    /// Each on a line of its own, above.
    pub(super) above: Vec<&'t Comment>,
    /// At the end of the line.
    pub(super) beside: Option<&'t Comment>,
}

impl<'t> Notes<'t> {
    /// Only one comment of one line can end a line. Others go above it.
    pub(super) fn add(
        &mut self,
        above: impl IntoIterator<Item = &'t Comment>,
        line: impl IntoIterator<Item = &'t Comment>,
    ) {
        self.above.extend(above);
        let line: Vec<_> = line.into_iter().collect();
        match line[..] {
            [only] if self.beside.is_none() && !only.text().contains('\n') => {
                self.beside = Some(only);
            }
            _ => self.above.extend(line),
        }
    }
}

/// Writes the comments at the top of a document, one after another. Between
/// two of them there is an empty line if the source has one.
#[derive(Debug, Default)]
pub struct Form1StartComments {
    is_detached: bool,
    comments: u64,
}

impl Form1StartComments {
    /// None yet.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            is_detached: false,
            comments: 0,
        }
    }

    /// The text for one more.
    ///
    /// # Errors
    ///
    /// [`Form1Error::Comment`] if XML cannot hold it.
    pub fn add(&mut self, comment: &Comment) -> Result<String, Form1Error> {
        let mut xml = Xml::default();
        if self.is_detached {
            xml.blank_line();
        }
        xml.comment(comment)?;
        self.is_detached = comment.is_detached();
        self.comments += 1;
        Ok(xml.take())
    }

    /// The text between the last one and [`Form1Writer::root`].
    #[must_use]
    pub const fn end(&self) -> &'static str {
        if self.is_detached { "\n" } else { "" }
    }

    /// How many were written.
    #[must_use]
    pub const fn comments(&self) -> u64 {
        self.comments
    }
}

impl Form1Writer<'_> {
    /// Whether XML can hold a comment with this text. It cannot have `--`,
    /// `-` at the end, or a character that XML does not have.
    #[must_use]
    pub fn accepts_comment(text: &str) -> bool {
        let is_allowed = |character| {
            matches!(character,
                '\t' | '\n' | ' '..='\u{FFFD}' | '\u{10000}'..='\u{10FFFF}')
        };
        !text.contains("--") && !text.ends_with('-') && text.chars().all(is_allowed)
    }

    /// Write a comment below everything. After the first one no subject can
    /// follow.
    ///
    /// # Errors
    ///
    /// [`Form1Error::Comment`] if XML cannot hold it.
    pub fn comment_at_end(&mut self, comment: &Comment) -> Result<(), Form1Error> {
        if self.needs_space {
            self.xml.blank_line();
        }
        self.is_empty = false;
        self.needs_space = comment.is_detached();
        self.xml.set_level(1);
        self.above(comment)
    }

    /// How many comments were written so far.
    #[must_use]
    pub const fn comments(&self) -> u64 {
        self.comments
    }

    pub(super) fn above(&mut self, comment: &Comment) -> Result<(), Form1Error> {
        self.comments += 1;
        self.xml.comment(comment)
    }

    /// Put `comment` at the end of the line that was written last.
    pub(super) fn beside(&mut self, comment: &Comment) -> Result<(), Form1Error> {
        self.comments += 1;
        self.xml.comment_beside(comment)
    }

    /// The comments above the element of a node: on the node itself, and on
    /// the type that the element name says.
    pub(super) fn above_node<'t>(
        tree: &'t SubjectTree,
        node: NodeId,
        kind: Option<&Kind<'t>>,
    ) -> Vec<&'t Comment> {
        let Some(comments) = tree.comments(node) else {
            return Vec::new();
        };
        let mut above: Vec<_> = comments.above().iter().collect();
        if let Some(kind) = kind
            && let Some(comments) = comments.property(kind.property)
        {
            above.extend(comments.above().iter().chain(comments.line()));
            if let Some(comments) = comments.value(kind.value) {
                above.extend(comments.above().iter().chain(comments.line()));
            }
        }
        above
    }

    /// The comments at a value of a property. Those on the property as a
    /// whole are at its first value.
    pub(super) fn notes<'t>(
        &mut self,
        tree: &'t SubjectTree,
        task: &PropertyTask<'t>,
        at: usize,
    ) -> Result<Notes<'t>, Form1Error> {
        let property = task.property;
        let mut notes = Notes::default();
        let is_type = property.predicate().as_str() == RDF_TYPE;
        if let Some(comments) = task.comments {
            // Those on `rdf:type` are above the element that it names.
            let has_element = is_type && task.hidden.is_some();
            if at == 0 && !has_element {
                if property.values().len() == 1 {
                    notes.add(comments.above(), comments.line());
                } else {
                    notes.above.extend(comments.above());
                    notes.above.extend(comments.line());
                }
            }
            if let Some(comments) = comments.value(at) {
                notes.add(comments.above(), comments.line());
            }
        }
        if let Value::Node(node) = property.values()[at] {
            notes.above.extend(self.above_nested(tree, node)?);
        }
        Ok(notes)
    }

    /// The comments above a node that is a value.
    pub(super) fn above_nested<'t>(
        &mut self,
        tree: &'t SubjectTree,
        node: NodeId,
    ) -> Result<Vec<&'t Comment>, Form1Error> {
        if tree.comments(node).is_none() {
            return Ok(Vec::new());
        }
        // A collection has no element of its own.
        let kind = match tree.collection(node) {
            Some(Ok(_)) => None,
            _ => self.element_type(tree, node)?,
        };
        Ok(Self::above_node(tree, node, kind.as_ref()))
    }

    /// Write the members of a collection, each as `element` makes it, with
    /// their comments.
    pub(super) fn members<'t>(
        &mut self,
        tree: &'t SubjectTree,
        node: NodeId,
        members: Vec<&'t Value>,
        open: &mut Vec<Task<'t>>,
        element: impl Fn(usize, &'t Value) -> (Option<Task<'t>>, Task<'t>),
    ) -> Result<(), Form1Error> {
        let comments = tree.collection_comments(node);
        for (at, member) in members.into_iter().enumerate() {
            let mut notes = Notes::default();
            if let Some(comments) = comments.as_ref().and_then(|it| it.member(at)) {
                let (above, line) = (comments.above(), comments.line());
                notes.add(above.iter().copied(), line.iter().copied());
            }
            if let Value::Node(node) = member {
                notes.above.extend(self.above_nested(tree, *node)?);
            }
            let (start, element) = element(at, member);
            open.extend(start);
            open.extend(notes.above.into_iter().map(Task::Above));
            open.push(element);
            open.extend(notes.beside.map(Task::Beside));
        }
        if let Some(comments) = &comments {
            open.extend(comments.end().iter().map(|&it| Task::Above(it)));
        }
        Ok(())
    }
}
