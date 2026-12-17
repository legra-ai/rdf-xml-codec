//! The reader's only input layer: read-ahead buffer, document budget and
//! per-event budget in one type, so the tokenizer's frequent buffer polls
//! cost one call each instead of a chain of wrappers.

use std::io;
use std::pin::Pin;
use std::task::{Context, Poll, ready};

use tokio::io::{AsyncBufRead, AsyncRead, ReadBuf};

/// Buffers a source, stops reading one byte past the document budget, and
/// gives the XML tokenizer at most one configured event's bytes per event.
/// Excess event data produces an error before the tokenizer can accumulate
/// it.
pub(crate) struct EventInput<R> {
    inner: R,
    // bounded: one read-ahead buffer of fixed capacity.
    buffer: Box<[u8]>,
    position: usize,
    filled: usize,
    /// Bytes the source may still deliver: the document budget plus one,
    /// so that an oversized document is detected.
    unread: u64,
    /// Bytes the current event may still consume.
    remaining: usize,
    exceeded: bool,
}

impl<R> EventInput<R> {
    /// Buffers `inner` with `capacity` bytes of read-ahead and reads at most
    /// `max_bytes + 1` bytes from it.
    pub(crate) fn new(inner: R, capacity: usize, max_bytes: u64) -> Self {
        Self {
            inner,
            buffer: vec![0; capacity].into_boxed_slice(),
            position: 0,
            filled: 0,
            unread: max_bytes.saturating_add(1),
            remaining: 0,
            exceeded: false,
        }
    }

    /// Starts an event that may consume at most `limit` bytes.
    pub(crate) fn begin(&mut self, limit: usize) {
        self.remaining = limit;
        self.exceeded = false;
    }

    /// Whether the current event exhausted its budget.
    pub(crate) const fn exceeded(&self) -> bool {
        self.exceeded
    }

    /// Whether the source delivered more than the document budget.
    pub(crate) const fn over_document_budget(&self) -> bool {
        self.unread == 0
    }
}

impl<R: AsyncRead + Unpin> EventInput<R> {
    /// Refills the empty buffer from the source, within the document budget.
    fn poll_refill(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let room = self
            .buffer
            .len()
            .min(usize::try_from(self.unread).unwrap_or(usize::MAX));
        let mut read = ReadBuf::new(&mut self.buffer[..room]);
        ready!(Pin::new(&mut self.inner).poll_read(cx, &mut read))?;
        let count = read.filled().len();
        self.position = 0;
        self.filled = count;
        self.unread -= count as u64;
        Poll::Ready(Ok(()))
    }
}

impl<R: AsyncRead + Unpin> AsyncBufRead for EventInput<R> {
    fn poll_fill_buf(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<&[u8]>> {
        let this = self.get_mut();
        if this.position == this.filled {
            ready!(this.poll_refill(cx))?;
        }
        let available = this.filled - this.position;
        if this.remaining == 0 && available > 0 {
            this.exceeded = true;
            return Poll::Ready(Err(io::Error::other("XML event input budget exhausted")));
        }
        let end = this.position + available.min(this.remaining);
        Poll::Ready(Ok(&this.buffer[this.position..end]))
    }

    fn consume(self: Pin<&mut Self>, amount: usize) {
        let this = self.get_mut();
        this.remaining -= amount;
        this.position += amount;
    }
}

impl<R: AsyncRead + Unpin> AsyncRead for EventInput<R> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if buffer.remaining() == 0 {
            return Poll::Ready(Ok(()));
        }
        let bytes = ready!(self.as_mut().poll_fill_buf(cx))?;
        let count = bytes.len().min(buffer.remaining());
        buffer.put_slice(&bytes[..count]);
        self.consume(count);
        Poll::Ready(Ok(()))
    }
}
