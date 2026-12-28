//! The text of an XML literal is that of canonical XML. The expected texts are
//! those of libxml2, but for namespace names, where it has other rules.

mod common;

use std::num::NonZeroUsize;

use common::read_all;
use iri_rfc3987::Iri;
use rdf_structural_model::{Literal, Subject, Term, Triple};
use rdf_xml_codec::{Config, Error, RdfXmlReader, Writer, XmlLiteralMode};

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

/// The object of a document with `content` as an XML literal in an element with
/// the attributes `around`.
async fn literal_in(around: &str, content: &str, config: &Config) -> Result<String, Error> {
    let document = format!(
        "<R:RDF xmlns:R=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" xmlns:P=\"urn:p:\">\
         <R:Description R:about=\"urn:s\">\
         <P:p R:parseType=\"Literal\" {around}>{content}</P:p></R:Description></R:RDF>"
    );
    let triples = read_all(document.as_bytes(), config).await?;
    let [triple] = triples.as_slice() else {
        panic!("one triple");
    };
    let Term::Literal(literal) = triple.object() else {
        panic!("a literal");
    };
    Ok(literal.lexical().to_owned())
}

/// A reader as it is without settings.
fn unset() -> Config {
    Config::without_base(iri("urn:scope"), size(1 << 20))
}

/// A field of `exclusive.tsv`, in which no case has a backslash of its own.
fn field(text: &str) -> String {
    let text = text.replace("\\n", "\n").replace("\\t", "\t");
    text.replace("\\r", "\r")
}

/// `scripts/xml_literal_cases.py` made these.
#[tokio::test]
async fn by_default_the_text_is_exclusive_canonical_xml() {
    let cases = include_str!("xml_literals/exclusive.tsv");
    let mut number = 0;
    for line in cases.lines() {
        let [name, around, content, expected] = line
            .split('\t')
            .map(field)
            .collect::<Vec<_>>()
            .try_into()
            .expect("four fields");
        let text = literal_in(&around, &content, &unset()).await.unwrap();
        assert_eq!(text, expected, "{name}: {content}");
        // Canonical text is its own canonical text, here without a context.
        let again = literal_in("", &text, &unset()).await.unwrap();
        assert_eq!(again, text, "{name}, read again");
        number += 1;
    }
    assert!(number > 300, "{number}");
}

/// Many declarations are searched in another way than a few.
#[tokio::test]
async fn many_declarations_give_the_same_text() {
    let many: String = (0..100)
        .map(|n| format!(" xmlns:n{n}=\"urn:n:\""))
        .collect();
    for line in include_str!("xml_literals/exclusive.tsv").lines().take(40) {
        let fields: Vec<_> = line.split('\t').map(field).collect();
        let around = format!("{}{many}", fields[1]);
        let few = literal_in(&fields[1], &fields[2], &unset()).await.unwrap();
        let text = literal_in(&around, &fields[2], &unset()).await.unwrap();
        assert_eq!(text, few, "{}", fields[0]);
    }
}

/// libxml2 refuses to canonicalize a relative namespace name. Apache Jena
/// writes it as it is, and so does this reader, which needs a base for it.
#[tokio::test]
async fn a_relative_namespace_name_is_kept() {
    let config = Config::new(iri("urn:scope"), iri("http://b.org/"), size(1 << 16));
    for (around, content, expected) in [
        ("", "<b xmlns=\"rel\"/>", "<b xmlns=\"rel\"></b>"),
        ("xmlns=\"rel\"", "<b/>", "<b xmlns=\"rel\"></b>"),
        (
            "xmlns:u=\"a/#\"",
            "<u:b z=\"1\" u:a=\"2\"/>",
            "<u:b xmlns:u=\"a/#\" z=\"1\" u:a=\"2\"></u:b>",
        ),
    ] {
        let text = literal_in(around, content, &config).await.unwrap();
        assert_eq!(text, expected);
    }
}

/// The attributes that a DOCTYPE gives an element are in the text.
#[tokio::test]
async fn a_default_attribute_of_the_document_type_is_written() {
    let document = "<!DOCTYPE R:Description [<!ATTLIST b xmlns CDATA 'urn:d:' z CDATA '1'>]>\
         <R:Description xmlns:R=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" R:about=\"urn:s\">\
         <R:value R:parseType=\"Literal\"><b a=\"2\"/></R:value></R:Description>";
    let triples = read_all(document.as_bytes(), &unset()).await.unwrap();
    let Term::Literal(literal) = triples[0].object() else {
        panic!("a literal");
    };
    assert_eq!(
        literal.lexical(),
        "<b xmlns=\"urn:d:\" a=\"2\" z=\"1\"></b>"
    );
}

/// The cases 202, 203 and 204 of the W3C tests of OWL 2, `WebOnt-miscellaneous`.
#[tokio::test]
async fn equal_xml_has_equal_text() {
    let around = "xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:first=\"urn:first:\"";
    let image =
        "<img src=\"vn.png\" alt=\"Venn diagram\" longdesc=\"vn.html\" title=\"Venn\"></img>";
    let other =
        "<img \nsrc=\"vn.png\" title=\n\"Venn\" alt\n=\"Venn diagram\" longdesc=\n\"vn.html\" />";
    let good = "<span xml:lang='en'>\n        <b>Good!</b></span\n     >";
    for (one, two, equal) in [
        (
            format!("<br />\n{image}"),
            format!("<br \n></br>\n{other}"),
            true,
        ),
        (
            format!("\n<br />\n{image}\n\n"),
            format!("<br \n></br>\n{other}\n"),
            false,
        ),
        (good.to_owned(), good.replace("Good", "Bad"), false),
        (
            "<b></b>".to_owned(),
            "<b xmlns:u=\"urn:u:\"></b>".to_owned(),
            true,
        ),
    ] {
        let one = literal_in(around, &one, &unset()).await.unwrap();
        // A document with other prefixes.
        let around = format!("xmlns:owl=\"urn:owl:\" {around}");
        let two = literal_in(&around, &two, &unset()).await.unwrap();
        assert_eq!(one == two, equal, "{one}\n{two}");
    }
}

/// Each of these elements needs a declaration that is far longer than itself:
/// the text would be a thousand times as long as the document.
#[tokio::test]
async fn a_text_that_grows_stops_at_the_limit() {
    let long = format!("urn:{}", "n".repeat(60_000));
    let elements = 20_000;
    let limit = 1 << 20;
    let document = format!(
        "<R:RDF xmlns:R=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" xmlns:u=\"{long}\">\n\
         <R:Description R:about=\"urn:s\">\n<R:value R:parseType=\"Literal\">{}</R:value>\
         </R:Description></R:RDF>",
        "<u:b/>".repeat(elements),
    );
    let content = document.find("<u:b/>").unwrap() as u64;
    let config = Config::without_base(iri("urn:scope"), size(1 << 24));
    let mut reader = RdfXmlReader::new(document.as_bytes(), config.clone());
    let error = reader.next_triple().await.unwrap_err();
    let Error::XmlLiteralLimit {
        limit: named,
        start,
    } = &error
    else {
        panic!("{error}");
    };
    assert_eq!((*named, start.byte_offset()), (limit, content));
    assert_eq!(
        error.to_string(),
        format!(
            "the text of the XML literal that starts in line 3 (byte {content}), written as \
             canonical XML, is longer than the limit of 1048576 bytes; \
             Config::with_state_limits can raise it"
        )
    );
    // It is refused at the first element that does not fit.
    let fits = (limit / (long.len() + "<u:b xmlns:u=\"\"></u:b>".len())) as u64;
    let failed = reader.error_position().unwrap().byte_offset();
    assert_eq!(failed, content + fits * "<u:b/>".len() as u64);
    assert!(fits < 20, "{fits}");

    // One element around them needs the declaration once.
    let document = document
        .replace("Literal\">", "Literal\"><u:a>")
        .replace("</R:value>", "</u:a></R:value>");
    assert!(read_all(document.as_bytes(), &config).await.is_ok());

    // A higher limit is enough for the first text, if there are few elements.
    let few = "<u:b/>".repeat(30);
    let around = format!("xmlns:u=\"{long}\"");
    assert!(literal_in(&around, &few, &unset()).await.is_err());
    let config = Config::without_base(iri("urn:scope"), size(1 << 24))
        .with_state_limits(size(1 << 17), size(1 << 21));
    let text = literal_in(&around, &few, &config).await.unwrap();
    assert!(text.len() > 30 * long.len());
}

/// The place is that of the literal at hand, also at its first event.
#[tokio::test]
async fn the_error_names_the_literal_that_is_too_long() {
    let limits = Config::without_base(iri("urn:scope"), size(1 << 16))
        .with_state_limits(size(1 << 12), size(20));
    for (content, at) in [
        ("0123456789012345678901234567890", 0),
        ("<b/>\n<b/>\n<b/>\n<b/>", 10),
    ] {
        for mode in MODES {
            let document = format!(
                "<R:Description xmlns:R=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" R:about=\"urn:s\">\
                 <R:value>x</R:value>\n<R:value R:parseType=\"Literal\">a</R:value>\n\
                 <R:value R:parseType=\"Literal\">{content}</R:value></R:Description>"
            );
            let content = document.find(content).unwrap() as u64;
            let config = limits.clone().with_xml_literals(mode);
            let mut reader = RdfXmlReader::new(document.as_bytes(), config);
            let error = loop {
                match reader.next_triple().await {
                    Ok(triple) => assert!(triple.is_some()),
                    Err(error) => break error,
                }
            };
            let Error::XmlLiteralLimit { limit: 20, start } = error else {
                panic!("{error}");
            };
            assert_eq!((start.byte_offset(), start.line().get()), (content, 3));
            if mode == XmlLiteralMode::ExclusiveCanonical {
                let failed = reader.error_position().unwrap().byte_offset();
                assert_eq!(failed, content + at);
            }
        }
    }
}

#[tokio::test]
async fn preserved_namespaces_keep_the_prefixes_of_values() {
    let around = "xmlns:t=\"urn:t:\" xmlns:h=\"urn:h:\"";
    let content = "<t:t match=\"h:br\" a=\"1\"/>";
    let text = literal_in(around, content, &unset()).await.unwrap();
    assert_eq!(
        text,
        "<t:t xmlns:t=\"urn:t:\" a=\"1\" match=\"h:br\"></t:t>"
    );
    let config = unset().with_xml_literals(XmlLiteralMode::PreserveNamespaces);
    let text = literal_in(around, content, &config).await.unwrap();
    assert!(
        text.starts_with("<t:t match=\"h:br\" a=\"1\" xmlns:R="),
        "{text}"
    );
    assert!(text.contains(" xmlns:h=\"urn:h:\""), "{text}");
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
            assert!(matches!(
                failure,
                Err(Error::XmlLiteralLimit { limit: 999, .. })
            ));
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
