//! Compare RDF/XML reading and writing against every Rust RDF/XML crate.
//!
//! `cargo bench --bench comparison` measures a 20 000-record catalogue:
//! best-of-N wall time and the peak heap growth of one run per subject.
//! Without `--bench` (as under `cargo test --all-targets`) it runs a tiny
//! smoke corpus once. Every subject must produce equivalent output: readers
//! the same triple count, writers documents that read back to it.
//!
//! The `512 B` reader row is this crate with its smallest memory budget. The
//! competitor watch lists it but judges only the default configuration.
//!
//! Not compared: `rdftk_io` (its reader drops nested typed nodes and rejects
//! multi-record documents; its writer scans the whole graph per subject, so
//! the corpus takes minutes), and `rdf-writer-rdfxml` (re-exports the
//! `oxrdfxml` serializer).
//!
//! Environment:
//! * `BENCH_RESULTS=<path>` writes the TSV the competitor watch judges.
//! * `BENCH_SUBJECT=<index>` repeats one subject (see [`Subject::ALL`]) for
//!   a profiler and skips everything else.
//! * `BENCH_REPEATS=<count>` sets how often `BENCH_SUBJECT` repeats (default 50).

mod allocator;
mod corpus;
mod measure;
mod readers;
mod rio_terms;
mod run;
mod sink;
mod subjects;
mod writers;

use allocator::PeakAllocator;

#[global_allocator]
static ALLOCATOR: PeakAllocator = PeakAllocator::new();

fn main() {
    run::Run::from_env().execute(&ALLOCATOR);
}
