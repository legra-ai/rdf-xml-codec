//! Namespace scoping and QName handling of the reader and writer.

mod common;

use common::{read_all, read_first};

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use rdf_structural_model::{Literal, Subject, Term, Triple};
use rdf_xml_codec::{Config, Error, WriteError, Writer};

fn iri(text: &str) -> Iri<String> {
    Iri::parse_owned(text.into()).unwrap()
}

fn config(bytes: usize) -> Config {
    Config::new(
        iri("urn:scope"),
        iri("https://example.org/a/"),
        NonZeroUsize::new(bytes).unwrap(),
    )
}

#[tokio::test]
async fn namespace_redeclarations_end_with_their_element() {
    let xml = br#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:e="urn:outer:" xmlns="urn:default:">
      <Thing rdf:about="urn:s"><e:p xmlns:e="urn:inner:">x</e:p><e:p>y</e:p></Thing>
    </rdf:RDF>"#;
    let triples = read_all(xml.as_slice(), &config(4096)).await.unwrap();
    let predicates: Vec<_> = triples.iter().map(|t| t.predicate().as_str()).collect();
    assert_eq!(
        predicates,
        [
            "http://www.w3.org/1999/02/22-rdf-syntax-ns#type",
            "urn:inner:p",
            "urn:outer:p"
        ]
    );
    assert_eq!(triples[0].object(), &Term::Iri(iri("urn:default:Thing")));
}

#[tokio::test]
async fn an_undeclared_default_namespace_leaves_names_unqualified() {
    let xml =
        br#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns="urn:default:">
      <Thing xmlns="" rdf:about="urn:s"/>
    </rdf:RDF>"#;
    let result = read_first(xml.as_slice(), &config(4096)).await;
    assert!(matches!(
        result,
        Err(Error::Syntax("expected a namespace-qualified name"))
    ));
}

#[tokio::test]
async fn undeclared_prefixes_are_refused_and_reserved_prefixes_read() {
    let undeclared = br#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
      <u:Thing rdf:about="urn:s"/>
    </rdf:RDF>"#;
    assert!(matches!(
        read_first(undeclared.as_slice(), &config(4096)).await,
        Err(Error::Syntax("undeclared namespace prefix"))
    ));
    let reserved =
        br#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:xmlx="urn:x:">
      <xmlx:Thing rdf:about="urn:s"/>
    </rdf:RDF>"#;
    let triple = read_first(reserved.as_slice(), &config(4096))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(triple.object(), &Term::Iri(iri("urn:x:Thing")));
}

#[tokio::test]
async fn relative_namespace_names_resolve_against_the_document_base() {
    let xml =
        br#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:v="vocab#">
      <v:Thing rdf:about="urn:s"/>
    </rdf:RDF>"#;
    let triple = read_first(xml.as_slice(), &config(4096))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        triple.object(),
        &Term::Iri(iri("https://example.org/a/vocab#Thing"))
    );
}

#[tokio::test]
async fn invalid_local_names_are_refused() {
    let xml =
        br#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:e="urn:e:">
      <e:a:b rdf:about="urn:s"/>
    </rdf:RDF>"#;
    assert!(matches!(
        read_first(xml.as_slice(), &config(4096)).await,
        Err(Error::Syntax("invalid XML qualified name"))
    ));
}

#[tokio::test]
async fn xml_literals_declare_inherited_bindings_not_redeclared_at_their_root() {
    let xml = br#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:e="urn:e:" xmlns:f="urn:f:">
      <rdf:Description rdf:about="urn:s"><e:p rdf:parseType="Literal"><f:x xmlns:e="urn:other:"/></e:p></rdf:Description>
    </rdf:RDF>"#;
    let triples = read_all(xml.as_slice(), &config(4096)).await.unwrap();
    let Term::Literal(literal) = triples[0].object() else {
        panic!("expected an XML literal")
    };
    assert_eq!(
        literal.lexical(),
        r#"<f:x xmlns:e="urn:other:" xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:f="urn:f:"></f:x>"#
    );
}

async fn written(triple: &Triple) -> Result<String, WriteError> {
    let mut writer = Writer::new(Vec::new(), NonZeroUsize::new(4096).unwrap());
    writer.write(triple).await?;
    Ok(String::from_utf8(writer.finish().await?).unwrap())
}

#[tokio::test]
async fn rdf_predicates_use_the_document_prefix() {
    let triple = Triple::new(
        Subject::Iri(iri("urn:s")),
        iri("http://www.w3.org/1999/02/22-rdf-syntax-ns#value"),
        Term::Literal(Literal::string("v")),
    );
    let xml = written(&triple).await.unwrap();
    assert!(xml.contains("<rdf:value>v</rdf:value>"));
    assert!(!xml.contains("rdf:datatype="));
    assert!(!xml.contains("xmlns:n="));
    let read = read_all(xml.as_bytes(), &config(xml.len())).await.unwrap();
    assert_eq!(read, [triple]);
}

#[tokio::test]
async fn other_predicates_declare_a_default_namespace() {
    let triple = Triple::new(
        Subject::Iri(iri("urn:s")),
        iri("https://example.org/vocab#name"),
        Term::Iri(iri("urn:o")),
    );
    let xml = written(&triple).await.unwrap();
    assert!(xml.contains(r#"<name xmlns="https://example.org/vocab#" rdf:resource="urn:o"/>"#));
    let read = read_all(xml.as_bytes(), &config(xml.len())).await.unwrap();
    assert_eq!(read, [triple]);
}

#[tokio::test]
async fn predicates_without_an_element_name_are_typed_errors() {
    for predicate in ["https://example.org/123", "https://example.org/vocab#"] {
        let triple = Triple::new(
            Subject::Iri(iri("urn:s")),
            iri(predicate),
            Term::Iri(iri("urn:o")),
        );
        let mut writer = Writer::new(Vec::new(), NonZeroUsize::new(4096).unwrap());
        let error = writer.write(&triple).await.unwrap_err();
        assert!(
            matches!(&error, WriteError::UnwritablePredicate { predicate: p } if p == predicate)
        );
        let xml = String::from_utf8(writer.finish().await.unwrap()).unwrap();
        assert!(!xml.contains("Description"));
    }
}

/// Every element sees thousands of declarations, and the names outnumber
/// what the reader remembers.
#[tokio::test]
async fn names_resolve_among_thousands_of_declarations() {
    const COUNT: usize = 3000;
    let declared: String = (0..COUNT)
        .map(|number| format!(" xmlns:p{number}=\"urn:{number}:\""))
        .collect();
    let properties: String = (0..COUNT)
        .map(|number| format!("<p{number}:p>x</p{number}:p>"))
        .collect();
    let xml = format!(
        "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"{declared}>\
         <rdf:Description rdf:about=\"urn:s\">{properties}\
         <p7:literal rdf:parseType=\"Literal\" xmlns:p8=\"urn:inner:\"><a/></p7:literal>\
         </rdf:Description></rdf:RDF>"
    );
    let triples = read_all(xml.as_bytes(), &config(1 << 20)).await.unwrap();
    assert_eq!(triples.len(), COUNT + 1);
    for (number, triple) in triples[..COUNT].iter().enumerate() {
        assert_eq!(triple.predicate().as_str(), format!("urn:{number}:p"));
    }
    let Term::Literal(literal) = triples[COUNT].object() else {
        panic!("an XML literal is a literal");
    };
    let expected = declared.replace("\"urn:8:\"", "\"urn:inner:\"");
    assert_eq!(
        literal.lexical(),
        format!("<a xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"{expected}></a>")
    );
}
