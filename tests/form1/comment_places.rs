//! Comments stay with what they belong to.

use rdf_xml_codec::Form1Error;

use super::support::Document;

const NAMESPACES: &str = "xmlns:ex=\"http://example.org/\"\n    \
                          xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"";

/// A root with `source` in it becomes one with `expected`, which stays as it
/// is.
async fn check(source: &str, expected: &str) {
    let source = format!("<rdf:RDF {NAMESPACES}>{source}</rdf:RDF>");
    let expected = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<rdf:RDF\n    {NAMESPACES}>\n{expected}\n</rdf:RDF>\n"
    );
    check_document(&source, &expected).await;
}

async fn check_document(source: &str, expected: &str) {
    let text = Document::read(source).await.unwrap().form_1().await;
    let text = text.unwrap();
    assert_eq!(text, expected, "from\n{source}\n---\n{text}");
    let again = Document::read(&text).await.unwrap().form_1().await;
    assert_eq!(again.unwrap(), text, "a second run changes it");
}

#[tokio::test]
async fn above_a_subject_and_a_statement() {
    check(
        r#"
  <!-- about b -->
  <ex:T rdf:about="urn:b"/>

  <!--=== Heading ===-->

  <!-- about a,
       line 2
  -->
  <ex:T rdf:about="urn:a">
    <!-- on z --><!-- too -->
    <ex:z>1</ex:z>
    <!-- why y -->
    <ex:p rdf:resource="urn:y"/>
    <ex:p rdf:resource="urn:x"/>
  </ex:T>
"#,
        r#"
    <!--=== Heading ===-->

    <!-- about a,
         line 2
    -->
    <ex:T rdf:about="urn:a">
        <ex:p rdf:resource="urn:x"/>
        <!-- why y -->
        <ex:p rdf:resource="urn:y"/>
        <!-- on z -->
        <!-- too -->
        <ex:z>1</ex:z>
    </ex:T>

    <!-- about b -->
    <ex:T rdf:about="urn:b"/>
"#,
    )
    .await;
}

#[tokio::test]
async fn at_the_end_of_a_line() {
    check(
        r#"
  <ex:T rdf:about="urn:a"> <!-- a -->
    <ex:p>1</ex:p> <!-- one -->
    <ex:q> <!-- node -->
      <ex:U> <!-- inside -->
        <ex:p>2</ex:p>
      </ex:U> <!-- end of node -->
    </ex:q> <!-- end of q -->
    <ex:r>te<!-- in text -->xt</ex:r>
  </ex:T> <!-- end of a -->
  <ex:T rdf:about="urn:b"/> <!-- b -->
"#,
        r#"
    <!-- a -->
    <ex:T rdf:about="urn:a">
        <ex:p>1</ex:p> <!-- one -->
        <!-- node -->
        <!-- inside -->
        <ex:q>
            <ex:U>
                <ex:p>2</ex:p>
                <!-- end of node -->
            </ex:U>
        </ex:q> <!-- end of q -->
        <!-- in text -->
        <ex:r>text</ex:r>
        <!-- end of a -->
    </ex:T>

    <!-- b -->
    <ex:T rdf:about="urn:b"/>
"#,
    )
    .await;
}

#[tokio::test]
async fn at_the_end_of_an_element_and_of_the_document() {
    check(
        r#"
  <ex:T rdf:about="urn:a">
    <ex:p>1</ex:p>
    <!-- nothing after me -->
  </ex:T>
  <ex:T rdf:about="urn:b">
    <!-- nothing at all -->
  </ex:T>
  <!-- the end -->

  <!-- really -->
"#,
        r#"
    <ex:T rdf:about="urn:a">
        <ex:p>1</ex:p>
        <!-- nothing after me -->
    </ex:T>

    <ex:T rdf:about="urn:b">
        <!-- nothing at all -->
    </ex:T>

    <!-- the end -->

    <!-- really -->
"#,
    )
    .await;
}

/// The element name says the type, so the comment goes above the element.
#[tokio::test]
async fn above_a_type() {
    check(
        r#"
  <rdf:Description rdf:about="urn:a">
    <!-- the kind -->
    <rdf:type rdf:resource="http://example.org/T"/>
    <!-- another -->
    <rdf:type rdf:resource="http://example.org/U"/>
  </rdf:Description>
"#,
        r#"
    <!-- the kind -->
    <ex:T rdf:about="urn:a">
        <!-- another -->
        <rdf:type rdf:resource="http://example.org/U"/>
    </ex:T>
"#,
    )
    .await;
}

#[tokio::test]
async fn in_lists() {
    check(
        r#"
  <rdf:Description rdf:about="urn:a">
    <!-- list -->
    <ex:p rdf:parseType="Collection">
      <!-- one -->
      <rdf:Description rdf:about="urn:1"/>
      <rdf:Description rdf:about="urn:2"/> <!-- two -->
      <!-- a node -->
      <ex:T><ex:q>3</ex:q></ex:T>
      <!-- close -->
    </ex:p>
    <ex:q rdf:parseType="Resource">
      <!-- literal one -->
      <rdf:first>1</rdf:first>
      <!-- the rest -->
      <rdf:rest rdf:parseType="Resource">
        <rdf:first>2</rdf:first> <!-- literal two -->
        <!-- nil -->
        <rdf:rest rdf:resource="http://www.w3.org/1999/02/22-rdf-syntax-ns#nil"/>
      </rdf:rest>
    </ex:q>
    <ex:r rdf:parseType="Collection"><!-- empty --></ex:r>
  </rdf:Description>
"#,
        r#"
    <rdf:Description rdf:about="urn:a">
        <!-- list -->
        <ex:p rdf:parseType="Collection">
            <!-- one -->
            <rdf:Description rdf:about="urn:1"/>
            <rdf:Description rdf:about="urn:2"/> <!-- two -->
            <!-- a node -->
            <ex:T>
                <ex:q>3</ex:q>
            </ex:T>
            <!-- close -->
        </ex:p>
        <ex:q rdf:parseType="Resource">
            <!-- literal one -->
            <rdf:first>1</rdf:first>
            <rdf:rest rdf:parseType="Resource">
            <!-- the rest -->
            <rdf:first>2</rdf:first> <!-- literal two -->
            <!-- nil -->
            <rdf:rest rdf:resource="http://www.w3.org/1999/02/22-rdf-syntax-ns#nil"/>
            </rdf:rest>
        </ex:q>
        <!-- empty -->
        <ex:r rdf:resource="http://www.w3.org/1999/02/22-rdf-syntax-ns#nil"/>
    </rdf:Description>
"#,
    )
    .await;
}

/// A licence above the root, and code that is commented out.
#[tokio::test]
async fn at_the_top() {
    let source = format!(
        "<?xml version=\"1.0\"?>\n<!-- Licence: MIT -->\n\n<!-- Shop\r\n     data -->\n<rdf:RDF {NAMESPACES}>\n\
         \t<!--\n\t<ex:Old rdf:about=\"urn:o\">\n\t\t<ex:p/>\n\t</ex:Old>\n\n\t-->\n\t\
         <ex:T rdf:about=\"urn:a\"/>\n</rdf:RDF>\n<!-- after -->"
    );
    let expected = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!-- Licence: MIT -->\n\n<!-- Shop\n     data -->\n\
         <rdf:RDF\n    {NAMESPACES}>\n\n    <!--\n    <ex:Old rdf:about=\"urn:o\">\n    \t<ex:p/>\n    \
         </ex:Old>\n\n    -->\n    <ex:T rdf:about=\"urn:a\"/>\n\n    <!-- after -->\n\n</rdf:RDF>\n"
    );
    check_document(&source, &expected).await;
}

/// Without a root, only an empty line tells what is about the document.
#[tokio::test]
async fn above_a_document_element_that_is_a_node() {
    check_document(
        "<!-- the document -->\n\n<!-- a -->\n<ex:T xmlns:ex=\"http://example.org/\" \
         xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" rdf:about=\"urn:a\"/>",
        &format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!-- the document -->\n\n<rdf:RDF\n    \
             {NAMESPACES}>\n\n    <!-- a -->\n    <ex:T rdf:about=\"urn:a\"/>\n\n</rdf:RDF>\n"
        ),
    )
    .await;
}

#[tokio::test]
async fn only_comments() {
    check_document(
        "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><!-- one --></rdf:RDF>",
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<rdf:RDF\n    \
         xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n\n    <!-- one -->\n\n</rdf:RDF>\n",
    )
    .await;
}

/// A document in Turtle can have comments that XML cannot.
#[tokio::test]
async fn what_xml_cannot_hold_is_an_error() {
    use rdf_canonical_form::{Comment, DocumentPlace};
    use rdf_structural_model::DocumentPosition;
    let source = format!("<rdf:RDF {NAMESPACES}><ex:T rdf:about=\"urn:a\"/></rdf:RDF>");
    for text in ["a -- b", "a-", "\u{0}", "\u{FFFF}", "\r"] {
        assert!(!rdf_xml_codec::Form1Writer::accepts_comment(text));
        for place in [DocumentPlace::Start, DocumentPlace::End] {
            let mut document = Document::read(&source).await.unwrap();
            let comment = Comment::new(text.to_owned(), DocumentPosition::START, false);
            document.notes.push((place, comment));
            let error = document.form_1().await.unwrap_err();
            assert!(matches!(error, Form1Error::Comment { text: found } if found == text));
        }
    }
}
