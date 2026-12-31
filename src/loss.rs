//! What a document says that its triples leave out.

use std::fmt;

use rdf_structural_model::DocumentPosition;

/// Why a part of the document is in no triple, although the document is right.
///
/// [`crate::RdfXmlReader::next_loss`] tells each one. Comments and processing
/// instructions are not among them: [`crate::RdfXmlReader::omissions`] counts
/// those.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum LossKind {
    /// A property with `rdf:parseType="Triple"` where `rdf:version` is not
    /// `1.2`. The reader leaves out the property with all that is in it, as
    /// RDF 1.2 XML Syntax prescribes, and tells of nothing else in it.
    /// [`LostData::text`] is the IRI of the property.
    TripleTerm,
    /// A base direction where `rdf:version` is neither `1.2` nor `1.2-basic`:
    /// an `its:dir`, which then has no meaning, or one from further out that
    /// an older `rdf:version` ends. [`LostData::text`] is the direction.
    Direction,
    /// The `its:dir` of an element whose text, or a property attribute, is a
    /// literal without a language tag, so that RDF has no place for it. One
    /// from further out is none, because it is about the literals with a
    /// language. [`LostData::text`] is the direction.
    DirectionWithoutLanguage,
    /// The `xml:lang` of an element with `rdf:datatype` or an XML literal,
    /// which has no language tag. One from further out is none: it is about
    /// the literals with a language. [`LostData::text`] is the language.
    LanguageOfTypedLiteral,
    /// Another attribute with a name that starts with `xml`, such as `xml:id`,
    /// which RDF/XML ignores. `xml:space` is none, because the reader keeps
    /// all white space of a literal. [`LostData::text`] is its name.
    ReservedAttribute,
}

impl LossKind {
    /// Every kind.
    pub const ALL: &'static [Self] = &[
        Self::TripleTerm,
        Self::Direction,
        Self::DirectionWithoutLanguage,
        Self::LanguageOfTypedLiteral,
        Self::ReservedAttribute,
    ];

    /// What the offending text is, for a message.
    const fn describe(self) -> &'static str {
        match self {
            Self::TripleTerm => {
                "a property with a triple term, which needs rdf:version=\"1.2\" around it"
            }
            Self::Direction => {
                "a base direction, which needs rdf:version=\"1.2\" or \"1.2-basic\" around it"
            }
            Self::DirectionWithoutLanguage => {
                "the base direction of a literal without a language tag"
            }
            Self::LanguageOfTypedLiteral => "the language of a literal with a datatype",
            Self::ReservedAttribute => "an attribute that RDF/XML ignores",
        }
    }
}

/// A part of the document that is in no triple.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LostData {
    kind: LossKind,
    text: String,
    position: DocumentPosition,
}

impl LostData {
    /// Most bytes of the document that a message repeats.
    const MAX_TEXT: usize = 256;

    /// A loss in the event that is being handled; [`Self::at`] places it.
    pub(crate) fn new(kind: LossKind, text: &str) -> Self {
        Self {
            kind,
            text: text[..text.floor_char_boundary(Self::MAX_TEXT)].to_owned(),
            position: DocumentPosition::START,
        }
    }

    pub(crate) const fn at(&mut self, position: DocumentPosition) {
        self.position = position;
    }

    #[must_use]
    pub const fn kind(&self) -> LossKind {
        self.kind
    }

    /// Where the tag starts that has the lost part. For the direction of the
    /// text of an element that is its end tag, because only that tells that
    /// the element is a literal.
    #[must_use]
    pub const fn position(&self) -> DocumentPosition {
        self.position
    }

    /// The offending text of the document; [`LossKind`] says which. Text of
    /// more than 256 bytes is cut off there, between two characters.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }
}

impl fmt::Display for LostData {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{:?} is {}", self.text, self.kind.describe())
    }
}
