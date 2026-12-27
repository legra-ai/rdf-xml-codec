//! The text of an XML literal is that of canonical XML. The expected texts are
//! those of libxml2.

mod common;

use std::num::NonZeroUsize;

use common::read_all;
use iri_rfc3987::Iri;
use rdf_structural_model::{Literal, Subject, Term, Triple};
use rdf_xml_codec::{Config, Error, Writer, XmlLiteralMode};

const MODES: [XmlLiteralMode; 2] = [
    XmlLiteralMode::PreserveNamespaces,
    XmlLiteralMode::ExclusiveCanonical,
];

fn size(bytes: usize) -> NonZeroUsize {
    NonZeroUsize::new(bytes).unwrap()
}

fn iri(text: &str) -> Iri<String> {
    Iri::parse_owned(text.to_owned()).unwrap()
}

/// The literal that `content` gives, in a document without prefixes that an
/// element of it could inherit.
async fn literal(content: &str, mode: XmlLiteralMode, limit: usize) -> Result<String, Error> {
    let document = format!(
        "<!DOCTYPE Description [<!ENTITY n \"N&#233;\"><!ENTITY s \"a &amp; b\">\
         <!ENTITY r \"&#13;&#10;&#9;\"><!ENTITY big \"{}\">]>\
         <Description xmlns=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" \
         xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" rdf:about=\"urn:s\">\
         <value rdf:parseType=\"Literal\">{content}</value></Description>",
        "x".repeat(1000),
    );
    let config = Config::without_base(iri("urn:scope"), size(1 << 16))
        .with_state_limits(size(1 << 16), size(limit))
        .with_xml_literals(mode);
    let triples = read_all(document.as_bytes(), &config).await?;
    let [triple] = triples.as_slice() else {
        panic!("one triple");
    };
    let Term::Literal(literal) = triple.object() else {
        panic!("a literal");
    };
    Ok(literal.lexical().to_owned())
}

#[tokio::test]
async fn characters_outside_tags_are_those_of_canonical_xml() {
    for (content, expected) in [
        ("&#x41;&#233;", "Aé"),
        ("&#x1F600;&#133;&#x2028;", "\u{1f600}\u{85}\u{2028}"),
        ("&#60;&#62;&#38;", "&lt;&gt;&amp;"),
        ("&lt;&gt;&amp;&quot;&apos;", "&lt;&gt;&amp;\"'"),
        (">\"'", "&gt;\"'"),
        // A carriage return of the source ends a line, one from a reference stays.
        ("a\r\nb\rc", "a\nb\nc"),
        ("a&#13;b", "a&#xD;b"),
        ("a&#13;\nb", "a&#xD;\nb"),
        ("&#9;&#10;", "\t\n"),
        ("<![CDATA[<a>&amp;\"\r\n]]>", "&lt;a&gt;&amp;amp;\"\n"),
        ("a<![CDATA[]]>b", "ab"),
        ("&n;", "Né"),
        ("&s;", "a &amp; b"),
        ("&r;", "&#xD;\n\t"),
        ("<!-- c &amp; &#x41;\r\n -->", "<!-- c &amp; &#x41;\n -->"),
        ("<?pi \r\n data &amp; ?>", "<?pi data &amp; ?>"),
        ("<?pi?><?pi ?>", "<?pi?><?pi?>"),
        ("&#x41;<!--x-->&#x42;", "A<!--x-->B"),
    ] {
        for mode in MODES {
            let text = literal(content, mode, 1 << 16).await.unwrap();
            assert_eq!(text, expected, "{content:?} {mode:?}");
        }
    }
}

#[tokio::test]
async fn attribute_values_are_those_of_canonical_xml() {
    for (source, expected) in [
        ("\"&#x41;&#233;\"", "Aé"),
        ("\"&lt;&gt;&amp;&quot;&apos;\"", "&lt;>&amp;&quot;'"),
        ("'\">'", "&quot;>"),
        ("\"x&#9;y&#10;z&#13;w\"", "x&#x9;y&#xA;z&#xD;w"),
        ("\"x\ty\nz\r\nw\"", "x y z w"),
        ("\"&n;\"", "Né"),
        ("\"&s;\"", "a &amp; b"),
        ("\"&r;\r\n&#10;\"", "    &#xA;"),
    ] {
        for mode in MODES {
            let content = format!("<b  xmlns=''  a = {source}  />");
            let text = literal(&content, mode, 1 << 16).await.unwrap();
            // Which declarations stay depends on the mode.
            assert!(text.contains(&format!(" a=\"{expected}\"")), "{text}");
            assert!(text.ends_with("></b>"), "{text}");
        }
    }
}

#[tokio::test]
async fn a_namespace_name_is_that_of_its_references() {
    let content = "<u:b xmlns:u='urn:&#x41;:&amp;'/>";
    let preserved = literal(content, MODES[0], 1 << 16).await.unwrap();
    assert!(preserved.starts_with("<u:b xmlns:u=\"urn:A:&amp;\""));
    let canonical = literal(content, MODES[1], 1 << 16).await.unwrap();
    assert_eq!(canonical, "<u:b xmlns:u=\"urn:A:&amp;\"></u:b>");
}

#[tokio::test]
async fn references_stay_within_the_limits() {
    for mode in MODES {
        for content in ["&big;", "<b a='&big;'/>"] {
            let failure = literal(content, mode, 999).await;
            assert!(matches!(failure, Err(Error::LiteralLimit { limit: 999 })));
        }
        for refused in [
            "&other;",
            "&#0;",
            "&#xFFFE;",
            "&#x110000;",
            "<b a='&other;'/>",
        ] {
            assert!(literal(refused, mode, 1 << 16).await.is_err(), "{refused}");
        }
    }
}

#[tokio::test]
async fn the_writer_keeps_the_text_of_a_literal() {
    let source = "&#x41;&#13;<b a='&#9;&#10;&quot;'>&lt;<![CDATA[&]]></b><!--c--><?p d?>";
    for mode in MODES {
        let lexical = literal(source, mode, 1 << 16).await.unwrap();
        let datatype = iri("http://www.w3.org/1999/02/22-rdf-syntax-ns#XMLLiteral");
        let triple = Triple::new(
            Subject::Iri(iri("urn:s")),
            iri("urn:p:p"),
            Term::Literal(Literal::typed(lexical, datatype).unwrap()),
        );
        let mut writer = Writer::new(Vec::new(), size(1 << 16));
        writer.write(&triple).await.unwrap();
        let document = writer.finish().await.unwrap();
        let config = Config::without_base(iri("urn:scope"), size(1 << 16)).with_xml_literals(mode);
        let read = read_all(document.as_slice(), &config).await.unwrap();
        assert_eq!(read, [triple]);
    }
}

#[tokio::test]
async fn two_attributes_must_not_expand_to_the_same_name() {
    let declared = "xmlns:a='http://a.org/' xmlns:b='http://a.org/' xmlns:c='http://c.org/'";
    for mode in MODES {
        for refused in ["a:x='1' b:x='2'", "a:x='1' y='2' b:x='3'", "x='1' x='2'"] {
            let content = format!("<e {declared} {refused}/>");
            let failure = literal(&content, mode, 1 << 16).await;
            assert!(matches!(failure, Err(Error::Syntax(_))), "{refused}");
        }
        for accepted in ["a:x='1' x='2'", "a:x='1' b:y='2'", "a:x='1' c:x='2'"] {
            let content = format!("<e {declared} {accepted}/>");
            assert!(literal(&content, mode, 1 << 16).await.is_ok(), "{accepted}");
        }
    }
}

#[tokio::test]
async fn a_name_in_a_literal_must_expand_to_an_iri() {
    for mode in MODES {
        for refused in [
            "<n:b xmlns:n='http://[::1]'/>",
            "<b xmlns='http://h:80'/>",
            "<b xmlns:n='http://h:80' n:a=''/>",
            "<n:b/>",
            "<b n:a=''/>",
        ] {
            assert!(literal(refused, mode, 1 << 16).await.is_err(), "{refused}");
        }
        for accepted in ["<n:b xmlns:n='http://[::1]/'/>", "<b xmlns='http://h'/>"] {
            assert!(literal(accepted, mode, 1 << 16).await.is_ok(), "{accepted}");
        }
    }
}

/// Namespace names are IRIs in practice, and such documents must be readable.
#[tokio::test]
async fn a_namespace_name_may_have_characters_outside_ascii() {
    let declared = "<u:b xmlns:u='http://e.org/Größe#' u:c='&#x4E16;'>é</u:b>";
    let expected = "<u:b xmlns:u=\"http://e.org/Größe#\" u:c=\"世\">é</u:b>";
    let canonical = literal(declared, MODES[1], 1 << 16).await.unwrap();
    assert_eq!(canonical, expected);
    let preserved = literal(declared, MODES[0], 1 << 16).await.unwrap();
    assert!(preserved.starts_with("<u:b xmlns:u=\"http://e.org/Größe#\""));

    // The same, inherited from the document.
    for mode in MODES {
        let document = "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" \
             xmlns:u=\"http://e.org/Größe#\"><rdf:Description rdf:about=\"urn:s\">\
             <rdf:value rdf:parseType=\"Literal\"><u:b u:c=\"世\">é</u:b></rdf:value>\
             </rdf:Description></rdf:RDF>";
        let config = Config::without_base(iri("urn:scope"), size(1 << 16)).with_xml_literals(mode);
        let triples = read_all(document.as_bytes(), &config).await.unwrap();
        let Term::Literal(literal) = triples[0].object() else {
            panic!("a literal");
        };
        assert!(
            literal
                .lexical()
                .contains("xmlns:u=\"http://e.org/Größe#\"")
        );
        if mode == XmlLiteralMode::ExclusiveCanonical {
            assert_eq!(literal.lexical(), expected);
        }
        // The writer gives the text back, and it is read as the same literal.
        let mut writer = Writer::new(Vec::new(), size(1 << 16));
        writer.write(&triples[0]).await.unwrap();
        let written = writer.finish().await.unwrap();
        assert_eq!(
            read_all(written.as_slice(), &config).await.unwrap(),
            triples
        );
    }
}
