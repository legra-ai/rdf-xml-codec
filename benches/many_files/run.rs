//! One benchmark invocation.

use std::path::Path;
use std::time::Instant;

use crate::allocator::PeakAllocator;
use crate::files::Files;
use crate::setup::Setup;
use crate::subjects::Subject;

/// The size of the generated set and how often it is read.
pub struct Run {
    tiny_files: usize,
    huge_records: usize,
    setup_repeats: usize,
    rounds: usize,
}

impl Run {
    /// The measured set, or a small one that only checks the subjects.
    pub const fn new(full: bool) -> Self {
        if full {
            Self {
                tiny_files: 10_000,
                huge_records: 360_000,
                setup_repeats: 1000,
                rounds: 5,
            }
        } else {
            Self {
                tiny_files: 22,
                huge_records: 500,
                setup_repeats: 1,
                rounds: 1,
            }
        }
    }

    /// Generates the files, reads them every way and prints the results.
    pub fn execute(&self, allocator: &PeakAllocator) {
        let files = Files::generate(self.tiny_files, self.huge_records);
        let workers = std::thread::available_parallelism().map_or(1, usize::from);
        Self::describe("tiny", &files.tiny());
        Self::describe("tiny + huge", &files.mixed());
        println!("files        workers subject                best ms   peak heap KiB");
        for (set, paths) in [("tiny", files.tiny()), ("tiny + huge", files.mixed())] {
            for workers in [1, workers.max(2)] {
                self.compare(allocator, set, &paths, workers);
            }
        }
        Setup::new(self.setup_repeats).report(allocator);
    }

    fn describe(set: &str, files: &[&Path]) {
        let bytes: u64 = files
            .iter()
            .map(|path| path.metadata().expect("a generated file").len())
            .sum();
        println!("{set}: {} files, {bytes} bytes", files.len());
    }

    /// Reads `files` with every subject in turn, so that a change in the
    /// machine's speed meets all of them alike.
    fn compare(&self, allocator: &PeakAllocator, set: &str, files: &[&Path], workers: usize) {
        let mut best = [f64::INFINITY; Subject::ALL.len()];
        let mut peak = [0; Subject::ALL.len()];
        let mut expected = None;
        for _ in 0..self.rounds {
            for (index, subject) in Subject::ALL.into_iter().enumerate() {
                let live = allocator.reset_peak();
                let start = Instant::now();
                let triples = subject.read_files(files, workers);
                best[index] = best[index].min(start.elapsed().as_secs_f64() * 1e3);
                peak[index] = peak[index].max(allocator.peak().saturating_sub(live));
                let label = subject.label();
                assert_eq!(
                    *expected.get_or_insert(triples),
                    triples,
                    "{label} disagrees"
                );
            }
        }
        for (index, subject) in Subject::ALL.into_iter().enumerate() {
            println!(
                "{set:<12} {workers:>7} {:<20} {:>9.1} {:>15.1}",
                subject.label(),
                best[index],
                peak[index] as f64 / 1024.0
            );
        }
    }
}
