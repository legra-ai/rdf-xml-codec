//! A reader in reused buffers reads exactly as a fresh one does.

mod common;

use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};

use common::read_until_error;
use iri_rfc3987::Iri;
use rdf_structural_model::{Subject, Term, Triple};
use rdf_xml_codec::{Config, MemoryBudget, RdfXmlReader, ReaderBuffers};

fn config(scope: &str, base: &str) -> Config {
    let iri = |value: &str| Iri::parse_owned(value.to_owned()).unwrap();
    Config::new(iri(scope), iri(base), NonZeroUsize::new(1 << 16).unwrap())
}

/// The triples of `document` and how reading it ended, in `buffers`.
async fn read_in(
    buffers: ReaderBuffers,
    document: &[u8],
    config: &Config,
) -> (Vec<Triple>, String, ReaderBuffers) {
    let mut reader = RdfXmlReader::with_buffers(document, config.clone(), buffers);
    let mut triples = Vec::new();
    let end = loop {
        match reader.next_triple().await {
            Ok(Some(triple)) => triples.push(triple),
            end => break format!("{end:?}"),
        }
    };
    (triples, end, reader.into_buffers())
}

/// Every IRI, blank node scope, and literal language of `triples`, in full.
fn names(triples: &[Triple]) -> Vec<String> {
    let mut names = Vec::new();
    for triple in triples {
        names.push(match triple.subject() {
            Subject::Iri(iri) => iri.as_str().to_owned(),
            Subject::BlankNode(blank) => blank.scope().as_str().to_owned(),
            Subject::Extension(never) => match *never {},
        });
        names.push(triple.predicate().as_str().to_owned());
        names.push(match triple.object() {
            Term::Iri(iri) => iri.as_str().to_owned(),
            Term::BlankNode(blank) => blank.scope().as_str().to_owned(),
            Term::Literal(literal) => literal.metadata().datatype().as_str().to_owned(),
            other => panic!("unexpected object {other:?}"),
        });
    }
    names
}

/// Reads `first` and then `second` in the same buffers; `second` must read
/// as it does in a fresh reader. Returns what both readers made of it.
async fn second_reads_as_fresh(first: &str, second: &str) -> (Vec<Triple>, String) {
    let earlier = config("urn:scope:first", "https://first.example/doc");
    let later = config("urn:scope:second", "https://second.example/doc");
    let (_, _, buffers) = read_in(ReaderBuffers::new(), first.as_bytes(), &earlier).await;
    let (triples, end, _) = read_in(buffers, second.as_bytes(), &later).await;
    let (fresh, fresh_end, _) = read_in(ReaderBuffers::new(), second.as_bytes(), &later).await;
    assert_eq!((&triples, &end), (&fresh, &fresh_end));
    (triples, end)
}

/// A document whose root declares `rdf`, with more root attributes.
fn document(prolog: &str, root: &str, body: &str) -> String {
    format!(
        "{prolog}<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" {root}>{body}</rdf:RDF>"
    )
}

#[tokio::test]
async fn prefixes_bound_elsewhere_expand_anew() {
    let body = r#"<e:T rdf:about="urn:s" e:a="v"><e:p>v</e:p></e:T>"#;
    let first = document("", r#"xmlns:e="urn:one:""#, body);
    let second = document("", r#"xmlns:e="urn:two:""#, body);
    let (triples, _) = second_reads_as_fresh(&first, &second).await;
    assert_eq!(triples.len(), 3);
    let found = names(&triples);
    assert!(found.contains(&"urn:two:p".to_owned()), "{found:?}");
    assert!(!found.iter().any(|name| name.starts_with("urn:one:")));
    // The boundary between namespace and local name may move.
    let longer = document("", r#"xmlns:e="urn:one:x""#, body);
    second_reads_as_fresh(&first, &longer).await;
    // A relative namespace depends on the base and is never remembered.
    let relative = document("", r#"xmlns:e="ns#""#, body);
    let (triples, _) = second_reads_as_fresh(&relative, &relative).await;
    let found = names(&triples);
    assert!(
        found.contains(&"https://second.example/ns#p".to_owned()),
        "{found:?}"
    );
    assert!(!found.iter().any(|name| name.contains("first.example")));
}

#[tokio::test]
async fn prefixes_the_second_document_does_not_declare_are_undeclared() {
    let body = r#"<e:T rdf:about="urn:s"><e:p>v</e:p></e:T>"#;
    let first = document("", r#"xmlns:e="urn:one:""#, body);
    let (_, end) = second_reads_as_fresh(&first, &document("", "", body)).await;
    assert!(end.contains("undeclared namespace prefix"), "{end}");
    // Not even on a document element without any declaration.
    let (_, end) = second_reads_as_fresh(&first, body).await;
    assert!(end.contains("undeclared namespace prefix"), "{end}");
}

#[tokio::test]
async fn base_language_and_blank_node_scope_do_not_leak() {
    let body =
        r#"<rdf:Description rdf:about="s"><e:p>v</e:p><e:q rdf:nodeID="b"/></rdf:Description>"#;
    let anonymous = format!("{body}<rdf:Description><e:p>v</e:p></rdf:Description>");
    let first = document(
        "",
        r#"xmlns:e="urn:e:" xml:base="https://inner.example/" xml:lang="nl""#,
        &anonymous,
    );
    let second = document("", r#"xmlns:e="urn:e:""#, &anonymous);
    let (triples, _) = second_reads_as_fresh(&first, &second).await;
    let string = "http://www.w3.org/2001/XMLSchema#string";
    assert_eq!(
        names(&triples),
        [
            ["https://second.example/s", "urn:e:p", string],
            ["https://second.example/s", "urn:e:q", "urn:scope:second"],
            ["urn:scope:second", "urn:e:p", string],
        ]
        .concat()
    );
}

#[tokio::test]
async fn ids_and_entities_do_not_leak() {
    // The same absolute ID in both documents is no duplicate.
    let ids = document(
        "",
        r#"xmlns:e="urn:e:" xml:base="https://same.example/""#,
        r#"<e:T rdf:ID="id"/>"#,
    );
    let (triples, end) = second_reads_as_fresh(&ids, &ids).await;
    assert_eq!((triples.len(), end.as_str()), (1, "Ok(None)"));

    let body = r#"<e:T rdf:about="urn:s"><e:p>&x;</e:p></e:T>"#;
    let doctype = r#"<!DOCTYPE rdf:RDF [<!ENTITY x "expanded">]>"#;
    let first = document(doctype, r#"xmlns:e="urn:e:""#, body);
    let second = document("", r#"xmlns:e="urn:e:""#, body);
    let (_, end) = second_reads_as_fresh(&first, &second).await;
    assert!(end.contains("undeclared XML entity"), "{end}");
}

#[tokio::test]
async fn a_document_that_stopped_anywhere_leaves_nothing_behind() {
    let first = document(
        r#"<!DOCTYPE rdf:RDF [<!ENTITY x "expanded">]>"#,
        r#"xmlns:e="urn:one:" xml:lang="nl" xml:base="https://inner.example/""#,
        concat!(
            r#"<e:T rdf:ID="id" e:a="1" e:b="2"><e:p rdf:ID="r">text &x;</e:p>"#,
            r#"<e:c rdf:parseType="Collection"><e:T/><e:T/></e:c>"#,
            r#"<e:l rdf:parseType="Literal"><b xmlns="urn:x">lit</b></e:l>"#,
            r#"<e:n><e:T><e:p rdf:datatype="urn:d">v</e:p></e:T></e:n></e:T>"#,
        ),
    );
    let second = document(
        "",
        r#"xmlns:e="urn:two:""#,
        r#"<e:T rdf:ID="id"><e:p>v</e:p><e:n><e:T/></e:n></e:T>"#,
    );
    let later = config("urn:scope:second", "https://second.example/doc");
    let (expected, end) = read_until_error(second.as_bytes(), &later).await;
    end.unwrap();
    for length in 0..first.len() {
        // Cut off inside every construct, and abandoned after one triple.
        let cut = &first.as_bytes()[..length];
        let earlier = config("urn:scope:first", "https://first.example/doc");
        let (_, _, failed) = read_in(ReaderBuffers::new(), cut, &earlier).await;
        let mut reader = RdfXmlReader::new(cut, earlier);
        let _ = reader.next_triple().await;
        for buffers in [failed, reader.into_buffers()] {
            let (triples, end, _) = read_in(buffers, second.as_bytes(), &later).await;
            assert_eq!(triples, expected, "after {length} bytes");
            assert_eq!(end, "Ok(None)", "after {length} bytes");
        }
    }
}

#[tokio::test]
async fn buffers_move_between_budgets() {
    let budget = |bytes| MemoryBudget::try_new(bytes).unwrap();
    let text = "x".repeat(20_000);
    let document = document(
        "",
        r#"xmlns:e="urn:e:""#,
        &format!(r#"<e:T rdf:about="urn:s"><e:p>{text}</e:p><e:q>v</e:q></e:T>"#),
    );
    let base = config("urn:scope", "urn:base");
    let (expected, _) = read_until_error(document.as_bytes(), &base).await;
    let mut buffers = ReaderBuffers::new();
    for (bytes, hint) in [(1 << 20, u64::MAX), (512, 0), (4096, 7), (1 << 16, 20_000)] {
        let config = base
            .clone()
            .with_memory_budget(budget(bytes))
            .with_length_hint(hint);
        let (triples, end, emptied) = read_in(buffers, document.as_bytes(), &config).await;
        assert_eq!((&triples, end.as_str()), (&expected, "Ok(None)"), "{bytes}");
        buffers = emptied;
    }
}

/// The RDF/XML files below `directory`, in name order.
fn fixtures(directory: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(fixtures(&path));
        } else if path.extension().is_some_and(|extension| extension == "rdf") {
            files.push(path);
        }
    }
    files.sort();
    files
}

#[tokio::test]
async fn one_set_of_buffers_reads_the_w3c_suite_as_fresh_readers_do() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/w3c");
    let mut buffers = ReaderBuffers::new();
    let mut read = 0;
    for path in fixtures(&root) {
        let document = std::fs::read(&path).unwrap();
        let config = config("urn:scope", "https://w3c.example/doc");
        let (triples, end, emptied) = read_in(buffers, &document, &config).await;
        let (fresh, fresh_end, _) = read_in(ReaderBuffers::new(), &document, &config).await;
        assert_eq!((triples, end), (fresh, fresh_end), "{}", path.display());
        buffers = emptied;
        read += 1;
    }
    assert!(read > 150, "only {read} fixtures found");
}
