//! The tokenizer reads events in place across arbitrary read boundaries.

mod common;

use std::num::NonZeroUsize;
use std::pin::Pin;
use std::task::{Context, Poll};

use common::read_all;
use iri_rfc3987::Iri;
use rdf_xml_codec::{Config, Error};
use tokio::io::{AsyncRead, ReadBuf};

/// Delivers its bytes one at a time.
struct Trickle<'a>(&'a [u8]);

impl AsyncRead for Trickle<'_> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        if let Some((first, rest)) = self.0.split_first() {
            buffer.put_slice(&[*first]);
            self.0 = rest;
        }
        Poll::Ready(Ok(()))
    }
}

fn config(max_bytes: usize) -> Config {
    let iri = |value: &str| Iri::parse_owned(value.to_owned()).unwrap();
    Config::new(
        iri("urn:scope"),
        iri("urn:base"),
        NonZeroUsize::new(max_bytes).unwrap(),
    )
}

const DOCUMENT: &str = "\u{FEFF}<?xml version=\"1.0\"?>\n\
<!DOCTYPE rdf:RDF [<!ENTITY e \"https://example.org/v#\">]>\n\
<?pi data?>\n\
<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" xmlns:e=\"&e;\">\n\
  <!-- before -->\n\
  <e:Thing rdf:about=\"urn:s\" e:attr='a > b'>\n\
    <e:name xml:lang=\"de\">Grüße &amp; &#x1F600; <![CDATA[<raw> ]] >]]>tail</e:name>\n\
    <e:empty/>\n\
    <e:link rdf:resource=\"urn:o\" ></e:link >\n\
  </e:Thing>\n\
</rdf:RDF>\n";

#[tokio::test]
async fn one_byte_reads_produce_the_same_triples() {
    let bytes = DOCUMENT.as_bytes();
    let whole = read_all(bytes, &config(bytes.len())).await.unwrap();
    assert_eq!(whole.len(), 5);
    let trickled = read_all(Trickle(bytes), &config(bytes.len()))
        .await
        .unwrap();
    assert_eq!(whole, trickled);
}

#[tokio::test]
async fn refuses_invalid_utf8_even_split_across_reads() {
    let mut bytes = br#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:e="urn:e:"><e:T rdf:about="urn:s"><e:p>"#.to_vec();
    bytes.extend_from_slice(b"\xC3\x28</e:p></e:T></rdf:RDF>");
    for result in [
        read_all(bytes.as_slice(), &config(bytes.len())).await,
        read_all(Trickle(&bytes), &config(bytes.len())).await,
    ] {
        assert!(matches!(result, Err(Error::Encoding(_))), "{result:?}");
    }
    // A document that ends inside a character is refused too.
    let truncated = &bytes[..bytes.len() - 23];
    assert!(matches!(
        read_all(Trickle(truncated), &config(bytes.len())).await,
        Err(Error::Encoding(_))
    ));
}

#[tokio::test]
async fn refuses_mismatched_and_unclosed_markup() {
    for document in [
        "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"></rdf:Other>",
        "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><!-- a -- b --></rdf:RDF>",
        "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><![CDATA[x</rdf:RDF>",
        "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"",
        "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"/>&amp",
    ] {
        let bytes = document.as_bytes();
        let result = read_all(Trickle(bytes), &config(bytes.len())).await;
        assert!(
            matches!(result, Err(Error::Xml(_) | Error::Syntax(_))),
            "{document}: {result:?}"
        );
    }
}

#[tokio::test]
async fn skipped_whitespace_still_counts_against_the_event_budget() {
    let open = "<r:RDF xmlns:r=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">";
    let limited = |document: &str| {
        config(document.len()).with_state_limits(
            NonZeroUsize::new(64).unwrap(),
            NonZeroUsize::new(64).unwrap(),
        )
    };
    let fits = format!("{open}{}</r:RDF>", " ".repeat(64));
    read_all(fits.as_bytes(), &limited(&fits)).await.unwrap();
    let over = format!("{open}{}</r:RDF>", " ".repeat(65));
    assert!(matches!(
        read_all(over.as_bytes(), &limited(&over)).await,
        Err(Error::EventLimit { limit: 64 })
    ));
}

#[tokio::test]
async fn refuses_controls_and_noncharacters_anywhere_in_text() {
    let document = |text: &str| {
        format!(
            "<r:RDF xmlns:r=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" xmlns:e=\"urn:e:\">\
             <r:Description r:about=\"urn:s\"><e:p>{text}</e:p></r:Description></r:RDF>"
        )
    };
    for text in ["ok\t\r\nok", "ééééééééé\u{FFFD}\u{EFFF}"] {
        let accepted = document(text);
        read_all(accepted.as_bytes(), &config(accepted.len()))
            .await
            .unwrap();
    }
    for text in [
        "\u{1}",
        "seven b\u{1}",
        "abcdefgh\u{FFFE}",
        "abcdefg\u{FFFF}xyz",
        "\u{1f}",
    ] {
        let refused = document(text);
        assert!(
            matches!(
                read_all(refused.as_bytes(), &config(refused.len())).await,
                Err(Error::Syntax(_))
            ),
            "{text:?}"
        );
    }
}

#[tokio::test]
async fn splits_attributes_with_spacing_and_refuses_malformed_ones() {
    let node = |attributes: &str| {
        format!(
            "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" \
             xmlns:e=\"urn:e#\"><rdf:Description {attributes}/></rdf:RDF>"
        )
    };
    let spaced = node("rdf:about\n=\t'urn:s' e:p = \"a>b\" e:q='\"'");
    let triples = read_all(spaced.as_bytes(), &config(spaced.len()))
        .await
        .unwrap();
    assert_eq!(triples.len(), 2, "{triples:?}");
    for attributes in [
        "rdf:about",
        "rdf:about='urn:s",
        "rdf:about=urn:s",
        "rdf:about 'urn:s'",
        "rdf:about=",
        "rdf:about='urn:s' e:p",
    ] {
        let document = node(attributes);
        let result = read_all(document.as_bytes(), &config(document.len())).await;
        assert!(
            matches!(result, Err(Error::Xml(_) | Error::Syntax(_))),
            "{attributes}: {result:?}"
        );
    }
}

#[tokio::test]
async fn refuses_invalid_characters_in_attribute_values() {
    for value in ["a&#1;b", "a\u{1}b", "a\u{FFFF}b", "a&#xFFFE;b"] {
        let document = format!(
            "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" \
             xmlns:e=\"urn:e#\"><rdf:Description rdf:about=\"urn:s\" e:p=\"{value}\"/></rdf:RDF>"
        );
        let result = read_all(document.as_bytes(), &config(document.len())).await;
        assert!(result.is_err(), "{value:?}: {result:?}");
    }
    let document = "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" \
                    xmlns:e=\"urn:e#\"><rdf:Description rdf:about=\"urn:s\" e:p=\"a&amp;\tb\"/></rdf:RDF>";
    let triples = read_all(document.as_bytes(), &config(document.len()))
        .await
        .unwrap();
    assert!(format!("{triples:?}").contains("a& b"), "{triples:?}");
}
