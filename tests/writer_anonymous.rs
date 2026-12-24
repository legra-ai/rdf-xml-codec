//! Anonymous nodes written inside their property, and flushing.

mod common;

use common::read_all;

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use rdf_structural_model::{Literal, Subject, Term, Triple};
use rdf_xml_codec::{Config, WriteError, Writer};
use tokio::io::{AsyncReadExt, BufWriter, duplex};

fn iri(text: &str) -> Iri<String> {
    Iri::parse_owned(text.to_owned()).unwrap()
}

fn subject() -> Subject {
    Subject::Iri(iri("urn:s"))
}

fn text(value: &str) -> Term {
    Term::Literal(Literal::string(value))
}

fn triple(predicate: &str, object: Term) -> Triple {
    Triple::new(subject(), iri(predicate), object)
}

fn writer() -> Writer<Vec<u8>> {
    Writer::new_rdf12(Vec::new(), NonZeroUsize::new(512).unwrap())
}

async fn finished(writer: Writer<Vec<u8>>) -> (String, Vec<Triple>) {
    let output = writer.finish().await.unwrap();
    let config = Config::new(
        iri("urn:scope"),
        iri("urn:base"),
        NonZeroUsize::new(output.len()).unwrap(),
    );
    let triples = read_all(output.as_slice(), &config).await.unwrap();
    (String::from_utf8(output).unwrap(), triples)
}

#[tokio::test]
async fn statements_continue_around_nested_nodes() {
    let mut writer = writer();
    // The literal leaves the start tag open; the node has to close it.
    writer
        .write(&triple("urn:x:p", text("before")))
        .await
        .unwrap();
    writer
        .begin_anonymous(&subject(), &iri("urn:x:q"))
        .await
        .unwrap();
    writer
        .write_property(&iri("urn:x:p"), &text("1 < 2"))
        .await
        .unwrap();
    writer
        .begin_nested_anonymous(&iri("urn:other/r"))
        .await
        .unwrap();
    writer
        .write_property(&iri("urn:x:p"), &Term::Iri(iri("urn:o")))
        .await
        .unwrap();
    writer.end_anonymous().await.unwrap();
    writer
        .begin_nested_anonymous(&iri("urn:other/r"))
        .await
        .unwrap();
    writer.end_anonymous().await.unwrap();
    writer.end_anonymous().await.unwrap();
    writer
        .write(&triple("urn:x:p", text("after")))
        .await
        .unwrap();
    let (document, triples) = finished(writer).await;

    assert_eq!(document.matches("nodeID").count(), 0, "{document}");
    assert_eq!(document.matches("Description ").count(), 1, "{document}");
    assert_eq!(triples.len(), 7, "{document}");
    let node = |predicate: &str, nth: usize| {
        let mut found = triples
            .iter()
            .filter(|triple| triple.predicate().as_str() == predicate);
        match found.nth(nth).map(Triple::object) {
            Some(Term::BlankNode(node)) => Subject::BlankNode(node.clone()),
            other => panic!("{predicate}: {other:?} in {document}"),
        }
    };
    let (outer, inner, empty) = (
        node("urn:x:q", 0),
        node("urn:other/r", 0),
        node("urn:other/r", 1),
    );
    let of = |subject: &Subject| triples.iter().filter(|t| t.subject() == subject).count();
    assert_eq!(
        (of(&outer), of(&inner), of(&empty)),
        (3, 1, 0),
        "{document}"
    );
}

#[tokio::test]
async fn an_anonymous_node_can_open_the_document_and_a_subject() {
    let mut writer = writer();
    for name in ["urn:a", "urn:b"] {
        writer
            .begin_anonymous(&Subject::Iri(iri(name)), &iri("urn:x:p"))
            .await
            .unwrap();
        writer
            .write_property(&iri("urn:x:p"), &text("x"))
            .await
            .unwrap();
        writer.end_anonymous().await.unwrap();
    }
    let (document, triples) = finished(writer).await;
    assert_eq!(triples.len(), 4, "{document}");
}

#[tokio::test]
async fn calls_out_of_order_are_refused_and_write_nothing() {
    let mut writer = writer();
    let p = iri("urn:x:p");
    for result in [
        writer.write_property(&p, &text("x")).await,
        writer.begin_nested_anonymous(&p).await,
        writer.end_anonymous().await,
    ] {
        assert!(matches!(result, Err(WriteError::NoAnonymousNode)));
    }
    writer.begin_anonymous(&subject(), &p).await.unwrap();
    for result in [
        writer.write(&triple("urn:x:p", text("x"))).await,
        writer.begin_anonymous(&subject(), &p).await,
    ] {
        assert!(matches!(result, Err(WriteError::OpenAnonymousNode)));
    }
    let unwritable = iri("urn:isbn:123");
    for result in [
        writer.write_property(&unwritable, &text("x")).await,
        writer.begin_nested_anonymous(&unwritable).await,
    ] {
        assert!(matches!(
            result,
            Err(WriteError::UnwritablePredicate { .. })
        ));
    }
    writer.end_anonymous().await.unwrap();
    let (document, triples) = finished(writer).await;
    assert_eq!(triples.len(), 1, "{document}");
}

#[tokio::test]
async fn a_document_with_an_open_node_does_not_finish() {
    let mut writer = writer();
    writer
        .begin_anonymous(&subject(), &iri("urn:x:p"))
        .await
        .unwrap();
    assert!(matches!(
        writer.finish().await,
        Err(WriteError::OpenAnonymousNode)
    ));
}

#[tokio::test]
async fn nesting_ends_at_its_limit() {
    let mut writer = writer();
    let p = iri("urn:x:p");
    writer.begin_anonymous(&subject(), &p).await.unwrap();
    for _ in 1..30 {
        writer.begin_nested_anonymous(&p).await.unwrap();
    }
    assert!(matches!(
        writer.begin_nested_anonymous(&p).await,
        Err(WriteError::NestingLimit { limit: 30 })
    ));
    for _ in 0..30 {
        writer.end_anonymous().await.unwrap();
    }
    let (document, triples) = finished(writer).await;
    assert_eq!(triples.len(), 30, "{document}");
}

/// A node takes any number of properties, each within the fragment limit.
#[tokio::test]
async fn the_fragment_limit_does_not_bound_a_node() {
    let mut writer = writer();
    let p = iri("urn:x:p");
    writer.begin_anonymous(&subject(), &p).await.unwrap();
    for index in 0..1_000 {
        writer
            .write_property(&p, &text(&index.to_string()))
            .await
            .unwrap();
    }
    writer.end_anonymous().await.unwrap();
    assert_eq!(finished(writer).await.1.len(), 1_001);
}

#[tokio::test]
async fn a_flush_empties_the_buffer_of_the_sink() {
    let (sink, mut source) = duplex(4096);
    let sink = BufWriter::with_capacity(4096, sink);
    let mut writer = Writer::new(sink, NonZeroUsize::new(512).unwrap());
    writer
        .write(&triple("urn:x:p", Term::Iri(iri("urn:o"))))
        .await
        .unwrap();
    writer.flush().await.unwrap();
    let mut received = vec![0; 4096];
    let length = source.read(&mut received).await.unwrap();
    let received = std::str::from_utf8(&received[..length]).unwrap();
    assert!(received.contains("urn:o"), "{received}");
    drop(source);
    // The sink fails now, which stops the writer.
    writer
        .write(&triple("urn:x:p", Term::Iri(iri("urn:o"))))
        .await
        .unwrap();
    assert!(matches!(writer.flush().await, Err(WriteError::Io(_))));
    assert!(matches!(writer.flush().await, Err(WriteError::Stopped)));
}

#[tokio::test]
async fn the_nesting_limit_is_the_callers() {
    for (limit, depth, fits) in [(30, 31, false), (64, 64, true), (2, 3, false)] {
        let object = (0..depth).fold(text("x"), |object, _| {
            Term::triple(triple("urn:x:p", object))
        });
        let mut writer = Writer::new_rdf12(Vec::new(), NonZeroUsize::new(32 * 1024).unwrap())
            .with_nesting_limit(limit);
        match writer.write(&triple("urn:x:p", object)).await {
            Ok(()) => assert!(fits, "{limit} {depth}"),
            Err(WriteError::NestingLimit { limit: named }) => {
                assert!(!fits && named == limit, "{limit} {depth}");
            }
            Err(other) => panic!("{other}"),
        }
    }
}

#[tokio::test]
async fn a_writer_without_nesting_refuses_an_anonymous_node() {
    let mut writer = writer().with_nesting_limit(0);
    let begun = writer.begin_anonymous(&subject(), &iri("urn:x:p")).await;
    assert!(matches!(begun, Err(WriteError::NestingLimit { limit: 0 })));
    assert!(finished(writer).await.1.is_empty());
}

/// Closing a node adds to the limit, which must not overflow.
#[tokio::test]
async fn the_largest_fragment_limit_is_no_limit() {
    let mut writer = Writer::new_rdf12(Vec::new(), NonZeroUsize::MAX);
    for name in ["urn:a", "urn:b"] {
        let triple = Triple::new(
            Subject::Iri(iri(name)),
            iri("urn:x:p"),
            Term::Iri(iri(name)),
        );
        writer.write(&triple).await.unwrap();
    }
    assert_eq!(finished(writer).await.1.len(), 2);
}
