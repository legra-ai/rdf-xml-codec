//! The pull reader: one XML event read per scheduled-triple shortfall.

use quick_xml::Reader;
use rdf_structural_model::Triple;
use tokio::io::{AsyncRead, AsyncReadExt, BufReader, Take};

use crate::document::{Document, Progress};
use crate::event_input::EventInput;
use crate::{Config, Error};

/// The source may read ahead by at most one buffer of this size.
const READ_AHEAD_BYTES: usize = 8192;

type Source<R> = Reader<EventInput<BufReader<Take<R>>>>;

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
/// The source may read ahead by one 8 KiB buffer. The reader reads the next
/// XML event only when the caller pulls and no completed triple is pending,
/// so a caller that stops pulling stops reading.
///
/// After an error the reader yields [`Error::Failed`].
///
/// Cancellation: dropping a pending [`RdfXmlReader::next_triple`] future while
/// it awaits input can discard bytes the XML tokenizer already consumed, and
/// the tokenizer cannot resume a partially read event. The reader records
/// every read in flight; the next call after a dropped read returns
/// [`Error::Interrupted`] instead of continuing from a damaged position, and
/// later calls return [`Error::Failed`]. Dropping a call that returned, or
/// that only yielded an already scheduled triple, loses nothing.
pub struct RdfXmlReader<R> {
    source: Source<R>,
    // bounded: the bytes of one XML event, capped by the per-event input budget.
    buffer: Vec<u8>,
    document: Document,
    state: State,
    /// Set while a call awaits the next XML event; still set on entry only
    /// when that call's future was dropped before the event completed.
    reading: bool,
}

impl<R: AsyncRead + Unpin> RdfXmlReader<R> {
    pub fn new(source: R, config: Config) -> Self {
        let limit = config.max_bytes.get() as u64;
        let mut source = Reader::from_reader(EventInput::new(BufReader::with_capacity(
            READ_AHEAD_BYTES,
            source.take(limit.saturating_add(1)),
        )));
        source.config_mut().expand_empty_elements = true;
        source.config_mut().check_comments = true;
        Self {
            source,
            buffer: Vec::new(),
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
            self.reading = true;
            let progress = self.read_event().await;
            self.reading = false;
            match progress {
                Ok(Progress::Complete) => self.state = State::Complete,
                Ok(Progress::Reading) => {}
                Err(error) => return Err(self.fail(error)),
            }
        }
    }

    fn fail(&mut self, error: Error) -> Error {
        self.state = State::Failed;
        error
    }

    async fn read_event(&mut self) -> Result<Progress, Error> {
        let limit = self.document.config.max_bytes.get();
        let max_event_bytes = self.document.config.max_event_bytes;
        self.buffer.clear();
        self.source.get_mut().begin(max_event_bytes);
        let event = self.source.read_event_into_async(&mut self.buffer).await;
        if self.source.buffer_position() > limit as u64
            || self.source.get_ref().inner().get_ref().limit() == 0
        {
            return Err(Error::InputLimit { limit });
        }
        if self.source.get_ref().exceeded() {
            return Err(Error::EventLimit {
                limit: max_event_bytes,
            });
        }
        let event = event.map_err(|error| match error {
            quick_xml::Error::Io(error) => Error::Io(error),
            error => Error::Xml(error),
        })?;
        self.document.handle(event)
    }
}
