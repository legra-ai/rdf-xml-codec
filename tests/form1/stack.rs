//! The input does not decide how much stack the writers need.

use std::num::NonZeroUsize;

use iri_namespace::{PrefixBinding, PrefixMap, RedeclarationPolicy};
use rdf_canonical_form::{DocumentOrder, OrderingLimits, OrderingStage, SubjectTree};
use rdf_xml_codec::{DocumentPrefixes, DocumentWriter, Form1Writer, PropertyNamespaces};

use super::support::Document;

/// A list with a node in it is two levels.
const DEPTH: usize = 500;

/// Documents that nest as deep as the ordering allows.
fn sources() -> [String; 3] {
    let repeat = |open: &str, close: &str, inner: &str| {
        format!(
            "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" \
             xmlns:ex=\"http://example.org/\"><rdf:Description rdf:about=\"urn:a\">\
             {}{inner}{}</rdf:Description></rdf:RDF>",
            open.repeat(DEPTH),
            close.repeat(DEPTH)
        )
    };
    let leaf = "<ex:p rdf:resource=\"urn:o\"/>";
    [
        repeat(
            "<ex:p><rdf:Description>",
            "<ex:q>1</ex:q></rdf:Description></ex:p>",
            leaf,
        ),
        repeat(
            "<ex:p rdf:parseType=\"Collection\"><rdf:Description>",
            "</rdf:Description></ex:p>",
            leaf,
        ),
        repeat(
            "<ex:p rdf:parseType=\"Resource\">",
            "<ex:a>1</ex:a><ex:z>2</ex:z></ex:p>",
            leaf,
        ),
    ]
}

/// Do `work` with a small part of the smallest main thread's stack, the 1 MiB
/// of Windows.
fn on_a_small_stack<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    let thread = std::thread::Builder::new().stack_size(128 * 1024);
    thread.spawn(work).unwrap().join().unwrap()
}

async fn trees(document: &Document, order: DocumentOrder) -> Vec<SubjectTree> {
    let depth = NonZeroUsize::new(OrderingLimits::MAX_DEPTH).unwrap();
    let limits = OrderingLimits::default().with_depth(depth);
    let mut stage = OrderingStage::open(Document::sorter(), order, limits)
        .await
        .unwrap();
    for triple in &document.triples {
        stage.insert(triple.clone()).await.unwrap();
    }
    let mut graph = stage.finish().await.unwrap();
    let mut trees = Vec::new();
    while let Some(tree) = graph.next_subject().await.unwrap() {
        trees.push(tree);
    }
    trees
}

#[tokio::test]
async fn form_1_is_written_on_a_small_stack() {
    for source in sources() {
        let document = Document::read(&source).await.unwrap();
        let trees = trees(&document, DocumentOrder::Form1).await;
        let bindings: Vec<PrefixBinding> = document.prefixes.clone();
        let written = on_a_small_stack(move || {
            let mut prefixes = PrefixMap::new(RedeclarationPolicy::Reject);
            for binding in bindings {
                prefixes.declare_binding(binding).unwrap();
            }
            let mut writer = Form1Writer::new(&prefixes).unwrap();
            for tree in &trees {
                writer.subject(tree).unwrap();
            }
            writer.end();
            let body = writer.take();
            writer.header().unwrap() + &body
        });
        let read = Document::read(&written).await.unwrap();
        assert_eq!(read.triples.len(), document.triples.len());
    }
}

#[tokio::test]
async fn the_layout_of_rdf_toolkit_is_written_on_a_small_stack() {
    for source in sources() {
        let document = Document::read(&source).await.unwrap();
        let trees = trees(&document, DocumentOrder::RdfToolkit).await;
        let mut properties = PropertyNamespaces::new(1024);
        for triple in &document.triples {
            properties.observe(triple.predicate()).unwrap();
        }
        let declared = document.prefixes.iter();
        let declared = declared.map(|it| (it.label(), it.namespace()));
        let prefixes = DocumentPrefixes::new(declared, &properties).unwrap();
        let written = on_a_small_stack(move || {
            let mut writer = DocumentWriter::new(&prefixes);
            writer.start(None).unwrap();
            for tree in &trees {
                writer.subject(tree).unwrap();
            }
            writer.end();
            writer.take()
        });
        let read = Document::read(&written).await.unwrap();
        assert_eq!(read.triples.len(), document.triples.len());
    }
}
