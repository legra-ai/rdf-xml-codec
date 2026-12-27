//! The XML tokenizer: reads each event in place from the input window and
//! lends it to the caller, so no event is copied before it is handled.
//!
//! The XML grammar pieces come from quick-xml's parsers; this module only
//! finds event boundaries across refills and checks well-formedness that
//! spans events (matching end tags).

mod declaration;
mod doctype;
mod input;
mod mark;
mod open_names;
mod scan;

use std::borrow::Cow;
use std::task::{Context, Poll, ready};

use quick_xml::errors::IllFormedError;
use quick_xml::events::{
    BytesCData, BytesComment, BytesDecl, BytesEnd, BytesPI, BytesRef, BytesStart, BytesText, Event,
};
use quick_xml::parser::{Parser, PiParser};
use rdf_structural_model::DocumentPosition;
use tokio::io::AsyncRead;
use xml_input::Utf8Source;

use self::input::Input;
use self::open_names::OpenNames;
use self::scan::{MAX_SCANNED_EVENT, Scan, Scanner, Token};
use crate::Error;
use crate::budget::MemoryPlan;
use crate::terms::xml_whitespace;

const BYTE_ORDER_MARK: &str = "\u{FEFF}";

/// What the next call must do before scanning.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Step {
    /// Remove a leading byte order mark.
    Begin,
    /// Consume the previous event's bytes, then scan.
    Scan,
    /// Check the XML declaration just lent out, then scan.
    Declared,
    /// Close the empty element just started.
    CloseEmpty,
    /// Forget the empty element just closed, then scan.
    ClosedEmpty,
    Done,
}

pub(crate) struct Tokenizer<R> {
    input: Input<R>,
    scanner: Scanner,
    open: OpenNames,
    step: Step,
    /// Bytes of the event last lent out, consumed on the next call.
    lent: usize,
    max_bytes: usize,
    max_event_bytes: usize,
    /// The offset of the first event, after a byte order mark.
    first: u64,
    /// The encoding name in the XML declaration, once that is consumed.
    // bounded: a part of one event.
    declared: Option<Box<str>>,
}

/// The allocations a tokenizer leaves for the next one, all empty.
#[derive(Default)]
pub(crate) struct TokenizerBuffers {
    // bounded: at most the input share of the memory budget it came from.
    input: Vec<u8>,
    open: OpenNames,
}

impl<R> Tokenizer<R> {
    /// Reads at most `max_bytes` document bytes and `max_event_bytes` per
    /// event, buffering ahead as `memory` plans. No event exceeds
    /// [`MAX_SCANNED_EVENT`], whatever the budget.
    pub(crate) fn new(
        source: Utf8Source<R>,
        memory: MemoryPlan,
        max_bytes: usize,
        max_event_bytes: usize,
        buffers: TokenizerBuffers,
    ) -> Self {
        Self {
            input: Input::new(source, memory, max_bytes as u64, buffers.input),
            scanner: Scanner::new(),
            open: buffers.open,
            step: Step::Begin,
            lent: 0,
            max_bytes,
            max_event_bytes: max_event_bytes.min(MAX_SCANNED_EVENT),
            first: 0,
            declared: None,
        }
    }

    /// The emptied allocations, for another document.
    pub(crate) fn into_buffers(self) -> TokenizerBuffers {
        TokenizerBuffers {
            input: self.input.into_buffer(),
            open: self.open.emptied(),
        }
    }

    /// The text of the event read last.
    #[cfg(feature = "document-writer")]
    pub(crate) fn event_text(&self) -> &str {
        &self.input.window()[..self.lent]
    }

    /// Where the event read last starts, or the next one while it is not
    /// complete.
    pub(crate) fn position(&self) -> DocumentPosition {
        self.input.position()
    }

    /// Make [`Self::position`] cheap for the event read last.
    pub(crate) fn count(&mut self) {
        self.input.count();
    }

    /// The bytes looked at for positions so far.
    #[cfg(test)]
    pub(crate) fn counting_work(&self) -> u64 {
        self.input.counting_work()
    }

    /// The length of the document up to the end of the event read last.
    pub(crate) fn bytes_read(&mut self) -> u64 {
        self.input.offset_after(self.lent)
    }

    /// The document budget's error once the source delivered more than
    /// the budget, which outranks every other outcome of the read.
    fn budgeted<T>(&self, result: Result<T, Error>) -> Result<T, Error> {
        if self.input.over_document_budget() {
            return Err(Error::InputLimit {
                limit: self.max_bytes,
            });
        }
        result
    }
}

impl<R> Tokenizer<R> {
    /// The next XML event, borrowed from the input window until the next
    /// call, or `None` when the window ends before it: [`Self::poll_fill`] then
    /// reads more input. Whitespace-only text is consumed instead of
    /// reported while `ignored` says the caller would ignore this text; it still
    /// counts as its own event against the event budget.
    pub(crate) fn next_event(
        &mut self,
        mut ignored: impl FnMut(&str) -> bool,
    ) -> Result<Option<Event<'_>>, Error> {
        let lent = std::mem::take(&mut self.lent);
        match self.step {
            Step::Begin => {
                let window = self.input.window();
                if window.len() < BYTE_ORDER_MARK.len() && !self.input.exhausted() {
                    return self.budgeted(Ok(None));
                }
                if window.starts_with(BYTE_ORDER_MARK) {
                    self.input.consume(BYTE_ORDER_MARK.len());
                }
                self.first = self.input.offset();
                self.step = Step::Scan;
            }
            Step::Declared => {
                self.step = Step::Scan;
                self.keep_declared_encoding();
                self.check_encoding(lent)?;
                self.input.consume(lent);
            }
            Step::CloseEmpty => {
                // The end is part of the tag that started the element.
                self.lent = lent;
                self.step = Step::ClosedEmpty;
                return Ok(Some(Event::End(BytesEnd::new(self.open.innermost()))));
            }
            Step::ClosedEmpty => {
                self.open.pop();
                self.step = Step::Scan;
                self.input.consume(lent);
            }
            Step::Scan => self.input.consume(lent),
            Step::Done => return Ok(Some(Event::Eof)),
        }
        let (token, len) = loop {
            let skipped = self.whitespace_before_markup();
            if skipped > 0 && ignored(&self.input.window()[..skipped]) {
                self.input.consume(skipped);
            }
            let (token, len) = match self.scan()? {
                Some(scanned) => scanned,
                None => return Ok(None),
            };
            if matches!(token, Token::Text)
                && xml_whitespace(&self.input.window()[..len])
                && ignored(&self.input.window()[..len])
            {
                self.input.consume(len);
                continue;
            }
            break (token, len);
        };
        self.lent = len;
        let text = &self.input.window()[..len];
        Self::event(&mut self.open, &mut self.step, token, text)
            .map(Some)
            .map_err(Error::Xml)
    }

    /// Check that the encoding in the XML declaration, the next `len` bytes,
    /// counts: the source finds it only where the document starts.
    #[cold]
    fn check_encoding(&self, len: usize) -> Result<(), Error> {
        let content = &self.input.window()[2..len - 2];
        let declaration = BytesDecl::from_start(BytesStart::from_content(content, 3));
        let encoding = declaration
            .encoding()
            .transpose()
            .map_err(|_| Error::Syntax("invalid XML encoding declaration"))?;
        if self.input.offset() > self.first
            && encoding.is_some_and(|name| !name.eq_ignore_ascii_case("UTF-8"))
        {
            return Err(Error::Unsupported(
                "an encoding in an XML declaration that does not start the document",
            ));
        }
        Ok(())
    }

    /// The length of the whitespace-only text that starts the window and
    /// ends at markup, when it is a complete event within the event budget;
    /// otherwise zero, and the scanner reads it as any other text.
    #[inline]
    fn whitespace_before_markup(&self) -> usize {
        if !self.scanner.is_idle() {
            return 0;
        }
        let window = self.input.window().as_bytes();
        let bounded = &window[..window.len().min(self.max_event_bytes + 1)];
        for (at, &byte) in bounded.iter().enumerate() {
            match byte {
                b' ' | b'\t' | b'\r' | b'\n' => {}
                b'<' => return at,
                _ => return 0,
            }
        }
        0
    }

    /// Scans the window for a complete event within the event budget;
    /// `None` when it needs more input and the event still fits its budget.
    /// The document budget's error outranks every other outcome.
    #[inline]
    fn scan(&mut self) -> Result<Option<(Token, usize)>, Error> {
        let window = self.input.window();
        let scan = self.scanner.scan(window.as_bytes(), self.input.exhausted());
        if self.input.over_document_budget() {
            return Err(Error::InputLimit {
                limit: self.max_bytes,
            });
        }
        match scan {
            Scan::Event(_, len) if len as usize > self.max_event_bytes => Err(self.event_limit()),
            Scan::Event(token, len) => Ok(Some((token, len as usize))),
            Scan::Incomplete if window.len() > self.max_event_bytes => Err(self.event_limit()),
            Scan::Incomplete => Ok(None),
            Scan::Failed => Err(Error::Xml(self.scanner.take_failure())),
        }
    }

    const fn event_limit(&self) -> Error {
        Error::EventLimit {
            limit: self.max_event_bytes,
        }
    }
}

impl<R: AsyncRead + Unpin> Tokenizer<R> {
    /// Reads more input after the window; a pending poll may be repeated.
    pub(crate) fn poll_fill(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Error>> {
        let filled = ready!(self.input.poll_fill(cx));
        Poll::Ready(self.budgeted(filled))
    }
}

impl<R> Tokenizer<R> {
    /// The event of a scanned token, given the event's text.
    fn event<'t>(
        open: &mut OpenNames,
        step: &mut Step,
        token: Token,
        text: &'t str,
    ) -> Result<Event<'t>, quick_xml::Error> {
        Ok(match token {
            Token::Text => Event::Text(BytesText::from_escaped(text)),
            Token::Reference(name) => Event::GeneralRef(BytesRef::new(name.of(text))),
            Token::Start { name_len, empty } => {
                let content = &text[1..text.len() - if empty { 2 } else { 1 }];
                let name_len = name_len as usize;
                open.push(&content[..name_len]);
                if empty {
                    *step = Step::CloseEmpty;
                }
                Event::Start(BytesStart::from_content(content, name_len))
            }
            Token::End => Event::End(BytesEnd::new(Self::end(open, &text[2..text.len() - 1])?)),
            Token::Instruction => Self::instruction(step, text)?,
            Token::Comment(content) => {
                let content = content.of(text);
                if content.contains("--") {
                    return Err(IllFormedError::DoubleHyphenInComment.into());
                }
                Event::Comment(
                    BytesComment::new(content)
                        .map_err(|_| IllFormedError::DoubleHyphenInComment)?,
                )
            }
            Token::CData(content) => Event::CData(BytesCData::new(content.of(text))),
            Token::DocType(content) => Event::DocType(BytesText::from_escaped(content.of(text))),
            Token::Eof => {
                *step = Step::Done;
                Event::Eof
            }
        })
    }

    /// Checks an end tag against the innermost open element.
    fn end<'t>(open: &mut OpenNames, content: &'t str) -> Result<&'t str, quick_xml::Error> {
        let name = content.trim_end_matches([' ', '\t', '\r', '\n']);
        match open.close(name) {
            Ok(()) => Ok(name),
            Err(None) => Err(IllFormedError::UnmatchedEndTag(name.to_owned()).into()),
            Err(Some(expected)) => Err(IllFormedError::MismatchedEndTag {
                expected,
                found: name.to_owned(),
            }
            .into()),
        }
    }

    /// A processing instruction or the XML declaration.
    #[inline(never)]
    fn instruction<'t>(step: &mut Step, text: &'t str) -> Result<Event<'t>, quick_xml::Error> {
        if text.len() <= 3 {
            return Err(PiParser(false).eof_error(text.as_bytes()).into());
        }
        let content = &text[2..text.len() - 2];
        let bytes = content.as_bytes();
        Ok(
            if bytes.starts_with(b"xml") && bytes.get(3).is_none_or(|b| b.is_ascii_whitespace()) {
                *step = Step::Declared;
                Event::Decl(BytesDecl::from_start(BytesStart::from_content(content, 3)))
            } else {
                Event::PI(BytesPI::new(Cow::Borrowed(content)))
            },
        )
    }
}
