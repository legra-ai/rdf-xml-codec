//! Finds the extent of the next XML event in the input window. The scan
//! resumes where it stopped when an event continues past the window.

use memchr::memmem;
use quick_xml::errors::{IllFormedError, SyntaxError};
use quick_xml::parser::{ElementParser, Parser, PiParser};

/// The longest event the scanner reports: offsets within an event are
/// 32-bit, so a scan result fits in two registers.
pub(super) const MAX_SCANNED_EVENT: usize = u32::MAX as usize - 1;

/// Part of an event's text, as offsets from the event's start.
#[derive(Clone, Copy, Debug)]
pub(super) struct Span {
    start: u32,
    end: u32,
}

impl Span {
    /// The span from `start` to `end`; an event longer than
    /// [`MAX_SCANNED_EVENT`] is refused before any span of it is read.
    const fn new(start: usize, end: usize) -> Self {
        Self {
            start: saturate(start),
            end: saturate(end),
        }
    }

    /// The spanned part of the event's `text`.
    #[inline]
    pub(super) fn of(self, text: &str) -> &str {
        &text[self.start as usize..self.end as usize]
    }
}

/// `value` as 32 bits, saturating; every value above [`MAX_SCANNED_EVENT`]
/// marks an over-long event.
const fn saturate(value: usize) -> u32 {
    if value > u32::MAX as usize {
        u32::MAX
    } else {
        value as u32
    }
}

/// The kind and content of one complete event, as spans of the event.
#[derive(Clone, Copy, Debug)]
pub(super) enum Token {
    Text,
    Reference(Span),
    Start { name_len: u32, empty: bool },
    End,
    Instruction,
    Comment(Span),
    CData(Span),
    DocType(Span),
    Eof,
}

/// The outcome of scanning the window once, small enough to return in
/// registers: a failure leaves its error with the scanner.
#[derive(Clone, Copy)]
pub(super) enum Scan {
    /// A complete event of the given length, saturated to 32 bits.
    Event(Token, u32),
    /// The event continues past the window.
    Incomplete,
    /// The window holds no well-formed event; see [`Scanner::take_failure`].
    Failed,
}

impl Scan {
    /// A complete event of `len` bytes.
    const fn event(token: Token, len: usize) -> Self {
        Self::Event(token, saturate(len))
    }
}

/// The event being scanned, with the state carried across refills.
#[derive(Clone, Copy)]
enum Pending {
    None,
    Text,
    Reference,
    Start(ElementParser),
    End(ElementParser),
    Instruction(PiParser),
    Comment,
    CData,
    DocType,
}

/// Scans one event at a time from the start of the window.
pub(super) struct Scanner {
    pending: Pending,
    /// Bytes of the pending event already scanned.
    scanned: usize,
    /// Why the last scan failed.
    failure: Option<quick_xml::Error>,
}

/// A section between fixed delimiters.
struct Delimited {
    open: &'static [u8],
    close: &'static [u8],
    unclosed: SyntaxError,
    token: fn(Span) -> Token,
}

const COMMENT: Delimited = Delimited {
    open: b"<!--",
    close: b"-->",
    unclosed: SyntaxError::UnclosedComment,
    token: Token::Comment,
};

const CDATA: Delimited = Delimited {
    open: b"<![CDATA[",
    close: b"]]>",
    unclosed: SyntaxError::UnclosedCData,
    token: Token::CData,
};
const DOCTYPE_OPEN: &[u8] = b"<!DOCTYPE";

impl Scanner {
    pub(super) const fn new() -> Self {
        Self {
            pending: Pending::None,
            scanned: 0,
            failure: None,
        }
    }

    /// Whether no event is partly scanned, so the window starts an event.
    #[inline]
    pub(super) const fn is_idle(&self) -> bool {
        matches!(self.pending, Pending::None)
    }

    /// Scans the event at the start of `window`; `last` tells whether any
    /// byte may follow the window.
    #[inline]
    pub(super) fn scan(&mut self, window: &[u8], last: bool) -> Scan {
        match self.try_scan(window, last) {
            Ok(scan) => scan,
            Err(error) => {
                self.failure = Some(error);
                Scan::Failed
            }
        }
    }

    /// Why the last scan reported [`Scan::Failed`].
    pub(super) fn take_failure(&mut self) -> quick_xml::Error {
        self.failure
            .take()
            .expect("a failed scan records its error")
    }

    #[inline]
    fn try_scan(&mut self, window: &[u8], last: bool) -> Result<Scan, quick_xml::Error> {
        if let Pending::None = self.pending {
            match Self::classify(window, last)? {
                Some(pending) => {
                    self.pending = pending;
                    self.scanned = usize::from(!matches!(pending, Pending::Text));
                }
                None if window.is_empty() && last => return Ok(Scan::Event(Token::Eof, 0)),
                None => return Ok(Scan::Incomplete),
            }
        }
        let scan = self.resume(window, last)?;
        match scan {
            Scan::Event(..) => self.pending = Pending::None,
            Scan::Incomplete | Scan::Failed => self.scanned = self.scanned.max(window.len()),
        }
        Ok(scan)
    }

    /// The kind of event at the start of the window, once enough bytes
    /// decide it.
    fn classify(window: &[u8], last: bool) -> Result<Option<Pending>, quick_xml::Error> {
        let Some(&first) = window.first() else {
            return Ok(None);
        };
        Ok(Some(match first {
            b'<' => match (window.get(1), window.get(2)) {
                (None, _) if last => return Err(SyntaxError::UnclosedTag.into()),
                (None, _) => return Ok(None),
                (Some(b'/'), _) => Pending::End(ElementParser::Outside),
                (Some(b'?'), _) => Pending::Instruction(PiParser(false)),
                (Some(b'!'), None) if last => {
                    return Err(SyntaxError::InvalidBangMarkup.into());
                }
                (Some(b'!'), None) => return Ok(None),
                (Some(b'!'), Some(b'[')) => Pending::CData,
                (Some(b'!'), Some(b'-')) => Pending::Comment,
                (Some(b'!'), Some(b'D' | b'd')) => Pending::DocType,
                (Some(b'!'), Some(_)) => return Err(SyntaxError::InvalidBangMarkup.into()),
                (Some(_), _) => Pending::Start(ElementParser::Outside),
            },
            b'&' => Pending::Reference,
            _ => Pending::Text,
        }))
    }

    fn resume(&mut self, window: &[u8], last: bool) -> Result<Scan, quick_xml::Error> {
        let from = self.scanned;
        match &mut self.pending {
            Pending::None => unreachable!("an event is pending"),
            Pending::Text => Ok(match memchr::memchr2(b'<', b'&', &window[from..]) {
                Some(at) => Scan::event(Token::Text, from + at),
                None if last => Scan::event(Token::Text, window.len()),
                None => Scan::Incomplete,
            }),
            Pending::Reference => match memchr::memchr3(b';', b'&', b'<', &window[from..]) {
                Some(at) if window[from + at] == b';' => Ok(Scan::event(
                    Token::Reference(Span::new(1, from + at)),
                    from + at + 1,
                )),
                None if !last => Ok(Scan::Incomplete),
                _ => Err(IllFormedError::UnclosedReference.into()),
            },
            Pending::Start(parser) => match parser.feed(&window[from..]) {
                Some(at) => {
                    let len = from + at + 1;
                    let empty = window[..len].ends_with(b"/>");
                    let content = &window[1..len - if empty { 2 } else { 1 }];
                    let name_len = saturate(Self::name_len(content));
                    Ok(Scan::event(Token::Start { name_len, empty }, len))
                }
                None => Self::unclosed(*parser, window, last),
            },
            // As in the XML parser itself, an end tag ends at its first `>`.
            Pending::End(parser) => match memchr::memchr(b'>', &window[from..]) {
                Some(at) => Ok(Scan::event(Token::End, from + at + 1)),
                None => Self::unclosed(*parser, window, last),
            },
            Pending::Instruction(parser) => match parser.feed(&window[from..]) {
                Some(at) => Ok(Scan::event(Token::Instruction, from + at + 1)),
                None => Self::unclosed(*parser, window, last),
            },
            Pending::Comment => Self::delimited(window, last, from, &COMMENT),
            Pending::CData => Self::delimited(window, last, from, &CDATA),
            Pending::DocType => Self::doctype(window, last),
        }
    }

    /// The length of the element name that starts `content`: the bytes
    /// before its first whitespace, found eight bytes at a time. Names hold
    /// no byte below `!`, so the first such byte ends the name when it is
    /// whitespace; any other control is left to the XML parser's own rule.
    fn name_len(content: &[u8]) -> usize {
        const LOWS: u64 = u64::from_le_bytes([0x21; 8]);
        const HIGHS: u64 = u64::from_le_bytes([0x80; 8]);
        let (words, _) = content.as_chunks::<8>();
        let mut low = None;
        for (index, word) in words.iter().enumerate() {
            let value = u64::from_le_bytes(*word);
            let hits = value.wrapping_sub(LOWS) & !value & HIGHS;
            if hits != 0 {
                low = Some(index * 8 + hits.trailing_zeros() as usize / 8);
                break;
            }
        }
        let low = low.unwrap_or_else(|| {
            let from = words.len() * 8;
            content[from..]
                .iter()
                .position(|&byte| byte < 0x21)
                .map_or(content.len(), |at| from + at)
        });
        match content.get(low) {
            Some(b' ' | b'\t' | b'\n' | b'\r') | None => low,
            Some(_) => quick_xml::utils::name_len(content),
        }
    }

    fn unclosed<P: Parser>(parser: P, window: &[u8], last: bool) -> Result<Scan, quick_xml::Error> {
        if last {
            Err(parser.eof_error(window).into())
        } else {
            Ok(Scan::Incomplete)
        }
    }

    /// A comment or CDATA section: its opening, content and first closing
    /// delimiter.
    fn delimited(
        window: &[u8],
        last: bool,
        from: usize,
        section: &Delimited,
    ) -> Result<Scan, quick_xml::Error> {
        let (open, close) = (section.open, section.close);
        let known = window.len().min(open.len());
        if window[..known] != open[..known] {
            return Err(section.unclosed.into());
        }
        let search = from.saturating_sub(close.len() - 1).max(open.len());
        match window
            .get(search..)
            .and_then(|rest| memmem::find(rest, close))
        {
            Some(at) => {
                let end = search + at;
                Ok(Scan::event(
                    (section.token)(Span::new(open.len(), end)),
                    end + close.len(),
                ))
            }
            None if last => Err(section.unclosed.into()),
            None => Ok(Scan::Incomplete),
        }
    }

    /// A document type declaration, delimited by quick-xml's own DTD scan.
    /// It occurs at most once, so rescanning it after a refill costs little.
    fn doctype(window: &[u8], last: bool) -> Result<Scan, quick_xml::Error> {
        let known = window.len().min(DOCTYPE_OPEN.len());
        if !window[..known].eq_ignore_ascii_case(&DOCTYPE_OPEN[..known]) {
            return Err(SyntaxError::UnclosedDoctype.into());
        }
        let mut reader = quick_xml::Reader::from_reader(window);
        match reader.read_event() {
            Ok(quick_xml::events::Event::DocType(text)) => {
                let content: &str = &text;
                let start = content.as_ptr() as usize - window.as_ptr() as usize;
                let len = usize::try_from(reader.buffer_position()).unwrap_or(usize::MAX);
                Ok(Scan::event(
                    Token::DocType(Span::new(start, start + content.len())),
                    len,
                ))
            }
            Err(quick_xml::Error::Syntax(SyntaxError::UnclosedDoctype)) if !last => {
                Ok(Scan::Incomplete)
            }
            Err(error) => Err(error),
            Ok(_) => Err(SyntaxError::UnclosedDoctype.into()),
        }
    }
}
