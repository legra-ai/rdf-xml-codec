//! [`Xml`] — indented lines of XML.

use std::fmt::Write as _;

use rdf_canonical_form::Comment;

use super::{Form1Error, Form1Writer};

/// Writes lines with four spaces per level.
#[derive(Debug, Default)]
pub(super) struct Xml {
    text: String,
    level: usize,
    // bounded: `Form1Writer::MAX_DEPTH` names.
    open: Vec<Open>,
}

#[derive(Debug)]
struct Open {
    name: String,
    /// The level of its start tag.
    level: usize,
}

impl Xml {
    const INDENT: usize = 4;

    pub(super) fn line(&mut self, markup: &str) {
        let indent = Self::INDENT * self.level;
        self.text.extend(std::iter::repeat_n(' ', indent));
        self.text.push_str(markup);
        self.text.push('\n');
    }

    /// Write a comment on lines of its own. All its lines get the indentation
    /// of the first.
    pub(super) fn comment(&mut self, comment: &Comment) -> Result<(), Form1Error> {
        let markup = Self::comment_markup(comment)?;
        let mut lines = markup.split('\n');
        self.line(lines.next().unwrap_or_default());
        for line in lines {
            if line.is_empty() {
                self.blank_line();
            } else {
                self.line(line);
            }
        }
        Ok(())
    }

    /// Put a comment of one line at the end of the last line.
    pub(super) fn comment_beside(&mut self, comment: &Comment) -> Result<(), Form1Error> {
        let markup = Self::comment_markup(comment)?;
        self.text.truncate(self.text.trim_end_matches('\n').len());
        self.text.extend([" ", &markup, "\n"]);
        Ok(())
    }

    fn comment_markup(comment: &Comment) -> Result<String, Form1Error> {
        let text = comment.text();
        if Form1Writer::accepts_comment(text) {
            Ok(["<!--", text, "-->"].concat())
        } else {
            let text = text.to_owned();
            Err(Form1Error::Comment { text })
        }
    }

    pub(super) fn blank_line(&mut self) {
        self.text.push('\n');
    }

    pub(super) const fn set_level(&mut self, level: usize) {
        self.level = level;
    }

    /// Start the element `name` with the start tag `tag`. Its content is
    /// indented.
    pub(super) fn start(&mut self, tag: &str, name: String) -> Result<(), Form1Error> {
        self.start_level(tag, name)?;
        self.level += 1;
        Ok(())
    }

    /// Start an element with content at the same level.
    pub(super) fn start_level(&mut self, tag: &str, name: String) -> Result<(), Form1Error> {
        // The root is open as well.
        let limit = Form1Writer::MAX_DEPTH;
        if self.open.len() + 2 > limit {
            return Err(Form1Error::Depth { limit });
        }
        self.line(&format!("<{tag}>"));
        let level = self.level;
        self.open.push(Open { name, level });
        Ok(())
    }

    /// End the innermost element.
    pub(super) fn end(&mut self) {
        if let Some(Open { name, level }) = self.open.pop() {
            self.level = level;
            self.line(&format!("</{name}>"));
        }
    }

    pub(super) const fn len(&self) -> usize {
        self.text.len()
    }

    pub(super) fn take(&mut self) -> String {
        std::mem::take(&mut self.text)
    }

    /// Append an attribute to a start tag.
    pub(super) fn append(tag: &mut String, name: &str, value: &str) -> Result<(), Form1Error> {
        let value = Self::attribute(value)?;
        let _ = write!(tag, " {name}=\"{value}\"");
        Ok(())
    }

    /// The value of an attribute.
    pub(super) fn attribute(value: &str) -> Result<String, Form1Error> {
        Ok(Self::text(value)?.replace('"', "&quot;"))
    }

    /// The text of an element. What a reader would change, and what nobody
    /// can see, is written as a number.
    pub(super) fn text(text: &str) -> Result<String, Form1Error> {
        let mut escaped = String::with_capacity(text.len());
        for character in text.chars() {
            match character {
                '&' => escaped.push_str("&amp;"),
                '<' => escaped.push_str("&lt;"),
                '>' => escaped.push_str("&gt;"),
                '\t' | '\n' => escaped.push(character),
                '\r' | '\u{7F}'..='\u{9F}' | '\u{2028}' | '\u{2029}' | '\u{FEFF}' => {
                    let _ = write!(escaped, "&#x{:X};", u32::from(character));
                }
                '\0'..='\u{1F}' | '\u{FFFE}' | '\u{FFFF}' => {
                    let text = text.to_owned();
                    return Err(Form1Error::Character { character, text });
                }
                _ => escaped.push(character),
            }
        }
        Ok(escaped)
    }
}
