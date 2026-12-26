//! The entities and attributes declared in the DOCTYPE.

mod attribute_lists;
mod cursor;
mod declarations;
mod expansion;
#[cfg(test)]
mod tests;

use std::borrow::Cow;
use std::collections::BTreeMap;

use quick_xml::XmlVersion;
use quick_xml::escape::resolve_predefined_entity;
use quick_xml::events::BytesStart;
use quick_xml::events::attributes::Attribute;

use crate::Error;
use crate::terms::{check_text, has_control_or};
use attribute_lists::AttributeLists;
use declarations::Declarations;
use expansion::{Entity, Expansion, character_reference};

/// What the internal subset declares: general entities whose replacement
/// text is character data, possibly built from references, and attributes
/// with a default or a type other than `CDATA`. Nothing external is ever
/// fetched, and parameter entities are not read. A declaration that cannot be
/// used is an error only where the document uses it. Expansion depth, the
/// total replacement text and what references and defaults add to the
/// document are bounded by fixed limits.
#[derive(Default)]
pub(crate) struct LocalEntities {
    // bounded: total replacement text capped by `expansion::MAX_EXPANDED_BYTES`.
    entities: BTreeMap<String, Entity>,
    attributes: AttributeLists,
    /// Whether an external subset or a parameter entity was not read, which
    /// may declare more.
    incomplete: bool,
    /// Bytes that references and defaults have added to the document so far.
    added: u64,
}

impl LocalEntities {
    /// What references may add to a document of any size.
    const FREE_BYTES: u64 = 8 * 1024 * 1024;

    /// What they may add besides, for each byte of the document. A reference
    /// to a namespace of 60 bytes adds about 10 for each of its own bytes, and
    /// it does not stand alone.
    const BYTES_PER_BYTE: u64 = 32;

    /// Parse the content of one `<!DOCTYPE ...>` event; `standalone` tells
    /// whether the XML declaration calls the document that.
    pub(crate) fn parse(input: &str, standalone: bool) -> Result<Self, Error> {
        check_text(input)?;
        let declarations = Declarations::parse(input, standalone)?;
        let mut entities = Self {
            entities: Expansion::new(&declarations.entities).expand_all()?,
            incomplete: declarations.incomplete,
            ..Self::default()
        };
        entities.attributes = AttributeLists::new(&declarations.attributes, &entities)?;
        Ok(entities)
    }

    /// The error for a reference to an entity that is not declared.
    fn undeclared(&self) -> Error {
        if self.incomplete {
            Error::ExternalSubset
        } else {
            Error::Syntax("undeclared XML entity")
        }
    }

    /// The text of a declared entity.
    fn declared(&self, name: &str) -> Result<&expansion::Replacement, Error> {
        match self.entities.get(name) {
            Some(Entity::Text(replacement)) => Ok(replacement),
            Some(Entity::Markup) => Err(Error::Unsupported("XML entity with markup in its text")),
            Some(Entity::External(name)) => Err(Error::ExternalEntity {
                name: name.to_string(),
            }),
            Some(Entity::Undeclared) | None => Err(self.undeclared()),
        }
    }

    /// The replacement of a reference in text, which counts as added.
    pub(crate) fn expand(&mut self, name: &str) -> Result<&str, Error> {
        if let Some(replacement) = resolve_predefined_entity(name) {
            return Ok(replacement);
        }
        let added = Self::growth(name.len(), &self.declared(name)?.text);
        self.added += added as u64;
        Ok(&self.declared(name)?.text)
    }

    /// The start tag `element` with the attributes that the DOCTYPE gives it,
    /// which count as added; `None` if it gives none.
    pub(crate) fn complete(
        &mut self,
        element: &BytesStart<'_>,
        limit: usize,
    ) -> Result<Option<BytesStart<'static>>, Error> {
        if self.attributes.is_empty() {
            return Ok(None);
        }
        let Some((element, added)) = self.attributes.complete(element, self, limit)? else {
            return Ok(None);
        };
        self.added += added as u64;
        Ok(Some(element))
    }

    /// How many bytes longer `replacement` is than the reference to a name of
    /// `name` bytes.
    const fn growth(name: usize, replacement: &str) -> usize {
        replacement.len().saturating_sub(name + "&;".len())
    }

    /// Refuse a document that grows too much by its references, of which
    /// `read` tells how many bytes were read.
    #[inline]
    pub(crate) fn check_growth(&self, read: impl FnOnce() -> u64) -> Result<(), Error> {
        if self.added <= Self::FREE_BYTES {
            return Ok(());
        }
        let limit = Self::FREE_BYTES + read().saturating_mul(Self::BYTES_PER_BYTE);
        if self.added > limit {
            return Err(Error::EntityExpansionLimit {
                limit: usize::try_from(limit).unwrap_or(usize::MAX),
            });
        }
        Ok(())
    }

    /// The normalized value of an attribute, expanding character, predefined
    /// and declared entities.
    pub(crate) fn normalize<'a>(&self, attr: &'a Attribute<'_>) -> Result<Cow<'a, str>, Error> {
        if (self.entities.is_empty() && !self.incomplete) || !attr.value.contains('&') {
            return Ok(attr.normalized_value(XmlVersion::Explicit1_0)?);
        }
        self.normalized(&attr.value).map(Cow::Owned)
    }

    /// The normalized value written as `raw` in an attribute.
    ///
    /// Here and not in quick-xml, which reads a replacement text again: the
    /// references in these are resolved, so their `&` is a character.
    fn normalized(&self, raw: &str) -> Result<String, Error> {
        let mut value = String::with_capacity(raw.len());
        let mut rest = raw;
        while let Some((before, after)) = rest.split_once('&') {
            push_spaced(&mut value, &before.replace("\r\n", "\n"));
            let (reference, tail) = after
                .split_once(';')
                .ok_or(Error::Syntax("unterminated XML entity reference"))?;
            if let Some(number) = reference.strip_prefix('#') {
                value.push(character_reference(number)?);
            } else if let Some(predefined) = resolve_predefined_entity(reference) {
                value.push_str(predefined);
            } else {
                value.push_str(self.declared(reference)?.attribute());
            }
            rest = tail;
        }
        push_spaced(&mut value, &rest.replace("\r\n", "\n"));
        Ok(value)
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
        let normalized = self.normalize(&attr)?;
        let unchanged = matches!(
            (&normalized, &attr.value),
            (Cow::Borrowed(text), Cow::Borrowed(raw)) if std::ptr::eq(*text, *raw)
        );
        if unchanged {
            drop(normalized);
            check_text(&attr.value)?;
            return Ok(attr.value);
        }
        let normalized = normalized.into_owned();
        check_text(&normalized)?;
        Ok(Cow::Owned(normalized))
    }

    /// Refuse a start tag whose attribute values would expand beyond the
    /// event budget, before any value is expanded, and count what their
    /// references add.
    pub(crate) fn check_start(
        &mut self,
        element: &BytesStart<'_>,
        limit: usize,
    ) -> Result<(), Error> {
        if self.entities.is_empty() {
            return Ok(());
        }
        let mut bytes = 0usize;
        let mut added = 0usize;
        for attr in element.attributes() {
            let attr = attr.map_err(|_| Error::Syntax("invalid attribute"))?;
            let value = attr.value.as_bytes();
            let more = self.added_bytes(value);
            added = added.saturating_add(more);
            bytes = bytes.saturating_add(value.len()).saturating_add(more);
            if bytes > limit {
                return Err(Error::EventLimit { limit });
            }
        }
        self.added += added as u64;
        Ok(())
    }

    /// What the references in `value` add to it.
    fn added_bytes(&self, value: &[u8]) -> usize {
        let mut bytes = 0usize;
        for reference in value.split(|&byte| byte == b'&').skip(1) {
            let Some(end) = reference.iter().position(|&byte| byte == b';') else {
                continue;
            };
            if let Ok(name) = std::str::from_utf8(&reference[..end])
                && let Some(Entity::Text(replacement)) = self.entities.get(name)
            {
                bytes = bytes.saturating_add(Self::growth(end, &replacement.text));
            }
        }
        bytes
    }
}

const fn xml_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n')
}

/// Append `text` with a space for each tab and line end.
fn push_spaced(value: &mut String, text: &str) {
    value.extend(text.chars().map(|c| if xml_space(c) { ' ' } else { c }));
}
