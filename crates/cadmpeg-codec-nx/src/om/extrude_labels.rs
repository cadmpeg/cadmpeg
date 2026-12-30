// SPDX-License-Identifier: Apache-2.0
//! The label table of an `EXTRUDE` payload: the curves of its profile and the
//! labels of the faces that it makes from them.
//!
//! `siemens_nx.md` §7.1 "**Extrude labels.**" states it.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::feature_constructions::{class_name, read_nullable_payload_ref, NullablePayloadRef};
use super::model_objects::{read_list_len, read_state_object_id};
use super::TypeDefinition;

const TABLE_CLASS: &str = "UGS::EXTRUDE";
const ROW_CLASS: &str = "UGS::LABEL_tag_labels";

/// The label table. A curve is a payload reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ExtrudeLabels {
    /// The label of each face that a curve of the profile makes, and the curve.
    pub(super) sides: Vec<(u32, u32)>,
    /// The curves of each loop of the profile, in the order of the loop.
    pub(super) loops: Vec<Vec<u32>>,
}

/// The label table of `payload`, where it holds exactly one.
pub(super) fn extrude_labels(
    payload: &[u8],
    types: &[TypeDefinition<'_>],
) -> Option<ExtrudeLabels> {
    super::unique_candidate((0..payload.len()).filter_map(|start| table(payload, start, types)))
}

fn byte(payload: &[u8], at: &mut usize) -> Option<u8> {
    let value = *payload.get(*at)?;
    *at = at.checked_add(1_usize)?;
    Some(value)
}

fn literal(payload: &[u8], at: &mut usize, expected: u8) -> Option<()> {
    (byte(payload, at)? == expected).then_some(())
}

fn table(payload: &[u8], start: usize, types: &[TypeDefinition<'_>]) -> Option<ExtrudeLabels> {
    let at = &mut { start };
    literal(payload, at, 0x01)?;
    literal(payload, at, 0x00)?;
    literal(payload, at, 0x00)?;
    (class_name(types, byte(payload, at)?)? == TABLE_CLASS).then_some(())?;
    let mut sides = Vec::new();
    for _ in 0..4 {
        match byte(payload, at)? {
            0x00 => continue,
            0x01 => {}
            _ => return None,
        }
        for _ in 0..read_list_len(payload, at)? {
            (class_name(types, byte(payload, at)?)? == ROW_CLASS).then_some(())?;
            literal(payload, at, 0x01)?;
            literal(payload, at, 0x02)?;
            let label = read_state_object_id(payload, at)?;
            if let NullablePayloadRef::Ref(curve) = read_nullable_payload_ref(payload, at)? {
                sides.push((label, curve.value()));
            }
        }
    }
    literal(payload, at, 0x01)?;
    let mut loops = Vec::new();
    for _ in 0..read_list_len(payload, at)? {
        byte(payload, at)?;
        literal(payload, at, 0x01)?;
        let mut curves = Vec::new();
        for _ in 0..read_list_len(payload, at)? {
            let NullablePayloadRef::Ref(curve) = read_nullable_payload_ref(payload, at)? else {
                return None;
            };
            curves.push(curve.value());
        }
        loops.push(curves);
        literal(payload, at, 0x01)?;
        for _ in 0..read_list_len(payload, at)? {
            read_state_object_id(payload, at)?;
        }
        literal(payload, at, 0x00)?;
    }
    Some(ExtrudeLabels { sides, loops })
}

#[cfg(test)]
mod tests;
