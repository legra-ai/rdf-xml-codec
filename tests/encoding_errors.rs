//! Documents whose characters cannot be read, and the limits of the others.

mod common;

use std::num::NonZeroUsize;

use common::encodings::{Form, config, document, read};
use iri_rfc3987::Iri;
use rdf_xml_codec::{Config, EncodingError, Error};

#[tokio::test]
async fn wrong_bytes_are_reported_where_they_are() {
    let head =
        "<rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#' xmlns:e='urn:e:'>\n";
    for (form, name, wrong) in [
        (Form::Utf8, "UTF-8", &b"\xC3("[..]),
        (Form::Utf8, "UTF-8", b"\xE4\xB8"),
        (Form::Utf8, "US-ASCII", b"\xE9"),
        (
            Form::Table(encoding_rs::WINDOWS_1253),
            "windows-1253",
            b"\xAA",
        ),
        (Form::Table(encoding_rs::SHIFT_JIS), "Shift_JIS", b"\x82<"),
        (
            Form::Table(encoding_rs::GB18030),
            "GB18030",
            b"\x81\x30\x81<",
        ),
        // A second half without a first, a first half without a second, and
        // half of a character of one unit.
        (Form::Utf16Be, "UTF-16BE", b"\xDC\x00"),
        (Form::Utf16Be, "UTF-16BE", b"\xD8\x00\0<"),
        (Form::Utf16Le, "UTF-16LE", b"\x00\xD8<\0"),
        (Form::Utf16Le, "UTF-16LE", b"\x00\xD8"),
        (Form::Utf16Le, "UTF-16LE", b"<"),
    ] {
        let ends = wrong == b"\xE4\xB8" || wrong == b"\x00\xD8" || wrong == b"<";
        for text in [
            "<e:n>\ntext ",
            "<e:n\n a='",
            "<!--\n ",
            "<e:n",
            "<![CDATA[\n",
        ] {
            let start = format!("<?xml version='1.0' encoding='{name}'?>\n{head}");
            let mut bytes = form.encode(&format!("{start}{text}"));
            let event = form.encode(&start).len() + if text.contains("text") { 5 } else { 0 };
            let offset = bytes.len() as u64;
            bytes.extend(wrong);
            if !ends {
                bytes.extend(form.encode(" and more text after it"));
            }
            for piece in [1, 2, 3, usize::MAX] {
                let (_, at, result) = read(&bytes, piece, config()).await;
                let context = format!("{name}, {text:?}, pieces of {piece}: {result:?}");
                let Err(Error::Encoding(EncodingError::Malformed {
                    encoding,
                    byte_offset,
                    line,
                })) = result
                else {
                    panic!("{context}")
                };
                assert_eq!(encoding, name.parse().unwrap(), "{context}");
                assert_eq!(byte_offset, offset, "{context}");
                let lines = 3 + text.matches('\n').count() as u64;
                assert_eq!(line.get(), lines, "{context}");
                if !text.contains("text") {
                    assert_eq!(at.unwrap().byte_offset(), event as u64, "{context}");
                    assert_eq!(at.unwrap().line().get(), 3, "{context}");
                }
            }
        }
    }
}

#[tokio::test]
async fn names_that_cannot_be_right_are_refused() {
    let declared = |name: &str| format!("<?xml version='1.0' encoding='{name}'?>\n<r/>");
    let with_mark = |mark: &[u8], form: Form, text: &str| [mark, &form.encode(text)].concat();
    let refused = |bytes: Vec<u8>| async move {
        let mut errors = Vec::new();
        for piece in [1, usize::MAX] {
            let (_, at, result) = read(&bytes, piece, config()).await;
            let mark = [2, 3].into_iter().find(|&len| {
                [&b"\xFE\xFF"[..], b"\xFF\xFE", b"\xEF\xBB\xBF"].contains(&&bytes[..len])
            });
            let at = at.unwrap();
            assert!(at.byte_offset() == 0 || Some(at.byte_offset()) == mark.map(|m| m as u64));
            assert_eq!(at.line().get(), 1);
            errors.push(result.unwrap_err());
        }
        assert_eq!(errors[0].to_string(), errors[1].to_string());
        errors.remove(0)
    };
    for name in [
        "UTF-7",
        "UTF-32",
        "ISO-2022-JP",
        "x-unknown",
        "EBCDIC-CP-US",
    ] {
        let error = refused(declared(name).into()).await;
        assert!(
            matches!(&error, Error::Encoding(EncodingError::Unsupported { name: n }) if **n == *name),
            "{error:?}"
        );
    }
    for bytes in [
        declared("UTF-16").into_bytes(),
        declared("UTF-16LE").into_bytes(),
        with_mark(b"\xEF\xBB\xBF", Form::Utf8, &declared("ISO-8859-1")),
        with_mark(b"\xEF\xBB\xBF", Form::Utf8, &declared("UTF-16")),
        with_mark(b"\xFE\xFF", Form::Utf16Be, &declared("UTF-8")),
        with_mark(b"\xFE\xFF", Form::Utf16Be, &declared("UTF-16LE")),
        with_mark(b"\xFF\xFE", Form::Utf16Le, &declared("UTF-16BE")),
        with_mark(b"", Form::Utf16Le, &declared("ISO-8859-1")),
    ] {
        let error = refused(bytes).await;
        assert!(
            matches!(error, Error::Encoding(EncodingError::Contradiction { .. })),
            "{error:?}"
        );
    }
    for text in ["<?xml version='1.0'?><r/>", "<r/>"] {
        let error = refused(Form::Utf16Be.encode(text)).await;
        assert!(
            matches!(error, Error::Encoding(EncodingError::NoByteOrderMark)),
            "{error:?}"
        );
    }
    // What precedes an XML declaration makes it none, so its name counts for
    // nothing and must not be passed over.
    for (name, fits) in [("ISO-8859-1", false), ("utf-8", true)] {
        let text = document(name, "e");
        for before in ["\n", "<?p first?>"] {
            let bytes = format!("{before}{text}");
            let (_, _, result) = read(bytes.as_bytes(), 9, config()).await;
            assert_eq!(result.is_ok(), fits, "{result:?}");
            assert!(fits || matches!(result, Err(Error::Unsupported(_))));
        }
    }
}

/// The limits of an event and a literal count UTF-8, whatever the source.
#[tokio::test]
async fn limits_count_the_decoded_text() {
    let limit = |bytes| NonZeroUsize::new(bytes).unwrap();
    // 900 characters, 1800 bytes in UTF-8.
    let text = document("ISO-8859-1", "é");
    let latin1 = Form::Latin1.encode(&text);
    let text = document("UTF-16", "é");
    let utf16 = [&b"\xFE\xFF"[..], &Form::Utf16Be.encode(&text)].concat();
    for bytes in [latin1, utf16] {
        for piece in [1, usize::MAX] {
            for (event, literal, fits) in
                [(1800, 1800, true), (1799, 1800, false), (1800, 1799, false)]
            {
                let config = config().with_state_limits(limit(event), limit(literal));
                let (_, _, result) = read(&bytes, piece, config).await;
                assert_eq!(result.is_ok(), fits, "{event} {literal}: {result:?}");
            }
        }
    }
}

/// The document budget counts the bytes of the source.
#[tokio::test]
async fn the_document_budget_counts_the_source() {
    let bytes = Form::Latin1.encode(&document("ISO-8859-1", "é"));
    for (budget, fits) in [(bytes.len(), true), (bytes.len() - 1, false)] {
        let config = Config::new(
            Iri::parse_owned("urn:scope".to_owned()).unwrap(),
            Iri::parse_owned("http://e.org/".to_owned()).unwrap(),
            NonZeroUsize::new(budget).unwrap(),
        );
        for piece in [1, usize::MAX] {
            let (_, _, result) = read(&bytes, piece, config.clone()).await;
            assert_eq!(result.is_ok(), fits, "{result:?}");
            assert!(fits || matches!(result, Err(Error::InputLimit { .. })));
        }
    }
}
