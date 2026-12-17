//! The writer's streaming abbreviations: consecutive statements about one
//! subject share a node element, `rdf:type` first makes it typed, and plain
//! literals become property attributes while its start tag is open.

mod common;

use std::num::NonZeroUsize;

use common::read_all;
use iri_rfc3987::Iri;
use rdf_structural_model::{Literal, Subject, Term, Triple};
use rdf_xml_codec::{Config, Writer};

const RDF_TYPE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";

fn iri(s: &str) -> Iri<String> {
    Iri::parse_owned(s.into()).unwrap()
}

fn triple(subject: &str, predicate: &str, object: Term) -> Triple {
    Triple::new(Subject::Iri(iri(subject)), iri(predicate), object)
}

fn text(value: &str) -> Term {
    Term::Literal(Literal::string(value))
}

/// Writes `triples` with a fragment bound of `bound` bytes, checks that they
/// read back as the same graph, and returns the document. The reader emits
/// one start tag's property attributes in IRI order.
async fn round_trip(triples: &[Triple], bound: usize) -> String {
    let mut writer = Writer::new(Vec::new(), NonZeroUsize::new(bound).unwrap());
    for triple in triples {
        writer.write(triple).await.unwrap();
    }
    let output = writer.finish().await.unwrap();
    let config = Config::new(
        iri("urn:scope"),
        iri("urn:base"),
        NonZeroUsize::new(output.len()).unwrap(),
    );
    let read = read_all(output.as_slice(), &config).await.unwrap();
    assert_eq!(read.len(), triples.len());
    assert!(
        triples.iter().all(|triple| read.contains(triple)),
        "{read:?}"
    );
    String::from_utf8(output).unwrap()
}

#[tokio::test]
async fn consecutive_statements_share_one_typed_node_element() {
    let triples = [
        triple(
            "urn:s",
            RDF_TYPE,
            Term::Iri(iri("https://example.org/v#Thing")),
        ),
        triple("urn:s", "https://example.org/v#name", text("first")),
        triple("urn:s", "https://example.org/v#name", text("second")),
        triple(
            "urn:s",
            "https://example.org/v#link",
            Term::Iri(iri("urn:o")),
        ),
        triple("urn:t", "https://example.org/v#name", text("other")),
    ];
    let output = round_trip(&triples, 4096).await;
    assert_eq!(output.matches("rdf:about=").count(), 2, "{output}");
    assert!(output.contains(r#"<n:Thing xmlns:n="https://example.org/v#" rdf:about="urn:s""#));
    // The first literal is an attribute; a repeated predicate is an element.
    assert!(output.contains(r#" n:name="first""#), "{output}");
    assert!(output.contains("<n:name>second</n:name>"), "{output}");
    assert!(output.contains("</n:Thing>"), "{output}");
    // The type statement is the typed element, not a property.
    assert!(!output.contains("rdf:type"), "{output}");
}

#[tokio::test]
async fn a_type_after_other_statements_stays_a_property() {
    let triples = [
        triple("urn:s", "https://example.org/v#name", text("n")),
        triple(
            "urn:s",
            RDF_TYPE,
            Term::Iri(iri("https://example.org/v#Thing")),
        ),
    ];
    let output = round_trip(&triples, 4096).await;
    assert!(output.contains("<rdf:Description"), "{output}");
    assert!(output.contains("<rdf:type rdf:resource="), "{output}");
}

#[tokio::test]
async fn attributes_stop_at_the_cap_and_at_a_foreign_namespace() {
    let mut triples: Vec<Triple> = (0..20)
        .map(|index| {
            triple(
                "urn:s",
                &format!("https://example.org/v#p{index}"),
                text("v"),
            )
        })
        .collect();
    triples.push(triple("urn:s", "https://example.org/w#q", text("w")));
    let output = round_trip(&triples, 4096).await;
    let start_tag = &output[output.find("<rdf:Description").unwrap()..];
    let start_tag = &start_tag[..start_tag.find('>').unwrap()];
    assert_eq!(start_tag.matches("=\"v\"").count(), 16, "{start_tag}");
    assert!(output.contains("<n:p16>v</n:p16>"), "{output}");
    assert!(
        output.contains(r#"<q xmlns="https://example.org/w#">w</q>"#),
        "{output}"
    );
}

#[tokio::test]
async fn literals_with_metadata_are_never_attributes() {
    let typed = Literal::typed(
        "1".to_owned(),
        iri("http://www.w3.org/2001/XMLSchema#integer"),
    )
    .unwrap();
    let triples = [
        triple("urn:s", "https://example.org/v#count", Term::Literal(typed)),
        triple("urn:s", "https://example.org/v#name", text("after")),
    ];
    let output = round_trip(&triples, 4096).await;
    assert!(output.contains("rdf:datatype="), "{output}");
    // The element closed the start tag, so the plain literal is an element.
    assert!(
        output.contains(r#"<name xmlns="https://example.org/v#">after</name>"#),
        "{output}"
    );
}

/// The smallest fragment bound that accepts every triple in turn.
async fn min_bound(triples: &[Triple]) -> usize {
    let mut bound = 1;
    'search: loop {
        let mut writer = Writer::new(Vec::new(), NonZeroUsize::new(bound).unwrap());
        for triple in triples {
            if writer.write(triple).await.is_err() {
                bound += 1;
                continue 'search;
            }
        }
        return bound;
    }
}

#[tokio::test]
async fn closing_a_node_does_not_count_against_the_next_fragment() {
    let long = "https://example.org/a-rather-long-vocabulary-namespace/v#";
    let triples = [
        triple("urn:s", RDF_TYPE, Term::Iri(iri(&format!("{long}Thing")))),
        triple("urn:s", &format!("{long}link"), Term::Iri(iri("urn:o"))),
        triple("urn:t", &format!("{long}name"), text("x")),
    ];
    let bound = min_bound(&triples).await;
    assert_eq!(
        bound,
        min_bound(&triples[..2])
            .await
            .max(min_bound(&triples[2..]).await)
    );
    let output = round_trip(&triples, bound).await;
    assert!(output.contains("</n:Thing>"), "{output}");
}
