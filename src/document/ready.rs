//! The triple that waits to be taken or lent.

use rdf_structural_model::{Subject, Term, Triple};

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
    fn pull(document: &mut Document) -> Result<Option<Self>, Error> {
        match document.output.ready() {
            // A triple moves straight from where it waits into the result.
            Ready::Empty => document.output.next(&document.rdf),
            _ => document.take_ready().map(Some),
        }
    }
}

/// A triple that stays in the document until the next pull.
pub(crate) struct Held;

impl Pulled for Held {
    fn pull(document: &mut Document) -> Result<Option<Self>, Error> {
        if matches!(document.output.ready(), Ready::Empty) {
            let Some(triple) = document.output.next(&document.rdf)? else {
                return Ok(None);
            };
            document.output.hold(triple);
        }
        document.lent = true;
        Ok(Some(Self))
    }
}

impl Document {
    /// Drop the triple that was lent, if any.
    #[inline]
    pub(crate) fn release(&mut self) {
        if std::mem::take(&mut self.lent) && matches!(self.output.take_ready(), Ready::Property) {
            self.properties.closed_mut().forget();
        }
    }

    fn take_ready(&mut self) -> Result<Triple, Error> {
        match self.output.take_ready() {
            Ready::Empty => unreachable!("a triple is ready"),
            Ready::Triple(triple) => Ok(triple),
            Ready::Property => {
                let node = Self::described(&self.frames);
                let property = self.properties.closed_mut();
                Ok(Triple::new(
                    node.subject.clone(),
                    property.take_predicate(),
                    property.take_object(&self.rdf, &node.context)?,
                ))
            }
            Ready::Type(name) => Ok(Triple::new(
                Self::described(&self.frames).subject.clone(),
                self.rdf.type_.clone(),
                Term::Iri(name),
            )),
        }
    }

    /// The triple that [`Held`] found, in the text that the document holds.
    pub(crate) fn lent(&self) -> Triple<&str> {
        let subject = || -> Subject<&str> { lent_subject(&Self::described(&self.frames).subject) };
        match self.output.ready() {
            Ready::Empty => unreachable!("a triple was lent"),
            Ready::Triple(triple) => lent_triple(triple),
            Ready::Property => {
                let property = self.properties.closed();
                let context = &Self::described(&self.frames).context;
                Triple::new(
                    subject(),
                    property.predicate().borrow(),
                    property.lent_object(&self.rdf, context),
                )
            }
            Ready::Type(name) => {
                Triple::new(subject(), self.rdf.type_.borrow(), Term::Iri(name.borrow()))
            }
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
