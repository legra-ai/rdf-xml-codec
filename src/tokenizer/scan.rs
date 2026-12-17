//! Finds the extent of the next XML event in the input window. The scan
//! resumes where it stopped when an event continues past the window.

use std::ops::Range;

use memchr::memmem;
use quick_xml::errors::{IllFormedError, SyntaxError};
use quick_xml::parser::{ElementParser, Parser, PiParser};

/// The kind and content of one complete event, as ranges of the window.
#[derive(Clone, Debug)]
pub(super) enum Token {
    Text,
    Reference(Range<usize>),
    Start { name_len: usize, empty: bool },
    End,
    Instruction,
    Comment(Range<usize>),
    CData(Range<usize>),
    DocType(Range<usize>),
    Eof,
}

/// The outcome of scanning the window once.
pub(super) enum Scan {
    /// A complete event of the given length.
    Event(Token, usize),
    /// The event continues past the window.
    Incomplete,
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
}

/// A section between fixed delimiters.
struct Delimited {
    open: &'static [u8],
    close: &'static [u8],
    unclosed: SyntaxError,
    token: fn(Range<usize>) -> Token,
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
        }
    }

    /// Scans the event at the start of `window`; `last` tells whether any
    /// byte may follow the window.
    #[inline]
    pub(super) fn scan(&mut self, window: &[u8], last: bool) -> Result<Scan, quick_xml::Error> {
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
            Scan::Incomplete => self.scanned = self.scanned.max(window.len()),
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
                Some(at) => Scan::Event(Token::Text, from + at),
                None if last => Scan::Event(Token::Text, window.len()),
                None => Scan::Incomplete,
            }),
            Pending::Reference => match memchr::memchr3(b';', b'&', b'<', &window[from..]) {
                Some(at) if window[from + at] == b';' => {
                    Ok(Scan::Event(Token::Reference(1..from + at), from + at + 1))
                }
                None if !last => Ok(Scan::Incomplete),
                _ => Err(IllFormedError::UnclosedReference.into()),
            },
            Pending::Start(parser) => match parser.feed(&window[from..]) {
                Some(at) => {
                    let len = from + at + 1;
                    let empty = window[..len].ends_with(b"/>");
                    let content = &window[1..len - if empty { 2 } else { 1 }];
                    let name_len = Self::name_len(content);
                    Ok(Scan::Event(Token::Start { name_len, empty }, len))
                }
                None => Self::unclosed(*parser, window, last),
            },
            // As in the XML parser itself, an end tag ends at its first `>`.
            Pending::End(parser) => match memchr::memchr(b'>', &window[from..]) {
                Some(at) => Ok(Scan::Event(Token::End, from + at + 1)),
                None => Self::unclosed(*parser, window, last),
            },
            Pending::Instruction(parser) => match parser.feed(&window[from..]) {
                Some(at) => Ok(Scan::Event(Token::Instruction, from + at + 1)),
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
                Ok(Scan::Event(
                    (section.token)(open.len()..end),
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
                Ok(Scan::Event(
                    Token::DocType(start..start + content.len()),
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
