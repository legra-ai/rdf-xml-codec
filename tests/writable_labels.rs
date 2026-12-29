//! What was read can be written with its labels.

mod common;

use std::{
    collections::{BTreeSet, HashMap},
    num::NonZeroUsize,
};

use common::read_all;
use iri_rfc3987::Iri;
use rdf_structural_model::{BlankNodeId, Subject, Term, Triple};
use rdf_xml_codec::{Config, Writer};

const ROOM: NonZeroUsize = NonZeroUsize::new(1 << 16).unwrap();

/// Nodes without a name as subject, as object and as list cells, and `x`,
/// which is used twice under its label.
const NODES: &str = r#"<r:Description><e:p r:parseType="Resource"><e:q>1</e:q></e:p></r:Description>
<r:Description><e:l r:parseType="Collection"><e:T/><r:Description r:nodeID="x"/></e:l></r:Description>
<r:Description r:nodeID="x"><e:p e:q="1"/><e:p r:nodeID="é.b-c"/></r:Description>
"#;

fn scope() -> Iri<String> {
    Iri::parse_owned("urn:scope".to_owned()).unwrap()
}

/// [`NODES`], and after them a node for each of `labels`.
fn followed_by(labels: &BTreeSet<String>) -> String {
    let node =
        |label| format!("<r:Description r:nodeID=\"{label}\"><e:p>2</e:p></r:Description>\n");
    let nodes: String = labels.iter().map(node).collect();
    format!(
        "<r:RDF xmlns:r=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" xmlns:e=\"urn:e:\">\n\
         {NODES}{nodes}</r:RDF>"
    )
}

async fn read(text: &str) -> Vec<Triple> {
    let config = Config::without_base(scope(), ROOM);
    read_all(text.as_bytes(), &config).await.unwrap()
}

async fn write(triples: &[Triple]) -> String {
    let mut writer = Writer::new(Vec::new(), ROOM).preserving_blank_node_labels(scope());
    for triple in triples {
        writer.write(triple).await.unwrap();
    }
    String::from_utf8(writer.finish().await.unwrap()).unwrap()
}

fn nodes(triple: &Triple) -> Vec<&BlankNodeId> {
    let mut nodes = Vec::new();
    if let Subject::BlankNode(node) = triple.subject() {
        nodes.push(node);
    }
    if let Term::BlankNode(node) = triple.object() {
        nodes.push(node);
    }
    nodes
}

fn labels(triples: &[Triple]) -> BTreeSet<String> {
    let nodes = triples.iter().flat_map(nodes);
    nodes.map(|node| node.label().to_owned()).collect()
}

/// The nodes of each triple, numbered in order of appearance.
fn numbered(triples: &[Triple]) -> Vec<Vec<usize>> {
    let mut numbers = HashMap::new();
    let mut number = |node: &BlankNodeId| {
        let next = numbers.len();
        *numbers.entry(node.label().to_owned()).or_insert(next)
    };
    triples
        .iter()
        .map(|triple| nodes(triple).into_iter().map(&mut number).collect())
        .collect()
}

#[tokio::test]
async fn a_document_can_be_written_with_the_labels_that_were_read() {
    let first = read(&followed_by(&BTreeSet::new())).await;
    let again = read(&write(&first).await).await;
    assert_eq!(numbered(&again), numbered(&first));
}

#[tokio::test]
async fn a_later_node_id_like_a_made_label_is_another_node() {
    let plain = labels(&read(&followed_by(&BTreeSet::new())).await);
    let made = |labels: &BTreeSet<String>| -> BTreeSet<String> {
        let made = labels.iter().filter(|it| it.starts_with("_-"));
        made.cloned().collect()
    };
    let mut own = made(&plain);
    assert!(!own.is_empty());
    for _ in 0..3 {
        let first = read(&followed_by(&own)).await;
        let found = labels(&first);
        assert_eq!(found.len(), own.len() + plain.len(), "{found:?}");
        assert!(found.is_superset(&plain));
        let again = read(&write(&first).await).await;
        assert_eq!(numbered(&again), numbered(&first));
        own.extend(made(&found));
    }
}

#[tokio::test]
async fn every_read_gives_the_same_labels() {
    let text = followed_by(&BTreeSet::from(["_-1".to_owned()]));
    assert_eq!(read(&text).await, read(&text).await);
}

/// An `NCName` may end with a dot, but no label of Turtle or N-Triples may.
#[tokio::test]
async fn a_node_id_that_ends_with_a_dot_gets_a_label_that_turtle_can_write() {
    let plain = labels(&read(&followed_by(&BTreeSet::new())).await);
    let first = read(&followed_by(&BTreeSet::from(["a.".to_owned()]))).await;
    let mut expected = plain;
    expected.insert("_-x612e".to_owned());
    assert_eq!(labels(&first), expected);
    let again = read(&write(&first).await).await;
    assert_eq!(numbered(&again), numbered(&first));
}
