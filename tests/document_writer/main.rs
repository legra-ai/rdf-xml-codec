//! Compares whole documents with what rdf-toolkit 2.0 wrote for the same input.
//!
//! `rdf-toolkit/` holds its output with the options `--use-dtd-subset
//! --inline-blank-nodes --infer-base-iri --omit-xmlns-namespace` for the files in
//! `input/`. It changes or drops something in the files in `refused/`.

use std::{num::NonZeroUsize, sync::Arc};

use iri_rfc3987::Iri;
use rdf_canonical_form::{DocumentOrder, OrderingLimits, OrderingStage};
use rdf_xml_codec::{
    Config, DocumentError, DocumentPrefixes, DocumentWriter, PropertyNamespaces, RdfXmlReader,
    XmlLiteralMode,
};
use sort_governor::{SorterConfig, SorterHandle, StaticPressure};

/// Read `text`, order its statements, and write them.
async fn rewrite(text: &str) -> Result<String, DocumentError> {
    let sorter = SorterHandle::spawn(
        SorterConfig::default(),
        32,
        Arc::new(StaticPressure::new(64 * 1024 * 1024, 0)),
        std::env::temp_dir(),
    );
    let limit = NonZeroUsize::new(64 * 1024).unwrap();
    let scope = Iri::parse_owned("urn:document".to_owned()).unwrap();
    let config = Config::without_base(scope, limit)
        .with_declared_prefixes(limit)
        .with_xml_literals(XmlLiteralMode::ExclusiveCanonical);
    let mut reader = RdfXmlReader::new(text.as_bytes(), config);
    let mut stage =
        OrderingStage::open(sorter, DocumentOrder::RdfToolkit, OrderingLimits::default())
            .await
            .unwrap();
    let mut properties = PropertyNamespaces::new(limit.get());
    while let Some(triple) = reader.next_triple().await.unwrap() {
        properties.observe(triple.predicate())?;
        stage.insert(triple).await.unwrap();
    }
    let prefixes = DocumentPrefixes::new(reader.declared_prefixes(), &properties)?;
    let mut graph = stage.finish().await.unwrap();
    let mut writer = DocumentWriter::new(&prefixes);
    writer.start(graph.ontology())?;
    let mut document = String::new();
    while let Some(subject) = graph.next_subject().await.unwrap() {
        writer.subject(&subject)?;
        document.push_str(&writer.take());
    }
    writer.end();
    document.push_str(&writer.take());
    Ok(document)
}

macro_rules! same_as_rdf_toolkit {
    ($($test:ident: $name:literal,)*) => {$(
        #[tokio::test]
        async fn $test() {
            let input = include_str!(concat!("input/", $name, ".rdf"));
            let expected = include_str!(concat!("rdf-toolkit/", $name, ".rdf"));
            assert_eq!(rewrite(input).await.unwrap(), expected);
            assert_eq!(rewrite(expected).await.unwrap(), expected);
        }
    )*};
}

same_as_rdf_toolkit! {
    base_and_ontologies: "base",
    two_prefixes_for_one_namespace: "dupns",
    escapes_and_white_space: "escapes",
    collections: "lists",
    order_of_properties_and_values: "order",
    restrictions_and_axioms: "restrictions",
    element_names: "types",
}

#[tokio::test]
async fn what_the_layout_cannot_say_is_refused() {
    for (input, expected) in [
        (
            include_str!("refused/defaultns.rdf"),
            "cannot write the property <http://e.x/o#hasX>: only the default namespace covers the \
             IRI, and it is not written",
        ),
        (
            include_str!("refused/unbound.rdf"),
            "cannot write the property <http://unbound.example/ns/p>: only the default namespace \
             covers the IRI, and it is not written",
        ),
        (
            include_str!("refused/names.rdf"),
            "cannot write the subject <http://e.x/foo-bar>: the abbreviation would stand for \
             <http://e.x/foo-foo-bar>",
        ),
        (
            include_str!("refused/shapes.rdf"),
            "cannot write the type rdf:Description of <http://e.x/A>",
        ),
    ] {
        assert_eq!(rewrite(input).await.unwrap_err().to_string(), expected);
    }
}

#[test]
fn namespaces_of_properties_have_a_limit() {
    let iri = |text: &str| Iri::parse_owned(text.to_owned()).unwrap();
    let mut properties = PropertyNamespaces::new(64);
    properties.observe(&iri("http://a.example/p")).unwrap();
    properties.observe(&iri("http://a.example/q")).unwrap();
    let error = properties.observe(&iri("http://b.example/a/longer/one/p"));
    assert_eq!(error, Err(DocumentError::Namespaces { limit: 64 }));
}
