//! Every reader under comparison, each fed the same catalogue document.

use std::hint::black_box;
use std::io::Cursor;
use std::pin::pin;

use futures::StreamExt as _;

use oxiri::Iri as RioIri;
use rdf_reader_rdfxml::RdfxmlReader;
use rdf_structural_model::Triple;
use rdf_xml_codec::{MemoryBudget, RdfXmlReader};
use rio_api::parser::TriplesParser as _;
use sophia_api::parser::TripleParser as _;
use sophia_api::source::TripleSource as _;
use sophia_api::term::{SimpleTerm, Term};
use sophia_api::triple::Triple as _;
use sophia_iri::Iri as SophiaIri;
use tokio::runtime::Runtime;

use crate::corpus::{BASE, Corpus};

/// A sophia triple with owned terms.
pub type SophiaTriple = [SimpleTerm<'static>; 3];

/// Runs readers over one corpus on one current-thread runtime.
pub struct Readers<'a> {
    corpus: &'a Corpus,
    runtime: &'a Runtime,
}

impl<'a> Readers<'a> {
    /// Readers over `corpus`, driven by `runtime`.
    pub fn new(corpus: &'a Corpus, runtime: &'a Runtime) -> Self {
        Self { corpus, runtime }
    }

    /// Our async pull reader with a memory budget.
    pub fn ours(&self, budget: MemoryBudget, mut on: impl FnMut(Triple)) {
        let config = self
            .corpus
            .config()
            .with_memory_budget(budget)
            .expect("a budget the reader accepts");
        self.runtime.block_on(async {
            let mut reader = RdfXmlReader::new(self.corpus.text(), config);
            while let Some(triple) = reader.next_triple().await.expect("valid RDF/XML") {
                on(triple);
            }
        });
    }

    /// `oxrdfxml` through its Tokio reader.
    pub fn oxrdfxml(&self, mut on: impl FnMut(oxrdf::Triple)) {
        self.runtime.block_on(async {
            let mut parser = oxrdfxml::RdfXmlParser::new()
                .with_base_iri(BASE)
                .expect("valid base")
                .for_tokio_async_reader(self.corpus.text());
            while let Some(triple) = parser.next().await {
                on(triple.expect("valid RDF/XML"));
            }
        });
    }

    /// `oxixml-rdfxml` through its Tokio reader.
    pub fn oxixml(&self, mut on: impl FnMut(oxixml_model::Triple)) {
        self.runtime.block_on(async {
            let mut parser = oxixml_rdfxml::RdfXmlParser::new()
                .with_base_iri(BASE)
                .expect("valid base")
                .for_tokio_async_reader(self.corpus.text());
            while let Some(triple) = parser.next().await {
                on(triple.expect("valid RDF/XML"));
            }
        });
    }

    /// The RDF.rs `rdf-reader-rdfxml` stream.
    pub fn rdf_rs(&self) -> usize {
        let input = Cursor::new(self.corpus.shared());
        self.runtime.block_on(async {
            let mut stream = pin!(RdfxmlReader::from(input).into_stream());
            let mut count = 0_usize;
            while let Some(triple) = stream.next().await {
                black_box(triple.expect("valid RDF/XML"));
                count += 1;
            }
            count
        })
    }

    /// `rio_xml` through its callback parser.
    pub fn rio(&self) -> usize {
        let base = RioIri::parse(BASE.to_owned()).expect("valid base");
        let mut parser = rio_xml::RdfXmlParser::new(self.corpus.text(), Some(base));
        let mut count = 0_usize;
        parser
            .parse_all(&mut |triple| {
                black_box(triple);
                count += 1;
                Ok::<_, rio_xml::RdfXmlError>(())
            })
            .expect("valid RDF/XML");
        count
    }

    /// `sophia_xml` through its triple source.
    pub fn sophia(&self, mut on: impl FnMut(SophiaTriple)) {
        let parser = sophia_xml::parser::RdfXmlParser {
            base: Some(SophiaIri::new(BASE.to_owned()).expect("valid base")),
        };
        parser
            .parse(self.corpus.text())
            .for_each_triple(|triple| {
                on(triple.to_spo().map(Term::into_term::<SimpleTerm<'static>>));
            })
            .expect("valid RDF/XML");
    }
}
