//! End-element handling: completing properties, collections, and triple terms.

use rdf_structural_model::{Subject, Term, Triple};

use super::Document;
use crate::Error;
use crate::frame::Frame;

impl Document {
    pub(super) fn end(&mut self) -> Result<(), Error> {
        match self.frames.pop() {
            Some(Frame::TripleTerm(term)) => {
                let captured = self.output.end_capture()?;
                self.output.triple(Triple::new(
                    term.subject,
                    term.predicate,
                    Term::Triple(Box::new(captured)),
                ));
            }
            Some(Frame::Collection(collection)) => {
                let link = collection.link(Term::Iri(self.rdf.nil()), &self.rdf.rest());
                self.output.statement(link, collection.identity);
            }
            Some(Frame::Property) => {
                let entry = self.properties.close();
                let predicate = entry
                    .predicate
                    .take()
                    .expect("an open property's predicate");
                let identity = std::mem::take(&mut entry.identity);
                let Some(Frame::Node(node)) = self.frames.last() else {
                    unreachable!("a property element is enclosed by a node element");
                };
                if entry.attributes.is_empty()
                    && !identity.is_some()
                    && let Some(slot) = self.output.vacant_ready()
                {
                    *slot = Some(Triple::new(
                        node.subject.clone(),
                        predicate,
                        entry.take_object(&self.rdf, &node.context)?,
                    ));
                    return Ok(());
                }
                let object = entry.take_object(&self.rdf, &node.context)?;
                let attributes = std::mem::take(&mut entry.attributes);
                if !attributes.is_empty() {
                    let subject = match &object {
                        Term::Iri(iri) => Subject::Iri(iri.clone()),
                        Term::BlankNode(blank) => Subject::BlankNode(blank.clone()),
                        _ => {
                            return Err(Error::Syntax("property attributes require a resource"));
                        }
                    };
                    let context = entry
                        .context
                        .clone()
                        .unwrap_or_else(|| node.context.clone());
                    self.output.attributes(
                        attributes,
                        subject,
                        context,
                        self.config.max_literal_bytes,
                    );
                }
                self.output.statement(
                    Triple::new(self.enclosing_subject(), predicate, object),
                    identity,
                );
            }
            _ => {}
        }
        Ok(())
    }
}
