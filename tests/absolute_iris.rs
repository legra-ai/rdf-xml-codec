//! An absolute IRI is the one that the document writes: RDF does not remove
//! its dot segments.

mod common;

use std::num::NonZeroUsize;

use common::read_all;
use iri_rfc3987::Iri;
use rdf_structural_model::{Literal, Subject, Term, Triple};
use rdf_xml_codec::{Config, Writer};

const ABSOLUTE: [&str; 5] = [
    "http://e.org/a/../b",
    "http://e.org/a/./b/..",
    "http://e.org/%2E%2e/b?q/../r#f/../g",
    "http://e.org/../b",
    "urn:a/../b",
];

fn size() -> NonZeroUsize {
    NonZeroUsize::new(1 << 16).unwrap()
}

fn iri(text: &str) -> Iri<String> {
    Iri::parse_owned(text.to_owned()).unwrap()
}

/// The triples of `nodes` with and without a base from the caller.
async fn read(attributes: &str, nodes: &str) -> Vec<Triple> {
    let document = format!(
        "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" \
         xmlns:e=\"urn:e:\"{attributes}>{nodes}</rdf:RDF>"
    );
    let without = Config::without_base(iri("urn:scope"), size());
    let with = Config::new(iri("urn:scope"), iri("http://base.example/d/doc"), size());
    let triples = read_all(document.as_bytes(), &without).await.unwrap();
    assert_eq!(read_all(document.as_bytes(), &with).await.unwrap(), triples);
    triples
}

fn subject(triple: &Triple) -> &str {
    let Subject::Iri(iri) = triple.subject() else {
        panic!("an IRI");
    };
    iri.as_str()
}

fn object(triple: &Triple) -> &str {
    match triple.object() {
        Term::Iri(iri) => iri.as_str(),
        Term::Literal(literal) => literal.metadata().datatype().as_str(),
        _ => panic!("an IRI or a literal"),
    }
}

#[tokio::test]
async fn every_attribute_keeps_an_absolute_iri() {
    for text in ABSOLUTE {
        let triples = read(
            "",
            &format!(
                "<rdf:Description rdf:about=\"{text}\"><e:p rdf:resource=\"{text}\"/>\
                 <e:p rdf:datatype=\"{text}\">1</e:p></rdf:Description>\
                 <rdf:Description rdf:about=\"{text}\" rdf:type=\"{text}\"/>"
            ),
        )
        .await;
        assert_eq!(triples.len(), 3);
        for triple in &triples {
            assert_eq!([subject(triple), object(triple)], [text; 2]);
        }
    }
}

#[tokio::test]
async fn names_and_the_base_keep_an_absolute_iri() {
    let triples = read(
        " xmlns:d=\"http://e.org/a/../n#\" xml:base=\"http://e.org/a/../b/doc\"",
        "<d:T rdf:about=\"x\"><d:p rdf:resource=\"http://e.org/./y\"/></d:T>",
    )
    .await;
    assert_eq!(object(&triples[0]), "http://e.org/a/../n#T");
    assert_eq!(triples[1].predicate().as_str(), "http://e.org/a/../n#p");
    assert_eq!(object(&triples[1]), "http://e.org/./y");
    // A relative reference is resolved, which removes the segments of the base.
    assert_eq!(subject(&triples[0]), "http://e.org/b/x");
}

#[tokio::test]
async fn the_writer_and_the_reader_keep_the_graph() {
    for text in ABSOLUTE {
        let mut writer = Writer::new(Vec::new(), size());
        let written = [
            Triple::new(
                Subject::Iri(iri(text)),
                iri("urn:e:p"),
                Term::Iri(iri(text)),
            ),
            Triple::new(
                Subject::Iri(iri(text)),
                iri("urn:e:p"),
                Term::Literal(Literal::typed("1", iri(text)).unwrap()),
            ),
        ];
        for triple in &written {
            writer.write(triple).await.unwrap();
        }
        let document = writer.finish().await.unwrap();
        let config = Config::without_base(iri("urn:scope"), size());
        assert_eq!(
            read_all(document.as_slice(), &config).await.unwrap(),
            written
        );
    }
}

/// A reference without a path takes the path of the base as it is written
/// (RFC 3986 section 5.2.2); every other relative one loses its dot segments.
#[tokio::test]
async fn a_base_keeps_its_dot_segments() {
    let base = "http://e.org/a/../b";
    let nodes = "<rdf:Description rdf:about=\"\"><e:p rdf:resource=\"#f\"/>\
                 <e:p rdf:resource=\"?q\"/><e:p rdf:resource=\"c\"/></rdf:Description>\
                 <rdf:Description rdf:ID=\"i\"><e:p rdf:resource=\"\"/></rdf:Description>";
    let triples = read(&format!(" xml:base=\"{base}\""), nodes).await;
    let found: Vec<_> = triples.iter().map(|t| [subject(t), object(t)]).collect();
    let [fragment, query, id] = ["#f", "?q", "#i"].map(|end| format!("{base}{end}"));
    assert_eq!(
        found,
        [
            [base, &*fragment],
            [base, &*query],
            [base, "http://e.org/c"],
            [&*id, base]
        ]
    );
}

/// What follows the last slash of the base is replaced before dot segments
/// are removed (RFC 3986 section 5.2.3), so `..` there goes nowhere.
#[tokio::test]
async fn a_last_segment_of_dots_in_the_base_is_replaced() {
    let nodes = "<rdf:Description rdf:about=\"x\"><e:p rdf:resource=\"../x\"/>\
                 <e:p rdf:resource=\"./y\"/><e:p rdf:resource=\"\"/></rdf:Description>";
    let triples = read(" xml:base=\"http://e.org/a/b/..\"", nodes).await;
    let found: Vec<_> = triples.iter().map(|t| [subject(t), object(t)]).collect();
    assert_eq!(
        found,
        [
            ["http://e.org/a/b/x", "http://e.org/a/x"],
            ["http://e.org/a/b/x", "http://e.org/a/b/y"],
            ["http://e.org/a/b/x", "http://e.org/a/b/.."],
        ]
    );
}
