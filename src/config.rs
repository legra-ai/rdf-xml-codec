//! Grammar selection and resource budgets for one input document.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;

use crate::budget::{MemoryBudget, MemoryPlan};

/// RDF/XML grammar selected for an input document.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Syntax {
    Rdf11,
    #[default]
    Rdf12,
}

/// Lexical serialization of RDF/XML parse-type literals.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum XmlLiteralMode {
    /// Serialize the fragment with its inherited namespace bindings.
    #[default]
    PreserveNamespaces,
    /// Apply exclusive XML 1.0 canonicalization with comments and an empty prefix list.
    ExclusiveCanonical,
}

/// The document's blank node scope, initial base, and byte budget.
#[derive(Clone, Debug)]
pub struct Config {
    pub(crate) scope: Iri<String>,
    pub(crate) base: Iri<String>,
    pub(crate) max_bytes: NonZeroUsize,
    pub(crate) max_event_bytes: usize,
    pub(crate) max_literal_bytes: usize,
    pub(crate) max_depth: usize,
    pub(crate) syntax: Syntax,
    pub(crate) xml_literals: XmlLiteralMode,
    memory: MemoryBudget,
    length_hint: Option<u64>,
}

impl Config {
    pub const fn new(scope: Iri<String>, base: Iri<String>, max_bytes: NonZeroUsize) -> Self {
        Self {
            scope,
            base,
            max_bytes,
            max_event_bytes: 128 * 1024,
            max_literal_bytes: 1024 * 1024,
            max_depth: 64,
            syntax: Syntax::Rdf12,
            xml_literals: XmlLiteralMode::PreserveNamespaces,
            memory: MemoryBudget::DEFAULT,
            length_hint: None,
        }
    }
    /// Select the grammar. By default RDF 1.2 extension rules apply.
    pub const fn with_syntax(mut self, syntax: Syntax) -> Self {
        self.syntax = syntax;
        self
    }

    /// Select the lexical serialization of parse-type XML literals.
    pub const fn with_xml_literals(mut self, mode: XmlLiteralMode) -> Self {
        self.xml_literals = mode;
        self
    }

    /// Set the per-event input budget and the decoded literal byte budget.
    /// The reader caps the per-event budget just below 4 GiB.
    pub const fn with_state_limits(
        mut self,
        max_event_bytes: NonZeroUsize,
        max_literal_bytes: NonZeroUsize,
    ) -> Self {
        self.max_event_bytes = max_event_bytes.get();
        self.max_literal_bytes = max_literal_bytes.get();
        self
    }

    /// Set the maximum number of open XML elements in the parser.
    pub const fn with_max_depth(mut self, max_depth: NonZeroUsize) -> Self {
        self.max_depth = max_depth.get();
        self
    }

    /// Set the budget of the input buffer and the name cache. It changes
    /// speed and memory, never which triples are read or when a triple is
    /// returned; [`MemoryBudget`] says what it covers.
    pub const fn with_memory_budget(mut self, budget: MemoryBudget) -> Self {
        self.memory = budget;
        self
    }

    /// Tell the reader how many bytes the source is expected to deliver,
    /// such as a file's length. The first input buffer is then no larger
    /// than the source needs, and within the memory budget large enough to
    /// read it at once. A wrong hint costs only speed or memory within the
    /// budget: it neither ends nor limits the document.
    pub const fn with_length_hint(mut self, bytes: u64) -> Self {
        self.length_hint = Some(bytes);
        self
    }

    /// The division of the memory budget for this document.
    pub(crate) const fn memory_plan(&self) -> MemoryPlan {
        self.memory.plan(self.length_hint)
    }
}
