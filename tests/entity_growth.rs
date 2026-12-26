//! How much entity references may add to a document as a whole.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use rdf_xml_codec::{Config, Error, RdfXmlReader};

const FREE: usize = 8 << 20;

fn config() -> Config {
    let size = |bytes| NonZeroUsize::new(bytes).unwrap();
    let scope = Iri::parse_owned("urn:scope".to_owned()).unwrap();
    Config::without_base(scope, size(1 << 30)).with_state_limits(size(2 << 20), size(2 << 20))
}

/// A document that declares `e` as `value` and has `body` in its root.
fn document(value: &str, body: &str) -> String {
    format!(
        "<!DOCTYPE rdf:RDF [<!ENTITY e '{value}'>]>\n\
         <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" xmlns:p=\"urn:p:\">\n\
         {body}</rdf:RDF>"
    )
}

/// How many triples come before the end, and the error with its line.
async fn read(text: &str) -> (usize, Option<(Error, u64)>) {
    let mut reader = RdfXmlReader::new(text.as_bytes(), config());
    let mut triples = 0;
    loop {
        match reader.next_triple().await {
            Ok(Some(_)) => triples += 1,
            Ok(None) => return (triples, None),
            Err(error) => {
                let line = reader.error_position().expect("a position").line().get();
                return (triples, Some((error, line)));
            }
        }
    }
}

/// Each of these adds the entity to the document once, on one line.
const PLACES: [&str; 5] = [
    "<rdf:Description><p:p>&e;</p:p></rdf:Description>\n",
    "<rdf:Description p:p=\"&e;\"/>\n",
    "<rdf:Description rdf:about=\"urn:&e;\"><p:p/></rdf:Description>\n",
    "<rdf:Description xmlns:q=\"urn:&e;\"><p:p/></rdf:Description>\n",
    "<rdf:Description><p:p rdf:parseType=\"Literal\" xmlns:q=\"urn:&e;\"/></rdf:Description>\n",
];

#[tokio::test]
async fn a_small_document_cannot_become_a_huge_one() {
    // Eight of these are 24 bytes less than what is free, and the ninth is
    // more than the few bytes of the document allow.
    let value = "x".repeat(1 << 20);
    for place in PLACES {
        let (triples, failure) = read(&document(&value, &place.repeat(8))).await;
        assert!(failure.is_none(), "{place}: {failure:?}");
        assert_eq!(triples, 8, "{place}");
    }
}

#[tokio::test]
async fn what_references_add_is_counted_wherever_they_are() {
    let value = "x".repeat(256 << 10);
    for place in PLACES {
        // The entity itself makes the document 256 KiB, which allows 8 MiB more.
        let (_, failure) = read(&document(&value, &place.repeat(80))).await;
        let (error, line) = failure.expect(place);
        let Error::EntityExpansionLimit { limit } = error else {
            panic!("{place}: {error}");
        };
        assert!((2 * FREE..2 * FREE + (1 << 20)).contains(&limit));
        // The first two lines are the head, and 64 references are allowed.
        assert_eq!(line, 67, "{place}");
    }
}

#[tokio::test]
async fn ordinary_references_never_reach_the_limit() {
    // Far more than the free part: only the length of the document allows it.
    let value = "https://spec.edmcouncil.org/fibo/ontology/FND/Utilities/Annot/";
    let place = "<rdf:Description rdf:about=\"&e;a\" p:p=\"&e;&e;&e;\"/>\n";
    let count = 60_000;
    assert!(count * 4 * (value.len() - 3) > FREE);
    let (triples, failure) = read(&document(value, &place.repeat(count))).await;
    assert!(failure.is_none(), "{failure:?}");
    assert_eq!(triples, count);
}
