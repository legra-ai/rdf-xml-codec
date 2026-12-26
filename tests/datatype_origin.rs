//! Whether a document gave a literal's datatype.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use rdf_structural_model::Term;
use rdf_xml_codec::{Config, DatatypeOrigin, Error, RdfXmlReader, Syntax};

const WRITTEN: Option<DatatypeOrigin> = Some(DatatypeOrigin::Written);
const IMPLIED: Option<DatatypeOrigin> = Some(DatatypeOrigin::Implied);
const STRING: &str = r#"rdf:datatype="http://www.w3.org/2001/XMLSchema#string""#;

fn config() -> Config {
    let iri = |text: &str| Iri::parse_owned(text.to_owned()).unwrap();
    Config::new(
        iri("urn:scope"),
        iri("https://example.org/a/"),
        NonZeroUsize::new(1 << 20).unwrap(),
    )
    .with_syntax(Syntax::Rdf12)
    .with_max_depth(NonZeroUsize::new(4096).unwrap())
}

fn document(body: &str) -> String {
    format!(
        r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" rdf:version="1.2"
            xmlns:e="urn:e:">{body}</rdf:RDF>"#
    )
}

/// The answer for the innermost object of each triple, by its text, on which
/// both pulls agree.
async fn origins(body: &str) -> Vec<(String, Option<DatatypeOrigin>)> {
    let text = document(body);
    let mut owning = RdfXmlReader::new(text.as_bytes(), config());
    let mut owned = Vec::new();
    assert_eq!(owning.datatype_origin(), None);
    while let Some(triple) = owning.next_triple().await.unwrap() {
        let mut object = triple.object();
        while let Term::Triple(triple) = object {
            object = triple.object();
        }
        let origin = owning.datatype_origin();
        assert_eq!(origin.is_some(), matches!(object, Term::Literal(_)));
        owned.push((
            match object {
                Term::Literal(literal) => literal.lexical().to_owned(),
                _ => String::new(),
            },
            origin,
        ));
    }
    assert_eq!(owning.datatype_origin(), None);

    let mut lending = RdfXmlReader::new(text.as_bytes(), config());
    let mut lent = Vec::new();
    while let Some(triple) = lending.lend_triple().await.unwrap() {
        let origin = triple.datatype_origin();
        assert_eq!(lending.datatype_origin(), origin);
        lent.push(origin);
    }
    assert_eq!(lending.datatype_origin(), None);
    assert!(owned.iter().map(|(_, origin)| *origin).eq(lent));
    owned
}

fn expected(triples: &[(&str, Option<DatatypeOrigin>)]) -> Vec<(String, Option<DatatypeOrigin>)> {
    triples
        .iter()
        .map(|(text, origin)| ((*text).to_owned(), *origin))
        .collect()
}

#[tokio::test]
async fn an_attribute_writes_the_datatype() {
    let body = format!(
        r#"<e:C rdf:about="urn:s" e:attribute="a">
            <e:p>b</e:p><e:p {STRING}>b</e:p><e:p xml:lang="en">c</e:p>
            <e:p rdf:datatype="urn:d">d</e:p><e:p rdf:parseType="Literal">f</e:p>
            <e:p rdf:resource="urn:o"/><e:p e:q="g"/>
        </e:C>"#
    );
    assert_eq!(
        origins(&body).await,
        expected(&[
            ("", None),
            ("a", IMPLIED),
            ("b", IMPLIED),
            ("b", WRITTEN),
            ("c", IMPLIED),
            ("d", WRITTEN),
            ("f", IMPLIED),
            ("", None),
            ("g", IMPLIED),
            ("", None),
        ])
    );
}

#[tokio::test]
async fn reification_annotation_and_triple_terms_keep_the_answer() {
    for (attribute, origin) in [("", IMPLIED), (STRING, WRITTEN)] {
        let reified = format!(
            r#"<rdf:Description rdf:about="urn:s"><e:p rdf:ID="i" {attribute}>a</e:p></rdf:Description>"#
        );
        let mut found = origins(&reified).await;
        found.retain(|(_, origin)| origin.is_some());
        // The statement and the object of its reification.
        assert_eq!(found, expected(&[("a", origin), ("a", origin)]));

        let annotated = format!(
            r#"<rdf:Description rdf:about="urn:s"><e:p rdf:annotation="urn:r" {attribute}>a</e:p></rdf:Description>"#
        );
        assert_eq!(
            origins(&annotated).await,
            expected(&[("a", origin), ("a", origin)])
        );

        let nested = format!(
            r#"<rdf:Description rdf:about="urn:s"><e:p rdf:parseType="Triple">
                <rdf:Description rdf:about="urn:a"><e:q rdf:parseType="Triple">
                    <rdf:Description rdf:about="urn:b"><e:q {attribute}>a</e:q></rdf:Description>
                </e:q></rdf:Description>
            </e:p></rdf:Description>"#
        );
        assert_eq!(origins(&nested).await, expected(&[("a", origin)]));
    }
}

/// `levels` triple terms inside one another.
fn nested(levels: usize) -> String {
    document(&format!(
        "{}<rdf:Description rdf:about=\"urn:s\"><e:p>o</e:p></rdf:Description>{}",
        r#"<rdf:Description rdf:about="urn:s"><e:p rdf:parseType="Triple">"#.repeat(levels),
        "</e:p></rdf:Description>".repeat(levels),
    ))
}

#[test]
fn the_deepest_triple_terms_fit_a_small_stack() {
    let read = |levels: usize| {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async {
            let text = nested(levels);
            let mut reader = RdfXmlReader::new(text.as_bytes(), config());
            let triple = reader.next_triple().await?.expect("one triple");
            assert_eq!(triple.clone(), triple);
            let mut reader = RdfXmlReader::new(text.as_bytes(), config());
            let lent = reader.lend_triple().await?.expect("one triple");
            assert!(matches!(lent.triple().object(), Term::Triple(_)));
            Ok::<_, Error>(())
        })
    };
    std::thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(move || {
            read(128).unwrap();
            assert!(matches!(
                read(129),
                Err(Error::TripleTermLimit { limit: 128 })
            ));
        })
        .unwrap()
        .join()
        .unwrap();
}

#[tokio::test]
async fn a_caller_can_allow_fewer_triple_terms() {
    let read = async |levels: usize, limit: usize| {
        let config = config().with_triple_nesting_limit(limit);
        let text = nested(levels);
        let mut reader = RdfXmlReader::new(text.as_bytes(), config);
        reader.next_triple().await
    };
    assert!(read(2, 2).await.unwrap().is_some());
    assert!(matches!(
        read(3, 2).await,
        Err(Error::TripleTermLimit { limit: 2 })
    ));
    assert!(matches!(
        read(1, 0).await,
        Err(Error::TripleTermLimit { limit: 0 })
    ));
    assert!(matches!(
        read(129, usize::MAX).await,
        Err(Error::TripleTermLimit { limit: 128 })
    ));
}
