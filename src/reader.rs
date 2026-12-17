//! The pull reader: one XML event read per scheduled-triple shortfall.

use rdf_structural_model::Triple;
use tokio::io::AsyncRead;

use crate::document::{Document, Progress};
use crate::tokenizer::{Tokenizer, Whitespace};
use crate::{Config, Error};

/// The source may read ahead by at most one read of this size.
const READ_AHEAD_BYTES: usize = 4096;

#[derive(Clone, Copy, Eq, PartialEq)]
enum State {
    Reading,
    Complete,
    Failed,
}

/// Reads UTF-8 XML 1.0 RDF/XML and yields one triple per pull.
///
/// The input budget includes all XML bytes. The tokenizer and decoded literal
/// each have separate budgets, defaulting to 128 KiB and 1 MiB respectively.
/// The element stack is bounded by the configured depth, defaulting to 64.
/// The source may read ahead by one 4 KiB read. The reader reads the next
/// XML event only when the caller pulls and no completed triple is pending,
/// so a caller that stops pulling stops reading.
///
/// After an error the reader yields [`Error::Failed`].
///
/// Cancellation: the reader does not resume a read whose
/// [`RdfXmlReader::next_triple`] future was dropped while it awaited input.
/// It records every read in flight; the next call after a dropped read
/// returns [`Error::Interrupted`], and later calls return [`Error::Failed`]. Dropping a call that returned, or
/// that only yielded an already scheduled triple, loses nothing.
pub struct RdfXmlReader<R> {
    source: Tokenizer<R>,
    document: Document,
    state: State,
    /// Set while a call awaits the next XML event; still set on entry only
    /// when that call's future was dropped before the event completed.
    reading: bool,
}

impl<R: AsyncRead + Unpin> RdfXmlReader<R> {
    pub fn new(source: R, config: Config) -> Self {
        let source = Tokenizer::new(
            source,
            READ_AHEAD_BYTES,
            config.max_bytes.get(),
            config.max_event_bytes,
        );
        Self {
            source,
            document: Document::new(config),
            state: State::Reading,
            reading: false,
        }
    }

    /// Pull the next triple, or `None` once the document is complete.
    ///
    /// A scheduled triple moves straight from the emission queue to the
    /// caller; only a shortfall reads the next XML event.
    pub async fn next_triple(&mut self) -> Result<Option<Triple>, Error> {
        loop {
            if self.state == State::Failed {
                return Err(Error::Failed);
            }
            if self.reading {
                return Err(self.fail(Error::Interrupted));
            }
            match self.document.next_triple() {
                Ok(Some(triple)) => return Ok(Some(triple)),
                Ok(None) if self.state == State::Complete => return Ok(None),
                Ok(None) => {}
                Err(error) => return Err(self.fail(error)),
            }
            // Events already in the input window are handled without
            // awaiting; only a refill suspends.
            match self.handle_buffered_event() {
                Ok(Some(Progress::Complete)) => self.state = State::Complete,
                Ok(Some(Progress::Reading)) => {}
                Ok(None) => {
                    self.reading = true;
                    let filled = self.source.fill().await;
                    self.reading = false;
                    if let Err(error) = filled {
                        return Err(self.fail(error));
                    }
                }
                Err(error) => return Err(self.fail(error)),
            }
        }
    }

    fn fail(&mut self, error: Error) -> Error {
        self.state = State::Failed;
        error
    }

    /// Handles the next event if the input window holds it.
    fn handle_buffered_event(&mut self) -> Result<Option<Progress>, Error> {
        let skip = Whitespace::skipped_when(self.document.ignores_whitespace());
        match self.source.next_event(skip)? {
            Some(event) => self.document.handle(event).map(Some),
            None => Ok(None),
        }
    }
}
