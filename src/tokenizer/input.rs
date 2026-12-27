//! The tokenizer's input window: text that the source fills and the
//! tokenizer reads events from in place, within the document budget.
//!
//! The source reads straight into the one buffer the window lives in, and
//! each read is checked as UTF-8 once, as a whole, so events are lent out
//! as text without copying or checking them again.

use std::task::{Context, Poll, ready};

use rdf_structural_model::DocumentPosition;
use tokio::io::{AsyncRead, ReadBuf};
use xml_input::{CharacterEncoding, EncodingError, Utf8Source};

use super::mark::Mark;
use crate::Error;
use crate::budget::MemoryPlan;

/// The most consumed text that is left uncounted, so that a position asked
/// for without moving the mark costs little.
const UNCOUNTED: usize = 4096;

/// Buffers a source as UTF-8. The window holds the unread text of the
/// current event. The buffer grows to its planned maximum while reads keep
/// filling it, and beyond that only to hold a longer event. It returns to
/// its planned size at the second fill in a row that no longer needs more.
pub(super) struct Input<R> {
    inner: Utf8Source<R>,
    // bounded: its planned size or one XML event and one read, capped by
    // the event budget.
    bytes: Vec<u8>,
    /// How far positions are counted, never beyond `start`.
    mark: Mark,
    /// The window starts here.
    start: usize,
    /// `bytes[..checked]` is valid UTF-8; the bytes after it end in an
    /// incomplete character that the next read completes.
    checked: usize,
    /// The buffer's planned size now.
    capacity: usize,
    /// The planned size up to which full reads double `capacity`.
    max_capacity: usize,
    /// Whether an event needed more than the planned size at the last fill.
    overgrown: bool,
    exhausted: bool,
    /// Invalid UTF-8 that ends the text, reported when an event reaches it.
    invalid: Option<EncodingError>,
    /// The document budget in bytes of the source.
    max_bytes: u64,
    over_budget: bool,
}

impl<R> Input<R> {
    /// Reads into `buffer`, which is empty; unless it has room already, the
    /// first read allocates it. It keeps no more than `memory` plans.
    pub(super) fn new(
        inner: Utf8Source<R>,
        memory: MemoryPlan,
        max_bytes: u64,
        mut buffer: Vec<u8>,
    ) -> Self {
        buffer.shrink_to(memory.max_input);
        Self {
            inner,
            // A larger buffer left by an earlier document is used in full.
            capacity: memory.first_input.max(buffer.capacity()),
            max_capacity: memory.max_input,
            overgrown: false,
            bytes: buffer,
            mark: Mark::new(),
            start: 0,
            checked: 0,
            exhausted: false,
            invalid: None,
            max_bytes,
            over_budget: false,
        }
    }

    /// The emptied buffer, no larger than its planned size.
    pub(super) fn into_buffer(mut self) -> Vec<u8> {
        self.bytes.clear();
        self.bytes.shrink_to(self.capacity);
        self.bytes
    }

    /// The buffered text not yet consumed.
    #[inline]
    pub(super) fn window(&self) -> &str {
        let checked = &self.bytes[self.start..self.checked];
        // SAFETY: `decode` advances `checked` only over bytes that
        // `str::from_utf8` accepted, and `start` only moves over whole
        // events, which end on character boundaries.
        unsafe { str::from_utf8_unchecked(checked) }
    }

    /// What the text comes from.
    pub(super) const fn source(&self) -> &Utf8Source<R> {
        &self.inner
    }

    /// The byte offset in the document of the window's first byte.
    pub(super) fn offset(&self) -> u64 {
        self.mark.offset_of(&self.inner, &self.bytes, self.start)
    }

    /// The byte offset in the document of what follows the next `len` bytes
    /// of the window.
    pub(super) fn offset_after(&mut self, len: usize) -> u64 {
        self.count();
        self.mark
            .offset_of(&self.inner, &self.bytes, self.start + len)
    }

    /// Whether the source delivered more than the document budget.
    #[inline]
    pub(super) const fn over_document_budget(&self) -> bool {
        self.over_budget
    }

    /// The document position of the window's first byte. Text is counted in
    /// blocks on the way, so events carry no position.
    pub(super) fn position(&self) -> DocumentPosition {
        self.mark.position_of(&self.inner, &self.bytes, self.start)
    }

    /// Count up to the window, so that a position there costs nothing.
    #[cold]
    pub(super) fn count(&mut self) {
        self.mark.advance(&self.inner, &self.bytes, self.start);
    }

    /// The bytes looked at for positions so far.
    #[cfg(test)]
    pub(super) fn counting_work(&self) -> u64 {
        self.mark.work()
    }

    /// Whether no byte follows the window. Invalid UTF-8 after the window
    /// is not an end: the next fill reports it.
    pub(super) const fn exhausted(&self) -> bool {
        self.exhausted && self.invalid.is_none()
    }

    #[inline]
    pub(super) fn consume(&mut self, count: usize) {
        self.start += count;
        if self.start - self.mark.at() > UNCOUNTED {
            self.count();
        }
    }

    /// Moves the unconsumed bytes to the front of the buffer and makes
    /// room for one read. A buffer beyond its planned size survives one fill
    /// that does not need it, so that long events with little between them
    /// do not reallocate it each time.
    fn make_room(&mut self) {
        if self.start > 0 {
            self.count();
            self.mark.moved_to_front();
            self.bytes.copy_within(self.start.., 0);
            self.bytes.truncate(self.bytes.len() - self.start);
            self.checked -= self.start;
            self.start = 0;
        }
        // The room for one read.
        let needed = self.inner.needed_room();
        let overgrown = self.bytes.len() + needed > self.capacity;
        if !overgrown && !self.overgrown && self.bytes.capacity() > self.capacity {
            self.bytes.shrink_to(self.capacity);
        }
        self.overgrown = overgrown;
        let wanted = self.capacity.max(self.bytes.len() + needed);
        if self.bytes.capacity() < wanted {
            // Grows to its planned size, then by the unread event's length.
            self.bytes
                .reserve_exact(wanted.max(2 * self.bytes.len()) - self.bytes.len());
        }
    }

    /// Checks the bytes after `checked`, keeping an incomplete last
    /// character for the next read.
    fn decode(&mut self) {
        match str::from_utf8(&self.bytes[self.checked..]) {
            Ok(_) => self.checked = self.bytes.len(),
            Err(error) => {
                self.checked += error.valid_up_to();
                if error.error_len().is_some() || self.exhausted {
                    // Text that needed decoding is never wrong here, so a
                    // byte of the buffer is a byte of the document.
                    let place = self
                        .mark
                        .position()
                        .after(&self.bytes[self.mark.at()..self.checked]);
                    self.invalid = Some(EncodingError::Malformed {
                        encoding: CharacterEncoding::UTF_8,
                        byte_offset: place.byte_offset(),
                        line: place.line(),
                    });
                    self.exhausted = true;
                }
            }
        }
    }
}

impl<R: AsyncRead + Unpin> Input<R> {
    /// Reads more text after the window. Every poll starts from the same
    /// state until the read completes, so a pending poll may be repeated.
    pub(super) fn poll_fill(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Error>> {
        if let Some(error) = &self.invalid {
            return Poll::Ready(Err(error.clone().into()));
        }
        self.make_room();
        let spare = self.bytes.spare_capacity_mut();
        let room = spare.len();
        let mut read = ReadBuf::uninit(spare);
        ready!(self.inner.poll_read(cx, &mut read))?;
        let count = read.filled().len();
        self.over_budget = self.inner.bytes_read() > self.max_bytes;
        // SAFETY: the source initialized the first `count` spare bytes.
        unsafe { self.bytes.set_len(self.bytes.len() + count) };
        // A document that is decoded fills at least this much with ASCII.
        let is_decoded = self.inner.needed_room() > 1;
        let full = count == room || is_decoded && count >= room / 4;
        if full && self.capacity < self.max_capacity {
            // The source may have had more to give.
            self.capacity = (2 * self.capacity).min(self.max_capacity);
        }
        if count == 0 {
            self.exhausted = true;
        }
        self.decode();
        Poll::Ready(Ok(()))
    }
}
