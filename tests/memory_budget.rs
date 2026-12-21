//! Reading under every memory budget: same triples, same promptness.

mod common;

use std::num::NonZeroUsize;
use std::pin::{Pin, pin};
use std::task::{Context, Poll, Waker};

use common::read_all;
use iri_rfc3987::Iri;
use rdf_xml_codec::{Config, LengthHint, MemoryBudget, RdfXmlReader};
use tokio::io::{AsyncRead, ReadBuf};

/// Budgets from the minimum to far beyond every document below.
fn budgets() -> impl Iterator<Item = MemoryBudget> {
    let minimum = Config::MINIMUM_MEMORY_BUDGET.bytes();
    [minimum, minimum + 1, 1024, 4096, 1 << 16, 1 << 20]
        .into_iter()
        .map(MemoryBudget::new)
        .chain([Config::DEFAULT_MEMORY_BUDGET])
}

fn config(budget: MemoryBudget) -> Config {
    let iri = |value: &str| Iri::parse_owned(value.to_owned()).unwrap();
    Config::new(
        iri("urn:scope"),
        iri("urn:base"),
        NonZeroUsize::new(1 << 20).unwrap(),
    )
    .with_memory_budget(budget)
    .unwrap()
}

/// Delivers the released bytes, then stays pending; counts its polls.
struct Stalling<'a> {
    released: &'a [u8],
    polls: usize,
}

impl AsyncRead for &mut Stalling<'_> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        self.polls += 1;
        if self.released.is_empty() {
            return Poll::Pending;
        }
        let (now, rest) = self
            .released
            .split_at(self.released.len().min(buffer.remaining()));
        buffer.put_slice(now);
        self.released = rest;
        Poll::Ready(Ok(()))
    }
}

const HEAD: &str =
    r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:e="urn:e:">"#;

/// One node element that completes a type triple and two property triples.
fn node(index: usize, value: &str) -> String {
    format!(r#"<e:T rdf:about="urn:s{index}"><e:p>{value}</e:p><e:q rdf:resource="urn:o"/></e:T>"#)
}

#[test]
fn a_triple_is_returned_once_its_bytes_have_arrived() {
    for budget in budgets() {
        // The bytes that complete one, two and three triples.
        let released = [
            (1, r#"<e:T rdf:about="urn:s">"#),
            (2, r#"<e:T rdf:about="urn:s"><e:p>v</e:p>"#),
            (
                3,
                r#"<e:T rdf:about="urn:s"><e:p>v</e:p><e:q rdf:resource="urn:o"/>"#,
            ),
        ];
        for (expected, body) in released {
            let document = format!("{HEAD}{body}");
            let mut source = Stalling {
                released: document.as_bytes(),
                polls: 0,
            };
            let mut reader = RdfXmlReader::new(&mut source, config(budget));
            let mut cx = Context::from_waker(Waker::noop());
            for _ in 0..expected {
                let pull = pin!(reader.next_triple()).poll(&mut cx);
                assert!(
                    matches!(pull, Poll::Ready(Ok(Some(_)))),
                    "{budget:?} withheld a triple that had arrived"
                );
            }
            assert!(pin!(reader.next_triple()).poll(&mut cx).is_pending());
        }
    }
}

#[test]
fn the_source_is_read_only_while_polled() {
    for budget in budgets() {
        let document = format!("{HEAD}{}", node(0, "v"));
        let mut source = Stalling {
            released: document.as_bytes(),
            polls: 0,
        };
        let mut reader = RdfXmlReader::new(&mut source, config(budget));
        drop(reader.next_triple());
        let mut cx = Context::from_waker(Waker::noop());
        assert!(pin!(reader.next_triple()).poll(&mut cx).is_ready());
        drop(reader);
        // The document fits in one read of any budget.
        assert_eq!(source.polls, 1, "{budget:?}");
    }
}

#[tokio::test]
async fn every_budget_reads_the_same_triples() {
    // Text longer than the small buffers, and more names than their caches
    // remember, so both limits are exceeded along the way.
    let body: String = (0..60)
        .map(|index| {
            let long = "x".repeat(if index % 7 == 0 { 9000 } else { index });
            let name = format!("e:name-{index}-{}", "n".repeat(index));
            node(index, &format!("{long}</e:p><{name}>v</{name}><e:p>ü"))
        })
        .collect();
    let document = format!("{HEAD}{body}</rdf:RDF>");
    let expected = read_all(document.as_bytes(), &config(Config::DEFAULT_MEMORY_BUDGET))
        .await
        .unwrap();
    assert_eq!(expected.len(), 60 * 5);
    for budget in budgets() {
        let triples = read_all(document.as_bytes(), &config(budget)).await;
        assert_eq!(triples.unwrap(), expected, "{budget:?}");
    }
}

#[tokio::test]
async fn a_wrong_length_hint_changes_no_triple() {
    let body: String = (0..200).map(|index| node(index, "value")).collect();
    let document = format!("{HEAD}{body}</rdf:RDF>");
    let exact = document.len() as u64;
    let default = config(Config::DEFAULT_MEMORY_BUDGET);
    let expected = read_all(document.as_bytes(), &default).await.unwrap();
    for budget in budgets() {
        for hint in [0, 1, exact / 2, exact - 1, exact, exact + 1, u64::MAX] {
            let config = config(budget).with_length_hint(LengthHint::new(hint));
            let triples = read_all(document.as_bytes(), &config).await;
            assert_eq!(triples.unwrap(), expected, "{budget:?}, hint {hint}");
        }
    }
}

#[test]
fn a_budget_below_the_minimum_is_a_typed_error() {
    let budget = MemoryBudget::new(Config::MINIMUM_MEMORY_BUDGET.bytes() - 1);
    let error = config(Config::DEFAULT_MEMORY_BUDGET)
        .with_memory_budget(budget)
        .unwrap_err();
    assert_eq!(error.requested(), budget);
    assert_eq!(error.minimum(), Config::MINIMUM_MEMORY_BUDGET);
}
