//! What the document writer cannot say.

use std::fmt;

use iri_namespace::RdfToolkitNameError;
use rdf_canonical_form::CollectionLoss;

/// The graph says something that [`DocumentWriter`](crate::DocumentWriter) has
/// no way to write, or a limit was reached.
///
/// rdf-toolkit drops or changes statements in these cases, or writes a
/// document that is not well-formed. Here they are errors.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DocumentError {
    /// An IRI has no faithful name.
    #[error("cannot write the {role} <{iri}>: {reason}")]
    Name {
        /// Where the IRI occurs.
        role: NameRole,
        /// The IRI.
        iri: String,
        /// What is wrong with its name.
        reason: RdfToolkitNameError,
    },
    /// A collection says more than the members it is written as.
    #[error("cannot write the collection under <{property}> of {subject}: {loss}")]
    Collection {
        /// The subject that has the collection as value.
        subject: String,
        /// The property that has the collection as value.
        property: String,
        /// What would be lost.
        loss: CollectionLoss,
    },
    /// A value that only
    /// [`DocumentOrder::Form1`](rdf_canonical_form::DocumentOrder::Form1)
    /// allows: a blank node with a label, a triple term, a literal with a base
    /// direction, or a collection with a literal.
    #[error("this layout cannot write a value of <{property}> of {subject}")]
    NotInLayout {
        /// The subject of the statement.
        subject: String,
        /// The property of the statement.
        property: String,
    },
    /// The type `rdf:Description` cannot be told from the element that is
    /// written for a node without a type.
    #[error("cannot write the type rdf:Description of {subject}")]
    DescriptionType {
        /// The subject with that type.
        subject: String,
    },
    /// A character that XML 1.0 cannot represent.
    #[error("XML cannot represent the character U+{:04X} in {text:?}", u32::from(*.character))]
    Character {
        /// The character.
        character: char,
        /// The text it occurs in.
        text: String,
    },
    /// A namespace with a percent sign, which starts a parameter entity in
    /// the value of an XML entity.
    #[error(
        "cannot declare an entity for the prefix {prefix}: the namespace \
         <{namespace}> has a percent sign"
    )]
    EntityValue {
        /// The prefix.
        prefix: String,
        /// The namespace.
        namespace: String,
    },
    /// The properties use more namespaces than the limit allows.
    #[error("the namespaces of the properties take more than {limit} bytes")]
    Namespaces {
        /// The limit in bytes.
        limit: usize,
    },
}

/// Where an IRI occurs in a statement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameRole {
    /// The subject.
    Subject,
    /// The property.
    Property,
    /// The object, when it is written as an element.
    Type,
    /// The object.
    Object,
    /// The datatype of a literal.
    Datatype,
}

impl fmt::Display for NameRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Subject => "subject",
            Self::Property => "property",
            Self::Type => "type",
            Self::Object => "object",
            Self::Datatype => "datatype",
        })
    }
}
