//! The members of collections.

use rdf_canonical_form::{NodeId, SubjectTree, Value};

use super::{Form1Error, Form1Writer, Task};

impl Form1Writer<'_> {
    /// Whether `rdf:parseType="Collection"` has no place for a member.
    pub(super) const fn needs_cell(member: &Value) -> bool {
        matches!(member, Value::Literal(_) | Value::Triple(_))
    }

    /// Write a member of a list of resources.
    pub(super) fn member<'t>(
        &mut self,
        member: &'t Value,
        open: &mut Vec<Task<'t>>,
    ) -> Result<(), Form1Error> {
        let description = self.names.rdf("Description");
        match member {
            Value::Iri(iri) => self.leaf(&description, "about", iri.as_str()),
            Value::Label(node) => self.leaf(&description, "nodeID", node.label()),
            Value::Node(node) => {
                open.push(Task::Node(*node));
                Ok(())
            }
            Value::Literal(_) | Value::Triple(_) => unreachable!("such a list has cells"),
        }
    }

    /// A list with literals: every cell is written, but without more
    /// indentation, so that one more member is one more pair of lines and one
    /// more end tag.
    pub(super) fn cells<'t>(
        &mut self,
        tree: &'t SubjectTree,
        name: &str,
        node: NodeId,
        members: Vec<&'t Value>,
        open: &mut Vec<Task<'t>>,
    ) -> Result<(), Form1Error> {
        self.start_as(name, "Resource")?;
        let count = members.len();
        self.members(tree, node, members, open, |at, member| {
            ((at > 0).then_some(Task::Rest), Task::First(member))
        })?;
        open.push(Task::Nil);
        open.extend(std::iter::repeat_n(Task::End, count));
        Ok(())
    }
}
