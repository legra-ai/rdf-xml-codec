//! Text that was decoded before the reader gets it, so that its XML
//! declaration names an encoding it is no longer in.

mod common;

use common::encodings::{config, document, read};
use rdf_structural_model::Triple;
use rdf_xml_codec::{CharacterEncoding, Config, RdfXmlReader};

async fn from_text(text: &str, config: Config) -> Vec<Triple> {
    let mut reader = RdfXmlReader::from_text(text, config);
    let mut triples = Vec::new();
    while let Some(triple) = reader.next_triple().await.unwrap() {
        triples.push(triple);
    }
    assert_eq!(reader.position().byte_offset(), text.len() as u64);
    triples
}

#[tokio::test]
async fn the_declaration_does_not_count_for_decoded_text() {
    let word = "é中𠀀";
    let expected = from_text(&document("UTF-8", word), config()).await;
    assert_eq!(expected.len(), 5);
    assert!(format!("{expected:?}").contains(word));
    for name in [
        "ISO-8859-1",
        "windows-1252",
        "Shift_JIS",
        "UTF-16",
        "UTF-16LE",
        "US-ASCII",
        "x-unknown",
    ] {
        let given = config().with_encoding("koi8-r".parse().unwrap());
        for mark in ["", "\u{FEFF}"] {
            let text = format!("{mark}{}", document(name, word));
            for config in [config(), given.clone()] {
                assert_eq!(from_text(&text, config).await, expected, "{name}, {mark:?}");
            }
            // The same as a stream.
            for piece in [1, usize::MAX] {
                let config = config().with_encoding(CharacterEncoding::UTF_8);
                let (triples, _, result) = read(text.as_bytes(), piece, config).await;
                result.unwrap();
                let triples: Vec<Triple> = triples.into_iter().map(|(triple, _)| triple).collect();
                assert_eq!(triples, expected, "{name}, {mark:?}, {piece}");
            }
        }
    }
}
