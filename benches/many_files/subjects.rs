//! The ways to read a list of files.

use std::fs::File;
use std::hint::black_box;
use std::io::{BufRead, BufReader};
use std::num::NonZeroUsize;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use iri_rfc3987::Iri;
use oxiri::Iri as RioIri;
use rdf_xml_codec::{Config, MemoryBudget, RdfXmlReader, ReaderBuffers};
use rio_api::parser::TriplesParser as _;
use tokio::io::AsyncRead;
use tokio::runtime::Builder;

use crate::corpus::BASE;

/// One way to read the files.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Subject {
    /// A new reader per file.
    New,
    /// The worker's buffers move from file to file.
    Reused,
    /// Reused buffers, a 64 KiB budget and each file's length as the hint.
    Hinted,
    /// `rio_xml` on blocking files.
    Rio,
}

impl Subject {
    /// Every subject, in report order.
    pub const ALL: [Self; 4] = [Self::New, Self::Reused, Self::Hinted, Self::Rio];

    /// The row label.
    pub fn label(self) -> &'static str {
        match self {
            Self::New => "ours, new",
            Self::Reused => "ours, reused",
            Self::Hinted => "ours, reused+hint",
            Self::Rio => "rio_xml",
        }
    }

    /// The configuration of one document of `length` bytes, if known.
    pub fn config(self, length: Option<u64>) -> Config {
        let iri = |value: &str| Iri::parse_owned(value.to_owned()).expect("valid IRI");
        let config = Config::new(iri("urn:bench:scope"), iri(BASE), NonZeroUsize::MAX);
        match length {
            Some(length) => config
                .with_memory_budget(MemoryBudget::try_new(64 * 1024).expect("a valid budget"))
                .with_length_hint(length),
            None => config,
        }
    }

    /// Reads every file with `workers` workers; returns the triples read.
    pub fn read_files(self, files: &[&Path], workers: usize) -> usize {
        let next = AtomicUsize::new(0);
        let take = || files.get(next.fetch_add(1, Ordering::Relaxed)).copied();
        if self == Self::Rio {
            return std::thread::scope(|scope| {
                let threads: Vec<_> = (0..workers)
                    .map(|_| scope.spawn(|| Self::rio_worker(take)))
                    .collect();
                threads
                    .into_iter()
                    .map(|thread| thread.join().expect("a finished worker"))
                    .sum()
            });
        }
        // One current-thread runtime per worker borrows the file list, and
        // keeps each worker's tasks on its own thread.
        std::thread::scope(|scope| {
            let threads: Vec<_> = (0..workers)
                .map(|_| {
                    scope.spawn(|| {
                        let runtime = Builder::new_current_thread().build().expect("a runtime");
                        runtime.block_on(self.worker(take))
                    })
                })
                .collect();
            threads
                .into_iter()
                .map(|thread| thread.join().expect("a finished worker"))
                .sum()
        })
    }

    async fn worker<'f>(self, take: impl Fn() -> Option<&'f Path>) -> usize {
        let mut triples = 0;
        let mut buffers = ReaderBuffers::new();
        while let Some(path) = take() {
            let file = tokio::fs::File::open(path).await.expect("readable file");
            let length = match self {
                Self::Hinted => Some(file.metadata().await.expect("file metadata").len()),
                _ => None,
            };
            let (read, used) = Self::drain(file, self.config(length), buffers).await;
            triples += read;
            buffers = match self {
                Self::New => ReaderBuffers::new(),
                _ => used,
            };
        }
        triples
    }

    /// Reads one document to its end.
    pub async fn drain(
        source: impl AsyncRead + Unpin,
        config: Config,
        buffers: ReaderBuffers,
    ) -> (usize, ReaderBuffers) {
        let mut reader = RdfXmlReader::with_buffers(source, config, buffers);
        let mut triples = 0;
        while let Some(triple) = reader.next_triple().await.expect("valid RDF/XML") {
            black_box(triple);
            triples += 1;
        }
        (triples, reader.into_buffers())
    }

    fn rio_worker<'f>(take: impl Fn() -> Option<&'f Path>) -> usize {
        let mut triples = 0;
        while let Some(path) = take() {
            let file = File::open(path).expect("readable file");
            triples += Self::rio(BufReader::new(file));
        }
        triples
    }

    /// Reads one document with `rio_xml`.
    pub fn rio(source: impl BufRead) -> usize {
        let base = RioIri::parse(BASE.to_owned()).expect("valid base");
        let mut triples = 0;
        rio_xml::RdfXmlParser::new(source, Some(base))
            .parse_all(&mut |triple| {
                black_box(triple);
                triples += 1;
                Ok::<_, rio_xml::RdfXmlError>(())
            })
            .expect("valid RDF/XML");
        triples
    }
}
