// SPDX-License-Identifier: Apache-2.0
//! Tests for `#[derive(cadmpeg_derive::WireCode)]`.

use cadmpeg_derive::WireCode;

#[derive(Debug, Clone, Copy, PartialEq, Eq, WireCode)]
#[repr(u8)]
#[wire(repr = usize, method = index)]
enum Arena {
    Zero = 0,
    One = 1,
    Two = 2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, WireCode)]
#[wire(repr = u8, start = 3, method = ordinal)]
enum Pass {
    First,
    Second,
    Third,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, WireCode)]
#[wire(repr = char, error = "bad char code")]
enum CharCode {
    #[wire(code = 'V')]
    V,
    #[wire(code = 'I')]
    I,
    #[wire(code = 'U')]
    U,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, WireCode)]
#[wire(repr = u8, start = 0x5b, error_fmt = "code {value:#x} out of range")]
enum HexCode {
    A,
    B,
    #[wire(code = b'S')]
    Solid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, WireCode)]
#[repr(u32)]
#[wire(
    repr = u32,
    method = code,
    try_from = u64,
    error_fmt = "invalid discriminator {value}"
)]
enum WideCode {
    Zero = 0,
    One = 1,
    Four = 4,
}

#[test]
fn ordinal_and_index_methods_match_codes() {
    assert_eq!(
        [Arena::Zero.index(), Arena::One.index(), Arena::Two.index()],
        [0, 1, 2]
    );
    assert_eq!(
        [
            Pass::First.ordinal(),
            Pass::Second.ordinal(),
            Pass::Third.ordinal()
        ],
        [3, 4, 5]
    );
}

#[test]
fn char_and_hex_codes_round_trip_and_format_errors() {
    for (variant, wire) in [(CharCode::V, 'V'), (CharCode::I, 'I'), (CharCode::U, 'U')] {
        assert_eq!(char::from(variant), wire);
        assert_eq!(CharCode::try_from(wire), Ok(variant));
    }
    assert_eq!(CharCode::try_from('X'), Err("bad char code"));

    for (variant, wire) in [
        (HexCode::A, 0x5b),
        (HexCode::B, 0x5c),
        (HexCode::Solid, b'S'),
    ] {
        assert_eq!(u8::from(variant), wire);
        assert_eq!(HexCode::try_from(wire), Ok(variant));
    }
    assert_eq!(
        HexCode::try_from(0x5d),
        Err("code 0x5d out of range".to_owned())
    );
}

#[test]
fn wider_try_from_preserves_code_and_error() {
    assert_eq!(WideCode::Zero.code(), 0);
    assert_eq!(WideCode::Four.code(), 4);
    assert_eq!(WideCode::try_from(1_u64), Ok(WideCode::One));
    assert_eq!(
        WideCode::try_from(9_u64),
        Err("invalid discriminator 9".to_owned())
    );
}
