//! Asynchronous RDF/XML output for simple graph statements.

use std::num::NonZeroUsize;

use rdf_structural_model::{BlankNodeId, LiteralFacets, Subject, Term, Triple};
use tokio::io::{AsyncWrite, AsyncWriteExt};

use self::names::Names;

mod names;

/// The `xml` prefix is predeclared by XML and never bound in the writer's
/// prefix map, whose RDF/XML syntax refuses reserved `xml` labels.
const XML_LANG: &str = "xml:lang";
// The wrapper and two element levels per description must fit the default
// reader's 64-element depth budget.
const MAX_TRIPLE_TERM_DEPTH: usize = 30;

/// A statement that cannot be rendered, an output limit, or a sink failure.
#[derive(Debug, thiserror::Error)]
pub enum WriteError {
    #[error("RDF/XML sink failed: {0}")]
    Io(#[from] std::io::Error),
    #[error("RDF/XML statement fragment exceeds {limit} bytes")]
    FragmentLimit { limit: usize },
    #[error("RDF/XML cannot write predicate <{predicate}> as an XML element name")]
    UnwritablePredicate { predicate: String },
    #[error("RDF/XML cannot write this value: {0}")]
    Unsupported(&'static str),
    #[error("the writer stopped during an earlier output operation")]
    Stopped,
}

/// An RDF/XML writer that emits each statement in a separate description.
///
/// At most one bounded fragment is held while awaiting the output. Dropping a
/// pending write or receiving an I/O error stops the writer because partial
/// XML may already have reached the sink. Rejected values and fragment limits
/// are detected before any bytes from that call are written.
pub struct Writer<W> {
    sink: W,
    fragment: Fragment,
    names: Names,
    rdf12: bool,
    started: bool,
    stopped: bool,
}

impl<W: AsyncWrite + Unpin> Writer<W> {
    /// Write RDF 1.1. The fragment bound excludes the fixed document tags.
    pub fn new(sink: W, max_fragment_bytes: NonZeroUsize) -> Self {
        Self::with_version(sink, max_fragment_bytes, false)
    }

    /// Write RDF 1.2 with ITS metadata for directional literals.
    /// The fragment bound excludes the fixed document tags.
    pub fn new_rdf12(sink: W, max_fragment_bytes: NonZeroUsize) -> Self {
        Self::with_version(sink, max_fragment_bytes, true)
    }

    fn with_version(sink: W, max_fragment_bytes: NonZeroUsize, rdf12: bool) -> Self {
        Self {
            sink,
            fragment: Fragment {
                bytes: Vec::new(),
                limit: max_fragment_bytes.get(),
            },
            names: Names::new(rdf12),
            rdf12,
            started: false,
            stopped: false,
        }
    }

    /// Render one triple and await its complete delivery to the sink.
    pub async fn write(&mut self, triple: &Triple) -> Result<(), WriteError> {
        if self.stopped {
            return Err(WriteError::Stopped);
        }
        self.fragment.bytes.clear();
        self.fragment
            .description(triple, &self.names, self.rdf12, 0)?;
        self.stopped = true;
        if !self.started {
            self.sink.write_all(self.names.start.as_bytes()).await?;
            self.started = true;
        }
        self.sink.write_all(&self.fragment.bytes).await?;
        self.stopped = false;
        Ok(())
    }

    /// Write the closing tag and flush the sink, including for an empty graph.
    pub async fn finish(mut self) -> Result<W, WriteError> {
        if self.stopped {
            return Err(WriteError::Stopped);
        }
        if !self.started {
            self.sink.write_all(self.names.start.as_bytes()).await?;
        }
        self.sink.write_all(self.names.end.as_bytes()).await?;
        self.sink.flush().await?;
        Ok(self.sink)
    }
}

struct Fragment {
    // bounded: one triple's XML, refused beyond the configured fragment limit.
    bytes: Vec<u8>,
    limit: usize,
}

impl Fragment {
    fn put(&mut self, text: &str) -> Result<(), WriteError> {
        if text.len() > self.limit - self.bytes.len() {
            return Err(WriteError::FragmentLimit { limit: self.limit });
        }
        let required = self.bytes.len() + text.len();
        if required > self.bytes.capacity() {
            let target = required.max(self.bytes.capacity().saturating_mul(2).min(self.limit));
            self.bytes.reserve_exact(target - self.bytes.len());
        }
        self.bytes.extend_from_slice(text.as_bytes());
        Ok(())
    }

    fn description(
        &mut self,
        triple: &Triple,
        names: &Names,
        rdf12: bool,
        depth: usize,
    ) -> Result<(), WriteError> {
        let predicate = triple.predicate().as_str();
        if predicate.len() > self.limit - self.bytes.len() {
            return Err(WriteError::FragmentLimit { limit: self.limit });
        }
        let property = names.property(predicate)?;
        let element = property.qname();
        self.put("<")?;
        self.put(&names.description)?;
        match triple.subject() {
            Subject::Iri(iri) => self.attr(&names.about, iri.as_str())?,
            Subject::BlankNode(blank) => self.blank(&names.node_id, blank)?,
            Subject::Extension(never) => match *never {},
        }
        self.put("><")?;
        self.put(&element)?;
        if let Some(declaration) = property.declaration() {
            self.put(" ")?;
            self.put(&declaration)?;
        }
        match triple.object() {
            Term::Iri(iri) => {
                self.attr(&names.resource, iri.as_str())?;
                self.put("/>")?;
            }
            Term::BlankNode(blank) => {
                self.blank(&names.node_id, blank)?;
                self.put("/>")?;
            }
            Term::Literal(literal) => {
                match literal.metadata().facets() {
                    LiteralFacets::None => {
                        self.attr(&names.datatype, literal.metadata().datatype().as_str())?
                    }
                    LiteralFacets::Language(language) => self.attr(XML_LANG, language.as_str())?,
                    LiteralFacets::Directional {
                        language,
                        direction,
                    } if rdf12 => {
                        self.attr(XML_LANG, language.as_str())?;
                        self.attr(&names.its_dir, direction.as_str())?;
                    }
                    LiteralFacets::Directional { .. } => {
                        return Err(WriteError::Unsupported("directional literal"));
                    }
                }
                self.put(">")?;
                self.escape(literal.lexical(), false)?;
                self.close_property(&element)?;
            }
            Term::Triple(inner) if rdf12 => {
                if depth == MAX_TRIPLE_TERM_DEPTH {
                    return Err(WriteError::Unsupported("triple term nesting exceeds 30"));
                }
                self.attr(&names.parse_type, "Triple")?;
                self.put(">")?;
                self.description(inner, names, rdf12, depth + 1)?;
                self.close_property(&element)?;
            }
            Term::Triple(_) => return Err(WriteError::Unsupported("triple term")),
            Term::Extension(never) => match *never {},
        }
        self.put("</")?;
        self.put(&names.description)?;
        self.put(">\n")
    }

    fn close_property(&mut self, element: &str) -> Result<(), WriteError> {
        self.put("</")?;
        self.put(element)?;
        self.put(">")
    }

    fn attr(&mut self, name: &str, value: &str) -> Result<(), WriteError> {
        self.put(" ")?;
        self.put(name)?;
        self.put("=\"")?;
        self.escape(value, true)?;
        self.put("\"")
    }

    fn blank(&mut self, name: &str, blank: &BlankNodeId) -> Result<(), WriteError> {
        self.put(" ")?;
        self.put(name)?;
        self.put("=\"b")?;
        self.hex(blank.scope().as_str())?;
        self.put("_")?;
        self.hex(blank.label())?;
        self.put("\"")
    }

    fn hex(&mut self, text: &str) -> Result<(), WriteError> {
        const DIGITS: &[u8; 16] = b"0123456789abcdef";
        for byte in text.bytes() {
            let pair = [
                DIGITS[usize::from(byte >> 4)],
                DIGITS[usize::from(byte & 15)],
            ];
            self.put(std::str::from_utf8(&pair).expect("ASCII hex digits"))?;
        }
        Ok(())
    }

    fn escape(&mut self, text: &str, attribute: bool) -> Result<(), WriteError> {
        // Copy each run of characters that need no escaping in one step.
        let mut run = 0;
        for (index, c) in text.char_indices() {
            let replacement = match c {
                '<' => "&lt;",
                '>' => "&gt;",
                '&' => "&amp;",
                '"' if attribute => "&quot;",
                '\n' if attribute => "&#xA;",
                '\t' if attribute => "&#x9;",
                '\r' => "&#xD;",
                '\n'
                | '\t'
                | '\u{20}'..='\u{d7ff}'
                | '\u{e000}'..='\u{fffd}'
                | '\u{10000}'..='\u{10ffff}' => continue,
                _ => return Err(WriteError::Unsupported("invalid XML 1.0 character")),
            };
            self.put(&text[run..index])?;
            self.put(replacement)?;
            run = index + c.len_utf8();
        }
        self.put(&text[run..])
    }
}
