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
        r#"<!DOCTYPE rdf:RDF [<!ENTITY % p 'x'>]>"#,
        r#"<!DOCTYPE rdf:RDF [<!ENTITY m '<a/>'>]>"#,
        r#"<!DOCTYPE rdf:RDF [<!ENTITY m '&#60;a/>'>]>"#,
        r#"<!DOCTYPE rdf:RDF [<!ENTITY n '&m;'>]>"#,
        r#"<!DOCTYPE rdf:RDF [<!ENTITY n '&n;'>]>"#,
        r#"<!DOCTYPE rdf:RDF [<!ENTITY a '&b;'><!ENTITY b '&a;'>]>"#,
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

async fn read_with_doctype(doctype: &str) -> Result<Vec<rdf_structural_model::Triple>, Error> {
    let xml =
        format!("{doctype}<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"/>");
    read_all(xml.as_bytes(), &config(1 << 20)).await
}

#[tokio::test]
async fn reads_a_fibo_style_header() {
    let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE rdf:RDF [
	<!ENTITY cmns-av "https://www.omg.org/spec/Commons/AnnotationVocabulary/">
	<!ENTITY fibo-fnd-utl-av "https://spec.edmcouncil.org/fibo/ontology/FND/Utilities/AnnotationVocabulary/">
	<!ENTITY owl "http://www.w3.org/2002/07/owl#">
	<!ENTITY rdf "http://www.w3.org/1999/02/22-rdf-syntax-ns#">
	<!ENTITY rdfs "http://www.w3.org/2000/01/rdf-schema#">
	<!ENTITY xsd "http://www.w3.org/2001/XMLSchema#">
]>
<rdf:RDF xml:base="https://spec.edmcouncil.org/fibo/ontology/FND/Utilities/AnnotationVocabulary/"
	xmlns:cmns-av="https://www.omg.org/spec/Commons/AnnotationVocabulary/"
	xmlns:owl="http://www.w3.org/2002/07/owl#"
	xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"
	xmlns:rdfs="http://www.w3.org/2000/01/rdf-schema#">
	<owl:Ontology rdf:about="https://spec.edmcouncil.org/fibo/ontology/FND/Utilities/AnnotationVocabulary/">
		<owl:imports rdf:resource="&cmns-av;"/>
	</owl:Ontology>
	<owl:AnnotationProperty rdf:about="&fibo-fnd-utl-av;adaptedFrom">
		<rdfs:subPropertyOf rdf:resource="&cmns-av;adaptedFrom"/>
		<rdfs:range rdf:datatype="&xsd;string">ignored</rdfs:range>
	</owl:AnnotationProperty>
</rdf:RDF>"#;
    let triples = read_all(xml.as_slice(), &config(1 << 20)).await.unwrap();
    assert_eq!(triples.len(), 5);
    assert_eq!(
        triples[1].object(),
        &Term::Iri(iri(
            "https://www.omg.org/spec/Commons/AnnotationVocabulary/"
        ))
    );
    assert_eq!(
        triples[2].subject(),
        &Subject::Iri(iri(
            "https://spec.edmcouncil.org/fibo/ontology/FND/Utilities/AnnotationVocabulary/adaptedFrom"
        ))
    );
    assert_eq!(
        triples[3].object(),
        &Term::Iri(iri(
            "https://www.omg.org/spec/Commons/AnnotationVocabulary/adaptedFrom"
        ))
    );
}

#[tokio::test]
async fn expands_nested_entities_and_character_references() {
    let xml = br#"<!DOCTYPE rdf:RDF [
  <!ENTITY full '&base;ontology/&mod;'>
  <!ENTITY base 'https://spec.example.org/'>
  <!ENTITY mod 'FND&#x2F;'>
  <!ENTITY note 'A &amp; &full;'>
]>
<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:ex="urn:ex:">
  <rdf:Description rdf:about="&full;Thing"><ex:note>&note;</ex:note></rdf:Description>
</rdf:RDF>"#;
    let triples = read_all(xml.as_slice(), &config(4096)).await.unwrap();
    assert_eq!(
        triples[0].subject(),
        &Subject::Iri(iri("https://spec.example.org/ontology/FND/Thing"))
    );
    let Term::Literal(literal) = triples[0].object() else {
        panic!("expected literal")
    };
    assert_eq!(
        literal.lexical(),
        "A & https://spec.example.org/ontology/FND/"
    );
}

#[tokio::test]
async fn never_fetches_external_entities_or_subsets() {
    for (doctype, entity) in [
        (
            r#"<!DOCTYPE rdf:RDF [<!ENTITY e SYSTEM "file:///etc/passwd">]>"#,
            "e",
        ),
        (
            r#"<!DOCTYPE rdf:RDF [<!ENTITY p PUBLIC "-//X//EN" "urn:x">]>"#,
            "p",
        ),
    ] {
        match read_with_doctype(doctype).await {
            Err(Error::ExternalEntity { name }) => assert_eq!(name, entity),
            other => panic!("{doctype}: {other:?}"),
        }
    }
    for doctype in [
        r#"<!DOCTYPE rdf:RDF SYSTEM "urn:dtd">"#,
        r#"<!DOCTYPE rdf:RDF PUBLIC "-//X//EN" "urn:dtd" [<!ENTITY a 'x'>]>"#,
    ] {
        assert!(
            matches!(read_with_doctype(doctype).await, Err(Error::ExternalSubset)),
            "{doctype}"
        );
    }
}

#[tokio::test]
async fn refuses_an_exponential_expansion_bomb() {
    let mut doctype = String::from("<!DOCTYPE rdf:RDF [<!ENTITY l0 'lollollollol'>");
    for level in 1..10 {
        let previous = format!("&l{};", level - 1).repeat(10);
        doctype.push_str(&format!("<!ENTITY l{level} '{previous}'>"));
    }
    doctype.push_str("]>");
    assert!(matches!(
        read_with_doctype(&doctype).await,
        Err(Error::EntityExpansionLimit { limit: 1_048_576 })
    ));
}

#[tokio::test]
async fn refuses_reference_chains_beyond_the_depth_limit() {
    let mut doctype = String::from("<!DOCTYPE rdf:RDF [<!ENTITY e0 'x'>");
    for level in 1..=20 {
        doctype.push_str(&format!("<!ENTITY e{level} '&e{};'>", level - 1));
    }
    doctype.push_str("]>");
    assert!(matches!(
        read_with_doctype(&doctype).await,
        Err(Error::EntityDepthLimit { limit: 16 })
    ));
}

#[tokio::test]
async fn an_entity_in_an_attribute_can_have_spaces_and_ampersands() {
    let xml = br#"<!DOCTYPE rdf:RDF [<!ENTITY s "a &amp;
	b"><!ENTITY l "&#13;&#10;">]>
<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:e="urn:e:">
  <rdf:Description rdf:about="urn:s" e:p="1 &s; &amp;&#10;&l;2"/>
</rdf:RDF>"#;
    let triples = read_all(xml.as_slice(), &config(4096)).await.unwrap();
    let Term::Literal(literal) = triples[0].object() else {
        panic!("expected literal")
    };
    assert_eq!(literal.lexical(), "1 a &  b &\n  2");
}
