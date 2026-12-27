//! The encoder: statements become RDF/XML in the caller's memory.

use std::num::NonZeroUsize;

use iri_namespace::{Abbreviator, PrefixMap};
use iri_rfc3987::Iri;

use super::WriteError;
use super::anonymous::AnonymousNodes;
use super::fragment::Fragment;
use super::names::Names;
use super::node::OpenNode;
use super::statement::{DEFAULT_NESTING, Renderer};
use crate::view::{IriView, ObjectView, SubjectView, TripleView};

/// Encodes statements as RDF/XML, appended to the caller's buffer.
///
/// This is the encoder inside [`Writer`](crate::Writer), without a sink: use
/// it where a document is collected in memory. It takes the same statements,
/// has the same options, and appends the same text. It does no I/O.
///
/// The last node element stays open, because the next statement may be about
/// the same subject. [`Self::finish`] ends it, and the encoder can then start
/// another piece of text.
///
/// # A document in pieces
///
/// Several encoders, for example one for each task, can write one document.
/// Between [`Self::encode_start`] and [`Self::encode_end`], which are written
/// once, a finished piece is complete, so the pieces can follow one another in
/// any order. Statements share a node element within a piece. Give all
/// encoders of a document the same version and prefixes, as the start tag
/// declares them for all pieces. Give them the same option for labels too
/// ([`Self::preserving_blank_node_labels`]), so that a blank node gets the
/// same label in each piece.
///
/// ```
/// use std::num::NonZeroUsize;
///
/// use rdf_xml_codec::{IriView, ObjectView, RdfXmlEncoder, SubjectView, TripleView, WriteError};
///
/// fn encoder() -> RdfXmlEncoder {
///     RdfXmlEncoder::new(NonZeroUsize::MAX)
/// }
///
/// /// What each task does with its part of the data.
/// fn piece(subject: &str) -> Result<Vec<u8>, WriteError> {
///     let iri = IriView::new_unchecked;
///     let mut encoder = encoder();
///     let mut text = Vec::new();
///     for object in ["http://example.org/x", "http://example.org/y"] {
///         let triple = TripleView::new(
///             SubjectView::Iri(iri(subject)),
///             iri("http://example.org/p"),
///             ObjectView::Iri(iri(object)),
///         );
///         encoder.encode_triple(triple, &mut text)?;
///     }
///     encoder.finish(&mut text)?;
///     Ok(text)
/// }
///
/// let mut document = Vec::new();
/// encoder().encode_start(&mut document);
/// document.extend(piece("http://example.org/a")?);
/// document.extend(piece("http://example.org/b")?);
/// encoder().encode_end(&mut document)?;
/// let text = String::from_utf8(document)?;
/// assert_eq!(text.matches("<rdf:Description").count(), 2);
/// assert!(text.starts_with("<rdf:RDF") && text.ends_with("</rdf:RDF>\n"));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// An error leaves the caller's buffer as it was before the call, and the
/// encoder goes on without the refused statement.
pub struct RdfXmlEncoder {
    /// The text of one call, before it goes to the buffer or the sink.
    fragment: Fragment,
    names: Names,
    abbreviator: Abbreviator,
    node: OpenNode,
    anonymous: AnonymousNodes,
    rdf12: bool,
    nesting: usize,
    /// Whether text was written that depends on the prefixes.
    begun: bool,
}

impl RdfXmlEncoder {
    /// Encode RDF 1.1. A call may append `max_fragment_bytes`, without what
    /// ends the node before, and without the tags of the document.
    #[must_use]
    pub fn new(max_fragment_bytes: NonZeroUsize) -> Self {
        Self::with_version(max_fragment_bytes, false)
    }

    /// Encode RDF 1.2, with ITS metadata for directional literals. The limit
    /// is that of [`Self::new`].
    #[must_use]
    pub fn new_rdf12(max_fragment_bytes: NonZeroUsize) -> Self {
        Self::with_version(max_fragment_bytes, true)
    }

    pub(super) fn with_version(max_fragment_bytes: NonZeroUsize, rdf12: bool) -> Self {
        let names = Names::new(rdf12, &PrefixMap::default());
        Self {
            fragment: Fragment::new(max_fragment_bytes.get()),
            abbreviator: names.abbreviator(),
            names,
            node: OpenNode::default(),
            anonymous: AnonymousNodes::default(),
            rdf12,
            nesting: DEFAULT_NESTING,
            begun: false,
        }
    }

    /// Declare `prefixes` in the start tag of the document, and name types and
    /// properties under them, as
    /// [`Writer::with_prefixes`](crate::Writer::with_prefixes) does.
    ///
    /// # Errors
    ///
    /// Refused once the encoder has written something.
    pub fn with_prefixes(mut self, prefixes: &PrefixMap) -> Result<Self, WriteError> {
        if self.begun {
            return Err(WriteError::LATE_PREFIXES);
        }
        self.declare(prefixes);
        Ok(self)
    }

    pub(super) fn declare(&mut self, prefixes: &PrefixMap) {
        self.names = Names::new(self.rdf12, prefixes);
        self.abbreviator = self.names.abbreviator();
    }

    /// Allow `levels` triple terms and anonymous nodes inside one another, as
    /// [`Writer::with_nesting_limit`](crate::Writer::with_nesting_limit) does.
    #[must_use]
    pub fn with_nesting_limit(mut self, levels: usize) -> Self {
        self.nesting = levels;
        self
    }

    /// Write blank node labels as they are, as
    /// [`Writer::preserving_blank_node_labels`](crate::Writer::preserving_blank_node_labels)
    /// does.
    #[must_use]
    pub fn preserving_blank_node_labels(mut self, scope: Iri<String>) -> Self {
        self.fragment.preserve_labels(scope);
        self
    }

    /// Append the start tag of the document, with its namespaces.
    pub fn encode_start(&mut self, text: &mut Vec<u8>) {
        self.begun = true;
        text.extend_from_slice(self.start_tag());
    }

    /// Append one statement.
    ///
    /// Takes a [`TripleView`] of the caller's own text, or a reference to a
    /// structural triple.
    ///
    /// # Errors
    ///
    /// RDF/XML cannot express the statement, or it exceeds the limit.
    pub fn encode_triple<'a>(
        &mut self,
        triple: impl Into<TripleView<'a>>,
        text: &mut Vec<u8>,
    ) -> Result<(), WriteError> {
        self.stage_triple(&triple.into())?;
        self.append(text);
        Ok(())
    }

    /// Append the start of `subject predicate _:anonymous`, as
    /// [`Writer::begin_anonymous`](crate::Writer::begin_anonymous) writes it.
    ///
    /// # Errors
    ///
    /// Those of [`Self::encode_triple`], and [`WriteError::NestingLimit`] when
    /// [`Self::with_nesting_limit`] allows no nesting.
    pub fn begin_anonymous<'a>(
        &mut self,
        subject: impl Into<SubjectView<'a>>,
        predicate: impl Into<IriView<'a>>,
        text: &mut Vec<u8>,
    ) -> Result<(), WriteError> {
        self.stage_anonymous(subject.into(), predicate.into())?;
        self.append(text);
        Ok(())
    }

    /// Append the start of `predicate _:anonymous` in the innermost open
    /// anonymous node, and leave the new node open.
    ///
    /// # Errors
    ///
    /// [`WriteError::NoAnonymousNode`] without an open node, and
    /// [`WriteError::NestingLimit`] when as many are open as
    /// [`Self::with_nesting_limit`] allows.
    pub fn begin_nested_anonymous<'a>(
        &mut self,
        predicate: impl Into<IriView<'a>>,
        text: &mut Vec<u8>,
    ) -> Result<(), WriteError> {
        self.stage_nested_anonymous(predicate.into())?;
        self.append(text);
        Ok(())
    }

    /// Append one property of the innermost open anonymous node.
    ///
    /// # Errors
    ///
    /// [`WriteError::NoAnonymousNode`] without an open node, and those of
    /// [`Self::encode_triple`].
    pub fn encode_property<'a>(
        &mut self,
        predicate: impl Into<IriView<'a>>,
        object: impl Into<ObjectView<'a>>,
        text: &mut Vec<u8>,
    ) -> Result<(), WriteError> {
        self.stage_property(predicate.into(), &object.into())?;
        self.append(text);
        Ok(())
    }

    /// End the innermost open anonymous node.
    ///
    /// # Errors
    ///
    /// [`WriteError::NoAnonymousNode`] without an open node.
    pub fn end_anonymous(&mut self, text: &mut Vec<u8>) -> Result<(), WriteError> {
        self.stage_anonymous_end()?;
        self.append(text);
        Ok(())
    }

    /// End the open node element, so that the text is complete. The encoder
    /// can then start another piece.
    ///
    /// # Errors
    ///
    /// [`WriteError::OpenAnonymousNode`] while an anonymous node is open.
    pub fn finish(&mut self, text: &mut Vec<u8>) -> Result<(), WriteError> {
        self.stage_finish()?;
        self.append(text);
        Ok(())
    }

    /// End the open node element and append the end tag of the document.
    ///
    /// # Errors
    ///
    /// Those of [`Self::finish`].
    pub fn encode_end(&mut self, text: &mut Vec<u8>) -> Result<(), WriteError> {
        self.finish(text)?;
        text.extend_from_slice(self.end_tag());
        Ok(())
    }

    fn append(&mut self, text: &mut Vec<u8>) {
        self.begun = true;
        text.extend_from_slice(self.staged());
    }
}

/// What the encoder and the writer share. Each call leaves its text in the
/// fragment.
impl RdfXmlEncoder {
    /// The text of the last call.
    #[inline]
    pub(super) fn staged(&self) -> &[u8] {
        self.fragment.as_bytes()
    }

    pub(super) fn start_tag(&self) -> &[u8] {
        self.names.start.as_bytes()
    }

    pub(super) fn end_tag(&self) -> &[u8] {
        self.names.end.as_bytes()
    }

    #[inline]
    fn renderer(&mut self) -> (Renderer<'_>, &OpenNode) {
        self.fragment.clear();
        let renderer = Renderer::new(
            &mut self.fragment,
            &self.names,
            &mut self.abbreviator,
            self.rdf12,
            self.nesting,
        );
        (renderer, &self.node)
    }

    /// Refuses a statement or the end while an anonymous node is open.
    #[inline]
    pub(super) fn require_idle(&self) -> Result<(), WriteError> {
        if self.anonymous.is_open() {
            return Err(WriteError::OpenAnonymousNode);
        }
        Ok(())
    }

    #[inline]
    pub(super) fn stage_triple(&mut self, triple: &TripleView<'_>) -> Result<(), WriteError> {
        self.require_idle()?;
        self.fragment.clear();
        let update = Renderer::new(
            &mut self.fragment,
            &self.names,
            &mut self.abbreviator,
            self.rdf12,
            self.nesting,
        )
        .statement(triple, &self.node)?;
        self.node.apply(update, &self.names.node_prefix);
        Ok(())
    }

    pub(super) fn stage_anonymous(
        &mut self,
        subject: SubjectView<'_>,
        predicate: IriView<'_>,
    ) -> Result<(), WriteError> {
        self.require_idle()?;
        if self.nesting == 0 {
            return Err(WriteError::NestingLimit { limit: 0 });
        }
        self.fragment.clear();
        let (update, element) = Renderer::new(
            &mut self.fragment,
            &self.names,
            &mut self.abbreviator,
            self.rdf12,
            self.nesting,
        )
        .begin_anonymous(subject, predicate, &self.node)?;
        self.node.apply(update, &self.names.node_prefix);
        self.anonymous.open(element);
        Ok(())
    }

    pub(super) fn stage_nested_anonymous(
        &mut self,
        predicate: IriView<'_>,
    ) -> Result<(), WriteError> {
        if self.anonymous.depth()? >= self.nesting {
            return Err(WriteError::NestingLimit {
                limit: self.nesting,
            });
        }
        let (mut renderer, node) = self.renderer();
        let element = renderer.anonymous_property(predicate, node.namespace())?;
        self.anonymous.open(element);
        Ok(())
    }

    pub(super) fn stage_property(
        &mut self,
        predicate: IriView<'_>,
        object: &ObjectView<'_>,
    ) -> Result<(), WriteError> {
        let depth = self.anonymous.depth()?;
        let (mut renderer, node) = self.renderer();
        renderer.nested_property(predicate, object, node.namespace(), depth)
    }

    pub(super) fn stage_anonymous_end(&mut self) -> Result<(), WriteError> {
        let element = self.anonymous.close()?;
        // No larger than the start tag that the fragment limit admitted.
        self.fragment.clear();
        self.fragment.put_exempt("</");
        self.fragment.put_exempt(&element);
        self.fragment.put_exempt(">");
        Ok(())
    }

    pub(super) fn stage_finish(&mut self) -> Result<(), WriteError> {
        self.require_idle()?;
        let (mut renderer, node) = self.renderer();
        if node.is_open() {
            renderer.close_node(node);
            self.node.close();
        }
        Ok(())
    }
}
