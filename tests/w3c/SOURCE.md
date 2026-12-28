# W3C RDF/XML qualification inputs

The W3C RDF Tests repository is pinned at commit
[a5296579b3d5f1d88d58a63133abe2f8032cb5e1](https://github.com/w3c/rdf-tests/tree/a5296579b3d5f1d88d58a63133abe2f8032cb5e1).
The fixture files are unmodified. Their distribution terms are in [LICENSE.md](LICENSE.md).
The RDF 1.1 directory reproduces the upstream RDF/XML suite without its
generated reports. The RDF 1.2 directory reproduces its evaluation
submanifest. The RDF 1.2 umbrella manifest also includes the RDF 1.1 suite.

The runner follows the declared manifest lists. Positive results are compared
as RDF sets up to blank-node renaming using the pinned test-only comparison
library. The input document IRI supplies the base. An unsupported error
does not pass a positive or negative test. Neither a failed fixture read nor
an unknown manifest entry is silently skipped.

The checked-in TSVs record this implementation's exact outcomes. Review
any changed row when extending the implementation. Dedicated regressions also compare the official container member, standalone
node document, reserved XML attribute, and anonymous RDF container cases
against their expected graphs.

| Suite | Entries | Graph matches | Expected rejections | Unsupported | Unexpected rejections |
| -- | --: | --: | --: | --: | --: |
| RDF 1.1 | 166 | 126 | 40 | 0 | 0 |
| RDF 1.2 additions | 31 | 29 | 2 | 0 | 0 |

There are no graph mismatches or unexpected acceptances at this baseline.

## Exclusive canonical XML literals

The reader also runs all 197 cases using the later W3C revision
[5a757a566e106f930935714f77ed818a96070d16](https://github.com/w3c/rdf-tests/tree/5a757a566e106f930935714f77ed818a96070d16).
An archive comparison covered all 372 files in the two original fixture
directories. The overlay contains the five files whose bytes differ.
The RDF 1.2 evaluation manifest has metadata edits. The remaining four
files change XML-literal lexical values in RDF 1.1 `xml-canon-test001` and
`xml-canon-test002`, and RDF 1.2 `rdf12-xml-an-13` and `rdf12-xml-an-14`.
All four expected graphs omit the unused inherited namespace declarations,
including inside reified objects and triple terms.

With `XmlLiteralMode::PreserveNamespaces` the later fixture set has exactly those four
graph mismatches. With exclusive canonical text, the default, the RDF 1.1
suite has 126 matches and 40 expected rejections. The RDF 1.2 suite has
29 matches and two expected rejections.

The lexical serialization guidance in [RDF/XML 1.1 §7.2.17](https://www.w3.org/TR/rdf-syntax-grammar/#parseTypeLiteralPropertyElt)
and [RDF/XML 1.2 §6.2.17](https://www.w3.org/TR/2026/WD-rdf12-xml-20261210/#parseTypeLiteralPropertyElt)
is non-normative. This qualifies the four changed fixture lexical expectations
without using canonical text as XMLLiteral DOM identity.

The three tests of OWL 2 with XML literals, `WebOnt-miscellaneous-202` to `-204`,
and texts of libxml2 for some 330 literals are in `tests/xml_literals.rs`.

## RDF 1.2 draft comparison

The writer's directional-literal regression follows the 10 December 2026
Working Draft. It checks the RDF version declaration, the ITS version
declaration, and the preserved language and direction after reading the
output. This behavior follows [section 2.8](https://www.w3.org/TR/2026/WD-rdf12-xml-20261210/#section-syntax-direction).

The pinned triple-term inputs place a node element inside
`rdf:parseType="Triple"`. [Example 22](https://www.w3.org/TR/2026/WD-rdf12-xml-20261210/#section-Syntax-triple-terms)
uses that form. [Section 6.2.19](https://www.w3.org/TR/2026/WD-rdf12-xml-20261210/#parseTypeTriplePropertyElt)
instead names a property-element list and describes a synthetic enclosing node.
The reader tests qualify the pinned node-element form. A property-list form
defined by a later draft would need its own expected-graph fixtures.

The reader runner selects the document grammar for each manifest. The 166
RDF 1.1 cases use `Syntax::Rdf11`, and the 31 RDF 1.2 additions use
`Syntax::Rdf12`. Both grammar selections retain their checked-in outcomes.

## Writer qualification

The writer regression starts from each positive manifest's expected N-Triples
graph using the independent test parser. It constructs shared RDF terms,
writes them through the version-specific RDF/XML writer, and compares the
decoded output graph up to blank-node renaming. Both the older namespace-
preserving baseline and the later exclusive canonical baseline compare all
126 RDF 1.1 and 29 RDF 1.2 positive graphs, including exact XML literal lexical
terms in annotations and reification. The reader uses the matching grammar
and literal mode for each comparison. The negative fixtures exercise reader
syntax.
