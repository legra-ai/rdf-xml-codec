//! Documents in encodings other than UTF-8.

mod common;

use common::encodings::{Form, config, document, read};
use encoding_rs::Encoding;
use rdf_structural_model::Term;
use rdf_xml_codec::{CharacterEncoding, EncodingError, MemoryBudget};

/// The document gives the triples of the same one in UTF-8, each at the
/// place of the same characters, however it arrives and whatever the budget.
async fn same_as_utf8(form: Form, mark: &[u8], name: &str, word: &str) {
    let utf8 = document("UTF-8", word);
    let (expected, _, result) = read(utf8.as_bytes(), usize::MAX, config()).await;
    result.unwrap();
    assert_eq!(expected.len(), 5);
    let mut bytes = mark.to_vec();
    bytes.extend(form.encode(&document(name, word)));
    let places: Vec<u64> = expected
        .iter()
        .map(|(_, at)| {
            let rest = &utf8[usize::try_from(at.byte_offset()).unwrap()..];
            (bytes.len() - form.encode(rest).len()) as u64
        })
        .collect();
    for budget in [512, 700, 4096, 12 * 1024, 1 << 20] {
        for piece in [1, 2, 3, 7, 1000, usize::MAX] {
            let config = config()
                .with_memory_budget(MemoryBudget::new(budget))
                .unwrap();
            let (triples, _, result) = read(&bytes, piece, config).await;
            let context = format!("{name}, budget {budget}, pieces of {piece}");
            result.unwrap_or_else(|error| panic!("{context}: {error}"));
            assert_eq!(triples.len(), expected.len(), "{context}");
            let expected = expected.iter().zip(&places);
            for ((triple, at), ((expected, utf8_at), place)) in triples.iter().zip(expected) {
                assert_eq!(triple, expected, "{context}");
                assert_eq!(at.byte_offset(), *place, "{context}");
                assert_eq!(at.line(), utf8_at.line(), "{context}");
            }
        }
    }
}

#[tokio::test]
async fn single_byte_encodings() {
    same_as_utf8(Form::Utf8, b"", "US-ASCII", "word").await;
    same_as_utf8(Form::Utf8, b"", "utf-8", "wórd").await;
    same_as_utf8(Form::Utf8, b"\xEF\xBB\xBF", "UTF-8", "wórd").await;
    same_as_utf8(Form::Latin1, b"", "ISO-8859-1", "Größe").await;
    same_as_utf8(Form::Latin1, b"", "latin1", "éèçàÿ").await;
    for (name, word) in [
        ("windows-1252", "Œuvre"),
        ("ISO-8859-2", "źródło"),
        ("ISO-8859-5", "слово"),
        ("ISO-8859-7", "λέξη"),
        ("ISO-8859-9", "ığüşöç"),
        ("ISO-8859-15", "Œuvreß"),
        ("windows-1250", "źródło"),
        ("windows-1251", "слово"),
        ("KOI8-R", "слово"),
        ("IBM866", "слово"),
        ("macintosh", "Größe"),
    ] {
        let encoding = Encoding::for_label(name.as_bytes()).unwrap();
        same_as_utf8(Form::Table(encoding), b"", name, word).await;
    }
}

#[tokio::test]
async fn multi_byte_encodings() {
    for (name, word) in [
        ("GB2312", "中文字"),
        ("GBK", "中文字"),
        ("GB18030", "中𠀀字"),
        ("Big5", "中文字"),
        ("Shift_JIS", "日本語カナ"),
        ("EUC-JP", "日本語カナ"),
        ("EUC-KR", "한국어"),
    ] {
        let encoding = Encoding::for_label(name.as_bytes()).unwrap();
        same_as_utf8(Form::Table(encoding), b"", name, word).await;
    }
}

#[tokio::test]
async fn utf_16() {
    // Characters of one unit and of two, and of one byte to four in UTF-8.
    let word = "aé中𠀀b";
    same_as_utf8(Form::Utf16Be, b"\xFE\xFF", "UTF-16", word).await;
    same_as_utf8(Form::Utf16Le, b"\xFF\xFE", "utf-16", word).await;
    same_as_utf8(Form::Utf16Le, b"\xFF\xFE", "UTF-16LE", word).await;
    same_as_utf8(Form::Utf16Be, b"", "UTF-16BE", word).await;
    same_as_utf8(Form::Utf16Le, b"", "UTF-16", word).await;
}

#[tokio::test]
async fn a_byte_order_mark_needs_no_declaration() {
    let text = document("x", "aé中𠀀b");
    let (_, text) = text.split_once("?>").unwrap();
    for (form, mark) in [
        (Form::Utf8, &b"\xEF\xBB\xBF"[..]),
        (Form::Utf16Be, b"\xFE\xFF"),
        (Form::Utf16Le, b"\xFF\xFE"),
    ] {
        let text = text.trim_start();
        let bytes = [mark, &form.encode(text)].concat();
        for piece in [1, usize::MAX] {
            let (triples, _, result) = read(&bytes, piece, config()).await;
            result.unwrap();
            assert_eq!(triples.len(), 5);
        }
    }
}

/// The real ISO-8859-1 has control characters where windows-1252 has
/// quotes and dashes.
#[tokio::test]
async fn iso_8859_1_is_not_windows_1252() {
    for (name, expected) in [("ISO-8859-1", "\u{93}x\u{94}"), ("windows-1252", "“x”")] {
        let text = document(name, "X@Y");
        let mut bytes = text.replace("X@Y", "a").into_bytes();
        let at = bytes.windows(4).position(|w| w == b"aaaa").unwrap();
        bytes.splice(at..at + 900, *b"\x93x\x94");
        for piece in [1, usize::MAX] {
            let (triples, _, result) = read(&bytes, piece, config()).await;
            result.unwrap();
            let Term::Literal(literal) = triples[4].0.object() else {
                panic!("{triples:?}")
            };
            assert_eq!(literal.lexical(), expected);
        }
    }
}

/// RFC 7303, section 3: a byte order mark, then the caller's encoding, then
/// the XML declaration, then UTF-8.
#[tokio::test]
async fn the_encoding_of_the_caller() {
    let table = |name: &str| Form::Table(Encoding::for_label(name.as_bytes()).unwrap());
    let declared = document("ISO-8859-1", "слово中");
    let (_, bare) = declared.split_once("?>\r\n").unwrap();
    let cyrillic = document("ISO-8859-1", "слово");
    for (given, mark, form, text) in [
        // The caller's encoding, whatever the declaration says.
        ("utf-8", &b""[..], Form::Utf8, declared.as_str()),
        ("koi8-r", b"", table("koi8-r"), &cyrillic),
        ("utf-16", b"", Form::Utf16Be, &declared),
        ("utf-16", b"", Form::Utf16Le, &declared),
        ("utf-16le", b"", Form::Utf16Le, &declared),
        // Without a declaration.
        ("utf-16", b"", Form::Utf16Be, bare),
        ("utf-16", b"", Form::Utf16Le, bare),
        ("gb18030", b"", table("gb18030"), bare),
        // The byte order mark.
        ("koi8-r", b"\xEF\xBB\xBF", Form::Utf8, &declared),
        ("utf-8", b"\xFF\xFE", Form::Utf16Le, &declared),
        ("utf-16le", b"\xFE\xFF", Form::Utf16Be, bare),
    ] {
        let utf8 = text.replace("'ISO-8859-1'", "'UTF-8'");
        let (expected, _, result) = read(utf8.as_bytes(), usize::MAX, config()).await;
        result.unwrap();
        let bytes = [mark, &form.encode(text)].concat();
        for piece in [1, 3, usize::MAX] {
            let config = config().with_encoding(given.parse().unwrap());
            let (triples, _, result) = read(&bytes, piece, config).await;
            result.unwrap_or_else(|error| panic!("{given}, {form:?}: {error}"));
            assert_eq!(triples.len(), 5);
            for ((triple, at), (expected, expected_at)) in triples.iter().zip(&expected) {
                assert_eq!(triple, expected, "{given}, {form:?}");
                assert_eq!(at.line(), expected_at.line());
            }
        }
    }
    let ascii = config().with_encoding("US-ASCII".parse().unwrap());
    let (_, _, result) = read("<é/>".as_bytes(), 1, ascii).await;
    let error = result.unwrap_err().to_string();
    assert_eq!(error, "invalid US-ASCII at line 1, byte 1");
}

#[test]
fn a_known_encoding_is_made_from_a_name() {
    for (name, expected) in [
        ("UTF8", "UTF-8"),
        ("utf-16", "UTF-16"),
        ("Latin1", "ISO-8859-1"),
        ("cp1252", "windows-1252"),
        ("us-ascii", "US-ASCII"),
    ] {
        let encoding: CharacterEncoding = name.parse().unwrap();
        assert_eq!(encoding.to_string(), expected);
        assert_eq!(encoding.name().parse(), Ok(encoding));
    }
    assert_eq!("utf-8".parse(), Ok(CharacterEncoding::UTF_8));
    let unknown = "x-unknown".parse::<CharacterEncoding>();
    let name = "x-unknown".into();
    assert_eq!(unknown, Err(EncodingError::Unsupported { name }));
}
