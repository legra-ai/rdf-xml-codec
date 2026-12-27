//! [`Escape`] — text and attribute values with character references.

use std::fmt::Write as _;

use memchr::memchr3;
use rdf_canonical_form::{InvisibleCharacter, InvisibleCharacters};

use super::Form1Error;

/// Where a text stands in the document.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Place {
    /// Between the tags of an element.
    Content,
    /// Between the quotation marks of an attribute.
    Attribute,
}

/// Writes a text so that a reader gives back the same one, and with the
/// characters that nobody sees as numbers.
pub(super) struct Escape<'t> {
    text: &'t str,
    place: Place,
    /// The next character of markup.
    markup: Option<usize>,
    /// The next character that nobody sees.
    invisible: Option<(usize, InvisibleCharacter)>,
}

impl<'t> Escape<'t> {
    /// `text`, as it is written in `place`.
    pub(super) fn text(text: &'t str, place: Place) -> Result<String, Form1Error> {
        if Self::has_noncharacter(text) {
            return Err(Self::refused(text));
        }
        let escape = Self {
            text,
            place,
            markup: place.markup_from(text, 0),
            invisible: InvisibleCharacters::first_in(text),
        };
        escape.written()
    }

    /// Copies what lies between two characters that need a look at once.
    fn written(mut self) -> Result<String, Form1Error> {
        let mut out = String::with_capacity(self.text.len());
        let mut start = 0;
        loop {
            let invisible = self.invisible.map(|(at, _)| at);
            let Some(at) = self.markup.into_iter().chain(invisible).min() else {
                break;
            };
            out.push_str(&self.text[start..at]);
            if let Some((_, character)) = self.invisible.filter(|(found, _)| *found == at) {
                self.push_invisible(&mut out, character.get())?;
                start = at + character.get().len_utf8();
                let next = InvisibleCharacters::first_in(&self.text[start..]);
                self.invisible = next.map(|(at, character)| (start + at, character));
            } else {
                out.push_str(match self.text.as_bytes()[at] {
                    b'&' => "&amp;",
                    b'<' => "&lt;",
                    b'>' => "&gt;",
                    _ => "&quot;",
                });
                start = at + 1;
                self.markup = self.place.markup_from(self.text, start);
            }
        }
        out.push_str(&self.text[start..]);
        Ok(out)
    }

    fn push_invisible(&self, out: &mut String, character: char) -> Result<(), Form1Error> {
        match character {
            '\t' | '\n' => out.push(character),
            _ if Self::is_refused(character) => return Err(Self::refused(self.text)),
            _ => {
                let _ = write!(out, "&#x{:X};", u32::from(character));
            }
        }
        Ok(())
    }

    /// Whether XML 1.0 has no place for `character`, not even as a number.
    const fn is_refused(character: char) -> bool {
        matches!(
            character,
            '\0'..='\u{8}' | '\u{B}' | '\u{C}' | '\u{E}'..='\u{1F}' | '\u{FFFE}' | '\u{FFFF}'
        )
    }

    /// Whether `text` has U+FFFE or U+FFFF, which are EF BF BE and EF BF BF
    /// in UTF-8. The list of invisible characters does not have them.
    fn has_noncharacter(text: &str) -> bool {
        memchr::memchr_iter(0xEF, text.as_bytes())
            .any(|at| matches!(text.as_bytes()[at + 1..], [0xBF, 0xBE | 0xBF, ..]))
    }

    /// The error for the first character of `text` that XML does not have.
    #[cold]
    fn refused(text: &str) -> Form1Error {
        let first = text.chars().find(|character| Self::is_refused(*character));
        Form1Error::Character {
            character: first.unwrap_or_default(),
            text: text.to_owned(),
        }
    }
}

impl Place {
    /// The first character of markup in `text` from `start` on.
    fn markup_from(self, text: &str, start: usize) -> Option<usize> {
        let rest = &text.as_bytes()[start..];
        let found = match self {
            Self::Content => memchr3(b'&', b'<', b'>', rest),
            Self::Attribute => rest
                .iter()
                .position(|byte| matches!(byte, b'&' | b'<' | b'>' | b'"')),
        };
        found.map(|at| start + at)
    }
}

#[cfg(test)]
mod tests;
