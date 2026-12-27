//! Characters that nobody sees are written as numbers.

use iri_rfc3987::Iri;
use rdf_canonical_form::InvisibleCharacters;
use rdf_structural_model::{Literal, Subject, Term, Triple};
use rdf_xml_codec::Form1Error;

use super::support::Document;

const HEAD: &str = "<rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#' \
                    xmlns:e='http://e.org/'";

fn listed() -> impl Iterator<Item = char> {
    ('\0'..=char::MAX).filter(|character| InvisibleCharacters::contains(*character))
}

fn number(character: char) -> String {
    format!("&#x{:X};", u32::from(character))
}

/// Writes the document, and checks that the result has the same statements
/// and is stable.
async fn form_1(document: &Document) -> String {
    let text = document.form_1().await.unwrap();
    let again = Document::read(&text).await.unwrap();
    let sorted = |document: &Document| {
        let mut triples: Vec<_> = document
            .triples
            .iter()
            .map(|triple| format!("{triple:?}"))
            .collect();
        triples.sort_unstable();
        triples
    };
    assert_eq!(sorted(&again), sorted(document), "{text}");
    assert_eq!(again.form_1().await.unwrap(), text);
    text
}

/// A document with one statement for each text.
async fn with_texts(texts: &[String]) -> Document {
    let iri = |text: &str| Iri::parse_owned(text.to_owned()).unwrap();
    let mut document = Document::read(&format!("{HEAD}/>")).await.unwrap();
    document.triples = texts
        .iter()
        .map(|text| {
            Triple::new(
                Subject::Iri(iri("http://e.org/s")),
                iri("http://e.org/p"),
                Term::Literal(Literal::string(text.as_str())),
            )
        })
        .collect();
    document
}

/// XML 1.0 has all of the list but the controls before the space.
#[tokio::test]
async fn in_text() {
    let mut refused = 0;
    for character in listed() {
        let texts = [
            format!("a{character}b"),
            format!("{character}"),
            format!("{character}{character}é😀{character}"),
        ];
        let document = with_texts(&texts).await;
        if character < ' ' && !matches!(character, '\t' | '\n' | '\r') {
            refused += 1;
            let error = document.form_1().await.unwrap_err();
            assert!(
                matches!(&error, Form1Error::Character { character: found, .. } if *found == character),
                "{error}"
            );
            continue;
        }
        let text = form_1(&document).await;
        let written = match character {
            '\t' | '\n' => character.to_string(),
            _ => number(character),
        };
        for expected in [
            format!(">a{written}b</e:p>"),
            format!(">{written}</e:p>"),
            format!(">{written}{written}é😀{written}</e:p>"),
        ] {
            assert!(text.contains(&expected), "{expected:?} in\n{text}");
        }
        assert!(matches!(character, '\t' | '\n') || !text.contains(character));
    }
    assert_eq!(refused, 29);
}

/// The IRIs in attributes, with a language, in a triple term, and in the
/// namespaces of elements.
#[tokio::test]
async fn in_iris() {
    let mut tried = 0;
    for character in listed() {
        if Iri::parse(format!("urn:{character}").as_str()).is_err() {
            continue;
        }
        tried += 1;
        let c = number(character);
        let source = format!(
            "{HEAD} xmlns:f='http://{c}.org/' rdf:version='1.2'>\
             <f:Kind rdf:about='http://e.org/{c}s'>\
             <e:p rdf:resource='http://e.org/a{c}b'/><f:q>x</f:q>\
             <e:p rdf:datatype='http://e.org/{c}'>x{c}</e:p><e:p xml:lang='en'>{c}y</e:p>\
             <e:p rdf:parseType='Triple'><rdf:Description rdf:about='urn:{c}'>\
             <e:p rdf:resource='urn:{c}{c}'/></rdf:Description></e:p>\
             </f:Kind></rdf:RDF>"
        );
        let text = form_1(&Document::read(&source).await.unwrap()).await;
        for expected in [
            format!("xmlns:f=\"http://{c}.org/\""),
            format!("<f:Kind rdf:about=\"http://e.org/{c}s\">"),
            format!("<e:p rdf:resource=\"http://e.org/a{c}b\"/>"),
            "<f:q>x</f:q>".to_owned(),
            format!("<e:p rdf:datatype=\"http://e.org/{c}\">x{c}</e:p>"),
            format!("<e:p xml:lang=\"en\">{c}y</e:p>"),
            format!("<rdf:Description rdf:about=\"urn:{c}\">"),
            format!("<e:p rdf:resource=\"urn:{c}{c}\"/>"),
        ] {
            assert!(text.contains(&expected), "{expected:?} in\n{text}");
        }
        assert!(!text.contains(character), "{text}");
    }
    assert_eq!(tried, 14);
}

/// The name of an element has no numbers. Of the list, only U+FEFF can be in
/// one. It stays, and the statements are the same.
#[tokio::test]
async fn in_names() {
    for character in listed() {
        let source = format!(
            "{HEAD}><e:K{character}><e:p{character}>x</e:p{character}></e:K{character}></rdf:RDF>"
        );
        let document = Document::read(&source).await;
        if character == '\u{FEFF}' {
            let text = form_1(&document.unwrap()).await;
            assert!(text.contains("<e:p\u{FEFF}>x</e:p\u{FEFF}>"), "{text}");
        } else if !matches!(character, '\t' | '\n' | '\r') {
            assert!(document.is_err(), "{character:?}");
        }
    }
}

/// Text needs these, although nobody sees some of them.
#[tokio::test]
async fn others_stay() {
    for character in [
        '\u{AD}',
        '\u{61C}',
        '\u{200C}',
        '\u{200D}',
        '\u{200E}',
        '\u{200F}',
        'é',
        '’',
        '中',
        '\u{FFFD}',
        '\u{10000}',
        '😀',
        '\u{E0001}',
        '\u{10FFFF}',
    ] {
        let document = with_texts(&[format!("a{character}"), format!("{character}\n")]).await;
        let text = form_1(&document).await;
        assert_eq!(text.matches(character).count(), 2, "{text}");
        assert!(!text.contains("&#"), "{text}");
    }
}

/// A number means nothing in a comment.
#[tokio::test]
async fn comments_stay() {
    let source = format!(
        "{HEAD}><!-- a\u{200B}b --><rdf:Description rdf:about='urn:s'><e:p>x</e:p>\
         </rdf:Description></rdf:RDF>"
    );
    let document = Document::read(&source).await.unwrap();
    let text = document.form_1().await.unwrap();
    assert!(text.contains("<!-- a\u{200B}b -->"), "{text}");
}
