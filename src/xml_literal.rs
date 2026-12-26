//! Serialize XML Infoset content while retaining in-scope namespaces.
//!
//! Text, attribute values, comments and processing instructions get the text
//! of [canonical XML](https://www.w3.org/TR/xml-c14n#ProcessingModel): the
//! characters that a reference stands for, and the same few references for the
//! characters that need one, however the source spells them.

mod text;

use std::collections::HashSet;

use quick_xml::events::Event;

use crate::local_entities::LocalEntities;
use crate::scopes::NamespaceScopes;
use crate::terms::check_text;
use crate::xml_name::QualifiedName;
use crate::{Error, XmlLiteralMode};
use text::{CanonicalText, normalized};

#[derive(Default)]
pub(crate) struct Fragment {
    text: CanonicalText,
    depth: usize,
}

impl Fragment {
    pub(crate) fn finish(self, mode: XmlLiteralMode, limit: usize) -> Result<String, Error> {
        match mode {
            XmlLiteralMode::PreserveNamespaces => Ok(self.text.into_string()),
            XmlLiteralMode::ExclusiveCanonical => {
                // The event collector has already made inherited bindings
                // explicit at fragment roots. The shared helper needs only
                // that self-contained fragment and its default prefix list.
                let canonical =
                    rdf_reasoning::Rdf11XmlCanonicalForm::canonicalize(self.text.as_str())?;
                if canonical.as_str().len() > limit {
                    return Err(Error::LiteralLimit { limit });
                }
                Ok(canonical.as_str().to_owned())
            }
        }
    }

    /// Returns true at the enclosing RDF property end element.
    pub(crate) fn consume(
        &mut self,
        event: Event<'_>,
        scopes: &NamespaceScopes,
        limit: usize,
        remaining_depth: usize,
        depth_limit: usize,
        entities: &mut LocalEntities,
    ) -> Result<bool, Error> {
        match event {
            Event::Start(start) => {
                if self.depth == remaining_depth {
                    return Err(Error::DepthLimit { limit: depth_limit });
                }
                scopes.check_element(start.name())?;
                self.text.push(["<", start.name().as_ref()], limit)?;
                // bounded: the attributes of one start tag, capped by the per-event input budget.
                let mut names = HashSet::new();
                for attr in start.attributes() {
                    let attr = attr.map_err(|_| Error::Syntax("invalid XML literal attribute"))?;
                    let key = attr.key;
                    let name = QualifiedName::parse(key)?;
                    let value = entities.normalize_value(attr)?;
                    self.text.attribute([key.as_ref(), ""], &value, limit)?;
                    // The iterator refuses a repeated written name, so only
                    // two prefixed names can expand to the same one.
                    let Some(prefix) = name.prefix() else {
                        continue;
                    };
                    if prefix == "xmlns" {
                        continue;
                    }
                    let expanded = scopes.expanded_parts(prefix, name.local())?;
                    if !names.insert(expanded) {
                        return Err(Error::Syntax("duplicate expanded XML literal attribute"));
                    }
                }
                if self.depth == 0 {
                    for binding in scopes.inherited() {
                        let namespace = binding.namespace().unwrap_or_default();
                        let name = if binding.label().is_default() {
                            ["xmlns", ""]
                        } else {
                            ["xmlns:", binding.label().as_str()]
                        };
                        self.text.attribute(name, namespace, limit)?;
                    }
                }
                self.text.push([">"], limit)?;
                self.depth += 1;
            }
            Event::End(_) if self.depth == 0 => return Ok(true),
            Event::End(end) => {
                self.text.push(["</", end.name().as_ref(), ">"], limit)?;
                self.depth -= 1;
            }
            Event::Text(text) => {
                self.text.character_data(text.as_ref(), limit)?;
            }
            Event::CData(text) => self.text.cdata_section(text.as_ref(), limit)?,
            Event::Comment(text) => {
                let text = normalized(text.as_ref())?;
                self.text.push(["<!--", &text, "-->"], limit)?;
            }
            Event::PI(text) => {
                let text = normalized(text.as_ref())?;
                let (target, data) = text.split_once([' ', '\t', '\n']).unwrap_or((&text, ""));
                let data = data.trim_start_matches([' ', '\t', '\n']);
                let space = if data.is_empty() { "" } else { " " };
                self.text.push(["<?", target, space, data, "?>"], limit)?;
            }
            Event::GeneralRef(reference) => match reference.resolve_char_ref()? {
                Some(character) => {
                    let mut bytes = [0; 4];
                    let character = character.encode_utf8(&mut bytes);
                    self.text.content(check_text(character)?, limit)?;
                }
                None => {
                    let replacement = entities.expand(reference.as_ref())?;
                    self.text.content(check_text(replacement)?, limit)?;
                }
            },
            _ => return Err(Error::Syntax("invalid XML literal event")),
        }
        Ok(false)
    }
}
