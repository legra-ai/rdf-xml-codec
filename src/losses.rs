//! [`LossLog`] — what a reader left out and has not told yet.

use std::collections::VecDeque;

use rdf_structural_model::DocumentPosition;

use crate::attributes::Attributes;
use crate::context::Context;
use crate::loss::{LossKind, LostData};

/// The losses that wait for the caller to ask. A caller that never asks pays
/// for a bounded number of them, and a document without losses for none.
#[derive(Default)]
pub(crate) struct LossLog {
    waiting: Option<Box<Waiting>>,
    /// How many of the waiting ones have no position yet: those of the event
    /// that is being handled.
    unplaced: usize,
}

#[derive(Default)]
struct Waiting {
    // bounded: by `LossLog::MOST`.
    losses: VecDeque<LostData>,
    counts: [u64; LossKind::ALL.len()],
    omitted: u64,
}

impl LossLog {
    /// How many losses may wait.
    pub(crate) const MOST: usize = 128;

    /// Note that `text` is left out. Without room it is only counted.
    #[cold]
    pub(crate) fn note(&mut self, kind: LossKind, text: &str) {
        let waiting = self.waiting.get_or_insert_default();
        waiting.counts[kind as usize] += 1;
        if waiting.losses.len() < Self::MOST {
            waiting.losses.push_back(LostData::new(kind, text));
            self.unplaced += 1;
        } else {
            waiting.omitted += 1;
        }
    }

    /// Note what an element loses that changes `outer` to `context` by its
    /// `attributes`.
    pub(crate) fn note_context(
        &mut self,
        outer: &Context,
        context: &Context,
        attributes: &Attributes<'_>,
    ) {
        if attributes.direction.is_none() && attributes.rdf_version.is_none() {
            return;
        }
        if context.has_directions() {
            return;
        }
        let lost = match attributes.direction.as_deref() {
            Some(direction) => Some(direction),
            None => outer.direction(),
        };
        if let Some(direction) = lost.filter(|direction| !direction.is_empty()) {
            self.note(LossKind::Direction, direction);
        }
    }

    /// Note the direction of `literals` texts of an element that changed the
    /// context to `context`, if they lose it.
    pub(crate) fn note_texts(&mut self, context: &Context, literals: usize) {
        if let Some(direction) = context.direction_without_language() {
            for _ in 0..literals {
                self.note(LossKind::DirectionWithoutLanguage, direction);
            }
        }
    }

    /// Note what the `attributes` of an element in `context` say about its
    /// literal, which has a datatype.
    #[cold]
    pub(crate) fn note_typed(&mut self, context: &Context, attributes: &Attributes<'_>) {
        let said = |value: &Option<_>| -> Option<String> {
            let value: &std::borrow::Cow<'_, str> = value.as_ref()?;
            (!value.is_empty()).then(|| value.to_string())
        };
        if let Some(language) = said(&attributes.language) {
            self.note(LossKind::LanguageOfTypedLiteral, &language);
        }
        if context.has_directions()
            && let Some(direction) = said(&attributes.direction)
        {
            self.note(LossKind::DirectionWithoutLanguage, &direction);
        }
    }

    /// Whether the event that was handled lost something that waits.
    #[inline]
    pub(crate) const fn is_unplaced(&self) -> bool {
        self.unplaced > 0
    }

    /// The event that was handled starts at `position`.
    #[cold]
    pub(crate) fn place(&mut self, position: DocumentPosition) {
        let unplaced = std::mem::take(&mut self.unplaced);
        if let Some(waiting) = &mut self.waiting {
            for lost in waiting.losses.iter_mut().rev().take(unplaced) {
                lost.at(position);
            }
        }
    }

    pub(crate) fn take(&mut self) -> Option<LostData> {
        self.waiting.as_mut()?.losses.pop_front()
    }

    /// How many losses there were of `kind`.
    pub(crate) const fn count(&self, kind: LossKind) -> u64 {
        match &self.waiting {
            Some(waiting) => waiting.counts[kind as usize],
            None => 0,
        }
    }

    /// How many losses there was no room for.
    pub(crate) const fn omitted(&self) -> u64 {
        match &self.waiting {
            Some(waiting) => waiting.omitted,
            None => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_has_its_own_count() {
        let mut log = LossLog::default();
        for (place, kind) in LossKind::ALL.iter().copied().enumerate() {
            assert_eq!(kind as usize, place, "{kind:?}");
            log.note(kind, "x");
        }
        assert!(LossKind::ALL.iter().all(|kind| log.count(*kind) == 1));
    }
}
