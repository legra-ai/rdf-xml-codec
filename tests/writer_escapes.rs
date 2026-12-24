//! A character that needs care is found wherever it is in a text.

use std::num::NonZeroUsize;

use rdf_xml_codec::{
    IriView, LiteralView, ObjectView, SubjectView, TripleView, WriteError, Writer,
};

async fn write(object: ObjectView<'_>) -> Result<String, WriteError> {
    let iri = IriView::new_unchecked;
    let mut writer = Writer::new(Vec::new(), NonZeroUsize::new(4096).unwrap());
    let subject = SubjectView::Iri(iri("urn:s"));
    writer
        .write(TripleView::new(subject, iri("urn:x:p"), object))
        .await?;
    Ok(String::from_utf8(writer.finish().await?).unwrap())
}

/// `text` as element content and as an attribute value.
async fn both(text: &str) -> [Result<String, WriteError>; 2] {
    let datatype = IriView::new_unchecked("urn:x:d");
    let literal = LiteralView::typed(text, datatype).unwrap();
    [
        write(ObjectView::Literal(literal)).await,
        write(ObjectView::Iri(IriView::new_unchecked(text))).await,
    ]
}

#[tokio::test]
async fn at_every_place() {
    for before in 0..20 {
        for after in [0, 1, 7, 8, 9] {
            let (before, after) = ("a".repeat(before), "é".repeat(after));
            for (special, in_text, in_attribute) in [
                ("<", "&lt;", "&lt;"),
                (">", "&gt;", "&gt;"),
                ("&", "&amp;", "&amp;"),
                ("\r", "&#xD;", "&#xD;"),
                ("\"", "\"", "&quot;"),
                ("\n", "\n", "&#xA;"),
                ("\t", "\t", "&#x9;"),
                ("\u{fffd}", "\u{fffd}", "\u{fffd}"),
                ("&<", "&amp;&lt;", "&amp;&lt;"),
            ] {
                let [text, attribute] = both(&format!("{before}{special}{after}")).await;
                let expected = format!(">{before}{in_text}{after}</");
                let text = text.unwrap();
                assert!(text.contains(&expected), "{text}");
                let expected = format!("\"{before}{in_attribute}{after}\"");
                let attribute = attribute.unwrap();
                assert!(attribute.contains(&expected), "{attribute}");
            }
            for refused in ["\0", "\u{1f}", "\u{fffe}", "\u{ffff}"] {
                for result in both(&format!("{before}{refused}{after}")).await {
                    assert!(matches!(result, Err(WriteError::Unsupported(_))));
                }
            }
        }
    }
}
