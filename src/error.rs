//! Terminal reader failures.

use std::sync::Arc;

use rdf_structural_model::DocumentPosition;
use xml_input::{DoctypeError, EncodingError, ReadError};

/// A terminal read failure.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("XML parsing failed: {0}")]
    Xml(#[from] quick_xml::Error),
    /// The characters of the document cannot be read.
    #[error("{0}")]
    Encoding(#[from] EncodingError),
    #[error("RDF/XML input I/O failed: {0}")]
    Io(Arc<std::io::Error>),
    #[error("document exceeds the {limit}-byte input budget")]
    InputLimit { limit: usize },
    #[error("resolved rdf:ID values exceed the {limit}-byte document state budget")]
    IdLimit { limit: usize },
    #[error("declared namespace prefixes exceed the {limit}-byte document state budget")]
    PrefixLimit { limit: usize },
    /// The comments that wait for what they belong to are longer than the
    /// limit that `RdfXmlReader::with_comments` was given.
    #[error("comments exceed the {limit}-byte budget")]
    CommentLimit { limit: usize },
    #[error("XML event exceeds the {limit}-byte input budget")]
    EventLimit { limit: usize },
    #[error("RDF/XML lexical literal exceeds the {limit}-byte budget")]
    LiteralLimit { limit: usize },
    /// The text of an XML literal is longer than the limit for one literal.
    /// It can be longer than its source, because each element outside another
    /// one declares the namespaces that it uses, and references are expanded.
    /// [`Config::with_state_limits`](crate::Config::with_state_limits) sets
    /// the limit.
    #[error(
        "the text of the XML literal that starts in line {} (byte {}), written as canonical XML, \
         is longer than the limit of {limit} bytes; Config::with_state_limits can raise it",
        start.line(),
        start.byte_offset()
    )]
    XmlLiteralLimit {
        limit: usize,
        /// Where the content of the literal starts. The reader's
        /// `error_position` is where its text became too long.
        start: DocumentPosition,
    },
    /// An IRI is too long once it is resolved or its prefix is expanded.
    /// [`Config::with_resolved_iri_limit`](crate::Config::with_resolved_iri_limit)
    /// sets the limit for one that this makes longer, and
    /// [`Config::with_state_limits`](crate::Config::with_state_limits) that for
    /// any.
    #[error("resolved IRI exceeds {limit} bytes")]
    IriLimit { limit: usize },
    /// The base is longer than an IRI may be that it makes longer, so no
    /// relative reference is resolved against it. See
    /// [`Config::with_resolved_iri_limit`](crate::Config::with_resolved_iri_limit).
    #[error("the base IRI exceeds {limit} bytes, so nothing is resolved against it")]
    BaseLimit { limit: usize },
    /// The names, bases and namespaces that the open elements hold are too long
    /// together. See
    /// [`Config::with_nested_text_limit`](crate::Config::with_nested_text_limit).
    #[error("the text that open elements hold exceeds {limit} bytes")]
    NestedTextLimit { limit: usize },
    #[error("RDF/XML input exceeds the {limit}-element nesting budget")]
    DepthLimit { limit: usize },
    #[error("RDF/XML triple terms nest deeper than {limit}")]
    TripleTermLimit { limit: usize },
    /// The document uses an entity that is not in it.
    #[error("XML entity {name} is external, and nothing external is ever fetched")]
    ExternalEntity { name: String },
    /// The document uses an entity that it does not declare itself. Its
    /// DOCTYPE names an external DTD or refers to a parameter entity, which
    /// may declare it.
    #[error("undeclared XML entity: the external DTD and parameter entities were not read")]
    ExternalSubset,
    #[error("XML entity references nest deeper than {limit}")]
    EntityDepthLimit { limit: usize },
    #[error("expanded XML entity text exceeds the {limit}-byte budget")]
    EntityExpansionLimit { limit: usize },
    #[error("unsupported RDF/XML construct: {0}")]
    Unsupported(&'static str),
    /// A valid relative IRI reference where no base is in force. Give one to
    /// [`Config::new`](crate::Config::new) or set `xml:base` in the document.
    #[error("relative IRI <{reference}> without a base")]
    RelativeIri {
        /// The reference, with its entities expanded: `#x` for `rdf:ID="x"`,
        /// and the expanded name for a name in a relative namespace.
        reference: Box<str>,
    },
    #[error("invalid RDF/XML qualified name: {0}")]
    Name(#[from] iri_namespace::ExpansionError),
    #[error("invalid RDF/XML: {0}")]
    Syntax(&'static str),
    #[error("a pending read was cancelled; the reader does not resume")]
    Interrupted,
    #[error("the reader already failed and yields no further triples")]
    Failed,
}

impl Error {
    /// Whether the error is about the document as a whole: its encoding is not
    /// one that can be read, however much of it was read to see that.
    pub(crate) const fn is_at_start(&self) -> bool {
        matches!(
            self,
            Self::Encoding(
                EncodingError::Unsupported { .. }
                    | EncodingError::Contradiction { .. }
                    | EncodingError::NoByteOrderMark
                    | EncodingError::DeclarationLimit { .. }
            )
        )
    }

    /// Whether the error is about the document, not about reading it.
    pub(crate) const fn is_in_document(&self) -> bool {
        !matches!(self, Self::Io(_) | Self::Interrupted | Self::Failed)
    }
}

impl From<ReadError> for Error {
    fn from(error: ReadError) -> Self {
        match error {
            ReadError::Io(error) => Self::Io(Arc::new(error)),
            ReadError::Encoding(error) => Self::Encoding(error),
        }
    }
}

impl From<DoctypeError> for Error {
    fn from(error: DoctypeError) -> Self {
        match error {
            DoctypeError::Syntax(message) => Self::Syntax(message),
            DoctypeError::Unsupported(message) => Self::Unsupported(message),
            DoctypeError::ExternalEntity { name } => Self::ExternalEntity { name },
            DoctypeError::ExternalSubset => Self::ExternalSubset,
            DoctypeError::DepthLimit { limit } => Self::EntityDepthLimit { limit },
            DoctypeError::ExpansionLimit { limit } => Self::EntityExpansionLimit { limit },
            DoctypeError::TagLimit { limit } => Self::EventLimit { limit },
        }
    }
}

impl Error {
    /// Whether the document needs more than a limit allows, so that another
    /// [`Config`](crate::Config) may read it. The fixed limits on what entities
    /// and defaults add count too.
    #[must_use]
    pub const fn is_limit(&self) -> bool {
        match self {
            Self::InputLimit { .. }
            | Self::IdLimit { .. }
            | Self::PrefixLimit { .. }
            | Self::CommentLimit { .. }
            | Self::EventLimit { .. }
            | Self::LiteralLimit { .. }
            | Self::XmlLiteralLimit { .. }
            | Self::IriLimit { .. }
            | Self::BaseLimit { .. }
            | Self::NestedTextLimit { .. }
            | Self::DepthLimit { .. }
            | Self::TripleTermLimit { .. }
            | Self::EntityDepthLimit { .. }
            | Self::EntityExpansionLimit { .. }
            | Self::Encoding(EncodingError::DeclarationLimit { .. }) => true,
            Self::Xml(_)
            | Self::Encoding(_)
            | Self::Io(_)
            | Self::ExternalEntity { .. }
            | Self::ExternalSubset
            | Self::Unsupported(_)
            | Self::RelativeIri { .. }
            | Self::Name(_)
            | Self::Syntax(_)
            | Self::Interrupted
            | Self::Failed => false,
        }
    }
}
