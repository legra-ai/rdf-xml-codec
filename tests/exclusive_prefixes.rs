//! An exclusive XML literal declares a prefix where the text does not bind it
//! to the same namespace yet, whatever the source declares in between.

mod common;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::num::NonZeroUsize;

use common::read_all;
use iri_rfc3987::Iri;
use rdf_structural_model::Term;
use rdf_xml_codec::Config;

const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const PREFIXES: [&str; 4] = ["", "a", "b", "c"];
const NAMESPACES: [&str; 3] = ["urn:0", "urn:1", "urn:2"];

type Bindings = BTreeMap<&'static str, &'static str>;

/// Writes nested elements, and what the literal of them has to be.
struct Elements {
    random: u64,
    source: String,
    expected: String,
}

impl Elements {
    fn below(&mut self, end: usize) -> usize {
        self.random = self
            .random
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.random >> 33) as usize % end
    }

    fn tag(prefix: &str) -> String {
        match prefix {
            "" => "e".to_owned(),
            prefix => format!("{prefix}:e"),
        }
    }

    fn declaration(text: &mut String, prefix: &str, namespace: &str) {
        let colon = if prefix.is_empty() { "" } else { ":" };
        write!(text, " xmlns{colon}{prefix}=\"{namespace}\"").unwrap();
    }

    /// An element where the source has bound `scope`, and the text `written`.
    fn element(&mut self, mut scope: Bindings, mut written: Bindings, depth: usize) {
        let prefix = PREFIXES[self.below(4)];
        let tag = Self::tag(prefix);
        write!(self.source, "<{tag}").unwrap();
        for declared in PREFIXES {
            if self.below(3) == 0 {
                let namespace = NAMESPACES[self.below(3)];
                scope.insert(declared, namespace);
                Self::declaration(&mut self.source, declared, namespace);
            }
        }
        self.source.push('>');
        write!(self.expected, "<{tag}").unwrap();
        if written.get(prefix) != Some(&scope[prefix]) {
            written.insert(prefix, scope[prefix]);
            Self::declaration(&mut self.expected, prefix, scope[prefix]);
        }
        self.expected.push('>');
        if depth > 0 {
            for _ in 0..self.below(4) {
                self.element(scope.clone(), written.clone(), depth - 1);
            }
        }
        write!(self.source, "</{tag}>").unwrap();
        write!(self.expected, "</{tag}>").unwrap();
    }
}

#[tokio::test]
async fn prefixes_are_declared_where_the_text_needs_them() {
    let size = |bytes| NonZeroUsize::new(bytes).unwrap();
    let scope = Iri::parse_owned("urn:scope".to_owned()).unwrap();
    let config = Config::without_base(scope, size(1 << 24)).with_max_depth(size(100));
    for random in 0..300 {
        let mut elements = Elements {
            random,
            source: String::new(),
            expected: String::new(),
        };
        let outer: Bindings = PREFIXES.into_iter().map(|it| (it, "urn:0")).collect();
        elements.element(outer, Bindings::new(), 7);
        let document = format!(
            "<r:Description xmlns:r='{RDF}' xmlns='urn:0' xmlns:a='urn:0' xmlns:b='urn:0' \
             xmlns:c='urn:0' xmlns:p='urn:p' r:about='urn:s'><p:v r:parseType='Literal'>{}</p:v>\
             </r:Description>",
            elements.source
        );
        let triples = read_all(document.as_bytes(), &config).await.unwrap();
        let Term::Literal(literal) = triples[0].object() else {
            panic!("a literal");
        };
        assert_eq!(literal.lexical(), elements.expected, "{}", elements.source);
    }
}
