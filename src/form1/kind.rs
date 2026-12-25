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
    const INDIVIDUAL: &'static str = "http://www.w3.org/2002/07/owl#NamedIndividual";

    /// Whether the element name says all that `property` does.
    pub(super) fn is_all(property: &Property, hidden: Option<&str>) -> bool {
        let [Value::Iri(iri)] = property.values() else {
            return false;
        };
        property.predicate().as_str() == RDF_TYPE && hidden == Some(iri.as_str())
    }
}

impl Form1Writer<'_> {
    /// The type that names the element of a node. The others are properties.
    /// This is the only place that decides it.
    ///
    /// It is `owl:NamedIndividual` if the node has that type, as in the files of
    /// OWL tools. Else it is the first type, in the order of the document, that
    /// XML can use as a name.
    pub(super) fn element_type<'t>(
        &mut self,
        tree: &'t SubjectTree,
        node: NodeId,
    ) -> Result<Option<Kind<'t>>, Form1Error> {
        let mut properties = tree.properties(node).iter();
        let Some(property) = properties.position(|it| it.predicate().as_str() == RDF_TYPE) else {
            return Ok(None);
        };
        let types = tree.properties(node)[property].values().iter().enumerate();
        let types = types.filter_map(|(value, kind)| match kind {
            Value::Iri(iri) => Some((value, iri)),
            _ => None,
        });
        let individual = types
            .clone()
            .find(|(_, it)| it.as_str() == Kind::INDIVIDUAL);
        for (value, iri) in individual.into_iter().chain(types) {
            if let Some(name) = self.names.element(iri)? {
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
