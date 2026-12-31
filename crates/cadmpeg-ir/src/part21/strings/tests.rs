// SPDX-License-Identifier: Apache-2.0
//! Part 21 string codec tests.

use super::{decode, encode, DirectText};

#[test]
fn string_codec_decodes_all_part21_escape_forms_and_round_trips_unicode() {
    assert_eq!(decode(b"it''s", DirectText::Latin1).unwrap(), "it's");
    assert_eq!(decode(b"a\\\\b", DirectText::Latin1).unwrap(), "a\\b");
    assert_eq!(decode(b"\\X\\E9", DirectText::Latin1).unwrap(), "é");
    assert_eq!(
        decode(b"\\X2\\03A9\\X0\\", DirectText::Latin1).unwrap(),
        "Ω"
    );
    assert_eq!(
        decode(b"\\X4\\0001F642\\X0\\", DirectText::Latin1).unwrap(),
        "🙂"
    );
    assert_eq!(decode(b"\\S\\D", DirectText::Latin1).unwrap(), "Ä");
    assert_eq!(decode(b"\\PA\\\\S\\D", DirectText::Latin1).unwrap(), "Ä");
    assert_eq!(decode(b"\\PB\\\\S\\A", DirectText::Latin1).unwrap(), "Á");
    assert_eq!(decode(b"\\PC\\\\S\\!", DirectText::Latin1).unwrap(), "Ħ");
    assert_eq!(decode(b"\\PD\\\\S\\!", DirectText::Latin1).unwrap(), "Ą");
    assert_eq!(decode(b"\\PE\\\\S\\0", DirectText::Latin1).unwrap(), "А");
    assert_eq!(decode(b"\\PF\\\\S\\G", DirectText::Latin1).unwrap(), "ا");
    assert_eq!(decode(b"\\PG\\\\S\\A", DirectText::Latin1).unwrap(), "Α");
    assert_eq!(decode(b"\\PH\\\\S\\`", DirectText::Latin1).unwrap(), "א");
    assert_eq!(decode(b"\\PI\\\\S\\P", DirectText::Latin1).unwrap(), "Ğ");
    assert_eq!(
        decode(b"line\\N\\text\\F\\tail", DirectText::Latin1).unwrap(),
        "linetexttail"
    );
    assert_eq!(decode(b"caf\xC3\xA9", DirectText::Utf8).unwrap(), "café");
    assert_eq!(
        decode(b"caf\xC3\xA9\\X2\\03A9\\X0\\", DirectText::Utf8).unwrap(),
        "caféΩ"
    );
    let error = decode(b"caf\xE9", DirectText::Utf8).unwrap_err();
    assert_eq!(error.message, "invalid UTF-8 direct string bytes");

    for text in ["ASCII", "it's \\ quoted", "café Ω 🙂"] {
        assert_eq!(
            decode(encode(text).as_bytes(), DirectText::Latin1).unwrap(),
            text
        );
    }
}

#[test]
fn wide_escape_streams_surrogate_pairs_and_rejects_isolated_surrogates() {
    assert_eq!(
        decode(b"\\X2\\D83DDE42\\X0\\", DirectText::Latin1).expect("valid UTF-16 surrogate pair"),
        "🙂"
    );
    let error =
        decode(b"\\X2\\D83D\\X0\\", DirectText::Latin1).expect_err("isolated high surrogate");
    assert_eq!(error.message, "wide escape contains an isolated surrogate");
    let error =
        decode(b"\\X2\\DE42\\X0\\", DirectText::Latin1).expect_err("isolated low surrogate");
    assert_eq!(error.message, "wide escape contains an isolated surrogate");
}

#[test]
fn control_bytes_are_dropped_inside_direct_text_runs_too() {
    assert_eq!(decode(b"\nab", DirectText::Utf8).unwrap(), "ab");
    assert_eq!(decode(b"a\nb", DirectText::Utf8).unwrap(), "ab");
    assert_eq!(decode(b"a\r\nb", DirectText::Latin1).unwrap(), "ab");
}

#[test]
fn a_hexadecimal_escape_takes_digits_and_no_sign() {
    for input in [
        b"\\X\\+5".as_slice(),
        b"\\X2\\+041\\X0\\",
        b"\\X4\\+0000041\\X0\\",
    ] {
        assert!(decode(input, DirectText::Latin1).is_err(), "{input:?}");
    }
}
