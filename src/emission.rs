//! Resumable triple emission between XML events.
//!
//! Handling one XML event schedules at most [`MAX_EMISSIONS_PER_EVENT`] lazy
//! emissions. Each emission yields its triples one at a time when the caller
//! pulls, so the reader never materializes the triples of an event.

use std::collections::{VecDeque, btree_map};

use rdf_structural_model::{Subject, Term, Triple};

use crate::context::Context;
use crate::frame::StatementIdentity;
use crate::terms::{iri, resolve, subject_term};
use crate::{Error, RDF, RDF_TYPE};

/// A node element in a collection schedules its type, its property
/// attributes, the list link statement, and the `rdf:first` triple.
const MAX_EMISSIONS_PER_EVENT: usize = 4;

/// One scheduled source of triples.
enum Emission {
    Attributes(Box<AttributeEmission>),
    Statement(Box<StatementEmission>),
}

impl Emission {
    fn next(&mut self) -> Option<Result<Triple, Error>> {
        match self {
            Self::Attributes(attributes) => attributes.next(),
            Self::Statement(statement) => statement.next(),
        }
    }
}

/// Property attributes describing one subject, emitted in attribute order.
struct AttributeEmission {
    entries: btree_map::IntoIter<String, String>,
    subject: Subject,
    context: Context,
    max_literal_bytes: usize,
}

impl AttributeEmission {
    fn next(&mut self) -> Option<Result<Triple, Error>> {
        let (predicate, value) = self.entries.next()?;
        Some(self.triple(predicate, value))
    }

    fn triple(&self, predicate: String, value: String) -> Result<Triple, Error> {
        let object = if predicate == RDF_TYPE {
            Term::Iri(resolve(&value, &self.context.base)?)
        } else {
            if value.len() > self.max_literal_bytes {
                return Err(Error::LiteralLimit {
                    limit: self.max_literal_bytes,
                });
            }
            Term::Literal(self.context.string(value))
        };
        Ok(Triple::new(self.subject.clone(), iri(predicate)?, object))
    }
}

/// The reification part emitted next for an `rdf:ID` property.
#[derive(Clone, Copy)]
enum ReificationPart {
    Subject,
    Predicate,
    Object,
    Type,
}

/// An asserted triple preceded by its reification and annotation triples.
struct StatementEmission {
    triple: Option<Triple>,
    reification: Option<(Subject, ReificationPart)>,
    annotation: Option<Subject>,
}

impl StatementEmission {
    fn next(&mut self) -> Option<Result<Triple, Error>> {
        let triple = self.triple.as_ref()?;
        if let Some((identity, part)) = self.reification.take() {
            let (name, object, following) = match part {
                ReificationPart::Subject => (
                    "subject",
                    subject_term(triple.subject()),
                    Some(ReificationPart::Predicate),
                ),
                ReificationPart::Predicate => (
                    "predicate",
                    Term::Iri(triple.predicate().clone()),
                    Some(ReificationPart::Object),
                ),
                ReificationPart::Object => (
                    "object",
                    triple.object().clone(),
                    Some(ReificationPart::Type),
                ),
                ReificationPart::Type => match iri(format!("{RDF}Statement")) {
                    Ok(statement) => ("type", Term::Iri(statement), None),
                    Err(error) => return Some(Err(error)),
                },
            };
            if let Some(following) = following {
                self.reification = Some((identity.clone(), following));
            }
            return Some(iri(format!("{RDF}{name}")).map(|p| Triple::new(identity, p, object)));
        }
        if let Some(annotation) = self.annotation.take() {
            let reified = Term::Triple(Box::new(triple.clone()));
            return Some(iri(format!("{RDF}reifies")).map(|p| Triple::new(annotation, p, reified)));
        }
        self.triple.take().map(Ok)
    }
}

/// Scheduled emissions and the triple-term capture stack.
#[derive(Default)]
pub(crate) struct Output {
    // bounded: at most MAX_EMISSIONS_PER_EVENT; drained before the next event.
    pending: VecDeque<Emission>,
    // bounded: one slot per open triple-term property, at most the element depth limit.
    captures: Vec<Option<Triple>>,
}

impl Output {
    fn schedule(&mut self, emission: Emission) {
        debug_assert!(self.pending.len() < MAX_EMISSIONS_PER_EVENT);
        self.pending.push_back(emission);
    }

    pub(crate) fn triple(&mut self, triple: Triple) {
        self.statement(triple, StatementIdentity::default());
    }

    pub(crate) fn statement(&mut self, triple: Triple, identity: StatementIdentity) {
        self.schedule(Emission::Statement(Box::new(StatementEmission {
            triple: Some(triple),
            reification: identity
                .reification
                .map(|identity| (Subject::Iri(identity), ReificationPart::Subject)),
            annotation: identity.annotation,
        })));
    }

    pub(crate) fn attributes(
        &mut self,
        attributes: btree_map::BTreeMap<String, String>,
        subject: Subject,
        context: Context,
        max_literal_bytes: usize,
    ) {
        if attributes.is_empty() {
            return;
        }
        self.schedule(Emission::Attributes(Box::new(AttributeEmission {
            entries: attributes.into_iter(),
            subject,
            context,
            max_literal_bytes,
        })));
    }

    /// Route the following triples into a new triple-term capture slot.
    pub(crate) fn begin_capture(&mut self) {
        self.captures.push(None);
    }

    /// Close the innermost capture and return its one distinct triple.
    pub(crate) fn end_capture(&mut self) -> Result<Triple, Error> {
        self.captures
            .pop()
            .expect("active triple-term capture")
            .ok_or(Error::Syntax("triple term content emits no triples"))
    }

    /// Yield the next scheduled triple that is not captured by a triple term.
    pub(crate) fn next(&mut self) -> Result<Option<Triple>, Error> {
        while let Some(emission) = self.pending.front_mut() {
            let Some(triple) = emission.next().transpose()? else {
                self.pending.pop_front();
                continue;
            };
            match self.captures.last_mut() {
                Some(slot @ None) => *slot = Some(triple),
                Some(Some(previous)) if *previous == triple => {}
                Some(Some(_)) => {
                    return Err(Error::Syntax(
                        "triple term content emits more than one distinct triple",
                    ));
                }
                None => return Ok(Some(triple)),
            }
        }
        Ok(None)
    }
}
