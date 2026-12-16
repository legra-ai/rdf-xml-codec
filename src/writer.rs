//! Asynchronous RDF/XML output for simple graph statements.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use rdf_structural_model::{BlankNodeId, LiteralFacets, Subject, Term, Triple};
use tokio::io::{AsyncWrite, AsyncWriteExt};

use crate::attributes::{ncname_char, ncname_start, reserved_rdf_name};
use crate::{RDF, Syntax, XML};

const START: &[u8] = b"<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n";
const START_RDF12: &[u8] = b"<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" xmlns:its=\"http://www.w3.org/2005/11/its\" rdf:version=\"1.2\" its:version=\"2.0\">\n";
const END: &[u8] = b"</rdf:RDF>\n";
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
        self.fragment.description(triple, self.rdf12, 0)?;
        self.stopped = true;
        if !self.started {
            let start = if self.rdf12 { START_RDF12 } else { START };
            self.sink.write_all(start).await?;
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
            let start = if self.rdf12 { START_RDF12 } else { START };
            self.sink.write_all(start).await?;
        }
        self.sink.write_all(END).await?;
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
        rdf12: bool,
        depth: usize,
    ) -> Result<(), WriteError> {
        let predicate = triple.predicate().as_str();
        if predicate.len() > self.limit - self.bytes.len() {
            return Err(WriteError::FragmentLimit { limit: self.limit });
        }
        let syntax = if rdf12 { Syntax::Rdf12 } else { Syntax::Rdf11 };
        let (namespace, local) = predicate_name(predicate, syntax)?;
        self.put("<rdf:Description")?;
        match triple.subject() {
            Subject::Iri(iri) => self.attr("rdf:about", iri.as_str())?,
            Subject::BlankNode(blank) => self.blank(blank)?,
            Subject::Extension(never) => match *never {},
        }
        self.put("><p:")?;
        self.put(local)?;
        self.attr("xmlns:p", namespace)?;
        match triple.object() {
            Term::Iri(iri) => {
                self.attr("rdf:resource", iri.as_str())?;
                self.put("/>")?;
            }
            Term::BlankNode(blank) => {
                self.blank(blank)?;
                self.put("/>")?;
            }
            Term::Literal(literal) => {
                match literal.metadata().facets() {
                    LiteralFacets::None => {
                        self.attr("rdf:datatype", literal.metadata().datatype().as_str())?
                    }
                    LiteralFacets::Language(language) => {
                        self.attr("xml:lang", language.as_str())?
                    }
                    LiteralFacets::Directional {
                        language,
                        direction,
                    } if rdf12 => {
                        self.attr("xml:lang", language.as_str())?;
                        self.attr("its:dir", direction.as_str())?;
                    }
                    LiteralFacets::Directional { .. } => {
                        return Err(WriteError::Unsupported("directional literal"));
                    }
                }
                self.put(">")?;
                self.escape(literal.lexical(), false)?;
                self.close_property(local)?;
            }
            Term::Triple(inner) if rdf12 => {
                if depth == MAX_TRIPLE_TERM_DEPTH {
                    return Err(WriteError::Unsupported("triple term nesting exceeds 30"));
                }
                self.attr("rdf:parseType", "Triple")?;
                self.put(">")?;
                self.description(inner, rdf12, depth + 1)?;
                self.close_property(local)?;
            }
            Term::Triple(_) => return Err(WriteError::Unsupported("triple term")),
            Term::Extension(never) => match *never {},
        }
        self.put("</rdf:Description>\n")
    }

    fn close_property(&mut self, local: &str) -> Result<(), WriteError> {
        self.put("</p:")?;
        self.put(local)?;
        self.put(">")
    }

    fn attr(&mut self, name: &str, value: &str) -> Result<(), WriteError> {
        self.put(" ")?;
        self.put(name)?;
        self.put("=\"")?;
        self.escape(value, true)?;
        self.put("\"")
    }

    fn blank(&mut self, blank: &BlankNodeId) -> Result<(), WriteError> {
        self.put(" rdf:nodeID=\"b")?;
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

fn predicate_name(iri: &str, syntax: Syntax) -> Result<(&str, &str), WriteError> {
    if let Some(local) = iri.strip_prefix(RDF)
        && (matches!(local, "li" | "Description") || reserved_rdf_name(local, syntax))
    {
        return Err(WriteError::Unsupported("reserved RDF predicate name"));
    }
    let suffix_start = iri
        .char_indices()
        .rev()
        .find_map(|(index, character)| {
            (!ncname_char(character)).then_some(index + character.len_utf8())
        })
        .unwrap_or(0);
    for (index, character) in iri[suffix_start..].char_indices() {
        if !ncname_start(character) {
            continue;
        }
        let (namespace, local) = iri.split_at(suffix_start + index);
        if namespace != XML
            && namespace != "http://www.w3.org/2000/xmlns/"
            && Iri::parse(namespace).is_ok()
        {
            return Ok((namespace, local));
        }
    }
    Err(WriteError::Unsupported(
        "predicate without a supported XML name split",
    ))
}
