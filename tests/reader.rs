use std::convert::Infallible;
use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use rdf_structural_model::{Subject, Term, Triple};
use rdf_xml_codec::{Config, Error, read};

fn config(bytes: usize) -> Config {
    Config::new(
        Iri::parse_owned("urn:scope".into()).unwrap(),
        Iri::parse_owned("https://example.org/a/".into()).unwrap(),
        NonZeroUsize::new(bytes).unwrap(),
    )
}

#[tokio::test]
async fn reads_typed_nodes_scoped_blanks_and_literals() {
    let xml = br#"<r:RDF xmlns:r="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:e="urn:ex:" xml:lang="en">
      <e:Thing r:nodeID="node">
        <e:name>A&amp;B&#x21;</e:name>
        <e:link r:resource="next"/>
        <e:other r:nodeID="node"/>
      </e:Thing>
    </r:RDF>"#;
    let mut triples = Vec::new();
    read(xml.as_slice(), &config(4096), async |triple| {
        triples.push(triple);
        Ok::<_, Infallible>(())
    })
    .await
    .unwrap();
    assert_eq!(triples.len(), 4);
    assert_eq!(
        triples[0].predicate().as_str(),
        "http://www.w3.org/1999/02/22-rdf-syntax-ns#type"
    );
    let Subject::BlankNode(subject) = triples[0].subject() else {
        panic!("expected blank")
    };
    assert_eq!(triples[3].object(), &Term::BlankNode(subject.clone()));
    let Term::Literal(literal) = triples[1].object() else {
        panic!("expected literal")
    };
    assert_eq!(literal.lexical(), "A&B!");
    assert_eq!(
        triples[2].object(),
        &Term::Iri(Iri::parse_owned("https://example.org/a/next".into()).unwrap())
    );
}

#[tokio::test]
async fn refuses_unsupported_properties_and_bounds_document_bytes() {
    let xml = br#"<r:RDF xmlns:r="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:e="urn:ex:">
       <r:Description r:about="urn:x"><e:p r:version="9.0"/></r:Description>
    </r:RDF>"#;
    let sink = async |_triple: Triple| Ok::<_, Infallible>(());
    assert!(matches!(
        read(xml.as_slice(), &config(4096), sink).await,
        Err(Error::Unsupported(_))
    ));
    assert!(matches!(
        read(xml.as_slice(), &config(8), sink).await,
        Err(Error::InputLimit { limit: 8 })
    ));
}

#[tokio::test]
async fn a_sink_error_stops_before_more_triples() {
    let xml = br#"<r:RDF xmlns:r="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:e="urn:ex:">
       <e:Thing r:about="urn:x"><e:p>second</e:p></e:Thing>
    </r:RDF>"#;
    let mut received = 0;
    let result = read(xml.as_slice(), &config(4096), async |_| {
        received += 1;
        Err("reject")
    })
    .await;
    assert!(matches!(result, Err(Error::Sink("reject"))));
    assert_eq!(received, 1);
}

#[tokio::test]
async fn stalled_sink_stops_reads_beyond_the_one_input_buffer() {
    use std::cell::Cell;
    use std::future::{Future, pending};
    use std::pin::{Pin, pin};
    use std::task::{Context, Poll};
    use tokio::io::{AsyncRead, ReadBuf};

    struct Measured<'a> {
        bytes: &'a [u8],
        read: &'a Cell<usize>,
    }

    impl AsyncRead for Measured<'_> {
        fn poll_read(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            output: &mut ReadBuf<'_>,
        ) -> Poll<std::io::Result<()>> {
            let before = output.filled().len();
            let result = Pin::new(&mut self.bytes).poll_read(cx, output);
            self.read
                .set(self.read.get() + output.filled().len() - before);
            result
        }
    }

    let mut xml =
        br#"<r:RDF xmlns:r="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:e="urn:ex:">
        <e:Thing r:about="urn:x">"#
            .to_vec();
    xml.extend(std::iter::repeat_n(b' ', 16_384));
    xml.extend_from_slice(b"</e:Thing></r:RDF>");
    let read_bytes = Cell::new(0);
    let emitted = Cell::new(0);
    let cfg = config(xml.len());
    let mut reader = pin!(read(
        Measured {
            bytes: &xml,
            read: &read_bytes
        },
        &cfg,
        async |_| {
            emitted.set(emitted.get() + 1);
            pending::<Result<(), Infallible>>().await
        },
    ));

    for _ in 0..2 {
        assert!(
            reader
                .as_mut()
                .poll(&mut Context::from_waker(std::task::Waker::noop()))
                .is_pending()
        );
        assert_eq!(emitted.get(), 1);
        assert_eq!(read_bytes.get(), 8192);
    }
}

#[tokio::test]
async fn limits_individual_xml_events_independently_of_document_size() {
    let mut xml = br#"<r:RDF xmlns:r="http://www.w3.org/1999/02/22-rdf-syntax-ns#">"#.to_vec();
    for _ in 0..100 {
        xml.extend_from_slice(b"<r:Description r:about=\"urn:node\"/>");
    }
    xml.extend_from_slice(b"</r:RDF>");
    let cfg = config(xml.len()).with_state_limits(
        NonZeroUsize::new(64).unwrap(),
        NonZeroUsize::new(64).unwrap(),
    );
    let sink = async |_: Triple| Ok::<_, Infallible>(());
    read(xml.as_slice(), &cfg, sink).await.unwrap();

    let mut xml = br#"<r:RDF xmlns:r="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><!--"#.to_vec();
    xml.extend(std::iter::repeat_n(b'x', 65));
    xml.extend_from_slice(b"--></r:RDF>");
    assert!(matches!(
        read(xml.as_slice(), &cfg, sink).await,
        Err(Error::EventLimit { limit: 64 })
    ));
}

#[tokio::test]
async fn limits_literal_accumulation_across_small_events() {
    let xml = br#"<r:RDF xmlns:r="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:e="urn:ex:">
      <r:Description r:about="urn:x"><e:p>a&amp;b</e:p></r:Description>
    </r:RDF>"#;
    let cfg = config(xml.len()).with_state_limits(
        NonZeroUsize::new(128).unwrap(),
        NonZeroUsize::new(2).unwrap(),
    );
    assert!(matches!(
        read(xml.as_slice(), &cfg, async |_: Triple| Ok::<_, Infallible>(
            ()
        ))
        .await,
        Err(Error::LiteralLimit { limit: 2 })
    ));
}

#[tokio::test]
async fn membership_ordinals_restart_per_node_and_ignore_explicit_predicates() {
    let xml = br#"<r:RDF xmlns:r="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
        <r:Description r:about="urn:x">
            <r:li>first</r:li><r:_9>explicit</r:_9><r:li>second</r:li>
        </r:Description>
        <r:Description r:about="urn:y"><r:li>new first</r:li></r:Description>
    </r:RDF>"#;
    let mut predicates = Vec::new();
    read(xml.as_slice(), &config(xml.len()), async |triple| {
        predicates.push(triple.predicate().as_str().to_owned());
        Ok::<_, Infallible>(())
    })
    .await
    .unwrap();
    assert_eq!(
        predicates,
        ["_1", "_9", "_2", "_1"]
            .map(|local| format!("http://www.w3.org/1999/02/22-rdf-syntax-ns#{local}"))
    );
}

#[tokio::test]
async fn anonymous_nodes_are_distinct_from_each_other_and_explicit_labels() {
    let xml = br#"<r:RDF xmlns:r="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:e="urn:ex:">
      <e:Thing/><e:Thing r:nodeID="node1"/><e:Thing/>
    </r:RDF>"#;
    let mut subjects = std::collections::HashSet::new();
    read(xml.as_slice(), &config(4096), async |triple| {
        let Subject::BlankNode(subject) = triple.subject() else {
            panic!("expected blank node");
        };
        assert_eq!(subject.scope().as_str(), "urn:scope");
        assert!(subjects.insert(subject.clone()));
        Ok::<_, Infallible>(())
    })
    .await
    .unwrap();
    assert_eq!(subjects.len(), 3);
}

#[tokio::test]
async fn rejects_a_second_document_element() {
    let xml = br#"<e:Thing xmlns:e="urn:ex:"/><e:Thing xmlns:e="urn:ex:"/>"#;
    let mut accepted = 0;
    let result = read(xml.as_slice(), &config(4096), async |_| {
        accepted += 1;
        Ok::<_, Infallible>(())
    })
    .await;
    assert!(matches!(result, Err(Error::Syntax(_))));
    assert_eq!(accepted, 1);
}

#[tokio::test]
async fn a_resource_property_matches_its_nested_node_and_inherits_context() {
    let xml = br#"<r:RDF xmlns:r="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:e="urn:ex:">
      <r:Description r:about="urn:parent">
        <e:child xml:base="children/" xml:lang="en">
          <e:Child r:about="one"><e:name>Name</e:name></e:Child>
        </e:child>
        <e:child><r:Description r:nodeID="two"/></e:child>
        <e:same r:nodeID="two"/>
      </r:Description>
    </r:RDF>"#;
    let mut triples = Vec::new();
    read(xml.as_slice(), &config(4096), async |triple| {
        triples.push(triple);
        Ok::<_, Infallible>(())
    })
    .await
    .unwrap();
    assert_eq!(triples.len(), 5);
    let child = Iri::parse_owned("https://example.org/a/children/one".into()).unwrap();
    assert_eq!(triples[0].subject(), &Subject::Iri(child.clone()));
    assert_eq!(triples[1].subject(), &Subject::Iri(child.clone()));
    let language = rdf_structural_model::LanguageTag::try_new("en".to_owned()).unwrap();
    assert_eq!(
        triples[1].object(),
        &Term::Literal(rdf_structural_model::Literal::language_tagged(
            "Name", language
        )),
    );
    assert_eq!(triples[2].predicate().as_str(), "urn:ex:child");
    assert_eq!(triples[2].object(), &Term::Iri(child));
    assert!(matches!(triples[3].object(), Term::BlankNode(_)));
    assert_eq!(triples[3].object(), triples[4].object());
}

#[tokio::test]
async fn malformed_nested_properties_and_over_budget_frames_stop_the_reader() {
    let input = br#"<e:Parent xmlns:e="urn:ex:"><e:p><e:Child/><e:Child/></e:p></e:Parent>"#;
    let sink = async |_: Triple| Ok::<_, Infallible>(());
    assert!(matches!(
        read(input.as_slice(), &config(4096), sink).await,
        Err(Error::Syntax(
            "multiple objects or datatype on nested property"
        ))
    ));
    let bounded = config(4096).with_max_depth(NonZeroUsize::new(2).unwrap());
    assert!(matches!(
        read(input.as_slice(), &bounded, sink).await,
        Err(Error::DepthLimit { limit: 2 })
    ));
    for input in [
        br#"<e:Parent xmlns:e="urn:ex:"><e:p>text<e:Child/></e:p></e:Parent>"#.as_slice(),
        br#"<e:Parent xmlns:e="urn:ex:"><e:p><e:Child/>text</e:p></e:Parent>"#.as_slice(),
    ] {
        assert!(matches!(
            read(input, &config(4096), sink).await,
            Err(Error::Syntax("text around nested resource"))
        ));
    }
}

#[tokio::test]
async fn ordinary_rdf_vocabulary_nodes_are_distinct_from_reserved_markup() {
    let usable = br#"<r:Statement xmlns:r="http://www.w3.org/1999/02/22-rdf-syntax-ns#" r:about="urn:stmt"/>"#;
    let mut count = 0;
    read(usable.as_slice(), &config(4096), async |triple| {
        assert_eq!(
            triple.object(),
            &Term::Iri(
                Iri::parse_owned("http://www.w3.org/1999/02/22-rdf-syntax-ns#Statement".into())
                    .unwrap()
            )
        );
        count += 1;
        Ok::<_, Infallible>(())
    })
    .await
    .unwrap();
    assert_eq!(count, 1);
    for name in ["li", "about", "aboutEach", "version"] {
        let xml = format!(r#"<r:{name} xmlns:r="http://www.w3.org/1999/02/22-rdf-syntax-ns#"/>"#);
        assert!(matches!(
            read(
                xml.as_bytes(),
                &config(4096),
                async |_| Ok::<_, Infallible>(())
            )
            .await,
            Err(Error::Syntax("reserved RDF node name"))
        ));
    }
}

#[tokio::test]
async fn node_property_attributes_emit_literals_and_resolved_rdf_type() {
    let xml = br#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:ex="urn:ex:" xml:lang="fr">
      <rdf:Description rdf:about="urn:book" xml:base="types/" ex:title="A &amp; B" rdf:type="Book">
        <ex:rating>fine</ex:rating>
      </rdf:Description>
    </rdf:RDF>"#;
    let mut triples = Vec::new();
    read(xml.as_slice(), &config(4096), async |triple| {
        triples.push(triple);
        Ok::<_, Infallible>(())
    })
    .await
    .unwrap();
    assert_eq!(triples.len(), 3);
    let subject = Subject::Iri(Iri::parse_owned("urn:book".into()).unwrap());
    assert!(triples.iter().all(|triple| triple.subject() == &subject));
    let title = triples
        .iter()
        .find(|triple| triple.predicate().as_str() == "urn:ex:title")
        .unwrap();
    let language = rdf_structural_model::LanguageTag::try_new("fr".to_owned()).unwrap();
    assert_eq!(
        title.object(),
        &Term::Literal(rdf_structural_model::Literal::language_tagged(
            "A & B", language
        )),
    );
    let type_triple = triples
        .iter()
        .find(|triple| {
            triple.predicate().as_str() == "http://www.w3.org/1999/02/22-rdf-syntax-ns#type"
        })
        .unwrap();
    assert_eq!(
        type_triple.object(),
        &Term::Iri(Iri::parse_owned("https://example.org/a/types/Book".into()).unwrap())
    );
}

#[tokio::test]
async fn node_attributes_cannot_duplicate_an_expanded_name_through_aliases() {
    let xml = br#"<rdf:Description xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:x="urn:field:" xmlns:y="urn:field:" x:p="a" y:p="b"/>"#;
    let result = read(xml.as_slice(), &config(4096), async |_| {
        Err("unexpected triple")
    })
    .await;
    assert!(matches!(
        result,
        Err(Error::Syntax("duplicate expanded attribute name"))
    ));
}

#[tokio::test]
async fn node_property_attributes_share_the_decoded_literal_limit() {
    let xml = br#"<rdf:Description xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:ex="urn:ex:" ex:title="&amp;abc"/>"#;
    let config = config(4096).with_state_limits(
        NonZeroUsize::new(1024).unwrap(),
        NonZeroUsize::new(3).unwrap(),
    );
    let result = read(xml.as_slice(), &config, async |_| Err("unexpected triple")).await;
    assert!(matches!(result, Err(Error::LiteralLimit { limit: 3 })));
}

#[tokio::test]
async fn attributes_on_empty_properties_describe_the_named_or_generated_object() {
    let xml = br#"<rdf:Description xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:ex="urn:ex:" rdf:about="urn:owner" xml:lang="fr">
      <ex:child rdf:resource="named" rdf:type="Type" ex:title="Named"/>
      <ex:child ex:title="Fresh"/>
      <ex:child rdf:nodeID="known" ex:title="Known"/>
      <ex:ref rdf:nodeID="known"/>
    </rdf:Description>"#;
    let mut triples = Vec::new();
    read(xml.as_slice(), &config(4096), async |triple| {
        triples.push(triple);
        Ok::<_, Infallible>(())
    })
    .await
    .unwrap();
    assert_eq!(triples.len(), 8);
    let children: Vec<_> = triples
        .iter()
        .filter(|t| t.predicate().as_str() == "urn:ex:child")
        .collect();
    let titles: Vec<_> = triples
        .iter()
        .filter(|t| t.predicate().as_str() == "urn:ex:title")
        .collect();
    assert_eq!(children.len(), 3);
    assert_eq!(titles.len(), 3);
    let named = Iri::parse_owned("https://example.org/a/named".into()).unwrap();
    assert_eq!(children[0].object(), &Term::Iri(named.clone()));
    assert_eq!(titles[0].subject(), &Subject::Iri(named));
    let Term::BlankNode(fresh) = children[1].object() else {
        panic!("expected generated blank")
    };
    assert_eq!(titles[1].subject(), &Subject::BlankNode(fresh.clone()));
    let Term::BlankNode(known) = children[2].object() else {
        panic!("expected named blank")
    };
    assert_ne!(known, fresh);
    assert_eq!(titles[2].subject(), &Subject::BlankNode(known.clone()));
    assert!(
        triples
            .iter()
            .any(|t| t.predicate().as_str() == "urn:ex:ref" && t.object() == children[2].object())
    );
}

#[tokio::test]
async fn attributes_on_properties_require_empty_element_content() {
    for content in ["text", " ", "<rdf:Description/>"] {
        let xml = format!(
            r#"<rdf:Description xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:ex="urn:ex:"><ex:child ex:title="bad">{content}</ex:child></rdf:Description>"#
        );
        let result = read(xml.as_bytes(), &config(4096), async |_| {
            Err("unexpected triple")
        })
        .await;
        assert!(matches!(result, Err(Error::Syntax(_))));
    }
}

#[tokio::test]
async fn parse_type_resource_creates_scoped_nodes_without_implicit_type_triples() {
    let xml = br#"<r:Description xmlns:r="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:e="urn:ex:" r:about="urn:root">
      <e:child r:parseType="Resource" xml:base="rel/" xml:lang="en">
        <r:li>first</r:li>
        <e:link r:resource="target"/>
        <e:child r:parseType="Resource"/>
      </e:child>
      <r:li>root</r:li>
    </r:Description>"#;
    let mut triples = Vec::new();
    read(xml.as_slice(), &config(4096), async |triple| {
        triples.push(triple);
        Ok::<_, Infallible>(())
    })
    .await
    .unwrap();
    assert_eq!(triples.len(), 5);
    let root = Subject::Iri(Iri::parse_owned("urn:root".into()).unwrap());
    assert_eq!(triples[0].subject(), &root);
    let Term::BlankNode(child) = triples[0].object() else {
        panic!("expected resource node")
    };
    let child_subject = Subject::BlankNode(child.clone());
    assert_eq!(triples[1].subject(), &child_subject);
    assert_eq!(triples[2].subject(), &child_subject);
    assert_eq!(triples[3].subject(), &child_subject);
    let Term::BlankNode(grandchild) = triples[3].object() else {
        panic!("expected resource node")
    };
    assert_ne!(grandchild, child);
    assert_eq!(
        triples[2].object(),
        &Term::Iri(Iri::parse_owned("https://example.org/a/rel/target".into()).unwrap())
    );
    let language = rdf_structural_model::LanguageTag::try_new("en".into()).unwrap();
    assert_eq!(
        triples[1].object(),
        &Term::Literal(rdf_structural_model::Literal::language_tagged(
            "first", language
        ))
    );
    assert_eq!(triples[1].predicate(), triples[4].predicate());
    assert_eq!(triples[4].subject(), &root);
}

#[tokio::test]
async fn parse_type_resource_refuses_conflicting_attributes_before_output() {
    let xml = br#"<r:Description xmlns:r="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:e="urn:ex:" r:about="urn:root">
      <e:child r:parseType="Resource" r:nodeID="named"/>
    </r:Description>"#;
    let result = read(xml.as_slice(), &config(4096), async |_| {
        Err("unexpected triple")
    })
    .await;
    assert!(matches!(
        result,
        Err(Error::Syntax(
            "conflicting attributes on parseType Resource"
        ))
    ));
}

#[tokio::test]
async fn parse_type_collection_links_ordered_members_and_empty_lists() {
    let xml = br#"<r:Description xmlns:r="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:e="urn:ex:" r:about="urn:root">
      <e:list xml:base="items/" r:parseType="Collection">
        <r:Description r:about="one"/>
        <r:Description r:nodeID="two"/>
      </e:list>
      <e:empty r:parseType="Collection"/>
      <e:ref r:nodeID="two"/>
    </r:Description>"#;
    let mut triples = Vec::new();
    read(xml.as_slice(), &config(4096), async |triple| {
        triples.push(triple);
        Ok::<_, Infallible>(())
    })
    .await
    .unwrap();
    assert_eq!(triples.len(), 7);
    let root = Subject::Iri(Iri::parse_owned("urn:root".into()).unwrap());
    let link = triples
        .iter()
        .find(|t| t.predicate().as_str() == "urn:ex:list")
        .unwrap();
    assert_eq!(link.subject(), &root);
    let Term::BlankNode(head) = link.object() else {
        panic!("expected list head")
    };
    let first = "http://www.w3.org/1999/02/22-rdf-syntax-ns#first";
    let rest = "http://www.w3.org/1999/02/22-rdf-syntax-ns#rest";
    let edge = |node: &rdf_structural_model::BlankNodeId, predicate| {
        triples
            .iter()
            .find(|t| {
                t.subject() == &Subject::BlankNode(node.clone())
                    && t.predicate().as_str() == predicate
            })
            .unwrap()
            .object()
    };
    assert_eq!(
        edge(head, first),
        &Term::Iri(Iri::parse_owned("https://example.org/a/items/one".into()).unwrap())
    );
    let Term::BlankNode(tail) = edge(head, rest) else {
        panic!("expected another list cell")
    };
    assert_ne!(tail, head);
    let explicit = triples
        .iter()
        .find(|t| t.predicate().as_str() == "urn:ex:ref")
        .unwrap()
        .object();
    assert_eq!(edge(tail, first), explicit);
    let nil = Term::Iri(
        Iri::parse_owned("http://www.w3.org/1999/02/22-rdf-syntax-ns#nil".into()).unwrap(),
    );
    assert_eq!(edge(tail, rest), &nil);
    let empty = triples
        .iter()
        .find(|t| t.predicate().as_str() == "urn:ex:empty")
        .unwrap();
    assert_eq!(empty.subject(), &root);
    assert_eq!(empty.object(), &nil);
}

#[tokio::test]
async fn parse_type_collection_rejects_non_node_content_before_emitting() {
    let xml =
        br#"<r:Description xmlns:r="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:e="urn:ex:">
        <e:items r:parseType="Collection">text</e:items>
    </r:Description>"#;
    let result = read(xml.as_slice(), &config(4096), async |_| {
        Err("unexpected triple")
    })
    .await;
    assert!(matches!(result, Err(Error::Syntax(_))));
}

#[tokio::test]
async fn parse_type_collection_delivers_its_head_before_the_source_closes() {
    use std::cell::Cell;
    use std::future::{Future, pending};
    use std::pin::pin;
    use std::task::Poll;
    use tokio::io::{AsyncWriteExt, duplex};

    let (mut writer, reader) = duplex(1024);
    writer.write_all(br#"<r:Description xmlns:r="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:e="urn:ex:" r:about="urn:root">
        <e:items r:parseType="Collection"><r:Description r:about="urn:first"/>"#).await.unwrap();
    let saw_head = Cell::new(false);
    let options = config(4096);
    let mut future = pin!(read(reader, &options, async |triple| {
        assert_eq!(triple.predicate().as_str(), "urn:ex:items");
        assert!(matches!(triple.object(), Term::BlankNode(_)));
        saw_head.set(true);
        pending::<Result<(), Infallible>>().await
    }));
    std::future::poll_fn(|cx| {
        assert!(future.as_mut().poll(cx).is_pending());
        Poll::Ready(())
    })
    .await;
    assert!(saw_head.get());
}

#[tokio::test]
async fn rejects_duplicate_resolved_node_ids() {
    let xml = br#"<r:RDF xmlns:r="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xml:base="https://example.org/a">
      <r:Description r:ID="same"/><r:Description xml:base="./a" r:ID="same"/>
    </r:RDF>"#;
    assert!(matches!(
        read(xml.as_slice(), &config(xml.len()), async |_| Ok::<
            _,
            Infallible,
        >(()))
        .await,
        Err(Error::Syntax("duplicate resolved rdf:ID"))
    ));
}

#[tokio::test]
async fn xml_literal_obeys_depth_and_serialized_byte_limits() {
    let xml = br#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:e="urn:example:">
      <rdf:Description rdf:about="urn:s"><e:p rdf:parseType="Literal"><b/></e:p></rdf:Description>
    </rdf:RDF>"#;
    let sink =
        async |_: Triple| -> Result<(), Infallible> { panic!("over-budget literal escaped") };
    let limited = config(xml.len()).with_state_limits(
        NonZeroUsize::new(1024).unwrap(),
        NonZeroUsize::new(16).unwrap(),
    );
    assert!(matches!(
        read(xml.as_slice(), &limited, sink).await,
        Err(Error::LiteralLimit { limit: 16 })
    ));
    let limited = config(xml.len()).with_max_depth(NonZeroUsize::new(3).unwrap());
    assert!(matches!(
        read(xml.as_slice(), &limited, sink).await,
        Err(Error::DepthLimit { limit: 3 })
    ));
}

#[tokio::test]
async fn direction_requires_an_enabled_version_and_a_valid_value() {
    let xml = br#"<r:RDF xmlns:r="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:e="urn:e:" xmlns:i="http://www.w3.org/2005/11/its" xml:lang="en" i:dir="rtl">
      <r:Description r:about="urn:s" r:version="1.2"><e:p>a</e:p><e:q i:dir="ltr">b</e:q><e:r i:dir="invalid">c</e:r></r:Description>
    </r:RDF>"#;
    let mut objects = Vec::new();
    let result = read(xml.as_slice(), &config(xml.len()), async |triple| {
        objects.push(triple.object().clone());
        Ok::<_, Infallible>(())
    })
    .await;
    assert!(matches!(
        result,
        Err(Error::Syntax("invalid ITS direction"))
    ));
    let [Term::Literal(first), Term::Literal(second)] = objects.as_slice() else {
        panic!("expected the two preceding literal events");
    };
    assert!(matches!(
        first.metadata().facets(),
        rdf_structural_model::LiteralFacets::Language(_)
    ));
    assert!(matches!(
        second.metadata().facets(),
        rdf_structural_model::LiteralFacets::Directional {
            direction: rdf_structural_model::BaseDirection::Ltr,
            ..
        }
    ));
}

#[tokio::test]
async fn refuses_conflicting_annotations_before_emitting_the_property() {
    let xml = br#"<r:RDF xmlns:r="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:e="urn:e:">
      <r:Description r:about="urn:s"><e:p r:annotation="urn:reifier" r:annotationNodeID="other">x</e:p></r:Description>
    </r:RDF>"#;
    let sink =
        async |_: Triple| -> Result<(), Infallible> { panic!("ambiguous statement escaped") };
    assert!(matches!(
        read(xml.as_slice(), &config(xml.len()), sink).await,
        Err(Error::Syntax("conflicting RDF annotation identifiers"))
    ));
}

#[tokio::test]
async fn aliases_collide_after_normalizing_namespace_references() {
    let xml = br#"<r:RDF xmlns:r="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:x="urn:ns:a&amp;b:" xmlns:y="urn:ns:a&#38;b:">
        <r:Description r:about="urn:s" x:p="one" y:p="two"/>
    </r:RDF>"#;
    let sink =
        async |_: Triple| -> Result<(), Infallible> { panic!("ambiguous statement escaped") };
    assert!(matches!(
        read(xml.as_slice(), &config(xml.len()), sink).await,
        Err(Error::Syntax("duplicate expanded attribute name"))
    ));
}

#[tokio::test]
async fn xml_literal_reescapes_inherited_namespace_values() {
    let xml =
        br#"<r:RDF xmlns:r="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:x="urn:ns:a&#38;b:">
      <r:Description r:about="urn:s"><x:p r:parseType="Literal"><x:em/></x:p></r:Description>
    </r:RDF>"#;
    let mut count = 0;
    read(xml.as_slice(), &config(xml.len()), async |triple| {
        assert_eq!(triple.predicate().as_str(), "urn:ns:a&b:p");
        let Term::Literal(literal) = triple.object() else {
            panic!("expected XML literal")
        };
        assert!(literal.lexical().contains("xmlns:x=\"urn:ns:a&amp;b:\""));
        count += 1;
        Ok::<_, Infallible>(())
    })
    .await
    .unwrap();
    assert_eq!(count, 1);
}

#[tokio::test]
async fn other_parse_types_follow_xml_literal_grammar() {
    async fn decode(parse_type: &str, version: &str) -> Result<Vec<Triple>, Error<Infallible>> {
        let xml = format!(
            r#"<r:RDF xmlns:r="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:e="urn:e:" {version}>
                <r:Description r:about="urn:s">
                    <e:p r:parseType="{parse_type}" r:ID="statement">a&amp;<e:child>text</e:child></e:p>
                </r:Description>
            </r:RDF>"#
        );
        let mut triples = Vec::new();
        read(xml.as_bytes(), &config(xml.len()), async |triple| {
            triples.push(triple);
            Ok(())
        })
        .await?;
        Ok(triples)
    }

    for version in ["", r#"r:version="1.2""#] {
        let explicit = decode("Literal", version).await.unwrap();
        assert_eq!(explicit.len(), 5);
        let primary = explicit
            .iter()
            .find(|triple| triple.predicate().as_str() == "urn:e:p")
            .unwrap();
        let Term::Literal(value) = primary.object() else {
            panic!("expected XML literal")
        };
        assert_eq!(
            value.metadata().datatype().as_str(),
            "http://www.w3.org/1999/02/22-rdf-syntax-ns#XMLLiteral"
        );
        assert!(value.lexical().contains("a&amp;"));
        assert!(value.lexical().contains("<e:child"));
        for other in ["FutureType", "literal", ""] {
            assert_eq!(decode(other, version).await.unwrap(), explicit);
        }
    }
}

#[tokio::test]
async fn reserved_triple_parse_type_keeps_its_version_gate() {
    let fixture = include_str!("w3c/rdf12/rdf12-xml-tt-02.rdf");
    for version in [
        "",
        r#"rdf:version="1.1""#,
        r#"rdf:version="1.2-basic""#,
        r#"rdf:version="1.2""#,
    ] {
        let input = fixture.replace(r#"rdf:version="1.2""#, version);
        let mut triples = Vec::new();
        read(input.as_bytes(), &config(input.len()), async |triple| {
            triples.push(triple);
            Ok::<_, Infallible>(())
        })
        .await
        .unwrap();
        if version == r#"rdf:version="1.2""# {
            assert!(
                matches!(triples.as_slice(), [triple] if matches!(triple.object(), Term::Triple(_)))
            );
        } else {
            assert!(triples.is_empty(), "{version}");
        }
    }
}

#[tokio::test]
async fn rdf11_treats_parse_type_triple_as_an_xml_literal() {
    use rdf_xml_codec::Syntax;

    let xml = br#"<rdf:Description xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:e="urn:e:" rdf:about="urn:s">
        <e:p rdf:parseType="Triple"><e:x e:y="value">text</e:x></e:p>
        <e:q rdf:parseType="Literal"><e:x e:y="value">text</e:x></e:q>
    </rdf:Description>"#;
    let mut rdf11 = Vec::new();
    read(
        xml.as_slice(),
        &config(4096).with_syntax(Syntax::Rdf11),
        async |triple| {
            rdf11.push(triple);
            Ok::<_, Infallible>(())
        },
    )
    .await
    .unwrap();
    assert_eq!(rdf11.len(), 2);
    assert_eq!(rdf11[0].predicate().as_str(), "urn:e:p");
    assert_eq!(rdf11[1].predicate().as_str(), "urn:e:q");
    assert_eq!(rdf11[0].object(), rdf11[1].object());
    let Term::Literal(literal) = rdf11[0].object() else {
        panic!("expected XML literal");
    };
    assert_eq!(
        literal.metadata().datatype().as_str(),
        "http://www.w3.org/1999/02/22-rdf-syntax-ns#XMLLiteral"
    );
    assert!(literal.lexical().contains("text"));

    let mut default = Vec::new();
    read(xml.as_slice(), &config(4096), async |triple| {
        default.push(triple);
        Ok::<_, Infallible>(())
    })
    .await
    .unwrap();
    assert_eq!(default, rdf11[1..]);
}

#[tokio::test]
async fn rdf11_leaves_new_rdf_and_its_names_as_vocabulary() {
    use rdf_xml_codec::Syntax;

    let xml = br#"<rdf:version xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:e="urn:e:" xmlns:its="http://www.w3.org/2005/11/its" rdf:about="urn:s" rdf:version="1.2" its:version="2.0" its:dir="rtl" xml:lang="en" rdf:annotation="urn:ann">
        <e:p>value</e:p>
        <e:q rdf:resource="urn:o" rdf:annotationNodeID="ordinary"/>
    </rdf:version>"#;
    let mut triples = Vec::new();
    read(
        xml.as_slice(),
        &config(4096).with_syntax(Syntax::Rdf11),
        async |triple| {
            triples.push(triple);
            Ok::<_, Infallible>(())
        },
    )
    .await
    .unwrap();
    assert_eq!(triples.len(), 8);
    let rdf = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
    let its = "http://www.w3.org/2005/11/its";
    let named = |value: &str| Iri::parse_owned(value.to_owned()).unwrap();
    assert!(triples.contains(&Triple::new(
        Subject::Iri(named("urn:s")),
        named(&format!("{rdf}type")),
        Term::Iri(named(&format!("{rdf}version"))),
    )));
    let language = rdf_structural_model::LanguageTag::try_new("en".to_owned()).unwrap();
    for (subject, predicate, lexical) in [
        ("urn:s", format!("{rdf}version"), "1.2"),
        ("urn:s", format!("{rdf}annotation"), "urn:ann"),
        ("urn:s", format!("{its}dir"), "rtl"),
        ("urn:s", format!("{its}version"), "2.0"),
        ("urn:s", "urn:e:p".to_owned(), "value"),
        ("urn:o", format!("{rdf}annotationNodeID"), "ordinary"),
    ] {
        assert!(triples.contains(&Triple::new(
            Subject::Iri(named(subject)),
            named(&predicate),
            Term::Literal(rdf_structural_model::Literal::language_tagged(
                lexical,
                language.clone()
            )),
        )));
    }
    assert!(triples.contains(&Triple::new(
        Subject::Iri(named("urn:s")),
        named("urn:e:q"),
        Term::Iri(named("urn:o")),
    )));
}

#[tokio::test]
async fn canonical_literals_keep_visible_bindings_and_leave_explicit_datatypes_alone() {
    use rdf_xml_codec::XmlLiteralMode;

    let input = br#"<rdf:Description xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:e="urn:ex:" xmlns:u="urn:used:" rdf:about="urn:s">
      <e:p rdf:parseType="Literal"><u:x z="1" u:a="2"><!--keep--><![CDATA[<]]></u:x></e:p>
      <e:q rdf:datatype="http://www.w3.org/1999/02/22-rdf-syntax-ns#XMLLiteral">&lt;br/&gt;</e:q>
    </rdf:Description>"#;
    let mut triples = Vec::new();
    read(
        input.as_slice(),
        &config(4096).with_xml_literals(XmlLiteralMode::ExclusiveCanonical),
        async |triple| {
            triples.push(triple);
            Ok::<_, Infallible>(())
        },
    )
    .await
    .unwrap();
    assert_eq!(triples.len(), 2);
    for (triple, lexical) in triples.iter().zip([
        r#"<u:x xmlns:u="urn:used:" z="1" u:a="2"><!--keep-->&lt;</u:x>"#,
        "<br/>",
    ]) {
        let Term::Literal(literal) = triple.object() else {
            panic!("expected XML literal")
        };
        assert_eq!(literal.lexical(), lexical);
    }
}

#[tokio::test]
async fn canonical_output_obeys_the_literal_budget_before_emission() {
    use rdf_xml_codec::XmlLiteralMode;

    let quote_payload = "\"".repeat(120);
    let input = format!(
        r#"<rdf:Description xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:e="urn:ex:" rdf:about="urn:s">
      <e:p rdf:parseType="Literal"><x attr='{quote_payload}'/></e:p>
    </rdf:Description>"#
    );
    let config = config(4096).with_state_limits(
        NonZeroUsize::new(1024).unwrap(),
        NonZeroUsize::new(256).unwrap(),
    );
    read(input.as_bytes(), &config, async |_| Ok::<_, Infallible>(()))
        .await
        .unwrap();
    let result = read(
        input.as_bytes(),
        &config.with_xml_literals(XmlLiteralMode::ExclusiveCanonical),
        async |_| Err("oversized canonical literal reached the sink"),
    )
    .await;
    assert!(matches!(result, Err(Error::LiteralLimit { limit: 256 })));
}

#[tokio::test]
async fn canonical_namespace_refusal_is_reported_before_emission() {
    use rdf_xml_codec::XmlLiteralMode;

    let input = br#"<rdf:Description xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:e="urn:ex:" rdf:about="urn:s">
      <e:p rdf:parseType="Literal"><x xmlns:u="relative"><u:y/></x></e:p>
    </rdf:Description>"#;
    let result = read(
        input.as_slice(),
        &config(4096).with_xml_literals(XmlLiteralMode::ExclusiveCanonical),
        async |_| Err("uncanonicalized literal reached the sink"),
    )
    .await;
    assert!(matches!(
        result,
        Err(Error::XmlCanonical(
            rdf_reasoning::RdfXmlCanonicalError::RelativeNamespace
        ))
    ));
}

#[tokio::test]
async fn rdf12_rejects_version_predicates_under_either_qname_split() {
    use rdf_xml_codec::Syntax;

    for element in [
        r#"<rdf:version>literal</rdf:version>"#,
        r#"<v:sion xmlns:v="http://www.w3.org/1999/02/22-rdf-syntax-ns#ver">literal</v:sion>"#,
    ] {
        let input = format!(
            r#"<rdf:Description xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" rdf:about="urn:s">{element}</rdf:Description>"#
        );
        let result = read(input.as_bytes(), &config(4096), async |_| {
            Err("reserved predicate reached sink")
        })
        .await;
        assert!(matches!(
            result,
            Err(Error::Syntax("reserved RDF property name"))
        ));
        let mut triples = Vec::new();
        read(
            input.as_bytes(),
            &config(4096).with_syntax(Syntax::Rdf11),
            async |triple| {
                triples.push(triple);
                Ok::<_, Infallible>(())
            },
        )
        .await
        .unwrap();
        assert_eq!(triples.len(), 1);
        assert_eq!(
            triples[0].predicate().as_str(),
            "http://www.w3.org/1999/02/22-rdf-syntax-ns#version"
        );
    }
}

#[tokio::test]
async fn expanded_qnames_recognize_wrapper_description_list_and_version() {
    use rdf_structural_model::{BaseDirection, LanguageTag, Literal};

    let input = br#"<r:DF xmlns:r="http://www.w3.org/1999/02/22-rdf-syntax-ns#R" xmlns:d="http://www.w3.org/1999/02/22-rdf-syntax-ns#Des" xmlns:a="http://www.w3.org/1999/02/22-rdf-syntax-ns#ab" xmlns:v="http://www.w3.org/1999/02/22-rdf-syntax-ns#ver" xmlns:l="http://www.w3.org/1999/02/22-rdf-syntax-ns#l" xmlns:its="http://www.w3.org/2005/11/its" v:sion="1.2">
        <d:cription a:out="urn:s" xml:lang="en">
            <l:i its:dir="rtl">literal</l:i>
        </d:cription>
    </r:DF>"#;
    let mut triples = Vec::new();
    read(input.as_slice(), &config(4096), async |triple| {
        triples.push(triple);
        Ok::<_, Infallible>(())
    })
    .await
    .unwrap();
    assert_eq!(triples.len(), 1);
    assert_eq!(
        triples[0].predicate().as_str(),
        "http://www.w3.org/1999/02/22-rdf-syntax-ns#_1"
    );
    assert_eq!(
        triples[0].object(),
        &Term::Literal(Literal::directional(
            "literal",
            LanguageTag::try_new("en".to_owned()).unwrap(),
            BaseDirection::Rtl,
        ))
    );
}

#[tokio::test]
async fn an_alternate_qname_cannot_bypass_rdf11_core_syntax_restrictions() {
    use rdf_xml_codec::Syntax;

    for markup in [
        r#"<i:D xmlns:i="http://www.w3.org/1999/02/22-rdf-syntax-ns#I">invalid property</i:D>"#,
        r#"<e:link xmlns:e="urn:ex:" xmlns:i="http://www.w3.org/1999/02/22-rdf-syntax-ns#I" i:D="valid-id"/>"#,
    ] {
        let input = format!(
            r#"<rdf:Description xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" rdf:about="urn:s">{markup}</rdf:Description>"#
        );
        let mut triples = Vec::new();
        let result = read(
            input.as_bytes(),
            &config(4096).with_syntax(Syntax::Rdf11),
            async |triple| {
                triples.push(triple);
                Ok::<_, Infallible>(())
            },
        )
        .await;
        if markup.starts_with("<i:") {
            assert!(matches!(
                result,
                Err(Error::Syntax("reserved RDF property name"))
            ));
            assert!(triples.is_empty());
        } else {
            result.unwrap();
            assert_eq!(triples.len(), 5);
            assert!(triples.iter().any(|triple| triple.predicate().as_str()
                == "http://www.w3.org/1999/02/22-rdf-syntax-ns#subject"));
        }
    }
}
