//! What opening a reader costs, apart from any file.

use std::hint::black_box;
use std::time::Instant;

use rdf_xml_codec::{RdfXmlReader, ReaderBuffers};
use tokio::runtime::Builder;

use crate::PeakAllocator;
use crate::corpus::Corpus;
use crate::subjects::Subject;

/// Documents in memory, read one after another.
pub struct Setup {
    documents: Vec<Vec<u8>>,
    repeats: usize,
}

impl Setup {
    /// The same documents as the tiny files, each read `repeats` times.
    pub fn new(repeats: usize) -> Self {
        Self {
            documents: (1..=11).map(Corpus::generate).collect(),
            repeats,
        }
    }

    /// Prints the cost per document up to the first triple and to the end.
    pub fn report(&self, allocator: &PeakAllocator) {
        println!(
            "\nin memory, per document        first triple: ns  allocations   whole: ns  allocations"
        );
        // The other subjects differ only in how they read files.
        for subject in [Subject::New, Subject::Reused, Subject::Rio] {
            let first = match subject {
                // Its callback parser cannot stop at the first triple.
                Subject::Rio => (f64::NAN, f64::NAN),
                _ => self.cost(allocator, subject, true),
            };
            let whole = self.cost(allocator, subject, false);
            println!(
                "{:<28} {:>19.0} {:>12.1} {:>11.0} {:>12.1}",
                subject.label(),
                first.0,
                first.1,
                whole.0,
                whole.1
            );
        }
    }

    /// Best nanoseconds of five rounds, and allocations, per document.
    fn cost(&self, allocator: &PeakAllocator, subject: Subject, first: bool) -> (f64, f64) {
        let documents = (self.documents.len() * self.repeats) as f64;
        let before = allocator.allocations();
        self.read(subject, first);
        let allocations = (allocator.allocations() - before) as f64 / documents;
        let best = (0..5)
            .map(|_| {
                let start = Instant::now();
                self.read(subject, first);
                start.elapsed()
            })
            .min()
            .unwrap_or_default();
        (best.as_nanos() as f64 / documents, allocations)
    }

    fn read(&self, subject: Subject, first: bool) {
        let runtime = Builder::new_current_thread().build().expect("a runtime");
        runtime.block_on(async {
            let mut buffers = ReaderBuffers::new();
            for document in (0..self.repeats).flat_map(|_| &self.documents) {
                let document = document.as_slice();
                if subject == Subject::Rio {
                    black_box(Subject::rio(document));
                    continue;
                }
                let config = subject.config(document.len() as u64);
                let used = if first {
                    let mut reader = RdfXmlReader::with_buffers(document, config, buffers);
                    black_box(reader.next_triple().await.expect("valid RDF/XML"));
                    reader.into_buffers()
                } else {
                    Subject::drain(document, config, buffers).await.1
                };
                buffers = match subject {
                    Subject::New => ReaderBuffers::new(),
                    _ => used,
                };
            }
        });
    }
}
