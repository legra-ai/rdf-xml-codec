//! The triple that waits to be taken or lent.

use rdf_structural_model::{DatatypeOrigin, Subject, Term, Triple};

use super::Document;
use crate::Error;
use crate::emission::Ready;
use crate::frame::{Frame, Node};
use crate::terms::{lent_subject, lent_triple};

/// What one pull gives, and how a document gives it.
pub(crate) trait Pulled: Sized {
    /// The next completed triple, if one is scheduled.
    fn pull(document: &mut Document) -> Result<Option<Self>, Error>;
}

impl Pulled for Triple {
    // Each arm builds its triple in the result: a triple is large to move.
    #[inline]
    fn pull(document: &mut Document) -> Result<Option<Self>, Error> {
        if document.output.is_empty() {
            return Ok(None);
        }
        match document.output.ready() {
            Ready::Empty => document.next_scheduled(),
            Ready::Triple(..) => Ok(document.output.take_triple()),
            Ready::Property => {
                document.output.clear_ready();
                let node = Document::described(&document.frames);
                let property = document.properties.closed_mut();
                document.output.note_datatype(property.datatype_origin());
                Ok(Some(Self::new(
                    node.subject.clone(),
                    property.take_predicate(),
                    property.take_object(&document.rdf, &node.context)?,
                )))
            }
            Ready::Type(_) => Ok(document.output.take_type().map(|name| {
                Self::new(
                    Document::described(&document.frames).subject.clone(),
                    document.rdf.type_().clone(),
                    Term::Iri(name),
                )
            })),
        }
    }
}

/// A triple that stays in the document until the next pull.
pub(crate) struct Held;

impl Pulled for Held {
    fn pull(document: &mut Document) -> Result<Option<Self>, Error> {
        if document.output.is_empty() {
            return Ok(None);
        }
        if matches!(document.output.ready(), Ready::Empty) {
            let Some(triple) = document.next_scheduled()? else {
                return Ok(None);
            };
            document.output.hold(triple);
        }
        let datatype = match document.output.ready() {
            Ready::Triple(_, datatype) => *datatype,
            Ready::Property => document.properties.closed().datatype_origin(),
            Ready::Type(_) | Ready::Empty => None,
        };
        document.output.note_datatype(datatype);
        document.lent = true;
        Ok(Some(Self))
    }
}

impl Document {
    /// The next triple that is not in the ready slot.
    fn next_scheduled(&mut self) -> Result<Option<Triple>, Error> {
        self.output.next(&self.rdf, &mut self.scopes.held)
    }

    /// How the literal of the last triple got its datatype.
    pub(crate) const fn datatype_origin(&self) -> Option<DatatypeOrigin> {
        self.output.datatype_origin()
    }

    /// Forget the last triple, and drop it if it was lent.
    #[inline]
    pub(crate) fn release(&mut self) {
        self.output.note_datatype(None);
        if std::mem::take(&mut self.lent) {
            if matches!(self.output.ready(), Ready::Property) {
                self.properties.closed_mut().forget();
            }
            self.output.clear_ready();
        }
    }

    /// The triple that [`Held`] found, in the text that the document holds.
    pub(crate) fn lent(&self) -> Triple<&str> {
        let subject = || -> Subject<&str> { lent_subject(&Self::described(&self.frames).subject) };
        match self.output.ready() {
            Ready::Empty => unreachable!("a triple was lent"),
            Ready::Triple(triple, _) => lent_triple(triple),
            Ready::Property => {
                let property = self.properties.closed();
                let context = &Self::described(&self.frames).context;
                Triple::new(
                    subject(),
                    property.predicate().borrow(),
                    property.lent_object(&self.rdf, context),
                )
            }
            Ready::Type(name) => Triple::new(
                subject(),
                self.rdf.type_().borrow(),
                Term::Iri(name.borrow()),
            ),
        }
    }

    /// The node element that the ready triple is about: the innermost frame.
    fn described(frames: &[Frame]) -> &Node {
        match frames.last() {
            Some(Frame::Node(node)) => node,
            _ => unreachable!("the ready triple describes the innermost node"),
        }
    }
}
