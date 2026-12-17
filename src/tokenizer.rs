//! The XML tokenizer: reads each event in place from the input window and
//! lends it to the caller, so no event is copied before it is handled.
//!
//! The XML grammar pieces come from quick-xml's parsers; this module only
//! finds event boundaries across refills and checks well-formedness that
//! spans events (matching end tags).

mod input;
mod open_names;
mod scan;

use std::borrow::Cow;

use quick_xml::errors::IllFormedError;
use quick_xml::events::{
    BytesCData, BytesDecl, BytesEnd, BytesPI, BytesRef, BytesStart, BytesText, Event,
};
use quick_xml::parser::{Parser, PiParser};
use tokio::io::AsyncRead;

use self::input::Input;
use self::open_names::OpenNames;
use self::scan::{Scan, Scanner, Token};
use crate::Error;
use crate::terms::xml_whitespace;

const BYTE_ORDER_MARK: &str = "\u{FEFF}";

/// Whether whitespace-only text events reach the caller.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum Whitespace {
    Reported,
    /// The caller would ignore them; they are consumed while scanning.
    Skipped,
}

impl Whitespace {
    pub(crate) const fn skipped_when(ignored: bool) -> Self {
        if ignored {
            Self::Skipped
        } else {
            Self::Reported
        }
    }
}

/// What the next call must do before scanning.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Step {
    /// Remove a leading byte order mark.
    Begin,
    /// Consume the previous event's bytes, then scan.
    Scan,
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
}

impl<R> Tokenizer<R> {
    /// Reads at most `max_bytes` document bytes and `max_event_bytes` per
    /// event, buffering `capacity` bytes ahead.
    pub(crate) fn new(
        source: R,
        capacity: usize,
        max_bytes: usize,
        max_event_bytes: usize,
    ) -> Self {
        Self {
            input: Input::new(source, capacity, max_bytes as u64),
            scanner: Scanner::new(),
            open: OpenNames::default(),
            step: Step::Begin,
            lent: 0,
            max_bytes,
            max_event_bytes,
        }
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
    /// call, or `None` when the window ends before it: [`Self::fill`] then
    /// reads more input. Skipped whitespace-only text still counts as its
    /// own event against the event budget.
    pub(crate) fn next_event(
        &mut self,
        whitespace: Whitespace,
    ) -> Result<Option<Event<'_>>, Error> {
        self.input.consume(std::mem::take(&mut self.lent));
        match self.step {
            Step::Begin => {
                let window = self.input.window();
                if window.len() < BYTE_ORDER_MARK.len() && !self.input.exhausted() {
                    return self.budgeted(Ok(None));
                }
                if window.starts_with(BYTE_ORDER_MARK) {
                    self.input.consume(BYTE_ORDER_MARK.len());
                }
                self.step = Step::Scan;
            }
            Step::CloseEmpty => {
                self.step = Step::ClosedEmpty;
                return Ok(Some(Event::End(BytesEnd::new(self.open.innermost()))));
            }
            Step::ClosedEmpty => {
                self.open.pop();
                self.step = Step::Scan;
            }
            Step::Scan => {}
            Step::Done => return Ok(Some(Event::Eof)),
        }
        let (token, len) = loop {
            let scanned = self.scan();
            let Some((token, len)) = self.budgeted(scanned)? else {
                return Ok(None);
            };
            if len > self.max_event_bytes {
                return Err(self.event_limit());
            }
            if whitespace == Whitespace::Skipped
                && matches!(token, Token::Text)
                && xml_whitespace(&self.input.window()[..len])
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

    /// Scans the window for a complete event; `None` when it needs more
    /// input and the event still fits its budget.
    fn scan(&mut self) -> Result<Option<(Token, usize)>, Error> {
        let window = self.input.window();
        match self.scanner.scan(window.as_bytes(), self.input.exhausted()) {
            Ok(Scan::Event(token, len)) => Ok(Some((token, len))),
            Ok(Scan::Incomplete) if window.len() > self.max_event_bytes => Err(self.event_limit()),
            Ok(Scan::Incomplete) => Ok(None),
            Err(error) => Err(Error::Xml(error)),
        }
    }

    const fn event_limit(&self) -> Error {
        Error::EventLimit {
            limit: self.max_event_bytes,
        }
    }
}

impl<R: AsyncRead + Unpin> Tokenizer<R> {
    /// Reads more input after the window.
    pub(crate) async fn fill(&mut self) -> Result<(), Error> {
        let filled = self.input.fill().await;
        self.budgeted(filled)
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
            Token::Reference(name) => Event::GeneralRef(BytesRef::new(&text[name])),
            Token::Start { name_len, empty } => {
                let content = &text[1..text.len() - if empty { 2 } else { 1 }];
                open.push(&content[..name_len]);
                if empty {
                    *step = Step::CloseEmpty;
                }
                Event::Start(BytesStart::from_content(content, name_len))
            }
            Token::End => Event::End(BytesEnd::new(Self::end(open, &text[2..text.len() - 1])?)),
            Token::Instruction => Self::instruction(text)?,
            Token::Comment(content) => {
                let content = &text[content];
                if content.contains("--") {
                    return Err(IllFormedError::DoubleHyphenInComment.into());
                }
                Event::Comment(BytesText::from_escaped(content))
            }
            Token::CData(content) => Event::CData(BytesCData::new(&text[content])),
            Token::DocType(content) => Event::DocType(BytesText::from_escaped(&text[content])),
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
    fn instruction(text: &str) -> Result<Event<'_>, quick_xml::Error> {
        if text.len() <= 3 {
            return Err(PiParser(false).eof_error(text.as_bytes()).into());
        }
        let content = &text[2..text.len() - 2];
        let bytes = content.as_bytes();
        Ok(
            if bytes.starts_with(b"xml") && bytes.get(3).is_none_or(|b| b.is_ascii_whitespace()) {
                Event::Decl(BytesDecl::from_start(BytesStart::from_content(content, 3)))
            } else {
                Event::PI(BytesPI::new(Cow::Borrowed(content)))
            },
        )
    }
}
