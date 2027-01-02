// SPDX-License-Identifier: Apache-2.0
//! The tagged values of a native body slice (`SolidCraft` `SCBREP05`).
//!
//! A slice is the eight-byte signature, then one tagged value. A tag byte
//! selects null (0), false (1), true (2), a signed (3) or unsigned (4)
//! 64-bit integer, a binary64 (5), a UTF-8 string (6), an array (7) or an
//! object (8). Numbers are eight little-endian bytes; strings and
//! collections carry a 32-bit little-endian length, and object keys are
//! length-prefixed UTF-8 in strictly increasing byte order. The reader
//! refuses an unknown tag, a non-finite number, a duplicate or unsorted key,
//! a value past the slice limits, and trailing bytes.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;
use serde_json::{Map, Number, Value};

pub(super) const SIGNATURE: &[u8; 8] = b"SCBREP05";
// resource-cap: MAX_DEPTH = 2
const MAX_DEPTH: usize = 48;
// resource-cap: MAX_VALUES = 2
const MAX_VALUES: usize = 20_000_000;
// resource-cap: MAX_ITEMS = 2
const MAX_ITEMS: usize = 1_000_000;
// resource-cap: MAX_STRING = 2
const MAX_STRING: usize = 1 << 20;

const TAG_NULL: u8 = 0;
const TAG_FALSE: u8 = 1;
const TAG_TRUE: u8 = 2;
const TAG_SIGNED: u8 = 3;
const TAG_UNSIGNED: u8 = 4;
const TAG_FLOAT: u8 = 5;
const TAG_STRING: u8 = 6;
const TAG_ARRAY: u8 = 7;
const TAG_OBJECT: u8 = 8;

pub(super) fn read(slice: View<'_>) -> Result<Value, CodecError> {
    let mut view = slice;
    if view.take(SIGNATURE.len()) != Some(SIGNATURE.as_slice()) {
        return Err(CodecError::malformed(
            "body slice does not start with SCBREP05",
        ));
    }
    let mut reader = Reader { view, values: 0 };
    let value = reader.value(0)?;
    if !reader.view.is_empty() {
        return Err(CodecError::malformed(
            "body slice has bytes after its tagged value",
        ));
    }
    Ok(value)
}

struct Reader<'a> {
    view: View<'a>,
    values: usize,
}

fn truncated() -> CodecError {
    CodecError::malformed("body slice ends inside a tagged value")
}

impl Reader<'_> {
    fn length(&mut self, limit: usize, what: &str) -> Result<usize, CodecError> {
        let length = self.view.u32_le().ok_or_else(truncated)?;
        let length = usize::try_from(length)
            .map_err(|_| CodecError::malformed(format_args!("body slice {what} length")))?;
        if length > limit || length > self.view.remaining() {
            return Err(CodecError::malformed(format_args!(
                "body slice {what} of {length} entries exceeds its limit or the slice"
            )));
        }
        Ok(length)
    }

    fn string(&mut self) -> Result<String, CodecError> {
        let length = self.length(MAX_STRING, "string")?;
        let bytes = self.view.take(length).ok_or_else(truncated)?;
        String::from_utf8(bytes.to_vec())
            .map_err(|_| CodecError::malformed("body slice string is not UTF-8"))
    }

    fn value(&mut self, depth: usize) -> Result<Value, CodecError> {
        self.values = self
            .values
            .checked_add(1)
            .filter(|count| *count <= MAX_VALUES)
            .ok_or_else(|| CodecError::malformed("body slice holds too many values"))?;
        let tag = self.view.u8().ok_or_else(truncated)?;
        Ok(match tag {
            TAG_NULL => Value::Null,
            TAG_FALSE => Value::Bool(false),
            TAG_TRUE => Value::Bool(true),
            TAG_SIGNED => Value::Number(self.view.i64_le().ok_or_else(truncated)?.into()),
            TAG_UNSIGNED => Value::Number(self.view.u64_le().ok_or_else(truncated)?.into()),
            TAG_FLOAT => {
                let number = self.view.f64_le().ok_or_else(truncated)?;
                Value::Number(
                    Number::from_f64(number)
                        .ok_or_else(|| CodecError::malformed("body slice number is not finite"))?,
                )
            }
            TAG_STRING => Value::String(self.string()?),
            TAG_ARRAY | TAG_OBJECT => {
                if depth >= MAX_DEPTH {
                    return Err(CodecError::malformed("body slice nests too deeply"));
                }
                if tag == TAG_ARRAY {
                    let count = self.length(MAX_ITEMS, "array")?;
                    let count = self
                        .view
                        .counted(cadmpeg_core::decode::u64_from_index(count), 1)
                        .ok_or_else(|| {
                            CodecError::malformed("body slice array exceeds remaining bytes")
                        })?
                        .get();
                    let mut items = Vec::new();
                    let next_depth = depth
                        .checked_add(1)
                        .ok_or_else(|| CodecError::malformed("body slice nests too deeply"))?;
                    for _ in 0..count {
                        items.push(self.value(next_depth)?);
                    }
                    Value::Array(items)
                } else {
                    let count = self.length(MAX_ITEMS, "object")?;
                    let count = self
                        .view
                        .counted(cadmpeg_core::decode::u64_from_index(count), 5)
                        .ok_or_else(|| {
                            CodecError::malformed("body slice object exceeds remaining bytes")
                        })?
                        .get();
                    let mut members = Map::new();
                    let mut last: Option<String> = None;
                    let next_depth = depth
                        .checked_add(1)
                        .ok_or_else(|| CodecError::malformed("body slice nests too deeply"))?;
                    for _ in 0..count {
                        let key = self.string()?;
                        if last.as_ref().is_some_and(|last| *last >= key) {
                            return Err(CodecError::malformed(
                                "body slice object keys are duplicate or unsorted",
                            ));
                        }
                        let value = self.value(next_depth)?;
                        last = Some(key.clone());
                        members.insert(key, value);
                    }
                    Value::Object(members)
                }
            }
            other => {
                return Err(CodecError::malformed(format_args!(
                    "body slice tag {other} is unknown"
                )))
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slice(body: &[u8]) -> Vec<u8> {
        let mut bytes = SIGNATURE.to_vec();
        bytes.extend_from_slice(body);
        bytes
    }

    fn key(name: &str) -> Vec<u8> {
        let mut bytes = u32::try_from(name.len()).unwrap().to_le_bytes().to_vec();
        bytes.extend_from_slice(name.as_bytes());
        bytes
    }

    #[test]
    fn malformed_slices_are_refused() {
        let unsorted = {
            let mut body = vec![TAG_OBJECT, 2, 0, 0, 0];
            body.extend(key("b"));
            body.push(TAG_NULL);
            body.extend(key("a"));
            body.push(TAG_NULL);
            body
        };
        let mut nan = vec![TAG_FLOAT];
        nan.extend(f64::NAN.to_le_bytes());
        let cases: [Vec<u8>; 5] = [
            vec![9],
            vec![TAG_NULL, TAG_NULL],
            vec![TAG_ARRAY, 0xff, 0xff, 0xff, 0x7f],
            unsorted,
            nan,
        ];
        for body in cases {
            let bytes = slice(&body);
            assert!(read(View::over_retained(&bytes)).is_err(), "{body:?}");
        }
        assert!(read(View::over_retained(b"SCMESH01\x00")).is_err());
    }

    #[test]
    fn nesting_past_the_limit_is_refused() {
        let mut body = [TAG_ARRAY, 1, 0, 0, 0].repeat(MAX_DEPTH + 1);
        body.push(TAG_NULL);
        let bytes = slice(&body);
        assert!(read(View::over_retained(&bytes)).is_err());
    }
}
