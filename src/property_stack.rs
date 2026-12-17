//! The state of the open property elements, kept apart from the frames.

use crate::frame::Property;

/// Open property elements, innermost last.
///
/// Each [`Frame::Property`](crate::frame::Frame::Property) frame owns the
/// innermost entry. Keeping the entries in one reused list means opening a
/// property element allocates nothing once the list has reached the
/// document's property nesting.
pub(crate) struct PropertyStack {
    // bounded: one entry per open property frame, at most the element depth limit.
    open: Vec<Property>,
}

impl PropertyStack {
    /// Room for a property holding a nested node's property, the most
    /// common nesting.
    pub(crate) fn new() -> Self {
        Self {
            open: Vec::with_capacity(2),
        }
    }

    pub(crate) fn push(&mut self, property: Property) {
        self.open.reserve_exact(1);
        self.open.push(property);
    }

    pub(crate) fn pop(&mut self) -> Property {
        self.open.pop().expect("a property frame owns an entry")
    }

    pub(crate) fn innermost(&mut self) -> &mut Property {
        self.open
            .last_mut()
            .expect("a property frame owns an entry")
    }

    pub(crate) fn last(&self) -> Option<&Property> {
        self.open.last()
    }
}
