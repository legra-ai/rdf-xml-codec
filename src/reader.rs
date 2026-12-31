//! The pull reader: one XML event read per scheduled-triple shortfall.

use std::task::{Context, Poll, ready};

use borrow_or_share::Bos;
use iri_namespace::PrefixLabel;
use iri_rfc3987::IriRef;
use rdf_structural_model::{
    BlankNodeId, BlankNodeLabel, BlankNodeOrigin, DatatypeOrigin, DocumentPosition, Triple,
};
use tokio::io::AsyncRead;
use xml_input::{CharacterEncoding, Utf8Source};

use self::next_triple::Pull;
pub(crate) use self::omissions::Omission;
pub use self::{lent::LentTriple, omissions::Omissions};

use crate::document::{Document, Held, Progress, Pulled};
use crate::tokenizer::Tokenizer;
use crate::{Config, Error, NodeOrdinal, ReaderBuffers};

#[cfg(feature = "document-writer")]
mod commented;
#[cfg(test)]
mod counting;
mod lent;
mod losses;
mod next_triple;
mod omissions;

#[derive(Clone, Copy, Eq, PartialEq)]
enum State {
    Reading,
    Complete,
    Failed,
}

/// Reads XML 1.0 RDF/XML and yields one triple per pull.
///
/// The document is in the encoding of its byte order mark, of
/// [`Config::with_encoding`] or of its XML declaration, or else in UTF-8.
/// Positions count the bytes of the source; the README has the few encodings
/// in which a byte offset is not always exact.
///
/// The input budget includes all XML bytes, before decoding. The tokenizer and
/// decoded literal each have separate budgets, defaulting to 128 KiB and 1 MiB
/// respectively.
/// The element stack is bounded by the configured depth, defaulting to 64.
/// The configured memory budget sizes the input buffer, 4 KiB by default, and
/// with it how far the source is read ahead. The reader reads the next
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
    omissions: Omissions,
    /// Where reading failed on the document itself.
    failed_at: Option<DocumentPosition>,
    /// Set while a call awaits the next XML event; still set on entry only
    /// when that call's future was dropped before the event completed.
    reading: bool,
}

impl<'a> RdfXmlReader<&'a [u8]> {
    /// Read a document that is already decoded, such as a `String`.
    ///
    /// The text is read as what it is, whatever encoding its XML declaration
    /// or [`Config::with_encoding`] names. A byte order mark at its start is
    /// passed. Positions count the bytes of `text`.
    pub fn from_text(text: &'a str, config: Config) -> Self {
        Self::new(
            text.as_bytes(),
            config.with_encoding(CharacterEncoding::UTF_8),
        )
    }
}

impl<R: AsyncRead + Unpin> RdfXmlReader<R> {
    /// Read the bytes of a document as they were stored or sent.
    ///
    /// Do not pass the bytes of text that is already decoded: its XML
    /// declaration still names the old encoding, so the reader decodes it a
    /// second time and gives wrong characters without an error. With
    /// `encoding="ISO-8859-1"`, `é` becomes `Ã©`. Use [`Self::from_text`]
    /// for a `&str`, and for a stream of decoded text
    /// [`Config::with_encoding`] with [`CharacterEncoding::UTF_8`].
    pub fn new(source: R, config: Config) -> Self {
        Self::with_buffers(source, config, ReaderBuffers::new())
    }

    /// Read `source` in the buffers of an earlier reader, which
    /// [`RdfXmlReader::into_buffers`] returned. As for [`Self::new`], these
    /// are the bytes as they were stored or sent.
    pub fn with_buffers(source: R, config: Config, buffers: ReaderBuffers) -> Self {
        // One byte more than allowed shows that a document is too long.
        let limit = (config.max_bytes.get() as u64).saturating_add(1);
        let mut source = Utf8Source::new(source, limit);
        if let Some(encoding) = config.encoding {
            source = source.with_encoding(encoding);
        }
        let source = Tokenizer::new(
            source,
            config.memory_plan(),
            config.max_bytes.get(),
            config.max_event_bytes,
            buffers.tokenizer,
        );
        Self {
            source,
            document: Document::new(config, buffers.document),
            state: State::Reading,
            omissions: Omissions::default(),
            failed_at: None,
            reading: false,
        }
    }

    /// Pull the next triple, or `None` once the document is complete.
    ///
    /// A scheduled triple moves straight from the emission queue to the
    /// caller; only a shortfall reads the next XML event.
    pub fn next_triple(&mut self) -> impl Future<Output = Result<Option<Triple>, Error>> + '_ {
        Pull::new(self)
    }

    /// Lend the next triple, borrowed from the reader until the next pull, or
    /// `None` once the document is complete.
    ///
    /// The terms stay where the reader has them, so a triple costs fewer
    /// allocations than with [`Self::next_triple`]. Both give the same triples
    /// and errors, can be mixed, and treat a dropped call the same.
    pub async fn lend_triple(&mut self) -> Result<Option<LentTriple<'_>>, Error> {
        let held = Pull::<_, Held>::new(self).await?;
        Ok(held.map(|Held| LentTriple::new(&self.document)))
    }

    /// Whether the document labelled `blank`, a node that this reader
    /// returned, or its syntax implied it.
    ///
    /// `rdf:nodeID="x"` is [`BlankNodeOrigin::Labelled`]. A node element
    /// without identifier, `rdf:parseType="Resource"`, property attributes
    /// on an empty property element, a cell of a collection and an annotation
    /// without a name give [`BlankNodeOrigin::Anonymous`]. The reader gives
    /// these a label that no labelled node gets. The answer has no meaning
    /// for a node of another reader or one that was relabelled.
    pub fn blank_node_origin<T>(&self, blank: &BlankNodeId<T>) -> BlankNodeOrigin
    where
        T: Bos<str> + AsRef<str>,
    {
        BlankNodeLabel::origin(blank.label())
    }

    /// Whether the document gave the datatype of the literal in the triple
    /// returned last, or its syntax implied it. `None` without a literal.
    ///
    /// `rdf:datatype` is [`DatatypeOrigin::Written`]. The text of an element
    /// without it, with or without a language or base direction, a property
    /// attribute and `rdf:parseType="Literal"` are
    /// [`DatatypeOrigin::Implied`]. RDF counts a plain string and one of type
    /// `xsd:string` as one term, so the triple itself cannot tell.
    ///
    /// The literal is the object, or the object of the innermost triple term;
    /// a triple has no other. The triples that `rdf:ID` and
    /// `rdf:annotation` add have an answer of their own. If the content of a
    /// triple term states one triple more than once, the first one counts.
    pub const fn datatype_origin(&self) -> Option<DatatypeOrigin> {
        self.document.datatype_origin()
    }

    /// Which top-level node element the triple returned last came from.
    pub const fn node_ordinal(&self) -> NodeOrdinal {
        self.document.node_ordinal()
    }

    /// The prefixes that the document has declared so far, in document
    /// order, each with the namespace it was bound to first.
    ///
    /// A document may bind a prefix again on another element; later bindings
    /// are left to [`Self::prefix_declarations`]. The empty label is the default namespace.
    /// The predeclared `xml` prefix is left out. Nothing is reported unless
    /// [`Config::with_declared_prefixes`] asked for it, and the list is
    /// complete once the reader has returned its last triple.
    pub fn declared_prefixes(
        &self,
    ) -> impl Iterator<Item = (&PrefixLabel<String>, &IriRef<String>)> {
        self.document.declared_prefixes()
    }

    /// Every distinct pair of a prefix and a namespace that the document has
    /// declared so far, in the order of first declaration.
    ///
    /// A prefix that a later element binds to another namespace is reported
    /// with each of them; a pair declared again is not repeated. Namespaces
    /// are compared as written, after entity expansion, and a prefix counts
    /// whether or not a name uses it. The empty label is the default
    /// namespace; `xmlns=""` declares none. As with
    /// [`Self::declared_prefixes`], the predeclared `xml` prefix is left out,
    /// [`Config::with_declared_prefixes`] has to ask for the prefixes, and
    /// the list is complete once the reader has returned its last triple.
    pub fn prefix_declarations(
        &self,
    ) -> impl Iterator<Item = (&PrefixLabel<String>, &IriRef<String>)> {
        self.document.prefix_declarations()
    }

    /// The encoding in which the document is read, whatever its XML
    /// declaration says: [`CharacterEncoding::UTF_8`] with
    /// [`RdfXmlReader::from_text`].
    ///
    /// `None` until it is known. From the first triple on it is, and also
    /// when the reader has returned `None`. UTF-16 has its byte order:
    /// `UTF-16BE` or `UTF-16LE`, never `UTF-16`.
    ///
    /// After an error it is what was known by then. That is `None` for an
    /// unknown name in the XML declaration, unless a byte order mark, the
    /// first bytes of UTF-16 or the caller told the encoding.
    pub fn encoding(&self) -> Option<CharacterEncoding> {
        self.source.encoding()
    }

    /// The encoding that the XML declaration names, as it is written.
    ///
    /// It is also given where it does not count: with
    /// [`RdfXmlReader::from_text`], [`Config::with_encoding`] or a byte order
    /// mark. The name may be unknown or wrong; if the document is refused for
    /// it, it is still given after the error.
    ///
    /// `None` until the declaration has been read, and in a document without
    /// one or without a name in it. As in XML, only what starts the document
    /// is its declaration.
    pub fn declared_encoding(&self) -> Option<&str> {
        self.source.declared_encoding()
    }

    /// Where the triple returned last is in the document: the byte offset and
    /// line of the start of the XML event that completed it.
    ///
    /// For a property with text that is its end tag, and for a type, a
    /// property attribute or `rdf:resource` the start tag it is in. After
    /// the last triple it is the end of the document, and after an error it
    /// is [`Self::error_position`].
    ///
    /// It is worked out when asked for, so reading costs nothing more.
    pub fn position(&self) -> DocumentPosition {
        self.failed_at.unwrap_or_else(|| self.source.position())
    }

    /// Where the document could not be read further: the byte offset and
    /// line of the start of the XML event (tag, text, comment and so on) at
    /// which reading failed.
    ///
    /// `None` until reading fails, and also when that says nothing about the
    /// document: the source failed or a read was cancelled.
    pub const fn error_position(&self) -> Option<DocumentPosition> {
        self.failed_at
    }

    /// The comments and processing instructions so far, which no triple tells
    /// about. All of them are counted once the reader has returned `None`.
    #[must_use]
    pub const fn omissions(&self) -> Omissions {
        self.omissions
    }

    /// Drop the source and all state of its document, finished or not, and
    /// keep the buffers for another document.
    pub fn into_buffers(self) -> ReaderBuffers {
        ReaderBuffers {
            tokenizer: self.source.into_buffers(),
            document: self.document.into_buffers(),
        }
    }

    /// The next result reachable from the input already buffered, or
    /// `Pending` when the input window must be refilled first; no waker is
    /// registered, the caller refills.
    fn poll_buffered<T: Pulled>(&mut self) -> Poll<Result<Option<T>, Error>> {
        loop {
            if self.state == State::Failed {
                return Poll::Ready(Err(Error::Failed));
            }
            if self.reading {
                return Poll::Ready(Err(self.fail(Error::Interrupted)));
            }
            match T::pull(&mut self.document) {
                Ok(Some(pulled)) => return Poll::Ready(Ok(Some(pulled))),
                Ok(None) if self.state == State::Complete => return Poll::Ready(Ok(None)),
                Ok(None) => {}
                Err(error) => return Poll::Ready(Err(self.fail(error))),
            }
            // Events already in the input window are handled without
            // awaiting; only a refill suspends.
            match self.handle_buffered_event() {
                Ok(Some(Progress::Complete)) => self.state = State::Complete,
                Ok(Some(Progress::Reading)) => {}
                Ok(Some(Progress::Omitted(omission))) => {
                    self.source.count();
                    #[cfg(feature = "document-writer")]
                    if let Err(error) = self.keep(omission) {
                        return Poll::Ready(Err(self.fail(error)));
                    }
                    self.omissions.add(omission, self.source.position());
                }
                Ok(Some(Progress::XmlLiteral)) => {
                    self.source.count();
                    self.document.start_xml_literal(self.source.position());
                }
                Ok(None) => return Poll::Pending,
                Err(error) => return Poll::Ready(Err(self.fail(error))),
            }
        }
    }

    /// Refill the input window for the call that found it short.
    fn poll_refill(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Error>> {
        self.reading = true;
        let filled = ready!(self.source.poll_fill(cx));
        self.reading = false;
        Poll::Ready(filled.map_err(|error| self.fail(error)))
    }

    fn fail(&mut self, error: Error) -> Error {
        self.state = State::Failed;
        let error = match error {
            Error::LiteralLimit { .. } => self.document.locate(error, self.source.position()),
            error => error,
        };
        self.failed_at = error.is_in_document().then(|| {
            if error.is_at_start() {
                DocumentPosition::START
            } else {
                self.source.position()
            }
        });
        error
    }

    /// Handles the next event if the input window holds it.
    fn handle_buffered_event(&mut self) -> Result<Option<Progress>, Error> {
        let document = &mut self.document;
        match self.source.next_event(|space| document.skips(space))? {
            Some(event) => {
                let progress = document.handle(event);
                if document.losses.is_unplaced() {
                    self.source.count();
                    document.losses.place(self.source.position());
                }
                let progress = progress?;
                document.check_growth(|| self.source.bytes_read())?;
                Ok(Some(progress))
            }
            None => Ok(None),
        }
    }
}
