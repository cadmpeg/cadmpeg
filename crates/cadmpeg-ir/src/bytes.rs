// SPDX-License-Identifier: Apache-2.0
//! Serde adapter for byte vectors represented as base64 strings.
//!
//! Apply this module with `#[serde(with = "crate::bytes")]` on a `Vec<u8>`
//! field.

use std::fmt;

use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{de::Visitor, Deserializer, Serializer};

pub(crate) fn serialize<S>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    serializer.collect_str(&Base64Text(bytes))
}

struct Base64Text<'a>(&'a [u8]);

impl fmt::Display for Base64Text<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        encode_base64(self.0, cadmpeg_core::parallelism(), 1 << 20, |text| {
            formatter.write_str(text)
        })
    }
}

fn encodes_in_parallel(bytes: &[u8], workers: usize) -> bool {
    bytes.len() >= 1 << 20 && workers > 1 && !cfg!(target_arch = "wasm32")
}

fn encode_base64<E>(
    bytes: &[u8],
    workers: usize,
    triples: usize,
    mut write: impl FnMut(&str) -> Result<(), E>,
) -> Result<(), E> {
    const SMALL_INPUT: usize = 768;
    const SMALL_OUTPUT: usize = 1024;
    if encodes_in_parallel(bytes, workers) {
        return encode_parallel(bytes, workers, triples, write);
    }
    let mut output = [0u8; SMALL_OUTPUT];
    if bytes.len() <= SMALL_INPUT {
        if let Ok(used) = STANDARD.encode_slice(bytes, &mut output) {
            if let Ok(text) = std::str::from_utf8(&output[..used]) {
                return write(text);
            }
        }
    }
    let chunk_size = 3 * triples;
    let mut output = String::with_capacity(4 * triples.min(bytes.len().div_ceil(3)));
    for chunk in bytes.chunks(chunk_size) {
        output.clear();
        STANDARD.encode_string(chunk, &mut output);
        write(&output)?;
    }
    Ok(())
}

fn encode_parallel<E>(
    bytes: &[u8],
    workers: usize,
    triples: usize,
    mut write: impl FnMut(&str) -> Result<(), E>,
) -> Result<(), E> {
    let size = 3 * bytes.len().div_ceil(12).min(triples);
    let mut written = Ok(());
    cadmpeg_core::parallelism::stream(
        bytes.len().div_ceil(size),
        workers,
        cadmpeg_core::parallelism::Window {
            items: 7,
            weight: 8 * 4 * triples,
        },
        |at| STANDARD.encode(&bytes[at * size..bytes.len().min((at + 1) * size)]),
        String::len,
        |_, text| {
            written = write(&text);
            written.is_ok()
        },
    );
    written
}

pub(crate) fn write_base64_streaming(
    bytes: &[u8],
    writer: &mut dyn std::io::Write,
    workers: usize,
) -> std::io::Result<()> {
    encode_base64(bytes, workers, 512 << 10, |text| {
        writer.write_all(text.as_bytes())
    })
}

pub(crate) fn deserialize<'de, D>(deserializer: D) -> Result<Vec<u8>, D::Error>
where
    D: Deserializer<'de>,
{
    struct Base64Visitor;

    impl<'de> Visitor<'de> for Base64Visitor {
        type Value = Vec<u8>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("a standard, padded base64 string")
        }

        fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
        where
            E: serde::de::Error,
        {
            STANDARD
                .decode(value)
                .map_err(|error| E::custom(format_args!("invalid base64 byte payload: {error}")))
        }

        fn visit_borrowed_str<E>(self, value: &'de str) -> Result<Self::Value, E>
        where
            E: serde::de::Error,
        {
            self.visit_str(value)
        }

        fn visit_string<E>(self, value: String) -> Result<Self::Value, E>
        where
            E: serde::de::Error,
        {
            self.visit_str(&value)
        }
    }

    deserializer.deserialize_str(Base64Visitor)
}

#[cfg(test)]
mod tests;
