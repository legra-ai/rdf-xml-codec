//! Serialize XML Infoset content while retaining in-scope namespaces.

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
        entities: &LocalEntities,
    ) -> Result<bool, Error> {
        match event {
            Event::Start(start) => {
                if self.depth == remaining_depth {
                    return Err(Error::DepthLimit { limit: depth_limit });
                }
                scopes.element(start.name())?;
                // bounded: the attributes of one start tag, capped by the per-event input budget.
                let mut names = HashSet::new();
                for attr in start.attributes() {
                    let attr = attr.map_err(|_| Error::Syntax("invalid XML literal attribute"))?;
                    let name = QualifiedName::parse(attr.key)?;
                    let value = entities.normalize(&attr)?;
                    check_text(&value)?;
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
                self.push("<", limit)?;
                self.normalized(
                    start.as_ref().trim_end_matches([' ', '\t', '\r', '\n']),
                    limit,
                )?;
                if self.depth == 0 {
                    for binding in scopes.inherited() {
                        self.push(" xmlns", limit)?;
                        if !binding.label().is_default() {
                            self.push(":", limit)?;
                            self.push(binding.label().as_str(), limit)?;
                        }
                        self.push("=\"", limit)?;
                        let namespace = binding.namespace().unwrap_or_default();
                        self.push(&quick_xml::escape::escape(namespace), limit)?;
                        self.push("\"", limit)?;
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
                self.normalized(text.as_ref(), limit)?;
            }
            Event::CData(text) => {
                self.push("<![CDATA[", limit)?;
                self.normalized(text.as_ref(), limit)?;
                self.push("]]>", limit)?;
            }
            Event::Comment(text) => {
                self.push("<!--", limit)?;
                self.normalized(text.as_ref(), limit)?;
                self.push("-->", limit)?;
            }
            Event::PI(text) => {
                self.push("<?", limit)?;
                self.normalized(text.as_ref(), limit)?;
                self.push("?>", limit)?;
            }
            Event::GeneralRef(reference) => {
                if let Some(value) = reference.resolve_char_ref()? {
                    check_text(value.encode_utf8(&mut [0; 4]))?;
                } else if !matches!(reference.as_ref(), "amp" | "lt" | "gt" | "quot" | "apos") {
                    return Err(Error::Syntax("undeclared XML literal entity"));
                }
                self.push("&", limit)?;
                self.push(reference.as_ref(), limit)?;
                self.push(";", limit)?;
            }
            _ => return Err(Error::Syntax("invalid XML literal event")),
        }
        Ok(false)
    }

    fn normalized(&mut self, text: &str, limit: usize) -> Result<(), Error> {
        check_text(text)?;
        let mut remaining = text;
        while let Some((before, after)) = remaining.split_once('\r') {
            self.push(before, limit)?;
            self.push("\n", limit)?;
            remaining = after.strip_prefix('\n').unwrap_or(after);
        }
        self.push(remaining, limit)
    }

    fn push(&mut self, text: &str, limit: usize) -> Result<(), Error> {
        if text.len() > limit - self.text.len() {
            return Err(Error::LiteralLimit { limit });
        }
        self.text.push_str(text);
        Ok(())
    }
}
