//! One benchmark invocation: validate, then measure or profile.

use std::env;
use std::hint::black_box;
use std::path::PathBuf;

use tokio::runtime::{Builder, Runtime};

use crate::allocator::PeakAllocator;
use crate::corpus::Corpus;
use crate::measure::Measurement;
use crate::readers::Readers;
use crate::sink::Sink;
use crate::subjects::{Bench, Operation, Subject};
use crate::writers::Writers;

/// The invocation's mode, from the command line and environment.
pub struct Run {
    full: bool,
    results: Option<PathBuf>,
    profile: Option<Subject>,
    repeats: usize,
}

impl Run {
    /// Timed runs per subject in a full benchmark.
    const RUNS: usize = 5;
    /// Default repetitions of the profiled subject.
    const PROFILE_REPEATS: usize = 50;

    /// Reads `--bench`, `BENCH_RESULTS`, `BENCH_SUBJECT` and `BENCH_REPEATS`.
    pub fn from_env() -> Self {
        let profile = env::var("BENCH_SUBJECT").ok().map(|index| {
            let index: usize = index.parse().expect("BENCH_SUBJECT is an index");
            Subject::ALL[index]
        });
        let repeats = env::var("BENCH_REPEATS").map_or(Self::PROFILE_REPEATS, |repeats| {
            repeats.parse().expect("BENCH_REPEATS is a count")
        });
        Self {
            full: env::args().any(|argument| argument == "--bench"),
            results: env::var_os("BENCH_RESULTS").map(PathBuf::from),
            profile,
            repeats,
        }
    }

    /// Validates every subject, then profiles or measures.
    pub fn execute(self, allocator: &PeakAllocator) {
        let corpus = Corpus::new(self.full);
        let runtime = Builder::new_current_thread()
            .build()
            .expect("current-thread runtime");
        let readers = Readers::new(&corpus, &runtime);
        let writers = Writers::new(&readers);
        let bench = Bench {
            readers,
            writers,
            runtime: &runtime,
        };
        Self::validate(&bench, &runtime);
        if let Some(subject) = self.profile {
            for _ in 0..self.repeats {
                black_box(subject.execute(&bench));
            }
            return;
        }
        self.measure(allocator, &bench, corpus.text().len());
    }

    fn validate(bench: &Bench<'_>, runtime: &Runtime) {
        let expected = bench.writers.triples();
        for subject in Subject::ALL {
            let triples = match subject.operation() {
                Operation::Read => subject.execute(bench),
                Operation::Write => {
                    let output = subject.write(bench, Sink::capturing()).into_kept();
                    Self::read_back(runtime, &output.expect("captured output"))
                }
            };
            assert_eq!(triples, expected, "{} disagrees", subject.label());
        }
    }

    fn read_back(runtime: &Runtime, document: &[u8]) -> usize {
        runtime.block_on(async {
            let mut parser = oxrdfxml::RdfXmlParser::new().for_tokio_async_reader(document);
            let mut count = 0_usize;
            while let Some(triple) = parser.next().await {
                triple.expect("written RDF/XML reads back");
                count += 1;
            }
            count
        })
    }

    fn measure(&self, allocator: &PeakAllocator, bench: &Bench<'_>, input_bytes: usize) {
        let runs = if self.full { Self::RUNS } else { 1 };
        let mut tsv = String::from(Measurement::TSV_HEADER);
        println!(
            "input: {input_bytes} bytes, {} triples",
            bench.writers.triples()
        );
        println!("{}", Measurement::HEADER);
        for subject in Subject::ALL {
            let measurement = Measurement::take(allocator, subject, bench, input_bytes, runs);
            println!("{measurement}");
            tsv.push_str(&measurement.tsv_row());
        }
        if let Some(path) = &self.results {
            std::fs::write(path, tsv).expect("writable BENCH_RESULTS");
        }
    }
}
