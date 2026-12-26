//! The prefixes of a document, reported beside its triples.

mod common;

use std::num::NonZeroUsize;

use iri_namespace::PrefixLabel;
use iri_rfc3987::{Iri, IriRef};
use rdf_xml_codec::{Config, Error, RdfXmlReader};

const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";

const DOCUMENT: &str = r#"<!DOCTYPE rdf:RDF [<!ENTITY o "http://example.org/o#">]>
<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:o="&o;" xmlns="urn:d:">
  <rdf:Description rdf:about="urn:s"><i:p xmlns:i="urn:i:" xmlns:o="urn:other:">x</i:p></rdf:Description>
  <rdf:Description rdf:about="urn:t"><i:p xmlns:i="urn:second:">x</i:p></rdf:Description>
</rdf:RDF>"#;

fn bytes(count: usize) -> NonZeroUsize {
    NonZeroUsize::new(count).unwrap()
}

fn config() -> Config {
    config_of(4096)
}

fn config_of(max_bytes: usize) -> Config {
    let iri = |text: &str| Iri::parse_owned(text.to_owned()).unwrap();
    Config::new(
        iri("urn:scope"),
        iri("https://example.org/"),
        bytes(max_bytes),
    )
}

type Pairs = Vec<(String, String)>;

fn pairs<'a>(found: impl Iterator<Item = (&'a PrefixLabel<String>, &'a IriRef<String>)>) -> Pairs {
    found
        .map(|(label, namespace)| (label.as_str().to_owned(), namespace.as_str().to_owned()))
        .collect()
}

fn owned<const N: usize>(expected: [(&str, &str); N]) -> Pairs {
    expected
        .map(|(label, namespace)| (label.to_owned(), namespace.to_owned()))
        .into()
}

/// The first binding of each prefix of `document`, and every declaration.
async fn read(document: &str, config: Config) -> Result<(Pairs, Pairs), Error> {
    let mut reader = RdfXmlReader::new(document.as_bytes(), config);
    while reader.next_triple().await?.is_some() {}
    Ok((
        pairs(reader.declared_prefixes()),
        pairs(reader.prefix_declarations()),
    ))
}

async fn declared(config: Config) -> Result<Pairs, Error> {
    read(DOCUMENT, config).await.map(|(first, _)| first)
}

/// A document element with one empty node element for each of `namespaces`,
/// which binds `ex` to it.
fn rebinding(namespaces: impl Iterator<Item = String>) -> String {
    let nodes: String = namespaces
        .map(|namespace| format!(r#"<ex:C xmlns:ex="{namespace}"/>"#))
        .collect();
    format!(r#"<rdf:RDF xmlns:rdf="{RDF}">{nodes}</rdf:RDF>"#)
}

#[tokio::test]
async fn each_prefix_is_reported_once_with_its_first_namespace() {
    let expected = [
        ("rdf", "http://www.w3.org/1999/02/22-rdf-syntax-ns#"),
        ("o", "http://example.org/o#"),
        ("", "urn:d:"),
        ("i", "urn:i:"),
    ]
    .map(|(label, namespace)| (label.to_owned(), namespace.to_owned()));
    let found = declared(config().with_declared_prefixes(bytes(4096))).await;
    assert_eq!(found.unwrap(), expected);
}

#[tokio::test]
async fn nothing_is_kept_unless_the_caller_asks() {
    let (first, every) = read(DOCUMENT, config()).await.unwrap();
    assert_eq!((first, every), (Vec::new(), Vec::new()));
}

#[tokio::test]
async fn a_prefix_bound_again_is_declared_with_each_namespace() {
    let document = rebinding(
        ["urn:a:", "urn:b:", "urn:a:", "urn:b:"]
            .map(str::to_owned)
            .into_iter(),
    );
    let (first, every) = read(&document, config().with_declared_prefixes(bytes(4096)))
        .await
        .unwrap();
    assert_eq!(first, owned([("rdf", RDF), ("ex", "urn:a:")]));
    assert_eq!(
        every,
        owned([("rdf", RDF), ("ex", "urn:a:"), ("ex", "urn:b:")])
    );
}

#[tokio::test]
async fn every_declaration_is_in_document_order_used_or_not() {
    let (_, every) = read(DOCUMENT, config().with_declared_prefixes(bytes(4096)))
        .await
        .unwrap();
    let expected = [
        ("rdf", RDF),
        ("o", "http://example.org/o#"),
        ("", "urn:d:"),
        ("i", "urn:i:"),
        ("o", "urn:other:"),
        ("i", "urn:second:"),
    ];
    assert_eq!(every, owned(expected));
}

#[tokio::test]
async fn the_default_namespace_can_be_bound_again_and_undeclared() {
    let document = format!(
        r#"<rdf:RDF xmlns:rdf="{RDF}" xmlns="urn:a:"><C xmlns="urn:b:"/><rdf:Bag xmlns=""/><C/></rdf:RDF>"#
    );
    let (first, every) = read(&document, config().with_declared_prefixes(bytes(4096)))
        .await
        .unwrap();
    assert_eq!(first, owned([("rdf", RDF), ("", "urn:a:")]));
    assert_eq!(every, owned([("rdf", RDF), ("", "urn:a:"), ("", "urn:b:")]));
}

#[tokio::test]
async fn namespaces_of_one_prefix_share_the_budget_and_repeats_are_free() {
    let limited = || config_of(1 << 20).with_declared_prefixes(bytes(4096));
    let repeated = rebinding((0..5000).map(|at| format!("urn:{}:", at % 2)));
    let (_, every) = read(&repeated, limited()).await.unwrap();
    assert_eq!(every.len(), 3);

    let distinct = rebinding((0..5000).map(|at| format!("urn:{at}:")));
    let error = read(&distinct, limited()).await.unwrap_err();
    assert!(
        matches!(error, Error::PrefixLimit { limit: 4096 }),
        "{error}"
    );
}

#[tokio::test]
async fn tens_of_thousands_of_namespaces_of_one_prefix_are_kept() {
    const COUNT: usize = 40_000;
    // Each namespace is declared twice.
    let document = rebinding((0..2 * COUNT).map(|at| format!("urn:{}:", at % COUNT)));
    let limit = 1 << 24;
    let (first, every) = read(
        &document,
        config_of(limit).with_declared_prefixes(bytes(limit)),
    )
    .await
    .unwrap();
    assert_eq!(first, owned([("rdf", RDF), ("ex", "urn:0:")]));
    assert_eq!(every.len(), 1 + COUNT);
    assert_eq!(every[COUNT].1, format!("urn:{}:", COUNT - 1));
}

#[tokio::test]
async fn prefixes_beyond_their_budget_are_refused() {
    let error = declared(config().with_declared_prefixes(bytes(100)))
        .await
        .unwrap_err();
    assert!(
        matches!(error, Error::PrefixLimit { limit: 100 }),
        "{error}"
    );
}

#[tokio::test]
async fn identifiers_have_a_budget_of_their_own() {
    let xml = r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Bag rdf:ID="a"/><rdf:Bag rdf:ID="b"/></rdf:RDF>"#;
    let one = "https://example.org/#a".len();
    for (limit, accepted) in [(2 * one, true), (one, false)] {
        let result =
            common::read_all(xml.as_bytes(), &config().with_max_id_bytes(bytes(limit))).await;
        match result {
            Ok(triples) => assert!(accepted && triples.len() == 2),
            Err(error) => assert!(
                !accepted && matches!(error, Error::IdLimit { limit: at } if at == limit),
                "{error}"
            ),
        }
    }
}
