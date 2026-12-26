//! What the reader tells about the document beside its triples: the origin
//! of blank nodes, the place of a triple and that of an error.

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

/// The place of every triple with its node ordinal, the same for every
/// division into reads, and the place after the last triple.
async fn places(text: &str) -> (Vec<(DocumentPosition, u64)>, DocumentPosition) {
    let mut found = None;
    for budget in [Config::MINIMUM_MEMORY_BUDGET.bytes(), 1 << 16] {
        for size in [1, 7, 64, 509, usize::MAX] {
            let source = Pieces {
                rest: text.as_bytes(),
                size,
                fail: false,
            };
            let config = config()
                .with_memory_budget(MemoryBudget::new(budget))
                .unwrap();
            let mut reader = RdfXmlReader::new(source, config);
            assert_eq!(reader.position(), DocumentPosition::START);
            let mut triples = Vec::new();
            while let Some(lent) = reader.lend_triple().await.expect(text) {
                let ordinal = lent.node_ordinal();
                assert_eq!(reader.node_ordinal(), ordinal);
                triples.push((reader.position(), ordinal.get()));
            }
            let this = (triples, reader.position());
            let first = found.get_or_insert_with(|| this.clone());
            assert_eq!(*first, this, "budget {budget}, reads of {size}: {text}");
        }
    }
    found.unwrap()
}

#[tokio::test]
async fn a_triple_has_the_place_and_the_node_it_came_from() {
    // Every `§` is a triple, with the number of its node element.
    for body in [
        "<r:Description r:about=\"urn:s\">\n<e:p>2026\n-02-30§0</e:p>\n</r:Description>",
        "§0<e:T r:about=\"urn:s\">\n §0<e:p r:resource=\"urn:o\"/>\n</e:T>\n\n §1<e:T/>",
        "§0§0<r:Description e:p=\"1\"\n e:q=\"2\"/><r:Description/>\n §2<e:T/>",
        "<r:Description r:about=\"urn:a\"><e:p>\n<r:Description>\n<e:q>1§0</e:q>\n\
         </r:Description>§0</e:p>\n<e:p>2§0</e:p></r:Description>\n\
         <r:Description><e:p>\n<r:Description><e:q>1§1</e:q></r:Description>\n§1</e:p>\
         </r:Description>",
        "<r:Description>\n§0<e:p r:parseType=\"Resource\">\n<e:q>1§0</e:q></e:p></r:Description>",
    ] {
        for fill in [0, 1, 90] {
            let filler = "<r:Description r:about=\"urn:s\">\r\n<e:p>é\n&amp;§</e:p> <!-- a\nb --></r:Description>\n";
            let mut text = format!("\u{feff}{OPEN}");
            let mut expected = Vec::new();
            for number in 0..fill {
                let (before, after) = filler.split_once('§').unwrap();
                text.push_str(before);
                expected.push((DocumentPosition::START.after(text.as_bytes()), number));
                text.push_str(after);
            }
            let mut parts = body.split('§');
            text.push_str(parts.next().unwrap());
            for part in parts {
                let (number, rest) = part.split_at(1);
                let number: u64 = number.parse().unwrap();
                expected.push((
                    DocumentPosition::START.after(text.as_bytes()),
                    fill + number,
                ));
                text.push_str(rest);
            }
            text.push_str("\n</r:RDF>\n");
            let end = DocumentPosition::START.after(text.as_bytes());
            assert_eq!(places(&text).await, (expected, end), "{body}");
        }
    }
}

#[tokio::test]
async fn a_document_that_is_one_node_has_one_ordinal() {
    let text = "<e:T xmlns:e=\"urn:e:\">\n<e:p><e:T/></e:p><e:p>1</e:p></e:T>";
    let (triples, _) = places(text).await;
    assert_eq!(triples.len(), 4);
    assert!(triples.iter().all(|(_, ordinal)| *ordinal == 0));
}
