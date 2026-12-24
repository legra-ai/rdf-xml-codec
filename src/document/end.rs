//! End-element handling: completing properties, collections, and triple terms.

use rdf_structural_model::{Subject, Term, Triple};

use super::Document;
use crate::Error;
use crate::emission::Ready;
use crate::frame::Frame;

impl Document {
    pub(super) fn end(&mut self) -> Result<(), Error> {
        match self.frames.pop() {
            Some(Frame::TripleTerm(term)) => {
                let (captured, datatype) = self.output.end_capture()?;
                let object = Term::Triple(Box::new(captured));
                self.output
                    .triple(Triple::new(term.subject, term.predicate, object), datatype);
            }
            Some(Frame::Collection(collection)) => {
                let link = collection.link(Term::Iri(self.rdf.nil()), &self.rdf.rest());
                self.output.statement(link, None, collection.identity);
            }
            Some(Frame::Property) => {
                let entry = self.properties.close();
                if entry.attributes.is_empty()
                    && !entry.identity.is_some()
                    && let Some(slot) = self.output.vacant_ready()
                {
                    entry.check_object()?;
                    *slot = Ready::Property;
                    return Ok(());
                }
                let predicate = entry.take_predicate();
                let identity = std::mem::take(&mut entry.identity);
                let Some(Frame::Node(node)) = self.frames.last() else {
                    unreachable!("a property element is enclosed by a node element");
                };
                let datatype = entry.datatype_origin();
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
                    datatype,
                    identity,
                );
            }
            _ => {}
        }
        Ok(())
    }
}
