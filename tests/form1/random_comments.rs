//! No comment is lost or changes its place, wherever it stands.

use {
    super::support::Document,
    rdf_xml_codec::{Config, Error, RdfXmlReader},
    std::{
        num::NonZeroUsize,
        pin::Pin,
        task::{Context, Poll},
    },
    tokio::io::{AsyncRead, ReadBuf},
};

/// A small generator, the same in every run.
struct Random(u64);

impl Random {
    fn below(&mut self, end: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 >> 11).unwrap() % end
    }
}

/// Gives a few bytes at a time.
struct Trickle<'a>(&'a [u8], usize);

impl AsyncRead for Trickle<'_> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let (now, later) = self.0.split_at(self.1.min(self.0.len()));
        buffer.put_slice(now);
        self.0 = later;
        Poll::Ready(Ok(()))
    }
}

/// Node elements of every form. A comment can stand at every `~`.
const NODES: [&str; 9] = [
    "<ex:T rdf:about='urn:a'>~<ex:p>1</ex:p>~<ex:p>2</ex:p>~<ex:q rdf:resource='urn:b'/>~</ex:T>",
    "<ex:T rdf:about='urn:b'>~</ex:T>",
    "<rdf:Description rdf:about='urn:b'>~<rdf:type rdf:resource='http://ex.org/U'/>~\
     <ex:p>~<ex:U>~<ex:q>~x~y~</ex:q>~</ex:U>~</ex:p>~</rdf:Description>",
    "<rdf:Description rdf:about='urn:c'>~<ex:p rdf:parseType='Resource'>~<ex:q/>~\
     <ex:r rdf:parseType='Resource'>~</ex:r>~</ex:p>~</rdf:Description>",
    "<rdf:Description rdf:about='urn:c'>~<ex:l rdf:parseType='Collection'>~\
     <rdf:Description rdf:about='urn:a'/>~<ex:T>~<ex:p>3</ex:p>~</ex:T>~<rdf:Description/>~</ex:l>~\
     <ex:l rdf:parseType='Collection'>~</ex:l>~</rdf:Description>",
    "<rdf:Description>~<ex:p>4</ex:p>~<ex:q>5</ex:q>~</rdf:Description>",
    "<ex:T>~<ex:p>4</ex:p>~<rdf:type rdf:resource='http://ex.org/U'/>~</ex:T>",
    "<ex:T rdf:nodeID='x'>~<ex:p rdf:nodeID='x'/>~<ex:q>~<rdf:Description rdf:nodeID='y'/>~</ex:q>~</ex:T>",
    "<ex:T rdf:about='urn:d'>~<ex:p rdf:parseType='Triple'>~<ex:U rdf:nodeID='y'>~</ex:U>~</ex:p>~\
     <ex:q rdf:parseType='Literal'><b><!-- a part --></b></ex:q>~</ex:T>",
];

struct Source {
    start: String,
    nodes: Vec<String>,
    end: String,
}

impl Source {
    fn new(random: &mut Random) -> Self {
        let mut number = 0;
        let mut nodes = Vec::new();
        for _ in 0..=random.below(5) {
            let mut text = Self::space(random, &mut number);
            for part in NODES[random.below(NODES.len())].split_inclusive('~') {
                text += part.trim_end_matches('~');
                if part.ends_with('~') {
                    text += &Self::space(random, &mut number);
                }
            }
            nodes.push(text + "\n");
        }
        let (start, end) = (
            Self::space(random, &mut number),
            Self::space(random, &mut number),
        );
        Self { start, nodes, end }
    }

    fn space(random: &mut Random, number: &mut usize) -> String {
        if random.below(6) > 0 {
            return if random.below(4) == 0 { "\n  " } else { "" }.to_owned();
        }
        *number += 1;
        let before = ["", " ", "\n", "\n\n", "\r\n  "][random.below(5)];
        let after = ["", "\n", "\n\n", "\r\n "][random.below(4)];
        let line = ["", "\n    ü", "\n\n"][random.below(3)];
        format!("{before}<!-- {number}.{line} -->{after}")
    }

    fn text(&self) -> String {
        format!(
            "{}<rdf:RDF xmlns:ex='http://ex.org/' rdf:version='1.2'\n \
             xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'>\n{}{}</rdf:RDF>",
            self.start,
            self.nodes.concat(),
            self.end
        )
    }
}

#[tokio::test]
async fn every_comment_is_kept_and_the_layout_is_stable() {
    let mut random = Random(0x5EED_CAFE);
    let mut comments = 0;
    for round in 0..1000 {
        let source = Source::new(&mut random).text();
        let document = Document::read(&source).await.unwrap();
        assert_eq!(document.notes.len() as u64, document.omissions.comments());
        // This checks the number of comments as well.
        let text = document.form_1().await.unwrap();
        let again = Document::read(&text).await.unwrap();
        assert_eq!(again.fingerprint(), document.fingerprint(), "{source}");
        assert_eq!(
            again.form_1().await.unwrap(),
            text,
            "round {round}:\n{source}"
        );
        for number in 1..=document.notes.len() {
            let mark = format!("<!-- {number}.");
            assert_eq!(text.matches(&mark).count(), 1, "{mark}{text}");
        }
        comments += document.notes.len();
    }
    assert!(comments > 3000, "{comments}");
}

#[tokio::test]
async fn small_reads_give_the_same_places() {
    let mut random = Random(0xBEEF);
    for _ in 0..150 {
        let source = Source::new(&mut random).text();
        let whole = Document::read(&source).await.unwrap();
        let input = Trickle(source.as_bytes(), 1 + random.below(7));
        let parts = Document::read_from(input).await.unwrap();
        assert_eq!(parts.notes, whole.notes, "{source}");
    }
}

/// What a comment belongs to does not depend on where the subject stands.
#[tokio::test]
async fn shuffled_subjects_give_the_same_document() {
    let mut random = Random(0xD1CE);
    let mut checked = 0;
    while checked < 150 {
        let mut source = Source::new(&mut random);
        let document = Document::read(&source.text()).await.unwrap();
        // The order of the source counts for two comments with one place.
        let mut places: Vec<_> = document.notes.iter().map(|(place, _)| place).collect();
        let count = places.len();
        places.sort_unstable_by_key(|place| format!("{place:?}"));
        places.dedup();
        if places.len() < count {
            continue;
        }
        let text = document.form_1().await.unwrap();
        source.nodes.reverse();
        let shuffled = Document::read(&source.text()).await.unwrap();
        assert_eq!(shuffled.form_1().await.unwrap(), text, "{}", source.text());
        checked += 1;
    }
}

#[tokio::test]
async fn too_many_waiting_comments_are_an_error() {
    let limit = NonZeroUsize::new(100_000).unwrap();
    for (comments, is_error) in [(2, false), (20, true)] {
        let comment = format!("<!--{}-->", "x".repeat(10_000));
        let source = format!(
            "<ex:T xmlns:ex='http://ex.org/'>{}<ex:p/></ex:T>",
            comment.repeat(comments)
        );
        let scope = iri_rfc3987::Iri::parse_owned("urn:document".to_owned()).unwrap();
        let config = Config::without_base(scope, NonZeroUsize::new(1 << 20).unwrap());
        let mut reader = RdfXmlReader::new(source.as_bytes(), config).with_comments(limit);
        let mut result = Ok(());
        loop {
            match reader.next_triple().await {
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(error) => {
                    result = Err(error);
                    break;
                }
            }
        }
        let is_limit = matches!(result, Err(Error::CommentLimit { limit: 100_000 }));
        assert_eq!(is_limit, is_error, "{result:?}");
        if !is_error {
            assert_eq!(reader.take_comments().len(), comments);
        }
    }
}
