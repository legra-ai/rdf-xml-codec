//! What the reader tells about the document beside its triples: the origin
//! of blank nodes and the place of an error.

use std::io;
use std::num::NonZeroUsize;
use std::pin::Pin;
use std::task::{Context, Poll};

use iri_rfc3987::Iri;
use rdf_structural_model::{Subject, Term, Triple};
use rdf_xml_codec::{BlankNodeOrigin, Config, DocumentPosition, Error, MemoryBudget, RdfXmlReader};
use tokio::io::{AsyncRead, ReadBuf};

const OPEN: &str =
    "<r:RDF xmlns:r=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"\r\n xmlns:e=\"urn:e:\">\n";

/// Delivers at most `size` bytes per read, then ends or fails.
struct Pieces<'a> {
    rest: &'a [u8],
    size: usize,
    fail: bool,
}

impl AsyncRead for Pieces<'_> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if self.rest.is_empty() && self.fail {
            return Poll::Ready(Err(io::Error::other("lost")));
        }
        let count = self.size.min(self.rest.len()).min(buffer.remaining());
        let (now, rest) = self.rest.split_at(count);
        buffer.put_slice(now);
        self.rest = rest;
        Poll::Ready(Ok(()))
    }
}

fn config() -> Config {
    let iri = |text: &str| Iri::parse_owned(text.to_owned()).unwrap();
    Config::new(
        iri("urn:scope"),
        iri("https://example.org/"),
        NonZeroUsize::new(1 << 20).unwrap(),
    )
}

fn origins(reader: &RdfXmlReader<Pieces<'_>>, triple: &Triple) -> Vec<BlankNodeOrigin> {
    let mut found = Vec::new();
    if let Subject::BlankNode(blank) = triple.subject() {
        found.push(reader.blank_node_origin(blank));
    }
    match triple.object() {
        Term::BlankNode(blank) => found.push(reader.blank_node_origin(blank)),
        Term::Triple(inner) => found.extend(origins(reader, inner)),
        _ => {}
    }
    found
}

#[tokio::test]
async fn labels_in_the_document_are_told_from_implied_nodes() {
    use BlankNodeOrigin::{Anonymous, Labelled};
    for (body, expected) in [
        ("<e:T r:nodeID=\"x\"/>", vec![Labelled]),
        ("<e:T/>", vec![Anonymous]),
        // A label that looks generated, next to a generated one.
        (
            "<r:Description><e:p r:nodeID=\"_anon0\"/></r:Description>",
            vec![Anonymous, Labelled],
        ),
        (
            "<r:Description r:about=\"urn:s\"><e:p><e:T/></e:p></r:Description>",
            // The nested type statement and the link to the node.
            vec![Anonymous, Anonymous],
        ),
        (
            "<r:Description r:about=\"urn:s\"><e:p r:parseType=\"Resource\"/></r:Description>",
            vec![Anonymous],
        ),
        (
            "<r:Description r:about=\"urn:s\"><e:p e:q=\"1\"/></r:Description>",
            vec![Anonymous, Anonymous],
        ),
        (
            "<r:Description r:about=\"urn:s\"><e:p r:parseType=\"Collection\">\
             <r:Description r:nodeID=\"x\"/></e:p></r:Description>",
            // The link to the cell, rdf:first and rdf:rest.
            vec![Anonymous, Anonymous, Labelled, Anonymous],
        ),
    ] {
        let text = format!("{OPEN}{body}</r:RDF>");
        let source = Pieces {
            rest: text.as_bytes(),
            size: usize::MAX,
            fail: false,
        };
        let mut reader = RdfXmlReader::new(source, config());
        let mut found = Vec::new();
        while let Some(triple) = reader.next_triple().await.unwrap() {
            found.extend(origins(&reader, &triple));
        }
        found.sort_unstable();
        let mut expected = expected;
        expected.sort_unstable();
        assert_eq!(found, expected, "{body}");
    }
}

/// The error's text and position, the same for every division into reads.
async fn failure(text: &str) -> (String, DocumentPosition) {
    let mut found = None;
    for budget in [Config::MINIMUM_MEMORY_BUDGET.bytes(), 1 << 16] {
        for size in [1, 7, 509, usize::MAX] {
            let source = Pieces {
                rest: text.as_bytes(),
                size,
                fail: false,
            };
            let config = config()
                .with_memory_budget(MemoryBudget::new(budget))
                .unwrap();
            let mut reader = RdfXmlReader::new(source, config);
            assert_eq!(reader.error_position(), None);
            let error = loop {
                match reader.next_triple().await {
                    Ok(Some(_)) => {}
                    Ok(None) => panic!("no error in {text}"),
                    Err(error) => break error,
                }
            };
            let this = (
                error.to_string(),
                reader.error_position().expect("a position"),
            );
            let first = found.get_or_insert_with(|| this.clone());
            assert_eq!(*first, this, "budget {budget}, reads of {size}: {text}");
        }
    }
    found.unwrap()
}

#[tokio::test]
async fn the_position_is_the_failing_event() {
    let filler =
        "<r:Description r:about=\"urn:s\">\r\n<e:p>é\n&amp;</e:p> <!-- a\nb --></r:Description>\n";
    for case in [
        "§<r:Description r:about=\"a b\"/>",
        "<r:Description>\n §<e:p r:nodeID=\"1\"/></r:Description>",
        "<r:Description>\n <e:p>text\n§</e:q></r:Description>",
        "<r:Description>\n <e:p>text\n§&none;</e:p></r:Description>",
        "<r:Description>§\ntext</r:Description>",
        "\n§<!-- a -- b -->",
        "<e:T\n>§",
        "<e:T\n>§<e:p",
        "<e:T\n>§é\u{1}",
    ] {
        for fill in [0, 1, 90] {
            let marked = format!("\u{feff}{OPEN}{}{case}", filler.repeat(fill));
            let (before, after) = marked.split_once('§').expect("a mark");
            let expected = DocumentPosition::START.after(before.as_bytes());
            let (error, position) = failure(&format!("{before}{after}")).await;
            assert_eq!(position, expected, "{error} in {case}");
        }
    }
}

#[tokio::test]
async fn a_failed_source_has_no_position() {
    let source = Pieces {
        rest: OPEN.as_bytes(),
        size: 9,
        fail: true,
    };
    let mut reader = RdfXmlReader::new(source, config());
    assert!(matches!(reader.next_triple().await, Err(Error::Io(_))));
    assert_eq!(reader.error_position(), None);
}
