//! Attributes of one start tag, split from its raw text in one pass.

use std::borrow::Cow;

use quick_xml::events::attributes::Attribute;
use quick_xml::name::QName;

use crate::Error;

/// Splits `name="value"` pairs from the attribute text of a start tag.
///
/// It accepts exactly what the XML parser's own attribute iterator accepts
/// with its duplicate checks off: names end at whitespace or `=`, values
/// are quoted, and an attribute without `=` or quotes is refused. Names and
/// values are borrowed; values are found with a single byte search.
pub(crate) struct AttributeLexer<'e> {
    text: &'e str,
    at: usize,
}

impl<'e> AttributeLexer<'e> {
    pub(crate) const fn new(text: &'e str) -> Self {
        Self { text, at: 0 }
    }

    /// The offset of the first non-whitespace byte at or after `from`.
    fn skip_whitespace(&self, from: usize) -> Option<usize> {
        self.text.as_bytes()[from..]
            .iter()
            .position(|&byte| !is_whitespace(byte))
            .map(|offset| from + offset)
    }

    /// The next attribute starting at `start`, its first name byte.
    fn attribute(&mut self, start: usize) -> Result<Attribute<'e>, Error> {
        let bytes = self.text.as_bytes();
        let name_end = bytes[start..]
            .iter()
            .position(|&byte| byte == b'=' || is_whitespace(byte))
            .map_or(bytes.len(), |offset| start + offset);
        let equals = self.skip_whitespace(name_end).ok_or_else(invalid)?;
        if bytes[equals] != b'=' {
            return Err(invalid());
        }
        let open = self.skip_whitespace(equals + 1).ok_or_else(invalid)?;
        let quote = bytes[open];
        if quote != b'"' && quote != b'\'' {
            return Err(invalid());
        }
        let close = memchr::memchr(quote, &bytes[open + 1..]).ok_or_else(invalid)? + open + 1;
        self.at = close + 1;
        Ok(Attribute {
            key: QName(&self.text[start..name_end]),
            value: Cow::Borrowed(&self.text[open + 1..close]),
        })
    }
}

impl<'e> Iterator for AttributeLexer<'e> {
    type Item = Result<Attribute<'e>, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        let Some(start) = self.skip_whitespace(self.at) else {
            self.at = self.text.len();
            return None;
        };
        let attribute = self.attribute(start);
        if attribute.is_err() {
            self.at = self.text.len();
        }
        Some(attribute)
    }
}

const fn is_whitespace(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r')
}

#[cold]
const fn invalid() -> Error {
    Error::Syntax("invalid attribute")
}
