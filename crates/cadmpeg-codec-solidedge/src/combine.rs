// SPDX-License-Identifier: Apache-2.0
//! Multibody Boolean features (`JMMultibodyBooleanFunction`,
//! `docs/formats/solidedge.md` §6.8).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::View;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::{CodecName, NativeName, NativeNameValue};
use cadmpeg_ir::design::ops::body::Combine;
use cadmpeg_ir::design::options::{BooleanOp, NativeOption};
use cadmpeg_ir::design::selection::{
    Anchor, Members, OrderedSelection, PickTarget, Picked, Picks, Selection, SetSelection,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;

use crate::feature_list::{project_part_functions, Listed};
use crate::proxy::{picked_body, PROXY_CLASS};
use crate::psm::{Cluster, Object, TypeTable};
use crate::slots::{double_object, is, typed_one_slot, MARK_REF, TAG_LIST};

const FUNCTION: &str = "JMMultibodyBooleanFunction";

const TARGET_LIST_OFFSET: usize = 60;
const TARGET_PROXY_OFFSET: usize = 72;
const TOOL_LIST_OFFSET: usize = 92;
const TOOL_LIST_HEADER_LEN: usize = 12;
const TOOL_PAIR_STRIDE: usize = 40;
const TOOL_FLAG_OFFSET: usize = 20;
const TAIL_SLOT_STRIDE: usize = 28;

const OP_SUBTRACT: f64 = 130.0;
const OP_UNION: f64 = 131.0;
const OP_INTERSECT: f64 = 132.0;

fn body_pick(key: u32) -> Picked {
    Picked {
        native: Some(NativeName {
            codec: cadmpeg_ir::codec_id!("solidedge"),
            value: NativeNameValue::Integers(vec![i64::from(key)]),
        }),
        ..Picked::new(PickTarget::Native { within: None })
    }
}

fn read_body_proxy(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    id: u32,
    what: &str,
) -> Result<u32, String> {
    let proxy = cluster
        .object_of_class(types, id, PROXY_CLASS)
        .ok_or_else(|| format!("the {what} slot {id:#x} is not a topology proxy"))?;
    picked_body(proxy.bytes)
        .ok_or_else(|| format!("the {what} proxy {id:#x} does not pick one whole body"))
}

fn read_list_header(bytes: &[u8], at: usize) -> Result<usize, String> {
    let tag = View::u32_le_at(bytes, at)
        .ok_or_else(|| format!("truncated list header at offset {at}"))?;
    let count = View::u32_le_at(
        bytes,
        at.checked_add(4)
            .ok_or_else(|| "list count offset overflows".to_owned())?,
    )
    .ok_or_else(|| format!("truncated list count at offset {at}"))?;
    let mark = View::u32_le_at(
        bytes,
        at.checked_add(8)
            .ok_or_else(|| "list mark offset overflows".to_owned())?,
    )
    .ok_or_else(|| format!("truncated list mark at offset {at}"))?;
    if tag != TAG_LIST || mark != MARK_REF {
        return Err(format!(
            "unexpected list header ({tag:#x}, {count}, {mark:#x}) at offset {at}"
        ));
    }
    usize::try_from(count).map_err(|_| "list count does not fit in usize".to_owned())
}

fn boolean_op(code: f64) -> Result<BooleanOp, String> {
    if is(code, OP_SUBTRACT) {
        Ok(BooleanOp::Cut)
    } else if is(code, OP_UNION) {
        Ok(BooleanOp::Join)
    } else if is(code, OP_INTERSECT) {
        Ok(BooleanOp::Intersect)
    } else {
        Err(format!("unknown multibody boolean operation code {code}"))
    }
}

fn insert_real_option(options: &mut BTreeMap<CodecName, NativeOption>, key: &str, value: f64) {
    if let (Some(name), Some(real)) = (
        CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), key),
        FiniteReal::new(value),
    ) {
        options.insert(name, NativeOption::Real(Dimension::Literal(real)));
    }
}

fn decode_combine(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
) -> Result<Combine, String> {
    let bytes = object.bytes;
    let target_list_at = end
        .checked_add(TARGET_LIST_OFFSET)
        .ok_or_else(|| "target list offset overflows".to_owned())?;
    let target_count = read_list_header(bytes, target_list_at)?;
    if target_count != 1 {
        return Err(format!(
            "expected 1 target body in multibody boolean, found {target_count}"
        ));
    }
    let target_id = View::u32_le_at(
        bytes,
        end.checked_add(TARGET_PROXY_OFFSET)
            .ok_or_else(|| "target proxy offset overflows".to_owned())?,
    )
    .ok_or_else(|| "truncated target body slot".to_owned())?;
    let target_key = read_body_proxy(cluster, types, target_id, "target body")?;

    let tool_list_at = end
        .checked_add(TOOL_LIST_OFFSET)
        .ok_or_else(|| "tool list offset overflows".to_owned())?;
    let tool_entry_count = read_list_header(bytes, tool_list_at)?;
    if tool_entry_count == 0 || tool_entry_count % 2 != 0 {
        return Err(format!(
            "expected a positive even tool-list count, found {tool_entry_count}"
        ));
    }
    let tool_count = tool_entry_count / 2;
    let tools_start = tool_list_at
        .checked_add(TOOL_LIST_HEADER_LEN)
        .ok_or_else(|| "tool entries offset overflows".to_owned())?;
    let tail_at = tools_start
        .checked_add(
            tool_count
                .checked_mul(TOOL_PAIR_STRIDE)
                .ok_or_else(|| "tool list length overflows".to_owned())?,
        )
        .ok_or_else(|| "boolean tail offset overflows".to_owned())?;
    if tail_at > bytes.len() {
        return Err("truncated multibody boolean tool list".to_owned());
    }

    let mut tool_picks = Vec::new();
    let mut tool_flags = Vec::new();
    for index in 0..tool_count {
        let pair_at = tools_start
            .checked_add(
                index
                    .checked_mul(TOOL_PAIR_STRIDE)
                    .ok_or_else(|| "tool pair offset overflows".to_owned())?,
            )
            .ok_or_else(|| "tool pair offset overflows".to_owned())?;
        let tool_id = View::u32_le_at(bytes, pair_at)
            .ok_or_else(|| format!("truncated tool proxy slot {index}"))?;
        let tool_key = read_body_proxy(cluster, types, tool_id, "tool body")?;
        let flag_id = View::u32_le_at(
            bytes,
            pair_at
                .checked_add(TOOL_FLAG_OFFSET)
                .ok_or_else(|| "tool flag offset overflows".to_owned())?,
        )
        .ok_or_else(|| format!("truncated tool flag slot {index}"))?;
        let flag = double_object(cluster, types, flag_id)
            .ok_or_else(|| format!("tool flag slot {index} ({flag_id:#x}) is not a double"))?;
        tool_flags.push(flag);
        tool_picks.push(body_pick(tool_key));
    }

    let tail_double = |slot_index: usize, what: &str| -> Result<f64, String> {
        let at = tail_at
            .checked_add(
                slot_index
                    .checked_mul(TAIL_SLOT_STRIDE)
                    .ok_or_else(|| format!("{what} offset overflows"))?,
            )
            .ok_or_else(|| format!("{what} offset overflows"))?;
        let id = typed_one_slot(bytes, at).ok_or_else(|| format!("missing {what} slot at {at}"))?;
        double_object(cluster, types, id)
            .ok_or_else(|| format!("{what} slot ({id:#x}) is not a double"))
    };
    let op_code = tail_double(0, "boolean operation")?;
    let op = boolean_op(op_code)?;
    let opt1 = tail_double(1, "boolean option 1")?;
    let opt2 = tail_double(2, "boolean option 2")?;

    let mut native_options = BTreeMap::new();
    if let Some(&first_flag) = tool_flags.first() {
        if tool_flags.iter().all(|&flag| is(flag, first_flag)) {
            insert_real_option(&mut native_options, "boolean_tool_flag", first_flag);
        } else {
            for (index, flag) in tool_flags.into_iter().enumerate() {
                insert_real_option(
                    &mut native_options,
                    &format!("boolean_tool_flag_{index}"),
                    flag,
                );
            }
        }
    }
    insert_real_option(&mut native_options, "boolean_option_1", opt1);
    insert_real_option(&mut native_options, "boolean_option_2", opt2);

    let target: SetSelection = Selection::one(Anchor::Input, body_pick(target_key));
    let tools: OrderedSelection = Selection::new(
        Anchor::Input,
        Picks::Named(
            Members::new(tool_picks)
                .map_err(|_| "multibody boolean repeats a tool body pick".to_owned())?,
        ),
    );
    Ok(Combine {
        target: Some(target),
        op: Some(op),
        native_options,
        ..Combine::new(tools)
    })
}

pub(crate) fn project(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    project_part_functions(
        cluster,
        types,
        listed,
        |name| name == FUNCTION,
        ir,
        losses,
        |_, _, object, end, _, _| {
            let combine = decode_combine(cluster, types, object, end).map_err(|reason| {
                (
                    crate::loss::SolidEdgeLossCode::FeatureBooleanTargetUnread,
                    reason,
                )
            })?;
            Ok((FeatureOperation::Combine(Box::new(combine)), false))
        },
    );
}

#[cfg(test)]
mod tests;
