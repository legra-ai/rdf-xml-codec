//! The future of one [`RdfXmlReader::next_triple`] call.

use std::pin::Pin;
use std::task::{Context, Poll, ready};

use rdf_structural_model::Triple;
use tokio::io::AsyncRead;

use super::RdfXmlReader;
use crate::Error;

/// Pulls one triple: results reachable from buffered input are returned
/// from the first poll; a shortfall polls one refill of the input window
/// until it completes, then continues.
///
/// While a refill is pending the reader records a read in flight. Polling
/// the same future again resumes that refill; dropping the future leaves
/// the record, so the reader's next call reports the interrupted read.
pub(super) struct NextTriple<'r, R> {
    reader: &'r mut RdfXmlReader<R>,
    refilling: bool,
}

impl<'r, R> NextTriple<'r, R> {
    pub(super) const fn new(reader: &'r mut RdfXmlReader<R>) -> Self {
        Self {
            reader,
            refilling: false,
        }
    }
}

impl<R: AsyncRead + Unpin> Future for NextTriple<'_, R> {
    type Output = Result<Option<Triple>, Error>;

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
