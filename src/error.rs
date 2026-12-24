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
    #[error("XML event exceeds the {limit}-byte input budget")]
    EventLimit { limit: usize },
    #[error("RDF/XML lexical literal exceeds the {limit}-byte budget")]
    LiteralLimit { limit: usize },
    #[error("RDF/XML literal canonicalization failed: {0}")]
    XmlCanonical(#[from] rdf_reasoning::RdfXmlCanonicalError),
    #[error("RDF/XML input exceeds the {limit}-element nesting budget")]
    DepthLimit { limit: usize },
    #[error("external XML entity {name} is never fetched")]
    ExternalEntity { name: String },
    #[error("external XML DTD subset is never fetched")]
    ExternalSubset,
    #[error("XML entity references nest deeper than {limit}")]
    EntityDepthLimit { limit: usize },
    #[error("expanded XML entity text exceeds the {limit}-byte budget")]
    EntityExpansionLimit { limit: usize },
    #[error("unsupported RDF/XML construct: {0}")]
    Unsupported(&'static str),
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
