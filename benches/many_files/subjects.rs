//! The ways to read a list of files.

use std::hint::black_box;
use std::io::{BufRead, BufReader};
use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicUsize, Ordering};

use iri_rfc3987::Iri;
use oxiri::Iri as RioIri;
use rdf_xml_codec::{Config, LengthHint, MemoryBudget, RdfXmlReader, ReaderBuffers};
use rio_api::parser::TriplesParser as _;
use tokio::fs::File;
use tokio::io::AsyncRead;
use tokio::runtime::Builder;

use crate::corpus::BASE;
use crate::files::Document;

/// One way to read the files.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Subject {
    /// A new reader per file.
    New,
    /// The worker's buffers move from file to file.
    Reused,
    /// Reused buffers and a 64 KiB budget.
    Large,
    /// Also each file's length as the hint.
    Hinted,
    /// As `Hinted`, but a file within the budget is read at once.
    Whole,
    /// `rio_xml` on blocking files.
    Rio,
}

impl Subject {
    /// Every subject, in report order.
    pub const ALL: [Self; 6] = [
        Self::New,
        Self::Reused,
        Self::Large,
        Self::Hinted,
        Self::Whole,
        Self::Rio,
    ];
    const LARGE_BUDGET: MemoryBudget = MemoryBudget::new(64 * 1024);

    /// The row label.
    pub fn label(self) -> &'static str {
        match self {
            Self::New => "ours, new",
            Self::Reused => "ours, reused",
            Self::Large => "ours, 64 KiB",
            Self::Hinted => "ours, 64 KiB+hint",
            Self::Whole => "ours, whole",
            Self::Rio => "rio_xml",
        }
    }

    /// The configuration for one document of `length` bytes.
    pub fn config(self, length: u64) -> Config {
        let iri = |value: &str| Iri::parse_owned(value.to_owned()).expect("valid IRI");
        let config = Config::new(iri("urn:bench:scope"), iri(BASE), NonZeroUsize::MAX);
        if matches!(self, Self::New | Self::Reused | Self::Rio) {
            return config;
        }
        let config = config
            .with_memory_budget(Self::LARGE_BUDGET)
            .expect("a budget the reader accepts");
        if self == Self::Large {
            return config;
        }
        config.with_length_hint(LengthHint::new(length))
    }

    /// Reads every file with `workers` workers; returns the triples read.
    pub fn read_files(self, files: &[&Document], workers: usize) -> usize {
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

    async fn worker<'f>(self, take: impl Fn() -> Option<&'f Document>) -> usize {
        let mut triples = 0;
        let mut buffers = ReaderBuffers::new();
        while let Some(document) = take() {
            let config = self.config(document.length);
            let (read, used) =
                if self == Self::Whole && document.length <= Self::LARGE_BUDGET.bytes() as u64 {
                    // bounded: the file's length was checked above.
                    let content = tokio::fs::read(&document.path)
                        .await
                        .expect("readable file");
                    Self::drain(content.as_slice(), config, buffers).await
                } else {
                    let file = File::open(&document.path).await.expect("readable file");
                    Self::drain(file, config, buffers).await
                };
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

    fn rio_worker<'f>(take: impl Fn() -> Option<&'f Document>) -> usize {
        let mut triples = 0;
        while let Some(document) = take() {
            let file = std::fs::File::open(&document.path).expect("readable file");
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
