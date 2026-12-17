//! The names of the open elements, which end tags must match.

/// The open element names, stored end to end in one string.
#[derive(Default)]
pub(super) struct OpenNames {
    // bounded: the open element names, capped by the event budget times the depth limit.
    names: String,
    // bounded: one start offset per open element, capped by the depth limit.
    starts: Vec<usize>,
}

impl OpenNames {
    pub(super) fn push(&mut self, name: &str) {
        self.starts.push(self.names.len());
        self.names.push_str(name);
    }

    /// The innermost open name.
    pub(super) fn innermost(&self) -> &str {
        &self.names[self.starts.last().copied().unwrap_or(self.names.len())..]
    }

    pub(super) fn pop(&mut self) {
        if let Some(start) = self.starts.pop() {
            self.names.truncate(start);
        }
    }

    /// Closes the innermost element if it has `name`; otherwise returns the
    /// expected name, or `None` when no element is open.
    pub(super) fn close(&mut self, name: &str) -> Result<(), Option<String>> {
        let Some(&start) = self.starts.last() else {
            return Err(None);
        };
        let expected = &self.names[start..];
        if expected != name {
            return Err(Some(expected.to_owned()));
        }
        self.pop();
        Ok(())
    }
}
