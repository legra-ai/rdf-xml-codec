//! The layout, rule by rule. `expected.rdf` is the canonical form of `input.rdf`.

use rdf_xml_codec::Form1Error;

use super::support::Document;

const INPUT: &str = include_str!("input.rdf");
const EXPECTED: &str = include_str!("expected.rdf");

/// A document with `content` in its root.
fn document(content: &str) -> String {
    format!(
        "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"\n    \
         xmlns:ex=\"http://example.org/\">{content}</rdf:RDF>"
    )
}

#[tokio::test]
async fn every_rule_has_its_layout() {
    let document = Document::read(INPUT).await.unwrap();
    let written = document.form_1().await.unwrap();
    assert_eq!(written, EXPECTED);
    let read = Document::read(&written).await.unwrap();
    assert_eq!(read.fingerprint(), document.fingerprint());
    assert_eq!(read.form_1().await.unwrap(), written);
}

#[tokio::test]
async fn comments_and_instructions_are_counted() {
    let omissions = Document::read(INPUT).await.unwrap().omissions;
    assert_eq!((omissions.comments(), omissions.instructions()), (2, 1));
    let first = omissions.first().unwrap();
    assert_eq!((first.line().get(), first.byte_offset()), (2, 39));
    let instruction = omissions.first_instruction().unwrap();
    assert_eq!(
        (instruction.line().get(), instruction.byte_offset()),
        (3, 52)
    );
    let none = Document::read(EXPECTED).await.unwrap().omissions;
    // The comments are still there.
    assert_eq!((none.comments(), none.instructions()), (2, 0));
}

#[tokio::test]
async fn an_empty_graph_has_a_root() {
    let written = Document::read(&document("")).await.unwrap().form_1().await;
    let written = written.unwrap();
    let expected = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<rdf:RDF\n    \
                    xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"/>\n";
    assert_eq!(written, expected);
    assert!(Document::read(&written).await.unwrap().triples.is_empty());
}

/// A name need not start after the last `#` or `/`.
#[tokio::test]
async fn a_property_is_split_where_xml_can() {
    let source = document(
        "<rdf:Description rdf:about=\"urn:a\" xmlns:odd=\"http://example.org/1\">\
         <odd:st>x</odd:st></rdf:Description>",
    );
    let written = Document::read(&source).await.unwrap().form_1().await;
    let written = written.unwrap();
    assert!(written.contains("xmlns:odd=\"http://example.org/1\""));
    assert!(written.contains("        <odd:st>x</odd:st>\n"));
}

/// One element nests in another for every member of a list with literals.
#[tokio::test]
async fn a_long_list_of_literals_can_be_read_again() {
    let list = |count: usize| {
        let rest = "<rdf:rest rdf:parseType=\"Resource\"><rdf:first>x</rdf:first>";
        document(&format!(
            "<rdf:Description rdf:about=\"urn:a\"><ex:p rdf:parseType=\"Resource\">\
             <rdf:first>x</rdf:first>{}\
             <rdf:rest rdf:resource=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#nil\"/>\
             {}</ex:p></rdf:Description>",
            rest.repeat(count - 1),
            "</rdf:rest>".repeat(count - 1)
        ))
    };
    let document = Document::read(&list(3_000)).await.unwrap();
    let written = document.form_1().await.unwrap();
    let read = Document::read(&written).await.unwrap();
    assert_eq!(read.triples.len(), document.triples.len());
    assert_eq!(read.form_1().await.unwrap(), written);
}

#[tokio::test]
async fn what_xml_cannot_say_is_an_error() {
    use rdf_structural_model::{Literal, Subject, Term, Triple};
    let iri = |text: &str| iri_rfc3987::Iri::parse_owned(text.to_owned()).unwrap();
    let mut document = Document::read(&document("")).await.unwrap();
    for (property, message) in [
        ("http://example.org/1", "no part at its end is an XML name"),
        (
            "http://www.w3.org/1999/02/22-rdf-syntax-ns#li",
            "its name has another meaning in RDF/XML",
        ),
    ] {
        let object = Term::Iri(iri("urn:o"));
        let subject = Subject::Iri(iri("urn:s"));
        document.triples = vec![Triple::new(subject, iri(property), object)];
        let error = document.form_1().await.unwrap_err();
        assert!(error.to_string().ends_with(message), "{error}");
    }
    let text = Literal::string("a\u{1}");
    let (subject, property) = (Subject::Iri(iri("urn:s")), iri("http://example.org/p"));
    document.triples = vec![Triple::new(subject, property, Term::Literal(text))];
    let error = document.form_1().await.unwrap_err();
    assert!(matches!(
        error,
        Form1Error::Character {
            character: '\u{1}',
            ..
        }
    ));
}

/// Whatever other types it has, as a subject and as a value.
#[tokio::test]
async fn an_individual_has_its_own_element() {
    let source = include_str!("individuals.rdf");
    let expected = include_str!("individuals_expected.rdf");
    let document = Document::read(source).await.unwrap();
    let written = document.form_1().await.unwrap();
    assert_eq!(written, expected);
    let read = Document::read(&written).await.unwrap();
    assert_eq!(read.fingerprint(), document.fingerprint());
    assert_eq!(read.form_1().await.unwrap(), written);
}
