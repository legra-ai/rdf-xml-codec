//! The namespace prefixes a document declares, kept on request.

use std::collections::{HashMap, HashSet};

use iri_namespace::PrefixLabel;
use iri_rfc3987::IriRef;

use crate::Error;

/// Every distinct binding of a prefix that one document declares, in
/// document order.
///
/// RDF/XML may bind a prefix again on an inner or a later element. A
/// consumer that writes the document's prefixes once, on the document
/// element, takes the first binding of each; one that follows the
/// declarations takes all of them.
pub(crate) struct DeclaredPrefixes {
    // bounded: labels and namespaces are capped by `limit` bytes.
    bindings: Vec<(PrefixLabel<String>, IriRef<String>)>,
    /// The index of the first binding of each label.
    // bounded: at most one entry per binding, counted with it.
    first: HashMap<Box<str>, usize>,
    /// The other namespaces of the labels that have more than one, by the
    /// index of the label's first binding.
    // bounded: one namespace per binding, counted with it.
    later: HashMap<usize, HashSet<Box<str>>>,
    bytes: usize,
    limit: usize,
}

impl DeclaredPrefixes {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            bindings: Vec::new(),
            first: HashMap::new(),
            later: HashMap::new(),
            bytes: 0,
            limit,
        }
    }

    /// Keep the binding of `label` to `namespace` unless the document
    /// declared it before.
    pub(super) fn record(
        &mut self,
        label: &PrefixLabel<String>,
        namespace: &IriRef<String>,
    ) -> Result<(), Error> {
        let text = label.as_str();
        if text == "xml" {
            return Ok(());
        }
        let Some(&first) = self.first.get(text) else {
            // The label is held twice.
            self.reserve(Self::ENTRY + 2 * text.len() + namespace.as_str().len())?;
            self.first.insert(text.into(), self.bindings.len());
            self.bindings.push((label.clone(), namespace.clone()));
            return Ok(());
        };
        // An element that repeats its declarations costs one comparison.
        if self.bindings[first].1.as_str() == namespace.as_str() {
            return Ok(());
        }
        self.record_later(first, label, namespace)
    }

    /// Keep another namespace of the label that `first` bound first, unless
    /// it is known.
    fn record_later(
        &mut self,
        first: usize,
        label: &PrefixLabel<String>,
        namespace: &IriRef<String>,
    ) -> Result<(), Error> {
        let text = namespace.as_str();
        let known = self.later.get(&first);
        if known.is_some_and(|known| known.contains(text)) {
            return Ok(());
        }
        let set = if known.is_none() { Self::SET } else { 0 };
        // The namespace is held twice.
        self.reserve(set + Self::ENTRY + label.as_str().len() + 2 * text.len())?;
        self.later.entry(first).or_default().insert(text.into());
        self.bindings.push((label.clone(), namespace.clone()));
        Ok(())
    }

    /// Count `size` more bytes, refused beyond the limit.
    fn reserve(&mut self, size: usize) -> Result<(), Error> {
        if size > self.limit - self.bytes {
            return Err(Error::PrefixLimit { limit: self.limit });
        }
        self.bytes += size;
        Ok(())
    }

    /// The fixed part of one binding: itself and the text that finds it. The
    /// index beside that text and the spare room of the maps are not counted.
    const ENTRY: usize = size_of::<(PrefixLabel<String>, IriRef<String>)>() + size_of::<Box<str>>();
    /// The fixed part of a label with more than one namespace.
    const SET: usize = size_of::<(usize, HashSet<Box<str>>)>();

    /// Every distinct binding, in the order of first declaration.
    pub(crate) fn iter(&self) -> impl Iterator<Item = (&PrefixLabel<String>, &IriRef<String>)> {
        self.bindings
            .iter()
            .map(|(label, namespace)| (label, namespace))
    }

    /// The first binding of every prefix, in document order.
    pub(crate) fn first(&self) -> impl Iterator<Item = (&PrefixLabel<String>, &IriRef<String>)> {
        self.iter()
            .enumerate()
            .filter(|(at, (label, _))| {
                self.later.is_empty() || self.first.get(label.as_str()) == Some(at)
            })
            .map(|(_, binding)| binding)
    }
}
