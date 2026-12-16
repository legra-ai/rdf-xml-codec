//! Element and attribute names of the writer's RDF/XML vocabulary.

use iri_namespace::{
    Abbreviation, LocalGrammar, NameSyntax, PrefixLabel, PrefixMap, PrefixSyntax, QNameSplit,
    RedeclarationPolicy,
};
use iri_rfc3987::Iri;

use super::WriteError;
use crate::attributes::reserved_rdf_name;
use crate::{ITS, RDF, Syntax, XML};

const XMLNS: &str = "http://www.w3.org/2000/xmlns/";
/// The prefix declared on a property element whose namespace has no
/// document-level declaration.
const PROPERTY_PREFIX: &str = "p";

/// How a predicate is written as a property element name.
pub(super) enum PropertyName<'a> {
    /// A QName whose prefix is declared on the document element.
    Declared(String),
    /// A QName that needs its own `xmlns:p` declaration.
    Split { namespace: &'a str, local: &'a str },
}

impl PropertyName<'_> {
    /// The element QName.
    pub(super) fn qname(&self) -> String {
        match self {
            Self::Declared(qname) => qname.clone(),
            Self::Split { local, .. } => format!("{PROPERTY_PREFIX}:{local}"),
        }
    }

    /// The fresh namespace declaration, as `(attribute name, namespace)`.
    pub(super) fn declaration(&self) -> Option<(String, &str)> {
        match self {
            Self::Declared(_) => None,
            Self::Split { namespace, .. } => Some((format!("xmlns:{PROPERTY_PREFIX}"), namespace)),
        }
    }
}

/// The namespaces declared on the document element and the QNames the
/// writer derives from them.
pub(super) struct Names {
    prefixes: PrefixMap,
    syntax: Syntax,
    pub(super) about: String,
    pub(super) resource: String,
    pub(super) node_id: String,
    pub(super) datatype: String,
    pub(super) parse_type: String,
    pub(super) its_dir: String,
    pub(super) description: String,
    /// The document end tag.
    pub(super) end: String,
    /// The document start tag with its namespace declarations.
    pub(super) start: String,
}

impl Names {
    pub(super) fn new(rdf12: bool) -> Self {
        let mut prefixes = PrefixMap::new(RedeclarationPolicy::Reject);
        let mut bindings = vec![("rdf", RDF)];
        if rdf12 {
            bindings.push(("its", ITS));
        }
        let mut declarations = String::new();
        for (label, namespace) in &bindings {
            let declared = prefixes.declare(
                PrefixLabel::try_new((*label).to_owned()).expect("writer prefixes are NCNames"),
                Iri::parse_owned((*namespace).to_owned()).expect("writer namespaces are IRIs"),
            );
            declared.expect("writer prefixes are distinct");
            declarations.push(' ');
            declarations.push_str(&PrefixSyntax::RdfXml.format_declaration(label, namespace));
        }
        let mut names = Self {
            prefixes,
            syntax: if rdf12 { Syntax::Rdf12 } else { Syntax::Rdf11 },
            about: String::new(),
            resource: String::new(),
            node_id: String::new(),
            datatype: String::new(),
            parse_type: String::new(),
            its_dir: String::new(),
            description: String::new(),
            end: String::new(),
            start: String::new(),
        };
        names.about = names.declared(&format!("{RDF}about"));
        names.resource = names.declared(&format!("{RDF}resource"));
        names.node_id = names.declared(&format!("{RDF}nodeID"));
        names.datatype = names.declared(&format!("{RDF}datatype"));
        names.parse_type = names.declared(&format!("{RDF}parseType"));
        names.description = names.declared(&format!("{RDF}Description"));
        let root = names.declared(&format!("{RDF}RDF"));
        names.end = format!("</{root}>\n");
        names.start = if rdf12 {
            names.its_dir = names.declared(&format!("{ITS}dir"));
            let version = names.declared(&format!("{RDF}version"));
            let its_version = names.declared(&format!("{ITS}version"));
            format!("<{root}{declarations} {version}=\"1.2\" {its_version}=\"2.0\">\n")
        } else {
            format!("<{root}{declarations}>\n")
        };
        names
    }

    /// The QName of an IRI in a namespace declared by the writer itself.
    fn declared(&self, iri: &str) -> String {
        let abbreviation = self.prefixes.abbreviate_str(iri, NameSyntax::RdfXml);
        assert!(
            abbreviation.is_prefixed(),
            "writer vocabulary IRIs have declared QNames"
        );
        abbreviation.render(NameSyntax::RdfXml)
    }

    /// The property element name of `predicate`.
    pub(super) fn property<'a>(&self, predicate: &'a str) -> Result<PropertyName<'a>, WriteError> {
        if let Some(local) = predicate.strip_prefix(RDF)
            && (matches!(local, "li" | "Description") || reserved_rdf_name(local, self.syntax))
        {
            return Err(WriteError::Unsupported("reserved RDF predicate name"));
        }
        let abbreviation = self.prefixes.abbreviate_str(predicate, NameSyntax::RdfXml);
        if let Abbreviation::Prefixed { .. } = abbreviation {
            return Ok(PropertyName::Declared(
                abbreviation.render(NameSyntax::RdfXml),
            ));
        }
        QNameSplit::of(predicate)
            .and_then(|split| Self::declarable(predicate, split))
            .ok_or_else(|| WriteError::UnwritablePredicate {
                predicate: predicate.to_owned(),
            })
    }

    /// The split with the longest local name inside the `NCName` tail found
    /// by `split` whose namespace can be declared. A split that lands inside
    /// a percent-encoding (`…%C3%A9name`) moves right to a later name start.
    fn declarable<'a>(predicate: &'a str, split: QNameSplit<'a>) -> Option<PropertyName<'a>> {
        let tail = split.namespace().len();
        predicate[tail..]
            .char_indices()
            .map(|(offset, _)| predicate.split_at(tail + offset))
            .find(|(namespace, local)| {
                LocalGrammar::NcName.validate(local).is_ok()
                    && *namespace != XML
                    && *namespace != XMLNS
                    && Iri::parse(namespace).is_ok()
            })
            .map(|(namespace, local)| PropertyName::Split { namespace, local })
    }
}
