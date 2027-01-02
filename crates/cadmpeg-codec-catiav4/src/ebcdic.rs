// SPDX-License-Identifier: Apache-2.0
//! EBCDIC CP037 decoding helpers for CATIA V4 header records.
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]
//! IBM EBCDIC code page 037 (US/Canada) decoding helpers for CATIA V4 header
//! records.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

/// Printable ASCII mapping for IBM EBCDIC code page 037 (`CP037`).
const CP037_PRINTABLE: [Option<u8>; 256] = [
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    Some(b' '),
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    Some(b'.'),
    Some(b'<'),
    Some(b'('),
    Some(b'+'),
    Some(b'|'),
    Some(b'&'),
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    Some(b'!'),
    Some(b'$'),
    Some(b'*'),
    Some(b')'),
    Some(b';'),
    None,
    Some(b'-'),
    Some(b'/'),
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    Some(b','),
    Some(b'%'),
    Some(b'_'),
    Some(b'>'),
    Some(b'?'),
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    Some(b'`'),
    Some(b':'),
    Some(b'#'),
    Some(b'@'),
    Some(b'\''),
    Some(b'='),
    Some(b'"'),
    None,
    Some(b'a'),
    Some(b'b'),
    Some(b'c'),
    Some(b'd'),
    Some(b'e'),
    Some(b'f'),
    Some(b'g'),
    Some(b'h'),
    Some(b'i'),
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    Some(b'j'),
    Some(b'k'),
    Some(b'l'),
    Some(b'm'),
    Some(b'n'),
    Some(b'o'),
    Some(b'p'),
    Some(b'q'),
    Some(b'r'),
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    Some(b'~'),
    Some(b's'),
    Some(b't'),
    Some(b'u'),
    Some(b'v'),
    Some(b'w'),
    Some(b'x'),
    Some(b'y'),
    Some(b'z'),
    None,
    None,
    None,
    None,
    None,
    None,
    Some(b'^'),
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    Some(b'['),
    Some(b']'),
    None,
    None,
    None,
    None,
    Some(b'{'),
    Some(b'A'),
    Some(b'B'),
    Some(b'C'),
    Some(b'D'),
    Some(b'E'),
    Some(b'F'),
    Some(b'G'),
    Some(b'H'),
    Some(b'I'),
    None,
    None,
    None,
    None,
    None,
    None,
    Some(b'}'),
    Some(b'J'),
    Some(b'K'),
    Some(b'L'),
    Some(b'M'),
    Some(b'N'),
    Some(b'O'),
    Some(b'P'),
    Some(b'Q'),
    Some(b'R'),
    None,
    None,
    None,
    None,
    None,
    None,
    Some(b'\\'),
    None,
    Some(b'S'),
    Some(b'T'),
    Some(b'U'),
    Some(b'V'),
    Some(b'W'),
    Some(b'X'),
    Some(b'Y'),
    Some(b'Z'),
    None,
    None,
    None,
    None,
    None,
    None,
    Some(b'0'),
    Some(b'1'),
    Some(b'2'),
    Some(b'3'),
    Some(b'4'),
    Some(b'5'),
    Some(b'6'),
    Some(b'7'),
    Some(b'8'),
    Some(b'9'),
    None,
    None,
    None,
    None,
    None,
    None,
];

/// Decodes an EBCDIC `CP037` byte slice into a trimmed printable ASCII string.
///
/// Stops at the first NUL byte (`0x00`) and trims trailing EBCDIC spaces
/// (`0x40`). Returns `None` if the slice contains an unmapped byte before the
/// terminator or if the trimmed result is empty.
pub(crate) fn decode_cp037_trimmed(raw: &[u8]) -> Option<String> {
    let mut out = Vec::new();
    if out.try_reserve_exact(raw.len()).is_err() {
        return None;
    }
    for &byte in raw {
        if byte == 0 {
            break;
        }
        let ch = CP037_PRINTABLE.get(usize::from(byte)).copied().flatten()?;
        out.push(ch);
    }
    while out.last() == Some(&b' ') {
        out.pop();
    }
    if out.is_empty() {
        None
    } else {
        String::from_utf8(out).ok()
    }
}

/// Encodes printable ASCII bytes as EBCDIC `CP037` for tests and fixtures.
#[cfg(test)]
pub(crate) fn encode_cp037(text: &str) -> Vec<u8> {
    text.bytes()
        .map(|target| {
            CP037_PRINTABLE
                .iter()
                .position(|entry| *entry == Some(target))
                .and_then(|idx| u8::try_from(idx).ok())
                .unwrap_or(0x40)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{decode_cp037_trimmed, encode_cp037};

    #[test]
    fn cp037_round_trips_printable_identifiers() {
        let samples = [
            "MODEL-01",
            "ASCI",
            "03.10000.12.3400.00000.00.0000.00000.000",
        ];
        for sample in samples {
            let mut padded = encode_cp037(sample);
            padded.resize(40, 0x40);
            assert_eq!(decode_cp037_trimmed(&padded).as_deref(), Some(sample));
        }
        assert_eq!(decode_cp037_trimmed(&[0x40; 8]), None);
        assert_eq!(decode_cp037_trimmed(&[0x00, 0xC1]), None);
    }
}
