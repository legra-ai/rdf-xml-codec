//! Classification of RDF/XML attributes.

use std::collections::BTreeMap;

use quick_xml::events::BytesStart;

use crate::local_entities::LocalEntities;
use crate::scopes::NamespaceScopes;
use crate::terms::check_text;
use crate::xml_name::QualifiedName;
use crate::{Error, ITS, RDF, Syntax};

/// The RDF/XML syntax attributes and property attributes of one element.
#[derive(Default)]
pub(crate) struct Attributes {
    pub(crate) base: Option<String>,
    pub(crate) language: Option<String>,
    pub(crate) rdf_version: Option<String>,
    pub(crate) direction: Option<String>,
    pub(crate) its_version: Option<String>,
    pub(crate) about: Option<String>,
    pub(crate) node_id: Option<String>,
    pub(crate) id: Option<String>,
    pub(crate) annotation: Option<String>,
    pub(crate) annotation_node_id: Option<String>,
    pub(crate) resource: Option<String>,
    pub(crate) datatype: Option<String>,
    pub(crate) parse_type: Option<String>,
    // bounded: the attributes of one start tag, capped by the per-event input budget.
    pub(crate) properties: BTreeMap<String, String>,
}

impl Attributes {
    pub(crate) fn parse(
        scopes: &NamespaceScopes,
        element: &BytesStart<'_>,
        syntax: Syntax,
        entities: &LocalEntities,
    ) -> Result<Self, Error> {
        let mut result = Self::default();
        for attr in element.attributes() {
            let attr = attr.map_err(|_| Error::Syntax("invalid attribute"))?;
            if attr.key.as_namespace_binding().is_some() {
                continue;
            }
            let value = entities.normalize(&attr)?;
            check_text(&value)?;
            let name = QualifiedName::parse(attr.key)?;
            let destination = match (name.prefix(), name.local()) {
                (Some("xml"), "base") => &mut result.base,
                (Some("xml"), "lang") => &mut result.language,
                _ if name.is_xml_reserved() => continue,
                _ => {
                    let name = scopes.attribute(name)?.qualified()?;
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
                                .insert(name.as_str().to_owned(), value.into_owned())
                                .is_some()
                            {
                                return Err(Error::Syntax("duplicate expanded attribute name"));
                            }
                            continue;
                        }
                    }
                }
            };
            if destination.replace(value.into_owned()).is_some() {
                return Err(Error::Syntax("duplicate expanded attribute name"));
            }
        }
        Ok(result)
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
