// SPDX-License-Identifier: Apache-2.0

use super::{TextCapacity, TextUnit};

const UTF8: TextCapacity = TextCapacity::new("name", TextUnit::Utf8Byte, 4);
const UTF16: TextCapacity = TextCapacity::new("name", TextUnit::Utf16CodeUnit, 3);

#[test]
fn a_multibyte_utf8_character_is_never_split() {
    // "ab" + U+00E9 (2 bytes) + U+20AC (3 bytes): the euro sign starts at byte 4.
    let fitted = UTF8.fit("ab\u{e9}\u{20ac}");
    assert_eq!(
        (fitted.text, fitted.units, fitted.stated_units),
        ("ab\u{e9}", 4, 7)
    );
    let fitted = TextCapacity::new("name", TextUnit::Utf8Byte, 3).fit("ab\u{e9}");
    assert_eq!((fitted.text, fitted.units), ("ab", 2));
}

#[test]
fn a_utf16_surrogate_pair_is_never_split() {
    // U+1F600 is two UTF-16 code units; at width 3 only "ab" fits before it.
    let fitted = UTF16.fit("ab\u{1f600}c");
    assert_eq!(
        (fitted.text, fitted.units, fitted.stated_units),
        ("ab", 2, 5)
    );
    let fitted = TextCapacity::new("name", TextUnit::Utf16CodeUnit, 4).fit("ab\u{1f600}c");
    assert_eq!((fitted.text, fitted.units), ("ab\u{1f600}", 4));
}

#[test]
fn a_zero_width_field_holds_the_empty_text() {
    let fitted = TextCapacity::new("name", TextUnit::Utf16CodeUnit, 0).fit("a");
    assert_eq!((fitted.text, fitted.units, fitted.stated_units), ("", 0, 1));
    let fitted = TextCapacity::new("name", TextUnit::Utf16CodeUnit, 0).fit("");
    assert!(!fitted.was_cut());
}
