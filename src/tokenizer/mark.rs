//! The place in the document that an input buffer is counted up to.

use rdf_structural_model::DocumentPosition;
use xml_input::Utf8Source;

/// The document position of one byte of the buffer. It only moves forward, so
/// that asking for positions counts each byte once, however long the buffer is
/// and however often it is asked.
pub(super) struct Mark {
    /// The index of the byte in the buffer.
    at: usize,
    position: DocumentPosition,
    /// The bytes looked at so far.
    #[cfg(test)]
    work: std::sync::atomic::AtomicU64,
}

impl Mark {
    /// The first byte of the document, at the front of its buffer.
    pub(super) const fn new() -> Self {
        Self {
            at: 0,
            position: DocumentPosition::START,
            #[cfg(test)]
            work: std::sync::atomic::AtomicU64::new(0),
        }
    }

    /// The index of the marked byte in the buffer.
    #[inline]
    pub(super) const fn at(&self) -> usize {
        self.at
    }

    /// The document position of the marked byte.
    pub(super) const fn position(&self) -> DocumentPosition {
        self.position
    }

    /// The byte offset in the document of byte `to` of `buffer`, which does
    /// not stand before the marked one.
    pub(super) fn offset_of<R>(&self, source: &Utf8Source<R>, buffer: &[u8], to: usize) -> u64 {
        let text = &buffer[self.at..to];
        #[cfg(test)]
        self.work
            .fetch_add(text.len() as u64, std::sync::atomic::Ordering::Relaxed);
        self.position.byte_offset() + source.source_len(text)
    }

    /// As [`Self::offset_of`], with the line.
    pub(super) fn position_of<R>(
        &self,
        source: &Utf8Source<R>,
        buffer: &[u8],
        to: usize,
    ) -> DocumentPosition {
        let lines = memchr::memchr_iter(b'\n', &buffer[self.at..to]).count() as u64;
        DocumentPosition::new(
            self.offset_of(source, buffer, to),
            self.position.line().saturating_add(lines),
        )
    }

    /// Move to byte `to` of `buffer`.
    pub(super) fn advance<R>(&mut self, source: &Utf8Source<R>, buffer: &[u8], to: usize) {
        self.position = self.position_of(source, buffer, to);
        self.at = to;
    }

    /// The marked byte moved to the front of the buffer.
    pub(super) const fn moved_to_front(&mut self) {
        self.at = 0;
    }

    /// The bytes looked at so far.
    #[cfg(test)]
    pub(super) fn work(&self) -> u64 {
        self.work.load(std::sync::atomic::Ordering::Relaxed)
    }
}
