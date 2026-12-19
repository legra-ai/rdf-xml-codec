//! Peak heap and best-of-N time of one subject.

use std::fmt;
use std::hint::black_box;
use std::time::{Duration, Instant};

use crate::allocator::PeakAllocator;
use crate::subjects::{Bench, Subject};

/// Best-of-N time and the peak heap growth of one run.
pub struct Measurement {
    subject: Subject,
    best: Duration,
    peak_bytes: usize,
    input_bytes: usize,
    result: usize,
}

impl Measurement {
    /// Header of the human-readable table.
    pub const HEADER: &str =
        "operation subject              best ms     MiB/s   peak heap MiB   triples or bytes";
    /// Header of the `BENCH_RESULTS` TSV.
    pub const TSV_HEADER: &str = "operation\tsubject\tside\tnanos\tpeak_bytes\n";

    /// Measures `subject`: peak heap of one run, then best of `runs` timed runs.
    pub fn take(
        allocator: &PeakAllocator,
        subject: Subject,
        bench: &Bench<'_>,
        input_bytes: usize,
        runs: usize,
    ) -> Self {
        let base = allocator.reset_peak();
        let result = black_box(subject.execute(bench));
        let peak_bytes = allocator.peak().saturating_sub(base);
        let best = (0..runs)
            .map(|_| {
                let start = Instant::now();
                black_box(subject.execute(bench));
                start.elapsed()
            })
            .min()
            .unwrap_or_default();
        Self {
            subject,
            best,
            peak_bytes,
            input_bytes,
            result,
        }
    }

    /// One `BENCH_RESULTS` row.
    pub fn tsv_row(&self) -> String {
        format!(
            "{}\t{}\t{}\t{}\t{}\n",
            self.subject.operation().as_str(),
            self.subject.label(),
            self.subject.side().as_str(),
            self.best.as_nanos(),
            self.peak_bytes,
        )
    }
}

impl fmt::Display for Measurement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let seconds = self.best.as_secs_f64();
        write!(
            f,
            "{:<9} {:<20} {:>9.1} {:>9.1} {:>15.2} {:>18}",
            self.subject.operation().as_str(),
            self.subject.label(),
            seconds * 1e3,
            self.input_bytes as f64 / seconds / (1 << 20) as f64,
            self.peak_bytes as f64 / (1 << 20) as f64,
            self.result,
        )
    }
}
