//! Element and attribute names of the writer's RDF/XML vocabulary.

use iri_namespace::{
    Abbreviator, IriForm, IriPlace, LocalGrammar, NameSyntax, PrefixLabel, PrefixMap, PrefixSyntax,
    QNameSplit, RedeclarationPolicy,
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
    Declared { prefix: &'a str, local: &'a str },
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

    /// Whether the name is in the RDF or ITS namespace, whose names have a
    /// meaning of their own as node elements and property attributes.
    fn is_syntax(self) -> bool {
        match self {
            Self::Declared { prefix, .. } => matches!(prefix, "rdf" | "its"),
            Self::Split(split) => matches!(split.namespace(), RDF | ITS),
        }
    }

    /// The name, unless it is one of RDF/XML's own.
    pub(super) fn ordinary(self) -> Option<Self> {
        (!self.is_syntax()).then_some(self)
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
    /// The caller's prefixes, declared on the document element.
    declared: PrefixMap,
    /// The prefix a node element binds for its type and property attributes;
    /// no declared prefix has this label.
    pub(super) node_prefix: String,
}

impl Names {
    /// The names of a document that declares every binding of `declared`
    /// RDF/XML can declare. The default prefix, reserved `xml` labels, a
    /// relative namespace and another meaning for `rdf` or `its` are not
    /// among them.
    pub(super) fn new(rdf12: bool, declared: &PrefixMap) -> Self {
        let mut prefixes = PrefixMap::new(RedeclarationPolicy::Reject);
        let mut bindings = vec![("rdf", RDF)];
        if rdf12 {
            bindings.push(("its", ITS));
        }
        let mut declarations = String::new();
        for (label, namespace) in &bindings {
            let added = prefixes.declare(
                PrefixLabel::try_new((*label).to_owned()).expect("writer prefixes are NCNames"),
                Iri::parse_owned((*namespace).to_owned()).expect("writer namespaces are IRIs"),
            );
            added.expect("writer prefixes are distinct");
            declarations.push(' ');
            declarations.push_str(&PrefixSyntax::RdfXml.format_declaration(label, namespace));
        }
        let declared = Self::declarable(declared);
        for binding in declared.iter() {
            declarations.push(' ');
            declarations.push_str(
                &PrefixSyntax::RdfXml
                    .format_declaration(binding.label().as_str(), binding.namespace().as_str()),
            );
        }
        let node_prefix = Self::free_label(&declared);
        let name = |iri: String| {
            let abbreviation = prefixes.abbreviate_str(&iri, NameSyntax::RdfXml);
            assert!(
                abbreviation.is_prefixed(),
                "writer vocabulary IRIs have declared QNames"
            );
            abbreviation.render(NameSyntax::RdfXml)
        };
        let root = name(format!("{RDF}RDF"));
        let (its_dir, start) = if rdf12 {
            let version = name(format!("{RDF}version"));
            let its_version = name(format!("{ITS}version"));
            (
                name(format!("{ITS}dir")),
                format!("<{root}{declarations} {version}=\"1.2\" {its_version}=\"2.0\">\n"),
            )
        } else {
            (String::new(), format!("<{root}{declarations}>\n"))
        };
        Self {
            syntax: if rdf12 { Syntax::Rdf12 } else { Syntax::Rdf11 },
            about: name(format!("{RDF}about")),
            resource: name(format!("{RDF}resource")),
            node_id: name(format!("{RDF}nodeID")),
            datatype: name(format!("{RDF}datatype")),
            parse_type: name(format!("{RDF}parseType")),
            description: name(format!("{RDF}Description")),
            its_dir,
            end: format!("</{root}>\n"),
            start,
            declared,
            node_prefix,
        }
    }

    /// An abbreviator with the declared prefixes. It is not a field, as a
    /// name borrows its prefix from `self` while the next one is looked up.
    pub(super) fn abbreviator(&self) -> Abbreviator {
        Abbreviator::new(self.declared.clone(), NameSyntax::RdfXml)
    }

    /// The bindings of `prefixes` that the document element can declare.
    fn declarable(prefixes: &PrefixMap) -> PrefixMap {
        // bounded: a subset of the caller's own map.
        let mut declarable = PrefixMap::new(RedeclarationPolicy::Reject);
        for binding in prefixes.iter() {
            if binding.is_usable_in(NameSyntax::RdfXml)
                && !matches!(binding.label().as_str(), "rdf" | "its")
                && !matches!(binding.namespace().as_str(), RDF | ITS | XML | XMLNS)
                && Iri::parse(binding.namespace().as_str()).is_ok()
            {
                declarable
                    .declare_binding(binding.clone())
                    .expect("the labels of one map are distinct");
            }
        }
        declarable
    }

    /// `n`, or the first of `n1`, `n2` and so on that is not declared.
    fn free_label(declared: &PrefixMap) -> String {
        std::iter::once("n".to_owned())
            .chain((1u64..).map(|index| format!("n{index}")))
            .find(|label| declared.get(label).is_none())
            .expect("a map declares finitely many labels")
    }

    /// The property element name of `predicate`.
    pub(super) fn property<'a>(
        &'a self,
        predicate: &'a str,
        abbreviator: &mut Abbreviator,
    ) -> Result<XmlQName<'a>, WriteError> {
        if let Some(local) = predicate.strip_prefix(RDF)
            && (matches!(local, "li" | "Description") || reserved_rdf_name(local, self.syntax))
        {
            return Err(WriteError::Unsupported("reserved RDF predicate name"));
        }
        self.qname(predicate, IriPlace::Predicate, abbreviator)
            .ok_or_else(|| WriteError::UnwritablePredicate {
                predicate: predicate.to_owned(),
            })
    }

    /// The name of `iri` under a declared prefix, or split for the writer
    /// to bind; `None` when no XML name expands to it.
    fn qname<'a>(
        &'a self,
        iri: &'a str,
        place: IriPlace,
        abbreviator: &mut Abbreviator,
    ) -> Option<XmlQName<'a>> {
        let own = [
            ("rdf", Some(RDF)),
            ("its", (self.syntax == Syntax::Rdf12).then_some(ITS)),
        ];
        for (prefix, namespace) in own {
            if let Some(local) = namespace.and_then(|namespace| iri.strip_prefix(namespace))
                && LocalGrammar::NcName.validate(local).is_ok()
            {
                return Some(XmlQName::Declared { prefix, local });
            }
        }
        if !self.declared.is_empty()
            && let IriForm::Prefixed(name) = abbreviator.abbreviate(iri, place)
            && let Some(binding) = self.declared.get(name.prefix())
        {
            return Some(XmlQName::Declared {
                prefix: binding.label().as_str(),
                // An NCName has no escapes, so the local name ends the IRI.
                local: &iri[iri.len() - name.local().as_str().len()..],
            });
        }
        QNameSplit::of(iri)
            .filter(|split| {
                let namespace = split.namespace();
                namespace != XML && namespace != XMLNS && Iri::parse(namespace).is_ok()
            })
            .map(XmlQName::Split)
    }

    /// The name of a type written as a typed node element: never a name of
    /// the RDF/XML syntax.
    pub(super) fn node_type<'a>(
        &'a self,
        iri: &'a str,
        abbreviator: &mut Abbreviator,
    ) -> Option<XmlQName<'a>> {
        self.qname(iri, IriPlace::Object, abbreviator)?.ordinary()
    }
}
