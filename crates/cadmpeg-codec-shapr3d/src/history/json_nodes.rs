// SPDX-License-Identifier: Apache-2.0
//! JSON decoder for `HistoryTreeNodes` rows and their base64 little-endian literals.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::View;
use serde_json::Value;

use super::tree::{node_ids, HistoryNode};
use super::value::TypedValue;

// resource-cap: MAX_LITERAL_DEPTH = 2
const MAX_LITERAL_DEPTH: usize = 32;
// resource-cap: MAX_LITERAL_ITEMS = 4
const MAX_LITERAL_ITEMS: usize = 1 << 16;

/// Decode one JSON `HistoryTreeNodes` row into a [`HistoryNode`].
pub(crate) fn decode_node(node_type: i64, bytes: &[u8]) -> Result<HistoryNode, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "JSON node is not valid UTF-8".to_owned())?;
    let value: Value =
        serde_json::from_str(text).map_err(|err| format!("invalid JSON node: {err}"))?;
    let obj = value
        .as_object()
        .ok_or_else(|| "JSON node root is not an object".to_owned())?;

    match node_type {
        0 => {
            let children = parse_id_array(obj.get("children"))?;
            Ok(HistoryNode::Root { children })
        }
        1 => {
            let children = parse_id_array(obj.get("children"))?;
            Ok(HistoryNode::List { children })
        }
        2 => {
            let version = obj.get("version").and_then(Value::as_i64);
            let step_name = obj
                .get("stepName")
                .and_then(Value::as_str)
                .ok_or_else(|| "JSON step node missing `stepName`".to_owned())?
                .to_owned();
            let op_name = obj
                .get("functionName")
                .and_then(Value::as_str)
                .ok_or_else(|| "JSON step node missing `functionName`".to_owned())?
                .to_owned();
            let params = parse_id_array(obj.get("parameters"))?;
            Ok(HistoryNode::Step {
                version,
                secondary_version: None,
                step_name,
                op_name,
                params,
            })
        }
        3 => {
            let encoded = obj
                .get("literalValue")
                .and_then(Value::as_str)
                .ok_or_else(|| "JSON literal node missing `literalValue`".to_owned())?;
            let raw = decode_base64(encoded)?;
            let mut reader = LitReader {
                view: View::over_retained(&raw),
                budget: MAX_LITERAL_ITEMS,
            };
            let value = reader.read_value(0)?;
            let remaining = reader.view.remaining();
            if remaining != 0 {
                return Err(format!("JSON literal has {remaining} trailing byte(s)"));
            }
            Ok(HistoryNode::Literal(value))
        }
        other => Err(format!("unsupported JSON HistoryTreeNodeType {other}")),
    }
}

fn parse_id_array(value: Option<&Value>) -> Result<Vec<i64>, String> {
    let arr = value
        .and_then(Value::as_array)
        .ok_or_else(|| "expected JSON array of node identifiers".to_owned())?;
    node_ids(arr.iter().map(Value::as_i64))
}

struct LitReader<'a> {
    view: View<'a>,
    budget: usize,
}

impl LitReader<'_> {
    fn read_u8(&mut self) -> Result<u8, String> {
        self.view
            .req_u8()
            .map_err(|_| "JSON literal truncated".to_owned())
    }

    fn read_u32(&mut self) -> Result<u32, String> {
        self.view
            .req_u32_le()
            .map_err(|_| "JSON literal truncated".to_owned())
    }

    fn read_i32(&mut self) -> Result<i32, String> {
        self.view
            .req_i32_le()
            .map_err(|_| "JSON literal truncated".to_owned())
    }

    fn read_u64(&mut self) -> Result<u64, String> {
        self.view
            .req_u64_le()
            .map_err(|_| "JSON literal truncated".to_owned())
    }

    fn read_f64(&mut self) -> Result<f64, String> {
        let value = self
            .view
            .req_f64_le()
            .map_err(|_| "JSON literal truncated".to_owned())?;
        if !value.is_finite() {
            return Err("JSON literal contains non-finite float".to_owned());
        }
        Ok(value)
    }

    fn read_len(&mut self) -> Result<usize, String> {
        let raw = self.read_u64()?;
        usize::try_from(raw).map_err(|_| "JSON literal count overflows usize".to_owned())
    }

    fn consume_item(&mut self) -> Result<(), String> {
        self.budget = self
            .budget
            .checked_sub(1)
            .ok_or_else(|| "JSON literal exceeded item cap".to_owned())?;
        Ok(())
    }

    fn read_value(&mut self, depth: usize) -> Result<TypedValue, String> {
        if depth > MAX_LITERAL_DEPTH {
            return Err("JSON literal exceeded nesting depth cap".to_owned());
        }
        let next_depth = depth
            .checked_add(1)
            .ok_or_else(|| "JSON literal exceeded nesting depth cap".to_owned())?;
        self.consume_item()?;
        let tag = self.read_u32()?;
        match tag {
            0 => {
                let count = self.read_len()?;
                if count > self.budget {
                    return Err("JSON literal list exceeds remaining item budget".to_owned());
                }
                let mut items = Vec::with_capacity(count);
                for _ in 0..count {
                    items.push(self.read_value(next_depth)?);
                }
                Ok(TypedValue::List(items))
            }
            1 => {
                let flag = self.read_u8()?;
                match flag {
                    0 => Ok(TypedValue::Bool(false)),
                    1 => Ok(TypedValue::Bool(true)),
                    other => Err(format!("invalid JSON literal boolean byte {other}")),
                }
            }
            3 => Ok(TypedValue::RawFloat(self.read_f64()?)),
            4 => Ok(TypedValue::Int(i64::from(self.read_i32()?))),
            5 => Ok(TypedValue::NameId(self.read_u64()?)),
            6 => Ok(TypedValue::Unset),
            7 => Ok(TypedValue::SketchId(self.read_u64()?)),
            8 => {
                let x = self.read_f64()?;
                let y = self.read_f64()?;
                let z = self.read_f64()?;
                Ok(TypedValue::Vec3([x, y, z]))
            }
            9 => Ok(TypedValue::ImportedBodyId(self.read_u64()?)),
            10 => {
                let count = self.read_len()?;
                if count > self.budget {
                    return Err("JSON literal map exceeds remaining item budget".to_owned());
                }
                let mut map = BTreeMap::new();
                for _ in 0..count {
                    let key_len = self.read_len()?;
                    let key_view = self
                        .view
                        .req_take(key_len)
                        .map_err(|_| "JSON literal map key truncated".to_owned())?;
                    let key = std::str::from_utf8(key_view)
                        .map_err(|_| "JSON literal map key is not valid UTF-8".to_owned())?
                        .to_owned();
                    let val = self.read_value(next_depth)?;
                    map.insert(key, val);
                }
                Ok(TypedValue::Map(map))
            }
            other => Err(format!("unknown JSON literal tag {other}")),
        }
    }
}

/// RFC 4648 base64 decoder that ignores ASCII line-wrapping whitespace.
pub(crate) fn decode_base64(input: &str) -> Result<Vec<u8>, String> {
    let bytes: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if !bytes.len().is_multiple_of(4) {
        return Err("base64 length is not a multiple of 4".to_owned());
    }
    let cap = (bytes.len() / 4)
        .checked_mul(3)
        .ok_or_else(|| "base64 output length overflow".to_owned())?;
    let mut out = Vec::with_capacity(cap);
    let mut chunks = bytes.chunks_exact(4).peekable();
    while let Some(chunk) = chunks.next() {
        let is_last = chunks.peek().is_none();
        let [a_byte, b_byte, c_byte, d_byte] = *chunk else {
            return Err("base64 length is not a multiple of 4".to_owned());
        };
        let s0 = b64_val(a_byte)?;
        let s1 = b64_val(b_byte)?;
        if c_byte == b'=' {
            if d_byte != b'=' || !is_last {
                return Err("invalid base64 padding".to_owned());
            }
            out.push((s0 << 2) | (s1 >> 4));
        } else if d_byte == b'=' {
            if !is_last {
                return Err("invalid base64 padding".to_owned());
            }
            let s2 = b64_val(c_byte)?;
            out.push((s0 << 2) | (s1 >> 4));
            out.push((s1 << 4) | (s2 >> 2));
        } else {
            let s2 = b64_val(c_byte)?;
            let s3 = b64_val(d_byte)?;
            out.push((s0 << 2) | (s1 >> 4));
            out.push((s1 << 4) | (s2 >> 2));
            out.push((s2 << 6) | s3);
        }
    }
    Ok(out)
}

fn b64_val(byte: u8) -> Result<u8, String> {
    match byte {
        b'A'..=b'Z' => byte
            .checked_sub(b'A')
            .ok_or_else(|| format!("invalid base64 byte 0x{byte:02x}")),
        b'a'..=b'z' => byte
            .checked_sub(b'a')
            .and_then(|v| v.checked_add(26))
            .ok_or_else(|| format!("invalid base64 byte 0x{byte:02x}")),
        b'0'..=b'9' => byte
            .checked_sub(b'0')
            .and_then(|v| v.checked_add(52))
            .ok_or_else(|| format!("invalid base64 byte 0x{byte:02x}")),
        b'+' => Ok(62),
        b'/' => Ok(63),
        _ => Err(format!("invalid base64 byte 0x{byte:02x}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_b64(bytes: &[u8]) -> String {
        const TABLE: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in bytes.chunks(3) {
            let b0 = chunk[0];
            let b1 = *chunk.get(1).unwrap_or(&0);
            let b2 = *chunk.get(2).unwrap_or(&0);
            out.push(char::from(TABLE[usize::from(b0 >> 2)]));
            out.push(char::from(
                TABLE[usize::from(((b0 & 0x03) << 4) | (b1 >> 4))],
            ));
            if chunk.len() > 1 {
                out.push(char::from(
                    TABLE[usize::from(((b1 & 0x0f) << 2) | (b2 >> 6))],
                ));
            } else {
                out.push('=');
            }
            if chunk.len() > 2 {
                out.push(char::from(TABLE[usize::from(b2 & 0x3f)]));
            } else {
                out.push('=');
            }
        }
        out
    }

    #[test]
    fn decodes_all_json_literal_tags_including_imported_body_id() {
        let mut raw = Vec::new();
        raw.extend_from_slice(&0_u32.to_le_bytes()); // list
        raw.extend_from_slice(&9_u64.to_le_bytes()); // 9 elements
        raw.extend_from_slice(&1_u32.to_le_bytes()); // bool
        raw.push(1);
        raw.extend_from_slice(&3_u32.to_le_bytes()); // f64
        raw.extend_from_slice(&0.025_f64.to_le_bytes());
        raw.extend_from_slice(&4_u32.to_le_bytes()); // i32
        raw.extend_from_slice(&(-7_i32).to_le_bytes());
        raw.extend_from_slice(&5_u32.to_le_bytes()); // NameId
        raw.extend_from_slice(&42_u64.to_le_bytes());
        raw.extend_from_slice(&6_u32.to_le_bytes()); // Unset
        raw.extend_from_slice(&7_u32.to_le_bytes()); // SketchId
        raw.extend_from_slice(&99_u64.to_le_bytes());
        raw.extend_from_slice(&8_u32.to_le_bytes()); // Vec3
        raw.extend_from_slice(&1.0_f64.to_le_bytes());
        raw.extend_from_slice(&2.0_f64.to_le_bytes());
        raw.extend_from_slice(&3.0_f64.to_le_bytes());
        raw.extend_from_slice(&9_u32.to_le_bytes()); // ImportedBodyId
        raw.extend_from_slice(&777_u64.to_le_bytes());
        raw.extend_from_slice(&10_u32.to_le_bytes()); // Map
        raw.extend_from_slice(&1_u64.to_le_bytes());
        raw.extend_from_slice(&1_u64.to_le_bytes());
        raw.push(b'k');
        raw.extend_from_slice(&4_u32.to_le_bytes());
        raw.extend_from_slice(&5_i32.to_le_bytes());

        let json = format!(r#"{{"literalValue":"{}"}}"#, encode_b64(&raw));
        let node = decode_node(3, json.as_bytes()).unwrap();
        let HistoryNode::Literal(TypedValue::List(items)) = node else {
            panic!("expected list literal");
        };
        assert_eq!(items.len(), 9);
        assert_eq!(items[0], TypedValue::Bool(true));
        assert_eq!(items[1], TypedValue::RawFloat(0.025));
        assert_eq!(items[2], TypedValue::Int(-7));
        assert_eq!(items[3], TypedValue::NameId(42));
        assert_eq!(items[4], TypedValue::Unset);
        assert_eq!(items[5], TypedValue::SketchId(99));
        assert_eq!(items[6], TypedValue::Vec3([1.0, 2.0, 3.0]));
        assert_eq!(items[7], TypedValue::ImportedBodyId(777));
        let mut expected_map = BTreeMap::new();
        expected_map.insert("k".to_owned(), TypedValue::Int(5));
        assert_eq!(items[8], TypedValue::Map(expected_map));
    }

    #[test]
    fn rejects_trailing_bytes_and_unknown_tag() {
        let mut raw = Vec::new();
        raw.extend_from_slice(&6_u32.to_le_bytes());
        raw.push(0);
        let json = format!(r#"{{"literalValue":"{}"}}"#, encode_b64(&raw));
        assert!(decode_node(3, json.as_bytes()).is_err());

        let bad_tag = encode_b64(&99_u32.to_le_bytes());
        let json = format!(r#"{{"literalValue":"{bad_tag}"}}"#);
        assert!(decode_node(3, json.as_bytes()).is_err());
    }

    #[test]
    fn decodes_crlf_wrapped_base64_literal() {
        let mut raw = Vec::new();
        raw.extend_from_slice(&3_u32.to_le_bytes());
        raw.extend_from_slice(&0.0125_f64.to_le_bytes());
        let encoded = encode_b64(&raw);
        let wrapped = format!(
            "{}\\r\\n{}\\r\\n{}\\r\\n{}",
            &encoded[..4],
            &encoded[4..8],
            &encoded[8..12],
            &encoded[12..]
        );
        let json = format!(r#"{{"literalValue":"{wrapped}"}}"#);
        let HistoryNode::Literal(TypedValue::RawFloat(v)) =
            decode_node(3, json.as_bytes()).unwrap()
        else {
            panic!("expected float literal");
        };
        assert!((v - 0.0125).abs() < 1e-12);
    }
}
