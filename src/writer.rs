//! Asynchronous RDF/XML output for simple graph statements.

use std::num::NonZeroUsize;

use iri_namespace::{Abbreviator, PrefixMap};
use iri_rfc3987::Iri;
use tokio::io::{AsyncWrite, AsyncWriteExt};

use self::anonymous::AnonymousNodes;
use self::fragment::Fragment;
use self::names::Names;
use self::node::OpenNode;
use self::statement::{DEFAULT_NESTING, Renderer};
use crate::view::TripleView;

mod anonymous;
mod fragment;
mod names;
mod node;
mod statement;

/// A statement that cannot be rendered, an output limit, or a sink failure.
#[derive(Debug, thiserror::Error)]
pub enum WriteError {
    #[error("RDF/XML sink failed: {0}")]
    Io(#[from] std::io::Error),
    #[error("RDF/XML statement fragment exceeds {limit} bytes")]
    FragmentLimit { limit: usize },
    #[error("RDF/XML cannot write predicate <{predicate}> as an XML element name")]
    UnwritablePredicate { predicate: String },
    #[error("RDF/XML cannot write this value: {0}")]
    Unsupported(&'static str),
    /// The writer preserves labels, and the node is not of its scope.
    #[error("blank node does not belong to the writer's scope")]
    BlankNodeScope,
    /// The writer preserves labels, and this one is not an XML `NCName`.
    #[error("blank node label is not an XML NCName")]
    BlankNodeLabel,
    /// The statement cannot be written while an anonymous node is open.
    #[error("an anonymous node is still open")]
    OpenAnonymousNode,
    /// Triple terms and anonymous nodes nest deeper than the writer allows.
    #[error("triple terms and anonymous nodes nest deeper than {limit} levels")]
    NestingLimit { limit: usize },
    /// No anonymous node is open.
    #[error("no anonymous node is open")]
    NoAnonymousNode,
    #[error("the writer stopped during an earlier output operation")]
    Stopped,
}

/// An RDF/XML writer that delivers each statement before accepting the next.
///
/// Consecutive statements about one subject share a node element: it is a
/// typed node element when the subject's first statement is its `rdf:type`,
/// and plain literals become property attributes while its start tag is
/// open. Only the newest node stays open, so the writer never holds more
/// than one subject. At most one bounded fragment is held while awaiting
/// the output. Dropping a
/// pending write or receiving an I/O error stops the writer because partial
/// XML may already have reached the sink. Rejected values and fragment limits
/// are detected before any bytes from that call are written.
pub struct Writer<W> {
    sink: W,
    fragment: Fragment,
    names: Names,
    abbreviator: Abbreviator,
    node: OpenNode,
    anonymous: AnonymousNodes,
    rdf12: bool,
    nesting: usize,
    started: bool,
    stopped: bool,
}

impl<W: AsyncWrite + Unpin> Writer<W> {
    /// Write RDF 1.1. The fragment bound excludes the fixed document tags.
    pub fn new(sink: W, max_fragment_bytes: NonZeroUsize) -> Self {
        Self::with_version(sink, max_fragment_bytes, false)
    }

    /// Write RDF 1.2 with ITS metadata for directional literals.
    /// The fragment bound excludes the fixed document tags.
    pub fn new_rdf12(sink: W, max_fragment_bytes: NonZeroUsize) -> Self {
        Self::with_version(sink, max_fragment_bytes, true)
    }

    fn with_version(sink: W, max_fragment_bytes: NonZeroUsize, rdf12: bool) -> Self {
        let names = Names::new(rdf12, &PrefixMap::default());
        Self {
            sink,
            fragment: Fragment::new(max_fragment_bytes.get()),
            abbreviator: names.abbreviator(),
            names,
            node: OpenNode::default(),
            anonymous: AnonymousNodes::default(),
            rdf12,
            nesting: DEFAULT_NESTING,
            started: false,
            stopped: false,
        }
    }

    /// Declare `prefixes` on the document element and name types and
    /// properties under them, choosing the longest matching namespace.
    ///
    /// Bindings that RDF/XML cannot declare for this use are left out: the
    /// default prefix, labels starting with `xml`, a relative namespace, and
    /// the RDF and ITS namespaces and labels, which the writer binds itself.
    /// Names outside the
    /// declared namespaces are bound on their own element, as without
    /// prefixes. The fragment bound excludes the declarations.
    ///
    /// # Errors
    ///
    /// Refused once a triple has been written: the document element is out.
    pub fn with_prefixes(mut self, prefixes: &PrefixMap) -> Result<Self, WriteError> {
        if self.started || self.stopped {
            return Err(WriteError::Unsupported(
                "prefixes declared after the first statement",
            ));
        }
        self.names = Names::new(self.rdf12, prefixes);
        self.abbreviator = self.names.abbreviator();
        Ok(self)
    }

    /// Allow `levels` triple terms and anonymous nodes inside one another.
    ///
    /// The default is 30. A triple term adds two element levels, so with it
    /// the output fits the default depth budget of
    /// [`RdfXmlReader`](crate::RdfXmlReader); deeper documents need a reader
    /// with a larger one.
    #[must_use]
    pub fn with_nesting_limit(mut self, levels: usize) -> Self {
        self.nesting = levels;
        self
    }

    /// Write blank node labels as they are: the node `x` of `scope` becomes
    /// `rdf:nodeID="x"`.
    ///
    /// Labels are the caller's here, and equal labels are one node, so all
    /// nodes must belong to `scope`. A node of another scope is refused with
    /// [`WriteError::BlankNodeScope`], and a label that is not an XML
    /// `NCName` with [`WriteError::BlankNodeLabel`]. Among the latter are the
    /// labels that [`RdfXmlReader`](crate::RdfXmlReader) gives to anonymous
    /// nodes: give those a label of your own.
    ///
    /// Without this, labels are encoded, and any label and scope can be
    /// written.
    #[must_use]
    pub fn preserving_blank_node_labels(mut self, scope: Iri<String>) -> Self {
        self.fragment.preserve_labels(scope);
        self
    }

    /// Render one triple and await its complete delivery to the sink.
    ///
    /// Takes a [`TripleView`] of the caller's own text, or a reference to a
    /// structural triple.
    pub async fn write<'a>(&mut self, triple: impl Into<TripleView<'a>>) -> Result<(), WriteError> {
        self.require_idle()?;
        self.fragment.clear();
        let update = Renderer::new(
            &mut self.fragment,
            &self.names,
            &mut self.abbreviator,
            self.rdf12,
            self.nesting,
        )
        .statement(&triple.into(), &self.node)?;
        self.node.apply(update, &self.names.node_prefix);
        // As `deliver`, whose own future costs more than it does.
        self.stopped = true;
        if !self.started {
            self.start().await?;
        }
        self.sink.write_all(self.fragment.as_bytes()).await?;
        self.stopped = false;
        Ok(())
    }

    /// Refuses to go on after an interrupted output operation.
    fn require_running(&self) -> Result<(), WriteError> {
        if self.stopped {
            return Err(WriteError::Stopped);
        }
        Ok(())
    }

    /// Refuses a statement or the end of the document while an anonymous node
    /// is open.
    fn require_idle(&self) -> Result<(), WriteError> {
        self.require_running()?;
        if self.anonymous.is_open() {
            return Err(WriteError::OpenAnonymousNode);
        }
        Ok(())
    }

    /// Hand the fragment to the sink, after the document start tag.
    async fn deliver(&mut self) -> Result<(), WriteError> {
        self.stopped = true;
        if !self.started {
            self.start().await?;
        }
        self.sink.write_all(self.fragment.as_bytes()).await?;
        self.stopped = false;
        Ok(())
    }

    /// Write the document start tag.
    async fn start(&mut self) -> Result<(), WriteError> {
        self.sink.write_all(self.names.start.as_bytes()).await?;
        self.started = true;
        Ok(())
    }

    /// Flush the sink, so that every written statement leaves its buffers.
    ///
    /// The newest node element stays open: its end tag is written with the
    /// next subject or by [`Self::finish`]. A cancelled flush loses nothing
    /// and can be repeated; a failed one stops the writer.
    ///
    /// # Errors
    ///
    /// [`WriteError::Io`] when the sink fails.
    pub async fn flush(&mut self) -> Result<(), WriteError> {
        self.require_running()?;
        self.sink.flush().await.map_err(|error| {
            self.stopped = true;
            WriteError::Io(error)
        })
    }

    /// Write the closing tag and flush the sink, including for an empty graph.
    ///
    /// # Errors
    ///
    /// [`WriteError::OpenAnonymousNode`] while an anonymous node is open: the
    /// document is incomplete.
    pub async fn finish(mut self) -> Result<W, WriteError> {
        self.require_idle()?;
        if !self.started {
            self.sink.write_all(self.names.start.as_bytes()).await?;
        }
        self.fragment.clear();
        if self.node.is_open() {
            Renderer::new(
                &mut self.fragment,
                &self.names,
                &mut self.abbreviator,
                self.rdf12,
                self.nesting,
            )
            .close_node(&self.node);
            self.node.close();
        }
        self.stopped = true;
        self.sink.write_all(self.fragment.as_bytes()).await?;
        self.sink.write_all(self.names.end.as_bytes()).await?;
        self.sink.flush().await?;
        Ok(self.sink)
    }
}
