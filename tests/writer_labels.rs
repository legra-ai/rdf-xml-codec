//! Blank node labels written as the caller chose them.

mod common;

use common::read_all;

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use rdf_structural_model::{BlankNodeId, BlankNodeLabel, Subject, Term, Triple};
use rdf_xml_codec::{Config, WriteError, Writer};

fn iri(text: &str) -> Iri<String> {
    Iri::parse_owned(text.to_owned()).unwrap()
}

fn blank(label: &str) -> BlankNodeId {
    BlankNodeId::try_new(iri("urn:own"), label.to_owned()).unwrap()
}

fn link(subject: BlankNodeId, object: Term) -> Triple {
    Triple::new(Subject::BlankNode(subject), iri("urn:p"), object)
}

fn writer() -> Writer<Vec<u8>> {
    Writer::new_rdf12(Vec::new(), NonZeroUsize::new(4096).unwrap())
        .preserving_blank_node_labels(iri("urn:own"))
}

#[tokio::test]
async fn valid_labels_are_written_unchanged_in_every_position() {
    let labels = ["x", "_anon0", "a.b-c", "é", "a."];
    let triples = |name: fn(&str) -> String| {
        let mut triples = Vec::new();
        for label in labels.map(name) {
            let plain = link(blank(&label), Term::BlankNode(blank(&label)));
            triples.push(link(blank("s"), Term::triple(plain.clone())));
            triples.push(plain);
        }
        triples
    };
    let mut writer = writer();
    for triple in &triples(str::to_owned) {
        writer.write(triple).await.unwrap();
    }
    let output = writer.finish().await.unwrap();
    let text = std::str::from_utf8(&output).unwrap();
    for label in labels {
        let count = text.matches(&format!(":nodeID=\"{label}\"")).count();
        assert_eq!(count, 4, "{label} in {text}");
    }
    let config = Config::new(
        iri("urn:own"),
        iri("urn:base"),
        NonZeroUsize::new(output.len()).unwrap(),
    );
    // The reader changes `a.`, which Turtle can't write.
    let read = triples(|label| BlankNodeLabel::Document(label).to_string());
    assert_eq!(read_all(output.as_slice(), &config).await.unwrap(), read);
}

#[tokio::test]
async fn refused_nodes_write_nothing_and_do_not_stop_the_writer() {
    let mut writer = writer();
    for label in ["01", "-a", "a b", "a:b", "[]0", "a\"", "a&"] {
        let error = writer
            .write(&link(blank(label), Term::Iri(iri("urn:o"))))
            .await
            .unwrap_err();
        assert!(matches!(error, WriteError::BlankNodeLabel), "{label}");
    }
    let foreign = BlankNodeId::try_new(iri("urn:other"), "x".to_owned()).unwrap();
    let error = writer
        .write(&link(blank("x"), Term::BlankNode(foreign)))
        .await
        .unwrap_err();
    assert!(matches!(error, WriteError::BlankNodeScope));
    writer
        .write(&link(blank("x"), Term::Iri(iri("urn:o"))))
        .await
        .unwrap();
    let text = String::from_utf8(writer.finish().await.unwrap()).unwrap();
    assert_eq!(text.matches("nodeID").count(), 1, "{text}");
}
