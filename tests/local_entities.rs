//! Internal-subset text entities, as used by OWL 2 RDF/XML documents and the
//! W3C OWL 2 test-case manifest (`<!ENTITY owl 'http://www.w3.org/2002/07/owl#'>`).

mod common;

use common::read_all;

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use rdf_structural_model::{Subject, Term};
use rdf_xml_codec::{Config, Error};

fn config(bytes: usize) -> Config {
    Config::new(
        Iri::parse_owned("urn:scope".into()).unwrap(),
        Iri::parse_owned("https://example.org/a/".into()).unwrap(),
        NonZeroUsize::new(bytes).unwrap(),
    )
}

fn iri(text: &str) -> Iri<String> {
    Iri::parse_owned(text.to_owned()).unwrap()
}

#[tokio::test]
async fn expands_entities_in_namespaces_attributes_and_text() {
    let xml = br#"<?xml version="1.0"?>
<!DOCTYPE rdf:RDF [
  <!ENTITY rdf 'http://www.w3.org/1999/02/22-rdf-syntax-ns#'>
  <!ENTITY owl "http://www.w3.org/2002/07/owl#">
  <!ENTITY ex 'urn:ex:'>
  <!ENTITY who 'Bijan'>
]>
<rdf:RDF xmlns:rdf="&rdf;" xmlns:owl ="&owl;" xmlns:ex="&ex;">
  <owl:Class rdf:about="&ex;A">
    <ex:creator>by &who; &amp; co</ex:creator>
    <ex:seeAlso rdf:resource="&owl;Thing"/>
  </owl:Class>
</rdf:RDF>"#;
    let triples = read_all(xml.as_slice(), &config(4096)).await.unwrap();
    assert_eq!(triples.len(), 3);
    assert_eq!(triples[0].subject(), &Subject::Iri(iri("urn:ex:A")));
    assert_eq!(
        triples[0].object(),
        &Term::Iri(iri("http://www.w3.org/2002/07/owl#Class"))
    );
    let Term::Literal(literal) = triples[1].object() else {
        panic!("expected literal")
    };
    assert_eq!(literal.lexical(), "by Bijan & co");
    assert_eq!(
        triples[2].object(),
        &Term::Iri(iri("http://www.w3.org/2002/07/owl#Thing"))
    );
}

#[tokio::test]
async fn refuses_undeclared_and_non_text_entities() {
    let undeclared = br#"<!DOCTYPE rdf:RDF [<!ENTITY ex 'urn:ex:'>]>
<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about="&other;A"/>
</rdf:RDF>"#;
    assert!(
        read_all(undeclared.as_slice(), &config(4096))
            .await
            .is_err()
    );
    for subset in [
        r#"<!DOCTYPE rdf:RDF SYSTEM "urn:dtd">"#,
        r#"<!DOCTYPE rdf:RDF [<!ENTITY % p 'x'>]>"#,
        r#"<!DOCTYPE rdf:RDF [<!ENTITY m '<a/>'>]>"#,
        r#"<!DOCTYPE rdf:RDF [<!ENTITY n '&m;'>]>"#,
        r#"<!DOCTYPE rdf:RDF [<!ENTITY e SYSTEM "urn:x">]>"#,
        r#"<!DOCTYPE rdf:RDF [<!ENTITY a 'x'><!ENTITY a 'y'>]>"#,
    ] {
        let xml =
            format!("{subset}<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"/>");
        assert!(
            matches!(
                read_all(xml.as_bytes(), &config(4096)).await,
                Err(Error::Unsupported(_) | Error::Syntax(_))
            ),
            "{subset}"
        );
    }
}

#[tokio::test]
async fn bounds_expanded_attribute_bytes_by_the_event_budget() {
    let long = "x".repeat(600);
    let xml = format!(
        "<!DOCTYPE rdf:RDF [<!ENTITY l '{long}'>]>\n\
         <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\
         <rdf:Description rdf:about=\"urn:&l;&l;&l;&l;\"/></rdf:RDF>"
    );
    let limited = config(1 << 20).with_state_limits(
        NonZeroUsize::new(1024).unwrap(),
        NonZeroUsize::new(1024).unwrap(),
    );
    assert!(matches!(
        read_all(xml.as_bytes(), &limited).await,
        Err(Error::EventLimit { limit: 1024 })
    ));
}

#[tokio::test]
async fn refuses_a_second_or_late_doctype() {
    let late = br#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"/>
<!DOCTYPE rdf:RDF [<!ENTITY ex 'urn:ex:'>]>"#;
    assert!(read_all(late.as_slice(), &config(4096)).await.is_err());
}
