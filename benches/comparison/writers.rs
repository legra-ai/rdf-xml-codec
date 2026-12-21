//! Every writer under comparison. Each serializes the triples its own
//! reader produced from the shared corpus, so no writer pays for a model
//! conversion inside the measured run.

use std::num::NonZeroUsize;

use rdf_structural_model::Triple;
use rdf_xml_codec::{Config, Writer};
use rio_api::formatter::TriplesFormatter as _;
use sophia_api::serializer::TripleSerializer as _;
use tokio::runtime::Runtime;

use crate::readers::{Readers, SophiaTriple};
use crate::rio_terms::RioView;
use crate::sink::Sink;

/// The triples of the corpus in every writer's input model.
pub struct Writers {
    ours: Vec<Triple>,
    oxrdf: Vec<oxrdf::Triple>,
    oxixml: Vec<oxixml_model::Triple>,
    sophia: Vec<SophiaTriple>,
}

impl Writers {
    /// Our writer's output buffer capacity.
    const BUFFER: NonZeroUsize = NonZeroUsize::new(64 * 1024).expect("non-zero");

    /// Collects every input model with the matching reader.
    pub fn new(readers: &Readers<'_>) -> Self {
        let mut ours = Vec::new();
        readers.ours(Config::DEFAULT_MEMORY_BUDGET, |triple| ours.push(triple));
        let mut oxrdf = Vec::new();
        readers.oxrdfxml(|triple| oxrdf.push(triple));
        let mut oxixml = Vec::new();
        readers.oxixml(|triple| oxixml.push(triple));
        let mut sophia = Vec::new();
        readers.sophia(|triple| sophia.push(triple));
        Self {
            ours,
            oxixml,
            sophia,
            oxrdf,
        }
    }

    /// Triples every writer serializes.
    pub fn triples(&self) -> usize {
        self.ours.len()
    }

    /// Our async writer.
    pub fn ours(&self, runtime: &Runtime, sink: Sink) -> Sink {
        runtime.block_on(async {
            let mut writer = Writer::new(sink, Self::BUFFER);
            for triple in &self.ours {
                writer.write(triple).await.expect("writable triple");
            }
            writer.finish().await.expect("finished output")
        })
    }

    /// `oxrdfxml` through its Tokio writer.
    pub fn oxrdfxml(&self, runtime: &Runtime, sink: Sink) -> Sink {
        runtime.block_on(async {
            let mut writer = oxrdfxml::RdfXmlSerializer::new().for_tokio_async_writer(sink);
            for triple in &self.oxrdf {
                writer
                    .serialize_triple(triple)
                    .await
                    .expect("writable triple");
            }
            writer.finish().await.expect("finished output")
        })
    }

    /// `oxixml-rdfxml` through its Tokio writer.
    pub fn oxixml(&self, runtime: &Runtime, sink: Sink) -> Sink {
        runtime.block_on(async {
            let mut writer = oxixml_rdfxml::RdfXmlSerializer::new().for_tokio_async_writer(sink);
            for triple in &self.oxixml {
                writer
                    .serialize_triple(triple)
                    .await
                    .expect("writable triple");
            }
            writer.finish().await.expect("finished output")
        })
    }

    /// `rio_xml` through its formatter.
    pub fn rio(&self, sink: Sink) -> Sink {
        let mut formatter = rio_xml::RdfXmlFormatter::new(sink).expect("started output");
        for triple in &self.oxrdf {
            formatter
                .format(&RioView::new(triple).triple())
                .expect("writable triple");
        }
        formatter.finish().expect("finished output")
    }

    /// `sophia_xml` serializing a triple vector as a graph.
    pub fn sophia(&self, mut sink: Sink) -> Sink {
        sophia_xml::serializer::RdfXmlSerializer::new(&mut sink)
            .serialize_graph(&self.sophia)
            .expect("writable graph");
        sink
    }
}
