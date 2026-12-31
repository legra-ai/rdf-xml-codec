//! What a document says and its triples leave out.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use rdf_structural_model::Triple;
use rdf_xml_codec::{Config, LossKind, LostData, RdfXmlReader, Syntax};

fn config() -> Config {
    Config::new(
        Iri::parse_owned("urn:scope".to_owned()).unwrap(),
        Iri::parse_owned("https://example.org/".to_owned()).unwrap(),
        NonZeroUsize::new(64 * 1024 * 1024).unwrap(),
    )
}

/// A document whose element has these attributes and this content.
fn document(attributes: &str, content: &str) -> String {
    format!(
        "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"\n\
         xmlns:its=\"http://www.w3.org/2005/11/its\" xmlns:e=\"urn:e:\" {attributes}>\n\
         {content}\n</rdf:RDF>"
    )
}

/// The triples, what was lost, and the exact number of each kind.
struct Read {
    triples: Vec<Triple>,
    lost: Vec<LostData>,
}

impl Read {
    async fn with(text: &str, config: Config) -> Self {
        let mut reader = RdfXmlReader::from_text(text, config);
        let (mut triples, mut lost) = (Vec::new(), Vec::new());
        loop {
            let triple = reader.next_triple().await.unwrap();
            lost.extend(std::iter::from_fn(|| reader.next_loss()));
            match triple {
                Some(triple) => triples.push(triple),
                None => break,
            }
        }
        for &kind in LossKind::ALL {
            let told = lost.iter().filter(|it| it.kind() == kind).count() as u64;
            assert_eq!(reader.losses_of(kind), told, "{kind:?}");
        }
        assert_eq!(reader.unreported_losses(), 0);
        Self { triples, lost }
    }

    async fn new(attributes: &str, content: &str) -> Self {
        Self::with(&document(attributes, content), config()).await
    }

    /// The kind, text and line of each loss.
    fn told(&self) -> Vec<(LossKind, &str, u64)> {
        self.lost
            .iter()
            .map(|it| (it.kind(), it.text(), it.position().line().get()))
            .collect()
    }
}

#[tokio::test]
async fn a_triple_term_without_its_version_is_told() {
    let content = "<rdf:Description rdf:about='urn:s'>\n\
         <e:p rdf:parseType='Triple'><rdf:Description its:dir='rtl' e:q='v'/></e:p>\n\
         <e:r>kept</e:r></rdf:Description>";
    for version in [
        "",
        "rdf:version='1.0'",
        "rdf:version='1.1'",
        "rdf:version='1.2-basic'",
    ] {
        let read = Read::new(version, content).await;
        assert_eq!(read.triples.len(), 1, "{version}");
        assert_eq!(read.told(), [(LossKind::TripleTerm, "urn:e:p", 4)]);
    }
    let read = Read::new("rdf:version='1.2'", content).await;
    assert_eq!((read.triples.len(), read.told().len()), (2, 1));
    // The direction is on a node whose text has no language.
    assert_eq!(read.lost[0].kind(), LossKind::DirectionWithoutLanguage);
}

#[tokio::test]
async fn an_rdf_11_reader_loses_neither() {
    let text = document(
        "",
        "<rdf:Description rdf:about='urn:s'><e:p rdf:parseType='Triple'><e:x/></e:p>\
         <e:q><rdf:Description its:dir='rtl'/></e:q></rdf:Description>",
    );
    let read = Read::with(&text, config().with_syntax(Syntax::Rdf11)).await;
    assert_eq!(read.triples.len(), 3);
    assert!(read.told().is_empty());
}

#[tokio::test]
async fn a_direction_without_its_version_is_told_where_it_is_written() {
    let content = "<rdf:Description rdf:about='urn:s' its:dir='ltr'>\n\
         <e:p xml:lang='ar' its:dir='rtl'>a</e:p>\n\
         <e:p its:dir=''>b</e:p></rdf:Description>";
    let read = Read::new("its:dir='sideways'", content).await;
    assert_eq!(read.triples.len(), 2);
    assert_eq!(
        read.told(),
        [
            (LossKind::Direction, "sideways", 1),
            (LossKind::Direction, "ltr", 3),
            (LossKind::Direction, "rtl", 4),
        ]
    );
    let content = content.replace("<e:p its:dir=''>", "<e:p xml:lang='en' its:dir=''>");
    let read = Read::new("rdf:version='1.2'", &content).await;
    assert!(read.told().is_empty());
}

#[tokio::test]
async fn a_version_that_ends_an_inherited_direction_is_told() {
    let content = "<rdf:Description rdf:about='urn:s'>\n\
         <e:p rdf:version='1.1'>a</e:p>\n\
         <e:p rdf:version='1.1' its:dir=''>b</e:p>\n\
         <e:p>c</e:p></rdf:Description>";
    let root = "rdf:version='1.2' its:dir='rtl' xml:lang='ar'";
    let read = Read::new(root, content).await;
    assert_eq!(
        read.told(),
        // The second one has no direction in either version.
        [(LossKind::Direction, "rtl", 4)]
    );
}

#[tokio::test]
async fn a_direction_on_the_element_of_a_literal_without_a_language_is_told() {
    let content = "<rdf:Description rdf:about='urn:s' its:dir='rtl' rdf:type='urn:T' e:a='1' e:b='2'>\n\
         <e:p>inherited</e:p>\n\
         <e:p its:dir='rtl' xml:lang='ar'>b</e:p>\n\
         <e:p its:dir='ltr'>c</e:p>\n\
         <e:p its:dir='ltr' rdf:resource='urn:o'/>\n\
         <e:p its:dir='ltr'><rdf:Description rdf:about='urn:x' e:a='1'/></e:p>\n\
         <e:p its:dir='ltr' rdf:ID='i'>d</e:p>\n\
         <e:p its:dir='ltr' e:a='1'/>\n\
         <e:p xml:lang=''>e</e:p>\n\
         </rdf:Description>";
    let read = Read::new("rdf:version='1.2'", content).await;
    let kind = LossKind::DirectionWithoutLanguage;
    assert_eq!(
        read.told(),
        [
            (kind, "rtl", 3),
            (kind, "rtl", 3),
            (kind, "ltr", 6),
            (kind, "ltr", 9),
            (kind, "ltr", 10),
        ]
    );
}

/// A language or direction for the whole document is normal, and so is a
/// value in it that has neither.
#[tokio::test]
async fn nothing_is_told_of_what_is_inherited() {
    let content = "<rdf:Description rdf:about='urn:s' xml:lang='en' e:a='1'>\n\
         <e:p rdf:datatype='urn:D'>1</e:p>\n\
         <e:p rdf:parseType='Literal'>2</e:p>\n\
         <e:p xml:lang=''>3</e:p>\n\
         <e:p rdf:parseType='Resource'><e:p rdf:datatype='urn:D'>4</e:p></e:p>\n\
         </rdf:Description>";
    for root in [
        "xml:lang='de'",
        "rdf:version='1.2' its:version='2.0' its:dir='rtl' xml:lang='ar'",
        "rdf:version='1.2' its:dir='rtl'",
    ] {
        assert!(Read::new(root, content).await.told().is_empty(), "{root}");
    }
}

#[tokio::test]
async fn a_language_or_direction_on_a_typed_literal_is_told() {
    let content = "<rdf:Description rdf:about='urn:s'>\n\
         <e:p rdf:datatype='urn:D' xml:lang='en'>1</e:p>\n\
         <e:p rdf:parseType='Literal' xml:lang='en'>2</e:p>\n\
         <e:p rdf:datatype='urn:D' xml:lang=''>3</e:p>\n\
         <e:p rdf:datatype='urn:D' its:dir='ltr'>4</e:p>\n\
         <e:p rdf:datatype='urn:D'>inherited</e:p>\n\
         <e:p rdf:resource='urn:o' xml:lang='en'/>\n\
         </rdf:Description>";
    let read = Read::new("rdf:version='1.2' xml:lang='de'", content).await;
    assert_eq!(read.triples.len(), 6);
    assert_eq!(
        read.told(),
        [
            (LossKind::LanguageOfTypedLiteral, "en", 4),
            (LossKind::LanguageOfTypedLiteral, "en", 5),
            (LossKind::DirectionWithoutLanguage, "ltr", 7),
        ]
    );
}

#[tokio::test]
async fn a_reserved_attribute_is_told_except_white_space() {
    let read = Read::new(
        "",
        "<rdf:Description rdf:about='urn:s' xml:id='x' xml:space='preserve'><e:p xmlish='1'/>\
         </rdf:Description>",
    )
    .await;
    assert_eq!(
        read.told(),
        [
            (LossKind::ReservedAttribute, "xml:id", 3),
            (LossKind::ReservedAttribute, "xmlish", 3),
        ]
    );
}

#[tokio::test]
async fn the_list_is_bounded_and_the_count_is_exact() {
    let many = 5_000_u64;
    let content = format!(
        "<rdf:Description rdf:about='urn:s'>{}</rdf:Description>",
        "<e:p rdf:parseType='Triple'/>\n".repeat(usize::try_from(many).unwrap())
    );
    let text = document("", &content);
    let mut reader = RdfXmlReader::from_text(&text, config());
    assert!(reader.next_triple().await.unwrap().is_none());
    assert_eq!(reader.losses_of(LossKind::TripleTerm), many);
    let told: Vec<_> = std::iter::from_fn(|| reader.next_loss()).collect();
    assert!((100..2_000).contains(&told.len()), "{}", told.len());
    assert_eq!(reader.unreported_losses(), many - told.len() as u64);
    for (place, lost) in told.iter().enumerate() {
        assert_eq!(lost.position().line().get(), 3 + place as u64);
        let at = usize::try_from(lost.position().byte_offset()).unwrap();
        assert!(text[at..].starts_with("<e:p "));
    }
}

#[tokio::test]
async fn a_loss_is_known_before_the_triple_after_it_and_after_an_error() {
    let text = document(
        "",
        "<rdf:Description rdf:about='urn:s' xml:id='x' e:a='1'/>\n\
         <rdf:Description xml:id='y' rdf:parseType='z'/>",
    );
    let mut reader = RdfXmlReader::from_text(&text, config());
    assert!(reader.next_loss().is_none());
    assert!(reader.next_triple().await.unwrap().is_some());
    assert_eq!(reader.next_loss().unwrap().position().line().get(), 3);
    assert!(reader.next_loss().is_none());
    assert!(reader.next_triple().await.is_err());
    assert_eq!(reader.next_loss().unwrap().position().line().get(), 4);
    assert_eq!(reader.losses_of(LossKind::ReservedAttribute), 2);
}

#[tokio::test]
async fn a_long_text_is_cut_between_characters() {
    let text = document(
        &format!("its:dir='{}'", "é".repeat(1_000)),
        "<rdf:Description rdf:about='urn:s'/>",
    );
    let read = Read::with(&text, config()).await;
    assert_eq!(read.lost[0].text(), "é".repeat(128));
    assert!(read.lost[0].to_string().contains("rdf:version"));
}
