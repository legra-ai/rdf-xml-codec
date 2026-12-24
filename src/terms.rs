//! IRI, blank node, and XML character helpers shared by the reader.

use std::borrow::Cow;
use std::collections::BTreeSet;

use iri_namespace::LocalGrammar;
use iri_rfc3987::Iri;
use rdf_structural_model::{BlankNodeId, BlankNodeOrigin, Subject, Term, Triple};

use crate::base::Base;
use crate::{Config, Error};

pub(crate) fn subject_term(subject: &Subject) -> Term {
    match subject {
        Subject::Iri(iri) => Term::Iri(iri.clone()),
        Subject::BlankNode(blank) => Term::BlankNode(blank.clone()),
        Subject::Extension(never) => match *never {},
    }
}

/// `triple` in its own text. A triple term in it takes one allocation.
pub(crate) fn lent_triple(triple: &Triple) -> Triple<&str> {
    Triple::new(
        lent_subject(triple.subject()),
        triple.predicate().borrow(),
        lent_term(triple.object()),
    )
}

pub(crate) fn lent_subject(subject: &Subject) -> Subject<&str> {
    match subject {
        Subject::Iri(iri) => Subject::Iri(iri.borrow()),
        Subject::BlankNode(blank) => Subject::BlankNode(blank.as_ref()),
        Subject::Extension(never) => match *never {},
    }
}

pub(crate) fn lent_term(term: &Term) -> Term<&str> {
    match term {
        Term::Iri(iri) => Term::Iri(iri.borrow()),
        Term::BlankNode(blank) => Term::BlankNode(blank.as_ref()),
        Term::Literal(literal) => Term::Literal(literal.as_ref()),
        Term::Triple(triple) => Term::Triple(Box::new(lent_triple(triple))),
        Term::Extension(never) => match *never {},
    }
}

pub(crate) fn fresh_blank(config: &Config, counter: &mut usize) -> Result<BlankNodeId, Error> {
    // Each generated identity consumes at least one byte of the document.
    *counter += 1;
    BlankNodeId::try_new(config.scope.clone(), generated_label(*counter))
        .map_err(|_| Error::Syntax("invalid blank node label"))
}

/// How the document introduced the node that [`fresh_blank`] or [`blank`]
/// labelled `label`.
pub(crate) fn blank_origin(label: &str) -> BlankNodeOrigin {
    if label.starts_with(GENERATED) {
        BlankNodeOrigin::Anonymous
    } else {
        BlankNodeOrigin::Labelled
    }
}

/// What generated labels start with. An explicit `rdf:nodeID` is an `NCName`
/// and cannot begin with a digit.
const GENERATED: char = '0';

/// [`GENERATED`] followed by the decimal counter, written without the formatter.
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
    label.push(GENERATED);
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

pub(crate) fn xml_whitespace(text: &str) -> bool {
    text.bytes()
        .all(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
}

/// Character data checked as [`check_text`] does, borrowed unchanged when
/// it holds no control byte and so no carriage return to normalize.
pub(crate) fn checked_content<'t>(
    raw: &'t str,
    normalized: impl FnOnce() -> Cow<'t, str>,
) -> Result<Cow<'t, str>, Error> {
    let bytes = raw.as_bytes();
    if !has_control_or(bytes, [0xEF]) {
        return Ok(Cow::Borrowed(raw));
    }
    check_characters(bytes, 0, bytes.len())?;
    Ok(normalized())
}

pub(crate) fn check_text(text: &str) -> Result<&str, Error> {
    // Valid UTF-8 excludes surrogates, so the only characters XML 1.0
    // forbids are ASCII controls other than tab, newline and carriage
    // return, and the noncharacters U+FFFE and U+FFFF (EF BF BE, EF BF BF).
    let bytes = text.as_bytes();
    if has_control_or(bytes, [0xEF]) {
        check_characters(bytes, 0, bytes.len())?;
    }
    Ok(text)
}

/// Whether `bytes` holds a byte below 0x20 or equal to one of `wanted`,
/// screened eight bytes at a time. Tab, newline and carriage return count
/// as controls.
pub(crate) fn has_control_or<const N: usize>(bytes: &[u8], wanted: [u8; N]) -> bool {
    const ONES: u64 = u64::from_ne_bytes([0x01; 8]);
    const HIGHS: u64 = u64::from_ne_bytes([0x80; 8]);
    const SPACES: u64 = u64::from_ne_bytes([0x20; 8]);
    let (words, rest) = bytes.as_chunks::<8>();
    let mut hits = 0;
    for word in words {
        let value = u64::from_ne_bytes(*word);
        hits |= value.wrapping_sub(SPACES) & !value;
        for byte in wanted {
            let equal = value ^ u64::from_ne_bytes([byte; 8]);
            hits |= equal.wrapping_sub(ONES) & !equal;
        }
    }
    hits & HIGHS != 0 || rest.iter().any(|b| *b < 0x20 || wanted.contains(b))
}

/// Checks the characters starting in `bytes[from..to]`.
fn check_characters(bytes: &[u8], from: usize, to: usize) -> Result<(), Error> {
    for at in from..to {
        let invalid = match bytes[at] {
            b'\t' | b'\n' | b'\r' => false,
            byte if byte < 0x20 => true,
            0xEF => bytes[at + 1] == 0xBF && matches!(bytes[at + 2], 0xBE | 0xBF),
            _ => false,
        };
        if invalid {
            return Err(Error::Syntax("invalid XML 1.0 character"));
        }
    }
    Ok(())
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

    pub(crate) fn register(&mut self, id: &str, base: &Base) -> Result<Iri<String>, Error> {
        if LocalGrammar::NcName.validate(id).is_err() {
            return Err(Error::Syntax("invalid rdf:ID"));
        }
        let identity = base.resolve(&format!("#{id}"))?;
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
