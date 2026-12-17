//! Resumable triple emission between XML events.
//!
//! Handling one XML event schedules at most [`MAX_EMISSIONS_PER_EVENT`] lazy
//! emissions. Each emission yields its triples one at a time when the caller
//! pulls, so the reader never materializes the triples of an event.

use std::collections::{VecDeque, btree_map};

use rdf_structural_model::{Subject, Term, Triple};

use crate::context::Context;
use crate::frame::StatementIdentity;
use iri_rfc3987::Iri;

use crate::terms::{resolve, subject_term};
use crate::vocabulary::Vocabulary;
use crate::{Error, RDF_TYPE};

/// A node element in a collection schedules its type, its property
/// attributes, the list link statement, and the `rdf:first` triple.
const MAX_EMISSIONS_PER_EVENT: usize = 4;

/// One scheduled source of triples. A plain triple is held inline, so the
/// common case allocates nothing beyond the triple itself.
#[expect(
    clippy::large_enum_variant,
    reason = "at most four emissions are pending; boxing the common plain triple costs an allocation each"
)]
enum Emission {
    Triple(Triple),
    Attributes(Box<AttributeEmission>),
    Statement(Box<StatementEmission>),
}

/// Property attributes describing one subject, emitted in attribute order.
struct AttributeEmission {
    entries: btree_map::IntoIter<Iri<String>, String>,
    subject: Subject,
    context: Context,
    max_literal_bytes: usize,
}

impl AttributeEmission {
    fn next(&mut self, rdf: &Vocabulary) -> Option<Result<Triple, Error>> {
        let (predicate, value) = self.entries.next()?;
        Some(self.triple(predicate, value, rdf))
    }

    fn triple(
        &self,
        predicate: Iri<String>,
        value: String,
        rdf: &Vocabulary,
    ) -> Result<Triple, Error> {
        let object = if predicate.as_str() == RDF_TYPE {
            Term::Iri(resolve(&value, self.context.base())?)
        } else {
            if value.len() > self.max_literal_bytes {
                return Err(Error::LiteralLimit {
                    limit: self.max_literal_bytes,
                });
            }
            Term::Literal(self.context.string(value, rdf)?)
        };
        Ok(Triple::new(self.subject.clone(), predicate, object))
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
    fn next(&mut self, rdf: &Vocabulary) -> Option<Triple> {
        let triple = self.triple.as_ref()?;
        if let Some((identity, part)) = self.reification.take() {
            let (predicate, object, following) = match part {
                ReificationPart::Subject => (
                    rdf.reification("subject"),
                    subject_term(triple.subject()),
                    Some(ReificationPart::Predicate),
                ),
                ReificationPart::Predicate => (
                    rdf.reification("predicate"),
                    Term::Iri(triple.predicate().clone()),
                    Some(ReificationPart::Object),
                ),
                ReificationPart::Object => (
                    rdf.reification("object"),
                    triple.object().clone(),
                    Some(ReificationPart::Type),
                ),
                ReificationPart::Type => (rdf.type_.clone(), Term::Iri(rdf.statement()), None),
            };
            if let Some(following) = following {
                self.reification = Some((identity.clone(), following));
            }
            return Some(Triple::new(identity, predicate, object));
        }
        if let Some(annotation) = self.annotation.take() {
            let reified = Term::Triple(Box::new(triple.clone()));
            return Some(Triple::new(annotation, rdf.reifies(), reified));
        }
        self.triple.take()
    }
}

/// Scheduled emissions and the triple-term capture stack.
#[derive(Default)]
pub(crate) struct Output {
    /// The oldest scheduled triple when it is a plain triple scheduled into
    /// an empty queue, the common case: it waits here without touching the
    /// heap. Later emissions queue behind it.
    ready: Option<Triple>,
    // bounded: at most MAX_EMISSIONS_PER_EVENT; drained before the next event.
    pending: VecDeque<Emission>,
    // bounded: one slot per open triple-term property, at most the element depth limit.
    captures: Vec<Option<Triple>>,
}

impl Output {
    fn schedule(&mut self, emission: Emission) {
        debug_assert!(self.pending.len() < MAX_EMISSIONS_PER_EVENT);
        // Grow one slot at a time: most events schedule one or two
        // emissions, so the queue stays at the size the document needs.
        self.pending.reserve_exact(1);
        self.pending.push_back(emission);
    }

    pub(crate) fn triple(&mut self, triple: Triple) {
        if self.ready.is_none() && self.pending.is_empty() {
            self.ready = Some(triple);
        } else {
            self.schedule(Emission::Triple(triple));
        }
    }

    /// The empty ready slot, when a plain triple scheduled now may wait
    /// there; the caller builds the triple in place.
    pub(crate) fn vacant_ready(&mut self) -> Option<&mut Option<Triple>> {
        (self.ready.is_none() && self.pending.is_empty()).then_some(&mut self.ready)
    }

    pub(crate) fn statement(&mut self, triple: Triple, identity: StatementIdentity) {
        if !identity.is_some() {
            return self.triple(triple);
        }
        let (reification, annotation) = identity.into_parts();
        self.schedule(Emission::Statement(Box::new(StatementEmission {
            triple: Some(triple),
            reification: reification
                .map(|identity| (Subject::Iri(identity), ReificationPart::Subject)),
            annotation,
        })));
    }

    pub(crate) fn attributes(
        &mut self,
        attributes: btree_map::BTreeMap<Iri<String>, String>,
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

    /// Whether the next triple is ready to yield as it is: scheduled alone
    /// and not captured by a triple term.
    pub(crate) const fn has_ready(&self) -> bool {
        self.ready.is_some() && self.captures.is_empty()
    }

    /// Move out the triple [`Self::has_ready`] found.
    pub(crate) fn take_ready(&mut self) -> Triple {
        self.ready.take().expect("a ready triple")
    }

    /// Yield the next scheduled triple that is not captured by a triple term.
    pub(crate) fn next(&mut self, rdf: &Vocabulary) -> Result<Option<Triple>, Error> {
        loop {
            let triple = if let Some(triple) = self.ready.take() {
                triple
            } else {
                let Some(emission) = self.pending.front_mut() else {
                    return Ok(None);
                };
                match emission {
                    Emission::Triple(_) => match self.pending.pop_front() {
                        Some(Emission::Triple(triple)) => triple,
                        _ => unreachable!("the front emission is a triple"),
                    },
                    Emission::Statement(statement) => match statement.next(rdf) {
                        Some(triple) => triple,
                        None => {
                            self.pending.pop_front();
                            continue;
                        }
                    },
                    Emission::Attributes(attributes) => match attributes.next(rdf).transpose()? {
                        Some(triple) => triple,
                        None => {
                            self.pending.pop_front();
                            continue;
                        }
                    },
                }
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
    }
}
