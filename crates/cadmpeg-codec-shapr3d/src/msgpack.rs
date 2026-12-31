// SPDX-License-Identifier: Apache-2.0
//! Bounded `MessagePack` value decoder for `Shapr3D` `SQLite` binary payloads.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

pub(crate) use cadmpeg_container::msgpack::{decode, MsgPackValue};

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
