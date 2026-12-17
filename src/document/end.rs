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
                let p = self.properties.pop();
                let object = match p.value {
                    PropertyValue::Object(object) if p.text.is_empty() => object,
                    PropertyValue::Object(_) => {
                        return Err(Error::Syntax("text in resource property"));
                    }
                    PropertyValue::Typed(datatype) => Term::Literal(
                        Literal::typed(p.text, datatype)
                            .map_err(|_| Error::Syntax("invalid typed literal"))?,
                    ),
                    PropertyValue::Text => Term::Literal(p.context.string(p.text, &self.rdf)?),
                };
                if !p.attributes.is_empty() {
                    let subject = match &object {
                        Term::Iri(iri) => Subject::Iri(iri.clone()),
                        Term::BlankNode(blank) => Subject::BlankNode(blank.clone()),
                        _ => {
                            return Err(Error::Syntax("property attributes require a resource"));
                        }
                    };
                    self.output.attributes(
                        p.attributes,
                        subject,
                        p.context,
                        self.config.max_literal_bytes,
                    );
                }
                self.output.statement(
                    Triple::new(self.enclosing_subject(), p.predicate, object),
                    p.identity,
                );
            }
            _ => {}
        }
        Ok(())
    }
}
