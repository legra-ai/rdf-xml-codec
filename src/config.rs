//! Grammar selection and resource budgets for one input document.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;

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
}
