//! Per-document parser state driven by one XML event at a time.

mod end;
mod start;

use quick_xml::events::Event;
use rdf_structural_model::{Literal, Term, Triple};

use crate::emission::Output;
use crate::frame::Frame;
use crate::local_entities::LocalEntities;
use crate::scopes::NamespaceScopes;
use crate::terms::{IdRegistry, check_text, iri, xml_whitespace};
use crate::{Config, Error, RDF};

/// Whether the document element has been completed.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum Progress {
    Reading,
    Complete,
}

pub(crate) struct Document {
    pub(crate) config: Config,
    // bounded: one frame per open element, capped by the element depth limit.
    frames: Vec<Frame>,
    root_found: bool,
    anonymous_nodes: usize,
    ids: IdRegistry,
    declaration_seen: bool,
    scopes: NamespaceScopes,
    doctype_seen: bool,
    entities: LocalEntities,
    pub(crate) output: Output,
}

impl Document {
    pub(crate) fn new(config: Config) -> Self {
        let ids = IdRegistry::new(config.max_bytes.get());
        let scopes = NamespaceScopes::new(&config.base);
        Self {
            config,
            frames: Vec::new(),
            root_found: false,
            anonymous_nodes: 0,
            ids,
            declaration_seen: false,
            scopes,
            doctype_seen: false,
            entities: LocalEntities::default(),
            output: Output::default(),
        }
    }

    /// Apply one XML event, scheduling the triples it completes.
    pub(crate) fn handle(&mut self, event: Event<'_>) -> Result<Progress, Error> {
        if let Event::Start(element) = &event {
            self.entities
                .check_start(element, self.config.max_event_bytes)?;
            self.scopes.enter(element, &self.entities)?;
        }
        let closes = matches!(event, Event::End(_));
        let progress = self.dispatch(event)?;
        if closes {
            self.scopes.leave();
        }
        Ok(progress)
    }

    fn dispatch(&mut self, event: Event<'_>) -> Result<Progress, Error> {
        if let Some(Frame::XmlLiteral(_)) = self.frames.last() {
            self.xml_literal(event)?;
            return Ok(Progress::Reading);
        }
        match event {
            Event::Start(element) => self.start(&element)?,
            Event::End(_) => self.end()?,
            Event::Text(value) => {
                check_text(value.as_ref())?;
                self.append(&value.xml10_content())?;
            }
            Event::CData(value) => {
                check_text(value.as_ref())?;
                if !matches!(self.frames.last(), Some(Frame::Property(_))) {
                    return Err(Error::Syntax("CDATA outside a property"));
                }
                self.append(&value.xml10_content())?;
            }
            Event::GeneralRef(value) => {
                if !matches!(self.frames.last(), Some(Frame::Property(_))) {
                    return Err(Error::Syntax("entity reference outside a property"));
                }
                match value.resolve_char_ref()? {
                    Some(character) => self.append(character.encode_utf8(&mut [0; 4]))?,
                    None => {
                        let name = check_text(value.as_ref())?;
                        let replacement = self
                            .entities
                            .resolve(name)
                            .ok_or(Error::Syntax("undeclared XML entity"))?
                            .to_owned();
                        self.append(&replacement)?;
                    }
                }
            }
            Event::Comment(value) => {
                check_text(value.as_ref())?;
            }
            Event::PI(value) => {
                check_text(value.as_ref())?;
            }
            Event::Decl(declaration) if !self.root_found && !self.declaration_seen => {
                if declaration.version()?.as_ref() != "1.0"
                    || declaration
                        .encoding()
                        .transpose()
                        .map_err(|_| Error::Syntax("invalid XML encoding declaration"))?
                        .is_some_and(|value| !value.eq_ignore_ascii_case("UTF-8"))
                {
                    return Err(Error::Unsupported("only UTF-8 XML 1.0"));
                }
                self.declaration_seen = true;
            }
            Event::DocType(value) if !self.root_found && !self.doctype_seen => {
                self.entities = LocalEntities::parse(&value.xml10_content())?;
                self.doctype_seen = true;
            }
            Event::DocType(_) => return Err(Error::Syntax("misplaced or repeated DOCTYPE")),
            Event::Decl(_) | Event::Empty(_) => return Err(Error::Syntax("unexpected XML event")),
            Event::Eof if self.root_found && self.frames.is_empty() => {
                return Ok(Progress::Complete);
            }
            Event::Eof => return Err(Error::Syntax("missing or incomplete RDF root")),
        }
        Ok(Progress::Reading)
    }

    fn xml_literal(&mut self, event: Event<'_>) -> Result<(), Error> {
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
            &self.entities,
        )? {
            return Ok(());
        }
        let Some(Frame::XmlLiteral(literal)) = self.frames.pop() else {
            unreachable!("XML literal frame is active");
        };
        if !literal.emit {
            return Ok(());
        }
        let lexical = literal
            .fragment
            .finish(config.xml_literals, config.max_literal_bytes)?;
        let object = Literal::typed(lexical, iri(format!("{RDF}XMLLiteral"))?)
            .map_err(|_| Error::Syntax("invalid XML literal datatype"))?;
        self.output.statement(
            Triple::new(literal.subject, literal.predicate, Term::Literal(object)),
            literal.identity,
        );
        Ok(())
    }

    fn append(&mut self, text: &str) -> Result<(), Error> {
        check_text(text)?;
        let limit = self.config.max_literal_bytes;
        match self.frames.last_mut() {
            Some(Frame::Property(p)) if p.nested_node => {
                if xml_whitespace(text) {
                    Ok(())
                } else {
                    Err(Error::Syntax("text around nested resource"))
                }
            }
            Some(Frame::Property(p)) => {
                if text.len() > limit - p.text.len() {
                    return Err(Error::LiteralLimit { limit });
                }
                p.text.push_str(text);
                Ok(())
            }
            _ if xml_whitespace(text) => Ok(()),
            _ => Err(Error::Syntax("unexpected text outside a property")),
        }
    }
}
