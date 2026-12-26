//! The tokenizer's input window: text that the source fills and the
//! tokenizer reads events from in place, within the document budget.
//!
//! The source reads straight into the one buffer the window lives in, and
//! each read is checked as UTF-8 once, as a whole, so events are lent out
//! as text without copying or checking them again.

use std::pin::Pin;
use std::str::Utf8Error;
use std::sync::Arc;
use std::task::{Context, Poll, ready};

use rdf_structural_model::DocumentPosition;
use tokio::io::{AsyncRead, ReadBuf};

use crate::Error;
use crate::budget::MemoryPlan;

/// Buffers a source and reads at most `max_bytes + 1` bytes from it, so an
/// oversized document is detected. The window holds the unread text of the
/// current event. The buffer grows to its planned maximum while reads keep
/// filling it, and beyond that only to hold a longer event. It returns to
/// its planned size at the second fill in a row that no longer needs more.
pub(super) struct Input<R> {
    inner: R,
    // bounded: its planned size or one XML event and one read, capped by
    // the event budget.
    bytes: Vec<u8>,
    /// The document position of the buffer's first byte.
    front: DocumentPosition,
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
    invalid: Option<Utf8Error>,
    /// Bytes the source may still deliver: the document budget plus one.
    unread: u64,
}

impl<R> Input<R> {
    /// Reads into `buffer`, which is empty; unless it has room already, the
    /// first read allocates it. It keeps no more than `memory` plans.
    pub(super) fn new(inner: R, memory: MemoryPlan, max_bytes: u64, mut buffer: Vec<u8>) -> Self {
        buffer.shrink_to(memory.max_input);
        Self {
            inner,
            // A larger buffer left by an earlier document is used in full.
            capacity: memory.first_input.max(buffer.capacity()),
            max_capacity: memory.max_input,
            overgrown: false,
            bytes: buffer,
            front: DocumentPosition::START,
            start: 0,
            checked: 0,
            exhausted: false,
            invalid: None,
            unread: max_bytes.saturating_add(1),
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

    /// The byte offset of the window's first byte.
    pub(super) const fn offset(&self) -> u64 {
        self.front.byte_offset() + self.start as u64
    }

    /// The document position of the window's first byte. Only text that
    /// leaves the buffer is counted on the way, so events carry no position.
    pub(super) fn position(&self) -> DocumentPosition {
        let text = &self.bytes[..self.start];
        let lines = memchr::memchr_iter(b'\n', text).count() as u64;
        DocumentPosition::new(self.offset(), self.front.line().saturating_add(lines))
    }

    /// Whether no byte follows the window. Invalid UTF-8 after the window
    /// is not an end: the next fill reports it.
    pub(super) const fn exhausted(&self) -> bool {
        self.exhausted && self.invalid.is_none()
    }

    #[inline]
    pub(super) const fn consume(&mut self, count: usize) {
        self.start += count;
    }

    /// Undoes the last [`Self::consume`], of `count` bytes.
    #[inline]
    pub(super) const fn give_back(&mut self, count: usize) {
        self.start -= count;
    }

    /// Whether the source delivered more than the document budget.
    pub(super) const fn over_document_budget(&self) -> bool {
        self.unread == 0
    }

    /// Moves the unconsumed bytes to the front of the buffer and makes
    /// room for one read. A buffer beyond its planned size survives one fill
    /// that does not need it, so that long events with little between them
    /// do not reallocate it each time.
    fn make_room(&mut self) {
        if self.start > 0 {
            self.front = self.position();
            self.bytes.copy_within(self.start.., 0);
            self.bytes.truncate(self.bytes.len() - self.start);
            self.checked -= self.start;
            self.start = 0;
        }
        let overgrown = self.bytes.len() >= self.capacity;
        if !overgrown && !self.overgrown && self.bytes.capacity() > self.capacity {
            self.bytes.shrink_to(self.capacity);
        }
        self.overgrown = overgrown;
        let wanted = self.capacity.max(self.bytes.len() + 1);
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
                    self.invalid = Some(error);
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
        if let Some(error) = self.invalid {
            return Poll::Ready(Err(Error::Xml(error.into())));
        }
        self.make_room();
        let spare = self.bytes.spare_capacity_mut();
        let room = spare
            .len()
            .min(usize::try_from(self.unread).unwrap_or(usize::MAX));
        if room == 0 {
            self.exhausted = true;
            return Poll::Ready(Ok(()));
        }
        let mut read = ReadBuf::uninit(&mut spare[..room]);
        if let Err(error) = ready!(Pin::new(&mut self.inner).poll_read(cx, &mut read)) {
            return Poll::Ready(Err(Error::Io(Arc::new(error))));
        }
        let count = read.filled().len();
        // SAFETY: the source initialized the first `count` spare bytes.
        unsafe { self.bytes.set_len(self.bytes.len() + count) };
        self.unread -= count as u64;
        if count == room && self.capacity < self.max_capacity {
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
