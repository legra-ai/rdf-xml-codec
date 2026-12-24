//! The RDF vocabulary IRIs the reader emits, each parsed once, when a
//! document first needs it.
//!
//! Literal datatypes are included so that building a plain, language-tagged
//! or directional literal never parses its datatype IRI again.

use std::sync::OnceLock;

use iri_rfc3987::Iri;
use rdf_structural_model::{RDF_DIR_LANG_STRING, RDF_LANG_STRING, XSD_STRING};

use crate::{RDF, RDF_FIRST, RDF_NIL, RDF_REST, RDF_TYPE};

/// Parsed RDF vocabulary terms, cloned into triples instead of re-parsed.
///
/// Only the terms of ordinary node, property and literal syntax are held;
/// list, reification, annotation, XML literal and directional terms occur
/// rarely and are built on use, keeping the reader's resident state small.
#[derive(Default)]
pub(crate) struct Vocabulary {
    type_: OnceLock<Iri<String>>,
    string: OnceLock<Iri<String>>,
    lang_string: OnceLock<Iri<String>>,
}

impl Vocabulary {
    pub(crate) fn type_(&self) -> &Iri<String> {
        self.type_.get_or_init(|| Iri::known(RDF_TYPE))
    }

    pub(crate) fn string(&self) -> &Iri<String> {
        self.string.get_or_init(|| Iri::known(XSD_STRING))
    }

    pub(crate) fn lang_string(&self) -> &Iri<String> {
        self.lang_string.get_or_init(|| Iri::known(RDF_LANG_STRING))
    }

    fn rdf(local: &str) -> Iri<String> {
        Iri::known(&format!("{RDF}{local}"))
    }

    pub(crate) fn first(&self) -> Iri<String> {
        Iri::known(RDF_FIRST)
    }

    pub(crate) fn rest(&self) -> Iri<String> {
        Iri::known(RDF_REST)
    }

    pub(crate) fn nil(&self) -> Iri<String> {
        Iri::known(RDF_NIL)
    }

    pub(crate) fn xml_literal(&self) -> Iri<String> {
        Self::rdf("XMLLiteral")
    }

    pub(crate) fn statement(&self) -> Iri<String> {
        Self::rdf("Statement")
    }

    pub(crate) fn reification(&self, part: &str) -> Iri<String> {
        Self::rdf(part)
    }

    pub(crate) fn reifies(&self) -> Iri<String> {
        Self::rdf("reifies")
    }

    pub(crate) fn dir_lang_string(&self) -> Iri<String> {
        Iri::known(RDF_DIR_LANG_STRING)
    }
}
