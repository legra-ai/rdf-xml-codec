//! An output that counts bytes and optionally keeps them.

use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};

use tokio::io::AsyncWrite;

/// Counts written bytes; keeps them only when capturing, so the measured
/// peak heap reflects the writer and not the serialized document.
#[derive(Default)]
pub struct Sink {
    bytes: usize,
    kept: Option<Vec<u8>>,
}

impl Sink {
    /// A sink that only counts.
    pub fn counting() -> Self {
        Self::default()
    }

    /// A sink that keeps the output for validation.
    pub fn capturing() -> Self {
        Self {
            bytes: 0,
            kept: Some(Vec::new()),
        }
    }

    /// Bytes written so far.
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// The kept output, if capturing.
    pub fn into_kept(self) -> Option<Vec<u8>> {
        self.kept
    }

    fn accept(&mut self, buffer: &[u8]) -> usize {
        self.bytes += buffer.len();
        if let Some(kept) = &mut self.kept {
            kept.extend_from_slice(buffer);
        }
        buffer.len()
    }
}

impl io::Write for Sink {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        Ok(self.accept(buffer))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl AsyncWrite for Sink {
    fn poll_write(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buffer: &[u8],
    ) -> Poll<io::Result<usize>> {
        Poll::Ready(Ok(self.accept(buffer)))
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}
