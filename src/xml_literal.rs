//! Serialize XML Infoset content while retaining in-scope namespaces.
//!
//! Text, attribute values, comments and processing instructions get the text
//! of [canonical XML](https://www.w3.org/TR/xml-c14n#ProcessingModel): the
//! characters that a reference stands for, and the same few references for the
//! characters that need one, however the source spells them.

use std::borrow::Cow;
use std::collections::HashSet;

use quick_xml::events::Event;

use crate::local_entities::LocalEntities;
use crate::scopes::NamespaceScopes;
use crate::terms::check_text;
use crate::xml_name::{QualifiedName, XmlName};
use crate::{Error, XmlLiteralMode};

#[derive(Default)]
pub(crate) struct Fragment {
    // bounded: element-level XML literal canonicalization needs the whole
    // fragment; it is refused beyond the configured literal byte budget.
    text: String,
    depth: usize,
}

impl Fragment {
    pub(crate) fn finish(self, mode: XmlLiteralMode, limit: usize) -> Result<String, Error> {
        match mode {
            XmlLiteralMode::PreserveNamespaces => Ok(self.text),
            XmlLiteralMode::ExclusiveCanonical => {
                // The event collector has already made inherited bindings
                // explicit at fragment roots. The shared helper needs only
                // that self-contained fragment and its default prefix list.
                let canonical = rdf_reasoning::Rdf11XmlCanonicalForm::canonicalize(&self.text)?;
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
                scopes.element(start.name())?;
                self.push("<", limit)?;
                self.push(start.name().as_ref(), limit)?;
                // bounded: the attributes of one start tag, capped by the per-event input budget.
                let mut names = HashSet::new();
                for attr in start.attributes() {
                    let attr = attr.map_err(|_| Error::Syntax("invalid XML literal attribute"))?;
                    let name = QualifiedName::parse(attr.key)?;
                    let value = entities.normalize(&attr)?;
                    check_text(&value)?;
                    self.attribute(attr.key.as_ref(), &value, limit)?;
                    if attr.key.as_namespace_binding().is_some() {
                        continue;
                    }
                    let expanded = match scopes.attribute(name)? {
                        XmlName::Qualified(name) => {
                            (Some(name.namespace().to_owned()), name.local().to_owned())
                        }
                        XmlName::Unqualified(local) => (None, local.to_owned()),
                    };
                    if !names.insert(expanded) {
                        return Err(Error::Syntax("duplicate expanded XML literal attribute"));
                    }
                }
                if self.depth == 0 {
                    for binding in scopes.inherited() {
                        let namespace = binding.namespace().unwrap_or_default();
                        if binding.label().is_default() {
                            self.attribute("xmlns", namespace, limit)?;
                        } else {
                            let name = format!("xmlns:{}", binding.label().as_str());
                            self.attribute(&name, namespace, limit)?;
                        }
                    }
                }
                self.push(">", limit)?;
                self.depth += 1;
            }
            Event::End(_) if self.depth == 0 => return Ok(true),
            Event::End(end) => {
                self.push("</", limit)?;
                self.push(end.name().as_ref(), limit)?;
                self.push(">", limit)?;
                self.depth -= 1;
            }
            Event::Text(text) => {
                if text.as_ref().contains("]]>") {
                    return Err(Error::Syntax("CDATA terminator in XML literal text"));
                }
                self.text(&normalized(text.as_ref())?, limit)?;
            }
            Event::CData(text) => self.text(&normalized(text.as_ref())?, limit)?,
            Event::Comment(text) => {
                self.push("<!--", limit)?;
                self.push(&normalized(text.as_ref())?, limit)?;
                self.push("-->", limit)?;
            }
            Event::PI(text) => {
                let text = normalized(text.as_ref())?;
                let (target, data) = text.split_once([' ', '\t', '\n']).unwrap_or((&text, ""));
                let data = data.trim_start_matches([' ', '\t', '\n']);
                self.push("<?", limit)?;
                self.push(target, limit)?;
                if !data.is_empty() {
                    self.push(" ", limit)?;
                    self.push(data, limit)?;
                }
                self.push("?>", limit)?;
            }
            Event::GeneralRef(reference) => match reference.resolve_char_ref()? {
                Some(character) => {
                    let mut bytes = [0; 4];
                    let character = character.encode_utf8(&mut bytes);
                    self.text(check_text(character)?, limit)?;
                }
                None => {
                    let replacement = entities.expand(reference.as_ref())?;
                    self.text(check_text(replacement)?, limit)?;
                }
            },
            _ => return Err(Error::Syntax("invalid XML literal event")),
        }
        Ok(false)
    }

    /// Append character data.
    fn text(&mut self, text: &str, limit: usize) -> Result<(), Error> {
        self.escaped(text, ['&', '<', '>', '\r'].as_slice(), limit)
    }

    /// Append an attribute or a namespace declaration.
    fn attribute(&mut self, name: &str, value: &str, limit: usize) -> Result<(), Error> {
        self.push(" ", limit)?;
        self.push(name, limit)?;
        self.push("=\"", limit)?;
        self.escaped(value, ['&', '<', '"', '\t', '\n', '\r'].as_slice(), limit)?;
        self.push("\"", limit)
    }

    /// Append `text` with a reference for each character of `special`.
    fn escaped(&mut self, text: &str, special: &[char], limit: usize) -> Result<(), Error> {
        let mut rest = text;
        while let Some(at) = rest.find(special) {
            self.push(&rest[..at], limit)?;
            self.push(
                match rest.as_bytes()[at] {
                    b'&' => "&amp;",
                    b'<' => "&lt;",
                    b'>' => "&gt;",
                    b'"' => "&quot;",
                    b'\t' => "&#x9;",
                    b'\n' => "&#xA;",
                    _ => "&#xD;",
                },
                limit,
            )?;
            // The special characters are ASCII.
            rest = &rest[at + 1..];
        }
        self.push(rest, limit)
    }

    fn push(&mut self, text: &str, limit: usize) -> Result<(), Error> {
        if text.len() > limit - self.text.len() {
            return Err(Error::LiteralLimit { limit });
        }
        self.text.push_str(text);
        Ok(())
    }
}

/// Text of the source, checked, with `\n` for each line end.
fn normalized(text: &str) -> Result<Cow<'_, str>, Error> {
    check_text(text)?;
    if !text.contains('\r') {
        return Ok(Cow::Borrowed(text));
    }
    Ok(Cow::Owned(text.replace("\r\n", "\n").replace('\r', "\n")))
}
