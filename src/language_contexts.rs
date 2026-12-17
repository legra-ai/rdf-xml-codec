//! Element contexts derived by `xml:lang` alone, reused when a language
//! repeats under the same inherited context.

use crate::Error;
use crate::attributes::Attributes;
use crate::context::Context;

/// Languages remembered per document; a few cover alternating languages.
const ENTRIES: usize = 4;

/// Recently derived language contexts. Reusing one shares its validated
/// language tag instead of parsing and allocating it for every element.
#[derive(Default)]
pub(crate) struct LanguageContexts {
    entries: [Option<Entry>; ENTRIES],
    next: usize,
}

struct Entry {
    parent: Context,
    language: Box<str>,
    derived: Context,
}

impl LanguageContexts {
    /// The context of an element with `attributes` inside `parent`.
    pub(crate) fn derive(
        &mut self,
        parent: Context,
        attributes: &Attributes<'_>,
    ) -> Result<Context, Error> {
        let Some(language) = attributes.language_only() else {
            return parent.apply(attributes);
        };
        let reused = self
            .entries
            .iter()
            .flatten()
            .find(|entry| entry.parent.is_same(&parent) && entry.language.as_ref() == language);
        if let Some(entry) = reused {
            return Ok(entry.derived.clone());
        }
        let derived = parent.clone().apply(attributes)?;
        self.entries[self.next] = Some(Entry {
            parent,
            language: language.into(),
            derived: derived.clone(),
        });
        self.next = (self.next + 1) % ENTRIES;
        Ok(derived)
    }
}
