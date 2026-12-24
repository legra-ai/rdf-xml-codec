//! The bounded output of one `write` call and its XML escaping.

use iri_namespace::LocalGrammar;
use iri_rfc3987::Iri;

use super::WriteError;
use crate::view::BlankNodeView;

/// How a byte is treated when escaping XML character data.
#[derive(Clone, Copy, Eq, PartialEq)]
#[repr(u8)]
enum ByteClass {
    /// Copied as is.
    Plain = 0,
    /// Escaped in text and attribute values.
    Markup,
    /// Escaped only in attribute values, where XML would normalize it.
    Space,
    /// A control character XML 1.0 cannot carry.
    Forbidden,
    /// The lead byte of U+FFFE or U+FFFF, which XML 1.0 cannot carry.
    NonCharacterLead,
}

/// The class of every byte, so an unescaped run is found by lookup and
/// copied in one step.
const BYTE_CLASSES: [ByteClass; 256] = {
    let mut classes = [ByteClass::Plain; 256];
    let mut byte = 0;
    while byte < 0x20 {
        classes[byte] = ByteClass::Forbidden;
        byte += 1;
    }
    classes[b'\t' as usize] = ByteClass::Space;
    classes[b'\n' as usize] = ByteClass::Space;
    classes[b'\r' as usize] = ByteClass::Markup;
    classes[b'<' as usize] = ByteClass::Markup;
    classes[b'>' as usize] = ByteClass::Markup;
    classes[b'&' as usize] = ByteClass::Markup;
    classes[b'"' as usize] = ByteClass::Space;
    classes[0xEF] = ByteClass::NonCharacterLead;
    classes
};

impl ByteClass {
    /// How many bytes at the start of `bytes` are plain. Most text has no
    /// other bytes, so it is looked at in groups first.
    #[inline]
    fn plain_run(bytes: &[u8]) -> usize {
        let class = |byte: &u8| BYTE_CLASSES[usize::from(*byte)];
        let (groups, _) = bytes.as_chunks::<8>();
        let plain = groups
            .iter()
            .take_while(|group| {
                let seen = group.iter().fold(0, |seen, byte| seen | class(byte) as u8);
                seen == Self::Plain as u8
            })
            .count();
        let run = plain * 8;
        let rest = bytes[run..].iter();
        run + rest.take_while(|byte| class(byte) == Self::Plain).count()
    }
}

/// Where escaped text goes: element content or a quoted attribute value.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Escape {
    Text,
    Attribute,
}

impl Escape {
    /// The replacement of `byte` of class `class`, or `None` to copy it.
    fn replacement(self, byte: u8, class: ByteClass) -> Option<&'static str> {
        match (class, byte, self) {
            (ByteClass::Markup, b'<', _) => Some("&lt;"),
            (ByteClass::Markup, b'>', _) => Some("&gt;"),
            (ByteClass::Markup, b'&', _) => Some("&amp;"),
            (ByteClass::Markup, _, _) => Some("&#xD;"),
            (ByteClass::Space, b'"', Self::Attribute) => Some("&quot;"),
            (ByteClass::Space, b'\n', Self::Attribute) => Some("&#xA;"),
            (ByteClass::Space, b'\t', Self::Attribute) => Some("&#x9;"),
            _ => None,
        }
    }
}

/// One call's XML, refused beyond the configured fragment limit.
pub(super) struct Fragment {
    // bounded: one call's XML, refused beyond `limit`.
    bytes: Vec<u8>,
    limit: usize,
    /// The one scope whose blank nodes are written with their own label;
    /// without it every label is generated from scope and label.
    preserved: Option<Iri<String>>,
    /// Leading bytes that do not count against the limit: the end tag of
    /// the previous node, no larger than the start tag that was admitted.
    exempt: usize,
}

impl Fragment {
    pub(super) const fn new(limit: usize) -> Self {
        Self {
            bytes: Vec::new(),
            limit,
            preserved: None,
            exempt: 0,
        }
    }

    pub(super) fn preserve_labels(&mut self, scope: Iri<String>) {
        self.preserved = Some(scope);
    }

    pub(super) fn clear(&mut self) {
        self.bytes.clear();
        self.exempt = 0;
    }

    /// Writes `text` outside the limit; only before any limited bytes.
    pub(super) fn put_exempt(&mut self, text: &str) {
        debug_assert_eq!(
            self.bytes.len(),
            self.exempt,
            "exempt bytes lead the fragment"
        );
        self.bytes.extend_from_slice(text.as_bytes());
        self.exempt = self.bytes.len();
    }

    pub(super) fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Refuses `additional` bytes that would exceed the limit.
    #[inline]
    pub(super) fn ensure(&self, additional: usize) -> Result<(), WriteError> {
        if additional > self.limit - (self.bytes.len() - self.exempt) {
            return Err(WriteError::FragmentLimit { limit: self.limit });
        }
        Ok(())
    }

    #[inline]
    pub(super) fn put(&mut self, text: &str) -> Result<(), WriteError> {
        self.put_bytes(text.as_bytes())
    }

    #[inline]
    fn put_bytes(&mut self, bytes: &[u8]) -> Result<(), WriteError> {
        self.make_room(bytes.len())?;
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }

    /// The start of an attribute, up to its value.
    #[inline]
    fn begin_attribute(&mut self, name: &str) -> Result<(), WriteError> {
        self.make_room(name.len() + 3)?;
        self.bytes.push(b' ');
        self.bytes.extend_from_slice(name.as_bytes());
        self.bytes.extend_from_slice(b"=\"");
        Ok(())
    }

    /// The name `prefix:local`.
    #[inline]
    pub(super) fn qualified(&mut self, prefix: &str, local: &str) -> Result<(), WriteError> {
        self.make_room(prefix.len() + 1 + local.len())?;
        self.bytes.extend_from_slice(prefix.as_bytes());
        self.bytes.push(b':');
        self.bytes.extend_from_slice(local.as_bytes());
        Ok(())
    }

    /// Room for `additional` bytes, if the limit allows them.
    #[inline]
    fn make_room(&mut self, additional: usize) -> Result<(), WriteError> {
        self.ensure(additional)?;
        let required = self.bytes.len() + additional;
        if required > self.bytes.capacity() {
            self.grow(required);
        }
        Ok(())
    }

    /// Grows to at least `required`, doubling but never beyond the limit.
    #[cold]
    fn grow(&mut self, required: usize) {
        let ceiling = self.limit.saturating_add(self.exempt);
        let target = required.max(self.bytes.capacity().saturating_mul(2).min(ceiling));
        self.bytes.reserve_exact(target - self.bytes.len());
    }

    /// ` name="value"` with the value escaped.
    pub(super) fn attribute(&mut self, name: &str, value: &str) -> Result<(), WriteError> {
        self.begin_attribute(name)?;
        self.escape(value, Escape::Attribute)?;
        self.put("\"")
    }

    /// ` name:local="value"` with the value escaped.
    pub(super) fn prefixed_attribute(
        &mut self,
        prefix: &str,
        local: &str,
        value: &str,
    ) -> Result<(), WriteError> {
        self.put(" ")?;
        self.qualified(prefix, local)?;
        self.put("=\"")?;
        self.escape(value, Escape::Attribute)?;
        self.put("\"")
    }

    /// ` name="b<scope>_<label>"`, a document-wide blank identifier, or
    /// ` name="<label>"` for a preserved label.
    pub(super) fn blank(&mut self, name: &str, blank: BlankNodeView<'_>) -> Result<(), WriteError> {
        if let Some(scope) = &self.preserved {
            if blank.scope().as_str() != scope.as_str() {
                return Err(WriteError::BlankNodeScope);
            }
            if LocalGrammar::NcName.validate(blank.label()).is_err() {
                return Err(WriteError::BlankNodeLabel);
            }
            // An `NCName` holds nothing to escape.
            self.begin_attribute(name)?;
            self.put(blank.label())?;
            return self.put("\"");
        }
        self.begin_attribute(name)?;
        self.put("b")?;
        self.hex(blank.scope().as_str())?;
        self.put("_")?;
        self.hex(blank.label())?;
        self.put("\"")
    }

    fn hex(&mut self, text: &str) -> Result<(), WriteError> {
        const DIGITS: &[u8; 16] = b"0123456789abcdef";
        self.ensure(text.len() * 2)?;
        self.bytes.reserve(text.len() * 2);
        for byte in text.bytes() {
            self.bytes.push(DIGITS[usize::from(byte >> 4)]);
            self.bytes.push(DIGITS[usize::from(byte & 15)]);
        }
        Ok(())
    }

    /// Writes `text` escaped for `escape`, copying each run that needs no
    /// escaping in one step.
    pub(super) fn escape(&mut self, text: &str, escape: Escape) -> Result<(), WriteError> {
        let bytes = text.as_bytes();
        let mut run = 0;
        let mut index = 0;
        loop {
            index += ByteClass::plain_run(&bytes[index..]);
            let Some(&byte) = bytes.get(index) else {
                break;
            };
            let class = BYTE_CLASSES[usize::from(byte)];
            let replacement = match class {
                ByteClass::Forbidden => {
                    return Err(WriteError::Unsupported("invalid XML 1.0 character"));
                }
                ByteClass::NonCharacterLead => {
                    // U+FFFE and U+FFFF encode as EF BF BE and EF BF BF.
                    if bytes.get(index + 1) == Some(&0xBF)
                        && matches!(bytes.get(index + 2), Some(0xBE | 0xBF))
                    {
                        return Err(WriteError::Unsupported("invalid XML 1.0 character"));
                    }
                    None
                }
                _ => escape.replacement(byte, class),
            };
            if let Some(replacement) = replacement {
                self.put_bytes(&bytes[run..index])?;
                self.put(replacement)?;
                run = index + 1;
            }
            index += 1;
        }
        self.put_bytes(&bytes[run..])
    }
}
