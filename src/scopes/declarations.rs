//! The stack of namespace declarations, searched by label.

use std::collections::HashMap;

use super::scoped::Scoped;

/// The namespace declarations of the open elements, the innermost last.
///
/// A few declarations are searched one after another. A document that
/// declares more gets an index, so that a name costs little more in the
/// scope of a hundred thousand declarations.
pub(super) struct Declarations {
    // bounded: the declarations of the open elements, each capped by the
    // per-event input budget, and the open elements by the depth limit.
    stack: Vec<Scoped>,
    /// Built for the rest of the document at more than
    /// [`Self::MAX_SCANNED`] declarations.
    index: Option<Box<Index>>,
}

/// The innermost declaration of each label. The map's hash is seeded at
/// random, so a document cannot choose labels that collide.
#[derive(Default)]
struct Index {
    // bounded: one entry per distinct label of the stack.
    innermost: HashMap<Box<str>, Entry>,
    /// What each declaration of the stack hides.
    // bounded: one entry per declaration of the stack.
    hidden: Vec<Option<Entry>>,
}

/// The declaration that a label has now.
#[derive(Clone, Copy)]
struct Entry {
    /// Its index in the stack.
    at: usize,
    /// The index of the declaration since which the label is bound without
    /// a break; it orders the bindings.
    since: usize,
}

impl Index {
    fn of(stack: &[Scoped]) -> Self {
        let mut index = Self::default();
        for at in 0..stack.len() {
            index.push(stack, at);
        }
        index
    }

    /// Add the declaration `at` of `stack`, which follows the others.
    fn push(&mut self, stack: &[Scoped], at: usize) {
        let label = stack[at].label().as_str();
        let entry = Entry { at, since: at };
        let Some(current) = self.innermost.get_mut(label) else {
            self.innermost.insert(label.into(), entry);
            self.hidden.push(None);
            return;
        };
        let hidden = *current;
        *current = if stack[hidden.at].namespace().is_some() {
            Entry { at, ..hidden }
        } else {
            entry
        };
        self.hidden.push(Some(hidden));
    }

    /// Take back the last declaration, which has `label`.
    fn pop(&mut self, label: &str) {
        match self.hidden.pop().flatten() {
            Some(hidden) => {
                if let Some(current) = self.innermost.get_mut(label) {
                    *current = hidden;
                }
            }
            None => {
                self.innermost.remove(label);
            }
        }
    }

    /// The bindings in scope, in first-declaration order.
    fn bindings<'a>(&self, stack: &'a [Scoped]) -> Vec<&'a Scoped> {
        // bounded: one entry per distinct label of the stack.
        let mut entries: Vec<Entry> = self.innermost.values().copied().collect();
        entries.sort_unstable_by_key(|entry| entry.since);
        entries
            .into_iter()
            .map(|entry| &stack[entry.at])
            .filter(|scoped| scoped.namespace().is_some())
            .collect()
    }
}

impl Declarations {
    /// The most declarations searched one after another.
    const MAX_SCANNED: usize = 32;

    pub(super) fn new(stack: Vec<Scoped>) -> Self {
        Self { stack, index: None }
    }

    /// The allocation of the stack, with its first `kept` declarations.
    pub(super) fn into_stack(self, kept: usize) -> Vec<Scoped> {
        let mut stack = self.stack;
        stack.truncate(kept);
        stack
    }

    pub(super) fn len(&self) -> usize {
        self.stack.len()
    }

    pub(super) fn at(&self, index: usize) -> &Scoped {
        &self.stack[index]
    }

    #[inline]
    pub(super) fn push(&mut self, scoped: Scoped) {
        self.stack.push(scoped);
        if self.index.is_some() || self.stack.len() > Self::MAX_SCANNED {
            self.index_last();
        }
    }

    /// Add the last declaration to the index, which this builds if needed.
    #[cold]
    fn index_last(&mut self) {
        match &mut self.index {
            Some(index) => index.push(&self.stack, self.stack.len() - 1),
            None => self.index = Some(Box::new(Index::of(&self.stack))),
        }
    }

    /// Remove the declarations of the element at `depth`, the innermost.
    /// Whether it had any.
    #[inline]
    pub(super) fn leave(&mut self, depth: usize) -> bool {
        let mut any = false;
        while let Some(last) = self.stack.last()
            && last.depth == depth
        {
            if let Some(index) = &mut self.index {
                index.pop(last.label().as_str());
            }
            self.stack.pop();
            any = true;
        }
        any
    }

    /// The index of the innermost declaration of `prefix`.
    pub(super) fn find(&self, prefix: &str) -> Option<usize> {
        match &self.index {
            None => self
                .stack
                .iter()
                .rposition(|scoped| scoped.label().as_str() == prefix),
            Some(index) => index.innermost.get(prefix).map(|entry| entry.at),
        }
    }

    /// The next outer declaration of the label of declaration `at`.
    pub(super) fn hidden_by(&self, at: usize) -> Option<usize> {
        match &self.index {
            None => {
                let label = self.stack[at].label();
                self.stack[..at]
                    .iter()
                    .rposition(|scoped| scoped.label() == label)
            }
            Some(index) => index.hidden[at].map(|entry| entry.at),
        }
    }

    /// The bindings in scope that the element at `depth`, the innermost,
    /// inherits, in first-declaration order.
    pub(super) fn inherited(&self, depth: usize) -> impl Iterator<Item = &Scoped> {
        let bindings = match &self.index {
            None => self.scan(),
            Some(index) => index.bindings(&self.stack),
        };
        bindings
            .into_iter()
            .filter(move |scoped| scoped.depth != depth)
    }

    /// The bindings in scope of a few declarations, in first-declaration
    /// order.
    fn scan(&self) -> Vec<&Scoped> {
        // bounded: at most MAX_SCANNED entries.
        let mut bindings: Vec<&Scoped> = Vec::new();
        for scoped in &self.stack {
            let position = bindings.iter().position(|b| b.label() == scoped.label());
            match (scoped.namespace(), position) {
                (Some(_), Some(position)) => bindings[position] = scoped,
                (Some(_), None) => bindings.push(scoped),
                (None, Some(position)) => drop(bindings.remove(position)),
                (None, None) => {}
            }
        }
        bindings
    }
}

#[cfg(test)]
mod tests;
