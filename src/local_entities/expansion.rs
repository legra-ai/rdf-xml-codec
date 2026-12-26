//! Bounded expansion of entity references inside entity values.

use std::collections::BTreeMap;

use quick_xml::escape::resolve_predefined_entity;

use crate::Error;

/// Deepest chain of entity references one replacement text may follow.
pub(super) const MAX_EXPANSION_DEPTH: usize = 16;

/// Total bytes of all replacement texts of one document, after expansion.
pub(super) const MAX_EXPANDED_BYTES: usize = 1024 * 1024;

/// Expands every declared literal value into its replacement text,
/// memoizing each entity once and bounding depth and total size.
pub(super) struct Expansion<'d> {
    declared: &'d BTreeMap<&'d str, String>,
    // bounded: total value bytes capped by `MAX_EXPANDED_BYTES`.
    expanded: BTreeMap<String, String>,
    // bounded: one entry per declared entity.
    depths: BTreeMap<&'d str, usize>,
    // bounded: at most `MAX_EXPANSION_DEPTH` names.
    active: Vec<&'d str>,
    total: usize,
}

impl<'d> Expansion<'d> {
    pub(super) const fn new(declared: &'d BTreeMap<&'d str, String>) -> Self {
        Self {
            declared,
            expanded: BTreeMap::new(),
            depths: BTreeMap::new(),
            active: Vec::new(),
            total: 0,
        }
    }

    /// The replacement text of every declared entity.
    pub(super) fn expand_all(mut self) -> Result<BTreeMap<String, String>, Error> {
        for name in self.declared.keys() {
            self.entity(name)?;
        }
        Ok(self.expanded)
    }

    /// Expand `name` once; return the depth of its reference chain.
    fn entity(&mut self, name: &'d str) -> Result<usize, Error> {
        if let Some(&depth) = self.depths.get(name) {
            return Ok(depth);
        }
        if self.active.contains(&name) {
            return Err(Error::Syntax("recursive XML entity reference"));
        }
        if self.active.len() == MAX_EXPANSION_DEPTH {
            return Err(Error::EntityDepthLimit {
                limit: MAX_EXPANSION_DEPTH,
            });
        }
        let literal = self
            .declared
            .get(name)
            .ok_or(Error::Syntax("undeclared XML entity"))?;
        self.active.push(name);
        let (value, nested) = self.literal(literal)?;
        self.active.pop();
        let depth = nested + 1;
        if depth > MAX_EXPANSION_DEPTH {
            return Err(Error::EntityDepthLimit {
                limit: MAX_EXPANSION_DEPTH,
            });
        }
        self.total = self.total.saturating_add(value.len());
        Self::check_size(self.total)?;
        self.expanded.insert(name.to_owned(), value);
        self.depths.insert(name, depth);
        Ok(depth)
    }

    /// Expand the references of one literal entity value; return the text
    /// and the deepest chain of entity references it followed.
    fn literal(&mut self, literal: &'d str) -> Result<(String, usize), Error> {
        let mut value = String::new();
        let mut depth = 0;
        let mut rest = literal;
        while let Some(start) = rest.find('&') {
            value.push_str(&rest[..start]);
            let (reference, tail) = rest[start + 1..]
                .split_once(';')
                .ok_or(Error::Syntax("unterminated XML entity reference"))?;
            depth = depth.max(self.reference(reference, &mut value)?);
            Self::check_size(self.total.saturating_add(value.len()))?;
            rest = tail;
        }
        value.push_str(rest);
        Self::check_size(self.total.saturating_add(value.len()))?;
        Ok((value, depth))
    }

    /// Append one reference's text; return its entity chain depth.
    fn reference(&mut self, reference: &'d str, value: &mut String) -> Result<usize, Error> {
        if let Some(number) = reference.strip_prefix('#') {
            let character = character_reference(number)?;
            if matches!(character, '<' | '&') {
                return Err(Error::Unsupported(
                    "XML entity replacement is not plain text",
                ));
            }
            value.push(character);
            Ok(0)
        } else if let Some(predefined) = resolve_predefined_entity(reference) {
            value.push_str(predefined);
            Ok(0)
        } else {
            let depth = self.entity(reference)?;
            value.push_str(&self.expanded[reference]);
            Ok(depth)
        }
    }

    const fn check_size(bytes: usize) -> Result<(), Error> {
        if bytes > MAX_EXPANDED_BYTES {
            return Err(Error::EntityExpansionLimit {
                limit: MAX_EXPANDED_BYTES,
            });
        }
        Ok(())
    }
}

/// The character of a reference `&#number;`.
pub(super) fn character_reference(number: &str) -> Result<char, Error> {
    if number.contains('+') {
        return Err(Error::Syntax("invalid XML character reference"));
    }
    let code = match number.strip_prefix('x') {
        Some(hex) => u32::from_str_radix(hex, 16),
        None => number.parse(),
    }
    .map_err(|_| Error::Syntax("invalid XML character reference"))?;
    char::from_u32(code)
        .filter(|&c| {
            matches!(c, '\t' | '\n' | '\r') || (c >= ' ' && !matches!(c, '\u{FFFE}' | '\u{FFFF}'))
        })
        .ok_or(Error::Syntax("invalid XML character reference"))
}
