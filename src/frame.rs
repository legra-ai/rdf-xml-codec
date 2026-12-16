//! Open-element state on the reader's element stack.

use std::collections::BTreeMap;

use iri_rfc3987::Iri;
use rdf_structural_model::{BlankNodeId, Subject, Term, Triple};

use crate::context::Context;
use crate::terms::iri;
use crate::{Error, RDF_REST, xml_literal};

pub(crate) enum Frame {
    Root(Context),
    Node {
        context: Context,
        subject: Subject,
        members: usize,
    },
    Property(Box<Property>),
    Collection(Box<Collection>),
    XmlLiteral(Box<XmlLiteral>),
    TripleTerm(Box<TripleTerm>),
}

/// The optional reification and annotation identities of one statement.
#[derive(Default)]
pub(crate) struct StatementIdentity {
    pub(crate) reification: Option<Iri<String>>,
    pub(crate) annotation: Option<Subject>,
}

impl StatementIdentity {
    pub(crate) const fn is_some(&self) -> bool {
        self.reification.is_some() || self.annotation.is_some()
    }
}

pub(crate) struct Property {
    pub(crate) identity: StatementIdentity,
    pub(crate) subject: Subject,
    pub(crate) predicate: Iri<String>,
    pub(crate) context: Context,
    pub(crate) datatype: Option<Iri<String>>,
    pub(crate) object: Option<Term>,
    // bounded: capped by the configured literal byte budget.
    pub(crate) text: String,
    pub(crate) nested_node: bool,
    // bounded: the attributes of one start tag, capped by the per-event input budget.
    pub(crate) attributes: BTreeMap<String, String>,
}

pub(crate) struct TripleTerm {
    pub(crate) subject: Subject,
    pub(crate) predicate: Iri<String>,
    pub(crate) context: Context,
}

pub(crate) struct XmlLiteral {
    pub(crate) emit: bool,
    pub(crate) subject: Subject,
    pub(crate) predicate: Iri<String>,
    pub(crate) identity: StatementIdentity,
    pub(crate) fragment: xml_literal::Fragment,
}

pub(crate) struct Collection {
    pub(crate) identity: StatementIdentity,
    pub(crate) subject: Subject,
    pub(crate) predicate: Iri<String>,
    pub(crate) context: Context,
    pub(crate) tail: Option<BlankNodeId>,
}

impl Collection {
    pub(crate) fn link(&self, next: Term) -> Result<Triple, Error> {
        let (subject, predicate) = match &self.tail {
            Some(tail) => (Subject::BlankNode(tail.clone()), iri(RDF_REST.to_owned())?),
            None => (self.subject.clone(), self.predicate.clone()),
        };
        Ok(Triple::new(subject, predicate, next))
    }
}
