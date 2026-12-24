//! [`Kind`] — the type that is the name of an element.

use rdf_canonical_form::{NodeId, Property, SubjectTree, Value};

use super::{Form1Error, Form1Writer};
use crate::RDF_TYPE;

/// The type that names the element of a node.
pub(super) struct Kind<'t> {
    pub(super) iri: &'t str,
    /// The name of the element.
    pub(super) name: String,
    /// The places of `rdf:type` and of this type.
    pub(super) property: usize,
    pub(super) value: usize,
}

impl Kind<'_> {
    /// Whether the element name says all that `property` does.
    pub(super) fn is_all(property: &Property, hidden: Option<&str>) -> bool {
        let [Value::Iri(iri)] = property.values() else {
            return false;
        };
        property.predicate().as_str() == RDF_TYPE && hidden == Some(iri.as_str())
    }
}

impl Form1Writer<'_> {
    /// The type that names the element of a node: the first one in the order
    /// of the document that XML can use as a name. The others are properties.
    /// This is the only place that decides it.
    pub(super) fn element_type<'t>(
        &mut self,
        tree: &'t SubjectTree,
        node: NodeId,
    ) -> Result<Option<Kind<'t>>, Form1Error> {
        let mut properties = tree.properties(node).iter();
        let Some(property) = properties.position(|it| it.predicate().as_str() == RDF_TYPE) else {
            return Ok(None);
        };
        let types = tree.properties(node)[property].values();
        for (value, kind) in types.iter().enumerate() {
            if let Value::Iri(iri) = kind
                && let Some(name) = self.names.element(iri)?
            {
                let iri = iri.as_str();
                return Ok(Some(Kind {
                    iri,
                    name,
                    property,
                    value,
                }));
            }
        }
        Ok(None)
    }
}
