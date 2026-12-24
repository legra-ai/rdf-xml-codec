//! XML text escapes, as rdf-toolkit writes them.

use super::DocumentError;

/// Escapes for element content and attribute values alike.
pub(super) struct Escape;

impl Escape {
    /// Append `text` to `out`.
    pub(super) fn append(out: &mut String, text: &str) -> Result<(), DocumentError> {
        // ASCII without anything special is the common case.
        let is_plain = |byte: &u8| {
            matches!(byte, b' '..=b'~' | b'\n' | b'\t')
                && !matches!(byte, b'&' | b'<' | b'>' | b'"' | b'\'')
        };
        let plain = text
            .as_bytes()
            .iter()
            .position(|byte| !is_plain(byte))
            .unwrap_or(text.len());
        out.push_str(&text[..plain]);
        for character in text[plain..].chars() {
            match character {
                '&' => out.push_str("&amp;"),
                '<' => out.push_str("&lt;"),
                '>' => out.push_str("&gt;"),
                '"' => out.push_str("&quot;"),
                '\'' => out.push_str("&apos;"),
                // The control characters that XML 1.0 discourages, but not
                // U+0085.
                '\u{7F}'..='\u{84}' | '\u{86}'..='\u{9F}' => {
                    out.push_str("&#");
                    out.push_str(&u32::from(character).to_string());
                    out.push(';');
                }
                '\t' | '\n' | '\r' => out.push(character),
                '\0'..='\u{1F}' | '\u{FFFE}' | '\u{FFFF}' => {
                    let text = text.to_owned();
                    return Err(DocumentError::Character { character, text });
                }
                _ => out.push(character),
            }
        }
        Ok(())
    }
}
