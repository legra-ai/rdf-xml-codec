//! Bounded, asynchronous RDF/XML input and output.
//!
//! [`RdfXmlReader`] pulls triples one at a time from a Tokio `AsyncRead`;
//! [`Writer`] renders triples one at a time to a Tokio `AsyncWrite`.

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
mod emission;
mod error;
mod frame;
mod language_contexts;
mod local_entities;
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
pub use error::Error;
pub use memory_budget::reader::{LengthHint, MemoryBudget, MemoryBudgetError};
pub use rdf_structural_model::{BlankNodeOrigin, DocumentPosition};
pub use reader::{LentTriple, RdfXmlReader};
pub use view::{
    BlankNodeView, IriView, LanguageView, LiteralView, NestedView, ObjectView, SubjectView,
    TripleView,
};
pub use writer::{WriteError, Writer};
