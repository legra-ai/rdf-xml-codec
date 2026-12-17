//! IRI, blank node, and XML character helpers shared by the reader.

use std::collections::BTreeSet;

use iri_namespace::LocalGrammar;
use iri_rfc3987::{Iri, IriRef};
use rdf_structural_model::{BlankNodeId, Subject, Term};

use crate::{Config, Error};

pub(crate) fn subject_term(subject: &Subject) -> Term {
    match subject {
        Subject::Iri(iri) => Term::Iri(iri.clone()),
        Subject::BlankNode(blank) => Term::BlankNode(blank.clone()),
        Subject::Extension(never) => match *never {},
    }
}

pub(crate) fn fresh_blank(config: &Config, counter: &mut usize) -> Result<BlankNodeId, Error> {
    // An explicit rdf:nodeID is an NCName and cannot begin with a digit.
    // Each generated identity consumes at least one byte of the document.
    *counter += 1;
    BlankNodeId::try_new(config.scope.clone(), generated_label(*counter))
        .map_err(|_| Error::Syntax("invalid blank node label"))
}

/// `0` followed by the decimal counter, written without the formatter.
fn generated_label(counter: usize) -> String {
    let mut digits = [0u8; 20];
    let mut rest = counter;
    let mut start = digits.len();
    loop {
        start -= 1;
        digits[start] = b'0' + (rest % 10) as u8;
        rest /= 10;
        if rest == 0 {
            break;
        }
    }
    let mut label = String::with_capacity(1 + digits.len() - start);
    label.push('0');
    label.extend(digits[start..].iter().map(|&digit| char::from(digit)));
    label
}

pub(crate) fn blank(config: &Config, id: &str) -> Result<BlankNodeId, Error> {
    if LocalGrammar::NcName.validate(id).is_err() {
        return Err(Error::Syntax("invalid rdf:nodeID"));
    }
    BlankNodeId::try_new(config.scope.clone(), id.to_owned())
        .map_err(|_| Error::Syntax("invalid blank node label"))
}

pub(crate) fn iri(text: String) -> Result<Iri<String>, Error> {
    Iri::parse_owned(text).map_err(|_| Error::Syntax("invalid expanded IRI"))
}

pub(crate) fn fragment_free(base: &Iri<String>) -> Result<Iri<String>, Error> {
    match base.as_str().split_once('#') {
        Some((fragment_free, _)) => iri(fragment_free.to_owned()),
        None => Ok(base.clone()),
    }
}

pub(crate) fn resolve(text: &str, base: &Iri<String>) -> Result<Iri<String>, Error> {
    IriRef::parse(text)
        .map_err(|_| Error::Syntax("invalid IRI reference"))?
        .resolve_against(base)
        .map_err(|_| Error::Syntax("IRI reference could not be resolved"))
}

pub(crate) fn xml_whitespace(text: &str) -> bool {
    text.bytes()
        .all(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
}

pub(crate) fn check_text(text: &str) -> Result<&str, Error> {
    // Valid UTF-8 excludes surrogates, so the only characters XML 1.0
    // forbids are ASCII controls other than tab, newline and carriage
    // return, and the noncharacters U+FFFE and U+FFFF (EF BF BE, EF BF BF).
    // The branch-free control scan lets the compiler check whole vectors.
    let bytes = text.as_bytes();
    let control = bytes.iter().fold(false, |found, &b| {
        found | ((b < 0x20) & (b != b'\t') & (b != b'\n') & (b != b'\r'))
    });
    let noncharacter = || {
        memchr::memchr_iter(0xEF, bytes)
            .any(|at| bytes[at + 1] == 0xBF && matches!(bytes[at + 2], 0xBE | 0xBF))
    };
    if control || noncharacter() {
        return Err(Error::Syntax("invalid XML 1.0 character"));
    }
    Ok(text)
}

/// Resolved `rdf:ID` values seen so far, which must be unique per document.
pub(crate) struct IdRegistry {
    // bounded: the summed bytes of retained IDs are capped by the document
    // input budget and refused with `Error::IdLimit` beyond it.
    ids: BTreeSet<Iri<String>>,
    bytes: usize,
    limit: usize,
}

impl IdRegistry {
    pub(crate) const fn new(limit: usize) -> Self {
        Self {
            ids: BTreeSet::new(),
            bytes: 0,
            limit,
        }
    }

    pub(crate) fn register(&mut self, id: &str, base: &Iri<String>) -> Result<Iri<String>, Error> {
        if LocalGrammar::NcName.validate(id).is_err() {
            return Err(Error::Syntax("invalid rdf:ID"));
        }
        let identity = resolve(&format!("#{id}"), base)?;
        if self.ids.contains(&identity) {
            return Err(Error::Syntax("duplicate resolved rdf:ID"));
        }
        let length = identity.as_str().len();
        if length > self.limit - self.bytes {
            return Err(Error::IdLimit { limit: self.limit });
        }
        self.bytes += length;
        self.ids.insert(identity.clone());
        Ok(identity)
    }
}
