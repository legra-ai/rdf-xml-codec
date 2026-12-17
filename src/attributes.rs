//! Classification of RDF/XML attributes.

use std::borrow::Cow;
use std::collections::BTreeMap;

use iri_rfc3987::Iri;
use quick_xml::events::BytesStart;

use crate::local_entities::LocalEntities;
use crate::scopes::{AttributeName, NamespaceScopes};
use crate::terms::check_text;
use crate::{Error, ITS, RDF, Syntax};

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
}

impl<'e> Attributes<'e> {
    pub(crate) fn parse(
        scopes: &mut NamespaceScopes,
        element: &'e BytesStart<'_>,
        syntax: Syntax,
        entities: &LocalEntities,
    ) -> Result<Self, Error> {
        let mut result = Self::default();
        // Distinct written names expand to distinct names, so the expanded
        // duplicate checks below also refuse repeated written names. Only
        // ignored `xml` names need the tokenizer's own check.
        let mut ignored_names = false;
        let mut attributes = element.attributes();
        attributes.with_checks(false);
        for attr in attributes {
            let attr = attr.map_err(|_| Error::Syntax("invalid attribute"))?;
            if attr.key.as_namespace_binding().is_some() {
                continue;
            }
            let key = attr.key;
            let value = entities.normalize_value(attr)?;
            check_text(&value)?;
            let destination = match scopes.rdf_attribute(key)? {
                AttributeName::XmlBase => &mut result.base,
                AttributeName::XmlLang => &mut result.language,
                AttributeName::XmlReserved => {
                    ignored_names = true;
                    continue;
                }
                AttributeName::Unqualified => {
                    return Err(Error::Syntax("expected a namespace-qualified name"));
                }
                AttributeName::Qualified(name) => {
                    match (
                        name.as_str().strip_prefix(RDF),
                        name.namespace(),
                        name.local(),
                    ) {
                        (Some("about"), _, _) => &mut result.about,
                        (Some("nodeID"), _, _) => &mut result.node_id,
                        (Some("ID"), _, _) => &mut result.id,
                        (Some("resource"), _, _) => &mut result.resource,
                        (Some("datatype"), _, _) => &mut result.datatype,
                        (Some("parseType"), _, _) => &mut result.parse_type,
                        (Some("annotation"), _, _) if syntax == Syntax::Rdf12 => {
                            &mut result.annotation
                        }
                        (Some("annotationNodeID"), _, _) if syntax == Syntax::Rdf12 => {
                            &mut result.annotation_node_id
                        }
                        (Some("version"), _, _) if syntax == Syntax::Rdf12 => {
                            &mut result.rdf_version
                        }
                        (_, ITS, "dir") if syntax == Syntax::Rdf12 => &mut result.direction,
                        (_, ITS, "version") if syntax == Syntax::Rdf12 => &mut result.its_version,
                        (Some(name), _, _)
                            if name == "li"
                                || name == "Description"
                                || reserved_rdf_name(name, syntax) =>
                        {
                            return Err(Error::Syntax("reserved RDF attribute"));
                        }
                        _ => {
                            if result
                                .properties
                                .insert(name.into_owned().into_iri(), value.into_owned())
                                .is_some()
                            {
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
        Ok(result)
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
