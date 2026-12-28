//! The events inside an XML literal.

use quick_xml::events::Event;
use rdf_structural_model::{DatatypeOrigin, DocumentPosition, Literal, Term, Triple};

use super::{Document, Progress};
use crate::Error;
use crate::frame::Frame;

impl Document {
    /// Apply an event inside an XML literal, apart from the events of the
    /// graph, which are far more frequent.
    #[inline(never)]
    pub(super) fn xml_literal(&mut self, event: Event<'_>) -> Result<Progress, Error> {
        let config = &self.config;
        let remaining_depth = config.max_depth.saturating_sub(self.frames.len());
        let Some(Frame::XmlLiteral(literal)) = self.frames.last_mut() else {
            unreachable!("XML literal frame is active");
        };
        if !literal.fragment.consume(
            event,
            &self.scopes,
            config.max_literal_bytes,
            remaining_depth,
            config.max_depth,
            &mut self.entities,
        )? {
            return Ok(match literal.start {
                None => Progress::XmlLiteral,
                Some(_) => Progress::Reading,
            });
        }
        let Some(Frame::XmlLiteral(literal)) = self.frames.pop() else {
            unreachable!("XML literal frame is active");
        };
        if !literal.emit {
            self.saw_property_end(None);
            return Ok(Progress::Reading);
        }
        let lexical = literal.fragment.finish();
        let object = Literal::typed(lexical, self.rdf.xml_literal())
            .map_err(|_| Error::Syntax("invalid XML literal datatype"))?;
        let statement = Triple::new(literal.subject, literal.predicate, Term::Literal(object));
        self.saw_property_end(Some(&statement));
        self.output
            .statement(statement, Some(DatatypeOrigin::Implied), literal.identity);
        Ok(Progress::Reading)
    }

    /// The content of the open XML literal starts at `position`.
    pub(crate) fn start_xml_literal(&mut self, position: DocumentPosition) {
        if let Some(Frame::XmlLiteral(literal)) = self.frames.last_mut() {
            literal.start = Some(position);
        }
    }

    /// Say which XML literal is too long, if it is one. The event at
    /// `position` is what does not fit.
    pub(crate) fn locate(&self, error: Error, position: DocumentPosition) -> Error {
        match (error, self.frames.last()) {
            (Error::LiteralLimit { limit }, Some(Frame::XmlLiteral(literal))) => {
                Error::XmlLiteralLimit {
                    limit,
                    start: literal.start.unwrap_or(position),
                }
            }
            (error, _) => error,
        }
    }
}
