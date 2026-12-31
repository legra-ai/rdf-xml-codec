//! Short names can stand for long IRIs, and reading them takes little memory.

use std::fmt::Write as _;
use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use rdf_xml_codec::{Config, Error, RdfXmlReader};

mod allocator;

#[global_allocator]
static ALLOCATOR: allocator::Counting = allocator::Counting::new();

const KIB: usize = 1 << 10;
const MIB: usize = 1 << 20;

/// Events up to 1 MiB, of which open elements may hold 32 MiB.
fn config() -> Config {
    let size = |bytes| NonZeroUsize::new(bytes).unwrap();
    let scope = Iri::parse_owned("urn:scope".to_owned()).unwrap();
    Config::without_base(scope, size(1 << 30))
        .with_state_limits(size(MIB), size(MIB))
        .with_max_depth(size(10_000))
}

/// The document element around `body`, with a base and a namespace `p` of
/// `bytes` bytes each.
fn document(bytes: usize, body: &str) -> String {
    let long = "x".repeat(bytes);
    format!(
        "<r:RDF xmlns:r='http://www.w3.org/1999/02/22-rdf-syntax-ns#' xmlns:e='urn:e:' \
         r:version='1.2' xmlns:p='urn:{long}/' xml:base='http://e.org/{long}/'>{body}</r:RDF>"
    )
}

/// `count` levels of `open` around `inner`.
fn nest(count: usize, open: &dyn Fn(usize) -> String, inner: &str, close: &str) -> String {
    let mut text = String::new();
    for number in 0..count {
        text.push_str(&open(number));
    }
    text.push_str(inner);
    text.push_str(&close.repeat(count));
    text
}

/// The most bytes that reading `document` takes, and the number of triples.
fn peak(document: &str) -> (usize, Result<usize, Error>) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let mut result = Ok(0);
    let (peak, _) = ALLOCATOR.observe(|| {
        result = runtime.block_on(async {
            let mut reader = RdfXmlReader::new(document.as_bytes(), config());
            let mut triples = 0;
            while reader.lend_triple().await?.is_some() {
                triples += 1;
            }
            Ok(triples)
        });
    });
    (peak, result)
}

/// The only test of this file, because others that run at the same time would
/// count.
#[test]
fn short_names_never_take_much_memory() {
    let node = "</e:p></r:Description>";
    let bases = 400;
    // Property elements with a base of their own, each deeper than the next.
    let mut closed = String::new();
    for depth in (1..100).rev() {
        write!(
            closed,
            "{}",
            nest(
                depth,
                &|number| {
                    let base = if number + 1 == depth {
                        " xml:base='b/'"
                    } else {
                        ""
                    };
                    format!("<r:Description><e:p{base}>")
                },
                "",
                node
            )
        )
        .unwrap();
    }
    let mut attributes = String::from("<r:Description");
    for number in 0..2000 {
        write!(attributes, " p:a{number}=''").unwrap();
    }
    attributes.push_str("/>");
    let mut failures = Vec::new();
    for (what, bytes, body, most) in [
        (
            "subjects of open nodes",
            256 * KIB,
            nest(
                400,
                &|number| format!("<r:Description r:about='{number}'><e:p>"),
                "",
                node,
            ),
            48 * MIB,
        ),
        (
            "bases of open elements",
            256 * KIB,
            nest(
                bases,
                &|number| format!("<r:Description xml:base='../{number}/'><e:p>"),
                "",
                node,
            ),
            8 * MIB,
        ),
        (
            "bases that grow",
            256 * KIB,
            nest(
                bases,
                &|number| format!("<r:Description xml:base='{number}/'><e:p>"),
                "",
                node,
            ),
            48 * MIB,
        ),
        (
            "predicates of open properties",
            256 * KIB,
            nest(
                400,
                &|number| format!("<r:Description><p:a{number}>"),
                "",
                "",
            ),
            48 * MIB,
        ),
        ("attributes of one element", 64 * KIB, attributes, 48 * MIB),
        (
            "triple terms",
            256 * KIB,
            nest(
                100,
                &|number| {
                    format!("<r:Description r:about='s{number}'><p:a{number} r:parseType='Triple'>")
                },
                "",
                "",
            ),
            48 * MIB,
        ),
        (
            "collections",
            256 * KIB,
            nest(
                200,
                &|number| {
                    format!(
                        "<r:Description r:about='s{number}'><p:a{number} r:parseType='Collection'>"
                    )
                },
                "",
                "",
            ),
            48 * MIB,
        ),
        (
            "names that leave most of the base out",
            500 * KIB,
            nest(
                200,
                &|number| format!("<r:Description r:about='../{number}'><e:p>"),
                "",
                node,
            ),
            12 * MIB,
        ),
        ("bases of closed properties", 256 * KIB, closed, 8 * MIB),
    ] {
        let document = document(bytes, &body);
        let (peak, result) = peak(&document);
        eprintln!(
            "{what}: {} KiB, {} KiB of text, {}",
            peak / KIB,
            document.len() / KIB,
            result.map_or_else(|error| error.to_string(), |triples| triples.to_string())
        );
        if peak > most {
            failures.push(format!("{what}: {peak} bytes, at most {most}"));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}
