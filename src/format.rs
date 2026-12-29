//! RDF/XML for a program that takes any ontology format.

use std::io;

use owl_structural_model::{
    DocumentBytes, DocumentSyntax, FormatError, FormatInput, PassedOver, TripleFormat, TripleReader,
};
use rdf_structural_model::Triple;
use tokio::io::{AsyncRead, BufReader};

use crate::{Config, EncodingError, Error, RdfXmlReader};

/// Reads the triples of RDF/XML documents for a loader or a tool that takes
/// any [`TripleFormat`].
///
/// A blank node is scoped to its document, and a relative IRI is resolved
/// against its location. The document has at most as many bytes as the caller
/// lets a codec hold ([`FormatInput::held_bytes`]); the other limits are those
/// of [`Config::new`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RdfXmlFormat;

/// The triples of one RDF/XML document.
pub struct RdfXmlTriples<R>(
    // Boxed, because its state is large.
    Box<RdfXmlReader<BufReader<R>>>,
);

impl TripleFormat for RdfXmlFormat {
    type Triples<S>
        = RdfXmlTriples<S::Reader>
    where
        S: DocumentBytes + 'static;

    fn reads(&self, syntax: DocumentSyntax) -> bool {
        syntax == DocumentSyntax::RdfXml
    }

    async fn triples<S: DocumentBytes + 'static>(
        &self,
        input: &mut FormatInput<'_, S>,
    ) -> Result<Self::Triples<S>, FormatError> {
        let iri = input.location().iri().clone();
        let config = Config::new(iri.clone(), iri, input.held_bytes());
        let bytes = BufReader::new(input.read().await?);
        Ok(RdfXmlTriples(Box::new(RdfXmlReader::new(bytes, config))))
    }
}

impl<R: AsyncRead + Send + Unpin> TripleReader for RdfXmlTriples<R> {
    async fn next_triple(&mut self) -> Result<Option<Triple>, FormatError> {
        match self.0.next_triple().await {
            Ok(triple) => Ok(triple),
            Err(error) => Err(error.into_format_error().at(self.0.error_position())),
        }
    }

    /// RDF/XML has no named graphs. Comments and processing instructions are
    /// not part of an ontology.
    fn passed_over(&self) -> PassedOver {
        PassedOver::NOTHING
    }
}

impl Error {
    fn into_format_error(self) -> FormatError {
        match self {
            Self::Io(error) | Self::Xml(quick_xml::Error::Io(error)) => {
                FormatError::read_failed(io::Error::new(error.kind(), error))
            }
            Self::InputLimit { .. }
            | Self::IdLimit { .. }
            | Self::PrefixLimit { .. }
            | Self::CommentLimit { .. }
            | Self::EventLimit { .. }
            | Self::LiteralLimit { .. }
            | Self::XmlLiteralLimit { .. }
            | Self::DepthLimit { .. }
            | Self::TripleTermLimit { .. }
            | Self::EntityDepthLimit { .. }
            | Self::EntityExpansionLimit { .. }
            | Self::Encoding(EncodingError::DeclarationLimit { .. }) => FormatError::limit(self),
            Self::Xml(_)
            | Self::Encoding(_)
            | Self::ExternalEntity { .. }
            | Self::ExternalSubset
            | Self::Unsupported(_)
            | Self::RelativeIri { .. }
            | Self::Name(_)
            | Self::Syntax(_)
            | Self::Interrupted
            | Self::Failed => FormatError::decode(self),
        }
    }
}

impl<R> std::fmt::Debug for RdfXmlTriples<R> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RdfXmlTriples")
            .finish_non_exhaustive()
    }
}
