//! Terminal reader failures.

/// A terminal read failure.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("XML parsing failed: {0}")]
    Xml(#[from] quick_xml::Error),
    #[error("RDF/XML input I/O failed: {0}")]
    Io(std::sync::Arc<std::io::Error>),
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
    #[error("RDF/XML literal canonicalization failed: {0}")]
    XmlCanonical(#[from] rdf_reasoning::RdfXmlCanonicalError),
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
    /// Whether the error is about the document, not about reading it.
    pub(crate) const fn is_in_document(&self) -> bool {
        !matches!(self, Self::Io(_) | Self::Interrupted | Self::Failed)
    }
}
