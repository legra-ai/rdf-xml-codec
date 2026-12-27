//! The encoder without I/O: the text of the writer, and documents in pieces.

mod common;

use std::num::NonZeroUsize;

use common::read_all;
use iri_namespace::{PrefixLabel, PrefixMap};
use iri_rfc3987::Iri;
use rdf_structural_model::{BlankNodeId, Literal, Subject, Term, Triple};
use rdf_xml_codec::{Config, RdfXmlEncoder, WriteError, Writer};

const RDF_TYPE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";
const BOUND: NonZeroUsize = NonZeroUsize::new(4096).unwrap();

fn iri(text: &str) -> Iri<String> {
    Iri::parse_owned(text.to_owned()).unwrap()
}

fn text(value: &str) -> Term {
    Term::Literal(Literal::string(value))
}

fn triple(subject: &str, predicate: &str, object: Term) -> Triple {
    let subject = match subject.strip_prefix("_:") {
        Some(label) => Subject::BlankNode(blank(label)),
        None => Subject::Iri(iri(subject)),
    };
    Triple::new(
        subject,
        iri(&format!("https://example.org/v#{predicate}")),
        object,
    )
}

fn blank(label: &str) -> BlankNodeId {
    BlankNodeId::try_new(iri("urn:scope"), label.to_owned()).unwrap()
}

/// Statements that start, continue and end node elements in every way.
fn statements() -> Vec<Triple> {
    vec![
        Triple::new(
            Subject::Iri(iri("urn:a")),
            iri(RDF_TYPE),
            Term::Iri(iri("https://example.org/v#Thing")),
        ),
        triple("urn:a", "name", text("a \"quoted\" <name> & more")),
        triple("urn:a", "name", text("another")),
        triple("urn:a", "near", Term::Iri(iri("urn:b"))),
        triple("urn:b", "name", text("only an attribute")),
        triple("_:x", "near", Term::BlankNode(blank("y"))),
        triple(
            "_:x",
            "size",
            Term::Literal(
                Literal::typed("1", iri("http://www.w3.org/2001/XMLSchema#integer")).unwrap(),
            ),
        ),
        triple("urn:a", "name", text("the first subject again")),
    ]
}

fn prefixes() -> PrefixMap {
    let mut map = PrefixMap::default();
    let label = PrefixLabel::try_new("v".to_owned()).unwrap();
    map.declare(label, iri("https://example.org/v#")).unwrap();
    map
}

async fn read(document: &[u8]) -> Vec<Triple> {
    let config = Config::new(
        iri("urn:read"),
        iri("urn:base"),
        NonZeroUsize::new(document.len()).unwrap(),
    );
    read_all(document, &config).await.unwrap()
}

/// The triples without the scope of their blank nodes, in one order.
fn sorted(triples: &[Triple]) -> Vec<String> {
    let mut triples: Vec<String> = triples
        .iter()
        .map(|triple| format!("{triple:?}").replace("urn:read", "urn:scope"))
        .collect();
    triples.sort();
    triples
}

#[tokio::test]
async fn the_text_is_that_of_the_writer() {
    for (encoder, writer) in [
        (RdfXmlEncoder::new(BOUND), Writer::new(Vec::new(), BOUND)),
        (
            RdfXmlEncoder::new_rdf12(BOUND),
            Writer::new_rdf12(Vec::new(), BOUND),
        ),
        (
            RdfXmlEncoder::new(BOUND)
                .with_prefixes(&prefixes())
                .unwrap(),
            Writer::new(Vec::new(), BOUND)
                .with_prefixes(&prefixes())
                .unwrap(),
        ),
        (
            RdfXmlEncoder::new(BOUND).preserving_blank_node_labels(iri("urn:scope")),
            Writer::new(Vec::new(), BOUND).preserving_blank_node_labels(iri("urn:scope")),
        ),
    ] {
        let (mut encoder, mut writer) = (encoder, writer);
        let mut encoded = Vec::new();
        encoder.encode_start(&mut encoded);
        for triple in &statements() {
            encoder.encode_triple(triple, &mut encoded).unwrap();
            writer.write(triple).await.unwrap();
        }
        encoder.encode_end(&mut encoded).unwrap();
        let written = writer.finish().await.unwrap();
        assert_eq!(
            String::from_utf8(encoded).unwrap(),
            String::from_utf8(written).unwrap()
        );
    }
}

#[tokio::test]
async fn anonymous_nodes_are_written_alike() {
    let subject = Subject::Iri(iri("urn:s"));
    let (p, q) = (iri("urn:x:p"), iri("urn:x:q"));
    let mut encoder = RdfXmlEncoder::new(BOUND);
    let mut writer = Writer::new(Vec::new(), BOUND);
    let mut encoded = Vec::new();

    encoder.encode_start(&mut encoded);
    encoder.begin_anonymous(&subject, &p, &mut encoded).unwrap();
    encoder
        .encode_property(&q, &text("one"), &mut encoded)
        .unwrap();
    encoder.begin_nested_anonymous(&q, &mut encoded).unwrap();
    assert!(matches!(
        encoder.finish(&mut encoded),
        Err(WriteError::OpenAnonymousNode)
    ));
    encoder.end_anonymous(&mut encoded).unwrap();
    encoder.end_anonymous(&mut encoded).unwrap();
    assert!(matches!(
        encoder.end_anonymous(&mut encoded),
        Err(WriteError::NoAnonymousNode)
    ));
    encoder.encode_end(&mut encoded).unwrap();

    writer.begin_anonymous(&subject, &p).await.unwrap();
    writer.write_property(&q, &text("one")).await.unwrap();
    writer.begin_nested_anonymous(&q).await.unwrap();
    writer.end_anonymous().await.unwrap();
    writer.end_anonymous().await.unwrap();
    assert_eq!(encoded, writer.finish().await.unwrap());
}

/// One piece for each half of the statements, in both orders, and an empty
/// one between.
#[tokio::test]
async fn pieces_make_a_document_in_any_order() {
    let statements = statements();
    let encoder = || {
        RdfXmlEncoder::new(BOUND)
            .with_prefixes(&prefixes())
            .unwrap()
    };
    for at in 0..=statements.len() {
        let (first, second) = statements.split_at(at);
        for pieces in [[first, &[], second], [second, &[], first]] {
            let mut document = Vec::new();
            encoder().encode_start(&mut document);
            let mut encoder = encoder();
            for piece in pieces {
                let mut text = Vec::new();
                for triple in piece {
                    encoder.encode_triple(triple, &mut text).unwrap();
                }
                encoder.finish(&mut text).unwrap();
                assert_eq!(text.is_empty(), piece.is_empty());
                document.extend(text);
            }
            encoder.encode_end(&mut document).unwrap();
            let labels = |triples: &[Triple]| {
                sorted(triples)
                    .into_iter()
                    .filter(|triple| !triple.contains("BlankNode"))
                    .collect::<Vec<_>>()
            };
            let read = read(&document).await;
            assert_eq!(read.len(), statements.len());
            assert_eq!(labels(&read), labels(&statements));
        }
    }
}

/// A blank node in the pieces of two encoders is one node, and another node of
/// the same scope is not.
#[tokio::test]
async fn encoders_share_the_blank_nodes_of_a_scope() {
    let new: [fn() -> RdfXmlEncoder; 2] = [
        || RdfXmlEncoder::new(BOUND),
        || RdfXmlEncoder::new(BOUND).preserving_blank_node_labels(iri("urn:scope")),
    ];
    for encoder in new {
        let mut document = Vec::new();
        encoder().encode_start(&mut document);
        for part in [
            vec![triple("urn:a", "near", Term::BlankNode(blank("x")))],
            vec![
                triple("_:x", "near", Term::Iri(iri("urn:b"))),
                triple("_:y", "near", Term::Iri(iri("urn:b"))),
            ],
        ] {
            let mut encoder = encoder();
            for triple in &part {
                encoder.encode_triple(triple, &mut document).unwrap();
            }
            encoder.finish(&mut document).unwrap();
        }
        encoder().encode_end(&mut document).unwrap();
        let read = read(&document).await;
        let [use_, same, other] = read.as_slice() else {
            panic!("{read:?}");
        };
        let Term::BlankNode(used) = use_.object() else {
            panic!("{use_:?}");
        };
        assert_eq!(same.subject(), &Subject::BlankNode(used.clone()));
        assert_ne!(other.subject(), &Subject::BlankNode(used.clone()));
    }
}

#[test]
fn an_error_leaves_the_text_and_the_encoder_as_they_were() {
    let mut encoder = RdfXmlEncoder::new(NonZeroUsize::new(200).unwrap());
    let good = triple("urn:a", "near", Term::Iri(iri("urn:b")));
    let mut document = b"before".to_vec();
    encoder.encode_triple(&good, &mut document).unwrap();
    let kept = document.clone();
    for (refused, limit) in [
        (
            triple("urn:c", "name", text("a \u{1} control character")),
            false,
        ),
        (triple("urn:c", "name", text(&"x".repeat(200))), true),
        (
            Triple::new(Subject::Iri(iri("urn:c")), iri("urn:x:1"), text("no name")),
            false,
        ),
    ] {
        let error = encoder.encode_triple(&refused, &mut document).unwrap_err();
        assert_eq!(
            matches!(error, WriteError::FragmentLimit { limit: 200 }),
            limit,
            "{error}"
        );
        assert_eq!(document, kept);
    }
    // The node of the first statement is still open.
    encoder.encode_triple(&good, &mut document).unwrap();
    encoder.finish(&mut document).unwrap();
    let text = String::from_utf8(document).unwrap();
    assert_eq!(text.matches("rdf:about").count(), 1, "{text}");
}

#[test]
fn prefixes_come_before_the_text() {
    let mut encoder = RdfXmlEncoder::new(BOUND);
    encoder.encode_start(&mut Vec::new());
    assert!(matches!(
        encoder.with_prefixes(&prefixes()),
        Err(WriteError::Unsupported(_))
    ));
}
