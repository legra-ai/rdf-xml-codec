//! Asynchronous RDF/XML output for simple graph statements.

use std::num::NonZeroUsize;

use rdf_structural_model::Triple;
use tokio::io::{AsyncWrite, AsyncWriteExt};

use self::fragment::Fragment;
use self::names::Names;
use self::node::OpenNode;
use self::statement::Renderer;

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
    node: OpenNode,
    rdf12: bool,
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
        Self {
            sink,
            fragment: Fragment::new(max_fragment_bytes.get()),
            names: Names::new(rdf12),
            node: OpenNode::default(),
            rdf12,
            started: false,
            stopped: false,
        }
    }

    /// Render one triple and await its complete delivery to the sink.
    pub async fn write(&mut self, triple: &Triple) -> Result<(), WriteError> {
        if self.stopped {
            return Err(WriteError::Stopped);
        }
        self.fragment.clear();
        let update = Renderer::new(&mut self.fragment, &self.names, self.rdf12)
            .statement(triple, &self.node)?;
        self.node.apply(update);
        self.stopped = true;
        if !self.started {
            self.sink.write_all(self.names.start.as_bytes()).await?;
            self.started = true;
        }
        self.sink.write_all(self.fragment.as_bytes()).await?;
        self.stopped = false;
        Ok(())
    }

    /// Write the closing tag and flush the sink, including for an empty graph.
    pub async fn finish(mut self) -> Result<W, WriteError> {
        if self.stopped {
            return Err(WriteError::Stopped);
        }
        if !self.started {
            self.sink.write_all(self.names.start.as_bytes()).await?;
        }
        self.fragment.clear();
        if self.node.is_open() {
            Renderer::new(&mut self.fragment, &self.names, self.rdf12).close_node(&self.node);
            self.node.close();
        }
        self.stopped = true;
        self.sink.write_all(self.fragment.as_bytes()).await?;
        self.sink.write_all(self.names.end.as_bytes()).await?;
        self.sink.flush().await?;
        Ok(self.sink)
    }
}
