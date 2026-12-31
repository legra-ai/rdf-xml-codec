//! The text that the open elements hold together.

use rdf_structural_model::{BlankNodeId, LiteralFacets, Subject, Term, Triple};

use crate::Error;
use crate::frame::PropertyValue;

/// Counts the text that is held until an element closes: its name, namespace
/// declarations, base, language, subject, predicate and value. Short names can
/// stand for long IRIs, so it is counted as it is resolved. Text that an
/// element shares with the one around it counts once.
pub(crate) struct HeldText {
    bytes: usize,
    /// What the triples hold that are the content of an open triple term.
    captured: usize,
    limit: usize,
    /// `bytes` before each open element.
    // bounded: one number per open element, capped by the depth limit.
    before: Vec<usize>,
}

impl HeldText {
    /// The least default: over 60 KB for each of the default levels.
    const LEAST: usize = 4 << 20;
    /// What a namespace declaration or a property attribute counts besides its
    /// text. A document can have many with a few bytes of text each.
    pub(crate) const ENTRY: usize = 128;
    /// The longest texts of which any combination may be held.
    const TEXTS: usize = 32;

    /// The default for tags of at most `event_bytes`.
    pub(crate) fn default_limit(event_bytes: usize) -> usize {
        event_bytes.saturating_mul(Self::TEXTS).max(Self::LEAST)
    }

    pub(crate) const fn new(limit: usize) -> Self {
        Self {
            bytes: 0,
            captured: 0,
            limit,
            before: Vec::new(),
        }
    }

    /// An element starts.
    #[inline]
    pub(crate) fn enter(&mut self) {
        self.before.push(self.bytes);
    }

    /// The innermost element ended, and what it held is gone.
    #[inline]
    pub(crate) fn leave(&mut self) {
        if let Some(bytes) = self.before.pop() {
            self.bytes = bytes;
        }
    }

    /// Hold `bytes` until the innermost element ends.
    #[inline]
    pub(crate) fn hold(&mut self, bytes: usize) -> Result<(), Error> {
        self.bytes = self.bytes.saturating_add(bytes);
        self.check()
    }

    /// Give up `bytes` that the innermost element held.
    #[inline]
    pub(crate) const fn release(&mut self, bytes: usize) {
        self.bytes -= bytes;
    }

    /// Hold the content of a triple term until that ends.
    pub(crate) fn capture(&mut self, bytes: usize) -> Result<(), Error> {
        self.captured = self.captured.saturating_add(bytes);
        self.check()
    }

    pub(crate) const fn release_captured(&mut self, bytes: usize) {
        self.captured -= bytes;
    }

    #[inline]
    fn check(&self) -> Result<(), Error> {
        if self.bytes.saturating_add(self.captured) > self.limit {
            return Err(self.exceeded());
        }
        Ok(())
    }

    #[cold]
    #[inline(never)]
    const fn exceeded(&self) -> Error {
        Error::NestedTextLimit { limit: self.limit }
    }
}

/// How many bytes of text a value owns.
pub(crate) trait OwnText {
    fn text_bytes(&self) -> usize;
}

impl OwnText for BlankNodeId {
    fn text_bytes(&self) -> usize {
        self.scope().as_str().len() + self.label().len()
    }
}

impl OwnText for Subject {
    #[inline]
    fn text_bytes(&self) -> usize {
        match self {
            Self::Iri(iri) => iri.as_str().len(),
            Self::BlankNode(blank) => blank.text_bytes(),
            Self::Extension(never) => match *never {},
        }
    }
}

impl OwnText for Term {
    fn text_bytes(&self) -> usize {
        match self {
            Self::Iri(iri) => iri.as_str().len(),
            Self::BlankNode(blank) => blank.text_bytes(),
            Self::Literal(literal) => {
                let metadata = literal.metadata();
                let language = match metadata.facets() {
                    LiteralFacets::None => 0,
                    LiteralFacets::Language(language)
                    | LiteralFacets::Directional { language, .. } => language.as_str().len(),
                };
                literal.lexical().len() + metadata.datatype().as_str().len() + language
            }
            Self::Triple(triple) => triple.text_bytes(),
            Self::Extension(never) => match *never {},
        }
    }
}

impl OwnText for Triple {
    fn text_bytes(&self) -> usize {
        self.subject().text_bytes() + self.predicate().as_str().len() + self.object().text_bytes()
    }
}

impl OwnText for PropertyValue {
    #[inline]
    fn text_bytes(&self) -> usize {
        match self {
            Self::Text => 0,
            Self::Typed(datatype) => datatype.as_str().len(),
            Self::Object(object) => object.text_bytes(),
        }
    }
}
