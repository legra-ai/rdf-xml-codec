//! Open-element state on the reader's element stack.

use std::collections::BTreeMap;

use iri_rfc3987::Iri;
use rdf_structural_model::{
    BlankNodeId, DatatypeOrigin, DocumentPosition, Literal, LiteralFacets, LiteralMetadata,
    RDF_DIR_LANG_STRING, RDF_LANG_STRING, Subject, Term, Triple,
};

use crate::Error;
use crate::context::Context;
use crate::held::OwnText;
use crate::terms::lent_term;
use crate::vocabulary::Vocabulary;
use crate::xml_literal;

pub(crate) enum Frame {
    Root(Context),
    /// Held inline: node elements open and close once per subject, so a box
    /// would cost an allocation each.
    Node(Node),
    /// An open property element; its state is the innermost entry of the
    /// document's property stack.
    Property,
    Collection(Box<Collection>),
    XmlLiteral(Box<XmlLiteral>),
    TripleTerm(Box<TripleTerm>),
}

/// An open node element: the subject its property elements describe.
pub(crate) struct Node {
    pub(crate) context: Context,
    pub(crate) subject: Subject,
    /// The `rdf:li` items numbered so far.
    pub(crate) members: usize,
}

impl Node {
    pub(crate) fn frame(context: Context, subject: Subject) -> Frame {
        Frame::Node(Self {
            context,
            subject,
            members: 0,
        })
    }
}

/// The optional reification and annotation identities of one statement.
///
/// Most statements have neither, so both are boxed together: an open
/// property without them carries a single empty pointer.
#[derive(Default)]
pub(crate) struct StatementIdentity(Option<Box<Identities>>);

struct Identities {
    reification: Option<Iri<String>>,
    annotation: Option<Subject>,
}

impl StatementIdentity {
    pub(crate) fn new(reification: Option<Iri<String>>, annotation: Option<Subject>) -> Self {
        if reification.is_none() && annotation.is_none() {
            return Self(None);
        }
        Self(Some(Box::new(Identities {
            reification,
            annotation,
        })))
    }

    /// The bytes of both.
    #[inline]
    pub(crate) fn text_bytes(&self) -> usize {
        let Some(identities) = &self.0 else {
            return 0;
        };
        let reification = identities.reification.as_ref();
        reification.map_or(0, |iri| iri.as_str().len())
            + identities
                .annotation
                .as_ref()
                .map_or(0, OwnText::text_bytes)
    }

    pub(crate) const fn is_some(&self) -> bool {
        self.0.is_some()
    }

    /// The reification IRI and annotation subject.
    pub(crate) fn into_parts(self) -> (Option<Iri<String>>, Option<Subject>) {
        match self.0 {
            Some(identities) => (identities.reification, identities.annotation),
            None => (None, None),
        }
    }
}

/// What a property element's content becomes: its text as a plain or typed
/// literal, or a resource given by an attribute or a nested node.
pub(crate) enum PropertyValue {
    Text,
    Typed(Iri<String>),
    Object(Term),
}

/// An open property element. Its subject is the enclosing node's, read from
/// the node frame below it instead of being copied.
///
/// Entries are reused: closing one takes its predicate, value, text,
/// attributes and identity out in place, leaving `predicate` `None`, `value`
/// [`PropertyValue::Text`] and `text` empty until it is reopened.
pub(crate) struct Property {
    pub(crate) identity: StatementIdentity,
    pub(crate) predicate: Option<Iri<String>>,
    /// The element's own context, or `None` when it inherits the enclosing
    /// node's context unchanged.
    pub(crate) context: Option<Context>,
    pub(crate) value: PropertyValue,
    // bounded: capped by the configured literal byte budget.
    pub(crate) text: String,
    pub(crate) nested_node: bool,
    // bounded: the attributes of one start tag, capped by the per-event input budget.
    pub(crate) attributes: BTreeMap<Iri<String>, String>,
}

impl Property {
    pub(crate) fn new(
        identity: StatementIdentity,
        predicate: Iri<String>,
        context: Option<Context>,
        value: PropertyValue,
        attributes: BTreeMap<Iri<String>, String>,
    ) -> Self {
        Self {
            identity,
            predicate: Some(predicate),
            context,
            value,
            text: String::new(),
            nested_node: false,
            attributes,
        }
    }

    /// Reopen this closed entry for a new property element. Fields are set
    /// one at a time, so the entry is not built elsewhere and copied in;
    /// a text value is already in place.
    #[inline]
    pub(crate) fn reopen(
        &mut self,
        identity: StatementIdentity,
        predicate: Iri<String>,
        context: Option<Context>,
        value: PropertyValue,
        attributes: BTreeMap<Iri<String>, String>,
    ) {
        self.identity = identity;
        self.predicate = Some(predicate);
        self.context = context;
        if !matches!(value, PropertyValue::Text) {
            self.value = value;
        }
        self.nested_node = false;
        self.attributes = attributes;
    }
}

impl Property {
    /// The most text room that a property without text keeps for the next one.
    const KEPT_TEXT: usize = 1024;

    /// Drop the white space before a nested node.
    pub(crate) fn drop_space(&mut self) {
        self.text.clear();
        self.text.shrink_to(Self::KEPT_TEXT);
    }

    /// The predicate of an entry that was not taken from.
    pub(crate) fn predicate(&self) -> &Iri<String> {
        self.predicate.as_ref().expect("a property's predicate")
    }

    pub(crate) fn take_predicate(&mut self) -> Iri<String> {
        self.predicate.take().expect("a property's predicate")
    }

    /// Whether [`Self::take_object`] and [`Self::lent_object`] have an object
    /// to give.
    #[inline]
    pub(crate) fn check_object(&self) -> Result<(), Error> {
        match &self.value {
            PropertyValue::Text => Ok(()),
            PropertyValue::Object(_) if self.text.is_empty() => Ok(()),
            PropertyValue::Object(_) => Err(Error::Syntax("text in resource property")),
            PropertyValue::Typed(datatype)
                if matches!(datatype.as_str(), RDF_LANG_STRING | RDF_DIR_LANG_STRING) =>
            {
                Err(Error::Syntax("invalid typed literal"))
            }
            PropertyValue::Typed(_) => Ok(()),
        }
    }

    /// The object of this closed property, which [`Self::check_object`]
    /// accepted, in its own text.
    pub(crate) fn lent_object<'a>(
        &'a self,
        rdf: &'a Vocabulary,
        node: &'a Context,
    ) -> Term<&'a str> {
        match &self.value {
            PropertyValue::Text => {
                let context = self.context.as_ref().unwrap_or(node);
                Term::Literal(context.lent_string(&self.text, rdf))
            }
            PropertyValue::Object(object) => lent_term(object),
            PropertyValue::Typed(datatype) => {
                let metadata = LiteralMetadata::new(datatype.borrow(), LiteralFacets::None);
                Term::Literal(
                    Literal::try_new(self.text.as_str(), metadata)
                        .expect("a datatype checked at the end of the element"),
                )
            }
        }
    }

    /// How the object of an entry that was not taken from gets its datatype,
    /// if it is a literal.
    #[inline]
    pub(crate) const fn datatype_origin(&self) -> Option<DatatypeOrigin> {
        match &self.value {
            PropertyValue::Text => Some(DatatypeOrigin::Implied),
            PropertyValue::Typed(_) => Some(DatatypeOrigin::Written),
            PropertyValue::Object(_) => None,
        }
    }

    /// Leave this closed entry as taking its parts does, but keep the room
    /// for its text.
    pub(crate) fn forget(&mut self) {
        self.predicate = None;
        self.value = PropertyValue::Text;
        self.text.clear();
        self.text.shrink_to(Self::KEPT_TEXT);
    }

    /// Take the object of this closing property: its text as a literal, or
    /// the resource or typed value it holds; `node` is the enclosing node's
    /// context.
    #[inline]
    pub(crate) fn take_object(&mut self, rdf: &Vocabulary, node: &Context) -> Result<Term, Error> {
        let text = std::mem::take(&mut self.text);
        if matches!(self.value, PropertyValue::Text) {
            let context = self.context.as_ref().unwrap_or(node);
            return Ok(Term::Literal(context.string(text, rdf)?));
        }
        match std::mem::replace(&mut self.value, PropertyValue::Text) {
            PropertyValue::Object(object) if text.is_empty() => Ok(object),
            PropertyValue::Object(_) => Err(Error::Syntax("text in resource property")),
            PropertyValue::Typed(datatype) => Ok(Term::Literal(
                Literal::typed(text, datatype)
                    .map_err(|_| Error::Syntax("invalid typed literal"))?,
            )),
            PropertyValue::Text => unreachable!("a text value is checked first"),
        }
    }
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
    /// Where its content starts, known from its second event on.
    pub(crate) start: Option<DocumentPosition>,
}

pub(crate) struct Collection {
    pub(crate) identity: StatementIdentity,
    pub(crate) subject: Subject,
    pub(crate) predicate: Iri<String>,
    pub(crate) context: Context,
    /// The first cell.
    pub(crate) head: Option<BlankNodeId>,
    /// The last cell so far.
    pub(crate) tail: Option<BlankNodeId>,
}

impl Collection {
    pub(crate) fn link(&self, next: Term, rest: &Iri<String>) -> Triple {
        let (subject, predicate) = match &self.tail {
            Some(tail) => (Subject::BlankNode(tail.clone()), rest.clone()),
            None => (self.subject.clone(), self.predicate.clone()),
        };
        Triple::new(subject, predicate, next)
    }
}
