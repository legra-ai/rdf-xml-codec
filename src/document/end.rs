//! End-element handling: completing properties, collections, and triple terms.

use rdf_structural_model::{Subject, Term, Triple};

use super::Document;
use crate::Error;
use crate::attributes::Attributes;
use crate::emission::Ready;
use crate::frame::{Frame, PropertyValue};

impl Document {
    pub(super) fn end(&mut self) -> Result<(), Error> {
        match self.frames.pop() {
            Some(Frame::TripleTerm(term)) => {
                let (captured, datatype) = self.output.end_capture(&mut self.scopes.held)?;
                let object = Term::Triple(Box::new(captured));
                let statement = Triple::new(term.subject, term.predicate, object);
                self.saw_term_end(&statement);
                self.output.triple(statement, datatype);
            }
            Some(Frame::Collection(collection)) => {
                let link = collection.link(Term::Iri(self.rdf.nil()), &self.rdf.rest());
                self.saw_collection_end(&collection, &link);
                self.output.statement(link, None, collection.identity);
            }
            Some(Frame::Property) => {
                let is_unwatched = self.is_unwatched();
                let entry = self.properties.close();
                if let Some(context) = &entry.context
                    && matches!(entry.value, PropertyValue::Text)
                {
                    self.losses.note_texts(context, 1);
                }
                if is_unwatched
                    && entry.attributes.is_empty()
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
                    if let Some(context) = &entry.context {
                        self.losses
                            .note_texts(context, Attributes::texts_of(&attributes));
                    }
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
                let statement = Triple::new(self.enclosing_subject(), predicate, object);
                self.saw_property_end(Some(&statement));
                self.output.statement(statement, datatype, identity);
            }
            Some(Frame::Node(node)) => self.saw_node_end(&node.subject),
            _ => {}
        }
        Ok(())
    }
}
