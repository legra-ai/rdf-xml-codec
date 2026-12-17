//! Element and attribute names of the writer's RDF/XML vocabulary.

use iri_namespace::{
    LocalGrammar, NameSyntax, PrefixLabel, PrefixMap, PrefixSyntax, QNameSplit, RedeclarationPolicy,
};
use iri_rfc3987::Iri;

use super::WriteError;
use crate::attributes::reserved_rdf_name;
use crate::{ITS, RDF, Syntax, XML};

const XMLNS: &str = "http://www.w3.org/2000/xmlns/";

/// How the writer names an IRI as an XML element or attribute.
#[derive(Clone, Copy)]
pub(super) enum XmlQName<'a> {
    /// `prefix:local` under a prefix declared on the document element.
    Declared {
        prefix: &'static str,
        local: &'a str,
    },
    /// A namespace the writer binds itself, and the local name in it.
    Split(QNameSplit<'a>),
}

impl<'a> XmlQName<'a> {
    /// The namespace the writer must bind, if the name needs one.
    pub(super) fn split(self) -> Option<QNameSplit<'a>> {
        match self {
            Self::Declared { .. } => None,
            Self::Split(split) => Some(split),
        }
    }
}

/// The namespaces declared on the document element and the QNames the
/// writer derives from them.
pub(super) struct Names {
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
        let declared = |iri: String| {
            let abbreviation = prefixes.abbreviate_str(&iri, NameSyntax::RdfXml);
            assert!(
                abbreviation.is_prefixed(),
                "writer vocabulary IRIs have declared QNames"
            );
            abbreviation.render(NameSyntax::RdfXml)
        };
        let root = declared(format!("{RDF}RDF"));
        let (its_dir, start) = if rdf12 {
            let version = declared(format!("{RDF}version"));
            let its_version = declared(format!("{ITS}version"));
            (
                declared(format!("{ITS}dir")),
                format!("<{root}{declarations} {version}=\"1.2\" {its_version}=\"2.0\">\n"),
            )
        } else {
            (String::new(), format!("<{root}{declarations}>\n"))
        };
        Self {
            syntax: if rdf12 { Syntax::Rdf12 } else { Syntax::Rdf11 },
            about: declared(format!("{RDF}about")),
            resource: declared(format!("{RDF}resource")),
            node_id: declared(format!("{RDF}nodeID")),
            datatype: declared(format!("{RDF}datatype")),
            parse_type: declared(format!("{RDF}parseType")),
            description: declared(format!("{RDF}Description")),
            its_dir,
            end: format!("</{root}>\n"),
            start,
        }
    }

    /// The property element name of `predicate`.
    pub(super) fn property<'a>(&self, predicate: &'a str) -> Result<XmlQName<'a>, WriteError> {
        if let Some(local) = predicate.strip_prefix(RDF)
            && (matches!(local, "li" | "Description") || reserved_rdf_name(local, self.syntax))
        {
            return Err(WriteError::Unsupported("reserved RDF predicate name"));
        }
        self.qname(predicate)
            .ok_or_else(|| WriteError::UnwritablePredicate {
                predicate: predicate.to_owned(),
            })
    }

    /// The name of `iri` under a declared prefix, or split for the writer
    /// to bind; `None` when no XML name expands to it.
    pub(super) fn qname<'a>(&self, iri: &'a str) -> Option<XmlQName<'a>> {
        let declared = [
            ("rdf", Some(RDF)),
            ("its", (self.syntax == Syntax::Rdf12).then_some(ITS)),
        ];
        for (prefix, namespace) in declared {
            if let Some(local) = namespace.and_then(|namespace| iri.strip_prefix(namespace))
                && LocalGrammar::NcName.validate(local).is_ok()
            {
                return Some(XmlQName::Declared { prefix, local });
            }
        }
        QNameSplit::of(iri)
            .filter(|split| {
                let namespace = split.namespace();
                namespace != XML && namespace != XMLNS && Iri::parse(namespace).is_ok()
            })
            .map(XmlQName::Split)
    }

    /// The name of a type written as a typed node element: only types the
    /// writer binds itself, so no RDF syntax name is ever produced.
    pub(super) fn node_type<'a>(&self, iri: &'a str) -> Option<QNameSplit<'a>> {
        self.qname(iri)?
            .split()
            .filter(|split| split.namespace() != RDF && split.namespace() != ITS)
    }
}
