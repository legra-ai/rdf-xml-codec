//! Lent triples are the triples that `next_triple` gives.

use std::num::NonZeroUsize;
use std::path::Path;

use iri_rfc3987::Iri;
use rdf_structural_model::{BlankNodeOrigin, Subject, Term, Triple};
use rdf_xml_codec::{Config, Error, RdfXmlReader, Syntax};

fn iri(text: &str) -> Iri<String> {
    Iri::parse_owned(text.to_owned()).unwrap()
}

fn config(syntax: Syntax) -> Config {
    Config::new(
        iri("urn:scope"),
        iri("https://example.org/a/"),
        NonZeroUsize::new(1 << 20).unwrap(),
    )
    .with_syntax(syntax)
}

fn borrowed(triple: &Triple) -> Triple<&str> {
    let subject = match triple.subject() {
        Subject::Iri(iri) => Subject::Iri(iri.borrow()),
        Subject::BlankNode(blank) => Subject::BlankNode(blank.as_ref()),
        Subject::Extension(never) => match *never {},
    };
    let object = match triple.object() {
        Term::Iri(iri) => Term::Iri(iri.borrow()),
        Term::BlankNode(blank) => Term::BlankNode(blank.as_ref()),
        Term::Literal(literal) => Term::Literal(literal.as_ref()),
        Term::Triple(triple) => Term::Triple(Box::new(borrowed(triple))),
        Term::Extension(never) => match *never {},
    };
    Triple::new(subject, triple.predicate().borrow(), object)
}

/// How a read ended: its error and where that was.
type End = Option<(String, String)>;

async fn owned(document: &[u8], config: &Config) -> (Vec<Triple>, End) {
    let mut reader = RdfXmlReader::new(document, config.clone());
    let mut triples = Vec::new();
    loop {
        match reader.next_triple().await {
            Ok(Some(triple)) => triples.push(triple),
            Ok(None) => return (triples, None),
            Err(error) => return (triples, end(&error, &reader)),
        }
    }
}

fn end(error: &Error, reader: &RdfXmlReader<&[u8]>) -> End {
    Some((error.to_string(), format!("{:?}", reader.error_position())))
}

/// Read again, lending the triples at which `lends` says so.
async fn check(name: &str, document: &[u8], config: &Config, lends: fn(usize) -> bool) {
    let (expected, expected_end) = owned(document, config).await;
    let mut reader = RdfXmlReader::new(document, config.clone());
    for (index, triple) in expected.iter().enumerate() {
        if lends(index) {
            let lent = reader.lend_triple().await.unwrap().expect(name);
            assert_eq!(lent.triple(), borrowed(triple), "{name}: {index}");
            // Reading the handle takes nothing.
            assert_eq!(lent.triple(), borrowed(triple), "{name}: {index}");
        } else {
            let taken = reader.next_triple().await.unwrap();
            assert_eq!(taken.as_ref(), Some(triple), "{name}: {index}");
        }
    }
    let last = match reader.lend_triple().await {
        Ok(lent) => {
            assert!(lent.is_none(), "{name}");
            None
        }
        Err(error) => Some(error),
    };
    let last = last.and_then(|error| end(&error, &reader));
    assert_eq!(last, expected_end, "{name}");
}

async fn check_all(name: &str, document: &[u8]) {
    for syntax in [Syntax::Rdf11, Syntax::Rdf12] {
        let config = config(syntax);
        for lends in [|_| true, |index| index % 2 == 0, |index| index % 3 == 1] {
            check(name, document, &config, lends).await;
        }
    }
}

fn documents(directory: &Path, found: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            documents(&path, found);
        } else if path.extension().is_some_and(|extension| extension == "rdf") {
            found.push(path);
        }
    }
}

#[tokio::test]
async fn the_w3c_documents_lend_what_they_give() {
    let mut paths = Vec::new();
    documents(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/w3c"),
        &mut paths,
    );
    assert!(paths.len() > 150, "{}", paths.len());
    for path in paths {
        let document = std::fs::read(&path).unwrap();
        check_all(&path.display().to_string(), &document).await;
    }
}

#[tokio::test]
async fn every_shape_of_a_property_is_lent() {
    let document =
        br#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:e="urn:e:"
        xmlns:its="http://www.w3.org/2005/11/its" its:version="2.0" rdf:version="1.2" xml:lang="en">
      <e:T rdf:about="s" e:a="1" e:b="2">
        <e:p>text &amp; more</e:p>
        <e:p xml:lang="">plain</e:p>
        <e:p its:dir="rtl">directed</e:p>
        <e:p rdf:datatype="urn:d">typed</e:p>
        <e:p rdf:resource="o"/>
        <e:p rdf:nodeID="b"/>
        <e:p rdf:ID="r">reified</e:p>
        <e:p e:q="v"/>
        <e:p><e:U><e:p>inner</e:p></e:U></e:p>
        <e:p rdf:parseType="Resource"><e:p>x</e:p></e:p>
        <e:p rdf:parseType="Collection"><e:U/><e:U rdf:about="i"/></e:p>
        <e:p rdf:parseType="Literal"><b>x</b></e:p>
        <e:p rdf:parseType="Triple"><rdf:Description><e:p>t</e:p></rdf:Description></e:p>
        <rdf:li>first</rdf:li>
      </e:T>
    </rdf:RDF>"#;
    let (triples, end) = owned(document, &config(Syntax::Rdf12)).await;
    assert_eq!(end, None);
    assert!(triples.len() > 25, "{}", triples.len());
    check_all("shapes", document).await;
}

#[tokio::test]
async fn errors_come_at_the_same_place() {
    for property in [
        r#"<e:p rdf:datatype="http://www.w3.org/1999/02/22-rdf-syntax-ns#langString">x</e:p>"#,
        r#"<e:p rdf:datatype="http://www.w3.org/1999/02/22-rdf-syntax-ns#dirLangString">x</e:p>"#,
        r#"<e:p rdf:resource="o">x</e:p>"#,
        r#"<e:p>x"#,
    ] {
        let document = format!(
            r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:e="urn:e:">
            <e:T rdf:about="s"><e:p>before</e:p>{property}<e:p>after</e:p></e:T></rdf:RDF>"#
        );
        let (triples, end) = owned(document.as_bytes(), &config(Syntax::Rdf12)).await;
        assert_eq!(triples.len(), 2, "{property}");
        assert!(end.is_some(), "{property}");
        check_all(property, document.as_bytes()).await;
    }
}

#[tokio::test]
async fn a_lent_triple_knows_the_origin_of_its_nodes() {
    let document =
        br#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:e="urn:e:">
      <rdf:Description><e:p rdf:nodeID="b"/></rdf:Description></rdf:RDF>"#;
    let mut reader = RdfXmlReader::new(document.as_slice(), config(Syntax::Rdf11));
    let lent = reader.lend_triple().await.unwrap().unwrap();
    let triple = lent.triple();
    let (Subject::BlankNode(subject), Term::BlankNode(object)) =
        (triple.subject(), triple.object())
    else {
        panic!("blank nodes");
    };
    assert_eq!(lent.blank_node_origin(subject), BlankNodeOrigin::Anonymous);
    assert_eq!(lent.blank_node_origin(object), BlankNodeOrigin::Labelled);
    assert_eq!(object.label(), "b");
}
