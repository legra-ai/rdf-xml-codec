//! What a DOCTYPE may hold, as XML 1.0 says, without fetching anything.

mod common;

use std::io;
use std::num::NonZeroUsize;
use std::pin::Pin;
use std::task::{Context, Poll};

use common::read_all;
use iri_rfc3987::Iri;
use rdf_structural_model::{Subject, Term, Triple};
use rdf_xml_codec::{Config, Error};
use tokio::io::{AsyncRead, ReadBuf};

const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";

fn config() -> Config {
    let iri = |text: &str| Iri::parse_owned(text.to_owned()).unwrap();
    Config::new(
        iri("urn:scope"),
        iri("https://example.org/doc"),
        NonZeroUsize::new(1 << 20).unwrap(),
    )
}

async fn read(document: &str) -> Result<Vec<Triple>, Error> {
    read_all(document.as_bytes(), &config()).await
}

/// The document of one property, whose text is `content`.
fn document(doctype: &str, content: &str) -> String {
    format!(
        "{doctype}<rdf:RDF xmlns:rdf=\"{RDF}\" xmlns:e=\"urn:e:\">\
         <rdf:Description rdf:about=\"urn:s\"><e:p>{content}</e:p></rdf:Description></rdf:RDF>"
    )
}

/// The text of the only literal, with `subset` in the DOCTYPE.
async fn text(subset: &str, content: &str) -> Result<String, Error> {
    let triples = read(&document(
        &format!("<!DOCTYPE rdf:RDF [{subset}]>"),
        content,
    ))
    .await?;
    let [triple] = &triples[..] else {
        panic!("{triples:?}");
    };
    Ok(lexical(triple).to_owned())
}

fn lexical(triple: &Triple) -> &str {
    let Term::Literal(literal) = triple.object() else {
        panic!("a literal");
    };
    literal.lexical()
}

#[tokio::test]
async fn comments_instructions_and_other_declarations_are_passed() {
    let subset = "\n<!-- ]> <!ENTITY a 'no'> \" ' --><!---->\n<?p ]> \" ?><?q?>\
        <!ELEMENT rdf:RDF (rdf:Description | e:x)*><!ELEMENT e:x EMPTY>\
        <!NOTATION n SYSTEM \"]>\"><!NOTATION m PUBLIC '-//X//EN'>\
        <!NOTATION o PUBLIC '-//X//EN' 'urn:x' >\
        <!ATTLIST e:x a CDATA #IMPLIED b CDATA #REQUIRED>\
        <!ENTITY a 'yes' >\n";
    assert_eq!(text(subset, "&a;").await.unwrap(), "yes");
}

#[tokio::test]
async fn text_that_is_no_declaration_is_refused() {
    for subset in [
        "x",
        "<!-- a -- b -->",
        "<?xml version='1.0'?>",
        "<!OTHER a>",
        "<!ELEMENT a (%b;)>",
        "<!ENTITY a>",
        "<!ENTITY a 'x' y>",
        "<!ENTITY a'x'>",
        "<!ENTITY a PUBLIC 'x'>",
        "<!ATTLIST a b OTHER #IMPLIED>",
        "<!ATTLIST a b CDATA>",
        "<!ATTLIST a b CDATA '<'>",
        "<!ATTLIST a b CDATA '&later;'><!ENTITY later 'x'>",
        "% a;",
    ] {
        let result = text(subset, "x").await;
        assert!(
            matches!(result, Err(Error::Syntax(_) | Error::Xml(_))),
            "{subset}: {result:?}"
        );
    }
}

#[tokio::test]
async fn the_first_declaration_of_an_entity_counts() {
    let subset = "<!ENTITY a 'first'><!ENTITY a '<b/>'><!ENTITY a SYSTEM 'urn:x'>";
    assert_eq!(text(subset, "&a;").await.unwrap(), "first");
}

#[tokio::test]
async fn predefined_entities_can_be_declared_as_what_they_are() {
    let subset = "<!ENTITY lt '&#38;#60;'><!ENTITY gt '&#62;'><!ENTITY amp '&#x26;#x26;'>\
        <!ENTITY apos \"'\"><!ENTITY quot '&#38;#34;'>";
    assert_eq!(
        text(subset, "&lt;&gt;&amp;&apos;&quot;").await.unwrap(),
        "<>&'\""
    );
    for subset in [
        "<!ENTITY lt '&#60;'>",
        "<!ENTITY amp '&#38;'>",
        "<!ENTITY gt 'x'>",
        "<!ENTITY lt SYSTEM 'urn:x'>",
    ] {
        assert!(text(subset, "x").await.is_err(), "{subset}");
    }
}

#[tokio::test]
async fn an_entity_with_markup_is_refused_where_it_is_used() {
    let subset = "<!ENTITY a '<b/>'><!ENTITY b '&#60;b/>'><!ENTITY c 'x &a;'>\
        <!ENTITY d 'x &#38; y'><!ENTITY e '<!-- x -->'><!ENTITY ok '&#38;#60;b/&gt;'>";
    assert_eq!(text(subset, "&ok;").await.unwrap(), "<b/>");
    for name in ["a", "b", "c", "d", "e"] {
        let result = text(subset, &format!("&{name};")).await;
        assert!(
            matches!(result, Err(Error::Unsupported(_))),
            "{name}: {result:?}"
        );
    }
}

/// XML 1.0 sections 3.3.3 and 4.5: a reference to a reference gives the
/// character, all other white space becomes a space.
#[tokio::test]
async fn white_space_of_an_entity_in_an_attribute() {
    let source = format!(
        "<!DOCTYPE rdf:RDF [<!ENTITY a \"1\n2&#10;3&#38;#10;4\"><!ENTITY b '&a;'>]>\
         <rdf:RDF xmlns:rdf=\"{RDF}\" xmlns:e=\"urn:e:\">\
         <rdf:Description rdf:about=\"urn:s\" e:p=\"&b;\"><e:q>&b;</e:q></rdf:Description></rdf:RDF>"
    );
    let triples = read(&source).await.unwrap();
    assert_eq!(lexical(&triples[0]), "1 2 3\n4");
    assert_eq!(lexical(&triples[1]), "1\n2\n3\n4");
}

#[tokio::test]
async fn an_external_dtd_is_passed_and_never_fetched() {
    for id in [
        "SYSTEM \"file:///etc/passwd\"",
        "PUBLIC '-//DUBLIN CORE//DCMES DTD 2002/07/31//EN' 'http://dublincore.org/dcmes-xml-dtd.dtd'",
        "SYSTEM 'a[]>b' [<!ENTITY a 'x'>]",
        "SYSTEM 'x' []",
    ] {
        let doctype = format!("<!DOCTYPE rdf:RDF {id} >");
        let triples = read(&document(&doctype, "x")).await.unwrap();
        assert_eq!(lexical(&triples[0]), "x");
        for unknown in [
            document(&doctype, "&other;"),
            document(&doctype, "x").replace("urn:s", "urn:&other;"),
        ] {
            let error = read(&unknown).await.unwrap_err();
            assert!(matches!(error, Error::ExternalSubset), "{error:?}");
            assert!(error.to_string().contains("not read"), "{error}");
        }
    }
    for id in ["SYSTEM", "SYSTEM x", "PUBLIC 'x'", "OTHER 'x'", "[] x"] {
        let doctype = format!("<!DOCTYPE rdf:RDF {id}>");
        assert!(read(&document(&doctype, "x")).await.is_err(), "{id}");
    }
}

#[tokio::test]
async fn an_external_entity_is_refused_where_it_is_used() {
    let subset = "<!ENTITY a SYSTEM 'file:///etc/passwd'><!ENTITY b PUBLIC '-//X//EN' 'urn:x'>\
        <!ENTITY c SYSTEM 'x.png' NDATA png><!ENTITY d '&a;'>";
    assert_eq!(text(subset, "x").await.unwrap(), "x");
    for (used, external) in [("a", "a"), ("b", "b"), ("c", "c"), ("d", "a")] {
        match text(subset, &format!("&{used};")).await {
            Err(Error::ExternalEntity { name }) => assert_eq!(name, external),
            other => panic!("{used}: {other:?}"),
        }
    }
}

/// XML 1.0 section 5.1.
#[tokio::test]
async fn declarations_after_a_parameter_entity_do_not_count() {
    let subset = "<!ENTITY % p SYSTEM 'urn:x'><!ENTITY % q '<!ENTITY b \"x\">'>\
        <!ENTITY a '1'>%p;<!ENTITY b '2'><!ATTLIST e:p a CDATA #IMPLIED>";
    assert_eq!(text(subset, "&a;").await.unwrap(), "1");
    assert!(matches!(
        text(subset, "&b;").await,
        Err(Error::ExternalSubset)
    ));
    let standalone = document(&format!("<!DOCTYPE rdf:RDF [{subset}]>"), "&b;");
    let standalone = format!("<?xml version='1.0' standalone='yes'?>{standalone}");
    assert_eq!(lexical(&read(&standalone).await.unwrap()[0]), "2");
    for definition in ["xml:lang CDATA 'en'", "a ID #IMPLIED"] {
        let subset = format!("<!ENTITY % p 'x'>%p;<!ATTLIST e:p {definition}>");
        assert!(matches!(
            text(&subset, "x").await,
            Err(Error::Unsupported(_))
        ));
    }
}

#[tokio::test]
async fn attribute_defaults_are_applied() {
    let source = "<!DOCTYPE rdf:RDF [<!ENTITY n 'http://n.example/'>\
        <!ATTLIST rdf:RDF xmlns:rdf CDATA #FIXED 'http://www.w3.org/1999/02/22-rdf-syntax-ns#' \
         xmlns:e CDATA 'urn:e:' xml:base CDATA '&n;base/'>\
        <!ATTLIST rdf:Description e:kind (a|b) ' a ' e:note CDATA \"1 &amp;&#10;'2'\">\
        <!ATTLIST rdf:Description e:kind CDATA 'second'><!ATTLIST e:lit rdf:parseType CDATA 'Literal'>\
        <!ATTLIST b c NMTOKENS '  x   y '>]>\
        <rdf:RDF><rdf:Description rdf:about=\"x\"/>\
        <rdf:Description rdf:about='urn:y' e:note='own \"'><e:lit><b/></e:lit></rdf:Description></rdf:RDF>";
    let triples = read(source).await.unwrap();
    let found: Vec<_> = triples
        .iter()
        .map(|triple| {
            let Subject::Iri(subject) = triple.subject() else {
                panic!("an IRI");
            };
            (
                subject.as_str(),
                triple.predicate().as_str(),
                lexical(triple),
            )
        })
        .collect();
    assert_eq!(
        found,
        [
            ("http://n.example/base/x", "urn:e:kind", "a"),
            ("http://n.example/base/x", "urn:e:note", "1 &\n'2'"),
            ("urn:y", "urn:e:kind", "a"),
            ("urn:y", "urn:e:note", "own \""),
            (
                "urn:y",
                "urn:e:lit",
                "<b c=\"x y\" xmlns:e=\"urn:e:\" \
                 xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"></b>"
            ),
        ]
    );
}

/// Spaces do not count in an attribute whose type is not `CDATA`, but a
/// character reference to another white space does.
#[tokio::test]
async fn attribute_types_normalize_values() {
    let source = format!(
        "<!DOCTYPE rdf:RDF [<!ENTITY s '  x '><!ATTLIST rdf:Description rdf:about ID #REQUIRED \
         e:p NMTOKENS #IMPLIED>]><rdf:RDF xmlns:rdf=\"{RDF}\" xmlns:e=\"urn:e:\">\
         <rdf:Description rdf:about='  urn:s ' e:p=' a\n\n b&s;&#9;&amp;&quot; ' e:q=' a '/></rdf:RDF>"
    );
    let triples = read(&source).await.unwrap();
    let Subject::Iri(subject) = triples[0].subject() else {
        panic!("an IRI");
    };
    assert_eq!(subject.as_str(), "urn:s");
    assert_eq!(lexical(&triples[0]), "a b x \t&\"");
    assert_eq!(lexical(&triples[1]), " a ");
}

/// A small DOCTYPE must not make a large document: a default counts for the
/// event, and as what entities add to the document.
#[tokio::test]
async fn defaults_count_for_the_limits() {
    let long = "x".repeat(50_000);
    let limits = |event: usize| {
        config().with_state_limits(
            NonZeroUsize::new(event).unwrap(),
            NonZeroUsize::new(1 << 20).unwrap(),
        )
    };
    let with = |subset: &str, content: &str| {
        document(&format!("<!DOCTYPE rdf:RDF [{subset}]>"), "x").replace("<e:p>x</e:p>", content)
    };
    // Each element is a few bytes and gets 50,000.
    let list = format!("<!ATTLIST e:q e:a CDATA '{long}'>");
    for count in [100, 100_000] {
        let source = with(&list, &"<e:q/>".repeat(count));
        let mut reader = rdf_xml_codec::RdfXmlReader::new(source.as_bytes(), limits(1 << 17));
        let mut triples = 0;
        let end = loop {
            match reader.lend_triple().await {
                Ok(Some(_)) => triples += 1,
                Ok(None) => break None,
                Err(error) => break Some(error),
            }
        };
        if count == 100 {
            assert!(end.is_none(), "{end:?}");
            assert_eq!(triples, 200);
        } else {
            assert!(
                matches!(end, Some(Error::EntityExpansionLimit { .. })),
                "{end:?}"
            );
            assert!(triples < 1000, "{triples}");
        }
    }
    let source = with(
        &format!("<!ATTLIST e:q e:a CDATA '{long}' e:b CDATA '{long}'>"),
        "<e:q/>",
    );
    assert!(read_all(source.as_bytes(), &limits(1 << 17)).await.is_ok());
    let source = with(
        &format!("<!ENTITY l '{long}'><!ATTLIST e:q e:a CDATA '&l;&l;' e:b CDATA '&l;'>"),
        "<e:q/>",
    );
    assert!(matches!(
        read_all(source.as_bytes(), &limits(1 << 17)).await,
        Err(Error::EventLimit { .. })
    ));
    // The defaults themselves are limited, used or not.
    let many: String = (0..30)
        .map(|n| format!("<!ATTLIST b a{n} CDATA '&l;'>"))
        .collect();
    let source = with(&format!("<!ENTITY l '{long}'>{many}"), "");
    assert!(matches!(
        read_all(source.as_bytes(), &limits(1 << 17)).await,
        Err(Error::EntityExpansionLimit { limit: 1_048_576 })
    ));
}

/// Input that arrives `size` bytes at a time.
struct Pieces<'a> {
    rest: &'a [u8],
    size: usize,
}

impl AsyncRead for Pieces<'_> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let len = self.size.min(self.rest.len()).min(buffer.remaining());
        let (piece, rest) = self.rest.split_at(len);
        buffer.put_slice(piece);
        self.rest = rest;
        Poll::Ready(Ok(()))
    }
}

/// The scan of a DOCTYPE goes on where it stopped, wherever that is.
#[tokio::test]
async fn a_doctype_arrives_in_pieces() {
    let source = document(
        "<!DOCTYPE rdf:RDF SYSTEM \"[>\" [<!-- ]>-> --><?p ]>? ?><!ENTITY a ']>'>\
         <!ATTLIST e:p e:a (x|y) #IMPLIED><!NOTATION n SYSTEM '>'>] >",
        "&a;",
    );
    let expected = read(&source).await.unwrap();
    assert_eq!(lexical(&expected[0]), "]>");
    for size in 1..12 {
        let pieces = Pieces {
            rest: source.as_bytes(),
            size,
        };
        assert_eq!(read_all(pieces, &config()).await.unwrap(), expected);
    }
}

/// The headers of Dublin Core, RSS 1.0 and Protégé documents.
#[tokio::test]
async fn headers_of_well_known_documents_are_read() {
    for header in [
        "<!DOCTYPE rdf:RDF PUBLIC \"-//DUBLIN CORE//DCMES DTD 2002/07/31//EN\"\n    \
         \"http://dublincore.org/documents/2002/07/31/dcmes-xml/dcmes-xml-dtd.dtd\">",
        "<!DOCTYPE rdf:RDF SYSTEM \"http://purl.org/dc/schemas/dcmes-xml-20000714.dtd\">",
        "<!DOCTYPE rdf:RDF [\n<!ENTITY % HTMLlat1 PUBLIC\n \"-//W3C//ENTITIES Latin 1 for XHTML//EN\"\n \
         \"http://www.w3.org/TR/xhtml1/DTD/xhtml-lat1.ent\">\n%HTMLlat1;\n]>",
        "<!DOCTYPE rdf:RDF [\n    <!ENTITY owl \"http://www.w3.org/2002/07/owl#\" >\n    \
         <!ENTITY rdfs \"http://www.w3.org/2000/01/rdf-schema#\" >\n]>",
    ] {
        let source = format!("<?xml version=\"1.0\"?>\n{}", document(header, "x"));
        assert_eq!(lexical(&read(&source).await.unwrap()[0]), "x", "{header}");
    }
}
