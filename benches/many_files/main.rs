//! Read many tiny RDF/XML files, alone and beside one huge file.
//!
//! `cargo bench --bench many_files` generates 10 000 files of about 1 to
//! 10 KB and one of about 300 MB in the temporary directory, removes them
//! afterwards, and compares this crate's reader with `rio_xml`. Without
//! `--bench` a small set is read once.
//!
//! Every subject opens, reads and closes each file itself. This crate reads
//! through `tokio::fs`, one task per worker thread; `rio_xml`, which only
//! has a blocking API, reads through `std::fs`, one thread per worker. The
//! workers take the next unread file from one shared list.
//!
//! * `new` opens a reader per file with the default budget.
//! * `reused` hands each worker's buffers from file to file.
//! * `reused+hint` also asks for the file's length, passes it as the length
//!   hint, and has a 64 KiB budget, so that a huge file may use more.
//! * `in memory` rows read the same documents without any file, which shows
//!   what opening a reader costs.

#[path = "../comparison/allocator.rs"]
mod allocator;
#[expect(dead_code, reason = "the comparison benchmark uses the rest")]
#[path = "../comparison/corpus.rs"]
mod corpus;
mod files;
mod run;
mod setup;
mod subjects;

use allocator::PeakAllocator;

#[global_allocator]
static ALLOCATOR: PeakAllocator = PeakAllocator::new();

fn main() {
    let full = std::env::args().any(|argument| argument == "--bench");
    run::Run::new(full).execute(&ALLOCATOR);
}
