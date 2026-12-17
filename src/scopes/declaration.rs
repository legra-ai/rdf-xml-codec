//! One parsed `xmlns` attribute.

use iri_namespace::PrefixLabel;
use iri_rfc3987::IriRef;
use quick_xml::events::attributes::Attribute;
use quick_xml::name::PrefixDeclaration;

use crate::local_entities::LocalEntities;
use crate::terms::check_text;
use crate::{Error, XML};

const XMLNS: &str = "http://www.w3.org/2000/xmlns/";

/// One `xmlns` attribute: a label bound to a namespace, or the default
/// namespace undeclared with `xmlns=""`.
pub(super) struct NamespaceDeclaration {
    pub(super) label: PrefixLabel<String>,
    pub(super) namespace: Option<IriRef<String>>,
}

impl NamespaceDeclaration {
    pub(super) fn parse(
        prefix: PrefixDeclaration<'_>,
        attr: &Attribute<'_>,
        entities: &LocalEntities,
    ) -> Result<Self, Error> {
        let namespace = entities.normalize(attr)?;
        check_text(&namespace)?;
        let is_xml = prefix == PrefixDeclaration::Named("xml");
        if is_xml != (namespace == XML)
            || prefix == PrefixDeclaration::Named("xmlns")
            || namespace == XMLNS
        {
            return Err(Error::Syntax(
                "invalid namespace binding of a reserved XML name",
            ));
        }
        let label = match prefix {
            PrefixDeclaration::Default => String::new(),
            PrefixDeclaration::Named(name) => name.to_owned(),
        };
        let label =
            PrefixLabel::try_new(label).map_err(|_| Error::Syntax("invalid namespace prefix"))?;
        if namespace.is_empty() {
            if !label.is_default() {
                return Err(Error::Syntax("empty namespace binding of a prefix"));
            }
            return Ok(Self {
                label,
                namespace: None,
            });
        }
        let namespace = IriRef::parse_owned(namespace.into_owned())
            .map_err(|_| Error::Syntax("invalid namespace IRI reference"))?;
        Ok(Self {
            label,
            namespace: Some(namespace),
        })
    }
}
