//! Documents in any encoding, read in pieces of any size.

use std::num::NonZeroUsize;
use std::pin::Pin;
use std::task::{Context, Poll};

use encoding_rs::Encoding;
use iri_rfc3987::Iri;
use rdf_structural_model::Triple;
use rdf_xml_codec::{Config, DocumentPosition, Error, RdfXmlReader};
use tokio::io::{AsyncRead, ReadBuf};

/// Delivers so many bytes a time, and is not ready every other time.
pub struct Pieces<'a>(pub &'a [u8], pub usize, pub bool);

impl AsyncRead for Pieces<'_> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        self.2 = !self.2;
        if self.2 {
            cx.waker().wake_by_ref();
            return Poll::Pending;
        }
        let (now, later) = self
            .0
            .split_at(self.0.len().min(self.1).min(buffer.remaining()));
        buffer.put_slice(now);
        self.0 = later;
        Poll::Ready(Ok(()))
    }
}

/// How a test writes a document.
#[derive(Clone, Copy, Debug)]
pub enum Form {
    Utf8,
    Latin1,
    Utf16Be,
    Utf16Le,
    Table(&'static Encoding),
}

impl Form {
    pub fn encode(self, text: &str) -> Vec<u8> {
        match self {
            Self::Utf8 => text.into(),
            Self::Latin1 => text.chars().map(|c| u8::try_from(c).unwrap()).collect(),
            Self::Utf16Be => text.encode_utf16().flat_map(u16::to_be_bytes).collect(),
            Self::Utf16Le => text.encode_utf16().flat_map(u16::to_le_bytes).collect(),
            Self::Table(encoding) => {
                let (bytes, _, unmappable) = encoding.encode(text);
                assert!(!unmappable, "{text}");
                bytes.into_owned()
            }
        }
    }
}

pub fn config() -> Config {
    Config::new(
        Iri::parse_owned("urn:scope".to_owned()).unwrap(),
        Iri::parse_owned("http://e.org/".to_owned()).unwrap(),
        NonZeroUsize::new(1 << 20).unwrap(),
    )
}

/// A document with `word` in every place that takes characters.
pub fn document(name: &str, word: &str) -> String {
    format!(
        "<?xml version='1.0' encoding='{name}'?>\r\n<!-- {word} -->\n\
         <!DOCTYPE rdf:RDF [\n<!-- {word} --><!ENTITY e \"{word}&#x20AC;\">\n\
         <!ATTLIST x a CDATA '{word}'>]>\n\
         <rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#' xmlns:e='urn:e:{word}'>\n\
         <e:n{word} rdf:about='http://e.org/{word}' e:{word}='{word} \"&e;'>\n\
         <e:p{word}>{word}\n&e; {word}</e:p{word}><?p {word}?>\n<!-- {word}\n{word} -->\
         <e:l rdf:parseType='Literal'><{word} {word}='{word}'>{word}<!-- {word} --></{word}>\
         <![CDATA[{word}]]></e:l>\n<e:p>{long}</e:p>\n</e:n{word}>\n</rdf:RDF>\n<!-- {word} -->",
        long = word.repeat(900),
    )
}

pub async fn read(
    bytes: &[u8],
    piece: usize,
    config: Config,
) -> (
    Vec<(Triple, DocumentPosition)>,
    Option<DocumentPosition>,
    Result<(), Error>,
) {
    let mut reader = RdfXmlReader::new(Pieces(bytes, piece, false), config);
    let mut triples = Vec::new();
    let result = loop {
        match reader.next_triple().await {
            Ok(Some(triple)) => triples.push((triple, reader.position())),
            Ok(None) => break Ok(()),
            Err(error) => break Err(error),
        }
    };
    if result.is_ok() {
        assert_eq!(reader.omissions().comments(), 3);
        assert_eq!(reader.position().byte_offset(), bytes.len() as u64);
    }
    (triples, reader.error_position(), result)
}
