//! Anonymous nodes written inside the property that refers to them.
//!
//! `rdf:parseType="Resource"` makes the property element's content the
//! properties of a node without an identifier, so a node costs one element
//! level and its properties can arrive one at a time.

use tokio::io::AsyncWrite;

use super::{WriteError, Writer};
use crate::view::{IriView, ObjectView, SubjectView};

/// The property elements that hold the open anonymous nodes, outermost first.
#[derive(Default)]
pub(super) struct AnonymousNodes {
    // bounded: at most the writer's nesting limit of element names, each capped by the
    // fragment limit.
    elements: Vec<String>,
}

impl AnonymousNodes {
    pub(super) fn is_open(&self) -> bool {
        !self.elements.is_empty()
    }

    /// Opens a node inside the property element with this name.
    pub(super) fn open(&mut self, element: String) {
        self.elements.push(element);
    }

    /// Ends the innermost node. Returns the name of its property element.
    pub(super) fn close(&mut self) -> Result<String, WriteError> {
        self.elements.pop().ok_or(WriteError::NoAnonymousNode)
    }

    /// The number of nodes that are open inside one another.
    pub(super) fn depth(&self) -> Result<usize, WriteError> {
        match self.elements.len() {
            0 => Err(WriteError::NoAnonymousNode),
            depth => Ok(depth),
        }
    }
}

impl<W: AsyncWrite + Unpin> Writer<W> {
    /// Write the start of `subject predicate _:anonymous` and leave the
    /// anonymous node open for its properties.
    ///
    /// [`Self::write_property`] and [`Self::begin_nested_anonymous`] add the
    /// properties, and [`Self::end_anonymous`] ends the node. Until then the
    /// writer refuses other statements with
    /// [`WriteError::OpenAnonymousNode`]. The node has no identifier, so
    /// nothing else in the document can mention it: the caller vouches that
    /// nothing has to.
    ///
    /// # Errors
    ///
    /// Everything that [`Self::write`] refuses in a subject or predicate, and
    /// [`WriteError::NestingLimit`] when [`Self::with_nesting_limit`] allows
    /// no nesting.
    pub async fn begin_anonymous<'a>(
        &mut self,
        subject: impl Into<SubjectView<'a>>,
        predicate: impl Into<IriView<'a>>,
    ) -> Result<(), WriteError> {
        self.require_running()?;
        self.encoder
            .stage_anonymous(subject.into(), predicate.into())?;
        self.deliver().await
    }

    /// Write the start of `predicate _:anonymous` in the innermost open
    /// anonymous node, and leave the new node open.
    ///
    /// # Errors
    ///
    /// [`WriteError::NoAnonymousNode`] without an open node, and
    /// [`WriteError::NestingLimit`] when as many are open as
    /// [`Self::with_nesting_limit`] allows.
    pub async fn begin_nested_anonymous<'a>(
        &mut self,
        predicate: impl Into<IriView<'a>>,
    ) -> Result<(), WriteError> {
        self.require_running()?;
        self.encoder.stage_nested_anonymous(predicate.into())?;
        self.deliver().await
    }

    /// Write one property of the innermost open anonymous node.
    ///
    /// # Errors
    ///
    /// [`WriteError::NoAnonymousNode`] without an open node, and everything
    /// that [`Self::write`] refuses in a predicate or object.
    pub async fn write_property<'a>(
        &mut self,
        predicate: impl Into<IriView<'a>>,
        object: impl Into<ObjectView<'a>>,
    ) -> Result<(), WriteError> {
        self.require_running()?;
        self.encoder
            .stage_property(predicate.into(), &object.into())?;
        self.deliver().await
    }

    /// End the innermost open anonymous node.
    ///
    /// # Errors
    ///
    /// [`WriteError::NoAnonymousNode`] without an open node.
    pub async fn end_anonymous(&mut self) -> Result<(), WriteError> {
        self.require_running()?;
        self.encoder.stage_anonymous_end()?;
        self.deliver().await
    }
}
