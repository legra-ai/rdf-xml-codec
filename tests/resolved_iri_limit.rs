//! An IRI that a prefix or the base makes longer than it is written has a limit
//! of its own.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use rdf_xml_codec::{Config, Error, RdfXmlReader};

const MOST: usize = 64 << 10;

fn size(bytes: usize) -> NonZeroUsize {
    NonZeroUsize::new(bytes).unwrap()
}

fn config() -> Config {
    let scope = Iri::parse_owned("urn:scope".to_owned()).unwrap();
    Config::without_base(scope, size(64 << 20)).with_state_limits(size(1 << 20), size(1 << 20))
}

async fn read(document: &str, config: Config) -> Result<usize, Error> {
    let mut reader = RdfXmlReader::new(document.as_bytes(), config);
    let mut triples = 0;
    while reader.lend_triple().await?.is_some() {
        triples += 1;
    }
    Ok(triples)
}

async fn limited(document: &str) -> Result<usize, Error> {
    read(document, config().with_resolved_iri_limit(size(MOST))).await
}

/// A document with `attributes` on the root around `body`.
fn document(attributes: &str, body: &str) -> String {
    format!(
        "<r:RDF xmlns:r='http://www.w3.org/1999/02/22-rdf-syntax-ns#' xmlns:e='urn:e:' \
         {attributes}>{body}</r:RDF>"
    )
}

fn x(count: usize) -> String {
    "x".repeat(count)
}

/// An absolute IRI of 100 KiB.
fn long() -> String {
    format!("http://e.org/{}/", x(100 << 10))
}

fn assert_base_refused(result: Result<usize, Error>) {
    let error = result.unwrap_err();
    assert!(matches!(error, Error::BaseLimit { limit: MOST }), "{error}");
    assert!(error.is_limit());
    assert!(error.to_string().len() < 100, "without the base's text");
}

#[tokio::test]
async fn a_name_may_have_exactly_the_limit() {
    let base = "xml:base='http://e.org/'";
    // `$` stands for the text that makes the IRI long, beside the bytes given
    // here.
    for (attributes, body, others) in [
        ("", "<r:Description><e:$>1</e:$></r:Description>", 6),
        ("", "<r:Description e:$='1'/>", 6),
        ("", "<e:$/>", 6),
        ("xmlns='urn:d:'", "<$/>", 6),
        (base, "<r:Description r:about='$' e:p='1'/>", 13),
        (
            base,
            "<r:Description><e:p r:resource='$'/></r:Description>",
            13,
        ),
        (
            base,
            "<r:Description><e:p r:datatype='$'>1</e:p></r:Description>",
            13,
        ),
        // The base has no slash of its own before the fragment.
        (base, "<r:Description r:ID='$' e:p='1'/>", 14),
        (
            base,
            "<r:Description xml:base='$' r:about='urn:a' e:p='1'/>",
            13,
        ),
    ] {
        let of = |bytes: usize| document(attributes, &body.replace('$', &x(bytes - others)));
        assert_eq!(limited(&of(MOST)).await.unwrap(), 1, "{body}");
        let refused = limited(&of(MOST + 1)).await;
        assert!(
            matches!(refused, Err(Error::IriLimit { limit: MOST })),
            "{body}: {refused:?}"
        );
        assert_eq!(read(&of(MOST + 1), config()).await.unwrap(), 1, "{body}");
    }
}

#[tokio::test]
async fn an_iri_that_is_written_in_full_may_be_as_long_as_a_tag() {
    let long = long();
    let node = format!(
        "<r:Description r:about='{long}'><e:p r:resource='{long}'/>\
         <e:p r:datatype='{long}'>1</e:p></r:Description>"
    );
    for attributes in [
        String::new(),
        "xml:base='http://e.org/'".to_owned(),
        // Declared and not used.
        format!("xml:base='{long}' xmlns:l='{long}'"),
    ] {
        assert_eq!(limited(&document(&attributes, &node)).await.unwrap(), 2);
    }
    let refused = limited(&document(&format!("xmlns:l='{long}'"), "<l:a/>")).await;
    assert!(matches!(refused, Err(Error::IriLimit { limit: MOST })));
}

#[tokio::test]
async fn nothing_is_resolved_against_a_base_above_the_limit() {
    let base = format!("xml:base='{}'", long());
    // The last two leave nearly all of the base out.
    for reference in ["a", "", "#a", "//e.org/a", "/a"] {
        for body in [
            format!("<r:Description r:about='{reference}' e:p='1'/>"),
            format!("<r:Description xml:base='{reference}' r:about='urn:a' e:p='1'/>"),
        ] {
            let document = document(&base, &body);
            assert_base_refused(limited(&document).await);
            assert_eq!(read(&document, config()).await.unwrap(), 1);
        }
    }
    // The same for a base that the caller gives.
    let scope = Iri::parse_owned("urn:scope".to_owned()).unwrap();
    let given = Iri::parse_owned(long()).unwrap();
    let config = Config::new(scope, given, size(64 << 20)).with_resolved_iri_limit(size(MOST));
    let relative = document("", "<r:Description r:about='/a' e:p='1'/>");
    assert_base_refused(read(&relative, config.clone()).await);
    let absolute = document("", "<r:Description r:about='urn:a' e:p='1'/>");
    assert_eq!(read(&absolute, config).await.unwrap(), 1);
}
