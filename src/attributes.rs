//! Classification of RDF/XML attributes.

use std::borrow::Cow;
use std::collections::BTreeMap;

use iri_rfc3987::Iri;
use quick_xml::events::BytesStart;

use crate::held::HeldText;
use crate::local_entities::LocalEntities;
use crate::loss::LossKind;
use crate::losses::LossLog;
use crate::scopes::{AttributeName, NamespaceScopes};
use crate::{Error, ITS, RDF_TYPE, Syntax};

mod lexer;

use lexer::AttributeLexer;

/// The RDF/XML syntax attributes and property attributes of one element.
#[derive(Default)]
pub(crate) struct Attributes<'e> {
    pub(crate) base: Option<Cow<'e, str>>,
    pub(crate) language: Option<Cow<'e, str>>,
    pub(crate) rdf_version: Option<Cow<'e, str>>,
    pub(crate) direction: Option<Cow<'e, str>>,
    pub(crate) its_version: Option<Cow<'e, str>>,
    pub(crate) about: Option<Cow<'e, str>>,
    pub(crate) node_id: Option<Cow<'e, str>>,
    pub(crate) id: Option<Cow<'e, str>>,
    pub(crate) annotation: Option<Cow<'e, str>>,
    pub(crate) annotation_node_id: Option<Cow<'e, str>>,
    pub(crate) resource: Option<Cow<'e, str>>,
    pub(crate) datatype: Option<Cow<'e, str>>,
    pub(crate) parse_type: Option<Cow<'e, str>>,
    // bounded: the attributes of one start tag, capped by the per-event input budget.
    pub(crate) properties: BTreeMap<Iri<String>, String>,
    /// What `properties` counts in the [`HeldText`].
    pub(crate) property_bytes: usize,
}

impl<'e> Attributes<'e> {
    /// Classify the attributes of `element` into these empty attributes,
    /// filled in place instead of returned by value.
    pub(crate) fn read(
        &mut self,
        scopes: &mut NamespaceScopes,
        element: &'e BytesStart<'_>,
        syntax: Syntax,
        entities: &LocalEntities,
        losses: &mut LossLog,
    ) -> Result<(), Error> {
        // Distinct written names expand to distinct names, so the expanded
        // duplicate checks below also refuse repeated written names. Only
        // ignored `xml` names need the tokenizer's own check.
        let mut ignored_names = false;
        for attr in AttributeLexer::new(element.attributes_raw()) {
            let attr = attr?;
            if attr.key.as_namespace_binding().is_some() {
                continue;
            }
            let key = attr.key;
            let value = entities.normalize_value(attr)?;
            let destination = match scopes.rdf_attribute(key)? {
                AttributeName::XmlBase => &mut self.base,
                AttributeName::XmlLang => &mut self.language,
                AttributeName::XmlReserved => {
                    ignored_names = true;
                    if key.0 != "xml:space" {
                        losses.note(LossKind::ReservedAttribute, key.0);
                    }
                    continue;
                }
                AttributeName::Unqualified => {
                    return Err(Error::Syntax("expected a namespace-qualified name"));
                }
                AttributeName::Qualified(name) => {
                    match (name.rdf_local(), name.namespace(), name.local()) {
                        (Some("about"), _, _) => &mut self.about,
                        (Some("nodeID"), _, _) => &mut self.node_id,
                        (Some("ID"), _, _) => &mut self.id,
                        (Some("resource"), _, _) => &mut self.resource,
                        (Some("datatype"), _, _) => &mut self.datatype,
                        (Some("parseType"), _, _) => &mut self.parse_type,
                        (Some("annotation"), _, _) if syntax == Syntax::Rdf12 => {
                            &mut self.annotation
                        }
                        (Some("annotationNodeID"), _, _) if syntax == Syntax::Rdf12 => {
                            &mut self.annotation_node_id
                        }
                        (Some("version"), _, _) if syntax == Syntax::Rdf12 => &mut self.rdf_version,
                        (_, ITS, "dir") if syntax == Syntax::Rdf12 => &mut self.direction,
                        (_, ITS, "version") if syntax == Syntax::Rdf12 => &mut self.its_version,
                        (Some(name), _, _)
                            if name == "li"
                                || name == "Description"
                                || reserved_rdf_name(name, syntax) =>
                        {
                            return Err(Error::Syntax("reserved RDF attribute"));
                        }
                        _ => {
                            let bytes = HeldText::ENTRY + name.len() + value.len();
                            let name = name.into_owned().into_iri();
                            scopes.held.hold(bytes)?;
                            self.property_bytes += bytes;
                            if self.properties.insert(name, value.into_owned()).is_some() {
                                return Err(Error::Syntax("duplicate expanded attribute name"));
                            }
                            continue;
                        }
                    }
                }
            };
            if destination.replace(value).is_some() {
                return Err(Error::Syntax("duplicate expanded attribute name"));
            }
        }
        if ignored_names {
            for attr in element.attributes() {
                attr.map_err(|_| Error::Syntax("invalid attribute"))?;
            }
        }
        Ok(())
    }
}

impl Attributes<'_> {
    /// Whether the element sets any inherited base, language, direction, or
    /// version state.
    /// The `xml:lang` value when it is the only context change.
    pub(crate) fn language_only(&self) -> Option<&str> {
        let others = self.base.is_some()
            || self.rdf_version.is_some()
            || self.direction.is_some()
            || self.its_version.is_some();
        self.language.as_deref().filter(|_| !others)
    }

    /// How many of these property attributes give a literal.
    pub(crate) fn texts_of(properties: &BTreeMap<Iri<String>, String>) -> usize {
        properties
            .keys()
            .filter(|name| name.as_str() != RDF_TYPE)
            .count()
    }

    /// Whether the element names a reification or annotation of its
    /// statement.
    pub(crate) const fn states_identity(&self) -> bool {
        self.id.is_some() || self.annotation.is_some() || self.annotation_node_id.is_some()
    }

    pub(crate) const fn changes_context(&self) -> bool {
        self.base.is_some()
            || self.language.is_some()
            || self.rdf_version.is_some()
            || self.direction.is_some()
            || self.its_version.is_some()
    }
}

pub(crate) fn reserved_rdf_name(name: &str, syntax: Syntax) -> bool {
    matches!(
        name,
        "RDF"
            | "ID"
            | "about"
            | "parseType"
            | "resource"
            | "nodeID"
            | "datatype"
            | "aboutEach"
            | "aboutEachPrefix"
            | "bagID"
    ) || (syntax == Syntax::Rdf12 && name == "version")
}
