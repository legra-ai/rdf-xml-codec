//! End-element handling: completing properties, collections, and triple terms.

use rdf_structural_model::{Literal, Subject, Term, Triple};

use super::Document;
use crate::Error;
use crate::frame::{Frame, PropertyValue};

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
                let text = std::mem::take(&mut entry.text);
                let object = if matches!(entry.value, PropertyValue::Text) {
                    Term::Literal(entry.context.string(text, &self.rdf)?)
                } else {
                    match std::mem::replace(&mut entry.value, PropertyValue::Text) {
                        PropertyValue::Object(object) if text.is_empty() => object,
                        PropertyValue::Object(_) => {
                            return Err(Error::Syntax("text in resource property"));
                        }
                        PropertyValue::Typed(datatype) => Term::Literal(
                            Literal::typed(text, datatype)
                                .map_err(|_| Error::Syntax("invalid typed literal"))?,
                        ),
                        PropertyValue::Text => unreachable!("a text value is checked first"),
                    }
                };
                let predicate = entry
                    .predicate
                    .take()
                    .expect("an open property's predicate");
                let identity = std::mem::take(&mut entry.identity);
                let attributes = std::mem::take(&mut entry.attributes);
                if !attributes.is_empty() {
                    let subject = match &object {
                        Term::Iri(iri) => Subject::Iri(iri.clone()),
                        Term::BlankNode(blank) => Subject::BlankNode(blank.clone()),
                        _ => {
                            return Err(Error::Syntax("property attributes require a resource"));
                        }
                    };
                    let context = entry.context.clone();
                    self.output.attributes(
                        attributes,
                        subject,
                        context,
                        self.config.max_literal_bytes,
                    );
                }
                let subject = self.enclosing_subject();
                if !identity.is_some()
                    && let Some(slot) = self.output.vacant_ready()
                {
                    *slot = Some(Triple::new(subject, predicate, object));
                } else {
                    self.output
                        .statement(Triple::new(subject, predicate, object), identity);
                }
            }
            _ => {}
        }
        Ok(())
    }
}
