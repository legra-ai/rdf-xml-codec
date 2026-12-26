//! Documents read without a base IRI, and the relative references in them.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use rdf_xml_codec::{Config, DocumentPosition, Error, RdfXmlReader};

const BASE: &str = "http://example.org/dir/doc";

fn iri(text: &str) -> Iri<String> {
    Iri::parse_owned(text.to_owned()).unwrap()
}

fn without_base() -> Config {
    Config::without_base(iri("urn:scope"), NonZeroUsize::MAX)
}

fn with_base() -> Config {
    Config::new(iri("urn:scope"), iri(BASE), NonZeroUsize::MAX)
}

fn document(attributes: &str, content: &str) -> String {
    format!(
        "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" \
         xmlns:e=\"urn:e:\"{attributes}>\n{content}</rdf:RDF>"
    )
}

/// The statements of `text`, or the first error and where it is.
async fn read(
    text: &str,
    config: Config,
) -> Result<Vec<String>, (Error, Option<DocumentPosition>)> {
    let mut reader = RdfXmlReader::new(text.as_bytes(), config);
    let mut triples = Vec::new();
    loop {
        match reader.next_triple().await {
            Ok(Some(triple)) => triples.push(format!("{triple:?}")),
            Ok(None) => return Ok(triples),
            Err(error) => return Err((error, reader.error_position())),
        }
    }
}

/// Checks that reading fails on `reference` in the tag that starts at `§`,
/// and that a base is all that is missing.
async fn lacks_a_base(marked: &str, reference: &str) {
    let marked = document("", marked);
    let (before, after) = marked.split_once('§').expect("a mark");
    let text = format!("{before}{after}");
    match read(&text, without_base()).await {
        Err((Error::RelativeIri { reference: found }, position)) => {
            assert_eq!(&*found, reference, "{text}");
            let expected = DocumentPosition::START.after(before.as_bytes());
            assert_eq!(position, Some(expected), "{text}");
        }
        other => panic!("{other:?} in {text}"),
    }
    read(&text, with_base()).await.unwrap();
}

#[tokio::test]
async fn every_place_of_a_reference_reports_it() {
    for (marked, reference) in [
        ("§<e:T rdf:about=\"rel\"/>", "rel"),
        ("§<e:T rdf:about=\"\"/>", ""),
        ("§<e:T rdf:about=\"//host/é\"/>", "//host/é"),
        ("§<e:T rdf:ID=\"x\"/>", "#x"),
        ("§<e:T rdf:about=\"urn:s\" xml:base=\"dir/\"/>", "dir/"),
        ("<e:T>\n§<e:p rdf:resource=\"../o?q\"/></e:T>", "../o?q"),
        ("<e:T>§<e:p rdf:datatype=\"#d\">1</e:p></e:T>", "#d"),
        ("<e:T>§<e:p rdf:ID=\"r\">1</e:p></e:T>", "#r"),
        ("<e:T>§<e:p rdf:annotation=\"a\">1</e:p></e:T>", "a"),
        ("§<rdf:Description rdf:type=\"T\"/>", "T"),
        ("§<n:T xmlns:n=\"ns#\"/>", "ns#T"),
    ] {
        lacks_a_base(marked, reference).await;
    }
}

#[tokio::test]
async fn absolute_references_need_no_base() {
    let text = document(
        "",
        "<e:T rdf:about=\"http://h/a/./b/../c#f\"><e:p rdf:resource=\"urn:o\"/>\
         <e:q rdf:datatype=\"urn:d\">1</e:q></e:T>",
    );
    let triples = read(&text, without_base()).await.unwrap();
    assert_eq!(triples, read(&text, with_base()).await.unwrap());
    assert!(triples[0].contains("path: \"/a/./b/../c\""), "{triples:?}");
}

#[tokio::test]
async fn the_document_can_set_the_base() {
    let text = document(
        " xml:base=\"http://example.org/dir/doc#f\"",
        "<e:T rdf:about=\"\"><e:p rdf:resource=\"o\"/></e:T><e:T rdf:ID=\"i\"/>",
    );
    let triples = read(&text, without_base()).await.unwrap();
    assert_eq!(triples, read(&text, with_base()).await.unwrap());
    assert!(triples[0].contains("path: \"/dir/doc\""), "{triples:?}");
}

#[tokio::test]
async fn an_invalid_reference_is_not_a_relative_one() {
    for config in [without_base(), with_base()] {
        let text = document("", "<e:T rdf:about=\"1a:b\"/>");
        let (error, _) = read(&text, config).await.unwrap_err();
        assert!(matches!(error, Error::Syntax(_)), "{error}");
    }
}
