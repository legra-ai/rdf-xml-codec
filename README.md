# rdf-xml-codec

Streaming Rust reader and writer for a subset of RDF/XML.

`RdfXmlReader` pulls shared `rdf-structural-model` triples from a Tokio
`AsyncRead`, one per `next_triple().await`. It reads the next XML event only
when the caller pulls and no completed triple is pending, reads ahead at most
one input buffer (4 KiB by default, see [Memory](#memory)), and requires a
document byte budget. Separate configurable XML event and
decoded literal limits default to 128 KiB and 1 MiB. The configurable XML
element depth limit defaults to 64. The reader supports XML 1.0
documents, in UTF-8 and [other encodings](#encodings), with an `rdf:RDF` wrapper or one standalone node. It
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

A `<!DOCTYPE>` before the document element may declare entities
(`<!ENTITY owl "http://www.w3.org/2002/07/owl#">`), as OWL
RDF/XML documents commonly do. Their references expand in namespace
declarations, attribute values, property text and XML literals. Nothing
external is ever fetched. The declarations count as XML 1.0 says:

| In the DOCTYPE | What the reader does |
|---|---|
| Entity with text | expands it, with the references in it; the first declaration of a name counts |
| Entity with markup in its text | refuses a reference to it |
| External entity | refuses a reference to it (`Error::ExternalEntity`) |
| External DTD (`SYSTEM`, `PUBLIC`) | does not read it, so its attribute defaults are not applied; a reference to an entity that the document does not declare itself is `Error::ExternalSubset` |
| Parameter entity | does not read it; entity declarations after a reference to it (`%x;`) do not count, unless the document is `standalone="yes"`, and a default or a type of an attribute after it is refused |
| `<!ATTLIST>` | adds the defaults to the elements, and normalizes the spaces of attributes that are not `CDATA` |
| `<!ELEMENT>`, `<!NOTATION>`, comments, processing instructions | passes them; it does not validate |

Expansion is bounded by fixed limits: reference chains deeper than 16
(`Error::EntityDepthLimit`) and more than 1 MiB of expanded replacement
text or attribute defaults per document (`Error::EntityExpansionLimit`) are refused, which stops
exponential expansion attacks. References and attribute defaults may add 8 MiB to a document, plus 32
bytes for each byte read so far; a document that grows more is refused with the
same error, so a small file cannot become gigabytes. The expanded attribute bytes of one start
tag, with its defaults, also count against the XML event budget before expansion. Entities
that refer to themselves are refused.

The content of `rdf:parseType="Literal"`, and of a `parseType` that RDF/XML does not know, becomes an
`rdf:XMLLiteral`. Its text is [exclusive canonical XML](https://www.w3.org/TR/2002/REC-xml-exc-c14n-20020718/)
with comments and an empty prefix list, as RDF/XML of 2004 asks for and the W3C tests expect:

- An element declares the namespaces that its name and the names of its attributes use, unless an element
  around it in the literal has done so. Attributes are sorted.
- A reference gives its character (`&#x41;` is `A`) or the text of its entity, and a CDATA section gives
  escaped text. Only `&`, `<`, `>` and a carriage return are written as references in text.
- `<b/>` is `<b></b>`. Comments and processing instructions stay. An `xml:lang` or `xml:base` around the
  literal is not in it.

So the same XML has the same text in every document: `<img src="a" alt="b"/>` and `<img alt="b" src="a"></img>` are
one literal. What the literal loses is a prefix that it only uses in a value, such as `match="h:br"` in XSLT. For such
documents, `Config::with_xml_literals(XmlLiteralMode::PreserveNamespaces)` adds all namespaces in scope to the outer
elements, and keeps the order of attributes. The [RDF 1.1 text](https://www.w3.org/TR/rdf11-xml/#parseTypeLiteralPropertyElt)
about this is informative and allows both.

The text is written while the literal is read, within the literal budget. An element outside another repeats its
declarations, so many small elements in a row with a long namespace name give a longer text than the source.
`Error::XmlLiteralLimit` says where the literal starts if it does not fit.
The text of a literal with an explicit `rdf:datatype` stays as it is.
A namespace name in an XML literal may be an IRI with characters outside ASCII, or a relative one.
It is read and written as it is, but the value space of `rdf:XMLLiteral` admits absolute
URI references only, so a reasoner may report such a literal as ill-typed.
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
asserting the inner triple. Under a version that does not enable triple terms
the reader leaves these properties out, and [tells so](#losses). The reader recognizes `rdf:annotation` and `rdf:annotationNodeID` on property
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
each node's namespace declared on its element. `Writer::with_prefixes`
declares the caller's prefixes on the document element instead and names
types and properties under them (`<owl:Class>` rather than
`<n:Class xmlns:n="…">`). A predicate without an XML
element name is a typed `WriteError::UnwritablePredicate`. Every write method
takes a reference to a structural triple or term, or a `TripleView`,
`SubjectView`, `ObjectView` or `IriView` of text that the caller holds, such
as the terms of a store, without an owned copy. Cancellation or
an I/O error stops the writer because the sink may already contain partial
XML.

`RdfXmlEncoder` is the encoder inside the writer. It appends the same text to a
`Vec` of the caller and does no I/O. Several of them can write one document in
pieces: `encode_start` and `encode_end` write its tags once, and what an
encoder wrote up to `finish` is complete, so the pieces can follow one another
in any order.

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
additions. They pass at the later W3C fixture revision without settings, and at
the first one with `XmlLiteralMode::PreserveNamespaces`: four expectations with XML
literals differ.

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

An absolute IRI is kept as written, also when it has dot segments: RDF compares
IRIs by their characters. When the base IRI is not known, use `Config::without_base`. A relative
reference is then refused with `Error::RelativeIri`, which has the reference,
unless the document sets `xml:base` around it.

## Losses

The rules of RDF/XML leave some parts of a right document out of its triples without
an error. `RdfXmlReader::next_loss` tells of each one: its kind, its text (up to 256
bytes of it) and the byte offset and line of the tag that has it.

| `LossKind` | The document has |
| --- | --- |
| `TripleTerm` | a property with `rdf:parseType="Triple"` where `rdf:version` is not `1.2`; the property is left out with all that is in it |
| `Direction` | an `its:dir` where `rdf:version` is neither `1.2` nor `1.2-basic`, or an older `rdf:version` inside an element with a direction |
| `DirectionWithoutLanguage` | an `its:dir` on the element of a literal that has no language tag; one further out does not count |
| `LanguageOfTypedLiteral` | an `xml:lang` on an element with `rdf:datatype`, or on an XML literal; one further out does not count |
| `ReservedAttribute` | another attribute whose name starts with `xml`, such as `xml:id`, but not `xml:space` |

```rust
let triple = reader.next_triple().await?;
while let Some(lost) = reader.next_loss() {
    eprintln!("{}: {lost}", lost.position());
}
```

Ask after each triple and after the end or an error. A document without losses costs
nothing more. At most 128 losses wait until the caller asks, and
`RdfXmlReader::unreported_losses` counts those that did not fit.
`RdfXmlReader::losses_of` has the exact number of each kind, also for a caller that never
asks for them one by one. Comments and processing instructions are counted
[apart](#beside-the-triples), and an external DTD is [not read](#rdf-xml-codec).

## Encodings

> **Text that is already decoded.** `RdfXmlReader::new` takes the bytes of the
> document as they were stored or sent. For a `String` or `&str`, use
> `RdfXmlReader::from_text(text, config)`; for a stream of decoded text, use
> `config.with_encoding(CharacterEncoding::UTF_8)`. The XML declaration of such
> text still names the old encoding. `RdfXmlReader::new(text.as_bytes(), config)`
> would decode it a second time and give wrong characters without an error: with
> `encoding="ISO-8859-1"`, `é` becomes `Ã©`.

The encoding is the one of the byte order mark, else the one that the caller
gives, else the one that the XML declaration names, else UTF-8
([RFC 7303](https://www.rfc-editor.org/rfc/rfc7303#section-3)). For the `charset`
of an HTTP `Content-Type`:

```rust
use rdf_xml_codec::{CharacterEncoding, Config, EncodingError};

fn with_charset(config: Config, charset: &str) -> Result<Config, EncodingError> {
    // An unknown name is refused here, before the document is read.
    let encoding: CharacterEncoding = charset.parse()?;
    Ok(config.with_encoding(encoding))
}
```

| Name | What the reader does |
|---|---|
| `UTF-8` | reads the bytes in place, without a copy |
| `UTF-16`, `UTF-16LE`, `UTF-16BE` | needs a byte order mark, an XML declaration that names it, or the caller's word |
| `US-ASCII` | refuses every other byte |
| `ISO-8859-1` | reads the real one, as XML and IANA define it: the bytes 80 to 9F are control characters, not the quotes and dashes of `windows-1252` |
| `windows-1252`, the other parts of ISO-8859, `GB18030`, `Shift_JIS` and all else that [`xml-input`](https://crates.io/crates/xml-input) lists | reads it |
| `ISO-2022-JP`, UTF-32, UTF-7, EBCDIC and unknown names | refuses the document (`EncodingError::Unsupported`) |

A name in the XML declaration that the byte order mark or the first bytes
contradict is `EncodingError::Contradiction`, unless the caller gave the
encoding: then the name is not looked at. Bytes that are wrong in the encoding are
`EncodingError::Malformed`, with the place of the first one.

After reading, and also after an error, `RdfXmlReader::encoding` tells the
encoding in which the document was read, and `RdfXmlReader::declared_encoding`
the name in its XML declaration, also where that did not count. A program that
writes the document again in UTF-8 can warn with them: an editor that has the
file open in another encoding may save it in that one, and then the new
declaration is wrong.

```rust
use rdf_xml_codec::{CharacterEncoding, RdfXmlReader};
use tokio::io::AsyncRead;

fn warning(reader: &RdfXmlReader<impl AsyncRead + Unpin>) -> Option<String> {
    // Also for text that an editor passed on, which is read as UTF-8.
    if let Some(name) = reader.declared_encoding()
        && name.parse::<CharacterEncoding>() != Ok(CharacterEncoding::UTF_8)
    {
        return Some(format!("The file said it is in {name}; save it as UTF-8."));
    }
    let encoding = reader.encoding()?;
    (encoding != CharacterEncoding::UTF_8)
        .then(|| format!("The file was in {encoding}; save it as UTF-8."))
}
```

The document is decoded as it is read, in the input buffer. Besides that, the
reader keeps what its first read had after the XML declaration until it is
decoded, at most one input buffer. Limits on events and literals count the text
in UTF-8; the document byte budget counts the bytes of the source. So do the byte
offsets of positions. They are exact, except in GB2312, GBK, GB18030 and EUC-JP:
there every character outside ASCII counts as two bytes, or four beyond U+FFFF, so
the offset is off after one of the rare characters with another length. The place
in `EncodingError::Malformed` and all line numbers are always exact.

## Whole documents in one layout

The feature `document-writer` adds two writers of whole documents. Each writes
the same bytes for the same graph, whatever the order of its statements, so
that a change to an ontology is a small diff. They take the ordered subjects of
[`rdf-canonical-form`](https://crates.io/crates/rdf-canonical-form).

`Form1Writer` writes
[canonical form 1](https://legra-ai.github.io/rdf-turtle-codec/docs/deterministic-serialization/):

```xml
<?xml version="1.0" encoding="UTF-8"?>
<rdf:RDF
    xmlns:ex="http://example.org/"
    xmlns:owl="http://www.w3.org/2002/07/owl#"
    xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"
    xmlns:rdfs="http://www.w3.org/2000/01/rdf-schema#">

    <owl:Class rdf:about="http://example.org/Account">
        <rdfs:subClassOf rdf:resource="http://example.org/Agreement"/>
        <rdfs:subClassOf>
            <owl:Restriction>
                <owl:onProperty rdf:resource="http://example.org/hasHolder"/>
                <owl:someValuesFrom rdf:resource="http://example.org/Party"/>
            </owl:Restriction>
        </rdfs:subClassOf>
        <rdfs:label xml:lang="en">account</rdfs:label>
    </owl:Class>

</rdf:RDF>
```

- Only element names have a prefix, and only the prefixes in use are declared.
  `Form1Writer::namespaces` tells which ones a statement needs.
- An individual is an `owl:NamedIndividual` element. For any other subject, the
  first type that XML can use as a name is the element. The other types are
  `rdf:type` properties.
- A blank node that is used twice has an `rdf:nodeID` made from its content.
- No literal changes. What RDF/XML cannot say, such as a property that ends in
  `/1`, is a `Form1Error`.
- Characters that nobody sees, or that change how the text around them is shown,
  are written as numbers in text and attributes, such as `&#x200B;` for the
  zero-width space, so that they cannot hide a difference between two documents.
  The list is [`InvisibleCharacters`](https://legra-ai.github.io/rdf-canonical-form/invisible/)
  of rdf-canonical-form. Tab and line feed stay as they are, and so do comments
  and the names of elements, where XML has no numbers.
- Comments stay with what they belong to if you read them with
  `RdfXmlReader::with_comments` and give them to the `OrderingStage`.
  `Form1StartComments` and `Form1Writer::comment_at_end` are for those of the
  document itself. A comment on the type that names an element goes above the
  element. What XML cannot hold, such as `--`, is a `Form1Error`.
- `rdf:parseType="Collection"` has no place for a literal. The cells of a list
  with literals are written with `rdf:first` and `rdf:rest`.

`DocumentWriter` writes the layout of the EDM Council's
[rdf-toolkit](https://github.com/edmcouncil/rdf-toolkit) 2.0 with the options
that FIBO uses: an entity and a namespace declaration for each prefix, and
blank nodes nested where they are used.

- `PropertyNamespaces` and `DocumentPrefixes` collect the prefixes: those of
  the source (`Config::with_declared_prefixes`) and those the layout adds.
- What rdf-toolkit would change or leave out is a `DocumentError`.
- `rdf:parseType="Literal"` is written as an escaped `rdf:XMLLiteral`. By
  default the reader gives it the namespaces that rdf-toolkit writes in it.
  rdf-toolkit keeps the source's order of attributes and drops
  comments there; this crate does neither.

`NOTICE.md` has the licence of rdf-toolkit.

## Beside the triples

- `RdfXmlReader::lend_triple` lends the next triple instead of giving it. The
  terms stay in the reader until the next pull, for a consumer that copies them
  into its own store, and most triples then take fewer allocations.
- `RdfXmlReader::blank_node_origin` tells whether the document labelled a blank
  node (`rdf:nodeID`) or its syntax implied it: a node element without
  identifier, `rdf:parseType="Resource"`, a collection cell and so on. An implied
  node gets a label such as `_-1`, which every RDF syntax can write. The labels of
  the document stay as they are, with two exceptions. One that starts with `_-` gets
  `_-d` in front, so it never meets the label of an implied node. One that ends with
  a dot is written in hexadecimal (`a.` is `_-x612e`), because Turtle and N-Triples
  don't allow that dot. A program that must give the same file again when it reads
  its own output doesn't keep the labels of implied nodes, but numbers them itself:
  see `BlankNodeLabel` in `rdf-structural-model`.
- `RdfXmlReader::datatype_origin` tells whether the document gave the datatype of
  the last triple's literal with `rdf:datatype`, or its syntax implied it. RDF
  counts a plain string and one of type `xsd:string` as one term, so the triple
  cannot tell. `LentTriple::datatype_origin` answers the same.
- `RdfXmlReader::omissions` counts the comments and processing instructions that
  are not in the graph, and tells where the first one is, so that a program can
  warn before it writes a document without them. With the feature
  `document-writer`, `RdfXmlReader::with_comments` keeps the comments and tells
  what each one belongs to.
- `RdfXmlReader::declared_prefixes` lists the namespace prefixes of the document,
  each with its first binding, for a caller that writes them again. Ask for it
  with `Config::with_declared_prefixes`, which also sets how many bytes they may
  take. `RdfXmlReader::prefix_declarations` lists every distinct pair of prefix
  and namespace instead, so also the later namespaces of a prefix that the
  document binds again.
- `RdfXmlReader::node_ordinal` numbers the top-level node elements. All triples of
  what is nested in one have its number, so a program that keeps nodes without a
  name together with what they describe knows when it has seen all of one.
  `LentTriple::node_ordinal` answers the same.
- `RdfXmlReader::position` is the byte offset and line of the XML event that
  completed the triple returned last, for a program that itself refuses a triple
  the grammar allows. It is worked out on request, so reading costs nothing more.
- `RdfXmlReader::error_position` is the byte offset and line of the XML event at
  which reading failed. It does not depend on how the input was divided into
  reads.
- `Writer::preserving_blank_node_labels` writes the labels of one scope as they
  are, instead of encoding scope and label. The caller vouches that each names
  one node, and the writer refuses a node of another scope and a label that is
  not an XML `NCName`.
- `Writer::begin_anonymous` writes a statement whose object is an anonymous node,
  nested in its property as `rdf:parseType="Resource"`. `write_property` and
  `begin_nested_anonymous` add its properties one at a time and `end_anonymous`
  ends it. The writer holds one element name for each open node, however many
  properties the node has.
- `Writer::with_nesting_limit` sets how deep triple terms and anonymous nodes may
  nest. The default is 30.
- `Writer::flush` flushes the sink between statements. The newest node element
  stays open.

## As a format for any program

A loader or a validator that takes any `OntologyFormat` of `owl-structural-model`
needs no codec of its own. With the feature `format`, `RdfXmlFormat` gives the triples of
RDF/XML documents, and `RdfFormat` of `owl-rdf-mapping` makes an ontology of them:

```toml
rdf-xml-codec = { version = "0.0", features = ["format"] }
```

This crate depends on no mapping to OWL. An error has its line, and the error of
this crate as its cause. One of the kind `Limit` is about a valid document that needs
more room, and one of the kind `Source` about the bytes that could not be read.
`PassedOver::rdf_xml_losses` has the number of [losses](#losses), and what and where the
first one is.

## Memory

`Config::with_memory_budget` sets how many bytes the reader may hold in its
two working buffers: the input buffer, and a cache of expanded element and
attribute names. The budget changes speed and memory, never which triples are
read or when one is returned: a triple is returned as soon as its bytes have
arrived, whatever the size of the buffer.

```rust
use rdf_xml_codec::{Config, MemoryBudget, MemoryBudgetError};

fn frugal(config: Config) -> Result<Config, MemoryBudgetError> {
    config.with_memory_budget(MemoryBudget::new(4 * 1024))
}
```

`MemoryBudget`, `MemoryBudgetError` and `LengthHint` come from
[`memory-budget`](https://docs.rs/memory-budget/latest/memory_budget/reader/),
which the other codecs share. The smallest budget,
`Config::MINIMUM_MEMORY_BUDGET`, is 512 bytes: a 512-byte input
buffer and no name cache. Less is refused with `MemoryBudgetError`. Above it,
names get up to two thirds of the budget and at most 8 KiB, and the input
buffer gets the rest. The default is 12 KiB: a 4 KiB input buffer and up to
8 KiB of names. The cache fills only as a document uses distinct names. An
input buffer larger than 4 KiB starts at 4 KiB and doubles only while reads
fill it, so a slow source never pays for a large budget.

Time relative to the default, and peak heap, on the 14 MB benchmark document
(median over four hosted runner CPUs; 13 distinct names):

| Budget | Time, in memory | Time, `tokio::fs` | Peak heap, in memory | Peak heap, `tokio::fs` |
| ---: | ---: | ---: | ---: | ---: |
| 512 B | 1.42 | 3.94 | 3.1 KB | 4.0 KB |
| 1 KiB | 1.38 | 3.91 | 3.6 KB | 4.5 KB |
| 2 KiB | 1.18 | 3.07 | 4.6 KB | 5.6 KB |
| 4 KiB | 1.01 | 1.73 | 6.1 KB | 7.9 KB |
| 8 KiB | 1.00 | 1.19 | 7.5 KB | 10.6 KB |
| 12 KiB (default) | 1.00 | 1.00 | 8.9 KB | 13.2 KB |
| 16 KiB | 1.00 | 0.81 | 13.0 KB | 21.4 KB |
| 32 KiB | 1.00 | 0.67 | 29.3 KB | 62.4 KB |
| 64 KiB | 1.00 | 0.63 | 62.1 KB | 127.9 KB |
| `rio_xml` | 1.05 | | 3.7 KB | |

In memory, a larger input buffer gains nothing and the name cache is worth
about 40 %. Every read of a `tokio::fs::File` is a round trip to another
thread, so there a larger buffer pays. `cargo bench --bench comparison` has a
row for both ends: there the default takes 8 to 16 % less time than `rio_xml`
with 2.4 times its peak heap, and the 512-byte budget 26 to 31 % more time
with 16 % less heap.

### What the budget does not cover

The budget is not a cap on the reader's heap. These parts depend on the
document and come on top of it:

| Memory | Limit |
| --- | --- |
| An XML event (tag, text, comment, DOCTYPE) longer than the input buffer, which grows by doubling to hold it and returns to its planned size once two reads in a row no longer need more | `with_state_limits`, 128 KiB per event by default |
| The decoded attributes of the current start tag | the same event limit, after entity expansion |
| Literal text and XML literals being collected | `with_state_limits`, 1 MiB per literal by default |
| State of the open elements: names, subjects, predicates, contexts, namespace declarations, triple terms | `with_nested_text_limit` for all their text, IRIs in full, by default 4 MiB or 32 events; `with_max_depth`, 64 elements by default; `with_triple_nesting_limit`, 128 triple terms by default |
| A single IRI | the event budget; `with_resolved_iri_limit` for one that a prefix or the base makes longer than it is written |
| Entity declarations | 1 MiB of expanded text per document, fixed |
| All `rdf:ID` values seen | their bytes: `with_max_id_bytes`, by default the document byte budget; the set itself adds 80 bytes or more per ID, which are not counted |
| The declared prefixes, when asked for | `with_declared_prefixes` |
| Up to four scheduled results, four language contexts, the last datatype | fixed counts; no IRI is longer than the event limit, also after it is resolved or its prefix is expanded |
| Constant terms and the configured scope and base | constant, under 1 KiB |

Growing a buffer can briefly hold the old and the new allocation. The source
has its own memory: `tokio::fs::File` buffers as much as the reader asks for,
which doubles the cost of the input buffer. Returned triples belong to the
caller.

On the benchmark document, everything outside the budget takes about 2.6 KB.

### Many files

`RdfXmlReader::into_buffers` drops the source and all state of its document
and returns its `ReaderBuffers`; `RdfXmlReader::with_buffers` reads another
document in them. Expanded names are kept, and reused where the next document
binds the prefix to the same namespace. Nothing else carries over, also when
the earlier document failed or was abandoned. `Config::with_length_hint`
passes a file's expected length: a small file then gets a buffer of its own
size and a large one the full budget at once. A wrong hint changes no result.

```rust
use rdf_xml_codec::{Config, Error, LengthHint, RdfXmlReader, ReaderBuffers};
use tokio::fs::File;

async fn count(files: Vec<(File, u64)>, config: &Config) -> Result<usize, Error> {
    let mut buffers = ReaderBuffers::new();
    let mut triples = 0;
    for (file, length) in files {
        let config = config.clone().with_length_hint(LengthHint::new(length));
        let mut reader = RdfXmlReader::with_buffers(file, config, buffers);
        while reader.next_triple().await?.is_some() {
            triples += 1;
        }
        buffers = reader.into_buffers();
    }
    Ok(triples)
}
```

Reuse lowers the cost of opening a reader, up
to the first triple, from 4.1 to 2.6 µs and from 48 to 21 allocations, and the
time for a whole document of 1 to 8 KB in memory by about 13 %.
`cargo bench --bench many_files` reads 10 000 such files, and the same files
with one of 255 MB (best of 5, AMD EPYC 7763, milliseconds):

| | 10 000 tiny, 1 worker | 4 workers | With the huge file, 1 worker | 4 workers |
| --- | ---: | ---: | ---: | ---: |
| New reader per file | 1284 | 466 | 4969 | 3843 |
| Reused buffers | 1208 | 436 | 4738 | 3914 |
| Reused, 64 KiB budget | 1095 | 404 | 3357 | 2578 |
| Reused, 64 KiB budget, length hint | 1096 | 407 | 3308 | 2589 |
| The same, tiny files through one `tokio::fs::read` | 722 | 308 | 2934 | 2501 |
| `rio_xml`, blocking `std::fs` | 500 | 384 | 3016 | 2895 |

With one worker, `rio_xml` reads tiny files faster, because it blocks its
thread where `tokio::fs` hands each call to another one. Reading a file that
is known to be small with one `tokio::fs::read`, and parsing it from memory,
saves most of those calls. The hint saves memory rather than time; it is not
worth an extra `metadata` call per file.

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
