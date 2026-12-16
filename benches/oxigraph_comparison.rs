//! Compare RDF/XML reading and writing with the Oxigraph `oxrdfxml` crate.
//!
//! Both implementations process the same generated catalogue document. Before
//! the Criterion throughput runs, the harness prints the peak heap size each
//! implementation reaches while processing it once.

use std::alloc::{GlobalAlloc, Layout, System};
use std::convert::Infallible;
use std::fmt::Write as _;
use std::hint::black_box;
use std::num::NonZeroUsize;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Context, Poll};

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use iri_rfc3987::Iri;
use rdf_structural_model::Triple;
use rdf_xml_codec::{Config, Writer};
use tokio::io::AsyncWrite;
use tokio::runtime::{Builder, Runtime};

const BASE: &str = "https://example.org/catalogue";
const RECORDS: usize = 20_000;

/// Tracks live and peak heap bytes for the whole benchmark process.
struct PeakAllocator {
    live: AtomicUsize,
    peak: AtomicUsize,
}

impl PeakAllocator {
    fn reset(&self) -> usize {
        let live = self.live.load(Ordering::Relaxed);
        self.peak.store(live, Ordering::Relaxed);
        live
    }

    fn peak_since(&self, baseline: usize) -> usize {
        self.peak.load(Ordering::Relaxed).saturating_sub(baseline)
    }
}

// SAFETY: every call delegates to `System`; the counters do not affect layout.
unsafe impl GlobalAlloc for PeakAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: forwarded unchanged to the system allocator.
        let pointer = unsafe { System.alloc(layout) };
        if !pointer.is_null() {
            let live = self.live.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
            self.peak.fetch_max(live, Ordering::Relaxed);
        }
        pointer
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        // SAFETY: forwarded unchanged to the system allocator.
        unsafe { System.dealloc(pointer, layout) };
        self.live.fetch_sub(layout.size(), Ordering::Relaxed);
    }
}

#[global_allocator]
static ALLOCATOR: PeakAllocator = PeakAllocator {
    live: AtomicUsize::new(0),
    peak: AtomicUsize::new(0),
};

/// A product catalogue with typed nodes, language-tagged and datatyped
/// literals, resource references and nested blank nodes.
fn catalogue() -> Vec<u8> {
    let mut xml = String::from(concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
        "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"\n",
        "  xmlns:schema=\"http://schema.org/\"\n",
        "  xmlns:dc=\"http://purl.org/dc/terms/\"\n",
        "  xml:base=\"https://example.org/catalogue\">\n",
    ));
    for index in 0..RECORDS {
        write!(
            xml,
            concat!(
                "  <schema:Product rdf:about=\"#product-{index}\">\n",
                "    <schema:name xml:lang=\"en\">Product number {index}</schema:name>\n",
                "    <schema:name xml:lang=\"nl\">Product nummer {index}</schema:name>\n",
                "    <dc:identifier>SKU-{index:08}</dc:identifier>\n",
                "    <schema:description>A durable item &amp; its accessories, ",
                "catalogued as entry {index}.</schema:description>\n",
                "    <schema:manufacturer rdf:resource=\"#maker-{maker}\"/>\n",
                "    <schema:offers>\n",
                "      <schema:Offer>\n",
                "        <schema:price rdf:datatype=\"http://www.w3.org/2001/XMLSchema#decimal\">",
                "{price}.99</schema:price>\n",
                "        <schema:priceCurrency>EUR</schema:priceCurrency>\n",
                "      </schema:Offer>\n",
                "    </schema:offers>\n",
                "  </schema:Product>\n",
            ),
            index = index,
            maker = index % 97,
            price = index % 500,
        )
        .unwrap();
    }
    xml.push_str("</rdf:RDF>\n");
    xml.into_bytes()
}

/// An output that counts bytes without retaining them, so the peak heap
/// reflects the writer and not the serialized document.
#[derive(Default)]
struct CountingSink {
    bytes: usize,
}

impl AsyncWrite for CountingSink {
    fn poll_write(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buffer: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        self.bytes += buffer.len();
        Poll::Ready(Ok(buffer.len()))
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

fn runtime() -> Runtime {
    Builder::new_current_thread().build().unwrap()
}

fn config(input: &[u8]) -> Config {
    let iri = |value: &str| Iri::parse_owned(value.to_owned()).unwrap();
    Config::new(
        iri("urn:bench:scope"),
        iri(BASE),
        NonZeroUsize::new(input.len()).unwrap(),
    )
}

fn legra_read(runtime: &Runtime, input: &[u8], config: &Config) -> usize {
    runtime.block_on(async {
        let mut count = 0_usize;
        rdf_xml_codec::read(input, config, async |triple| {
            black_box(triple);
            count += 1;
            Ok::<_, Infallible>(())
        })
        .await
        .unwrap();
        count
    })
}

fn oxigraph_read_async(runtime: &Runtime, input: &[u8]) -> usize {
    runtime.block_on(async {
        let mut parser = oxrdfxml::RdfXmlParser::new()
            .with_base_iri(BASE)
            .unwrap()
            .for_tokio_async_reader(input);
        let mut count = 0_usize;
        while let Some(triple) = parser.next().await {
            black_box(triple.unwrap());
            count += 1;
        }
        count
    })
}

fn legra_write(runtime: &Runtime, triples: &[Triple]) -> usize {
    runtime.block_on(async {
        let mut writer = Writer::new(
            CountingSink::default(),
            NonZeroUsize::new(64 * 1024).unwrap(),
        );
        for triple in triples {
            writer.write(triple).await.unwrap();
        }
        writer.finish().await.unwrap().bytes
    })
}

fn oxigraph_write(runtime: &Runtime, triples: &[oxrdf::Triple]) -> usize {
    runtime.block_on(async {
        let mut serializer =
            oxrdfxml::RdfXmlSerializer::new().for_tokio_async_writer(CountingSink::default());
        for triple in triples {
            serializer.serialize_triple(triple).await.unwrap();
        }
        serializer.finish().await.unwrap().bytes
    })
}

fn report_peak(name: &str, run: impl FnOnce() -> usize) {
    let baseline = ALLOCATOR.reset();
    let items = black_box(run());
    let peak = ALLOCATOR.peak_since(baseline);
    println!("peak-heap {name}: {peak} bytes ({items} triples or output bytes)");
}

fn comparison(criterion: &mut Criterion) {
    let input = catalogue();
    let config = config(&input);
    let runtime = runtime();
    let mut legra_triples = Vec::new();
    runtime
        .block_on(rdf_xml_codec::read(
            input.as_slice(),
            &config,
            async |triple| {
                legra_triples.push(triple);
                Ok::<_, Infallible>(())
            },
        ))
        .unwrap();
    let oxigraph_triples = runtime.block_on(async {
        let mut parser = oxrdfxml::RdfXmlParser::new()
            .with_base_iri(BASE)
            .unwrap()
            .for_tokio_async_reader(input.as_slice());
        let mut triples = Vec::new();
        while let Some(triple) = parser.next().await {
            triples.push(triple.unwrap());
        }
        triples
    });
    assert_eq!(legra_triples.len(), oxigraph_triples.len());

    println!(
        "input: {} bytes, {} triples",
        input.len(),
        legra_triples.len()
    );
    report_peak("read/rdf-xml-codec", || {
        legra_read(&runtime, &input, &config)
    });
    report_peak("read/oxrdfxml-tokio", || {
        oxigraph_read_async(&runtime, &input)
    });
    report_peak("write/rdf-xml-codec", || {
        legra_write(&runtime, &legra_triples)
    });
    report_peak("write/oxrdfxml-tokio", || {
        oxigraph_write(&runtime, &oxigraph_triples)
    });

    let mut read = criterion.benchmark_group("read");
    read.throughput(Throughput::Bytes(input.len() as u64));
    read.sample_size(20);
    read.bench_function("rdf-xml-codec", |bench| {
        bench.iter(|| legra_read(&runtime, &input, &config));
    });
    read.bench_function("oxrdfxml-tokio", |bench| {
        bench.iter(|| oxigraph_read_async(&runtime, &input));
    });
    read.finish();

    let mut write = criterion.benchmark_group("write");
    write.throughput(Throughput::Elements(legra_triples.len() as u64));
    write.sample_size(20);
    write.bench_function("rdf-xml-codec", |bench| {
        bench.iter(|| legra_write(&runtime, &legra_triples));
    });
    write.bench_function("oxrdfxml-tokio", |bench| {
        bench.iter(|| oxigraph_write(&runtime, &oxigraph_triples));
    });
    write.finish();
}

criterion_group!(benches, comparison);
criterion_main!(benches);
