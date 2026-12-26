//! Per-document parser state driven by one XML event at a time.

mod end;
#[cfg(not(feature = "document-writer"))]
mod no_sights;
mod ready;
#[cfg(feature = "document-writer")]
mod remarks;
#[cfg(feature = "document-writer")]
mod sights;
mod start;

use std::num::NonZeroUsize;

use iri_namespace::PrefixLabel;
use iri_rfc3987::IriRef;
use quick_xml::events::Event;
use rdf_structural_model::{DatatypeOrigin, Literal, Subject, Term, Triple};

use crate::base::Base;
use crate::datatype::LastDatatype;
use crate::emission::Output;
use crate::frame::{Frame, Node};
use crate::language_contexts::LanguageContexts;
use crate::local_entities::LocalEntities;
use crate::ordinal::NodeOrdinal;
use crate::property_stack::PropertyStack;
use crate::reader::Omission;
use crate::scopes::{NamespaceScopes, ScopeBuffers};
use crate::terms::{IdRegistry, check_text, checked_content, xml_whitespace};
use crate::vocabulary::Vocabulary;
use crate::{Config, Error};

pub(crate) use self::ready::{Held, Pulled};

/// Whether the document element has been completed.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum Progress {
    Reading,
    /// The event is not part of the graph.
    Omitted(Omission),
    Complete,
}

pub(crate) struct Document {
    pub(crate) config: Config,
    // bounded: one frame per open element, capped by the element depth limit.
    frames: Vec<Frame>,
    root_found: bool,
    anonymous_nodes: usize,
    /// Top-level node elements started so far.
    top_nodes: u64,
    ids: IdRegistry,
    declaration_seen: bool,
    /// Whether the XML declaration says `standalone="yes"`.
    standalone: bool,
    scopes: NamespaceScopes,
    doctype_seen: bool,
    entities: LocalEntities,
    output: Output,
    rdf: Vocabulary,
    datatypes: LastDatatype,
    properties: PropertyStack,
    languages: LanguageContexts,
    /// Whether the ready triple was lent, so that the next pull drops it.
    lent: bool,
    /// The comments, for a caller that wants them.
    #[cfg(feature = "document-writer")]
    remarks: Option<Box<remarks::Remarks>>,
}

/// The allocations that one document leaves for the next: empty but for the
/// constant vocabulary and the names its scopes remember.
pub(crate) struct DocumentBuffers {
    // bounded: empty, with room for `KEPT_FRAMES`.
    frames: Vec<Frame>,
    scopes: ScopeBuffers,
    rdf: Vocabulary,
    properties: PropertyStack,
}

impl DocumentBuffers {
    /// Open elements whose allocation is worth keeping.
    const KEPT_FRAMES: usize = 16;
}

impl Default for DocumentBuffers {
    fn default() -> Self {
        Self {
            frames: Vec::new(),
            scopes: ScopeBuffers::default(),
            rdf: Vocabulary::default(),
            properties: PropertyStack::new(),
        }
    }
}

impl Document {
    pub(crate) fn new(mut config: Config, buffers: DocumentBuffers) -> Self {
        let ids = IdRegistry::new(config.max_id_bytes.unwrap_or(config.max_bytes).get());
        let scopes = NamespaceScopes::new(
            Base::of_document(config.base.take()),
            config.memory_plan().name_cache,
            config.max_prefix_bytes.map(NonZeroUsize::get),
            buffers.scopes,
        );
        Self {
            config,
            frames: buffers.frames,
            root_found: false,
            anonymous_nodes: 0,
            top_nodes: 0,
            ids,
            declaration_seen: false,
            standalone: false,
            scopes,
            doctype_seen: false,
            entities: LocalEntities::default(),
            output: Output::default(),
            rdf: buffers.rdf,
            datatypes: LastDatatype::default(),
            properties: buffers.properties,
            languages: LanguageContexts::default(),
            lent: false,
            #[cfg(feature = "document-writer")]
            remarks: None,
        }
    }

    /// The emptied allocations, for another document; every part that
    /// describes this document is dropped.
    pub(crate) fn into_buffers(self) -> DocumentBuffers {
        let mut frames = self.frames;
        frames.clear();
        frames.shrink_to(DocumentBuffers::KEPT_FRAMES);
        DocumentBuffers {
            frames,
            scopes: self.scopes.into_buffers(),
            rdf: self.rdf,
            properties: self.properties.emptied(),
        }
    }

    /// The first binding of every prefix so far, when the caller asked.
    pub(crate) fn declared_prefixes(
        &self,
    ) -> impl Iterator<Item = (&PrefixLabel<String>, &IriRef<String>)> {
        self.scopes.declared()
    }

    /// Every distinct binding of a prefix so far, when the caller asked.
    pub(crate) fn prefix_declarations(
        &self,
    ) -> impl Iterator<Item = (&PrefixLabel<String>, &IriRef<String>)> {
        self.scopes.every_declared()
    }

    /// The top-level node element of the last triple: an event is only
    /// handled once the triples of those before it are taken.
    pub(crate) const fn node_ordinal(&self) -> NodeOrdinal {
        NodeOrdinal::latest(self.top_nodes)
    }

    /// Refuse a document that grows too much by its entity references, of
    /// which `read` tells how many bytes were read.
    #[inline]
    pub(crate) fn check_growth(&self, read: impl FnOnce() -> u64) -> Result<(), Error> {
        self.entities.check_growth(read)
    }

    /// Apply one XML event, scheduling the triples it completes.
    pub(crate) fn handle(&mut self, event: Event<'_>) -> Result<Progress, Error> {
        if let Event::Start(element) = &event
            && let Some(element) = self
                .entities
                .complete(element, self.config.max_event_bytes)?
        {
            return self.apply(Event::Start(element));
        }
        self.apply(event)
    }

    fn apply(&mut self, event: Event<'_>) -> Result<Progress, Error> {
        if let Event::Start(element) = &event {
            self.entities
                .check_start(element, self.config.max_event_bytes)?;
            self.scopes.enter(element, &self.entities)?;
        }
        let closes = matches!(event, Event::End(_));
        let breaks = self.before(&event);
        let progress = self.dispatch(event)?;
        self.after(breaks);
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
                let raw = value.as_ref();
                if !self.collects_text() && xml_whitespace(raw) {
                    // Whitespace between elements needs no EOL normalization.
                    return Ok(Progress::Reading);
                }
                self.push_text(&checked_content(raw, || value.xml10_content())?)?;
            }
            Event::CData(value) => {
                let content = checked_content(value.as_ref(), || value.xml10_content())?;
                if !matches!(self.frames.last(), Some(Frame::Property)) {
                    return Err(Error::Syntax("CDATA outside a property"));
                }
                self.push_text(&content)?;
            }
            Event::GeneralRef(value) => {
                if !matches!(self.frames.last(), Some(Frame::Property)) {
                    return Err(Error::Syntax("entity reference outside a property"));
                }
                match value.resolve_char_ref()? {
                    Some(character) => self.append(character.encode_utf8(&mut [0; 4]))?,
                    None => {
                        let name = check_text(value.as_ref())?;
                        let replacement = self.entities.expand(name)?.to_owned();
                        self.append(&replacement)?;
                    }
                }
            }
            Event::Comment(value) => {
                check_text(value.as_ref())?;
                return Ok(Progress::Omitted(Omission::Comment));
            }
            Event::PI(value) => {
                check_text(value.as_ref())?;
                return Ok(Progress::Omitted(Omission::Instruction));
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
                self.standalone =
                    matches!(declaration.standalone(), Some(Ok(value)) if value.as_ref() == "yes");
            }
            Event::DocType(value) if !self.root_found && !self.doctype_seen => {
                self.entities = LocalEntities::parse(&value.xml10_content(), self.standalone)?;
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

    /// Apply an event inside an XML literal, apart from the events of the
    /// graph, which are far more frequent.
    #[inline(never)]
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
            &mut self.entities,
        )? {
            return Ok(());
        }
        let Some(Frame::XmlLiteral(literal)) = self.frames.pop() else {
            unreachable!("XML literal frame is active");
        };
        if !literal.emit {
            self.saw_property_end(None);
            return Ok(());
        }
        let lexical = literal
            .fragment
            .finish(config.xml_literals, config.max_literal_bytes)?;
        let object = Literal::typed(lexical, self.rdf.xml_literal())
            .map_err(|_| Error::Syntax("invalid XML literal datatype"))?;
        let statement = Triple::new(literal.subject, literal.predicate, Term::Literal(object));
        self.saw_property_end(Some(&statement));
        self.output
            .statement(statement, Some(DatatypeOrigin::Implied), literal.identity);
        Ok(())
    }

    /// Open a frame. The stack grows one frame at a time: its depth is
    /// bounded and reached early, so doubling would only waste memory.
    fn push_frame(&mut self, frame: Frame) {
        self.frames.reserve_exact(1);
        self.frames.push(frame);
    }

    /// The node element enclosing the innermost property element, which is
    /// the innermost frame.
    fn property_node(frames: &[Frame]) -> &Node {
        match frames.iter().rev().nth(1) {
            Some(Frame::Node(node)) => node,
            _ => unreachable!("a property element is enclosed by a node element"),
        }
    }

    /// The subject of the innermost open node element, which encloses every
    /// property element.
    fn enclosing_subject(&self) -> Subject {
        match self.frames.last() {
            Some(Frame::Node(node)) => node.subject.clone(),
            _ => unreachable!("a property element is enclosed by a node element"),
        }
    }

    /// Skip a whitespace-only text if it would change nothing: no literal
    /// collects it and no XML literal records it.
    pub(crate) fn skips(&mut self, space: &str) -> bool {
        let is_literal = matches!(self.frames.last(), Some(Frame::XmlLiteral(_)));
        let skips = !is_literal && !self.collects_text();
        if skips {
            self.passed_space(space);
        }
        skips
    }

    /// Whether character data accumulates into a property literal.
    fn collects_text(&self) -> bool {
        matches!(self.frames.last(), Some(Frame::Property))
            && self.properties.last().is_some_and(|p| !p.nested_node)
    }

    fn append(&mut self, text: &str) -> Result<(), Error> {
        check_text(text)?;
        self.push_text(text)
    }

    /// Add character data already checked for XML 1.0 characters.
    fn push_text(&mut self, text: &str) -> Result<(), Error> {
        let limit = self.config.max_literal_bytes;
        match self.frames.last_mut() {
            Some(Frame::Property) if self.properties.innermost().nested_node => {
                if xml_whitespace(text) {
                    Ok(())
                } else {
                    Err(Error::Syntax("text around nested resource"))
                }
            }
            Some(Frame::Property) => {
                let p = self.properties.innermost();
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

#[cfg(test)]
mod tests {
    use super::{DocumentBuffers, Frame};
    use crate::frame::Property;
    use crate::property_stack::PropertyStack;
    use crate::scopes::{ScopeBuffers, Scoped};

    #[test]
    fn retained_element_state_is_small() {
        let bytes = DocumentBuffers::KEPT_FRAMES * size_of::<Frame>()
            + PropertyStack::KEPT_ENTRIES * size_of::<Property>()
            + ScopeBuffers::KEPT_DECLARATIONS * size_of::<Scoped>();
        // `ReaderBuffers` documents 5 KiB, of which names and constant
        // terms take less than 1 KiB.
        assert!(bytes <= 4 * 1024, "{bytes} bytes");
    }
}
