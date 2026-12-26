// SPDX-License-Identifier: Apache-2.0
//! `MessagePack` decoder for `HistoryTreeNodes` rows.

use std::collections::BTreeMap;

use crate::msgpack::{self, MsgPackValue};

use super::tree::HistoryNode;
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
                children: parse_id_slice(child_arr)?,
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

fn decode_root_children(arr: &[MsgPackValue]) -> Result<Vec<i64>, String> {
    if let Some(first_arr) = arr.first().and_then(MsgPackValue::as_array) {
        return parse_id_slice(first_arr);
    }
    if arr.first().and_then(MsgPackValue::as_str).is_some() {
        if let Some(second_arr) = arr.get(1).and_then(MsgPackValue::as_array) {
            return parse_id_slice(second_arr);
        }
    }
    for item in arr {
        if let Some(child_arr) = item.as_array() {
            return parse_id_slice(child_arr);
        }
    }
    Err("MessagePack root node contains no child array".to_owned())
}

fn decode_step_node(arr: &[MsgPackValue]) -> Result<HistoryNode, String> {
    let first_str = arr
        .iter()
        .position(|item| item.as_str().is_some())
        .ok_or_else(|| "MessagePack step node has no string fields".to_owned())?;
    let version = if first_str > 0 { arr[0].as_i64() } else { None };
    let secondary_version = if first_str > 1 { arr[1].as_i64() } else { None };
    let step_name = arr[first_str]
        .as_str()
        .ok_or_else(|| "MessagePack step node missing step name".to_owned())?
        .to_owned();
    let op_name = arr
        .get(first_str + 1)
        .and_then(MsgPackValue::as_str)
        .ok_or_else(|| "MessagePack step node missing operation name".to_owned())?
        .to_owned();
    let params_arr = arr
        .get(first_str + 2)
        .and_then(MsgPackValue::as_array)
        .ok_or_else(|| "MessagePack step node missing parameter id array".to_owned())?;
    Ok(HistoryNode::Step {
        version,
        secondary_version,
        step_name,
        op_name,
        params: parse_id_slice(params_arr)?,
    })
}

fn decode_group_node(arr: &[MsgPackValue]) -> Result<HistoryNode, String> {
    let name = arr.iter().find_map(MsgPackValue::as_str).map(str::to_owned);
    let children = arr
        .iter()
        .find_map(MsgPackValue::as_array)
        .map(parse_id_slice)
        .transpose()?
        .ok_or_else(|| "MessagePack group node missing child array".to_owned())?;
    Ok(HistoryNode::Group { name, children })
}

fn parse_id_slice(items: &[MsgPackValue]) -> Result<Vec<i64>, String> {
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let id = item
            .as_i64()
            .ok_or_else(|| "node identifier array contains non-integer entry".to_owned())?;
        out.push(id);
    }
    Ok(out)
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
    decode_tagged_literal(tagged, depth + 1)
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
            let mut i = 0;
            while i < pairs.len() {
                let key = pairs[i]
                    .as_str()
                    .ok_or_else(|| "MessagePack map literal has non-string key".to_owned())?
                    .to_owned();
                let val = decode_wrapped_literal(&pairs[i + 1], depth)?;
                map.insert(key, val);
                i += 2;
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
            let unit = payload
                .first()
                .and_then(MsgPackValue::as_array)
                .ok_or_else(|| "MessagePack quantity literal missing unit pair".to_owned())?;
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
