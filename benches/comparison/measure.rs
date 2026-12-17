//! Peak-heap accounting and best-of-N timing.

use std::alloc::{GlobalAlloc, Layout, System};
use std::fmt;
use std::hint::black_box;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::subjects::{Bench, Subject};

/// System allocator that tracks live and peak heap bytes.
pub struct PeakAllocator {
    live: AtomicUsize,
    peak: AtomicUsize,
}

impl PeakAllocator {
    /// A fresh allocator with zeroed counters.
    pub const fn new() -> Self {
        Self {
            live: AtomicUsize::new(0),
            peak: AtomicUsize::new(0),
        }
    }

    fn reset_peak(&self) -> usize {
        let live = self.live.load(Ordering::SeqCst);
        self.peak.store(live, Ordering::SeqCst);
        live
    }

    fn peak(&self) -> usize {
        self.peak.load(Ordering::SeqCst)
    }

    fn grow(&self, bytes: usize) {
        let live = self.live.fetch_add(bytes, Ordering::Relaxed) + bytes;
        self.peak.fetch_max(live, Ordering::Relaxed);
    }

    fn shrink(&self, bytes: usize) {
        self.live.fetch_sub(bytes, Ordering::Relaxed);
    }
}

// SAFETY: every call delegates to `System` with the caller's layout.
unsafe impl GlobalAlloc for PeakAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: forwarded unchanged.
        let pointer = unsafe { System.alloc(layout) };
        if !pointer.is_null() {
            self.grow(layout.size());
        }
        pointer
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        // SAFETY: forwarded unchanged.
        unsafe { System.dealloc(pointer, layout) };
        self.shrink(layout.size());
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // SAFETY: forwarded unchanged.
        let moved = unsafe { System.realloc(pointer, layout, size) };
        if !moved.is_null() {
            if size > layout.size() {
                self.grow(size - layout.size());
            } else {
                self.shrink(layout.size() - size);
            }
        }
        moved
    }
}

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
