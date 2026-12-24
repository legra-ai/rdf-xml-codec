//! Terms with nothing nested in them, and triple terms.

use rdf_structural_model::{Literal, LiteralFacets, Subject, Term, Triple};

use super::{Form1Error, Form1Writer, names::Names, xml::Xml};
use crate::{ITS, RDF_TYPE};

const XSD_STRING: &str = "http://www.w3.org/2001/XMLSchema#string";

impl Form1Writer<'_> {
    /// Call `see` with every namespace that a document with `triple` may need
    /// a prefix for: those of element names. Any other IRI is written in full.
    pub fn namespaces(triple: &Triple, see: &mut dyn FnMut(&str)) {
        if let Some((namespace, _)) = Names::split(triple.predicate().as_str()) {
            see(namespace);
        }
        match triple.object() {
            Term::Iri(iri) if triple.predicate().as_str() == RDF_TYPE => {
                if let Some((namespace, _)) = Names::split(iri.as_str()) {
                    see(namespace);
                }
            }
            Term::Literal(literal) => {
                if let LiteralFacets::Directional { .. } = literal.metadata().facets() {
                    see(ITS);
                }
            }
            Term::Triple(nested) => Self::namespaces(nested, see),
            Term::Iri(_) | Term::BlankNode(_) => {}
            Term::Extension(never) => match *never {},
        }
    }

    pub(super) fn literal(
        &mut self,
        name: &str,
        literal: &Literal<String>,
    ) -> Result<(), Form1Error> {
        let mut tag = name.to_owned();
        let datatype = literal.metadata().datatype().as_str();
        match literal.metadata().facets() {
            LiteralFacets::None if datatype == XSD_STRING => {}
            LiteralFacets::None => self.names.reference(&mut tag, "datatype", datatype)?,
            LiteralFacets::Language(language) => {
                Xml::append(&mut tag, "xml:lang", language.as_str())?;
            }
            LiteralFacets::Directional {
                language,
                direction,
            } => {
                Xml::append(&mut tag, "xml:lang", language.as_str())?;
                let its = self.names.prefix(ITS)?;
                Xml::append(&mut tag, &format!("{its}:dir"), direction.as_str())?;
                (self.has_rdf12, self.has_direction) = (true, true);
            }
        }
        let text = Xml::text(literal.lexical())?;
        self.xml.line(&format!("<{tag}>{text}</{name}>"));
        Ok(())
    }

    /// A triple term: a node element with one property element. This calls
    /// itself for nested ones, which the ordering limits to a few levels.
    pub(super) fn triple(&mut self, name: &str, triple: &Triple) -> Result<(), Form1Error> {
        self.has_rdf12 = true;
        self.start_as(name, "Triple")?;
        let description = self.names.rdf("Description");
        let mut tag = description.clone();
        match triple.subject() {
            Subject::Iri(iri) => self.names.reference(&mut tag, "about", iri.as_str())?,
            Subject::BlankNode(node) => self.names.reference(&mut tag, "nodeID", node.label())?,
            Subject::Extension(never) => match *never {},
        }
        self.xml.start(&tag, description)?;
        let name = self.names.property(triple.predicate())?;
        match triple.object() {
            Term::Iri(iri) => self.leaf(&name, "resource", iri.as_str())?,
            Term::BlankNode(node) => self.leaf(&name, "nodeID", node.label())?,
            Term::Literal(literal) => self.literal(&name, literal)?,
            Term::Triple(nested) => self.triple(&name, nested)?,
            Term::Extension(never) => match *never {},
        }
        self.xml.end();
        self.xml.end();
        Ok(())
    }

    /// An empty element with one attribute.
    pub(super) fn leaf(
        &mut self,
        name: &str,
        attribute: &str,
        value: &str,
    ) -> Result<(), Form1Error> {
        let mut tag = name.to_owned();
        self.names.reference(&mut tag, attribute, value)?;
        self.xml.line(&format!("<{tag}/>"));
        Ok(())
    }

    /// Start a property element with an `rdf:parseType`.
    pub(super) fn start_as(&mut self, name: &str, parse_type: &str) -> Result<(), Form1Error> {
        let mut tag = name.to_owned();
        self.names.reference(&mut tag, "parseType", parse_type)?;
        self.xml.start(&tag, name.to_owned())
    }
}
