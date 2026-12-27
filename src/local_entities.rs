//! The entities and attributes declared in the DOCTYPE, for the tokenizer's
//! types.

use std::borrow::Cow;

use quick_xml::events::BytesStart;
use quick_xml::events::attributes::{AttrError, Attribute};
use xml_input::Doctype;

use crate::Error;
use crate::terms::{check_text, has_control_or};

/// What the document's DOCTYPE declares; nothing if it has none.
#[derive(Default)]
pub(crate) struct LocalEntities(Doctype);

impl LocalEntities {
    /// Parse the content of one `<!DOCTYPE ...>` event; `standalone` tells
    /// whether the XML declaration calls the document that.
    pub(crate) fn parse(input: &str, standalone: bool) -> Result<Self, Error> {
        match Doctype::parse(input, standalone) {
            Ok(doctype) => Ok(Self(doctype)),
            Err(invalid) => Err(invalid.error.into()),
        }
    }

    /// The replacement of a reference in text, which counts as added.
    pub(crate) fn expand(&mut self, name: &str) -> Result<&str, Error> {
        Ok(self.0.expand(name)?)
    }

    /// The start tag `element` with the attributes that the DOCTYPE gives it,
    /// which count as added; `None` if it gives none.
    pub(crate) fn complete(
        &mut self,
        element: &BytesStart<'_>,
        limit: usize,
    ) -> Result<Option<BytesStart<'static>>, Error> {
        if !self.0.has_attributes() {
            return Ok(None);
        }
        let name = element.name().0;
        let attributes = element.attributes().map(|attr| {
            let attr = attr.map_err(Self::invalid)?;
            Ok::<_, Error>((attr.key.0, attr.value))
        });
        let completed = self.0.complete(name, attributes, limit)?;
        Ok(completed.map(|tag| BytesStart::from_content(tag.content, name.len())))
    }

    /// Refuse a document that grows too much by its references, of which
    /// `read` tells how many bytes were read.
    #[inline]
    pub(crate) fn check_growth(&self, read: impl FnOnce() -> u64) -> Result<(), Error> {
        Ok(self.0.check_growth(read)?)
    }

    /// The normalized value of an attribute, expanding character, predefined
    /// and declared entities.
    pub(crate) fn normalize<'a>(&self, attr: &'a Attribute<'_>) -> Result<Cow<'a, str>, Error> {
        Ok(self.0.normalize(&attr.value)?)
    }

    /// The checked, normalized value of `attr`, borrowed when it holds
    /// nothing to normalize or check: one screen finds controls, references
    /// and the lead byte of the noncharacters together.
    #[inline]
    pub(crate) fn normalize_value<'e>(&self, attr: Attribute<'e>) -> Result<Cow<'e, str>, Error> {
        if !has_control_or(attr.value.as_bytes(), [b'&', 0xEF]) {
            return Ok(attr.value);
        }
        self.normalize_checked(attr)
    }

    /// The checked, normalized value of an attribute that may need either.
    #[inline(never)]
    fn normalize_checked<'e>(&self, attr: Attribute<'e>) -> Result<Cow<'e, str>, Error> {
        let normalized = match self.0.normalize(&attr.value)? {
            Cow::Owned(normalized) => Cow::Owned(normalized),
            Cow::Borrowed(_) => attr.value,
        };
        check_text(&normalized)?;
        Ok(normalized)
    }

    /// Refuse a start tag whose attribute values would expand beyond the
    /// event budget, before any value is expanded, and count what their
    /// references add.
    pub(crate) fn check_start(
        &mut self,
        element: &BytesStart<'_>,
        limit: usize,
    ) -> Result<(), Error> {
        if !self.0.has_entities() {
            return Ok(());
        }
        let values = element
            .attributes()
            .map(|attr| Ok::<_, Error>(attr.map_err(Self::invalid)?.value));
        self.0.check_values(values, limit)
    }

    const fn invalid(_: AttrError) -> Error {
        Error::Syntax("invalid attribute")
    }
}
