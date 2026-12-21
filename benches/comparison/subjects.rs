//! The benchmarked subjects: every reader and writer, ours and competitors'.

use std::hint::black_box;

use rdf_xml_codec::Config;
use tokio::runtime::Runtime;

use crate::readers::Readers;
use crate::sink::Sink;
use crate::writers::Writers;

/// Which implementation a subject runs.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// This crate as configured by default.
    Ours,
    /// This crate configured otherwise: reported, never judged.
    Variant,
    /// A competitor crate.
    Competitor,
}

impl Side {
    /// The TSV spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ours => "ours",
            Self::Variant => "variant",
            Self::Competitor => "competitor",
        }
    }
}

/// Comparable subjects share an operation.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    /// RDF/XML document to triples.
    Read,
    /// Triples to an RDF/XML document.
    Write,
}

impl Operation {
    /// The TSV spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
        }
    }
}

/// One benchmarked implementation of one operation.
#[derive(Clone, Copy)]
pub enum Subject {
    /// Reads through the named crate.
    Read(Crate),
    /// Writes through the named crate.
    Write(Crate),
}

/// The crates under comparison.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Crate {
    /// `rdf-xml-codec`.
    Ours,
    /// `rdf-xml-codec` with the smallest memory budget.
    OursMinimum,
    /// `oxrdfxml`.
    Oxrdfxml,
    /// `oxixml-rdfxml`.
    Oxixml,
    /// `rio_xml`.
    Rio,
    /// `sophia_xml`.
    Sophia,
    /// RDF.rs `rdf-reader-rdfxml` (its writer re-exports `oxrdfxml`).
    RdfRs,
}

impl Crate {
    fn label(self) -> &'static str {
        match self {
            Self::Ours => "rdf-xml-codec",
            Self::OursMinimum => "rdf-xml-codec, 512 B",
            Self::Oxrdfxml => "oxrdfxml",
            Self::Oxixml => "oxixml-rdfxml",
            Self::Rio => "rio_xml",
            Self::Sophia => "sophia_xml",
            Self::RdfRs => "rdf-reader-rdfxml",
        }
    }
}

/// Everything a subject needs to run.
pub struct Bench<'a> {
    /// Readers over the corpus.
    pub readers: Readers<'a>,
    /// Writer inputs collected from the corpus.
    pub writers: Writers,
    /// The current-thread runtime for async APIs.
    pub runtime: &'a Runtime,
}

impl Subject {
    /// Every subject, in report order.
    pub const ALL: [Self; 12] = [
        Self::Read(Crate::Ours),
        Self::Read(Crate::OursMinimum),
        Self::Read(Crate::Oxrdfxml),
        Self::Read(Crate::Oxixml),
        Self::Read(Crate::Rio),
        Self::Read(Crate::Sophia),
        Self::Read(Crate::RdfRs),
        Self::Write(Crate::Ours),
        Self::Write(Crate::Oxrdfxml),
        Self::Write(Crate::Oxixml),
        Self::Write(Crate::Rio),
        Self::Write(Crate::Sophia),
    ];

    /// The crate this subject runs.
    pub fn label(self) -> &'static str {
        self.krate().label()
    }

    /// The comparison group.
    pub fn operation(self) -> Operation {
        match self {
            Self::Read(_) => Operation::Read,
            Self::Write(_) => Operation::Write,
        }
    }

    /// Ours or a competitor.
    pub fn side(self) -> Side {
        match self.krate() {
            Crate::Ours => Side::Ours,
            Crate::OursMinimum => Side::Variant,
            _ => Side::Competitor,
        }
    }

    fn krate(self) -> Crate {
        match self {
            Self::Read(krate) | Self::Write(krate) => krate,
        }
    }

    /// Runs once: triples read, or bytes written.
    pub fn execute(self, bench: &Bench<'_>) -> usize {
        match self {
            Self::Read(krate) => Self::read(krate, &bench.readers),
            Self::Write(_) => self.write(bench, Sink::counting()).bytes(),
        }
    }

    /// Writes into `sink`; panics for readers.
    pub fn write(self, bench: &Bench<'_>, sink: Sink) -> Sink {
        let Self::Write(krate) = self else {
            panic!("{} is not a writer", self.label());
        };
        let writers = &bench.writers;
        match krate {
            Crate::Ours => writers.ours(bench.runtime, sink),
            Crate::Oxrdfxml => writers.oxrdfxml(bench.runtime, sink),
            Crate::Oxixml => writers.oxixml(bench.runtime, sink),
            Crate::Rio => writers.rio(sink),
            Crate::Sophia => writers.sophia(sink),
            Crate::OursMinimum => unreachable!("the memory budget is the reader's"),
            Crate::RdfRs => unreachable!("rdf-writer-rdfxml re-exports oxrdfxml"),
        }
    }

    fn read(krate: Crate, readers: &Readers<'_>) -> usize {
        let mut count = 0_usize;
        match krate {
            Crate::Ours => readers.ours(Config::DEFAULT_MEMORY_BUDGET, |triple| {
                Self::tally(&mut count, triple);
            }),
            Crate::OursMinimum => readers.ours(Config::MINIMUM_MEMORY_BUDGET, |triple| {
                Self::tally(&mut count, triple);
            }),
            Crate::Oxrdfxml => readers.oxrdfxml(|triple| Self::tally(&mut count, triple)),
            Crate::Oxixml => readers.oxixml(|triple| Self::tally(&mut count, triple)),
            Crate::Sophia => readers.sophia(|triple| Self::tally(&mut count, triple)),
            Crate::Rio => count = readers.rio(),
            Crate::RdfRs => count = readers.rdf_rs(),
        }
        count
    }

    fn tally<T>(count: &mut usize, triple: T) {
        black_box(triple);
        *count += 1;
    }
}
