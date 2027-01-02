// SPDX-License-Identifier: Apache-2.0
//! Bounded `MessagePack` value decoder shared by container codecs.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::convert::{f64_from_i64, f64_from_u64};
use cadmpeg_core::decode::{index_from_u32, View};
use cadmpeg_core::CodecError;

// resource-cap: MAX_MSGPACK_DEPTH = 2
const MAX_MSGPACK_DEPTH: usize = 64;
// resource-cap: MAX_MSGPACK_ITEMS = 4
const MAX_MSGPACK_ITEMS: usize = 1 << 20;

/// Owned decoded `MessagePack` value.
#[derive(Debug, Clone, PartialEq)]
pub enum MsgPackValue {
    /// `MessagePack` nil (`0xc0`).
    Nil,
    /// `MessagePack` boolean (`0xc2` / `0xc3`).
    Bool(bool),
    /// Signed integer (`0xd0..=0xd3`, `0xe0..=0xff`).
    Int(i64),
    /// Unsigned integer (`0x00..=0x7f`, `0xcc..=0xcf`).
    Uint(u64),
    /// IEEE 754 float (`0xca` / `0xcb`), widened to `f64`.
    Float(f64),
    /// UTF-8 string (`0xa0..=0xbf`, `0xd9..=0xdb`).
    Str(String),
    /// Raw byte array (`0xc4..=0xc6`).
    Bin(Vec<u8>),
    /// Sequence (`0x90..=0x9f`, `0xdc` / `0xdd`).
    Array(Vec<MsgPackValue>),
    /// Key-value map (`0x80..=0x8f`, `0xde` / `0xdf`).
    Map(Vec<(MsgPackValue, MsgPackValue)>),
    /// Extension value (`0xc7..=0xc9`, `0xd4..=0xd8`).
    Ext {
        /// Extension type tag.
        tag: i8,
        /// Extension payload bytes.
        data: Vec<u8>,
    },
}

impl MsgPackValue {
    /// Returns the boolean payload, if this value is [`Self::Bool`].
    #[must_use]
    pub const fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(value) => Some(*value),
            _ => None,
        }
    }

    /// Returns the value as `i64` when representable.
    #[must_use]
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Int(value) => Some(*value),
            Self::Uint(value) => i64::try_from(*value).ok(),
            _ => None,
        }
    }

    /// Returns the value as `u64` when representable.
    #[must_use]
    pub fn as_u64(&self) -> Option<u64> {
        match self {
            Self::Uint(value) => Some(*value),
            Self::Int(value) => u64::try_from(*value).ok(),
            _ => None,
        }
    }

    /// Returns the value as `f64` when representable without rounding loss
    /// beyond [`f64_from_i64`] / [`f64_from_u64`].
    #[must_use]
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Float(value) => Some(*value),
            Self::Int(value) => f64_from_i64(*value),
            Self::Uint(value) => f64_from_u64(*value),
            _ => None,
        }
    }

    /// Returns the UTF-8 string slice, if this value is [`Self::Str`].
    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(text) => Some(text.as_str()),
            _ => None,
        }
    }

    /// Returns the array elements, if this value is [`Self::Array`].
    #[must_use]
    pub fn as_array(&self) -> Option<&[Self]> {
        match self {
            Self::Array(items) => Some(items.as_slice()),
            _ => None,
        }
    }
}

/// Decode one complete `MessagePack` value from `bytes`, rejecting trailing data.
pub fn decode(bytes: &[u8]) -> Result<MsgPackValue, CodecError> {
    let mut view = View::over_retained(bytes);
    let mut budget = MAX_MSGPACK_ITEMS;
    let value = decode_value(&mut view, 0, &mut budget)?;
    if !view.is_empty() {
        return Err(CodecError::malformed(format!(
            "MessagePack payload has {} trailing byte(s)",
            view.remaining()
        )));
    }
    Ok(value)
}

fn decode_value(
    view: &mut View<'_>,
    depth: usize,
    budget: &mut usize,
) -> Result<MsgPackValue, CodecError> {
    if depth > MAX_MSGPACK_DEPTH {
        return Err(CodecError::malformed("MessagePack nesting exceeds limit"));
    }
    *budget = budget
        .checked_sub(1)
        .ok_or_else(|| CodecError::malformed("MessagePack value count exceeds limit"))?;

    let marker = whole(view.u8())?;
    Ok(match marker {
        0x00..=0x7f => MsgPackValue::Uint(u64::from(marker)),
        0x80..=0x8f => read_map(view, usize::from(marker & 0x0f), depth, budget)?,
        0x90..=0x9f => read_array(view, usize::from(marker & 0x0f), depth, budget)?,
        0xa0..=0xbf => read_str(view, usize::from(marker & 0x1f))?,
        0xc0 => MsgPackValue::Nil,
        0xc1 => return Err(CodecError::malformed("MessagePack reserved marker 0xc1")),
        0xc2 => MsgPackValue::Bool(false),
        0xc3 => MsgPackValue::Bool(true),
        0xc4..=0xc6 => {
            let len = read_len(view, whole(marker.checked_sub(0xc4))?)?;
            MsgPackValue::Bin(whole(view.take(len))?.to_vec())
        }
        0xc7..=0xc9 => {
            let len = read_len(view, whole(marker.checked_sub(0xc7))?)?;
            read_ext(view, len)?
        }
        0xca => MsgPackValue::Float(f64::from(whole(view.f32_be())?)),
        0xcb => MsgPackValue::Float(whole(view.f64_be())?),
        0xcc => MsgPackValue::Uint(u64::from(whole(view.u8())?)),
        0xcd => MsgPackValue::Uint(u64::from(whole(view.u16_be())?)),
        0xce => MsgPackValue::Uint(u64::from(whole(view.u32_be())?)),
        0xcf => MsgPackValue::Uint(whole(view.u64_be())?),
        // endian-exception: reconstructed-scalar
        0xd0 => MsgPackValue::Int(i64::from(i8::from_be_bytes(whole(view.array())?))),
        0xd1 => MsgPackValue::Int(i64::from(whole(view.i16_be())?)),
        // endian-exception: reconstructed-scalar
        0xd2 => MsgPackValue::Int(i64::from(i32::from_be_bytes(whole(view.array())?))),
        // endian-exception: reconstructed-scalar
        0xd3 => MsgPackValue::Int(i64::from_be_bytes(whole(view.array())?)),
        0xd4..=0xd8 => {
            let shift = whole(marker.checked_sub(0xd4))?;
            let len = whole(1_usize.checked_shl(u32::from(shift)))?;
            read_ext(view, len)?
        }
        0xd9..=0xdb => {
            let len = read_len(view, whole(marker.checked_sub(0xd9))?)?;
            read_str(view, len)?
        }
        0xdc | 0xdd => {
            let len = read_len(view, whole(marker.checked_sub(0xdb))?)?;
            read_array(view, len, depth, budget)?
        }
        0xde | 0xdf => {
            let len = read_len(view, whole(marker.checked_sub(0xdd))?)?;
            read_map(view, len, depth, budget)?
        }
        // endian-exception: reconstructed-scalar
        0xe0..=0xff => MsgPackValue::Int(i64::from(i8::from_be_bytes([marker]))),
    })
}

fn whole<T>(read: Option<T>) -> Result<T, CodecError> {
    read.ok_or_else(|| CodecError::malformed("MessagePack payload truncated"))
}

/// Reads a length of one, two or four bytes, for `width` zero, one or two.
fn read_len(view: &mut View<'_>, width: u8) -> Result<usize, CodecError> {
    match width {
        0 => whole(view.u8()).map(usize::from),
        1 => whole(view.u16_be()).map(usize::from),
        _ => whole(view.u32_be()).map(index_from_u32),
    }
}

/// Reads `len` items that take at least `min_bytes` each.
fn read_items<T>(
    view: &mut View<'_>,
    len: usize,
    min_bytes: usize,
    depth: usize,
    budget: &mut usize,
    read: impl Fn(&mut View<'_>, usize, &mut usize) -> Result<T, CodecError>,
) -> Result<Vec<T>, CodecError> {
    let max_len = whole(view.remaining().checked_div(min_bytes))?;
    if len > max_len || len > *budget {
        return Err(CodecError::malformed(
            "MessagePack collection length exceeds remaining input or budget",
        ));
    }
    let next_depth = depth
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed("MessagePack nesting exceeds limit"))?;
    let mut items = Vec::new();
    items
        .try_reserve_exact(len)
        .map_err(|_| CodecError::malformed("MessagePack collection allocation failed"))?;
    for _ in 0..len {
        items.push(read(view, next_depth, budget)?);
    }
    Ok(items)
}

fn read_array(
    view: &mut View<'_>,
    len: usize,
    depth: usize,
    budget: &mut usize,
) -> Result<MsgPackValue, CodecError> {
    read_items(view, len, 1, depth, budget, decode_value).map(MsgPackValue::Array)
}

fn read_map(
    view: &mut View<'_>,
    len: usize,
    depth: usize,
    budget: &mut usize,
) -> Result<MsgPackValue, CodecError> {
    read_items(view, len, 2, depth, budget, |view, depth, budget| {
        Ok((
            decode_value(view, depth, budget)?,
            decode_value(view, depth, budget)?,
        ))
    })
    .map(MsgPackValue::Map)
}

fn read_str(view: &mut View<'_>, len: usize) -> Result<MsgPackValue, CodecError> {
    let text = std::str::from_utf8(whole(view.take(len))?)
        .map_err(|_| CodecError::malformed("MessagePack string is not valid UTF-8"))?;
    Ok(MsgPackValue::Str(text.to_owned()))
}

fn read_ext(view: &mut View<'_>, len: usize) -> Result<MsgPackValue, CodecError> {
    Ok(MsgPackValue::Ext {
        // endian-exception: reconstructed-scalar
        tag: i8::from_be_bytes(whole(view.array())?),
        data: whole(view.take(len))?.to_vec(),
    })
}

#[cfg(test)]
mod tests {
    use super::{decode, MsgPackValue};

    #[test]
    fn decodes_scalars_arrays_maps_and_nested_records() {
        let mut buf = Vec::new();
        buf.push(0x97);
        buf.push(0xce);
        buf.extend_from_slice(&0xa0a0_a4ff_u32.to_be_bytes());
        buf.push(0xcb);
        buf.extend_from_slice(&1337.0_f64.to_be_bytes());
        buf.push(0xc2);
        buf.push(0xc0);
        buf.push(0xd3);
        buf.extend_from_slice(&(-42_i64).to_be_bytes());
        buf.push(0xa4);
        buf.extend_from_slice(b"Body");
        buf.extend_from_slice(&[0xc4, 3, 1, 2, 3]);

        let value = decode(&buf).unwrap();
        assert_eq!(
            value,
            MsgPackValue::Array(vec![
                MsgPackValue::Uint(0xa0a0_a4ff),
                MsgPackValue::Float(1337.0),
                MsgPackValue::Bool(false),
                MsgPackValue::Nil,
                MsgPackValue::Int(-42),
                MsgPackValue::Str("Body".to_owned()),
                MsgPackValue::Bin(vec![1, 2, 3]),
            ])
        );
        let items = value.as_array().unwrap();
        assert_eq!(items[0].as_u64(), Some(0xa0a0_a4ff));
        assert_eq!(items[1].as_f64(), Some(1337.0));
        assert_eq!(items[2].as_bool(), Some(false));
        assert!(matches!(items[3], MsgPackValue::Nil));
        assert_eq!(items[4].as_i64(), Some(-42));
        assert_eq!(items[5].as_str(), Some("Body"));
        assert_eq!(items[6], MsgPackValue::Bin(vec![1, 2, 3]));

        let map_val = decode(&[0x81, 0xa1, b'k', 0xc7, 2, 7, 0xaa, 0xbb]).unwrap();
        assert_eq!(
            map_val,
            MsgPackValue::Map(vec![(
                MsgPackValue::Str("k".to_owned()),
                MsgPackValue::Ext {
                    tag: 7,
                    data: vec![0xaa, 0xbb],
                },
            )])
        );
    }

    #[test]
    fn rejects_trailing_bytes_reserved_marker_and_excessive_nesting() {
        assert!(decode(&[0xc0, 0x00]).is_err());
        assert!(decode(&[0xc1]).is_err());
        let mut payload = vec![0x91_u8; 80];
        payload.push(0xc0);
        assert!(decode(&payload).is_err());
    }
}
