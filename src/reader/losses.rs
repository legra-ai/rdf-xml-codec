//! What a reader left out of the triples.

use super::RdfXmlReader;
use crate::{LossKind, LostData};

impl<R> RdfXmlReader<R> {
    /// The next part of the document that no triple has, although the
    /// document says it, in document order. `None` when there is no other one
    /// so far.
    ///
    /// Reading is the same whether or not a caller asks. Ask after each
    /// triple, before using it, and also after the end of the document or an
    /// error: a loss waits before the first triple that comes after it in the
    /// document is returned. At most 128 losses wait;
    /// [`Self::unreported_losses`] counts the others.
    ///
    /// ```
    /// # async fn read(config: rdf_xml_codec::Config) -> Result<(), rdf_xml_codec::Error> {
    /// use rdf_xml_codec::{LossKind, RdfXmlReader};
    ///
    /// // `rdf:version="1.2"` is missing.
    /// let document = r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"
    ///     xmlns:ex="http://example.org/">
    ///   <rdf:Description rdf:about="http://example.org/a">
    ///     <ex:says rdf:parseType="Triple">
    ///       <rdf:Description rdf:about="http://example.org/b" ex:p="v"/>
    ///     </ex:says>
    ///   </rdf:Description>
    /// </rdf:RDF>"#;
    /// let mut reader = RdfXmlReader::from_text(document, config);
    /// assert!(reader.next_triple().await?.is_none());
    /// let lost = reader.next_loss().unwrap();
    /// assert_eq!(lost.kind(), LossKind::TripleTerm);
    /// assert_eq!(lost.text(), "http://example.org/says");
    /// assert_eq!(lost.position().line().get(), 4);
    /// # Ok(())
    /// # }
    /// # let scope = iri_rfc3987::Iri::parse_owned("urn:scope".to_owned()).unwrap();
    /// # let limit = std::num::NonZeroUsize::new(4096).unwrap();
    /// # let config = rdf_xml_codec::Config::without_base(scope, limit);
    /// # let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
    /// # runtime.block_on(read(config)).unwrap();
    /// ```
    pub fn next_loss(&mut self) -> Option<LostData> {
        self.document.losses.take()
    }

    /// How many losses of `kind` there were so far, also those that
    /// [`Self::next_loss`] has given or will not give.
    #[must_use]
    pub const fn losses_of(&self, kind: LossKind) -> u64 {
        self.document.losses.count(kind)
    }

    /// How many losses [`Self::next_loss`] will not give, because too many
    /// were waiting.
    #[must_use]
    pub const fn unreported_losses(&self) -> u64 {
        self.document.losses.omitted()
    }
}
