//! Writing the caller's own text without converting it to owned terms.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use rdf_structural_model::{
    BaseDirection, BlankNodeId, LanguageTag, Literal, ModelError, Subject, Term, Triple,
};
use rdf_xml_codec::{
    BlankNodeView, IriView, LanguageView, LiteralView, ObjectView, SubjectView, TripleView,
    WriteError, Writer,
};

const P: IriView<'static> = IriView::new_unchecked("urn:x:p");
const S: SubjectView<'static> = SubjectView::Iri(IriView::new_unchecked("urn:x:s"));

fn iri(text: &str) -> Iri<String> {
    Iri::parse_owned(text.to_owned()).unwrap()
}

fn blank(label: &str) -> BlankNodeView<'_> {
    BlankNodeView::try_new(IriView::new_unchecked("urn:own"), label).unwrap()
}

fn owned_blank(label: &str) -> BlankNodeId {
    BlankNodeId::try_new(iri("urn:own"), label.to_owned()).unwrap()
}

fn writer() -> Writer<Vec<u8>> {
    Writer::new_rdf12(Vec::new(), NonZeroUsize::new(4096).unwrap())
}

/// The objects of one subject, borrowed and owned.
fn objects<'a>(inner: &'a TripleView<'a>) -> Vec<(ObjectView<'a>, Term)> {
    let tag = || LanguageTag::try_new("en-GB".to_owned()).unwrap();
    let language = LanguageView::parse("en-GB").unwrap();
    let datatype = IriView::parse("urn:x:d").unwrap();
    vec![
        (ObjectView::Iri(P), Term::Iri(iri("urn:x:p"))),
        (
            ObjectView::BlankNode(blank("b")),
            Term::BlankNode(owned_blank("b")),
        ),
        (
            ObjectView::Literal(LiteralView::string("a <b> & \"c\"")),
            Term::Literal(Literal::string("a <b> & \"c\"")),
        ),
        (
            ObjectView::Literal(LiteralView::typed("1", datatype).unwrap()),
            Term::Literal(Literal::typed("1", iri("urn:x:d")).unwrap()),
        ),
        (
            ObjectView::Literal(LiteralView::language_tagged("x", language)),
            Term::Literal(Literal::language_tagged("x", tag())),
        ),
        (
            ObjectView::Literal(LiteralView::directional("x", language, BaseDirection::Rtl)),
            Term::Literal(Literal::directional("x", tag(), BaseDirection::Rtl)),
        ),
        (
            ObjectView::Triple(inner.into()),
            Term::triple(Triple::new(
                Subject::BlankNode(owned_blank("b")),
                iri("urn:x:p"),
                Term::Literal(Literal::string("inner")),
            )),
        ),
    ]
}

#[tokio::test]
async fn borrowed_statements_are_written_as_owned_ones() {
    let inner = TripleView::new(
        SubjectView::BlankNode(blank("b")),
        P,
        ObjectView::Literal(LiteralView::string("inner")),
    );
    for preserving in [false, true] {
        let (mut borrowed, mut owned, mut lent) = (writer(), writer(), writer());
        if preserving {
            borrowed = borrowed.preserving_blank_node_labels(iri("urn:own"));
            owned = owned.preserving_blank_node_labels(iri("urn:own"));
            lent = lent.preserving_blank_node_labels(iri("urn:own"));
        }
        for (view, term) in objects(&inner) {
            let subject = Subject::Iri(iri("urn:x:s"));
            let triple = Triple::new(subject, iri("urn:x:p"), term);
            borrowed.write(TripleView::new(S, P, view)).await.unwrap();
            owned.write(&triple).await.unwrap();
            lent.write(&triple.as_ref_text()).await.unwrap();
        }
        let owned = String::from_utf8(owned.finish().await.unwrap()).unwrap();
        assert!(owned.contains("parseType=\"Triple\""), "{owned}");
        let text = |bytes| String::from_utf8(bytes).unwrap();
        assert_eq!(text(borrowed.finish().await.unwrap()), owned);
        assert_eq!(text(lent.finish().await.unwrap()), owned);
    }
}

/// A structural triple of borrowed text, as a lending reader gives.
trait AsRefText {
    fn as_ref_text(&self) -> Triple<&str>;
}

impl AsRefText for Triple {
    fn as_ref_text(&self) -> Triple<&str> {
        let subject = match self.subject() {
            Subject::Iri(iri) => Subject::Iri(iri.borrow()),
            Subject::BlankNode(blank) => Subject::BlankNode(blank.as_ref()),
            Subject::Extension(never) => match *never {},
        };
        let object = match self.object() {
            Term::Iri(iri) => Term::Iri(iri.borrow()),
            Term::BlankNode(blank) => Term::BlankNode(blank.as_ref()),
            Term::Literal(literal) => Term::Literal(literal.as_ref()),
            Term::Triple(triple) => Term::triple(triple.as_ref_text()),
            Term::Extension(never) => match *never {},
        };
        Triple::new(subject, self.predicate().borrow(), object)
    }
}

#[tokio::test]
async fn anonymous_nodes_take_borrowed_terms() {
    let mut borrowed = writer();
    borrowed.begin_anonymous(S, P).await.unwrap();
    borrowed.begin_nested_anonymous(P).await.unwrap();
    borrowed
        .write_property(P, ObjectView::Literal(LiteralView::string("v")))
        .await
        .unwrap();
    borrowed.end_anonymous().await.unwrap();
    borrowed.end_anonymous().await.unwrap();

    let mut owned = writer();
    let (subject, predicate) = (Subject::Iri(iri("urn:x:s")), iri("urn:x:p"));
    owned.begin_anonymous(&subject, &predicate).await.unwrap();
    owned.begin_nested_anonymous(&predicate).await.unwrap();
    let value = Term::Literal(Literal::string("v"));
    owned.write_property(&predicate, &value).await.unwrap();
    owned.end_anonymous().await.unwrap();
    owned.end_anonymous().await.unwrap();
    assert_eq!(
        borrowed.finish().await.unwrap(),
        owned.finish().await.unwrap()
    );
}

#[tokio::test]
async fn text_that_was_not_validated_cannot_break_the_document() {
    let bad = IriView::new_unchecked("urn:x:\"><b>");
    let mut writer = writer();
    writer
        .write(TripleView::new(
            SubjectView::Iri(bad),
            P,
            ObjectView::Iri(bad),
        ))
        .await
        .unwrap();
    let error = writer
        .write(TripleView::new(S, bad, ObjectView::Iri(P)))
        .await
        .unwrap_err();
    assert!(
        matches!(error, WriteError::UnwritablePredicate { .. }),
        "{error}"
    );
    let text = String::from_utf8(writer.finish().await.unwrap()).unwrap();
    assert_eq!(text.matches("urn:x:&quot;&gt;&lt;b&gt;").count(), 2);
}

#[test]
fn views_refuse_what_the_model_refuses() {
    assert!(IriView::parse("rel").is_err());
    assert!(LanguageView::parse("not a tag").is_err());
    assert_eq!(
        BlankNodeView::try_new(P, "").unwrap_err(),
        ModelError::EmptyBlankNode
    );
    let tagged = IriView::new_unchecked("http://www.w3.org/1999/02/22-rdf-syntax-ns#langString");
    assert!(LiteralView::typed("x", tagged).is_err());
}
