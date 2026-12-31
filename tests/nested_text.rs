//! The total of the text that open elements hold.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use rdf_xml_codec::{Config, DocumentPosition, Error, RdfXmlReader};

const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
/// What the document element holds: three declarations.
const ROOT: usize = 3 * (ENTRY + 1) + RDF.len() + E.len() + Q.len();
/// What a declaration and a property attribute count besides their text.
const ENTRY: usize = 128;
const E: &str = "urn:e:";
const Q: &str = "http://e.org/namespace#";
const BASE: &str = "http://b.org/directory/";
const SCOPE: &str = "urn:scope";
/// A node without a name: its scope and the label `-1`, with a mark before it.
const BLANK: usize = SCOPE.len() + 3;

fn size(bytes: usize) -> NonZeroUsize {
    NonZeroUsize::new(bytes).unwrap()
}

fn config() -> Config {
    let iri = |text: &str| Iri::parse_owned(text.to_owned()).unwrap();
    Config::new(iri(SCOPE), iri(BASE), size(1 << 30)).with_max_depth(size(1000))
}

fn document(body: &str) -> String {
    format!("<r:RDF xmlns:r='{RDF}' xmlns:e='{E}' xmlns:q='{Q}'>{body}</r:RDF>")
}

async fn read(document: &str, config: Config) -> Result<usize, (Error, Option<DocumentPosition>)> {
    let mut reader = RdfXmlReader::new(document.as_bytes(), config);
    let mut triples = 0;
    loop {
        match reader.next_triple().await {
            Ok(Some(_)) => triples += 1,
            Ok(None) => return Ok(triples),
            Err(error) => return Err((error, reader.error_position())),
        }
    }
}

/// What the names of the elements count that are open at `tag`, which is the
/// start of the first tag that is written so.
fn open_names(document: &str, tag: &str) -> usize {
    let end = document.find(tag).unwrap();
    // bounded: the elements of a test.
    let mut open = Vec::new();
    for (at, _) in document.match_indices('<').take_while(|(at, _)| *at <= end) {
        let rest = &document[at + 1..];
        let inside = &rest[..rest.find('>').unwrap()];
        if inside.starts_with('/') {
            open.pop();
        } else if at == end || !inside.ends_with('/') {
            open.push(inside.find([' ', '/']).unwrap_or(inside.len()));
        }
    }
    open.iter().sum()
}

/// `body` fits when open elements may hold their names and `ROOT + limit`
/// bytes and not with one less, where the tag that starts with `tag` is the
/// first one too much.
async fn takes(body: &str, limit: usize, tag: &str) {
    let document = document(body);
    let config = |limit| config().with_nested_text_limit(size(limit));
    let limit = ROOT + limit + open_names(&document, tag);
    if let Err((error, _)) = read(&document, config(limit)).await {
        panic!("{limit} bytes for {body}: {error}");
    }
    let (error, place) = read(&document, config(limit - 1)).await.unwrap_err();
    assert!(
        matches!(error, Error::NestedTextLimit { limit: given } if given == limit - 1),
        "{body}: {error}"
    );
    assert!(error.is_limit());
    assert_eq!(
        place.map(DocumentPosition::byte_offset),
        document.find(tag).map(|at| at as u64),
        "{body}"
    );
}

#[tokio::test]
async fn names_count_in_full() {
    let node = BASE.len() + 1;
    for (body, limit, tag) in [
        ("<r:Description r:about='a'/>", node, "<r:Desc"),
        // The predicate, and the object of a property.
        (
            "<r:Description r:about='a'><q:p>text</q:p></r:Description>",
            node + Q.len() + 1,
            "<q:p",
        ),
        (
            "<r:Description r:about='a'><e:p r:resource='bcd'/></r:Description>",
            node + E.len() + 1 + BASE.len() + 3,
            "<e:p",
        ),
        (
            "<r:Description r:about='a'><e:p r:datatype='bcd'/></r:Description>",
            node + E.len() + 1 + BASE.len() + 3,
            "<e:p",
        ),
        // The name of the statement.
        (
            "<r:Description r:about='a'><e:p r:ID='bcd'/></r:Description>",
            node + E.len() + 1 + BASE.len() + 4,
            "<e:p",
        ),
        // A namespace and a base are held where they are stated.
        (
            "<r:Description r:about='a' xmlns:z='urn:zz:'/>",
            ENTRY + 1 + "urn:zz:".len() + node,
            "<r:Desc",
        ),
        (
            "<r:Description r:about='a' xml:base='d/' xml:lang='en'/>",
            BASE.len() + 2 + 2 + BASE.len() + 3,
            "<r:Desc",
        ),
        // The same base again is shared.
        (
            "<r:Description r:about='a' xml:base='http://b.org/directory/'/>",
            node,
            "<r:Desc",
        ),
        // Property attributes of a property wait for its end.
        (
            "<r:Description r:about='a'><e:p q:a='value'/></r:Description>",
            node + E.len() + 1 + Q.len() + 1 + 5 + BLANK + ENTRY,
            "<e:p",
        ),
    ] {
        takes(body, limit, tag).await;
    }
}

/// What closed gives its room back.
#[tokio::test]
async fn closed_elements_make_room() {
    let node = BASE.len() + 1;
    let one = "<r:Description r:about='a'><e:p><r:Description r:about='b'>\
               <q:last>x</q:last></r:Description></e:p></r:Description>";
    let all = one.repeat(20);
    // The outer property holds its value, too.
    takes(&all, node + E.len() + 1 + 2 * node + Q.len() + 4, "<q:last").await;
}

/// Every level counts, and the levels share a base that only one states.
#[tokio::test]
async fn levels_add_up() {
    let node = BASE.len() + 1;
    for levels in [2, 10, 300] {
        let inner = levels - 1;
        let body = format!(
            "{}{}",
            "<r:Description r:about='a'><e:p>".repeat(levels),
            "</e:p></r:Description>".repeat(levels)
        );
        let limit = node + inner * 2 * node + levels * (E.len() + 1);
        let last = body.len();
        let document = document(&body);
        let names = "r:RDF".len() + levels * ("r:Description".len() + "e:p".len());
        let limit = ROOT + limit + names;
        let config = |limit| config().with_nested_text_limit(size(limit));
        read(&document, config(limit)).await.unwrap();
        let (error, _) = read(&document, config(limit - 1)).await.unwrap_err();
        assert!(
            matches!(error, Error::NestedTextLimit { .. }),
            "{last}: {error}"
        );
    }
}

/// The content of a triple term counts until the term ends, and a second
/// statement finds all the room again.
#[tokio::test]
async fn triple_terms_count() {
    let node = BASE.len() + 1;
    let term = "<r:Description r:about='a'><e:p r:parseType='Triple'>\
                <r:Description r:about='b'><e:q r:resource='c'/></r:Description>\
                </e:p></r:Description>";
    let body = format!("<r:Description r:about='x' r:version='1.2'><e:p/></r:Description>{term}");
    let body = body.replace(
        "<r:Description r:about='a'>",
        "<r:Description r:about='a' r:version='1.2'>",
    );
    let predicate = E.len() + 1;
    // The outer node, its property with a copy of the subject, the inner node,
    // and its property, which gives the triple when it ends.
    let outer = 2 * node + predicate;
    // The name of that property is gone by then.
    let triple = node + predicate + node - "e:q".len();
    takes(&body, outer + node + triple, "<e:q").await;
}

#[tokio::test]
async fn a_resolved_name_is_no_longer_than_a_tag() {
    let long = "x".repeat(600);
    let limits = || config().with_state_limits(size(1000), size(1000));
    for (body, fits) in [
        (
            "<r:Description xml:base='BASE'><e:p r:resource='REST'/></r:Description>",
            false,
        ),
        (
            "<r:Description xml:base='BASE'><e:p r:resource='ab'/></r:Description>",
            true,
        ),
        (
            "<r:Description xml:base='BASE'><e:p xml:base='REST'/></r:Description>",
            false,
        ),
        (
            "<r:Description xmlns:n='BASE'><n:REST/></r:Description>",
            false,
        ),
        (
            "<r:Description xmlns:n='BASE'><n:ab/></r:Description>",
            true,
        ),
        (
            "<r:Description xmlns:n='BASE'><e:p n:REST=''/></r:Description>",
            false,
        ),
        // Resolved it is short.
        (
            "<r:Description xml:base='BASE'><e:p r:resource='../../REST'/></r:Description>",
            true,
        ),
    ] {
        let body = body
            .replace("BASE", &format!("http://b.org/{long}/"))
            .replace("REST", &long);
        let result = read(&document(&body), limits()).await;
        match result {
            Ok(_) => assert!(fits, "{body}"),
            Err((error, place)) => {
                assert!(
                    !fits && matches!(error, Error::IriLimit { limit: 1000 }),
                    "{body}: {error}"
                );
                assert!(place.is_some());
            }
        }
    }
}

/// Without a setting, 32 of the longest tags fit, and at least 4 MiB.
#[tokio::test]
async fn the_default_grows_with_the_longest_tag() {
    for (tag, limit) in [(1000, 4 << 20), (1 << 20, 32 << 20)] {
        let long = "x".repeat(900);
        let levels = limit / 900 + 2;
        let body = format!("<e:N xmlns:n{long}='urn:a'><e:p>").repeat(levels);
        let config = config()
            .with_state_limits(size(tag), size(1000))
            .with_max_depth(size(100_000));
        let body = document(&body);
        let (error, _) = read(&body, config).await.unwrap_err();
        assert!(
            matches!(error, Error::NestedTextLimit { limit: given } if given == limit),
            "{error}"
        );
    }
}

#[tokio::test]
async fn faults_are_no_limits() {
    for body in ["<e:N></e:M>", "<e:N r:li=''/>", "<n:N/>"] {
        let (error, _) = read(&document(body), config()).await.unwrap_err();
        assert!(!error.is_limit(), "{body}: {error}");
    }
}
