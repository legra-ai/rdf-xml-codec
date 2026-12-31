//! Resumable triple emission between XML events.
//!
//! Handling one XML event schedules at most [`MAX_EMISSIONS_PER_EVENT`] lazy
//! emissions. Each emission yields its triples one at a time when the caller
//! pulls, so the reader never materializes the triples of an event.

use std::collections::{VecDeque, btree_map};

use rdf_structural_model::{DatatypeOrigin, Subject, Term, Triple};

use crate::context::Context;
use crate::frame::StatementIdentity;
use crate::held::{HeldText, OwnText};
use iri_rfc3987::Iri;

use crate::terms::subject_term;
use crate::vocabulary::Vocabulary;
use crate::{Error, RDF_TYPE};

/// A node element in a collection schedules its type, its property
/// attributes, the list link statement, and the `rdf:first` triple.
const MAX_EMISSIONS_PER_EVENT: usize = 4;

/// The most triple terms inside one another. They own their parts, so copying,
/// comparing and dropping them takes stack for every level; unoptimized code
/// has room for over a thousand on a thread with a 2 MiB stack.
pub(crate) const MAX_TRIPLE_TERMS: usize = 128;

/// One scheduled source of triples. A plain triple is held inline, so the
/// common case allocates nothing beyond the triple itself.
#[expect(
    clippy::large_enum_variant,
    reason = "at most four emissions are pending; boxing the common plain triple costs an allocation each"
)]
enum Emission {
    Triple(Triple, Option<DatatypeOrigin>),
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
            Term::Iri(self.context.base().resolve(&value)?)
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
    datatype: Option<DatatypeOrigin>,
    reification: Option<(Subject, ReificationPart)>,
    annotation: Option<Subject>,
}

impl StatementEmission {
    /// The next triple; `datatype` tells how its literal got its datatype.
    fn next(&mut self, rdf: &Vocabulary, datatype: &mut Option<DatatypeOrigin>) -> Option<Triple> {
        let triple = self.triple.as_ref()?;
        *datatype = self.datatype;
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
                ReificationPart::Type => (rdf.type_().clone(), Term::Iri(rdf.statement()), None),
            };
            if let Some(following) = following {
                self.reification = Some((identity.clone(), following));
            }
            if !matches!(part, ReificationPart::Object) {
                *datatype = None;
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

/// The oldest scheduled triple, when it was scheduled into an empty queue. One
/// that the open elements hold the parts of stays in them until it is taken or
/// lent.
#[derive(Default)]
#[expect(
    clippy::large_enum_variant,
    reason = "there is one per reader; boxing the common triple costs an allocation each"
)]
pub(crate) enum Ready {
    #[default]
    Empty,
    /// A triple with its own parts, and how its literal got its datatype.
    Triple(Triple, Option<DatatypeOrigin>),
    /// The property element that just ended, about the node around it.
    Property,
    /// The type, by this name, of the node element that just started.
    Type(Iri<String>),
}

/// The content of an open triple term.
struct Captured {
    triple: Triple,
    datatype: Option<DatatypeOrigin>,
    /// Those of `triple`, counted in the [`HeldText`].
    bytes: usize,
}

/// Scheduled emissions and the triple-term capture stack.
#[derive(Default)]
pub(crate) struct Output {
    /// The common case waits here without touching the heap. Later emissions
    /// queue behind it.
    ready: Ready,
    // bounded: at most MAX_EMISSIONS_PER_EVENT; drained before the next event.
    pending: VecDeque<Emission>,
    // bounded: one slot per open triple-term property, at most the element depth limit.
    captures: Vec<Option<Captured>>,
    /// How the literal of the triple given last got its datatype.
    datatype: Option<DatatypeOrigin>,
}

impl Output {
    fn schedule(&mut self, emission: Emission) {
        debug_assert!(self.pending.len() < MAX_EMISSIONS_PER_EVENT);
        // Grow one slot at a time: most events schedule one or two
        // emissions, so the queue stays at the size the document needs.
        self.pending.reserve_exact(1);
        self.pending.push_back(emission);
    }

    pub(crate) fn triple(&mut self, triple: Triple, datatype: Option<DatatypeOrigin>) {
        if self.is_empty() {
            self.ready = Ready::Triple(triple, datatype);
        } else {
            self.schedule(Emission::Triple(triple, datatype));
        }
    }

    /// Whether nothing is scheduled, as after most XML events.
    #[inline]
    pub(crate) fn is_empty(&self) -> bool {
        matches!(self.ready, Ready::Empty) && self.pending.is_empty()
    }

    /// The empty ready slot, when a triple scheduled now may wait there in
    /// parts: a triple term needs it whole.
    #[inline]
    pub(crate) fn vacant_ready(&mut self) -> Option<&mut Ready> {
        (self.is_empty() && self.captures.is_empty()).then_some(&mut self.ready)
    }

    pub(crate) fn statement(
        &mut self,
        triple: Triple,
        datatype: Option<DatatypeOrigin>,
        identity: StatementIdentity,
    ) {
        if !identity.is_some() {
            return self.triple(triple, datatype);
        }
        let (reification, annotation) = identity.into_parts();
        self.schedule(Emission::Statement(Box::new(StatementEmission {
            triple: Some(triple),
            datatype,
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
    /// At most `limit` are open at a time.
    pub(crate) fn begin_capture(&mut self, limit: usize) -> Result<(), Error> {
        if self.captures.len() == limit {
            return Err(Error::TripleTermLimit { limit });
        }
        self.captures.push(None);
        Ok(())
    }

    /// Close the innermost capture and return its one distinct triple.
    pub(crate) fn end_capture(
        &mut self,
        held: &mut HeldText,
    ) -> Result<(Triple, Option<DatatypeOrigin>), Error> {
        let captured = self
            .captures
            .pop()
            .expect("active triple-term capture")
            .ok_or(Error::Syntax("triple term content emits no triples"))?;
        held.release_captured(captured.bytes);
        Ok((captured.triple, captured.datatype))
    }

    /// The next triple, if it is in the ready slot and to be yielded as it is:
    /// no triple term captures it.
    pub(crate) const fn ready(&self) -> &Ready {
        if self.captures.is_empty() {
            &self.ready
        } else {
            &Ready::Empty
        }
    }

    /// Hold `triple`, the next one, until it is lent.
    pub(crate) fn hold(&mut self, triple: Triple) {
        self.ready = Ready::Triple(triple, self.datatype);
    }

    /// How the literal of the triple given last got its datatype.
    pub(crate) const fn datatype_origin(&self) -> Option<DatatypeOrigin> {
        self.datatype
    }

    /// Note how the literal of the triple given now got its datatype.
    #[inline]
    pub(crate) const fn note_datatype(&mut self, datatype: Option<DatatypeOrigin>) {
        self.datatype = datatype;
    }

    /// Empty the ready slot in place, without moving what is in it.
    #[inline]
    pub(crate) fn clear_ready(&mut self) {
        self.ready = Ready::Empty;
    }

    /// Move out the triple in the ready slot, if there is one of its own.
    #[inline]
    pub(crate) fn take_triple(&mut self) -> Option<Triple> {
        if !matches!(self.ready, Ready::Triple(..)) {
            return None;
        }
        match std::mem::take(&mut self.ready) {
            Ready::Triple(triple, datatype) => {
                self.datatype = datatype;
                Some(triple)
            }
            _ => None,
        }
    }

    /// Move out the type in the ready slot, if there is one.
    #[inline]
    pub(crate) fn take_type(&mut self) -> Option<Iri<String>> {
        match std::mem::take(&mut self.ready) {
            Ready::Type(name) => Some(name),
            _ => None,
        }
    }

    /// Yield the next scheduled triple that is not captured by a triple term.
    /// The caller has taken what [`Self::ready`] gave.
    pub(crate) fn next(
        &mut self,
        rdf: &Vocabulary,
        held: &mut HeldText,
    ) -> Result<Option<Triple>, Error> {
        loop {
            let triple = if let Some(triple) = self.take_triple() {
                triple
            } else {
                let Some(emission) = self.pending.front_mut() else {
                    return Ok(None);
                };
                match emission {
                    Emission::Triple(..) => match self.pending.pop_front() {
                        Some(Emission::Triple(triple, datatype)) => {
                            self.datatype = datatype;
                            triple
                        }
                        _ => unreachable!("the front emission is a triple"),
                    },
                    Emission::Statement(statement) => match statement.next(rdf, &mut self.datatype)
                    {
                        Some(triple) => triple,
                        None => {
                            self.pending.pop_front();
                            continue;
                        }
                    },
                    Emission::Attributes(attributes) => match attributes.next(rdf).transpose()? {
                        Some(triple) => {
                            let literal = matches!(triple.object(), Term::Literal(_));
                            self.datatype = literal.then_some(DatatypeOrigin::Implied);
                            triple
                        }
                        None => {
                            self.pending.pop_front();
                            continue;
                        }
                    },
                }
            };
            match self.captures.last_mut() {
                Some(slot @ None) => {
                    let bytes = triple.text_bytes();
                    held.capture(bytes)?;
                    *slot = Some(Captured {
                        triple,
                        datatype: self.datatype,
                        bytes,
                    });
                }
                // Of equal triples the first one answers for the datatype.
                Some(Some(captured)) if captured.triple == triple => {}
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
