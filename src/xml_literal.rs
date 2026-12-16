//! Serialize XML Infoset content while retaining in-scope namespaces.

use std::collections::HashSet;

use quick_xml::XmlVersion;
use quick_xml::events::Event;
use quick_xml::name::{NamespaceResolver, PrefixDeclaration, QName, ResolveResult};

use crate::{Error, XmlLiteralMode, check_text, ncname, normalize_namespace, validate_namespace};

#[derive(Default)]
pub(crate) struct Fragment {
    text: String,
    depth: usize,
}

impl Fragment {
    pub(crate) fn finish<E>(self, mode: XmlLiteralMode, limit: usize) -> Result<String, Error<E>> {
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
    pub(crate) fn consume<E>(
        &mut self,
        event: Event<'_>,
        resolver: &NamespaceResolver,
        limit: usize,
        remaining_depth: usize,
        depth_limit: usize,
    ) -> Result<bool, Error<E>> {
        match event {
            Event::Start(start) => {
                if self.depth == remaining_depth {
                    return Err(Error::DepthLimit { limit: depth_limit });
                }
                check_name(start.name())?;
                if matches!(
                    resolver.resolve_element(start.name()).0,
                    ResolveResult::Unknown(_)
                ) {
                    return Err(Error::Syntax("undeclared XML literal prefix"));
                }
                let mut names = HashSet::new();
                for attr in start.attributes() {
                    let attr = attr.map_err(|_| Error::Syntax("invalid XML literal attribute"))?;
                    check_name(attr.key)?;
                    let value = attr.normalized_value(XmlVersion::Explicit1_0)?;
                    check_text(&value)?;
                    if let Some(prefix) = attr.key.as_namespace_binding() {
                        validate_namespace(prefix, &attr.value)?;
                        continue;
                    }
                    let (namespace, local) = resolver.resolve_attribute(attr.key);
                    let namespace = match namespace {
                        ResolveResult::Unknown(_) => {
                            return Err(Error::Syntax("undeclared XML literal attribute prefix"));
                        }
                        ResolveResult::Unbound => None,
                        ResolveResult::Bound(namespace) => Some(normalize_namespace(namespace.0)?),
                    };
                    if !names.insert((namespace, local.as_ref().to_owned())) {
                        return Err(Error::Syntax("duplicate expanded XML literal attribute"));
                    }
                }
                self.push("<", limit)?;
                self.normalized(
                    start.as_ref().trim_end_matches([' ', '\t', '\r', '\n']),
                    limit,
                )?;
                if self.depth == 0 {
                    for (prefix, namespace) in resolver.bindings() {
                        if resolver
                            .bindings_of(resolver.level())
                            .any(|(declared, _)| declared == prefix)
                        {
                            continue;
                        }
                        self.push(" xmlns", limit)?;
                        if let PrefixDeclaration::Named(prefix) = prefix {
                            self.push(":", limit)?;
                            self.push(prefix, limit)?;
                        }
                        self.push("=\"", limit)?;
                        let normalized = normalize_namespace(namespace.0)?;
                        self.push(&quick_xml::escape::escape(normalized), limit)?;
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

    fn normalized<E>(&mut self, text: &str, limit: usize) -> Result<(), Error<E>> {
        check_text(text)?;
        let mut remaining = text;
        while let Some((before, after)) = remaining.split_once('\r') {
            self.push(before, limit)?;
            self.push("\n", limit)?;
            remaining = after.strip_prefix('\n').unwrap_or(after);
        }
        self.push(remaining, limit)
    }

    fn push<E>(&mut self, text: &str, limit: usize) -> Result<(), Error<E>> {
        if text.len() > limit - self.text.len() {
            return Err(Error::LiteralLimit { limit });
        }
        self.text.push_str(text);
        Ok(())
    }
}

fn check_name<E>(name: QName<'_>) -> Result<(), Error<E>> {
    let valid = match name.as_ref().split_once(':') {
        Some((prefix, local)) => ncname(prefix) && ncname(local),
        None => ncname(name.as_ref()),
    };
    if valid {
        Ok(())
    } else {
        Err(Error::Syntax("invalid XML literal qualified name"))
    }
}
