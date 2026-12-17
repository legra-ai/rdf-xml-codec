//! Borrowed `rio_api` views of `oxrdf` triples, so `rio_xml` can serialize
//! the triples `oxrdfxml` read without an owned model of its own.

use oxrdf::vocab::xsd;
use rio_api::model::{BlankNode, Literal, NamedNode, Subject, Term, Triple};

/// A borrowed `rio_api` view of one `oxrdf` triple.
pub struct RioView<'a>(&'a oxrdf::Triple);

impl<'a> RioView<'a> {
    /// The view of `triple`.
    pub fn new(triple: &'a oxrdf::Triple) -> Self {
        Self(triple)
    }

    /// The triple as `rio_api` terms.
    pub fn triple(&self) -> Triple<'a> {
        Triple {
            subject: Self::subject(&self.0.subject),
            predicate: NamedNode {
                iri: self.0.predicate.as_str(),
            },
            object: Self::object(&self.0.object),
        }
    }

    fn subject(subject: &'a oxrdf::NamedOrBlankNode) -> Subject<'a> {
        match subject {
            oxrdf::NamedOrBlankNode::NamedNode(node) => NamedNode { iri: node.as_str() }.into(),
            oxrdf::NamedOrBlankNode::BlankNode(node) => BlankNode { id: node.as_str() }.into(),
        }
    }

    fn object(object: &'a oxrdf::Term) -> Term<'a> {
        match object {
            oxrdf::Term::NamedNode(node) => NamedNode { iri: node.as_str() }.into(),
            oxrdf::Term::BlankNode(node) => BlankNode { id: node.as_str() }.into(),
            oxrdf::Term::Literal(literal) => Self::literal(literal).into(),
            oxrdf::Term::Triple(_) => unreachable!("the corpus has no triple terms"),
        }
    }

    fn literal(literal: &'a oxrdf::Literal) -> Literal<'a> {
        let value = literal.value();
        if let Some(language) = literal.language() {
            Literal::LanguageTaggedString { value, language }
        } else if literal.datatype() == xsd::STRING {
            Literal::Simple { value }
        } else {
            Literal::Typed {
                value,
                datatype: NamedNode {
                    iri: literal.datatype().as_str(),
                },
            }
        }
    }
}
