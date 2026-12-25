// SPDX-License-Identifier: Apache-2.0
//! Bounded `MessagePack` value decoder for `Shapr3D` `SQLite` binary payloads.

use std::io::Cursor;

use cadmpeg_core::CodecError;

// resource-cap: MAX_MSGPACK_DEPTH = 2
const MAX_MSGPACK_DEPTH: usize = 64;
// resource-cap: MAX_MSGPACK_ITEMS = 4
const MAX_MSGPACK_ITEMS: usize = 1 << 20;

/// Owned decoded `MessagePack` value.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum MsgPackValue {
    Nil,
    Bool(bool),
    Int(i64),
    Uint(u64),
    Float(f64),
    Str(String),
    Bin(Vec<u8>),
    Array(Vec<MsgPackValue>),
    Map(Vec<(MsgPackValue, MsgPackValue)>),
    Ext { tag: i8, data: Vec<u8> },
}

impl MsgPackValue {
    pub(crate) const fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(value) => Some(*value),
            _ => None,
        }
    }

    pub(crate) fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Int(value) => Some(*value),
            Self::Uint(value) => i64::try_from(*value).ok(),
            _ => None,
        }
    }

    pub(crate) fn as_u64(&self) -> Option<u64> {
        match self {
            Self::Uint(value) => Some(*value),
            Self::Int(value) => u64::try_from(*value).ok(),
            _ => None,
        }
    }

    pub(crate) fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Float(value) => Some(*value),
            Self::Int(value) => {
                let hi = i32::try_from(value.div_euclid(1_i64 << 32)).ok()?;
                let lo = u32::try_from(value.rem_euclid(1_i64 << 32)).ok()?;
                Some(f64::from(hi) * 4_294_967_296.0 + f64::from(lo))
            }
            Self::Uint(value) => {
                let hi = u32::try_from(value >> 32).ok()?;
                let lo = u32::try_from(value & 0xffff_ffff).ok()?;
                Some(f64::from(hi) * 4_294_967_296.0 + f64::from(lo))
            }
            _ => None,
        }
    }

    pub(crate) fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(text) => Some(text.as_str()),
            _ => None,
        }
    }

    #[cfg(test)]
    pub(crate) fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Self::Bin(bytes) => Some(bytes.as_slice()),
            Self::Str(text) => Some(text.as_bytes()),
            _ => None,
        }
    }

    pub(crate) fn as_array(&self) -> Option<&[Self]> {
        match self {
            Self::Array(items) => Some(items.as_slice()),
            _ => None,
        }
    }

    #[cfg(test)]
    pub(crate) fn get(&self, index: usize) -> Option<&Self> {
        self.as_array()?.get(index)
    }

    #[cfg(test)]
    pub(crate) fn is_nil(&self) -> bool {
        matches!(self, Self::Nil)
    }
}

/// Decode one complete `MessagePack` value from `bytes`, rejecting trailing data.
pub(crate) fn decode(bytes: &[u8]) -> Result<MsgPackValue, CodecError> {
    let mut cursor = Cursor::new(bytes);
    let mut budget = MAX_MSGPACK_ITEMS;
    let value = decode_value(&mut cursor, bytes.len(), 0, &mut budget)?;
    let consumed = usize::try_from(cursor.position())
        .map_err(|_| CodecError::malformed("MessagePack cursor position overflows usize"))?;
    if consumed != bytes.len() {
        let trailing = bytes
            .len()
            .checked_sub(consumed)
            .ok_or_else(|| CodecError::malformed("MessagePack cursor moved past payload length"))?;
        return Err(CodecError::malformed(format!(
            "MessagePack payload has {trailing} trailing byte(s)"
        )));
    }
    Ok(value)
}

fn decode_value(
    cursor: &mut Cursor<&[u8]>,
    total_len: usize,
    depth: usize,
    budget: &mut usize,
) -> Result<MsgPackValue, CodecError> {
    if depth > MAX_MSGPACK_DEPTH {
        return Err(CodecError::malformed("MessagePack nesting exceeds limit"));
    }
    *budget = budget
        .checked_sub(1)
        .ok_or_else(|| CodecError::malformed("MessagePack value count exceeds limit"))?;

    let marker = read_u8_be(cursor, total_len)?;
    match marker {
        0x00..=0x7f => Ok(MsgPackValue::Uint(u64::from(marker))),
        0x80..=0x8f => read_map(cursor, usize::from(marker & 0x0f), total_len, depth, budget),
        0x90..=0x9f => read_array(cursor, usize::from(marker & 0x0f), total_len, depth, budget),
        0xa0..=0xbf => read_utf8_slice(cursor, usize::from(marker & 0x1f), total_len),
        0xc0 => Ok(MsgPackValue::Nil),
        0xc1 => Err(CodecError::malformed("MessagePack reserved marker 0xc1")),
        0xc2 => Ok(MsgPackValue::Bool(false)),
        0xc3 => Ok(MsgPackValue::Bool(true)),
        0xc4 => {
            let len = usize::from(read_u8_be(cursor, total_len)?);
            read_bin_slice(cursor, len, total_len)
        }
        0xc5 => {
            let len = usize::from(read_u16_be(cursor, total_len)?);
            read_bin_slice(cursor, len, total_len)
        }
        0xc6 => {
            let len = usize::try_from(read_u32_be(cursor, total_len)?)
                .map_err(|_| CodecError::malformed("MessagePack binary length overflows usize"))?;
            read_bin_slice(cursor, len, total_len)
        }
        0xc7 => {
            let len = usize::from(read_u8_be(cursor, total_len)?);
            read_ext(cursor, len, total_len)
        }
        0xc8 => {
            let len = usize::from(read_u16_be(cursor, total_len)?);
            read_ext(cursor, len, total_len)
        }
        0xc9 => {
            let len = usize::try_from(read_u32_be(cursor, total_len)?)
                .map_err(|_| CodecError::malformed("MessagePack ext length overflows usize"))?;
            read_ext(cursor, len, total_len)
        }
        0xca => Ok(MsgPackValue::Float(f64::from(f32::from_bits(read_u32_be(
            cursor, total_len,
        )?)))),
        0xcb => Ok(MsgPackValue::Float(f64::from_bits(read_u64_be(
            cursor, total_len,
        )?))),
        0xcc => Ok(MsgPackValue::Uint(u64::from(read_u8_be(
            cursor, total_len,
        )?))),
        0xcd => Ok(MsgPackValue::Uint(u64::from(read_u16_be(
            cursor, total_len,
        )?))),
        0xce => Ok(MsgPackValue::Uint(u64::from(read_u32_be(
            cursor, total_len,
        )?))),
        0xcf => Ok(MsgPackValue::Uint(read_u64_be(cursor, total_len)?)),
        0xd0 => Ok(MsgPackValue::Int(i64::from(read_i8_be(cursor, total_len)?))),
        0xd1 => Ok(MsgPackValue::Int(i64::from(read_i16_be(
            cursor, total_len,
        )?))),
        0xd2 => Ok(MsgPackValue::Int(i64::from(read_i32_be(
            cursor, total_len,
        )?))),
        0xd3 => Ok(MsgPackValue::Int(read_i64_be(cursor, total_len)?)),
        0xd4 => read_ext(cursor, 1, total_len),
        0xd5 => read_ext(cursor, 2, total_len),
        0xd6 => read_ext(cursor, 4, total_len),
        0xd7 => read_ext(cursor, 8, total_len),
        0xd8 => read_ext(cursor, 16, total_len),
        0xd9 => {
            let len = usize::from(read_u8_be(cursor, total_len)?);
            read_utf8_slice(cursor, len, total_len)
        }
        0xda => {
            let len = usize::from(read_u16_be(cursor, total_len)?);
            read_utf8_slice(cursor, len, total_len)
        }
        0xdb => {
            let len = usize::try_from(read_u32_be(cursor, total_len)?)
                .map_err(|_| CodecError::malformed("MessagePack string length overflows usize"))?;
            read_utf8_slice(cursor, len, total_len)
        }
        0xdc => {
            let len = usize::from(read_u16_be(cursor, total_len)?);
            read_array(cursor, len, total_len, depth, budget)
        }
        0xdd => {
            let len = usize::try_from(read_u32_be(cursor, total_len)?)
                .map_err(|_| CodecError::malformed("MessagePack array length overflows usize"))?;
            read_array(cursor, len, total_len, depth, budget)
        }
        0xde => {
            let len = usize::from(read_u16_be(cursor, total_len)?);
            read_map(cursor, len, total_len, depth, budget)
        }
        0xdf => {
            let len = usize::try_from(read_u32_be(cursor, total_len)?)
                .map_err(|_| CodecError::malformed("MessagePack map length overflows usize"))?;
            read_map(cursor, len, total_len, depth, budget)
        }
        // endian-exception: reconstructed-scalar
        0xe0..=0xff => Ok(MsgPackValue::Int(i64::from(i8::from_be_bytes([marker])))),
    }
}

fn read_array(
    cursor: &mut Cursor<&[u8]>,
    len: usize,
    total_len: usize,
    depth: usize,
    budget: &mut usize,
) -> Result<MsgPackValue, CodecError> {
    let remaining = remaining_len(cursor, total_len)?;
    if len > remaining || len > *budget {
        return Err(CodecError::malformed(
            "MessagePack array length exceeds remaining input or budget",
        ));
    }
    let next_depth = depth
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed("MessagePack depth overflow"))?;
    let mut items = Vec::with_capacity(len);
    for _ in 0..len {
        items.push(decode_value(cursor, total_len, next_depth, budget)?);
    }
    Ok(MsgPackValue::Array(items))
}

fn read_map(
    cursor: &mut Cursor<&[u8]>,
    len: usize,
    total_len: usize,
    depth: usize,
    budget: &mut usize,
) -> Result<MsgPackValue, CodecError> {
    let remaining = remaining_len(cursor, total_len)?;
    let min_bytes = len
        .checked_mul(2)
        .ok_or_else(|| CodecError::malformed("MessagePack map length overflows usize"))?;
    if min_bytes > remaining || len > *budget {
        return Err(CodecError::malformed(
            "MessagePack map length exceeds remaining input or budget",
        ));
    }
    let next_depth = depth
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed("MessagePack depth overflow"))?;
    let mut entries = Vec::with_capacity(len);
    for _ in 0..len {
        let key = decode_value(cursor, total_len, next_depth, budget)?;
        let value = decode_value(cursor, total_len, next_depth, budget)?;
        entries.push((key, value));
    }
    Ok(MsgPackValue::Map(entries))
}

fn read_raw_slice<'a>(
    cursor: &mut Cursor<&'a [u8]>,
    len: usize,
    total_len: usize,
) -> Result<&'a [u8], CodecError> {
    let start = usize::try_from(cursor.position())
        .map_err(|_| CodecError::malformed("MessagePack cursor overflow"))?;
    let end = start
        .checked_add(len)
        .filter(|end| *end <= total_len)
        .ok_or_else(|| CodecError::malformed("MessagePack payload truncated"))?;
    let slice = cursor
        .get_ref()
        .get(start..end)
        .ok_or_else(|| CodecError::malformed("MessagePack slice out of bounds"))?;
    let next =
        u64::try_from(end).map_err(|_| CodecError::malformed("MessagePack cursor overflow"))?;
    cursor.set_position(next);
    Ok(slice)
}

fn read_utf8_slice(
    cursor: &mut Cursor<&[u8]>,
    len: usize,
    total_len: usize,
) -> Result<MsgPackValue, CodecError> {
    let slice = read_raw_slice(cursor, len, total_len)?;
    let text = std::str::from_utf8(slice)
        .map_err(|_| CodecError::malformed("MessagePack string is not valid UTF-8"))?;
    Ok(MsgPackValue::Str(text.to_owned()))
}

fn read_bin_slice(
    cursor: &mut Cursor<&[u8]>,
    len: usize,
    total_len: usize,
) -> Result<MsgPackValue, CodecError> {
    let slice = read_raw_slice(cursor, len, total_len)?;
    Ok(MsgPackValue::Bin(slice.to_vec()))
}

fn read_ext(
    cursor: &mut Cursor<&[u8]>,
    len: usize,
    total_len: usize,
) -> Result<MsgPackValue, CodecError> {
    let tag = read_i8_be(cursor, total_len)?;
    let slice = read_raw_slice(cursor, len, total_len)?;
    Ok(MsgPackValue::Ext {
        tag,
        data: slice.to_vec(),
    })
}

fn read_u8_be(cursor: &mut Cursor<&[u8]>, total_len: usize) -> Result<u8, CodecError> {
    let bytes = read_raw_slice(cursor, 1, total_len)?;
    bytes
        .first()
        .copied()
        .ok_or_else(|| CodecError::malformed("MessagePack u8 truncated"))
}

fn read_i8_be(cursor: &mut Cursor<&[u8]>, total_len: usize) -> Result<i8, CodecError> {
    let bytes = read_raw_slice(cursor, 1, total_len)?;
    let array: [u8; 1] = bytes
        .try_into()
        .map_err(|_| CodecError::malformed("MessagePack i8 truncated"))?;
    // endian-exception: reconstructed-scalar
    Ok(i8::from_be_bytes(array))
}

fn read_u16_be(cursor: &mut Cursor<&[u8]>, total_len: usize) -> Result<u16, CodecError> {
    let bytes = read_raw_slice(cursor, 2, total_len)?;
    let array: [u8; 2] = bytes
        .try_into()
        .map_err(|_| CodecError::malformed("MessagePack u16 truncated"))?;
    // endian-exception: reconstructed-scalar
    Ok(u16::from_be_bytes(array))
}

fn read_i16_be(cursor: &mut Cursor<&[u8]>, total_len: usize) -> Result<i16, CodecError> {
    let bytes = read_raw_slice(cursor, 2, total_len)?;
    let array: [u8; 2] = bytes
        .try_into()
        .map_err(|_| CodecError::malformed("MessagePack i16 truncated"))?;
    // endian-exception: reconstructed-scalar
    Ok(i16::from_be_bytes(array))
}

fn read_u32_be(cursor: &mut Cursor<&[u8]>, total_len: usize) -> Result<u32, CodecError> {
    let bytes = read_raw_slice(cursor, 4, total_len)?;
    let array: [u8; 4] = bytes
        .try_into()
        .map_err(|_| CodecError::malformed("MessagePack u32 truncated"))?;
    // endian-exception: reconstructed-scalar
    Ok(u32::from_be_bytes(array))
}

fn read_i32_be(cursor: &mut Cursor<&[u8]>, total_len: usize) -> Result<i32, CodecError> {
    let bytes = read_raw_slice(cursor, 4, total_len)?;
    let array: [u8; 4] = bytes
        .try_into()
        .map_err(|_| CodecError::malformed("MessagePack i32 truncated"))?;
    // endian-exception: reconstructed-scalar
    Ok(i32::from_be_bytes(array))
}

fn read_u64_be(cursor: &mut Cursor<&[u8]>, total_len: usize) -> Result<u64, CodecError> {
    let bytes = read_raw_slice(cursor, 8, total_len)?;
    let array: [u8; 8] = bytes
        .try_into()
        .map_err(|_| CodecError::malformed("MessagePack u64 truncated"))?;
    // endian-exception: reconstructed-scalar
    Ok(u64::from_be_bytes(array))
}

fn read_i64_be(cursor: &mut Cursor<&[u8]>, total_len: usize) -> Result<i64, CodecError> {
    let bytes = read_raw_slice(cursor, 8, total_len)?;
    let array: [u8; 8] = bytes
        .try_into()
        .map_err(|_| CodecError::malformed("MessagePack i64 truncated"))?;
    // endian-exception: reconstructed-scalar
    Ok(i64::from_be_bytes(array))
}

fn remaining_len(cursor: &Cursor<&[u8]>, total_len: usize) -> Result<usize, CodecError> {
    let pos = usize::try_from(cursor.position())
        .map_err(|_| CodecError::malformed("MessagePack cursor overflow"))?;
    total_len
        .checked_sub(pos)
        .ok_or_else(|| CodecError::malformed("MessagePack cursor past end"))
}

#[cfg(test)]
pub(crate) mod test_encode {
    pub(crate) fn write_nil(buf: &mut Vec<u8>) {
        buf.push(0xc0);
    }

    pub(crate) fn write_bool(buf: &mut Vec<u8>, value: bool) {
        buf.push(if value { 0xc3 } else { 0xc2 });
    }

    pub(crate) fn write_u32(buf: &mut Vec<u8>, value: u32) {
        buf.push(0xce);
        buf.extend_from_slice(&value.to_be_bytes());
    }

    pub(crate) fn write_i64(buf: &mut Vec<u8>, value: i64) {
        buf.push(0xd3);
        buf.extend_from_slice(&value.to_be_bytes());
    }

    pub(crate) fn write_f64(buf: &mut Vec<u8>, value: f64) {
        buf.push(0xcb);
        buf.extend_from_slice(&value.to_be_bytes());
    }

    pub(crate) fn write_str(buf: &mut Vec<u8>, value: &str) {
        let len = u8::try_from(value.len()).unwrap();
        assert!(len < 32);
        buf.push(0xa0 | len);
        buf.extend_from_slice(value.as_bytes());
    }

    pub(crate) fn write_bin(buf: &mut Vec<u8>, value: &[u8]) {
        buf.push(0xc4);
        buf.push(u8::try_from(value.len()).unwrap());
        buf.extend_from_slice(value);
    }

    pub(crate) fn write_array_len(buf: &mut Vec<u8>, len: usize) {
        let n = u8::try_from(len).unwrap();
        if n < 16 {
            buf.push(0x90 | n);
        } else {
            buf.push(0xdc);
            buf.extend_from_slice(&u16::from(n).to_be_bytes());
        }
    }

    pub(crate) fn write_map_len(buf: &mut Vec<u8>, len: usize) {
        let n = u8::try_from(len).unwrap();
        assert!(n < 16);
        buf.push(0x80 | n);
    }

    pub(crate) fn write_ext(buf: &mut Vec<u8>, tag: i8, data: &[u8]) {
        buf.push(0xc7);
        buf.push(u8::try_from(data.len()).unwrap());
        buf.extend_from_slice(&tag.to_be_bytes());
        buf.extend_from_slice(data);
    }
}

#[cfg(test)]
mod tests {
    use super::{decode, test_encode, MsgPackValue};

    #[test]
    fn decodes_scalars_arrays_maps_and_nested_records() {
        let mut buf = Vec::new();
        test_encode::write_array_len(&mut buf, 7);
        test_encode::write_u32(&mut buf, 0xa0a0_a4ff);
        test_encode::write_f64(&mut buf, 1337.0);
        test_encode::write_bool(&mut buf, false);
        test_encode::write_nil(&mut buf);
        test_encode::write_i64(&mut buf, -42);
        test_encode::write_str(&mut buf, "Body");
        test_encode::write_bin(&mut buf, &[1, 2, 3]);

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
        assert_eq!(
            value.get(0).and_then(MsgPackValue::as_u64),
            Some(0xa0a0_a4ff)
        );
        assert_eq!(value.get(1).and_then(MsgPackValue::as_f64), Some(1337.0));
        assert_eq!(value.get(2).and_then(MsgPackValue::as_bool), Some(false));
        assert!(value.get(3).is_some_and(MsgPackValue::is_nil));
        assert_eq!(value.get(4).and_then(MsgPackValue::as_i64), Some(-42));
        assert_eq!(value.get(5).and_then(MsgPackValue::as_str), Some("Body"));
        assert_eq!(
            value.get(6).and_then(MsgPackValue::as_bytes),
            Some(&[1_u8, 2, 3][..])
        );
        assert_eq!(
            value.get(5).and_then(MsgPackValue::as_bytes),
            Some(b"Body".as_slice())
        );

        let mut map_buf = Vec::new();
        test_encode::write_map_len(&mut map_buf, 1);
        test_encode::write_str(&mut map_buf, "k");
        test_encode::write_ext(&mut map_buf, 7, &[0xaa, 0xbb]);
        let map_val = decode(&map_buf).unwrap();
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
        let deep = vec![0x91_u8; 80];
        let mut payload = deep;
        payload.push(0xc0);
        assert!(decode(&payload).is_err());
    }
}
