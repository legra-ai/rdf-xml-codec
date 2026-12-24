//! Literals, references and names.

use std::borrow::Cow;

use iri_namespace::{RdfToolkitName, RdfToolkitNameError};
use iri_rfc3987::Iri;
use rdf_structural_model::{Literal, LiteralFacets, Subject};

use super::{DocumentError, DocumentWriter, NameRole};

const XSD_STRING: &str = "http://www.w3.org/2001/XMLSchema#string";

impl DocumentWriter<'_> {
    pub(super) fn literal(&mut self, literal: &Literal<String>) -> Result<(), DocumentError> {
        let datatype = literal.metadata().datatype();
        match literal.metadata().facets() {
            LiteralFacets::Language(language) => {
                self.xml.attribute(&["xml:lang"], None, language.as_str())?;
            }
            LiteralFacets::None if datatype.as_str() == XSD_STRING => {}
            LiteralFacets::None => {
                let name = self.table.names().attribute(datatype.as_str());
                self.reference("datatype", datatype, NameRole::Datatype, name)?;
            }
            LiteralFacets::Directional { .. } => {
                return Err(DocumentError::NotInLayout {
                    subject: format!("{:?}", literal.lexical()),
                    property: datatype.as_str().to_owned(),
                });
            }
        }
        self.xml.characters(literal.lexical())
    }

    /// Write an attribute of the RDF namespace with an IRI as value.
    pub(super) fn reference(
        &mut self,
        attribute: &str,
        iri: &Iri<String>,
        role: NameRole,
        name: Result<Option<RdfToolkitName<'_>>, RdfToolkitNameError>,
    ) -> Result<(), DocumentError> {
        let name = name.map_err(|reason| Self::name_error(role, iri.as_str(), reason))?;
        let (entity, text) = match name {
            Some(name) => (Some(name.prefix()), name.local()),
            None => (None, iri.as_str()),
        };
        let attribute = [self.rdf.as_str(), ":", attribute];
        self.xml.attribute(&attribute, entity, text)
    }

    pub(super) fn element_name<'n>(
        &'n self,
        iri: &'n str,
        role: NameRole,
    ) -> Result<RdfToolkitName<'n>, DocumentError> {
        self.table
            .names()
            .element(iri)
            .map_err(|reason| Self::name_error(role, iri, reason))
    }

    pub(super) fn description(&self) -> Cow<'static, str> {
        Cow::Owned(format!("{}:Description", self.rdf))
    }

    pub(super) fn qualified(name: RdfToolkitName<'_>) -> Cow<'static, str> {
        Cow::Owned(format!("{}:{}", name.prefix(), name.local()))
    }

    pub(super) fn name_error(
        role: NameRole,
        iri: &str,
        reason: RdfToolkitNameError,
    ) -> DocumentError {
        DocumentError::Name {
            role,
            iri: iri.to_owned(),
            reason,
        }
    }

    pub(super) fn named(subject: &Subject) -> String {
        match subject {
            Subject::Iri(iri) => format!("<{iri}>"),
            Subject::BlankNode(node) => format!("_:{}", node.label()),
            Subject::Extension(never) => match *never {},
        }
    }
}
