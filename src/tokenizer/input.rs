//! The tokenizer's input window: text that the source fills and the
//! tokenizer reads events from in place, within the document budget.
//!
//! Each read is checked as UTF-8 once, as a whole, so events are lent out
//! as text without checking every event again.

use std::pin::Pin;
use std::str::Utf8Error;
use std::sync::Arc;
use std::task::{Context, Poll, ready};

use tokio::io::{AsyncRead, ReadBuf};

use crate::Error;

/// The longest incomplete UTF-8 sequence a read can end with.
const MAX_INCOMPLETE: usize = 3;

/// Buffers a source and reads at most `max_bytes + 1` bytes from it, so an
/// oversized document is detected. The window holds the unread text of the
/// current event; it grows only to hold one event.
pub(super) struct Input<R> {
    inner: R,
    // bounded: one read of fixed capacity.
    read: Box<[u8]>,
    /// Bytes at the start of `read` that end in an incomplete character.
    carried: usize,
    // bounded: grows only to hold one XML event, capped by the event budget.
    text: String,
    start: usize,
    exhausted: bool,
    /// Invalid UTF-8 that ends the text, reported when an event reaches it.
    invalid: Option<Utf8Error>,
    /// Bytes the source may still deliver: the document budget plus one.
    unread: u64,
}

impl<R> Input<R> {
    /// Reads `capacity` bytes at a time; the window starts with room for
    /// an unread event's remainder and one read.
    pub(super) fn new(inner: R, capacity: usize, max_bytes: u64) -> Self {
        let capacity = capacity.max(MAX_INCOMPLETE + 1);
        Self {
            inner,
            read: vec![0; capacity].into_boxed_slice(),
            carried: 0,
            text: String::with_capacity(2 * capacity),
            start: 0,
            exhausted: false,
            invalid: None,
            unread: max_bytes.saturating_add(1),
        }
    }

    /// The buffered text not yet consumed.
    pub(super) fn window(&self) -> &str {
        &self.text[self.start..]
    }

    /// Whether no byte follows the window. Invalid UTF-8 after the window
    /// is not an end: the next fill reports it.
    pub(super) const fn exhausted(&self) -> bool {
        self.exhausted && self.invalid.is_none()
    }

    pub(super) fn consume(&mut self, count: usize) {
        self.start += count;
    }

    /// Whether the source delivered more than the document budget.
    pub(super) const fn over_document_budget(&self) -> bool {
        self.unread == 0
    }

    /// Appends the complete characters of `bytes[..len]`, carrying an
    /// incomplete last character to the next read.
    fn decode(&mut self, len: usize) {
        match str::from_utf8(&self.read[..len]) {
            Ok(text) => {
                self.text.push_str(text);
                self.carried = 0;
            }
            Err(error) => {
                let valid = error.valid_up_to();
                if let Ok(text) = str::from_utf8(&self.read[..valid]) {
                    self.text.push_str(text);
                }
                if error.error_len().is_some() || self.exhausted {
                    self.invalid = Some(error);
                    self.exhausted = true;
                    self.carried = 0;
                } else {
                    self.read.copy_within(valid..len, 0);
                    self.carried = len - valid;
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
        if self.start > 0 {
            self.text.drain(..self.start);
            self.start = 0;
        }
        let room = (self.read.len() - self.carried)
            .min(usize::try_from(self.unread).unwrap_or(usize::MAX));
        if room == 0 {
            self.exhausted = true;
            return Poll::Ready(Ok(()));
        }
        let mut read = ReadBuf::new(&mut self.read[self.carried..self.carried + room]);
        if let Err(error) = ready!(Pin::new(&mut self.inner).poll_read(cx, &mut read)) {
            return Poll::Ready(Err(Error::Io(Arc::new(error))));
        }
        let count = read.filled().len();
        self.unread -= count as u64;
        if count == 0 {
            self.exhausted = true;
        }
        self.decode(self.carried + count);
        Poll::Ready(Ok(()))
    }
}
