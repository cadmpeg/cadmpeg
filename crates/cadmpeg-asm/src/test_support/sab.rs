// SPDX-License-Identifier: Apache-2.0
//! Locate payload bytes when editing binary record fixtures.

use crate::kernel_header::RefWidth;
use crate::sab::{lex, Lexed, Record, Token};
use crate::stream_error::{StreamError, StreamFailure, StreamFormat};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

/// A framed record that states no byte extent.
pub fn record(index: usize, name: &str, tokens: Vec<Token>) -> Record {
    Record {
        index,
        name: name.into(),
        tokens: tokens.into(),
        offset: 0,
        len: 0,
    }
}

/// The surface record at slot 1 whose head is `head`.
pub fn surface_record(head: &str, tokens: Vec<Token>) -> Record {
    record(1, &format!("{head}-surface"), tokens)
}

fn framed(
    bytes: &[u8],
    start: usize,
    run: impl FnOnce(&DecodeContext<'_>) -> Result<Vec<Record>, StreamFailure>,
) -> Result<Vec<Record>, StreamError> {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::service())
        .map_err(|error| StreamError {
            format: StreamFormat::Binary,
            offset: start,
            reason: format!("fixture exceeds the service input limit: {error}"),
        })?;
    match run(&ctx) {
        Ok(records) => Ok(records),
        Err(
            StreamFailure::Parse(error)
            | StreamFailure::Malformed(error)
            | StreamFailure::NotImplemented(error),
        ) => Err(error),
        Err(StreamFailure::Operation(error)) => Err(StreamError {
            format: StreamFormat::Binary,
            offset: start,
            reason: format!("fixture context operation failed: {error}"),
        }),
        Err(StreamFailure::Resource(error)) => Err(StreamError {
            format: StreamFormat::Binary,
            offset: start,
            reason: format!(
                "fixture exhausted a resource: {}",
                cadmpeg_core::CodecError::ResourceLimit(error)
            ),
        }),
    }
}

/// Frame one fixture with the service decode policy.
pub fn frame(
    bytes: &[u8],
    start: usize,
    limit: usize,
    width: RefWidth,
) -> Result<Vec<Record>, StreamError> {
    framed(bytes, start, |ctx| {
        crate::sab::frame(ctx, bytes, start, limit, width, None)
    })
}

/// Frame a fixture whose final record ends at the enclosing byte boundary.
pub fn frame_history(
    bytes: &[u8],
    start: usize,
    limit: usize,
    width: RefWidth,
) -> Result<Vec<Record>, StreamError> {
    framed(bytes, start, |ctx| {
        crate::sab::frame_history(ctx, bytes, start, limit, width, None)
    })
}

fn name_chain(bytes: &mut Vec<u8>, chain: &[&str]) {
    for (index, part) in chain.iter().enumerate() {
        let tag = if index + 1 == chain.len() { 0x0d } else { 0x0e };
        bytes.extend_from_slice(&[tag, u8::try_from(part.len()).expect("a short name")]);
        bytes.extend_from_slice(part.as_bytes());
    }
}

/// The framed history record with name `chain` and entity `references`,
/// wrapped by the `End-of-ASM-History-Section` chain when `wrapped`.
pub fn framed_history_record(wrapped: bool, chain: &[&str], references: &[i64]) -> Record {
    let mut bytes = Vec::new();
    if wrapped {
        name_chain(&mut bytes, &["End", "of", "ASM", "History", "Section"]);
    }
    name_chain(&mut bytes, chain);
    for reference in references {
        bytes.push(0x0c);
        bytes.extend_from_slice(&reference.to_le_bytes());
    }
    bytes.push(0x11);
    let mut records = frame_history(&bytes, 0, bytes.len(), RefWidth::Eight)
        .expect("a generated history record frames");
    assert_eq!(records.len(), 1);
    records.remove(0)
}

/// Byte offsets of payload tokens with `tag` inside one framed record.
pub fn payload_token_offsets(
    bytes: &[u8],
    record: &Record,
    ref_width: RefWidth,
    tag: u8,
) -> Result<Vec<usize>, StreamError> {
    let end = record
        .offset
        .checked_add(record.len)
        .ok_or_else(|| StreamError {
            format: StreamFormat::Binary,
            offset: record.offset,
            reason: "record byte extent overflows".to_owned(),
        })?;
    let bytes = bytes.get(..end).ok_or_else(|| StreamError {
        format: StreamFormat::Binary,
        offset: record.offset,
        reason: "record byte extent exceeds the available stream".to_owned(),
    })?;
    let mut position = record.offset;
    let mut offsets = Vec::new();
    while position < end {
        let token_offset = position;
        let (token, next) = lex(bytes, position, ref_width)?;
        if bytes[token_offset] == tag && matches!(&token, Lexed::Value(_) | Lexed::Str(_)) {
            offsets.push(token_offset);
        }
        position = next;
        if matches!(&token, Lexed::Terminator) {
            break;
        }
    }
    Ok(offsets)
}

/// The tokens that `text` writes, separated by white space: `{` and `}` open
/// and close a subtype scope, `T` and `F` are booleans, `L5` is an integer,
/// `E5` an enum, `P1,2,3` a position, `V1,2,3` a vector, `"name"` a string, a
/// number with a decimal point a double, and each other word an identifier.
#[cfg(test)]
pub(crate) fn tokens(text: &str) -> Vec<Token> {
    let triple = |rest: &str| -> Option<[f64; 3]> {
        let lanes: Vec<f64> = rest
            .split(',')
            .map(|lane| lane.parse().ok())
            .collect::<Option<_>>()?;
        lanes.try_into().ok()
    };
    text.split_whitespace()
        .map(|word| match word {
            "{" => Token::SubtypeOpen,
            "}" => Token::SubtypeClose,
            "T" => Token::True,
            "F" => Token::False,
            _ => {
                let rest = word.get(1..).unwrap_or_default();
                let tagged = match word.as_bytes()[0] {
                    b'L' => rest.parse().ok().map(Token::Long),
                    b'E' => rest.parse().ok().map(Token::Enum),
                    b'P' => triple(rest).map(Token::Position),
                    b'V' => triple(rest).map(Token::Vector3),
                    b'"' => Some(Token::Str(rest.trim_end_matches('"').into())),
                    _ if word.contains('.') => word.parse().ok().map(Token::Double),
                    _ => None,
                };
                tagged.unwrap_or_else(|| Token::Ident(word.into()))
            }
        })
        .collect()
}

/// The payload bytes that store `tokens`.
#[cfg(test)]
pub(crate) fn token_bytes(tokens: &[Token], width: RefWidth) -> Vec<u8> {
    use super::carrier::put_int;

    let mut bytes = Vec::new();
    for token in tokens {
        let mut put = |tag: u8, payload: &[u8]| {
            bytes.push(tag);
            bytes.extend_from_slice(payload);
        };
        match token {
            Token::True => put(0x0a, &[]),
            Token::False => put(0x0b, &[]),
            Token::SubtypeOpen => put(0x0f, &[]),
            Token::SubtypeClose => put(0x10, &[]),
            Token::Double(value) => put(0x06, &value.to_le_bytes()),
            Token::Ident(name) => {
                put(0x0d, &[u8::try_from(name.len()).expect("a short name")]);
                bytes.extend_from_slice(name.as_bytes());
            }
            Token::Long(value) => put_int(&mut bytes, width, 0x04, *value),
            Token::Enum(value) => put_int(&mut bytes, width, 0x15, *value),
            other => panic!("no byte form for {other:?}"),
        }
    }
    bytes
}
