//! Test drivers for the pull reader. Tests may collect fixtures in memory.

#![allow(dead_code)]

pub mod encodings;

use rdf_structural_model::Triple;
use rdf_xml_codec::{Config, Error, RdfXmlReader};
use tokio::io::AsyncRead;

/// Pull every triple of a test document.
pub async fn read_all(
    source: impl AsyncRead + Unpin,
    config: &Config,
) -> Result<Vec<Triple>, Error> {
    let mut reader = RdfXmlReader::new(source, config.clone());
    let mut triples = Vec::new();
    while let Some(triple) = reader.next_triple().await? {
        triples.push(triple);
    }
    Ok(triples)
}

/// Pull only the first triple of a test document.
pub async fn read_first(
    source: impl AsyncRead + Unpin,
    config: &Config,
) -> Result<Option<Triple>, Error> {
    RdfXmlReader::new(source, config.clone())
        .next_triple()
        .await
}

/// Pull triples until the document ends or the reader fails.
pub async fn read_until_error(
    source: impl AsyncRead + Unpin,
    config: &Config,
) -> (Vec<Triple>, Result<(), Error>) {
    let mut reader = RdfXmlReader::new(source, config.clone());
    let mut triples = Vec::new();
    loop {
        match reader.next_triple().await {
            Ok(Some(triple)) => triples.push(triple),
            Ok(None) => return (triples, Ok(())),
            Err(error) => return (triples, Err(error)),
        }
    }
}
