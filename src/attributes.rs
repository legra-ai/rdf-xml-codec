//! Classification of RDF/XML attributes and XML name validation.

use std::borrow::Cow;
use std::collections::BTreeMap;

use iri_rfc3987::IriRef;
use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, attributes::Attribute};
use quick_xml::name::{NamespaceResolver, PrefixDeclaration, QName, ResolveResult};

use crate::terms::check_text;
use crate::{Error, ITS, RDF, Syntax, XML};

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
        resolver: &NamespaceResolver,
        element: &BytesStart<'_>,
        syntax: Syntax,
    ) -> Result<Self, Error> {
        let mut result = Self::default();
        for attr in element.attributes() {
            let attr = attr.map_err(|_| Error::Syntax("invalid attribute"))?;
            if let Some(prefix) = attr.key.as_namespace_binding() {
                validate_namespace(prefix, &attr.value)?;
                continue;
            }
            let name = QName(attr.key.as_ref());
            let (namespace, local) = resolver.resolve_attribute(name);
            let value = attr.normalized_value(XmlVersion::Explicit1_0)?;
            check_text(&value)?;
            let destination = match (namespace, local.as_ref()) {
                (ResolveResult::Bound(namespace), "base") if namespace.0 == XML => &mut result.base,
                (ResolveResult::Bound(namespace), "lang") if namespace.0 == XML => {
                    &mut result.language
                }
                (namespace, local) => {
                    let prefix = name.prefix();
                    let xml_name = prefix.as_ref().map_or(local, AsRef::as_ref);
                    if !matches!(namespace, ResolveResult::Unknown(_))
                        && xml_name
                            .get(..3)
                            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("xml"))
                    {
                        continue;
                    }
                    let (namespace, local) = expanded(namespace, local)?;
                    // Classify by expanded IRI: a namespace extending the RDF
                    // namespace can still spell an RDF syntax name.
                    let rdf_local: Option<Cow<'_, str>> =
                        namespace.strip_prefix(RDF).map(|rest| {
                            if rest.is_empty() {
                                Cow::Borrowed(local)
                            } else {
                                Cow::Owned(format!("{rest}{local}"))
                            }
                        });
                    match (rdf_local.as_deref(), namespace.as_ref(), local) {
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
                            let mut predicate =
                                String::with_capacity(namespace.len() + local.len());
                            predicate.push_str(&namespace);
                            predicate.push_str(local);
                            if result
                                .properties
                                .insert(predicate, value.into_owned())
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

pub(crate) fn expanded<'a>(
    namespace: ResolveResult<'a>,
    local: &'a str,
) -> Result<(Cow<'a, str>, &'a str), Error> {
    let ResolveResult::Bound(namespace) = namespace else {
        return Err(Error::Syntax("expected a namespace-qualified name"));
    };
    // Every bound namespace was declared by an element whose declarations
    // `Attributes::parse` validates before any of its statements are emitted.
    let namespace = normalized_namespace(namespace.0)?;
    let local = check_text(local)?;
    if !ncname(local) {
        return Err(Error::Syntax("invalid XML local name"));
    }
    Ok((namespace, local))
}

fn normalized_namespace(raw: &str) -> Result<Cow<'_, str>, Error> {
    Ok(Attribute {
        key: QName("xmlns"),
        value: Cow::Borrowed(raw),
    }
    .normalized_value(XmlVersion::Explicit1_0)?)
}

pub(crate) fn normalize_namespace(raw: &str) -> Result<Cow<'_, str>, Error> {
    let namespace = normalized_namespace(raw)?;
    check_text(&namespace)?;
    IriRef::parse(&namespace).map_err(|_| Error::Syntax("invalid namespace IRI reference"))?;
    Ok(namespace)
}

pub(crate) fn validate_namespace(prefix: PrefixDeclaration<'_>, raw: &str) -> Result<(), Error> {
    let namespace = normalize_namespace(raw)?;
    let is_xml = prefix == PrefixDeclaration::Named("xml");
    if is_xml != (namespace == XML)
        || prefix == PrefixDeclaration::Named("xmlns")
        || namespace == "http://www.w3.org/2000/xmlns/"
    {
        return Err(Error::Syntax(
            "invalid namespace binding of a reserved XML name",
        ));
    }
    Ok(())
}

// XML 1.0 Fifth Edition NameStartChar and NameChar, excluding colon.
pub(crate) fn ncname_start(c: char) -> bool {
    matches!(c, 'A'..='Z' | '_' | 'a'..='z' | '\u{c0}'..='\u{d6}'
        | '\u{d8}'..='\u{f6}' | '\u{f8}'..='\u{2ff}' | '\u{370}'..='\u{37d}'
        | '\u{37f}'..='\u{1fff}' | '\u{200c}'..='\u{200d}' | '\u{2070}'..='\u{218f}'
        | '\u{2c00}'..='\u{2fef}' | '\u{3001}'..='\u{d7ff}' | '\u{f900}'..='\u{fdcf}'
        | '\u{fdf0}'..='\u{fffd}' | '\u{10000}'..='\u{effff}')
}

pub(crate) fn ncname_char(c: char) -> bool {
    ncname_start(c)
        || matches!(c, '-' | '.' | '0'..='9' | '\u{b7}' | '\u{300}'..='\u{36f}'
            | '\u{203f}'..='\u{2040}')
}

pub(crate) fn ncname(value: &str) -> bool {
    let mut chars = value.chars();
    chars.next().is_some_and(ncname_start) && chars.all(ncname_char)
}
