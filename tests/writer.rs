use std::convert::Infallible;
use std::future::Future;
use std::num::NonZeroUsize;
use std::pin::pin;
use std::task::Context;

use iri_rfc3987::Iri;
use rdf_structural_model::{BlankNodeId, Literal, Subject, Term, Triple};
use rdf_xml_codec::{Config, WriteError, Writer, read};
use tokio::io::duplex;

fn iri(s: &str) -> Iri<String> {
    Iri::parse_owned(s.into()).unwrap()
}

fn bound(n: usize) -> NonZeroUsize {
    NonZeroUsize::new(n).unwrap()
}

#[tokio::test]
async fn round_trips_late_blank_references_and_escaped_literal() {
    let mut writer = Writer::new(Vec::new(), bound(4096));
    let first = BlankNodeId::try_new(iri("urn:a"), "one".into()).unwrap();
    let second = BlankNodeId::try_new(iri("urn:b"), "one".into()).unwrap();
    for node in [&first, &second, &first] {
        writer
            .write(&Triple::new(
                Subject::BlankNode(node.clone()),
                iri("urn:p"),
                Term::Literal(Literal::string("<&\r\u{1f600}")),
            ))
            .await
            .unwrap();
    }
    let output = writer.finish().await.unwrap();
    let mut triples = Vec::new();
    read(
        output.as_slice(),
        &Config::new(iri("urn:scope"), iri("urn:base"), bound(output.len())),
        async |triple| {
            triples.push(triple);
            Ok::<_, Infallible>(())
        },
    )
    .await
    .unwrap();
    assert_eq!(triples.len(), 3);
    assert_ne!(triples[0].subject(), triples[1].subject());
    assert_eq!(triples[0], triples[2]);
    assert_eq!(
        triples[0].object(),
        &Term::Literal(Literal::string("<&\r\u{1f600}"))
    );
}

#[tokio::test]
async fn fragment_limit_does_not_corrupt_an_empty_document() {
    let mut writer = Writer::new(Vec::new(), bound(16));
    let too_long = Triple::new(
        Subject::Iri(iri("urn:s")),
        iri("urn:p"),
        Term::Iri(iri("urn:o")),
    );
    assert!(matches!(
        writer.write(&too_long).await,
        Err(WriteError::FragmentLimit { limit: 16 })
    ));
    let output = writer.finish().await.unwrap();
    read(
        output.as_slice(),
        &Config::new(iri("urn:scope"), iri("urn:base"), bound(output.len())),
        async |_| {
            panic!("empty graph must not emit triples");
            #[allow(unreachable_code)]
            Ok::<_, Infallible>(())
        },
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn cancelling_a_stalled_writer_poisoned_after_partial_output() {
    let (source, _blocked_peer) = duplex(1);
    let mut writer = Writer::new(source, bound(4096));
    let triple = Triple::new(
        Subject::Iri(iri("urn:s")),
        iri("urn:p"),
        Term::Iri(iri("urn:o")),
    );
    {
        let mut future = pin!(writer.write(&triple));
        assert!(
            future
                .as_mut()
                .poll(&mut Context::from_waker(std::task::Waker::noop()))
                .is_pending()
        );
    }
    assert!(matches!(
        writer.write(&triple).await,
        Err(WriteError::Stopped)
    ));
    assert!(matches!(writer.finish().await, Err(WriteError::Stopped)));
}

#[tokio::test]
async fn io_failure_is_fatal_and_preserves_the_error() {
    let (source, peer) = duplex(1);
    drop(peer);
    let mut writer = Writer::new(source, bound(4096));
    let triple = Triple::new(
        Subject::Iri(iri("urn:s")),
        iri("urn:p"),
        Term::Iri(iri("urn:o")),
    );
    assert!(
        matches!(writer.write(&triple).await, Err(WriteError::Io(error)) if error.kind() == std::io::ErrorKind::BrokenPipe)
    );
    assert!(matches!(
        writer.write(&triple).await,
        Err(WriteError::Stopped)
    ));
}

#[tokio::test]
async fn rdf12_writer_round_trips_directional_literals() {
    use rdf_structural_model::{BaseDirection, LanguageTag};

    let triple = Triple::new(
        Subject::Iri(iri("urn:s")),
        iri("urn:p"),
        Term::Literal(Literal::directional(
            "hello <world>",
            LanguageTag::try_new("en".to_owned()).unwrap(),
            BaseDirection::Rtl,
        )),
    );
    let mut writer = Writer::new(Vec::new(), bound(4096));
    assert!(matches!(
        writer.write(&triple).await,
        Err(WriteError::Unsupported("directional literal"))
    ));
    let output = writer.finish().await.unwrap();
    assert!(
        !std::str::from_utf8(&output)
            .unwrap()
            .contains("rdf:version")
    );

    let mut writer = Writer::new_rdf12(Vec::new(), bound(4096));
    writer.write(&triple).await.unwrap();
    let output = writer.finish().await.unwrap();
    let xml = std::str::from_utf8(&output).unwrap();
    assert!(xml.contains("rdf:version=\"1.2\""));
    assert!(xml.contains("its:version=\"2.0\""));
    assert!(xml.contains("its:dir=\"rtl\""));
    let config = Config::new(iri("urn:scope"), iri("urn:base"), bound(output.len()));
    let mut statements = Vec::new();
    read(output.as_slice(), &config, async |statement| {
        statements.push(statement);
        Ok::<_, Infallible>(())
    })
    .await
    .unwrap();
    assert_eq!(statements, [triple]);
}

#[tokio::test]
async fn rdf12_writer_round_trips_nested_triple_terms_without_asserting_them() {
    let inner = Triple::new(
        Subject::Iri(iri("urn:a")),
        iri("urn:b"),
        Term::Iri(iri("urn:c")),
    );
    let quoted = Triple::new(
        Subject::Iri(iri("urn:s")),
        iri("urn:p"),
        Term::Triple(Box::new(inner)),
    );
    let outer = Triple::new(
        Subject::Iri(iri("urn:d")),
        iri("urn:e"),
        Term::Triple(Box::new(quoted)),
    );
    let mut writer = Writer::new(Vec::new(), bound(4096));
    assert!(matches!(
        writer.write(&outer).await,
        Err(WriteError::Unsupported("triple term"))
    ));
    let mut writer = Writer::new_rdf12(Vec::new(), bound(4096));
    writer.write(&outer).await.unwrap();
    let output = writer.finish().await.unwrap();
    assert_eq!(
        std::str::from_utf8(&output)
            .unwrap()
            .matches("rdf:parseType=\"Triple\"")
            .count(),
        2
    );
    let config = Config::new(iri("urn:scope"), iri("urn:base"), bound(output.len()));
    let mut statements = Vec::new();
    read(output.as_slice(), &config, async |statement| {
        statements.push(statement);
        Ok::<_, Infallible>(())
    })
    .await
    .unwrap();
    assert_eq!(statements, [outer]);
}

#[tokio::test]
async fn rdf12_writer_checks_triple_depth_before_emitting_bytes() {
    let mut triple = Triple::new(
        Subject::Iri(iri("urn:s")),
        iri("urn:p"),
        Term::Iri(iri("urn:o")),
    );
    for _ in 0..31 {
        triple = Triple::new(
            Subject::Iri(iri("urn:s")),
            iri("urn:p"),
            Term::Triple(Box::new(triple)),
        );
    }
    let mut writer = Writer::new_rdf12(Vec::new(), bound(65536));
    assert!(matches!(
        writer.write(&triple).await,
        Err(WriteError::Unsupported("triple term nesting exceeds 30"))
    ));
    let doc = writer.finish().await.unwrap();
    assert!(
        !std::str::from_utf8(&doc)
            .unwrap()
            .contains("rdf:Description")
    );
}

#[tokio::test]
async fn splits_predicates_into_legal_unicode_qnames() {
    let mut writer = Writer::new(Vec::new(), bound(4096));
    let triples = [
        "https://example.org/42label",
        "https://example.org/項目",
        "https://example.org/%20property",
        "https://example.org/%C3%A9name",
    ]
    .map(|predicate| {
        Triple::new(
            Subject::Iri(iri("urn:s")),
            iri(predicate),
            Term::Iri(iri("urn:o")),
        )
    });
    for triple in &triples {
        writer.write(triple).await.unwrap();
    }
    let output = writer.finish().await.unwrap();
    let config = Config::new(iri("urn:scope"), iri("urn:base"), bound(output.len()));
    let mut actual = Vec::new();
    read(output.as_slice(), &config, async |triple| {
        actual.push(triple);
        Ok::<_, Infallible>(())
    })
    .await
    .unwrap();
    assert_eq!(actual, triples);
}

#[tokio::test]
async fn round_trips_entity_escaped_predicate_namespaces() {
    let triple = Triple::new(
        Subject::Iri(iri("urn:s")),
        iri("https://example.org/?a=1&b=2#label"),
        Term::Iri(iri("urn:o")),
    );
    let mut writer = Writer::new(Vec::new(), bound(4096));
    writer.write(&triple).await.unwrap();
    let output = writer.finish().await.unwrap();
    assert!(std::str::from_utf8(&output).unwrap().contains("&amp;"));
    let config = Config::new(iri("urn:scope"), iri("urn:base"), bound(output.len()));
    let mut actual = Vec::new();
    read(output.as_slice(), &config, async |triple| {
        actual.push(triple);
        Ok::<_, Infallible>(())
    })
    .await
    .unwrap();
    assert_eq!(actual, [triple]);
}

#[tokio::test]
async fn version_predicate_round_trips_only_under_the_rdf11_grammar() {
    use rdf_xml_codec::Syntax;

    let triple = Triple::new(
        Subject::Iri(iri("urn:subject")),
        iri("http://www.w3.org/1999/02/22-rdf-syntax-ns#version"),
        Term::Literal(Literal::string("ordinary vocabulary")),
    );
    let mut rdf12 = Writer::new_rdf12(Vec::new(), bound(4096));
    assert!(matches!(
        rdf12.write(&triple).await,
        Err(WriteError::Unsupported("reserved RDF predicate name"))
    ));
    let output = rdf12.finish().await.unwrap();
    assert!(
        !String::from_utf8(output)
            .unwrap()
            .contains("ordinary vocabulary")
    );

    let mut rdf11 = Writer::new(Vec::new(), bound(4096));
    rdf11.write(&triple).await.unwrap();
    let xml = rdf11.finish().await.unwrap();
    let mut read_back = Vec::new();
    read(
        xml.as_slice(),
        &Config::new(iri("urn:scope"), iri("urn:base"), bound(xml.len()))
            .with_syntax(Syntax::Rdf11),
        async |item| {
            read_back.push(item);
            Ok::<_, Infallible>(())
        },
    )
    .await
    .unwrap();
    assert_eq!(read_back, [triple]);
}
