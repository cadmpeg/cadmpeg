// SPDX-License-Identifier: Apache-2.0
//! Content hashing helpers shared by codecs.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use serde::Serialize;
use sha2::{Digest, Sha256};

pub mod digest;
#[doc(hidden)]
pub mod finite_json;
pub mod spooled;

use finite_json::CanonicalJsonError;

/// Returns the SHA-256 digest of `bytes`.
#[must_use]
pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// Returns the lowercase hexadecimal SHA-256 digest of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut text = [0; 64];
    lower_hex(&sha256(bytes), &mut text).to_owned()
}

fn lower_hex<'o>(bytes: &[u8], out: &'o mut [u8]) -> &'o str {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let Some(out_len) = bytes.len().checked_mul(2_usize) else {
        return "";
    };
    let Some(out) = out.get_mut(..out_len) else {
        return "";
    };
    for (pair, &byte) in out.chunks_exact_mut(2).zip(bytes) {
        pair[0] = DIGITS[usize::from(byte >> 4)];
        pair[1] = DIGITS[usize::from(byte & 0xf)];
    }
    std::str::from_utf8(out).unwrap_or_default()
}

pub(crate) fn canonical_refusal<T: Serialize + ?Sized>(value: &T) -> Option<CanonicalJsonError> {
    let refusal = finite_json::write_json(
        finite_json::admission::CanonicalAdmission::unlimited(),
        finite_json::JsonFloats::Canonical,
        None,
        &mut std::io::sink(),
        value,
    )
    .err();
    crate::bounds::take_expression_past();
    refusal
}

/// Borrowed bytes displayed and serialized as two lowercase hexadecimal digits per byte.
pub struct LowerHex<'a>(pub &'a [u8]);

impl std::fmt::Display for LowerHex<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut text = [0; 128];
        for chunk in self.0.chunks(text.len() / 2) {
            formatter.write_str(lower_hex(chunk, &mut text))?;
        }
        Ok(())
    }
}

impl Serialize for LowerHex<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

#[cfg(test)]
mod tests {
    use super::sha256_hex;

    #[test]
    fn lower_hex_displays_bytes_past_one_chunk() {
        let bytes: Vec<u8> = (0..=255).collect();
        let expected = bytes.iter().fold(String::new(), |mut text, byte| {
            use std::fmt::Write as _;
            write!(text, "{byte:02x}").unwrap();
            text
        });
        assert_eq!(super::LowerHex(&bytes).to_string(), expected);
    }

    #[test]
    fn encodes_sha256_as_lowercase_hexadecimal() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
