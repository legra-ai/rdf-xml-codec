//! What the parser tells [`Remarks`] about the elements. Each method does
//! nothing for a reader that skips comments.

use quick_xml::events::Event;
use rdf_canonical_form::{Comment, DocumentPlace};
use rdf_structural_model::{DocumentPosition, Subject, Triple};

use super::{Document, remarks::Remarks};
use crate::Error;
use crate::frame::{Collection, Frame};
use crate::terms::{subject_term, xml_whitespace};

impl Document {
    pub(crate) fn keep_comments(&mut self, limit: usize) {
        self.remarks = Some(Box::new(Remarks::new(limit)));
    }

    pub(crate) fn take_comments(&mut self) -> Vec<(DocumentPlace, Comment)> {
        self.remarks
            .as_mut()
            .map(|it| it.take())
            .unwrap_or_default()
    }

    /// Note the comment `markup`, whose event was handled.
    pub(crate) fn comment(
        &mut self,
        markup: &str,
        position: DocumentPosition,
    ) -> Result<(), Error> {
        match &mut self.remarks {
            Some(remarks) => remarks.comment(markup, position),
            None => Ok(()),
        }
    }

    /// Whether elements need not be looked at.
    #[inline]
    pub(super) fn is_unwatched(&self) -> bool {
        self.remarks.is_none()
    }

    #[inline]
    pub(super) fn passed_space(&mut self, space: &str) {
        if let Some(remarks) = &mut self.remarks {
            remarks.space(space);
        }
    }

    /// The text of an event other than a comment and white space.
    #[inline]
    pub(super) fn before(&mut self, event: &Event<'_>) -> Option<u64> {
        let remarks = self.remarks.as_mut()?;
        match event {
            Event::Comment(_) => None,
            Event::Text(text) if xml_whitespace(text.as_ref()) => {
                remarks.space(text.as_ref());
                None
            }
            Event::Eof => {
                remarks.finish();
                None
            }
            other => {
                remarks.before_markup();
                let breaks = match other {
                    Event::Start(start) => Self::breaks(start.as_ref()),
                    Event::Text(text) => Self::breaks(text.as_ref()),
                    Event::CData(text) => Self::breaks(text.as_ref()),
                    _ => 0,
                };
                Some(breaks)
            }
        }
    }

    fn breaks(text: &str) -> u64 {
        text.matches('\n').count() as u64
    }

    /// The event with these line breaks was handled.
    #[inline]
    pub(super) fn after(&mut self, breaks: Option<u64>) {
        if let (Some(remarks), Some(breaks)) = (&mut self.remarks, breaks) {
            remarks.after_markup(breaks);
        }
    }

    #[inline]
    pub(super) fn saw_root(&mut self) {
        if let Some(remarks) = &mut self.remarks {
            remarks.root();
        }
    }

    /// The node element of `subject` starts in the innermost element.
    #[inline]
    pub(super) fn saw_node(&mut self, subject: &Subject, has_statements: bool) {
        let Some(remarks) = &mut self.remarks else {
            return;
        };
        match self.frames.last() {
            Some(Frame::Property | Frame::TripleTerm(_)) => remarks.nested(has_statements),
            Some(Frame::Collection(collection)) => {
                if let Some(cell) = &collection.tail {
                    let cell = Subject::BlankNode(cell.clone());
                    let member = Triple::new(cell, self.rdf.first(), subject_term(subject));
                    remarks.value(member, has_statements);
                }
            }
            _ => remarks.subject(subject, has_statements),
        }
    }

    /// The innermost node element, which has just been closed.
    #[inline]
    pub(super) fn saw_node_end(&mut self, subject: &Subject) {
        if let Some(remarks) = &mut self.remarks {
            remarks.end_node(subject);
            // `rdf:parseType="Resource"` is a node and a property in one.
            if matches!(self.frames.last(), Some(Frame::Node(_))) {
                remarks.end_resource();
            }
        }
    }

    #[inline]
    pub(super) fn saw_property(&mut self) {
        if let Some(remarks) = &mut self.remarks {
            remarks.property();
        }
    }

    /// The open property element says `statement`, and is a node as well.
    #[inline]
    pub(super) fn saw_resource(&mut self, statement: &Triple) {
        if let Some(remarks) = &mut self.remarks {
            remarks.resource(statement);
        }
    }

    #[inline]
    pub(super) fn saw_term(&mut self) {
        if let Some(remarks) = &mut self.remarks {
            remarks.start_term();
        }
    }

    #[inline]
    pub(super) fn saw_term_end(&mut self, statement: &Triple) {
        if let Some(remarks) = &mut self.remarks {
            remarks.end_term();
            remarks.end_property(Some(statement.clone()), None);
        }
    }

    #[inline]
    pub(super) fn saw_property_end(&mut self, statement: Option<&Triple>) {
        if let Some(remarks) = &mut self.remarks {
            remarks.end_property(statement.cloned(), None);
        }
    }

    #[inline]
    pub(super) fn saw_collection_end(&mut self, collection: &Collection, link: &Triple) {
        let Some(remarks) = &mut self.remarks else {
            return;
        };
        let last = collection.tail.clone();
        let statement = match (&collection.head, &last) {
            (Some(head), Some(_)) => Triple::new(
                collection.subject.clone(),
                collection.predicate.clone(),
                rdf_structural_model::Term::BlankNode(head.clone()),
            ),
            _ => link.clone(),
        };
        remarks.end_property(Some(statement), last);
    }
}
