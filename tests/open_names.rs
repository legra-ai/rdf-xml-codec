//! The names of open elements count towards the limit on nested text.

use std::num::NonZeroUsize;
use std::pin::Pin;
use std::task::{Context, Poll};

use iri_rfc3987::Iri;
use rdf_xml_codec::{Config, DocumentPosition, Error, RdfXmlReader, XmlLiteralMode};
use tokio::io::{AsyncRead, ReadBuf};

/// Gives at most `size` bytes at a time.
struct Pieces<'a> {
    rest: &'a [u8],
    size: usize,
}

impl AsyncRead for Pieces<'_> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let count = self.rest.len().min(self.size).min(buffer.remaining());
        let (now, later) = self.rest.split_at(count);
        buffer.put_slice(now);
        self.rest = later;
        Poll::Ready(Ok(()))
    }
}

/// A document and how it is read.
struct Reading<'a> {
    document: &'a str,
    mode: XmlLiteralMode,
}

impl Reading<'_> {
    /// More than the documents here hold.
    const PLENTY: usize = 1 << 20;

    /// Read the document in pieces of `size` bytes when open elements may hold
    /// `limit`. Returns the byte of the tag that is too much, if one is.
    async fn refused(&self, size: usize, limit: usize) -> Option<usize> {
        let iri = |text: &str| Iri::parse_owned(text.to_owned()).unwrap();
        let config = Config::new(iri("urn:scope"), iri("urn:base"), NonZeroUsize::MAX)
            .with_xml_literals(self.mode)
            .with_nested_text_limit(NonZeroUsize::new(limit).unwrap());
        let rest = self.document.as_bytes();
        let mut reader = RdfXmlReader::new(Pieces { rest, size }, config);
        loop {
            match reader.next_triple().await {
                Ok(Some(_)) => {}
                Ok(None) => return None,
                Err(Error::NestedTextLimit { limit: given }) if given == limit => {
                    let place = reader.error_position().map(DocumentPosition::byte_offset);
                    return Some(usize::try_from(place.unwrap()).unwrap());
                }
                Err(error) => panic!("{}: {error}", self.document),
            }
        }
    }

    /// The least limit with which the document is read, and the byte of the
    /// tag that is too much with one byte less.
    async fn least(&self) -> (usize, usize) {
        let (mut refused, mut fits) = (1, Self::PLENTY);
        while fits - refused > 1 {
            let limit = usize::midpoint(refused, fits);
            if self.refused(usize::MAX, limit).await.is_some() {
                refused = limit;
            } else {
                fits = limit;
            }
        }
        let place = self.refused(usize::MAX, refused).await;
        for size in [7, 1] {
            assert_eq!(self.refused(size, fits).await, None, "pieces of {size}");
            assert_eq!(self.refused(size, refused).await, place, "pieces of {size}");
        }
        (fits, place.unwrap())
    }
}

#[tokio::test]
async fn a_name_counts_while_its_element_is_open() {
    const LONG: usize = 1000;
    // How often NAME counts, and the tag that is the last to fit.
    for (body, times, last) in [
        // The type of a node is not held.
        ("<e:NAME/>", 1, "<e:NAME"),
        ("<e:NAME><e:p><e:NAME/></e:p></e:NAME>", 2, "<e:NAME/>"),
        // The predicate of a property is, besides its name.
        ("<e:N><e:NAME>text</e:NAME></e:N>", 2, "<e:NAME"),
        // A closed element makes room.
        ("<e:NAME/><e:NAME/><e:NAME></e:NAME>", 1, "<e:NAME"),
        (
            "<e:N><e:p><e:NAME/></e:p><e:p><e:NAME/></e:p></e:N>",
            1,
            "<e:NAME",
        ),
        // A prefix counts in the name and where it is declared.
        ("<NAME:n xmlns:NAME='urn:n:'/>", 2, "<NAME:n"),
        // The elements of an XML literal have names, too.
        (
            "<e:N><e:p r:parseType='Literal'><NAME/><NAME/></e:p></e:N>",
            1,
            "<NAME",
        ),
        (
            "<e:N><e:p r:parseType='Literal'><NAME><NAME/></NAME></e:p></e:N>",
            2,
            "<NAME/>",
        ),
    ] {
        for mode in [
            XmlLiteralMode::ExclusiveCanonical,
            XmlLiteralMode::PreserveNamespaces,
        ] {
            let document = |length| {
                let rdf = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
                let body = format!("<r:RDF xmlns:r='{rdf}' xmlns:e='urn:e:'>{body}</r:RDF>");
                let name = "n".repeat(length);
                (body.replace("NAME", &name), last.replace("NAME", &name))
            };
            let (short, _) = document(10);
            let (long, last) = document(10 + LONG);
            let reading = |document| Reading { document, mode };
            let (least, _) = reading(short.as_str()).least().await;
            let (more, place) = reading(long.as_str()).least().await;
            assert_eq!(more - least, times * LONG, "{body}");
            assert_eq!(Some(place), long.find(&last), "{body}");
        }
    }
}

/// The name of the document element counts, when that is a node.
#[tokio::test]
async fn the_document_element_counts() {
    let document = |length| format!("<e:{} xmlns:e='urn:e:'/>", "n".repeat(length));
    let mode = XmlLiteralMode::ExclusiveCanonical;
    let (short, long) = (document(10), document(500));
    let (least, _) = (Reading {
        document: &short,
        mode,
    })
    .least()
    .await;
    let (more, place) = (Reading {
        document: &long,
        mode,
    })
    .least()
    .await;
    assert_eq!((more - least, place), (490, 0));
}
