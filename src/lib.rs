//! Bounded, asynchronous RDF/XML input and output.
//!
//! [`RdfXmlReader`] pulls triples one at a time from a Tokio `AsyncRead`;
//! [`Writer`] renders triples one at a time to a Tokio `AsyncWrite`. With the
//! feature `document-writer`, `DocumentWriter` writes whole graphs in one
//! canonical layout.

const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const RDF_FIRST: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#first";
const RDF_REST: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#rest";
const RDF_NIL: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#nil";
const RDF_TYPE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";
const ITS: &str = "http://www.w3.org/2005/11/its";
const XML: &str = "http://www.w3.org/XML/1998/namespace";

mod attributes;
mod base;
mod budget;
mod buffers;
mod config;
mod context;
mod datatype;
mod document;
#[cfg(feature = "document-writer")]
mod document_writer;
mod emission;
mod error;
#[cfg(feature = "document-writer")]
mod form1;
#[cfg(feature = "format")]
mod format;
mod frame;
mod held;
mod language_contexts;
mod local_entities;
mod loss;
mod losses;
mod ordinal;
mod property_stack;
mod reader;
mod scopes;
mod terms;
mod tokenizer;
mod view;
mod vocabulary;
mod writer;
mod xml_literal;
mod xml_name;

pub use buffers::ReaderBuffers;
pub use config::{Config, Syntax, XmlLiteralMode};
#[cfg(feature = "document-writer")]
pub use document_writer::{
    DocumentError, DocumentPrefixes, DocumentWriter, NameRole, PropertyNamespaces,
};
pub use error::Error;
#[cfg(feature = "document-writer")]
pub use form1::{Form1Error, Form1StartComments, Form1Writer};
#[cfg(feature = "format")]
pub use format::{RdfXmlFormat, RdfXmlTriples};
pub use loss::{LossKind, LostData};
pub use memory_budget::reader::{LengthHint, MemoryBudget, MemoryBudgetError};
pub use ordinal::NodeOrdinal;
pub use rdf_structural_model::{BlankNodeOrigin, DatatypeOrigin, DocumentPosition};
pub use reader::{LentTriple, Omissions, RdfXmlReader};
pub use view::{
    BlankNodeView, IriView, LanguageView, LiteralView, NestedView, ObjectView, SubjectView,
    TripleView,
};
pub use writer::{RdfXmlEncoder, WriteError, Writer};
pub use xml_input::{CharacterEncoding, EncodingError};
