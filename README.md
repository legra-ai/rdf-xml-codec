# rdf-xml-codec

Streaming Rust reader and writer for a subset of RDF/XML.

`RdfXmlReader` pulls shared `rdf-structural-model` triples from a Tokio
`AsyncRead`, one per `next_triple().await`. It reads the next XML event only
when the caller pulls and no completed triple is pending, with at most 4 KiB
of input read-ahead, and requires a document byte budget. Separate configurable XML event and
decoded literal limits default to 128 KiB and 1 MiB. The configurable XML
element depth limit defaults to 64. The reader supports UTF-8 XML 1.0
documents with an `rdf:RDF` wrapper or one standalone node. It
supports identified and anonymous nodes, typed nodes in the RDF namespace
and other namespaces,
`rdf:resource` and `rdf:nodeID` objects, lexical literals, and inherited
`xml:base` and `xml:lang`. A resource property may contain one nested
node element with the same supported node syntax. Node property attributes
produce literals with inherited language, while `rdf:type` attributes
produce IRIs resolved against the active XML base. On an empty property
element, property attributes describe its resource object, which may be
identified by an IRI or blank-node label or allocated by the reader.
A property with `rdf:parseType="Resource"` allocates a blank node and
uses it as the subject of the contained properties. With
`rdf:parseType="Collection"`, the reader emits lists in node order and
retains one tail cell per open list.

A `<!DOCTYPE>` before the document element may declare internal general
entities (`<!ENTITY owl "http://www.w3.org/2002/07/owl#">`), as OWL
RDF/XML documents commonly do. Their references expand in namespace
declarations, attribute values and property text. Entity values may use
character references and references to other internal entities. Nothing
external is ever fetched: external subsets (`Error::ExternalSubset`) and
`SYSTEM`/`PUBLIC` entities (`Error::ExternalEntity`) are refused. Expansion
is bounded by fixed limits: reference chains deeper than 16
(`Error::EntityDepthLimit`) and more than 1 MiB of expanded replacement
text per document (`Error::EntityExpansionLimit`) are refused, which stops
exponential expansion attacks. The expanded attribute bytes of one start
tag also count against the XML event budget before expansion. Parameter
entities, recursive references, markup in replacement text and
redeclarations are refused, as are declared entity references inside XML
literals.

The reader serializes `rdf:parseType="Literal"` and unrecognized parseType values as bounded `rdf:XMLLiteral` lexical forms with in-scope namespace bindings. This follows
the namespace-preserving serialization in the [RDF 1.1 syntax guidance](https://www.w3.org/TR/rdf11-xml/#parseTypeLiteralPropertyElt).
Select `Config::with_xml_literals(XmlLiteralMode::ExclusiveCanonical)` to
produce exclusive XML 1.0 canonical bytes with comments and an empty
inclusive-prefix list. Both grammar versions can use this mode. It applies
to parse-type content and can change the literal's lexical identity.
Explicitly typed literal text retains its spelling. The reader checks the
configured literal budget for the collected fragment and canonical output.
The shared canonicalizer imposes its own input, depth, and node limits.
The reader supports directional language-tagged literals using inherited
`rdf:version` and `its:dir` for property text and attributes. Direction is
enabled by `1.2` or `1.2-basic` and requires a language tag.
The reader defaults to the RDF 1.2 grammar. Select
`Config::with_syntax(Syntax::Rdf11)` for RDF 1.1 input. In that grammar,
`rdf:parseType="Triple"` produces an XML literal under the
[parseTypeOther rule](https://www.w3.org/TR/rdf-syntax-grammar/#parseTypeOtherPropertyElt).
The RDF 1.2 version and annotation attributes and the ITS direction metadata
have no special processing in RDF 1.1.

The reader supports the nested-node `rdf:parseType="Triple"` syntax in the
pinned RDF 1.2 fixtures. Under `rdf:version="1.2"`, the innermost graph must
contain one distinct triple, which becomes the property object without
asserting the inner triple. A version that does not enable triple terms
ignores these properties. The reader recognizes `rdf:annotation` and `rdf:annotationNodeID` on property
elements and emits an `rdf:reifies` triple alongside each annotated assertion.
It recognizes those attributes even without an explicit version declaration,
as exercised by the pinned RDF 1.2 tests. The reader accepts Unicode XML local names. Unsupported constructs return an error. Use a distinct blank-node scope for each document. If parsing fails,
triples already pulled remain with the caller, and the reader then yields
`Error::Failed`. Use a transactional consumer for atomic ingestion.
The reader does not resume a read whose pending `next_triple` future was
dropped while it awaited input. The next call then returns
`Error::Interrupted` instead of continuing silently, and later calls return
`Error::Failed`.
The writer streams: it holds at most one open node element and one bounded
fragment, and awaits the Tokio sink before accepting another triple.
Consecutive triples about one subject share a node element, which is a typed
node element when the subject's first triple is its `rdf:type`. Plain
`xsd:string` literals become property attributes while the node's start tag
is still open, once per predicate and up to 16 per node; other objects become
property elements. Only consecutive triples are grouped, so output size
depends on input order but memory does not. The writer writes a valid empty
document on finish. It encodes scoped blank identifiers without a document
map and reports unsupported RDF terms or predicate names before emitting the
fragment. Element and attribute names come from
[`iri-namespace`](https://crates.io/crates/iri-namespace) QName splits, with
each node's namespace declared on its element; a predicate without an XML
element name is a typed `WriteError::UnwritablePredicate`. Cancellation or
an I/O error stops the writer because the sink may already contain partial
XML.

`Writer::new` produces RDF 1.1 output. `Writer::new_rdf12` emits RDF 1.2
and ITS version declarations and writes directional literals with
`xml:lang` and `its:dir`. The reader round-trip test verifies that both
language and direction survive. The RDF 1.2 writer also emits nested-node `rdf:parseType="Triple"` syntax
using the same grammar as the pinned reader fixtures. It allows up to 30
nested triple terms so its output fits the default reader depth budget.

The reader identifies RDF/XML syntax by the expanded IRI of a node,
property, or attribute, independent of the namespace and local-name split.
It expands `rdf:li` to numbered RDF container predicates with a counter
scoped to the containing node. RDF 1.2 reserves `rdf:version` for syntax.
The RDF 1.1 reader and writer support it as an ordinary predicate. The [W3C qualification inventory](tests/w3c/SOURCE.md)
records 197 executed manifest entries across RDF 1.1 and the RDF 1.2
additions. The same 197 entries also pass at the later W3C fixture revision
with exclusive canonical serialization enabled, including four revised
XML-literal graph expectations.

```rust
use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use rdf_xml_codec::{Config, Error, RdfXmlReader};
use tokio::io::AsyncRead;

async fn print_triples(source: impl AsyncRead + Unpin) -> Result<(), Error> {

    let config = Config::new(
        Iri::parse_owned("urn:scope".to_owned()).unwrap(),
        Iri::parse_owned("https://example.org/".to_owned()).unwrap(),
        NonZeroUsize::new(64 * 1024 * 1024).unwrap(),
    );
    let mut reader = RdfXmlReader::new(source, config);
    while let Some(triple) = reader.next_triple().await? {
        println!("{triple:?}");
    }
    Ok(())
}
```

## Standards and conformance targets

Read and write [RDF/XML 1.1](https://www.w3.org/TR/rdf-syntax-grammar/) and [RDF/XML 1.2](https://www.w3.org/TR/rdf12-xml/).

The shared RDF stack targets full [RDF 1.1](https://www.w3.org/TR/rdf11-concepts/) and
[RDF 1.2](https://www.w3.org/TR/rdf12-concepts/) support. Each RDF codec will
track applicable syntax, processing and round-trip evidence separately by
revision. Use pinned specification snapshots and official test suites, and
record draft revisions and unsupported cases explicitly. OWL codecs and
validators follow their OWL 2 specifications. The mapper owns conversion
between OWL structural values and RDF graphs.

These are implementation targets. Conformance will be reported with test evidence.

## Related projects

- [rdf-line-codec](https://github.com/legra-ai/rdf-line-codec)
- [rdf-turtle-codec](https://github.com/legra-ai/rdf-turtle-codec)
- [rdf-jsonld-codec](https://github.com/legra-ai/rdf-jsonld-codec)
- [rdf-rdfa-codec](https://github.com/legra-ai/rdf-rdfa-codec)
- [owl-functional-codec](https://github.com/legra-ai/owl-functional-codec)
- [owl-xml-codec](https://github.com/legra-ai/owl-xml-codec)
- [owl-manchester-codec](https://github.com/legra-ai/owl-manchester-codec)
- [owl-rdf-mapping](https://github.com/legra-ai/owl-rdf-mapping)
- [owl-profile-validator](https://github.com/legra-ai/owl-profile-validator)

See the [OWL ecosystem map](https://github.com/legra-ai/owl-structural-model/blob/main/ECOSYSTEM.md).

Node element `rdf:ID` accepts XML NCNames, resolves them against the
fragment-free base, and checks uniqueness across the document. The document
byte budget also bounds the sum of retained resolved ID bytes. Property
element `rdf:ID` uses the same ID registry and emits the four RDF 1.1
statement reification triples alongside the asserted property triple.
