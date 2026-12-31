//! RDF/XML for a program that takes any ontology format.

use std::io;

use owl_structural_model::{
    DocumentBytes, DocumentSyntax, FormatError, FormatInput, LeftOut, PassedOver, TripleFormat,
    TripleReader,
};
use rdf_structural_model::Triple;
use tokio::io::{AsyncRead, BufReader};

use crate::{Config, EncodingError, Error, LossKind, RdfXmlReader};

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
pub struct RdfXmlTriples<R> {
    // Boxed, because its state is large.
    reader: Box<RdfXmlReader<BufReader<R>>>,
    losses: LeftOut,
}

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
        Ok(RdfXmlTriples {
            reader: Box::new(RdfXmlReader::new(bytes, config)),
            losses: LeftOut::NONE,
        })
    }
}

impl<R: AsyncRead + Send + Unpin> TripleReader for RdfXmlTriples<R> {
    async fn next_triple(&mut self) -> Result<Option<Triple>, FormatError> {
        let triple = self.reader.next_triple().await;
        while let Some(lost) = self.reader.next_loss() {
            self.losses.add(lost.kind().noun(), Some(lost.position()));
        }
        triple.map_err(|error| error.into_format_error().at(self.reader.error_position()))
    }

    /// RDF/XML has no named graphs. Comments and processing instructions are
    /// not part of an ontology.
    fn passed_over(&self) -> PassedOver {
        let mut losses = self.losses;
        losses.add_unknown(self.reader.unreported_losses());
        PassedOver::NOTHING.with_rdf_xml_losses(losses)
    }
}

impl LossKind {
    /// What was lost, for a message that has no room for its text.
    const fn noun(self) -> &'static str {
        match self {
            Self::TripleTerm => "a triple term without rdf:version=\"1.2\"",
            Self::Direction => "a base direction without rdf:version=\"1.2\"",
            Self::DirectionWithoutLanguage => {
                "the base direction of a literal without a language tag"
            }
            Self::LanguageOfTypedLiteral => "the language of a literal with a datatype",
            Self::ReservedAttribute => "an attribute that RDF/XML ignores",
        }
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
