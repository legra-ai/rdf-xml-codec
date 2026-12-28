//! Compare results from the public RDF/XML reader to pinned W3C manifests.

use std::collections::{BTreeMap, HashSet};
use std::num::NonZeroUsize;
use std::path::{Component, Path, PathBuf};

use iri_rfc3987::Iri;
use oxrdf::{
    BaseDirection, BlankNode, Graph, Literal, NamedNode, NamedNodeRef, NamedOrBlankNode,
    NamedOrBlankNodeRef, Term, TermRef, Triple, dataset::CanonicalizationAlgorithm, vocab::rdf,
};
use rdf_structural_model as model;
use rdf_xml_codec::{Config, Error, RdfXmlReader, Syntax, XmlLiteralMode};

const W3C: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/w3c");
const MF: &str = "http://www.w3.org/2001/sw/DataAccess/tests/test-manifest#";
const RDFT: &str = "http://www.w3.org/ns/rdftest#";

fn manifest_property(name: &str) -> NamedNode {
    NamedNode::new(format!("{MF}{name}")).unwrap()
}

fn unique<'a>(
    graph: &'a Graph,
    subject: NamedOrBlankNodeRef<'_>,
    predicate: NamedNodeRef<'_>,
) -> TermRef<'a> {
    let mut values = graph.objects_for_subject_predicate(subject, predicate);
    let first = values
        .next()
        .unwrap_or_else(|| panic!("missing {subject} {predicate}"));
    assert!(values.next().is_none(), "duplicate {subject} {predicate}");
    first
}

fn subject(term: TermRef<'_>) -> NamedOrBlankNodeRef<'_> {
    match term {
        TermRef::NamedNode(iri) => iri.into(),
        TermRef::BlankNode(blank) => blank.into(),
        _ => panic!("manifest reference must be a resource"),
    }
}

fn named(term: TermRef<'_>) -> &str {
    match term {
        TermRef::NamedNode(iri) => iri.as_str(),
        _ => panic!("expected manifest IRI"),
    }
}

fn load(directory: &Path, base: &str, iri: &str) -> Vec<u8> {
    let path = Path::new(
        iri.strip_prefix(base)
            .expect("fixture outside manifest base"),
    );
    assert!(path.components().all(|c| matches!(c, Component::Normal(_))));
    let file = directory.join(path);
    std::fs::read(&file).unwrap_or_else(|error| panic!("read {}: {error}", file.display()))
}

fn model_iri(iri: &str) -> Iri<String> {
    Iri::parse_owned(iri.to_owned()).unwrap()
}

// Production input is streamed. These small fixture graphs are collected only
// to compare RDF sets up to a consistent renaming of blank nodes.
async fn actual(xml: &[u8], base: &str) -> Result<Graph, Error> {
    actual_with_options(xml, base, Syntax::Rdf12, XmlLiteralMode::PreserveNamespaces).await
}

async fn actual_with_options(
    xml: &[u8],
    base: &str,
    syntax: Syntax,
    literals: XmlLiteralMode,
) -> Result<Graph, Error> {
    let cfg = Config::new(
        model_iri("urn:w3c:scope"),
        model_iri(base),
        NonZeroUsize::new(8 * 1024 * 1024).unwrap(),
    )
    .with_syntax(syntax)
    .with_xml_literals(literals);
    let mut graph = Graph::new();
    let mut reader = RdfXmlReader::new(xml, cfg);
    while let Some(triple) = reader.next_triple().await? {
        graph.insert(&convert(triple));
    }
    Ok(graph)
}

fn convert(triple: model::Triple) -> Triple {
    let node = match triple.subject() {
        model::Subject::Iri(iri) => {
            NamedOrBlankNode::NamedNode(NamedNode::new(iri.as_str()).unwrap())
        }
        model::Subject::BlankNode(id) => {
            NamedOrBlankNode::BlankNode(BlankNode::new(id.label()).unwrap())
        }
        model::Subject::Extension(never) => match *never {},
    };
    let predicate = NamedNode::new(triple.predicate().as_str()).unwrap();
    let object = match triple.object() {
        model::Term::Iri(iri) => Term::NamedNode(NamedNode::new(iri.as_str()).unwrap()),
        model::Term::BlankNode(id) => Term::BlankNode(BlankNode::new(id.label()).unwrap()),
        model::Term::Literal(literal) => Term::Literal(match literal.metadata().facets() {
            model::LiteralFacets::None => Literal::new_typed_literal(
                literal.lexical(),
                NamedNode::new(literal.metadata().datatype().as_str()).unwrap(),
            ),
            model::LiteralFacets::Language(language) => {
                Literal::new_language_tagged_literal(literal.lexical(), language.as_str()).unwrap()
            }
            model::LiteralFacets::Directional {
                language,
                direction,
            } => {
                let direction = match direction {
                    model::BaseDirection::Ltr => BaseDirection::Ltr,
                    model::BaseDirection::Rtl => BaseDirection::Rtl,
                };
                Literal::new_directional_language_tagged_literal(
                    literal.lexical(),
                    language.as_str(),
                    direction,
                )
                .unwrap()
            }
        }),
        model::Term::Triple(term) => Term::Triple(Box::new(convert((**term).clone()))),
        model::Term::Extension(never) => match *never {},
    };
    Triple::new(node, predicate, object)
}

struct Case<'a> {
    name: &'a str,
    action: &'a str,
    expected: Option<&'a str>,
}

fn cases(graph: &Graph) -> (&str, Vec<Case<'_>>) {
    let manifests = graph
        .subjects_for_predicate_object(
            rdf::TYPE,
            NamedNode::new(format!("{MF}Manifest")).unwrap().as_ref(),
        )
        .collect::<Vec<_>>();
    let [manifest] = manifests.as_slice() else {
        panic!("expected one manifest")
    };
    let base = named(unique(
        graph,
        *manifest,
        manifest_property("assumedTestBase").as_ref(),
    ));
    let mut cell = unique(graph, *manifest, manifest_property("entries").as_ref());
    let mut seen = HashSet::new();
    let mut cases = Vec::new();
    while cell != TermRef::NamedNode(rdf::NIL) {
        let list = subject(cell);
        assert!(seen.insert(list), "list cycle in manifest");
        let entry = subject(unique(graph, list, rdf::FIRST));
        let type_name = named(unique(graph, entry, rdf::TYPE));
        let TermRef::Literal(name) = unique(graph, entry, manifest_property("name").as_ref())
        else {
            panic!("invalid fixture name");
        };
        let action = named(unique(graph, entry, manifest_property("action").as_ref()));
        let expected = match type_name.strip_prefix(RDFT) {
            Some("TestXMLEval") => Some(named(unique(
                graph,
                entry,
                manifest_property("result").as_ref(),
            ))),
            Some("TestXMLNegativeSyntax") => None,
            _ => panic!("unrecognized test class {type_name}"),
        };
        cases.push(Case {
            name: name.value(),
            action,
            expected,
        });
        cell = unique(graph, list, rdf::REST);
    }
    (base, cases)
}

fn load_manifest(revision: &str, directory: &Path) -> Graph {
    let manifest_base = match revision {
        "rdf11" => "https://w3c.github.io/rdf-tests/rdf/rdf11/rdf-xml/manifest.ttl",
        "rdf12" => "https://w3c.github.io/rdf-tests/rdf/rdf12/rdf-xml/eval/manifest.ttl",
        _ => unreachable!(),
    };
    oxttl::TurtleParser::new()
        .with_base_iri(manifest_base)
        .unwrap()
        .for_slice(&std::fs::read(directory.join("manifest.ttl")).unwrap())
        .collect::<Result<Graph, _>>()
        .unwrap()
}
struct FixtureSuite {
    directory: PathBuf,
    overlay: PathBuf,
    overlay_manifest: bool,
    overlay_results: &'static [&'static str],
}

impl FixtureSuite {
    fn new(revision: &str, current: bool) -> Self {
        Self {
            directory: Path::new(W3C).join(revision),
            overlay: Path::new(W3C).join("5a757a5").join(revision),
            overlay_manifest: current && revision == "rdf12",
            overlay_results: match (current, revision) {
                (true, "rdf11") => &["xml-canon/test001.nt", "xml-canon/test002.nt"],
                (true, "rdf12") => &["rdf12-xml-an-13.nt", "rdf12-xml-an-14.nt"],
                _ => &[],
            },
        }
    }

    fn manifest(&self, revision: &str) -> Graph {
        load_manifest(
            revision,
            if self.overlay_manifest {
                &self.overlay
            } else {
                &self.directory
            },
        )
    }

    fn expected(&self, base: &str, iri: &str) -> Vec<u8> {
        let directory = if self
            .overlay_results
            .contains(&iri.strip_prefix(base).unwrap())
        {
            &self.overlay
        } else {
            &self.directory
        };
        load(directory, base, iri)
    }
}

async fn qualify(
    revision: &str,
    expected_count: usize,
    current: bool,
) -> BTreeMap<String, &'static str> {
    let suite = FixtureSuite::new(revision, current);
    let manifest = suite.manifest(revision);
    // The present expectations are those of a reader without settings.
    let literals = if current {
        XmlLiteralMode::default()
    } else {
        XmlLiteralMode::PreserveNamespaces
    };
    let (base, cases) = cases(&manifest);
    assert_eq!(cases.len(), expected_count);
    let mut results = BTreeMap::new();
    for case in cases {
        let xml = load(&suite.directory, base, case.action);
        let reference = case.expected.map(|iri| {
            oxttl::NTriplesParser::new()
                .for_slice(&suite.expected(base, iri))
                .collect::<Result<Graph, _>>()
                .unwrap_or_else(|e| panic!("reference {} is invalid: {e}", case.name))
        });
        let syntax = if revision == "rdf11" {
            Syntax::Rdf11
        } else {
            Syntax::Rdf12
        };
        let result = match (
            actual_with_options(&xml, case.action, syntax, literals).await,
            reference,
        ) {
            (Ok(mut actual), Some(mut expected)) => {
                actual.canonicalize(CanonicalizationAlgorithm::Unstable);
                expected.canonicalize(CanonicalizationAlgorithm::Unstable);
                if actual == expected {
                    "match"
                } else {
                    "mismatch"
                }
            }
            (Ok(_), None) => "unexpected-accept",
            (Err(Error::Unsupported(_)), _) => "unsupported",
            (Err(Error::Syntax(_) | Error::Xml(_)), Some(_)) => "unexpected-reject",
            (Err(Error::Syntax(_) | Error::Xml(_)), None) => "expected-reject",
            (Err(error), _) => panic!(
                "unexpected infrastructure or resource failure for {}: {error:?}",
                case.name
            ),
        };
        assert!(
            results.insert(case.name.to_owned(), result).is_none(),
            "duplicate case name"
        );
    }
    results
}

#[tokio::test]
async fn qualifies_pinned_manifests() {
    let mut changes = Vec::new();
    for (revision, count) in [("rdf11", 166), ("rdf12", 31)] {
        let results = qualify(revision, count, false).await;
        let observed: String = results
            .iter()
            .map(|(name, status)| format!("{name}\t{status}\n"))
            .collect();
        let baseline = std::fs::read_to_string(Path::new(W3C).join(format!("{revision}.tsv")))
            .expect("missing checked-in qualification snapshot");
        if observed != baseline {
            println!("BEGIN {revision}\n{observed}END {revision}");
            changes.push(revision);
        }
    }
    assert!(changes.is_empty(), "fixture outcomes changed: {changes:?}");
}

#[tokio::test]
async fn qualifies_current_manifests_by_default() {
    let mut unexpected = Vec::new();
    for (revision, count) in [("rdf11", 166), ("rdf12", 31)] {
        for (name, result) in qualify(revision, count, true).await {
            if !matches!(result, "match" | "expected-reject") {
                unexpected.push((revision, name, result));
            }
        }
    }
    assert_eq!(unexpected, [], "unexpected current outcomes");
}

#[tokio::test]
async fn expands_the_official_container_member_case() {
    let xml = include_bytes!("w3c/rdf11/rdfms-rdf-names-use/test-031.rdf");
    let id = "https://w3c.github.io/rdf-tests/rdf/rdf11/rdf-xml/rdfms-rdf-names-use/test-031.rdf";
    let expected = oxttl::NTriplesParser::new()
        .for_slice(include_bytes!("w3c/rdf11/rdfms-rdf-names-use/test-031.nt"))
        .collect::<Result<Graph, _>>()
        .unwrap();
    assert_eq!(actual(xml, id).await.unwrap(), expected);
}

#[tokio::test]
async fn accepts_the_official_standalone_node_document() {
    let xml = include_bytes!("w3c/rdf11/rdf-element-not-mandatory/test001.rdf");
    let id =
        "https://w3c.github.io/rdf-tests/rdf/rdf11/rdf-xml/rdf-element-not-mandatory/test001.rdf";
    let mut expected = oxttl::NTriplesParser::new()
        .for_slice(include_bytes!(
            "w3c/rdf11/rdf-element-not-mandatory/test001.nt"
        ))
        .collect::<Result<Graph, _>>()
        .unwrap();
    expected.canonicalize(CanonicalizationAlgorithm::Unstable);
    let mut result = actual(xml, id).await.unwrap();
    result.canonicalize(CanonicalizationAlgorithm::Unstable);
    assert_eq!(result, expected);
}

#[tokio::test]
async fn projects_reserved_xml_attributes_out_of_rdf_events() {
    let xml = include_bytes!("w3c/rdf11/unrecognised-xml-attributes/test002.rdf");
    let id =
        "https://w3c.github.io/rdf-tests/rdf/rdf11/rdf-xml/unrecognised-xml-attributes/test002.rdf";
    let expected = oxttl::NTriplesParser::new()
        .for_slice(include_bytes!(
            "w3c/rdf11/unrecognised-xml-attributes/test002.nt"
        ))
        .collect::<Result<Graph, _>>()
        .unwrap();
    assert_eq!(actual(xml, id).await.unwrap(), expected);
}

#[tokio::test]
async fn accepts_the_official_anonymous_container_case() {
    let xml = include_bytes!("w3c/rdf11/rdf-containers-syntax-vs-schema/test001.rdf");
    let id = "https://w3c.github.io/rdf-tests/rdf/rdf11/rdf-xml/rdf-containers-syntax-vs-schema/test001.rdf";
    let mut expected = oxttl::NTriplesParser::new()
        .for_slice(include_bytes!(
            "w3c/rdf11/rdf-containers-syntax-vs-schema/test001.nt"
        ))
        .collect::<Result<Graph, _>>()
        .unwrap();
    let mut graph = actual(xml, id).await.unwrap();
    graph.canonicalize(CanonicalizationAlgorithm::Unstable);
    expected.canonicalize(CanonicalizationAlgorithm::Unstable);
    assert_eq!(graph, expected);
}

#[tokio::test]
async fn resolves_node_ids_against_a_fragment_free_base() {
    let xml = include_bytes!("w3c/rdf11/xmlbase/test013.rdf");
    let document = "https://w3c.github.io/rdf-tests/rdf/rdf11/rdf-xml/xmlbase/test013.rdf";
    let expected = oxttl::NTriplesParser::new()
        .for_slice(include_bytes!("w3c/rdf11/xmlbase/test013.nt"))
        .collect::<Result<Graph, _>>()
        .unwrap();
    assert_eq!(actual(xml, document).await.unwrap(), expected);
}

#[tokio::test]
async fn reifies_the_final_objects_of_nested_properties() {
    let xml = include_bytes!("w3c/rdf11/rdfms-reification-required/test002.rdf");
    let document =
        "https://w3c.github.io/rdf-tests/rdf/rdf11/rdf-xml/rdfms-reification-required/test002.rdf";
    let expected = oxttl::NTriplesParser::new()
        .for_slice(include_bytes!(
            "w3c/rdf11/rdfms-reification-required/test002.nt"
        ))
        .collect::<Result<Graph, _>>()
        .unwrap();
    assert_eq!(actual(xml, document).await.unwrap(), expected);
}

#[tokio::test]
async fn reification_ids_share_the_node_id_registry() {
    let xml = br#"<r:RDF xmlns:r="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:e="urn:test:" xml:base="https://example.org/root">
      <r:Description r:ID="same"><e:p r:ID="same">value</e:p></r:Description>
    </r:RDF>"#;
    assert!(matches!(
        actual(xml, "https://example.org/root").await,
        Err(Error::Syntax("duplicate resolved rdf:ID"))
    ));
}

#[tokio::test]
async fn reifies_the_collection_head_once() {
    let xml = br#"<r:RDF xmlns:r="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:e="urn:test:">
      <r:Description r:about="urn:s">
        <e:p r:ID="statement" r:parseType="Collection">
          <r:Description r:about="urn:a"/><r:Description r:about="urn:b"/>
        </e:p>
      </r:Description>
    </r:RDF>"#;
    let mut graph = actual(xml, "https://example.org/root").await.unwrap();
    let mut expected = oxttl::NTriplesParser::new()
        .for_slice(br#"
<urn:s> <urn:test:p> _:head .
_:head <http://www.w3.org/1999/02/22-rdf-syntax-ns#first> <urn:a> .
_:head <http://www.w3.org/1999/02/22-rdf-syntax-ns#rest> _:tail .
_:tail <http://www.w3.org/1999/02/22-rdf-syntax-ns#first> <urn:b> .
_:tail <http://www.w3.org/1999/02/22-rdf-syntax-ns#rest> <http://www.w3.org/1999/02/22-rdf-syntax-ns#nil> .
<https://example.org/root#statement> <http://www.w3.org/1999/02/22-rdf-syntax-ns#subject> <urn:s> .
<https://example.org/root#statement> <http://www.w3.org/1999/02/22-rdf-syntax-ns#predicate> <urn:test:p> .
<https://example.org/root#statement> <http://www.w3.org/1999/02/22-rdf-syntax-ns#object> _:head .
<https://example.org/root#statement> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://www.w3.org/1999/02/22-rdf-syntax-ns#Statement> .
"#)
        .collect::<Result<Graph, _>>().unwrap();
    graph.canonicalize(CanonicalizationAlgorithm::Unstable);
    expected.canonicalize(CanonicalizationAlgorithm::Unstable);
    assert_eq!(graph, expected);
}

#[tokio::test]
async fn rejects_invalid_rdf_names_and_conflicting_parse_type_attributes() {
    let examples = [
        include_bytes!("w3c/rdf11/rdfms-rdf-names-use/error-011.rdf").as_slice(),
        include_bytes!("w3c/rdf11/rdfms-abouteach/error001.rdf").as_slice(),
        include_bytes!("w3c/rdf11/rdfms-empty-property-elements/error001.rdf").as_slice(),
        include_bytes!("w3c/rdf11/rdfms-syntax-incomplete/error002.rdf").as_slice(),
    ];
    for xml in examples {
        assert!(matches!(
            actual(xml, "https://example.org/root").await,
            Err(Error::Syntax(_))
        ));
    }
}

#[tokio::test]
async fn xml_literal_carries_in_scope_namespaces_into_the_lexical_form() {
    let xml = include_bytes!("w3c/rdf11/xml-canon/test002.rdf");
    let expected = oxttl::NTriplesParser::new()
        .for_slice(include_bytes!("w3c/rdf11/xml-canon/test002.nt"))
        .collect::<Result<Graph, _>>()
        .unwrap();
    let document = "https://w3c.github.io/rdf-tests/rdf/rdf11/rdf-xml/xml-canon/test002.rdf";
    assert_eq!(actual(xml, document).await.unwrap(), expected);
}

#[tokio::test]
async fn directional_literal_fixtures_match_graphs() {
    let base = "https://w3c.github.io/rdf-tests/rdf/rdf12/rdf-xml/eval/";
    let dir = Path::new(W3C).join("rdf12");
    for index in 1..=6 {
        let file = format!("rdf12-xml-dir-{index:02}");
        let document = format!("{base}{file}.rdf");
        let xml = load(&dir, base, &document);
        let expected = oxttl::NTriplesParser::new()
            .for_slice(&load(&dir, base, &format!("{base}{file}.nt")))
            .collect::<Result<Graph, _>>()
            .unwrap();
        assert_eq!(actual(&xml, &document).await.unwrap(), expected, "{file}");
    }
}

#[tokio::test]
async fn triple_term_fixtures_keep_inner_triples_out_of_the_asserted_graph() {
    let base = "https://w3c.github.io/rdf-tests/rdf/rdf12/rdf-xml/eval/";
    let dir = Path::new(W3C).join("rdf12");
    for index in 1..=8 {
        let file = format!("rdf12-xml-tt-{index:02}");
        let document = format!("{base}{file}.rdf");
        let xml = load(&dir, base, &document);
        let result = actual(&xml, &document).await;
        if index > 6 {
            assert!(
                matches!(result, Err(Error::Syntax(_))),
                "{file}: {result:?}"
            );
        } else {
            let mut expected = oxttl::NTriplesParser::new()
                .for_slice(&load(&dir, base, &format!("{base}{file}.nt")))
                .collect::<Result<Graph, _>>()
                .unwrap();
            let mut graph = result.unwrap();
            graph.canonicalize(CanonicalizationAlgorithm::Unstable);
            expected.canonicalize(CanonicalizationAlgorithm::Unstable);
            assert_eq!(graph, expected, "{file}");
        }
    }
}

#[tokio::test]
async fn annotation_fixtures_reify_the_asserted_property_triple() {
    let base = "https://w3c.github.io/rdf-tests/rdf/rdf12/rdf-xml/eval/";
    let dir = Path::new(W3C).join("rdf12");
    for tail in (1..=16)
        .map(|index| format!("{index:02}"))
        .chain(["reif-01".to_owned()])
    {
        let file = format!("rdf12-xml-an-{tail}");
        let document = format!("{base}{file}.rdf");
        let mut graph = actual(&load(&dir, base, &document), &document)
            .await
            .unwrap();
        let mut expected = oxttl::NTriplesParser::new()
            .for_slice(&load(&dir, base, &format!("{base}{file}.nt")))
            .collect::<Result<Graph, _>>()
            .unwrap();
        graph.canonicalize(CanonicalizationAlgorithm::Unstable);
        expected.canonicalize(CanonicalizationAlgorithm::Unstable);
        assert_eq!(graph, expected, "{file}");
    }
}

#[tokio::test]
async fn writer_qualifies_all_pinned_positive_graphs() {
    qualify_writer(false).await;
}

#[tokio::test]
async fn writer_qualifies_current_canonical_positive_graphs() {
    qualify_writer(true).await;
}

async fn qualify_writer(current: bool) {
    for (revision, positive_count) in [("rdf11", 126), ("rdf12", 29)] {
        let suite = FixtureSuite::new(revision, current);
        let manifest = suite.manifest(revision);
        let syntax = if revision == "rdf12" {
            Syntax::Rdf12
        } else {
            Syntax::Rdf11
        };
        let literals = if current {
            XmlLiteralMode::ExclusiveCanonical
        } else {
            XmlLiteralMode::PreserveNamespaces
        };
        let (base, cases) = cases(&manifest);
        let mut results = BTreeMap::new();
        for case in cases {
            let Some(reference) = case.expected else {
                continue;
            };
            let mut expected = oxttl::NTriplesParser::new()
                .for_slice(&suite.expected(base, reference))
                .collect::<Result<Graph, _>>()
                .unwrap();
            let mut writer = if revision == "rdf12" {
                rdf_xml_codec::Writer::new_rdf12(
                    Vec::new(),
                    NonZeroUsize::new(1024 * 1024).unwrap(),
                )
            } else {
                rdf_xml_codec::Writer::new(Vec::new(), NonZeroUsize::new(1024 * 1024).unwrap())
            };
            let mut result = "match";
            for triple in expected.iter() {
                if let Err(error) = writer.write(&shared(triple.into_owned())).await {
                    println!("{revision} {}: {error}", case.name);
                    result = "write-error";
                    break;
                }
            }
            if result == "match" {
                let xml = writer.finish().await.unwrap();
                match actual_with_options(&xml, case.action, syntax, literals).await {
                    Ok(mut graph) => {
                        graph.canonicalize(CanonicalizationAlgorithm::Unstable);
                        expected.canonicalize(CanonicalizationAlgorithm::Unstable);
                        if graph != expected {
                            result = "mismatch";
                        }
                    }
                    Err(error) => {
                        println!("{revision} {}: {error}", case.name);
                        result = "read-error";
                    }
                }
            }
            assert!(results.insert(case.name, result).is_none());
        }
        assert_eq!(results.len(), positive_count);
        let failures: Vec<_> = results
            .into_iter()
            .filter(|(_, result)| *result != "match")
            .collect();
        assert!(failures.is_empty(), "{revision}: {failures:?}");
    }
}

fn shared(triple: Triple) -> model::Triple {
    let blank = |id: &BlankNode| {
        model::BlankNodeId::try_new(model_iri("urn:w3c:writer"), id.as_str().to_owned()).unwrap()
    };
    let subject = match triple.subject {
        NamedOrBlankNode::NamedNode(iri) => model::Subject::Iri(model_iri(iri.as_str())),
        NamedOrBlankNode::BlankNode(id) => model::Subject::BlankNode(blank(&id)),
    };
    let object = match triple.object {
        Term::NamedNode(iri) => model::Term::Iri(model_iri(iri.as_str())),
        Term::BlankNode(id) => model::Term::BlankNode(blank(&id)),
        Term::Triple(triple) => model::Term::Triple(Box::new(shared(*triple))),
        Term::Literal(literal) => {
            model::Term::Literal(if let Some(language) = literal.language() {
                let language = model::LanguageTag::try_new(language.to_owned()).unwrap();
                match literal.direction() {
                    Some(BaseDirection::Ltr) => model::Literal::directional(
                        literal.value(),
                        language,
                        model::BaseDirection::Ltr,
                    ),
                    Some(BaseDirection::Rtl) => model::Literal::directional(
                        literal.value(),
                        language,
                        model::BaseDirection::Rtl,
                    ),
                    None => model::Literal::language_tagged(literal.value(), language),
                }
            } else {
                model::Literal::typed(literal.value(), model_iri(literal.datatype().as_str()))
                    .unwrap()
            })
        }
    };
    model::Triple::new(subject, model_iri(triple.predicate.as_str()), object)
}
