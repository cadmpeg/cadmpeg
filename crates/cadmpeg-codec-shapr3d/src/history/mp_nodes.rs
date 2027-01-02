// SPDX-License-Identifier: Apache-2.0
//! `MessagePack` decoder for `HistoryTreeNodes` rows.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use crate::msgpack::{self, MsgPackValue};

use super::tree::{node_ids, HistoryNode};
use super::value::{RawFrame, TypedValue};

// resource-cap: MAX_MP_LITERAL_DEPTH = 2
const MAX_MP_LITERAL_DEPTH: usize = 32;

/// Decode one `MessagePack` `HistoryTreeNodes` row into a [`HistoryNode`].
pub(crate) fn decode_node(node_type: i64, bytes: &[u8]) -> Result<HistoryNode, String> {
    let value = msgpack::decode(bytes).map_err(|err| format!("invalid MessagePack node: {err}"))?;
    let arr = value
        .as_array()
        .ok_or_else(|| "MessagePack node root is not an array".to_owned())?;

    match node_type {
        0 => {
            let children = decode_root_children(arr)?;
            Ok(HistoryNode::Root { children })
        }
        1 => {
            let child_arr = arr
                .first()
                .and_then(MsgPackValue::as_array)
                .ok_or_else(|| "MessagePack list node missing child array".to_owned())?;
            Ok(HistoryNode::List {
                children: node_ids(child_arr.iter().map(MsgPackValue::as_i64))?,
            })
        }
        2 => decode_step_node(arr),
        3 => {
            let wrapped = arr
                .first()
                .ok_or_else(|| "MessagePack literal node outer wrapper is empty".to_owned())?;
            let value = decode_wrapped_literal(wrapped, 0)?;
            Ok(HistoryNode::Literal(value))
        }
        4 => {
            let name = arr
                .first()
                .and_then(MsgPackValue::as_str)
                .ok_or_else(|| "MessagePack variable definition missing name".to_owned())?
                .to_owned();
            let kind = arr
                .get(1)
                .and_then(MsgPackValue::as_i64)
                .ok_or_else(|| "MessagePack variable definition missing kind".to_owned())?;
            let value_node = arr
                .get(2)
                .and_then(MsgPackValue::as_i64)
                .ok_or_else(|| "MessagePack variable definition missing value node".to_owned())?;
            Ok(HistoryNode::VarDef {
                name,
                kind,
                value_node,
            })
        }
        5 => {
            let name = arr
                .first()
                .and_then(MsgPackValue::as_str)
                .ok_or_else(|| "MessagePack variable reference missing name".to_owned())?
                .to_owned();
            Ok(HistoryNode::VarRef { name })
        }
        6 => {
            let kind = arr
                .first()
                .and_then(MsgPackValue::as_i64)
                .ok_or_else(|| "MessagePack expression wrapper missing kind".to_owned())?;
            let target_node = arr
                .get(1)
                .and_then(MsgPackValue::as_i64)
                .ok_or_else(|| "MessagePack expression wrapper missing target node".to_owned())?;
            Ok(HistoryNode::ExprWrap { kind, target_node })
        }
        7 => decode_group_node(arr),
        other => Err(format!(
            "unsupported MessagePack HistoryTreeNodeType {other}"
        )),
    }
}

/// The children of the root: the one array of `[children]` or
/// `[name, children]`, and otherwise the first array that names any node.
fn decode_root_children(arr: &[MsgPackValue]) -> Result<Vec<i64>, String> {
    let read = |items: &[MsgPackValue]| node_ids(items.iter().map(MsgPackValue::as_i64));
    let slot = match arr {
        [only] => Some(only),
        [name, children] if name.as_str().is_some() => Some(children),
        _ => None,
    };
    if let Some(children) = slot.and_then(MsgPackValue::as_array) {
        return read(children);
    }
    let mut empty_or_unread = None;
    for children in arr.iter().filter_map(MsgPackValue::as_array) {
        match read(children) {
            Ok(ids) if !ids.is_empty() => return Ok(ids),
            other => {
                empty_or_unread.get_or_insert(other);
            }
        }
    }
    empty_or_unread
        .unwrap_or_else(|| Err("MessagePack root node contains no child array".to_owned()))
}

fn step_first_str(arr: &[MsgPackValue]) -> Result<usize, String> {
    let first_str = arr
        .iter()
        .position(|item| item.as_str().is_some())
        .ok_or_else(|| "MessagePack step node has no string fields".to_owned())?;
    if first_str > 2 || !arr[..first_str].iter().all(|item| item.as_i64().is_some()) {
        return Err("MessagePack step node has invalid leading version fields".to_owned());
    }
    Ok(first_str)
}

pub(super) fn step_op_name(arr: &[MsgPackValue]) -> Option<&str> {
    let first_str = step_first_str(arr).ok()?;
    arr.get(first_str.checked_add(1)?)
        .and_then(MsgPackValue::as_str)
}

fn decode_step_node(arr: &[MsgPackValue]) -> Result<HistoryNode, String> {
    let first_str = step_first_str(arr)?;
    let version = if first_str > 0 { arr[0].as_i64() } else { None };
    let secondary_version = if first_str > 1 { arr[1].as_i64() } else { None };
    let step_name = arr[first_str]
        .as_str()
        .ok_or_else(|| "MessagePack step node missing step name".to_owned())?
        .to_owned();
    let op_name = arr
        .get(
            first_str
                .checked_add(1)
                .ok_or_else(|| "MessagePack step node index overflow".to_owned())?,
        )
        .and_then(MsgPackValue::as_str)
        .ok_or_else(|| "MessagePack step node missing operation name".to_owned())?
        .to_owned();
    let params_idx = first_str
        .checked_add(2)
        .ok_or_else(|| "MessagePack step node index overflow".to_owned())?;
    let params_arr = arr
        .get(params_idx)
        .and_then(MsgPackValue::as_array)
        .ok_or_else(|| "MessagePack step node missing parameter id array".to_owned())?;
    Ok(HistoryNode::Step {
        version,
        secondary_version,
        step_name,
        op_name,
        params: node_ids(params_arr.iter().map(MsgPackValue::as_i64))?,
    })
}

fn decode_group_node(arr: &[MsgPackValue]) -> Result<HistoryNode, String> {
    let name = arr.iter().find_map(MsgPackValue::as_str).map(str::to_owned);
    let mut fallback = None;
    let mut children = None;
    for item in arr {
        if let Some(child_arr) = item.as_array() {
            if let Ok(ids) = node_ids(child_arr.iter().map(MsgPackValue::as_i64)) {
                if !ids.is_empty() {
                    children = Some(ids);
                    break;
                }
                if fallback.is_none() {
                    fallback = Some(ids);
                }
            }
        }
    }
    let children = children
        .or(fallback)
        .ok_or_else(|| "MessagePack group node missing child array".to_owned())?;
    Ok(HistoryNode::Group { name, children })
}

fn decode_wrapped_literal(value: &MsgPackValue, depth: usize) -> Result<TypedValue, String> {
    if depth > MAX_MP_LITERAL_DEPTH {
        return Err("MessagePack literal exceeded nesting depth cap".to_owned());
    }
    let wrapper = value
        .as_array()
        .ok_or_else(|| "MessagePack literal entry is not an array".to_owned())?;
    let tagged = wrapper
        .first()
        .and_then(MsgPackValue::as_array)
        .ok_or_else(|| "MessagePack literal entry missing tagged array".to_owned())?;
    let next_depth = depth
        .checked_add(1)
        .ok_or_else(|| "MessagePack literal exceeded nesting depth cap".to_owned())?;
    decode_tagged_literal(tagged, next_depth)
}

fn decode_tagged_literal(tagged: &[MsgPackValue], depth: usize) -> Result<TypedValue, String> {
    let tag = tagged
        .first()
        .and_then(MsgPackValue::as_i64)
        .ok_or_else(|| "MessagePack literal missing integer tag".to_owned())?;
    match tag {
        0 => Ok(TypedValue::Unset),
        1 => {
            let flag = tagged
                .get(1)
                .and_then(MsgPackValue::as_bool)
                .ok_or_else(|| "MessagePack boolean literal missing bool payload".to_owned())?;
            Ok(TypedValue::Bool(flag))
        }
        2 => {
            let number = tagged
                .get(1)
                .and_then(MsgPackValue::as_i64)
                .ok_or_else(|| "MessagePack integer literal missing int payload".to_owned())?;
            Ok(TypedValue::Int(number))
        }
        3 => {
            let number = read_finite_f64(tagged.get(1))?;
            Ok(TypedValue::RawFloat(number))
        }
        4 => {
            let pairs = tagged
                .get(1)
                .and_then(MsgPackValue::as_array)
                .ok_or_else(|| "MessagePack map literal missing array payload".to_owned())?;
            if !pairs.len().is_multiple_of(2) {
                return Err("MessagePack map literal has odd element count".to_owned());
            }
            let mut map = BTreeMap::new();
            for pair in pairs.chunks_exact(2) {
                let [key_val, val_node] = pair else {
                    return Err("MessagePack map literal has odd element count".to_owned());
                };
                let key = key_val
                    .as_str()
                    .ok_or_else(|| "MessagePack map literal has non-string key".to_owned())?
                    .to_owned();
                let val = decode_wrapped_literal(val_node, depth)?;
                map.insert(key, val);
            }
            Ok(TypedValue::Map(map))
        }
        5 => {
            let vec = read_vec3(tagged.get(1))?;
            Ok(TypedValue::Vec3(vec))
        }
        6 => {
            let frame_arr = tagged
                .get(1)
                .and_then(MsgPackValue::as_array)
                .ok_or_else(|| "MessagePack frame literal missing payload array".to_owned())?;
            if frame_arr.len() != 3 {
                return Err(format!(
                    "MessagePack frame literal expected 3 vectors, got {}",
                    frame_arr.len()
                ));
            }
            let origin = read_vec3(frame_arr.first())?;
            let normal = read_vec3(frame_arr.get(1))?;
            let u_dir = read_vec3(frame_arr.get(2))?;
            Ok(TypedValue::Frame(RawFrame {
                origin,
                normal,
                u_dir,
            }))
        }
        7 => {
            let id = tagged
                .get(1)
                .and_then(MsgPackValue::as_u64)
                .ok_or_else(|| "MessagePack NameId literal missing u64 payload".to_owned())?;
            Ok(TypedValue::NameId(id))
        }
        9 => {
            let items = tagged
                .get(1)
                .and_then(MsgPackValue::as_array)
                .ok_or_else(|| "MessagePack list literal missing array payload".to_owned())?;
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(decode_wrapped_literal(item, depth)?);
            }
            Ok(TypedValue::List(out))
        }
        10 => {
            let id = tagged
                .get(1)
                .and_then(MsgPackValue::as_u64)
                .ok_or_else(|| "MessagePack SketchId literal missing u64 payload".to_owned())?;
            Ok(TypedValue::SketchId(id))
        }
        11 => {
            let id = tagged
                .get(1)
                .and_then(MsgPackValue::as_u64)
                .ok_or_else(|| {
                    "MessagePack ImportedBodyId literal missing u64 payload".to_owned()
                })?;
            Ok(TypedValue::ImportedBodyId(id))
        }
        12 => {
            let payload = tagged
                .get(1)
                .and_then(MsgPackValue::as_array)
                .ok_or_else(|| "MessagePack quantity literal missing payload array".to_owned())?;
            if payload.len() != 2 {
                return Err(format!(
                    "MessagePack quantity literal expected 2 elements, got {}",
                    payload.len()
                ));
            }
            let unit = payload
                .first()
                .and_then(MsgPackValue::as_array)
                .ok_or_else(|| "MessagePack quantity literal missing unit pair".to_owned())?;
            if unit.len() != 2 {
                return Err(format!(
                    "MessagePack quantity unit expected 2 elements, got {}",
                    unit.len()
                ));
            }
            let kind = unit
                .first()
                .and_then(MsgPackValue::as_i64)
                .ok_or_else(|| "MessagePack quantity unit missing kind".to_owned())?;
            let power = unit
                .get(1)
                .and_then(MsgPackValue::as_i64)
                .ok_or_else(|| "MessagePack quantity unit missing power".to_owned())?;
            let number = read_finite_f64(payload.get(1))?;
            match (kind, power) {
                (0, 0) => Ok(TypedValue::Real(number)),
                (1, 1) => Ok(TypedValue::Length(number)),
                (2, 1) => Ok(TypedValue::Angle(number)),
                _ => Err(format!(
                    "unsupported MessagePack quantity unit ({kind}, {power})"
                )),
            }
        }
        other => Err(format!("unknown MessagePack literal tag {other}")),
    }
}

fn read_finite_f64(value: Option<&MsgPackValue>) -> Result<f64, String> {
    let number = value
        .and_then(MsgPackValue::as_f64)
        .ok_or_else(|| "expected numeric float payload".to_owned())?;
    if !number.is_finite() {
        return Err("MessagePack literal contains non-finite float".to_owned());
    }
    Ok(number)
}

fn read_vec3(value: Option<&MsgPackValue>) -> Result<[f64; 3], String> {
    let coords = value
        .and_then(MsgPackValue::as_array)
        .ok_or_else(|| "expected 3-element coordinate array".to_owned())?;
    if coords.len() != 3 {
        return Err(format!("expected 3 coordinates, got {}", coords.len()));
    }
    Ok([
        read_finite_f64(coords.first())?,
        read_finite_f64(coords.get(1))?,
        read_finite_f64(coords.get(2))?,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_json_mp(val: &serde_json::Value, out: &mut Vec<u8>) {
        match val {
            serde_json::Value::Null => out.push(0xc0),
            serde_json::Value::Bool(b) => out.push(if *b { 0xc3 } else { 0xc2 }),
            serde_json::Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    crate::msgpack::test_encode::write_i64(out, i);
                } else {
                    crate::msgpack::test_encode::write_f64(out, n.as_f64().unwrap());
                }
            }
            serde_json::Value::String(s) => crate::msgpack::test_encode::write_str(out, s),
            serde_json::Value::Array(items) => {
                crate::msgpack::test_encode::write_array_len(out, items.len());
                for item in items {
                    write_json_mp(item, out);
                }
            }
            serde_json::Value::Object(_) => panic!("unexpected map in synthetic node"),
        }
    }

    fn encode_mp(val: &serde_json::Value) -> Vec<u8> {
        let mut out = Vec::new();
        write_json_mp(val, &mut out);
        out
    }

    #[test]
    fn rejects_extra_step_prefix_and_bad_frame_and_quantity_arity() {
        let bad_step = encode_mp(&cadmpeg_core::json!([1, 2, 3, "S", "Delete", []]));
        assert!(decode_node(2, &bad_step).is_err());

        let non_int_prefix = encode_mp(&cadmpeg_core::json!([true, "S", "Delete", []]));
        assert!(decode_node(2, &non_int_prefix).is_err());

        let good_step = encode_mp(&cadmpeg_core::json!([72, 72, "S", "Delete", []]));
        assert!(matches!(
            decode_node(2, &good_step),
            Ok(HistoryNode::Step {
                version: Some(72),
                secondary_version: Some(72),
                ..
            })
        ));

        let bad_frame = encode_mp(&cadmpeg_core::json!([[[
            6,
            [
                [0.0, 0.0, 0.0],
                [0.0, 0.0, 1.0],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0]
            ]
        ]]]));
        assert!(decode_node(3, &bad_frame).is_err());

        let bad_qty = encode_mp(&cadmpeg_core::json!([[[12, [[1, 1], 0.5, 99]]]]));
        assert!(decode_node(3, &bad_qty).is_err());

        let bad_unit = encode_mp(&cadmpeg_core::json!([[[12, [[1, 1, 0], 0.5]]]]));
        assert!(decode_node(3, &bad_unit).is_err());

        let good_qty = encode_mp(&cadmpeg_core::json!([[[12, [[1, 1], 0.5]]]]));
        assert!(matches!(
            decode_node(3, &good_qty),
            Ok(HistoryNode::Literal(TypedValue::Length(v))) if (v - 0.5).abs() < 1e-12
        ));

        let group_with_empty = encode_mp(&cadmpeg_core::json!(["G", [], [10, 20]]));
        assert!(matches!(
            decode_node(7, &group_with_empty),
            Ok(HistoryNode::Group {
                name: Some(ref n),
                ref children,
            }) if n == "G" && children == &[10, 20]
        ));
    }
}
