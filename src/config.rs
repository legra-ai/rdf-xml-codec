//! Grammar selection and resource budgets for one input document.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;

use memory_budget::reader::{LengthHint, MemoryBudget, MemoryBudgetError};

use xml_input::CharacterEncoding;

use crate::base::IriLimits;
use crate::budget::MemoryPlan;
use crate::emission::MAX_TRIPLE_TERMS;
use crate::held::HeldText;

/// RDF/XML grammar selected for an input document.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Syntax {
    Rdf11,
    #[default]
    Rdf12,
}

/// How the text of an XML literal is written: the content of
/// `rdf:parseType="Literal"`, and of a `parseType` that RDF/XML does not know.
///
/// Both modes write text, attribute values, comments and processing
/// instructions as canonical XML does: `&#x41;` is `A`, a CDATA section is
/// escaped text, `<b/>` is `<b></b>`, and a carriage return from a reference
/// is `&#xD;`. An `xml:lang` or `xml:base` around the literal is not in it.
///
/// A namespace name may be an IRI with characters outside ASCII, or a relative
/// one. Both modes keep it as it is, but a reasoner may report such a literal
/// as ill-typed, because the value space of `rdf:XMLLiteral` admits absolute
/// URI references only.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum XmlLiteralMode {
    /// Keep the attributes and namespace declarations of the source in their
    /// order, and add all namespaces in scope to the outer elements.
    ///
    /// This is for literals that use prefixes in values, such as
    /// `match="h:br"` in XSLT or `xsi:type="xsd:date"`: the other mode only
    /// declares the prefixes of element and attribute names. The same XML has
    /// another text in a document with other prefixes.
    PreserveNamespaces,
    /// Write [exclusive canonical XML](https://www.w3.org/TR/2002/REC-xml-exc-c14n-20020718/)
    /// with comments and an empty prefix list, as RDF/XML of 2004 asks for and
    /// the W3C tests expect: an element declares the namespaces that its names
    /// use, and attributes are sorted. The same XML has the same text in every
    /// document.
    #[default]
    ExclusiveCanonical,
}

/// The document's blank node scope, initial base if any, and byte budget.
#[derive(Clone, Debug)]
pub struct Config {
    pub(crate) scope: Iri<String>,
    pub(crate) base: Option<Iri<String>>,
    pub(crate) max_bytes: NonZeroUsize,
    pub(crate) max_event_bytes: usize,
    pub(crate) max_literal_bytes: usize,
    pub(crate) max_depth: usize,
    pub(crate) triple_nesting: usize,
    max_nested_text: Option<NonZeroUsize>,
    max_resolved_iri: Option<NonZeroUsize>,
    pub(crate) max_id_bytes: Option<NonZeroUsize>,
    pub(crate) max_prefix_bytes: Option<NonZeroUsize>,
    pub(crate) syntax: Syntax,
    pub(crate) xml_literals: XmlLiteralMode,
    pub(crate) encoding: Option<CharacterEncoding>,
    memory: MemoryPlan,
    length_hint: Option<LengthHint>,
}

impl Config {
    /// Read a document whose relative IRI references resolve against `base`
    /// until the document sets another with `xml:base`.
    pub const fn new(scope: Iri<String>, base: Iri<String>, max_bytes: NonZeroUsize) -> Self {
        Self::with_optional_base(scope, Some(base), max_bytes)
    }

    /// Read a document whose base IRI is not known. A relative reference
    /// outside the elements where the document sets `xml:base` is refused
    /// with [`Error::RelativeIri`](crate::Error::RelativeIri).
    pub const fn without_base(scope: Iri<String>, max_bytes: NonZeroUsize) -> Self {
        Self::with_optional_base(scope, None, max_bytes)
    }

    const fn with_optional_base(
        scope: Iri<String>,
        base: Option<Iri<String>>,
        max_bytes: NonZeroUsize,
    ) -> Self {
        Self {
            scope,
            base,
            max_bytes,
            max_event_bytes: 128 * 1024,
            max_literal_bytes: 1024 * 1024,
            max_depth: 64,
            triple_nesting: Self::MAX_TRIPLE_NESTING,
            max_nested_text: None,
            max_resolved_iri: None,
            max_id_bytes: None,
            max_prefix_bytes: None,
            syntax: Syntax::Rdf12,
            xml_literals: XmlLiteralMode::ExclusiveCanonical,
            encoding: None,
            memory: MemoryPlan::DEFAULT_PLAN,
            length_hint: None,
        }
    }

    /// Select the grammar. By default RDF 1.2 extension rules apply.
    pub const fn with_syntax(mut self, syntax: Syntax) -> Self {
        self.syntax = syntax;
        self
    }

    /// Read the document in `encoding`, which the caller knows from outside
    /// it, such as from an HTTP `Content-Type`. By RFC 7303 a byte order mark
    /// outranks it, and it outranks the name in the XML declaration, which is
    /// then not looked at.
    ///
    /// Text that was decoded before it came here is in
    /// [`CharacterEncoding::UTF_8`], whatever its declaration says.
    pub const fn with_encoding(mut self, encoding: CharacterEncoding) -> Self {
        self.encoding = Some(encoding);
        self
    }

    /// Select how the text of XML literals is written. By default it is
    /// exclusive canonical XML.
    pub const fn with_xml_literals(mut self, mode: XmlLiteralMode) -> Self {
        self.xml_literals = mode;
        self
    }

    /// Set the per-event input budget and the decoded literal byte budget.
    /// The reader caps the per-event budget just below 4 GiB. An IRI may not
    /// be longer than an event either, once it is resolved or its prefix is
    /// expanded.
    pub const fn with_state_limits(
        mut self,
        max_event_bytes: NonZeroUsize,
        max_literal_bytes: NonZeroUsize,
    ) -> Self {
        self.max_event_bytes = max_event_bytes.get();
        self.max_literal_bytes = max_literal_bytes.get();
        self
    }

    /// Set the maximum number of open XML elements in the parser. Triple
    /// terms have a limit of their own: [`Self::with_triple_nesting_limit`].
    pub const fn with_max_depth(mut self, max_depth: NonZeroUsize) -> Self {
        self.max_depth = max_depth.get();
        self
    }

    /// Allow the open elements to hold `bytes` of text together. The default is
    /// 4 MiB, or 32 times the per-event budget if that is more. A document that
    /// needs more is refused with
    /// [`Error::NestedTextLimit`](crate::Error::NestedTextLimit).
    ///
    /// This is what an element needs until it closes: its name as it is written,
    /// also inside an XML literal, its subject, predicate and value, its
    /// namespace declarations, and its `xml:base` and `xml:lang` if it states
    /// them. IRIs count in full, however short they are written.
    /// A namespace declaration and a property attribute count 128 bytes more,
    /// for the memory that they take besides their text.
    pub const fn with_nested_text_limit(mut self, bytes: NonZeroUsize) -> Self {
        self.max_nested_text = Some(bytes);
        self
    }

    pub(crate) fn nested_text_limit(&self) -> usize {
        match self.max_nested_text {
            Some(bytes) => bytes.get(),
            None => HeldText::default_limit(self.max_event_bytes),
        }
    }

    /// Allow an IRI that is longer than it is written, because of a prefix or the
    /// base, `bytes`. A longer one is refused with
    /// [`Error::IriLimit`](crate::Error::IriLimit). When the base itself is
    /// longer, a relative reference is refused with
    /// [`Error::BaseLimit`](crate::Error::BaseLimit).
    ///
    /// An IRI that is written in full may always be as long as an event. Without
    /// this so may any other, and a higher value than that has no effect. An
    /// entity counts as the text that it stands for.
    pub const fn with_resolved_iri_limit(mut self, bytes: NonZeroUsize) -> Self {
        self.max_resolved_iri = Some(bytes);
        self
    }

    pub(crate) const fn iri_limits(&self) -> IriLimits {
        match self.max_resolved_iri {
            Some(bytes) => IriLimits::new(self.max_event_bytes, bytes.get()),
            None => IriLimits::new(self.max_event_bytes, self.max_event_bytes),
        }
    }

    /// The most triple terms inside one another that a reader can allow.
    pub const MAX_TRIPLE_NESTING: usize = MAX_TRIPLE_TERMS;

    /// Allow `levels` triple terms inside one another, however many elements
    /// may be open. The default is [`Self::MAX_TRIPLE_NESTING`], and more
    /// counts as that: they own their parts, so copying, comparing and
    /// dropping them takes stack for every level. A document with more is
    /// refused with [`Error::TripleTermLimit`](crate::Error::TripleTermLimit).
    pub const fn with_triple_nesting_limit(mut self, levels: usize) -> Self {
        self.triple_nesting = if levels < Self::MAX_TRIPLE_NESTING {
            levels
        } else {
            Self::MAX_TRIPLE_NESTING
        };
        self
    }

    /// Set how many bytes of resolved `rdf:ID` values the reader may hold to
    /// refuse a repeated one. By default this is the document byte budget,
    /// so a caller that accepts documents of any size sets it.
    pub const fn with_max_id_bytes(mut self, max_id_bytes: NonZeroUsize) -> Self {
        self.max_id_bytes = Some(max_id_bytes);
        self
    }

    /// Keep the prefixes that the document declares, in at most
    /// `max_prefix_bytes`, for [`RdfXmlReader::declared_prefixes`] and
    /// [`RdfXmlReader::prefix_declarations`]. Every distinct namespace of a
    /// prefix counts, a repeated declaration does not. A document that
    /// declares more is refused with [`Error::PrefixLimit`]. By default none
    /// are kept.
    ///
    /// [`RdfXmlReader::declared_prefixes`]: crate::RdfXmlReader::declared_prefixes
    /// [`RdfXmlReader::prefix_declarations`]: crate::RdfXmlReader::prefix_declarations
    /// [`Error::PrefixLimit`]: crate::Error::PrefixLimit
    pub const fn with_declared_prefixes(mut self, max_prefix_bytes: NonZeroUsize) -> Self {
        self.max_prefix_bytes = Some(max_prefix_bytes);
        self
    }

    /// The smallest memory budget: a 512-byte input buffer and no name cache.
    pub const MINIMUM_MEMORY_BUDGET: MemoryBudget = MemoryPlan::MINIMUM;

    /// The default memory budget, 12 KiB: a 4 KiB input buffer and a name
    /// cache of up to 8 KiB, which fills only as a document uses distinct
    /// names.
    pub const DEFAULT_MEMORY_BUDGET: MemoryBudget = MemoryPlan::DEFAULT;

    /// Set the budget of the reader's two working buffers: the input buffer
    /// and the cache of expanded element and attribute names. It changes
    /// speed and memory, never which triples are read or when a triple is
    /// returned.
    ///
    /// The budget is *not* a cap on the reader's whole heap. What a document
    /// forces the reader to hold comes on top, each part under its own
    /// limit: an XML event longer than the input buffer, literal text, the
    /// state of open elements, namespace declarations, entity declarations,
    /// and the `rdf:ID` values seen. The README lists every part.
    ///
    /// # Errors
    ///
    /// A budget below [`Config::MINIMUM_MEMORY_BUDGET`].
    pub fn with_memory_budget(mut self, budget: MemoryBudget) -> Result<Self, MemoryBudgetError> {
        self.memory = MemoryPlan::try_new(budget)?;
        Ok(self)
    }

    /// Tell the reader how many bytes the source is expected to deliver,
    /// such as a file's length. The first input buffer is then no larger
    /// than the source needs, and within the memory budget large enough to
    /// read it at once. A wrong hint costs only speed or memory within the
    /// budget: it neither ends nor limits the document.
    pub const fn with_length_hint(mut self, length: LengthHint) -> Self {
        self.length_hint = Some(length);
        self
    }

    /// The division of the memory budget for this document.
    pub(crate) const fn memory_plan(&self) -> MemoryPlan {
        match self.length_hint {
            Some(hint) => self.memory.hinted(hint),
            None => self.memory,
        }
    }
}
