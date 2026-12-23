//! Names under the caller's prefixes, declared on the document element.

mod common;

use std::num::NonZeroUsize;

use common::read_all;
use iri_namespace::{PrefixLabel, PrefixMap, RedeclarationPolicy};
use iri_rfc3987::Iri;
use rdf_structural_model::{Literal, Subject, Term, Triple};
use rdf_xml_codec::{Config, WriteError, Writer};

const RDF_TYPE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";
const BOUND: NonZeroUsize = NonZeroUsize::new(4096).unwrap();

fn iri(s: &str) -> Iri<String> {
    Iri::parse_owned(s.into()).unwrap()
}

fn triple(subject: &str, predicate: &str, object: Term) -> Triple {
    Triple::new(Subject::Iri(iri(subject)), iri(predicate), object)
}

fn text(value: &str) -> Term {
    Term::Literal(Literal::string(value))
}

fn prefixes(bindings: &[(&str, &str)]) -> PrefixMap {
    let mut map = PrefixMap::new(RedeclarationPolicy::Reject);
    for (label, namespace) in bindings {
        map.declare(
            PrefixLabel::try_new((*label).to_owned()).unwrap(),
            iri(namespace),
        )
        .unwrap();
    }
    map
}

/// Writes `triples` under `prefixes` in both versions, checks that they read
/// back as the same graph, and returns the RDF 1.1 document.
async fn round_trip(triples: &[Triple], prefixes: &PrefixMap) -> String {
    let mut documents = Vec::new();
    for writer in [
        Writer::new(Vec::new(), BOUND),
        Writer::new_rdf12(Vec::new(), BOUND),
    ] {
        let mut writer = writer.with_prefixes(prefixes).unwrap();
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
        documents.push(String::from_utf8(output).unwrap());
    }
    documents.swap_remove(0)
}

#[tokio::test]
async fn declared_prefixes_name_types_properties_and_attributes() {
    let output = round_trip(
        &[
            triple("urn:s", RDF_TYPE, Term::Iri(iri("https://e.org/v#Thing"))),
            triple("urn:s", "https://e.org/v#name", text("first")),
            triple("urn:s", "https://e.org/w#note", text("other namespace")),
            triple("urn:s", "https://e.org/v#name", text("second")),
            triple("urn:s", "https://e.org/v#link", Term::Iri(iri("urn:o"))),
        ],
        &prefixes(&[
            ("v", "https://e.org/v#"),
            ("w", "https://e.org/w#"),
            ("unused", "https://e.org/a&b#"),
        ]),
    )
    .await;
    assert!(
        output.contains(r#" xmlns:v="https://e.org/v#""#),
        "{output}"
    );
    assert!(output.contains(r"a&amp;b#"), "{output}");
    assert_eq!(output.matches("xmlns").count(), 4, "{output}");
    assert!(
        output.contains(
            r#"<v:Thing rdf:about="urn:s" v:name="first" w:note="other namespace"><v:name>second</v:name><v:link rdf:resource="urn:o"/></v:Thing>"#
        ),
        "{output}"
    );
}

#[tokio::test]
async fn undeclared_namespaces_keep_the_writers_own_binding() {
    let output = round_trip(
        &[
            triple("urn:s", RDF_TYPE, Term::Iri(iri("https://e.org/v#Thing"))),
            triple("urn:s", "https://e.org/x#name", text("x")),
            triple("urn:s", "https://e.org/v#name", text("v")),
            triple("urn:t", RDF_TYPE, Term::Iri(iri("https://e.org/x#Other"))),
            triple("urn:t", "https://e.org/v#name", text("v")),
        ],
        &prefixes(&[("v", "https://e.org/v#")]),
    )
    .await;
    assert!(
        output.contains(
            r#"<v:Thing rdf:about="urn:s" xmlns:n="https://e.org/x#" n:name="x" v:name="v"/>"#
        ),
        "{output}"
    );
    assert!(
        output.contains(r#"<n:Other xmlns:n="https://e.org/x#" rdf:about="urn:t" v:name="v"/>"#),
        "{output}"
    );
}

#[tokio::test]
async fn a_declared_n_never_meets_the_writers_own_prefix() {
    let output = round_trip(
        &[
            triple("urn:s", RDF_TYPE, Term::Iri(iri("https://e.org/x#Thing"))),
            triple("urn:s", "https://e.org/n#name", text("n")),
            triple("urn:s", "https://e.org/x#name", text("x")),
        ],
        &prefixes(&[("n", "https://e.org/n#"), ("n1", "https://e.org/n1#")]),
    )
    .await;
    assert!(
        output.contains(
            r#"<n2:Thing xmlns:n2="https://e.org/x#" rdf:about="urn:s" n:name="n" n2:name="x"/>"#
        ),
        "{output}"
    );
}

#[tokio::test]
async fn labels_rdf_xml_cannot_declare_are_left_out() {
    let output = round_trip(
        &[
            triple("urn:s", RDF_TYPE, Term::Iri(iri("https://e.org/v#Thing"))),
            triple("urn:s", "https://e.org/r#name", text("r")),
        ],
        &prefixes(&[
            ("", "https://e.org/v#"),
            ("rdf", "https://e.org/r#"),
            ("its", "https://e.org/i#"),
            ("xmlish", "https://e.org/x#"),
            ("text", "http://www.w3.org/2005/11/its"),
        ]),
    )
    .await;
    assert!(!output.contains("xmlish"), "{output}");
    assert!(!output.contains("xmlns:text"), "{output}");
    assert!(
        output.contains(r#"xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#""#),
        "{output}"
    );
    assert!(
        output.contains(r#"<n:Thing xmlns:n="https://e.org/v#""#),
        "{output}"
    );
}

#[tokio::test]
async fn prefixes_are_refused_once_the_document_has_started() {
    let mut writer = Writer::new(Vec::new(), BOUND);
    writer
        .write(&triple("urn:s", "https://e.org/v#name", text("v")))
        .await
        .unwrap();
    assert!(matches!(
        writer.with_prefixes(&prefixes(&[("v", "https://e.org/v#")])),
        Err(WriteError::Unsupported(_))
    ));
}
