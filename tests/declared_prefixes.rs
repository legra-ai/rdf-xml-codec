//! The prefixes of a document, reported beside its triples.

mod common;

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use rdf_xml_codec::{Config, Error, RdfXmlReader};

const DOCUMENT: &str = r#"<!DOCTYPE rdf:RDF [<!ENTITY o "http://example.org/o#">]>
<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:o="&o;" xmlns="urn:d:">
  <rdf:Description rdf:about="urn:s"><i:p xmlns:i="urn:i:" xmlns:o="urn:other:">x</i:p></rdf:Description>
  <rdf:Description rdf:about="urn:t"><i:p xmlns:i="urn:second:">x</i:p></rdf:Description>
</rdf:RDF>"#;

fn bytes(count: usize) -> NonZeroUsize {
    NonZeroUsize::new(count).unwrap()
}

fn config() -> Config {
    let iri = |text: &str| Iri::parse_owned(text.to_owned()).unwrap();
    Config::new(iri("urn:scope"), iri("https://example.org/"), bytes(4096))
}

async fn declared(config: Config) -> Result<Vec<(String, String)>, Error> {
    let mut reader = RdfXmlReader::new(DOCUMENT.as_bytes(), config);
    while reader.next_triple().await?.is_some() {}
    Ok(reader
        .declared_prefixes()
        .map(|(label, namespace)| (label.as_str().to_owned(), namespace.as_str().to_owned()))
        .collect())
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
    assert_eq!(declared(config()).await.unwrap(), []);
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
