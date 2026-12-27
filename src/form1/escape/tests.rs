//! Compares with a writer that looks at one character after the other.

use std::fmt::Write as _;

use rdf_canonical_form::InvisibleCharacters;

use super::{Escape, Place};
use crate::Form1Error;

/// What XML 1.0 has as a character (its production `Char`).
const fn is_xml(character: char) -> bool {
    matches!(
        character,
        '\t' | '\n' | '\r' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..
    )
}

fn one_by_one(text: &str, place: Place) -> Result<String, Form1Error> {
    let mut out = String::new();
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if place == Place::Attribute => out.push_str("&quot;"),
            '\t' | '\n' => out.push(character),
            _ if !is_xml(character) => {
                let text = text.to_owned();
                return Err(Form1Error::Character { character, text });
            }
            _ if InvisibleCharacters::contains(character) => {
                write!(out, "&#x{:X};", u32::from(character)).unwrap();
            }
            _ => out.push(character),
        }
    }
    Ok(out)
}

#[track_caller]
fn same(text: &str) {
    for place in [Place::Content, Place::Attribute] {
        assert_eq!(
            Escape::text(text, place),
            one_by_one(text, place),
            "{text:?}"
        );
    }
}

#[test]
fn every_character() {
    for character in '\0'..=char::MAX {
        same(character.encode_utf8(&mut [0; 4]));
    }
}

/// Each next to each other, and around the 32 bytes that are looked at
/// together.
#[test]
fn characters_beside_each_other() {
    let pieces = [
        "",
        "a",
        "&",
        "<",
        ">",
        "\"",
        "\n",
        "\r",
        "\u{1}",
        "\u{85}",
        "é",
        "\u{200B}",
        "\u{200D}",
        "’",
        "\u{FEFF}",
        "\u{FFFB}",
        "\u{FFFD}",
        "\u{FFFE}",
        "\u{FFFF}",
        "\u{1FFFE}",
        "😀",
    ];
    for before in [0, 30, 31, 32] {
        let before = "x".repeat(before);
        for first in pieces {
            for second in pieces {
                for third in pieces {
                    same(&format!("{before}{first}{second}{third}"));
                }
            }
        }
    }
}
