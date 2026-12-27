//! How much work positions are, however many of them a document asks for.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;

use super::RdfXmlReader;
use crate::Config;

/// The most text that asking for a position may count again.
const BLOCK: u64 = 4096;

/// A document in `encoding` with one long comment, which leaves the buffer
/// large, and then `small` until it is as long again.
fn document(encoding: &str, before: &str, small: &str, long: usize) -> String {
    format!(
        "<?xml version='1.0' encoding='{encoding}'?>\
         <!DOCTYPE rdf:RDF [<!ENTITY e '{}'>]>\
         <rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#' xmlns:p='urn:p:'>\
         {before}<!--{}-->{}</rdf:RDF>",
        "e".repeat(64 << 10),
        "x".repeat(long),
        small.repeat(long / small.len()),
    )
}

/// The bytes looked at for positions, for each byte of the document.
async fn work(document: &str, asks: bool) -> u64 {
    let size = |bytes| NonZeroUsize::new(bytes).unwrap();
    let scope = Iri::parse_owned("urn:scope".to_owned()).unwrap();
    let config =
        Config::without_base(scope, size(1 << 30)).with_state_limits(size(8 << 20), size(8 << 20));
    let mut reader = RdfXmlReader::new(document.as_bytes(), config);
    let mut asked = 0;
    while reader.next_triple().await.unwrap().is_some() {
        if asks {
            assert!(reader.position().byte_offset() > 0);
            asked += 1;
        }
    }
    let work = reader.source.counting_work();
    work.saturating_sub(asked * BLOCK) / document.len() as u64
}

#[tokio::test]
async fn positions_count_every_byte_a_few_times() {
    // Entities add more than 8 MiB, so the length of the document read so
    // far is asked for after every event.
    let grown = "<rdf:Description><p:t>&e;</p:t></rdf:Description>".repeat(140);
    for encoding in ["UTF-8", "ISO-8859-1"] {
        for before in ["", &grown] {
            for small in [
                "<!---->",
                "<?p?>",
                "<!--a-->\n",
                "<?p a?> ",
                "<rdf:Description/>",
                "<rdf:Description p:a='b'/>\n<!---->",
            ] {
                for asks in [false, true] {
                    let document = document(encoding, before, small, 1 << 17);
                    let work = work(&document, asks).await;
                    assert!(work <= 4, "{encoding} {small:?}: {work} times");
                }
            }
        }
    }
}
