//! Anonymous nodes written inside the property that refers to them.
//!
//! `rdf:parseType="Resource"` makes the property element's content the
//! properties of a node without an identifier, so a node costs one element
//! level and its properties can arrive one at a time.

use tokio::io::AsyncWrite;

use super::statement::Renderer;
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

    /// The number of nodes that are open inside one another.
    fn depth(&self) -> Result<usize, WriteError> {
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
        self.require_idle()?;
        if self.nesting == 0 {
            return Err(WriteError::NestingLimit { limit: 0 });
        }
        self.fragment.clear();
        let mut renderer = Renderer::new(
            &mut self.fragment,
            &self.names,
            &mut self.abbreviator,
            self.rdf12,
            self.nesting,
        );
        let (update, element) =
            renderer.begin_anonymous(subject.into(), predicate.into(), &self.node)?;
        self.node.apply(update, &self.names.node_prefix);
        self.anonymous.elements.push(element);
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
        if self.anonymous.depth()? >= self.nesting {
            return Err(WriteError::NestingLimit {
                limit: self.nesting,
            });
        }
        self.fragment.clear();
        let element = Renderer::new(
            &mut self.fragment,
            &self.names,
            &mut self.abbreviator,
            self.rdf12,
            self.nesting,
        )
        .anonymous_property(predicate.into(), self.node.namespace())?;
        self.anonymous.elements.push(element);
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
        let depth = self.anonymous.depth()?;
        self.fragment.clear();
        Renderer::new(
            &mut self.fragment,
            &self.names,
            &mut self.abbreviator,
            self.rdf12,
            self.nesting,
        )
        .nested_property(
            predicate.into(),
            &object.into(),
            self.node.namespace(),
            depth,
        )?;
        self.deliver().await
    }

    /// End the innermost open anonymous node.
    ///
    /// # Errors
    ///
    /// [`WriteError::NoAnonymousNode`] without an open node.
    pub async fn end_anonymous(&mut self) -> Result<(), WriteError> {
        self.require_running()?;
        let element = self
            .anonymous
            .elements
            .pop()
            .ok_or(WriteError::NoAnonymousNode)?;
        // No larger than the start tag that the fragment limit admitted.
        self.fragment.clear();
        self.fragment.put_exempt("</");
        self.fragment.put_exempt(&element);
        self.fragment.put_exempt(">");
        self.deliver().await
    }
}
