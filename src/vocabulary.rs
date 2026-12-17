//! The RDF vocabulary IRIs the reader emits, parsed once per document.
//!
//! Literal datatypes are included so that building a plain, language-tagged
//! or directional literal never parses its datatype IRI again.

use iri_rfc3987::Iri;
use rdf_structural_model::{RDF_DIR_LANG_STRING, RDF_LANG_STRING, XSD_STRING};

use crate::{RDF, RDF_FIRST, RDF_NIL, RDF_REST, RDF_TYPE};

/// Parsed RDF vocabulary terms, cloned into triples instead of re-parsed.
///
/// Only the terms of ordinary node, property, list and literal syntax are
/// held; reification, annotation, XML literal and directional terms occur
/// rarely and are built on use, keeping the reader's resident state small.
pub(crate) struct Vocabulary {
    pub(crate) first: Iri<String>,
    pub(crate) rest: Iri<String>,
    pub(crate) nil: Iri<String>,
    pub(crate) type_: Iri<String>,
    pub(crate) string: Iri<String>,
    pub(crate) lang_string: Iri<String>,
}

impl Vocabulary {
    pub(crate) fn new() -> Self {
        Self {
            first: Iri::known(RDF_FIRST),
            rest: Iri::known(RDF_REST),
            nil: Iri::known(RDF_NIL),
            type_: Iri::known(RDF_TYPE),
            string: Iri::known(XSD_STRING),
            lang_string: Iri::known(RDF_LANG_STRING),
        }
    }

    fn rdf(local: &str) -> Iri<String> {
        Iri::known(&format!("{RDF}{local}"))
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
