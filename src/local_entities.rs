//! Internal general entities declared in the DOCTYPE internal subset.

mod expansion;

use std::borrow::Cow;
use std::collections::BTreeMap;

use iri_namespace::LocalGrammar;
use quick_xml::XmlVersion;
use quick_xml::escape::resolve_predefined_entity;
use quick_xml::events::BytesStart;
use quick_xml::events::attributes::Attribute;
use quick_xml::name::QName;

use crate::Error;
use crate::terms::{check_text, has_control_or};
use crate::xml_name::QualifiedName;
use expansion::Expansion;

/// The supported internal subset: internal general entities whose
/// replacement text is character data, possibly built from character
/// references and references to other internal entities. Nothing external
/// is ever fetched: external subsets and external entities are refused, as
/// are parameter entities and markup in replacement text. Expansion depth
/// and the total replacement text are bounded by fixed limits.
#[derive(Default)]
pub(crate) struct LocalEntities {
    // bounded: total replacement text capped by `expansion::MAX_EXPANDED_BYTES`.
    values: BTreeMap<String, String>,
}

impl LocalEntities {
    /// Parse the content of one `<!DOCTYPE ...>` event.
    pub(crate) fn parse(input: &str) -> Result<Self, Error> {
        check_text(input)?;
        let name_end = input
            .find(|c| xml_space(c) || c == '[')
            .unwrap_or(input.len());
        let (root, rest) = input.split_at(name_end);
        QualifiedName::parse(QName(root))
            .map_err(|_| Error::Syntax("invalid DOCTYPE root name"))?;
        // bounded: declared in one DOCTYPE event, capped by the per-event input budget.
        let mut declared = BTreeMap::new();
        let rest = rest.trim_matches(xml_space);
        if rest.is_empty() {
            return Ok(Self::default());
        }
        let mut subset = rest
            .strip_prefix('[')
            .ok_or(Error::ExternalSubset)?
            .strip_suffix(']')
            .ok_or(Error::Syntax("unterminated XML internal subset"))?
            .trim_start_matches(xml_space);
        while !subset.is_empty() {
            subset = Self::declare(&mut declared, subset)?;
        }
        Ok(Self {
            values: Expansion::new(&declared).expand_all()?,
        })
    }

    /// Record the literal entity value declared at the start of `subset`;
    /// return the remainder.
    fn declare<'a>(
        declared: &mut BTreeMap<&'a str, String>,
        subset: &'a str,
    ) -> Result<&'a str, Error> {
        let declaration = subset
            .strip_prefix("<!ENTITY")
            .ok_or(Error::Unsupported("XML internal subset declaration"))?;
        let (name, rest) = entity_name(declaration)?;
        let quote = match rest.as_bytes().first() {
            Some(b'\'') => '\'',
            Some(b'"') => '"',
            _ if rest.starts_with("SYSTEM") || rest.starts_with("PUBLIC") => {
                return Err(Error::ExternalEntity {
                    name: name.to_owned(),
                });
            }
            _ => return Err(Error::Syntax("unquoted XML entity value")),
        };
        let (value, tail) = rest[1..]
            .split_once(quote)
            .ok_or(Error::Syntax("unterminated XML entity value"))?;
        if value.contains(['<', '%']) || value.contains("]]>") {
            return Err(Error::Unsupported(
                "XML entity replacement is not plain text",
            ));
        }
        if resolve_predefined_entity(name).is_some() {
            return Err(Error::Unsupported("predefined XML entity redeclaration"));
        }
        let value = value.replace("\r\n", "\n").replace('\r', "\n");
        if declared.insert(name, value).is_some() {
            return Err(Error::Unsupported("duplicate XML entity declaration"));
        }
        Ok(tail
            .trim_start_matches(xml_space)
            .strip_prefix('>')
            .ok_or(Error::Syntax("unexpected XML entity declaration suffix"))?
            .trim_start_matches(xml_space))
    }

    /// The replacement text of a predefined or declared entity.
    pub(crate) fn resolve(&self, name: &str) -> Option<&str> {
        resolve_predefined_entity(name).or_else(|| self.values.get(name).map(String::as_str))
    }

    /// The normalized value of an attribute, expanding character, predefined
    /// and declared entities.
    pub(crate) fn normalize<'a>(&self, attr: &'a Attribute<'_>) -> Result<Cow<'a, str>, Error> {
        Ok(attr.normalized_value_with(XmlVersion::Explicit1_0, 1, |name| self.resolve(name))?)
    }

    /// Refuse a start tag whose attribute values would expand beyond the
    /// event budget, before any value is expanded.
    /// Normalize `attr`, borrowing its value from the event when
    /// normalization leaves it unchanged.
    /// The checked, normalized value of `attr`, borrowed when it holds
    /// nothing to normalize or check: one screen finds controls, references
    /// and the lead byte of the noncharacters together.
    pub(crate) fn normalize_value<'e>(&self, attr: Attribute<'e>) -> Result<Cow<'e, str>, Error> {
        if !has_control_or(attr.value.as_bytes(), [b'&', 0xEF]) {
            return Ok(attr.value);
        }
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

    pub(crate) fn check_start(&self, element: &BytesStart<'_>, limit: usize) -> Result<(), Error> {
        if self.values.is_empty() {
            return Ok(());
        }
        let mut bytes = 0usize;
        for attr in element.attributes() {
            let attr = attr.map_err(|_| Error::Syntax("invalid attribute"))?;
            bytes = bytes.saturating_add(self.expanded_bytes(attr.value.as_bytes()));
            if bytes > limit {
                return Err(Error::EventLimit { limit });
            }
        }
        Ok(())
    }

    fn expanded_bytes(&self, value: &[u8]) -> usize {
        let mut bytes = value.len();
        for reference in value.split(|&byte| byte == b'&').skip(1) {
            let Some(end) = reference.iter().position(|&byte| byte == b';') else {
                continue;
            };
            if let Ok(name) = std::str::from_utf8(&reference[..end])
                && let Some(replacement) = self.values.get(name)
            {
                bytes = bytes.saturating_add(replacement.len().saturating_sub(end + 2));
            }
        }
        bytes
    }
}

const fn xml_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n')
}

fn entity_name(declaration: &str) -> Result<(&str, &str), Error> {
    let trimmed = declaration.trim_start_matches(xml_space);
    if trimmed.len() == declaration.len() {
        return Err(Error::Syntax("expected whitespace before XML entity name"));
    }
    if trimmed.starts_with('%') {
        return Err(Error::Unsupported("XML parameter entity"));
    }
    let (name, rest) = trimmed
        .split_once(xml_space)
        .ok_or(Error::Syntax("expected XML entity name and value"))?;
    if LocalGrammar::NcName.validate(name).is_err() {
        return Err(Error::Syntax("invalid XML entity name"));
    }
    Ok((name, rest.trim_start_matches(xml_space)))
}
