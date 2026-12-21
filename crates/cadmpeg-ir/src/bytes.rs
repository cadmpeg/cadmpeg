// SPDX-License-Identifier: Apache-2.0
//! Serde adapter for byte vectors represented as base64 strings.
//!
//! Apply this module with `#[serde(with = "crate::bytes")]` on a `Vec<u8>`
//! field.

use std::fmt;

use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{de::Visitor, Deserializer, Serializer};

/// Serializes bytes as a standard, padded base64 string.
pub(crate) fn serialize<S>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    serializer.collect_str(&Base64Text(bytes))
}

struct Base64Text<'a>(&'a [u8]);

impl fmt::Display for Base64Text<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        const INPUT_CHUNK: usize = 768;
        const OUTPUT_CHUNK: usize = 1024;
        if self.0.len() >= 1 << 20
            && cadmpeg_core::parallelism() > 1
            && !cfg!(target_arch = "wasm32")
        {
            return encode_parallel(self.0, cadmpeg_core::parallelism(), formatter);
        }
        let mut output = [0u8; OUTPUT_CHUNK];
        for chunk in self.0.chunks(INPUT_CHUNK) {
            let used = STANDARD
                .encode_slice(chunk, &mut output)
                .map_err(|_| fmt::Error)?;
            let text = std::str::from_utf8(&output[..used]).map_err(|_| fmt::Error)?;
            formatter.write_str(text)?;
        }
        Ok(())
    }
}

fn encode_parallel(bytes: &[u8], workers: usize, out: &mut dyn fmt::Write) -> fmt::Result {
    // Only the last chunk may need padding. Eight full chunks encode to 32 MiB.
    let size = 3 * bytes.len().div_ceil(12).min(1 << 20);
    let mut written = Ok(());
    cadmpeg_core::parallelism::stream(
        bytes.len().div_ceil(size),
        workers,
        cadmpeg_core::parallelism::Window {
            items: 7,
            weight: 32 << 20,
        },
        |at| STANDARD.encode(&bytes[at * size..bytes.len().min((at + 1) * size)]),
        String::len,
        |_, text| {
            written = out.write_str(&text);
            written.is_ok()
        },
    );
    written
}

/// Streams `bytes` as a standard, padded base64 string directly to `writer`
/// in chunks of at most 2 MiB, avoiding a full-payload encoded buffer.
pub(crate) fn write_base64_streaming(
    bytes: &[u8],
    writer: &mut dyn std::io::Write,
    workers: usize,
) -> std::io::Result<()> {
    const STREAM_INPUT_CHUNK: usize = 3 * (512 << 10);
    if bytes.len() >= 1 << 20 && workers > 1 && !cfg!(target_arch = "wasm32") {
        let size = 3 * bytes.len().div_ceil(12).min(512 << 10);
        let mut outcome: std::io::Result<()> = Ok(());
        cadmpeg_core::parallelism::stream(
            bytes.len().div_ceil(size),
            workers,
            cadmpeg_core::parallelism::Window {
                items: 7,
                weight: 16 << 20,
            },
            |at| STANDARD.encode(&bytes[at * size..bytes.len().min((at + 1) * size)]),
            String::len,
            |_, text| {
                if let Err(err) = writer.write_all(text.as_bytes()) {
                    outcome = Err(err);
                    false
                } else {
                    true
                }
            },
        );
        return outcome;
    }
    let mut output = String::with_capacity(2 << 20);
    for chunk in bytes.chunks(STREAM_INPUT_CHUNK) {
        output.clear();
        STANDARD.encode_string(chunk, &mut output);
        writer.write_all(output.as_bytes())?;
    }
    Ok(())
}

/// Deserializes a standard, padded base64 string into bytes.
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
