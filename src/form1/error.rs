//! What RDF/XML cannot say in canonical form 1.

/// Why a graph cannot be written as RDF/XML.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Form1Error {
    /// The end of a property cannot be the name of an XML element, and RDF/XML
    /// has no other way to write a property.
    #[error("cannot write the property <{property}>: no part at its end is an XML name")]
    UnnamedProperty {
        /// The property.
        property: String,
    },
    /// The property is a word of the RDF/XML syntax, such as `rdf:li`.
    #[error("cannot write the property <{property}>: its name has another meaning in RDF/XML")]
    ReservedProperty {
        /// The property.
        property: String,
    },
    /// An element name needs a prefix that was not given, or that XML cannot
    /// use.
    #[error("no prefix that XML can use is declared for <{namespace}>")]
    NoPrefix {
        /// The namespace.
        namespace: String,
    },
    /// A character that XML 1.0 cannot represent.
    #[error("XML cannot represent the character U+{:04X} in {text:?}", u32::from(*.character))]
    Character {
        /// The character.
        character: char,
        /// The text it occurs in.
        text: String,
    },
    /// XML cannot hold a comment with `--` in it, `-` at its end, or a
    /// character that XML 1.0 does not have.
    #[error("XML cannot represent the comment {text:?}")]
    Comment {
        /// The text of the comment.
        text: String,
    },
    /// The elements nest too deep.
    #[error("the elements nest deeper than {limit} levels")]
    Depth {
        /// The limit.
        limit: usize,
    },
}
