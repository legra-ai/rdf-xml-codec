//! Start tags in [exclusive canonical XML](https://www.w3.org/TR/2002/REC-xml-exc-c14n-20020718/),
//! with an empty prefix list, written one after another.

use std::borrow::Cow;
use std::collections::HashMap;

use quick_xml::events::BytesStart;

use super::text::CanonicalText;
use crate::Error;
use crate::local_entities::LocalEntities;
use crate::scopes::NamespaceScopes;
use crate::xml_name::QualifiedName;

/// An attribute that waits for the others of its start tag.
struct Attribute<'a> {
    /// The namespace name as the document declares it; empty without a prefix.
    namespace: &'a str,
    local: &'a str,
    written: &'a str,
    value: Cow<'a, str>,
}

impl Attribute<'_> {
    /// Canonical XML orders attributes by namespace and then by local name.
    const fn key(&self) -> (&str, &str) {
        (self.namespace, self.local)
    }
}

/// A namespace declaration that holds in the text from an element at `depth`.
struct Mark {
    declaration: usize,
    depth: usize,
    /// The declaration of the same prefix that held before.
    outer: Option<usize>,
}

/// Which namespace declarations hold at a place in the text.
///
/// A declaration is written on the first element that uses it, and holds until
/// the end of that element. Those of the source are known by their index in
/// the scopes, so nothing of them is copied here.
#[derive(Default)]
pub(super) struct ExclusiveTags {
    // bounded: one entry for each declaration in scope.
    holds: Vec<bool>,
    // bounded: one entry for each `true` in `holds`.
    marks: Vec<Mark>,
    /// The innermost declaration of each prefix that holds. The declarations
    /// that the text does not have are never looked at, however many there are.
    // bounded: at most one entry for each of `marks`. Its prefix is a second
    // copy of one that `HeldText` counts with its declaration, so with these
    // the text takes less than twice the limit.
    innermost: HashMap<Box<str>, usize>,
    /// Those that the start tag being written needs.
    // bounded: the prefixes of one start tag; the allocation is reused.
    needed: Vec<usize>,
}

impl ExclusiveTags {
    /// Write the start tag `start` of an element at `depth` in the literal.
    pub(super) fn start(
        &mut self,
        start: &BytesStart<'_>,
        depth: usize,
        scopes: &NamespaceScopes,
        entities: &LocalEntities,
        text: &mut CanonicalText,
        limit: usize,
    ) -> Result<(), Error> {
        self.needed.clear();
        if let Some(declaration) = scopes.element_declaration(start.name())? {
            self.need(declaration, depth, scopes);
        }
        // bounded: the attributes of one start tag, capped by the per-event input budget.
        let mut attributes = Vec::new();
        for attr in start.attributes() {
            let attr = attr.map_err(|_| Error::Syntax("invalid XML literal attribute"))?;
            let written = attr.key.into_inner();
            let name = QualifiedName::parse(attr.key)?;
            if name.is_declaration() {
                continue;
            }
            let value = entities.normalize_value(attr)?;
            let namespace = match name.prefix() {
                Some(prefix) => {
                    let declaration = scopes.name_declaration(prefix, name.local())?;
                    self.need(declaration, depth, scopes);
                    scopes.namespace_of(declaration).unwrap_or_default()
                }
                None => "",
            };
            attributes.push(Attribute {
                namespace,
                local: name.local(),
                written,
                value,
            });
        }
        attributes.sort_unstable_by(|a, b| a.key().cmp(&b.key()));
        if attributes
            .array_windows()
            .any(|[one, next]| one.key() == next.key())
        {
            return Err(Error::Syntax("duplicate expanded XML literal attribute"));
        }
        self.needed
            .sort_unstable_by_key(|&declaration| scopes.label_of(declaration));

        text.push(["<", start.name().into_inner()], limit)?;
        for &declaration in &self.needed {
            let label = scopes.label_of(declaration);
            let name = if label.is_empty() { "xmlns" } else { "xmlns:" };
            let namespace = scopes.namespace_of(declaration).unwrap_or_default();
            text.attribute([name, label], namespace, limit)?;
        }
        for attribute in &attributes {
            text.attribute([attribute.written, ""], &attribute.value, limit)?;
        }
        text.push([">"], limit)
    }

    /// Leave the element at `depth`.
    pub(super) fn end(&mut self, depth: usize, scopes: &NamespaceScopes) {
        while let Some(mark) = self.marks.pop_if(|mark| mark.depth == depth) {
            self.holds[mark.declaration] = false;
            let label = scopes.label_of(mark.declaration);
            match mark.outer {
                Some(outer) => {
                    if let Some(innermost) = self.innermost.get_mut(label) {
                        *innermost = outer;
                    }
                }
                None => {
                    self.innermost.remove(label);
                }
            }
        }
    }

    /// The element at `depth` uses `declaration`. It is written there, unless
    /// the text already binds the prefix to the same namespace.
    fn need(&mut self, declaration: usize, depth: usize, scopes: &NamespaceScopes) {
        if self.holds(declaration) || scopes.is_predeclared(declaration) {
            return;
        }
        // An outer declaration of the prefix that holds, whatever it says.
        let label = scopes.label_of(declaration);
        let outer = match self.innermost.get_mut(label) {
            Some(innermost) => Some(std::mem::replace(innermost, declaration)),
            None => {
                self.innermost.insert(label.into(), declaration);
                None
            }
        };
        let bound = outer.and_then(|at| scopes.namespace_of(at));
        // Nothing binds the default namespace at first, and `xmlns=""` says so.
        if bound != scopes.namespace_of(declaration) {
            self.needed.push(declaration);
        }
        if self.holds.len() <= declaration {
            self.holds.resize(declaration + 1, false);
        }
        self.holds[declaration] = true;
        self.marks.push(Mark {
            declaration,
            depth,
            outer,
        });
    }

    fn holds(&self, declaration: usize) -> bool {
        self.holds.get(declaration).is_some_and(|&holds| holds)
    }
}
