// SPDX-License-Identifier: Apache-2.0
//! Serde adapter for byte vectors represented as base64 strings.
//!
//! Apply this module with `#[serde(with = "crate::bytes")]` on a `Vec<u8>`
//! field.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::fmt;

use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{de::Visitor, Deserializer, Serializer};

/// Bytes read from their base64 string, for a reader that admits them.
#[derive(serde::Deserialize)]
#[serde(transparent)]
pub(crate) struct Base64Bytes(#[serde(with = "self")] pub(crate) Vec<u8>);

pub(crate) fn serialize<S>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    serializer.collect_str(&Base64Text(bytes))
}

struct Base64Text<'a>(&'a [u8]);

impl fmt::Display for Base64Text<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        encode_base64(
            self.0,
            cadmpeg_core::parallelism(),
            1 << 20,
            false,
            || fmt::Error,
            |text| formatter.write_str(text),
        )
    }
}

fn encodes_in_parallel(bytes: &[u8], workers: usize) -> bool {
    bytes.len() >= 1 << 20 && workers > 1 && !cfg!(target_arch = "wasm32")
}

fn encode_base64<E>(
    bytes: &[u8],
    workers: usize,
    triples: usize,
    large_buffer: bool,
    on_error: fn() -> E,
    mut write: impl FnMut(&str) -> Result<(), E>,
) -> Result<(), E> {
    if encodes_in_parallel(bytes, workers) {
        return encode_parallel(bytes, workers, triples, write);
    }
    if large_buffer {
        let mut output = triples
            .min(bytes.chunks(3).len())
            .checked_mul(4_usize)
            .map_or_else(String::new, String::with_capacity);
        if let Some(chunk_len) = triples.checked_mul(3_usize).filter(|&len| len > 0) {
            for chunk in bytes.chunks(chunk_len) {
                output.clear();
                STANDARD.encode_string(chunk, &mut output);
                write(&output)?;
            }
        } else {
            output.clear();
            STANDARD.encode_string(bytes, &mut output);
            write(&output)?;
        }
        return Ok(());
    }
    let mut output = [0u8; 1024];
    for chunk in bytes.chunks(768) {
        let used = STANDARD
            .encode_slice(chunk, &mut output)
            .map_err(|_| on_error())?;
        let text = std::str::from_utf8(&output[..used]).map_err(|_| on_error())?;
        write(text)?;
    }
    Ok(())
}

fn encode_parallel<E>(
    bytes: &[u8],
    workers: usize,
    triples: usize,
    mut write: impl FnMut(&str) -> Result<(), E>,
) -> Result<(), E> {
    let Some(size) = bytes
        .chunks(12)
        .len()
        .min(triples)
        .checked_mul(3_usize)
        .filter(|&size| size > 0)
    else {
        return write(&STANDARD.encode(bytes));
    };
    let Some(weight) = triples.checked_mul(32_usize) else {
        return write(&STANDARD.encode(bytes));
    };
    let mut written = Ok(());
    cadmpeg_core::parallelism::stream(
        bytes.chunks(size).len(),
        workers,
        cadmpeg_core::parallelism::Window { items: 7, weight },
        |at| {
            let start = at.checked_mul(size).unwrap_or(bytes.len());
            let end = at
                .checked_add(1_usize)
                .and_then(|next| next.checked_mul(size))
                .map_or(bytes.len(), |limit| bytes.len().min(limit));
            STANDARD.encode(bytes.get(start..end).unwrap_or_default())
        },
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
    encode_base64(
        bytes,
        workers,
        512 << 10,
        true,
        || std::io::Error::other("base64 encoding failed"),
        |text| writer.write_all(text.as_bytes()),
    )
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

pub(crate) mod arc_bytes {
    use std::sync::Arc;

    use serde::{Deserializer, Serializer};

    pub(crate) fn serialize<S>(bytes: &Arc<[u8]>, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        super::serialize(bytes, serializer)
    }

    pub(crate) fn deserialize<'de, D>(deserializer: D) -> Result<Arc<[u8]>, D::Error>
    where
        D: Deserializer<'de>,
    {
        super::deserialize(deserializer).map(Arc::from)
    }
}

#[cfg(test)]
mod tests;
