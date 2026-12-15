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
| RDF 1.1 | 166 | 100 | 13 | 52 | 1 |
| RDF 1.2 additions | 31 | 0 | 0 | 31 | 0 |

There are no graph mismatches or unexpected acceptances at this baseline.
