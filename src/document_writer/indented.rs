//! [`IndentedXml`] — element output with rdf-toolkit's white space.

use std::borrow::Cow;

use super::{DocumentError, escape::Escape};

/// Writes XML with one tab per level.
///
/// The indentation of a line is written when something follows on it, or
/// when the next line starts. So a line that is ended twice holds only tabs.
#[derive(Debug, Default)]
pub(super) struct IndentedXml {
    text: String,
    level: usize,
    is_line_start: bool,
    // bounded: by the nesting depth of the ordering limits.
    open: Vec<Cow<'static, str>>,
    tag: Tag,
    /// Whether the last thing written is element text.
    is_after_text: bool,
}

/// The start tag that is being written.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Tag {
    #[default]
    None,
    Open,
    Empty,
}

impl IndentedXml {
    /// Write markup as it is.
    pub(super) fn raw(&mut self, markup: &str) {
        if self.is_line_start {
            self.indent();
            self.is_line_start = false;
        }
        self.text.push_str(markup);
    }

    pub(super) fn end_line(&mut self) {
        if self.is_line_start {
            self.indent();
        }
        self.text.push('\n');
        self.is_line_start = true;
        self.is_after_text = false;
    }

    pub(super) const fn deeper(&mut self) {
        self.level += 1;
    }

    pub(super) const fn shallower(&mut self) {
        self.level -= 1;
    }

    pub(super) fn start_element(&mut self, name: Cow<'static, str>) {
        self.finish_tag();
        self.end_line();
        self.raw("<");
        self.raw(&name);
        self.open.push(name);
        self.tag = Tag::Open;
        self.deeper();
    }

    pub(super) fn empty_element(&mut self, name: Cow<'static, str>) {
        self.start_element(name);
        self.tag = Tag::Empty;
    }

    pub(super) fn end_element(&mut self) {
        let is_empty = self.tag == Tag::Empty;
        self.finish_tag();
        self.shallower();
        let name = self.open.pop().unwrap_or_default();
        if !is_empty {
            if !self.is_after_text {
                self.end_line();
            }
            self.raw("</");
            self.raw(&name);
            self.raw(">");
        }
        self.is_after_text = false;
    }

    pub(super) fn characters(&mut self, text: &str) -> Result<(), DocumentError> {
        self.finish_tag();
        self.raw("");
        Escape::append(&mut self.text, text)?;
        self.is_after_text = true;
        Ok(())
    }

    /// Write an attribute whose value may begin with an entity reference.
    pub(super) fn attribute(
        &mut self,
        name: &[&str],
        entity: Option<&str>,
        value: &str,
    ) -> Result<(), DocumentError> {
        self.raw(" ");
        for part in name {
            self.raw(part);
        }
        self.raw("=\"");
        if let Some(entity) = entity {
            self.raw("&");
            self.raw(entity);
            self.raw(";");
        }
        self.escaped(value)?;
        self.raw("\"");
        Ok(())
    }

    pub(super) fn escaped(&mut self, value: &str) -> Result<(), DocumentError> {
        Escape::append(&mut self.text, value)
    }

    pub(super) const fn len(&self) -> usize {
        self.text.len()
    }

    /// Hand over what was written so far.
    pub(super) fn take(&mut self) -> String {
        std::mem::take(&mut self.text)
    }

    fn finish_tag(&mut self) {
        match std::mem::take(&mut self.tag) {
            Tag::None => {}
            Tag::Open => self.raw(">"),
            Tag::Empty => self.raw("/>"),
        }
    }

    fn indent(&mut self) {
        self.text.extend(std::iter::repeat_n('\t', self.level));
    }
}
