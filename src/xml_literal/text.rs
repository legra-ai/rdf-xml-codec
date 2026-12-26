//! The canonical text of a fragment, bounded as it grows.

use std::borrow::Cow;

use crate::Error;
use crate::terms::check_text;

/// Where characters are written, which decides the ones that need a
/// reference.
#[derive(Clone, Copy)]
enum Place {
    Content,
    Attribute,
}

impl Place {
    /// The reference that canonical XML writes for `byte`, if it needs one.
    #[inline]
    const fn reference(self, byte: u8) -> Option<&'static str> {
        match (byte, self) {
            (b'&', _) => Some("&amp;"),
            (b'<', _) => Some("&lt;"),
            (b'\r', _) => Some("&#xD;"),
            (b'>', Self::Content) => Some("&gt;"),
            (b'"', Self::Attribute) => Some("&quot;"),
            (b'\t', Self::Attribute) => Some("&#x9;"),
            (b'\n', Self::Attribute) => Some("&#xA;"),
            _ => None,
        }
    }

    /// The first byte of `bytes` that may need a reference, or the end.
    #[inline]
    fn next_special(self, bytes: &[u8]) -> usize {
        match self {
            Self::Content => first_of(bytes, *b"&<>\r"),
            Self::Attribute => first_of(bytes, *b"&<\"\t\n\r"),
        }
    }
}

/// What [`is_plain`] refuses besides controls.
const NOT_PLAIN: [u8; 4] = [0xEF, b'&', b'<', b'>'];

/// The high bit of each zero byte of `value` is set, and perhaps that of a
/// byte above one; the other bits mean nothing.
#[inline]
const fn zero_bytes(value: u64) -> u64 {
    value.wrapping_sub(u64::from_ne_bytes([0x01; 8])) & !value
}

/// Where the first of `wanted` is in `bytes`, or their length; eight bytes
/// are looked at together.
#[inline]
fn first_of<const N: usize>(bytes: &[u8], wanted: [u8; N]) -> usize {
    const HIGHS: u64 = u64::from_le_bytes([0x80; 8]);
    let (words, rest) = bytes.as_chunks::<8>();
    for (index, word) in words.iter().enumerate() {
        let value = u64::from_le_bytes(*word);
        let mut hits = 0;
        for byte in wanted {
            // The lowest marked byte is equal; one above it may not be.
            hits |= zero_bytes(value ^ u64::from_le_bytes([byte; 8]));
        }
        if hits & HIGHS != 0 {
            return index * 8 + (hits & HIGHS).trailing_zeros() as usize / 8;
        }
    }
    rest.iter()
        .position(|byte| wanted.contains(byte))
        .map_or(bytes.len(), |at| words.len() * 8 + at)
}

/// Canonical XML text, refused beyond the limit of each call.
#[derive(Default)]
pub(super) struct CanonicalText {
    // bounded: element-level XML literal canonicalization needs the whole
    // fragment; it is refused beyond the configured literal byte budget.
    text: String,
}

impl CanonicalText {
    pub(super) fn as_str(&self) -> &str {
        &self.text
    }

    pub(super) fn into_string(self) -> String {
        self.text
    }

    /// Append `parts` one after another as they are.
    #[inline]
    pub(super) fn push<const N: usize>(
        &mut self,
        parts: [&str; N],
        limit: usize,
    ) -> Result<(), Error> {
        let added = parts
            .iter()
            .fold(0usize, |sum, part| sum.saturating_add(part.len()));
        if added > limit - self.text.len() {
            return Err(Error::LiteralLimit { limit });
        }
        self.text.reserve(added);
        for part in parts {
            self.text.push_str(part);
        }
        Ok(())
    }

    /// Append character data as the source writes it, without references.
    pub(super) fn character_data(&mut self, raw: &str, limit: usize) -> Result<(), Error> {
        if is_plain(raw) {
            return self.push([raw], limit);
        }
        if raw.contains("]]>") {
            return Err(Error::Syntax("CDATA terminator in XML literal text"));
        }
        self.content(&normalized(raw)?, limit)
    }

    /// Append the characters of a CDATA section.
    pub(super) fn cdata_section(&mut self, raw: &str, limit: usize) -> Result<(), Error> {
        if is_plain(raw) {
            return self.push([raw], limit);
        }
        self.content(&normalized(raw)?, limit)
    }

    /// Append checked characters outside a tag.
    pub(super) fn content(&mut self, text: &str, limit: usize) -> Result<(), Error> {
        self.escaped(text, Place::Content, limit)
    }

    /// Append an attribute or a namespace declaration with the name `name`,
    /// which is given in two parts.
    pub(super) fn attribute(
        &mut self,
        name: [&str; 2],
        value: &str,
        limit: usize,
    ) -> Result<(), Error> {
        self.push([" ", name[0], name[1], "=\""], limit)?;
        self.escaped(value, Place::Attribute, limit)?;
        self.push(["\""], limit)
    }

    /// Append `text` with a reference for each character that needs one in
    /// `place`; the text between them is copied in one piece.
    fn escaped(&mut self, text: &str, place: Place, limit: usize) -> Result<(), Error> {
        let mut rest = text;
        loop {
            let at = place.next_special(rest.as_bytes());
            let Some(reference) = rest
                .as_bytes()
                .get(at)
                .and_then(|&byte| place.reference(byte))
            else {
                return self.push([rest], limit);
            };
            self.push([&rest[..at], reference], limit)?;
            // The special characters are ASCII.
            rest = &rest[at + 1..];
        }
    }
}

/// Whether canonical XML has `raw` as the source writes it, as most text: no
/// special character, no control but `\n`, and no byte that starts a
/// noncharacter. One scan finds that out, eight bytes at a time.
#[inline]
fn is_plain(raw: &str) -> bool {
    const LOWS: u64 = u64::from_ne_bytes([0x7F; 8]);
    const HIGHS: u64 = u64::from_ne_bytes([0x80; 8]);
    const SPACES: u64 = u64::from_ne_bytes([0x20; 8]);
    const LINE_ENDS: u64 = u64::from_ne_bytes([b'\n'; 8]);
    let (words, rest) = raw.as_bytes().as_chunks::<8>();
    let mut hits = 0;
    for word in words {
        let value = u64::from_ne_bytes(*word);
        // Neither mark depends on the byte next to it.
        let not_line_end = ((value ^ LINE_ENDS) & LOWS) + LOWS;
        hits |= !((value | HIGHS) - SPACES) & !value & not_line_end;
        for byte in NOT_PLAIN {
            hits |= zero_bytes(value ^ u64::from_ne_bytes([byte; 8]));
        }
    }
    hits & HIGHS == 0
        && rest
            .iter()
            .all(|byte| (*byte >= 0x20 || *byte == b'\n') && !NOT_PLAIN.contains(byte))
}

/// Text of the source, checked, with `\n` for each line end.
pub(super) fn normalized(text: &str) -> Result<Cow<'_, str>, Error> {
    check_text(text)?;
    if memchr::memchr(b'\r', text.as_bytes()).is_none() {
        return Ok(Cow::Borrowed(text));
    }
    Ok(Cow::Owned(text.replace("\r\n", "\n").replace('\r', "\n")))
}

#[cfg(test)]
mod tests {
    use super::{CanonicalText, NOT_PLAIN, Place, first_of, is_plain};

    /// What each character becomes, one at a time.
    fn expected(text: &str, place: Place) -> String {
        text.chars()
            .map(|c| {
                let reference = u8::try_from(c)
                    .ok()
                    .filter(u8::is_ascii)
                    .and_then(|byte| place.reference(byte));
                reference.map_or_else(|| c.to_string(), ToOwned::to_owned)
            })
            .collect()
    }

    #[test]
    fn a_special_character_is_found_wherever_it_is() {
        for special in "&<>\r\t\n\"".chars() {
            for before in 0..20 {
                for after in 0..20 {
                    let text = format!("{}{special}{}", "é%=".repeat(before), "x!".repeat(after));
                    for place in [Place::Content, Place::Attribute] {
                        let mut written = CanonicalText::default();
                        written.escaped(&text, place, usize::MAX).unwrap();
                        assert_eq!(written.as_str(), expected(&text, place));
                    }
                }
            }
        }
    }

    #[test]
    fn a_byte_next_to_a_special_one_is_not_special() {
        // One more or less than a wanted byte, before and after it.
        let bytes = *b"%''&'%&'&";
        assert_eq!(first_of(&bytes, *b"&"), 3);
        assert_eq!(first_of(&bytes[4..], *b"&"), 2);
        assert_eq!(first_of(&[b'\''; 17], *b"&"), 17);
    }

    #[test]
    fn plain_text_is_known_by_each_of_its_characters() {
        // Each pair of neighbours, in and after a group of eight bytes.
        let characters: Vec<char> = (0..0x100u32)
            .filter_map(char::from_u32)
            .chain(['\u{ffe}', '\u{f000}'])
            .collect();
        for &first in &characters {
            for &second in &characters {
                let pair = format!("{first}{second}");
                let plain = pair
                    .bytes()
                    .all(|byte| (byte >= 0x20 || byte == b'\n') && !NOT_PLAIN.contains(&byte));
                for before in [0, 3, 6] {
                    let text = format!("{}{pair}abcdefg", &"abcdefgh"[..before]);
                    assert_eq!(is_plain(&text), plain, "{text:?}");
                }
            }
        }
    }

    #[test]
    fn a_limit_counts_every_byte() {
        for (text, length) in [("abc", 3), ("a&b", 7), ("a>\u{e9}", 7)] {
            let mut written = CanonicalText::default();
            assert!(written.character_data(text, length - 1).is_err());
            let mut written = CanonicalText::default();
            written.character_data(text, length).unwrap();
            assert_eq!(written.as_str().len(), length);
        }
    }
}
