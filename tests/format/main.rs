//! RDF/XML as a format for a program that takes any.
#![cfg(feature = "format")]

mod unreliable;

use std::{num::NonZeroU64, sync::Arc};

use iri_rfc3987::Iri;
use owl_structural_model::{
    DocumentBytes, DocumentLocation, DocumentSyntax, FormatError, FormatErrorKind, FormatInput,
    TripleFormat, TripleReader,
};
use rdf_structural_model::{Subject, Term, Triple};
use rdf_xml_codec::{Error, RdfXmlFormat};
use unreliable::Unreliable;

const SHOP: &str = r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:e="urn:e:">
<rdf:Description rdf:about="urn:e:a"><e:p><rdf:Description>
<e:q rdf:resource="item"/></rdf:Description></e:p></rdf:Description>
"#;
const END: &str = "</rdf:RDF>";

fn location(iri: &str) -> DocumentLocation {
    DocumentLocation::new(Iri::parse(iri).expect("an IRI").into())
}

/// The triples of `source`, up to the first error.
async fn read<S: DocumentBytes + 'static>(
    source: S,
    location: &str,
) -> (Vec<Triple>, Option<FormatError>) {
    let location = self::location(location);
    let mut input = FormatInput::new(source, &location, DocumentSyntax::RdfXml);
    let mut reader = RdfXmlFormat.triples(&mut input).await.unwrap();
    let mut triples = Vec::new();
    loop {
        match reader.next_triple().await {
            Ok(Some(triple)) => triples.push(triple),
            Ok(None) => {
                assert!(reader.passed_over().is_nothing());
                return (triples, None);
            }
            Err(error) => return (triples, Some(error)),
        }
    }
}

fn text(text: &str) -> Arc<[u8]> {
    text.as_bytes().into()
}

#[tokio::test]
async fn it_gives_the_triples_of_the_document_at_its_location() {
    assert!(RdfXmlFormat.reads(DocumentSyntax::RdfXml));
    assert!(!RdfXmlFormat.reads(DocumentSyntax::Turtle));
    let (here, error) = read(text(&format!("{SHOP}{END}")), "file:///data/shop").await;
    assert!(error.is_none(), "{error:?}");
    let (there, _) = read(text(&format!("{SHOP}{END}")), "file:///other/shop").await;
    let item = |triples: &[Triple]| {
        triples.iter().find_map(|triple| match triple.object() {
            Term::Iri(iri) => Some(iri.as_str().to_owned()),
            _ => None,
        })
    };
    assert_eq!(item(&here).as_deref(), Some("file:///data/item"));
    assert_eq!(item(&there).as_deref(), Some("file:///other/item"));
    let node = |triples: &[Triple]| {
        triples.iter().find_map(|triple| match triple.subject() {
            Subject::BlankNode(node) => Some(node.clone()),
            _ => None,
        })
    };
    assert!(node(&here).is_some());
    assert_ne!(node(&here), node(&there));
}

#[tokio::test]
async fn an_error_has_its_line_and_the_error_of_the_codec() {
    let document = format!("{SHOP}<e:a rdf:about=\"urn:e:b\"></e:b>{END}");
    let (triples, error) = read(text(&document), "file:///shop").await;
    let error = error.expect("an error");
    // The type of the element comes before its end is seen.
    assert_eq!(triples.len(), 3);
    assert_eq!(error.kind(), FormatErrorKind::Decode);
    assert_eq!(error.position().map(|at| at.line()), NonZeroU64::new(4));
    assert!(error.cause().unwrap().is::<Error>());
}

/// A valid document beyond a limit is not a broken one.
#[tokio::test]
async fn a_document_beyond_a_limit_is_an_error_of_that_kind() {
    let document = {
        let nested = 100_000;
        let open = "<rdf:Description><e:p>".repeat(nested);
        let close = "</e:p></rdf:Description>".repeat(nested);
        format!("{SHOP}{open}{close}{END}")
    };
    let (_, error) = read(text(&document), "file:///shop").await;
    let error = error.expect("an error");
    assert_eq!(error.kind(), FormatErrorKind::Limit, "{error}");
}

/// A connection that breaks after the statements is not the fault of the
/// document.
#[tokio::test]
async fn a_source_that_fails_halfway_is_not_a_broken_document() {
    let source = Unreliable {
        text: SHOP.to_owned(),
        whole: 0,
    };
    let (triples, error) = read(source, "file:///shop").await;
    let error = error.expect("an error");
    assert_eq!(triples.len(), 2);
    assert_eq!(error.kind(), FormatErrorKind::Source, "{error}");
}
