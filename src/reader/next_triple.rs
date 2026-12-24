//! The future of one pull.

use std::marker::PhantomData;
use std::pin::Pin;
use std::task::{Context, Poll, ready};

use tokio::io::AsyncRead;

use super::RdfXmlReader;
use crate::Error;
use crate::document::Pulled;

/// Pulls one triple: results reachable from buffered input are returned
/// from the first poll; a shortfall polls one refill of the input window
/// until it completes, then continues.
///
/// While a refill is pending the reader records a read in flight. Polling
/// the same future again resumes that refill; dropping the future leaves
/// the record, so the reader's next call reports the interrupted read.
pub(super) struct Pull<'r, R, T> {
    reader: &'r mut RdfXmlReader<R>,
    refilling: bool,
    pulled: PhantomData<fn() -> T>,
}

impl<'r, R: AsyncRead + Unpin, T: Pulled> Pull<'r, R, T> {
    pub(super) fn new(reader: &'r mut RdfXmlReader<R>) -> Self {
        reader.document.release();
        Self {
            reader,
            refilling: false,
            pulled: PhantomData,
        }
    }
}

impl<R: AsyncRead + Unpin, T: Pulled> Future for Pull<'_, R, T> {
    type Output = Result<Option<T>, Error>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        loop {
            if this.refilling {
                let filled = ready!(this.reader.poll_refill(cx));
                this.refilling = false;
                if let Err(error) = filled {
                    return Poll::Ready(Err(error));
                }
            }
            if let Poll::Ready(result) = this.reader.poll_buffered() {
                return Poll::Ready(result);
            }
            this.refilling = true;
        }
    }
}
