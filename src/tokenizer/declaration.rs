//! What a document says about its encoding, and what it is read in.

use std::borrow::Cow;

use quick_xml::events::attributes::Attributes;
use xml_input::CharacterEncoding;

use super::{BYTE_ORDER_MARK, Tokenizer};

impl<R> Tokenizer<R> {
    /// The encoding in which the document is read, once it is known.
    pub(crate) fn encoding(&self) -> Option<CharacterEncoding> {
        self.input.source().encoding()
    }

    /// The encoding name in the XML declaration as it is written, also when
    /// reading failed before the declaration was an event.
    pub(crate) fn declared_encoding(&self) -> Option<&str> {
        self.declared
            .as_deref()
            .or_else(|| self.name_in_window())
            .or_else(|| self.input.source().refused_name())
    }

    /// Keep the name while the window still starts with the declaration.
    #[cold]
    pub(super) fn keep_declared_encoding(&mut self) {
        if let Some(name) = self.name_in_window() {
            self.declared = Some(name.into());
        }
    }

    /// The name, if the window starts with the start of the document and
    /// holds all of its XML declaration.
    fn name_in_window(&self) -> Option<&str> {
        if self.input.offset() > self.first {
            return None;
        }
        let window = self.input.window();
        let markup = window.strip_prefix(BYTE_ORDER_MARK).unwrap_or(window);
        let (content, _) = markup.strip_prefix("<?")?.split_once("?>")?;
        // Not another instruction, such as `<?xml-stylesheet`.
        content
            .strip_prefix("xml")?
            .strip_prefix([' ', '\t', '\r', '\n'])?;
        let encoding = Attributes::new(content, "xml".len())
            .flatten()
            .find(|attribute| attribute.key.into_inner() == "encoding")?;
        match encoding.value {
            Cow::Borrowed(name) => Some(name),
            // The raw value is always a part of the text.
            Cow::Owned(_) => None,
        }
    }
}
