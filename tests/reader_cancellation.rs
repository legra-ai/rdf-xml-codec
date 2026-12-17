//! A dropped pending read is reported, never silently skipped.

use std::future::Future;
use std::num::NonZeroUsize;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use iri_rfc3987::Iri;
use rdf_xml_codec::{Config, Error, RdfXmlReader};
use tokio::io::AsyncWriteExt;

const HEAD: &[u8] = br#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:ex="urn:ex:"><ex:A rdf:about="urn:a"/><ex:B rdf:ab"#;
const TAIL: &[u8] = br#"out="urn:b"/></rdf:RDF>"#;

fn config() -> Config {
    let iri = |value: &str| Iri::parse_owned(value.to_owned()).unwrap();
    Config::new(
        iri("urn:scope"),
        iri("urn:base"),
        NonZeroUsize::new(1 << 16).unwrap(),
    )
}

#[tokio::test]
async fn the_call_after_a_dropped_read_is_interrupted_then_failed() {
    let (mut writer, source) = tokio::io::duplex(256);
    let mut reader = RdfXmlReader::new(source, config());
    // The first node element and half of the second one are available.
    writer.write_all(HEAD).await.unwrap();
    let mut cx = Context::from_waker(Waker::noop());
    let mut completed = 0;
    loop {
        let mut pull = pin!(reader.next_triple());
        match pull.as_mut().poll(&mut cx) {
            Poll::Ready(triple) => {
                assert!(triple.unwrap().is_some());
                completed += 1;
            }
            // The tokenizer consumed the partial element; the read is dropped.
            Poll::Pending => break,
        }
    }
    assert_eq!(completed, 1);
    writer.write_all(TAIL).await.unwrap();
    drop(writer);
    assert!(matches!(
        reader.next_triple().await,
        Err(Error::Interrupted)
    ));
    assert!(matches!(reader.next_triple().await, Err(Error::Failed)));
}

#[tokio::test]
async fn completed_reads_are_not_interruptions() {
    let document = [HEAD, TAIL].concat();
    let mut reader = RdfXmlReader::new(document.as_slice(), config());
    let mut triples = 0;
    while reader.next_triple().await.unwrap().is_some() {
        triples += 1;
    }
    assert_eq!(triples, 2);
    assert!(reader.next_triple().await.unwrap().is_none());
}
