// SPDX-License-Identifier: Apache-2.0
//! A generated design whose one timeline item is a version-7 `EdgeFlange`.

use super::operand_records::{append_group, append_parameter, Parameter};
use super::push_reference_u64;
use super::record_archive::RecordArchive;

const OPERATION_GUID: &str = "7AFA0A65-B53C-472C-ACA4-5C7C0A65001C";
const SELECTION_GUID: &str = "5662F619-2281-4AD9-93DC-1FCFDA1062E7";
const OBJECT_ROLE: u32 = 0x21;
const SCOPE: u32 = 1500;
const TARGET_GROUP: u32 = 1510;
const HEIGHT_OWNER: u32 = 1520;
const OFFSET_OWNER: u32 = 1530;

/// The record that selects the object of a height up to an object.
pub(crate) const TARGET: u32 = 1515;

/// The height and the side of the wall. Lengths are in millimetres.
#[derive(Clone, Copy, Default)]
pub(crate) struct Wall {
    pub(crate) height: f64,
    /// The offset from the object that bounds the height.
    pub(crate) object_offset: Option<f64>,
    /// Whether the frame leaves out the target group of `object_offset`.
    pub(crate) without_target: bool,
    /// Whether the offset owner holds a parameter of another role.
    pub(crate) other_offset_role: bool,
    pub(crate) flipped: bool,
}

fn nullable(bytes: &mut Vec<u8>, record: Option<u32>) {
    match record {
        Some(record) => push_reference_u64(bytes, u64::from(record)),
        None => bytes.push(0),
    }
}

fn length(source_kind: &'static str, millimetres: f64) -> Parameter {
    Parameter {
        source_kind,
        unit: "mm",
        stated: millimetres,
        evaluated: millimetres / 10.0,
    }
}

/// An archive whose one timeline item is an `EdgeFlange` of one edge with
/// `wall`.
pub(crate) fn f3d_with_flange_wall(smbh: &[u8], wall: Wall) -> Vec<u8> {
    let offset_owner = wall.object_offset.map(|_| OFFSET_OWNER);
    let target_group = offset_owner
        .filter(|_| !wall.without_target)
        .map(|_| TARGET_GROUP);
    let mut body = vec![0; 9];
    body.push(1);
    body.extend_from_slice(&[0; 64]);
    // Bend position 3, one edge without a wrapper, null settings, height datum
    // 2, and a null angle owner.
    body.extend_from_slice(&3_u32.to_le_bytes());
    body.extend_from_slice(&1_u32.to_le_bytes());
    body.extend_from_slice(&[0; 2]);
    body.extend_from_slice(&2_u32.to_le_bytes());
    body.push(0);
    nullable(&mut body, Some(HEIGHT_OWNER));
    // Side code 4, the flip, ten zero bytes, the scalar and its code 2.
    body.extend_from_slice(&4_u32.to_le_bytes());
    body.push(u8::from(wall.flipped));
    body.extend_from_slice(&[0; 10]);
    body.extend_from_slice(&0.2_f64.to_le_bytes());
    body.extend_from_slice(&2_u32.to_le_bytes());
    body.extend_from_slice(&[0; 4]);
    nullable(&mut body, offset_owner);
    nullable(&mut body, target_group);
    // One null result, the separator, a null aggregate group, and one null
    // edge group.
    body.extend_from_slice(&1_u32.to_le_bytes());
    body.push(0);
    body.extend_from_slice(&0_u32.to_le_bytes());
    body.extend_from_slice(&1_u32.to_le_bytes());
    body.push(0);
    body.extend_from_slice(&[0; 12]);
    body.extend_from_slice(&1_u32.to_le_bytes());
    body.push(0);

    let mut references = vec![HEIGHT_OWNER];
    if offset_owner.is_some() {
        references.extend([OFFSET_OWNER, TARGET_GROUP, TARGET]);
    }
    let mut records = RecordArchive::new();
    let class = (OPERATION_GUID, 7);
    records.append_scope(class, SCOPE, &body, &references, "EdgeFlange");
    let height = length("FlangeHeight", wall.height);
    append_parameter(&mut records, SCOPE, HEIGHT_OWNER, 0, height);
    if let Some(offset) = wall.object_offset {
        let role = if wall.other_offset_role {
            "BendRadius"
        } else {
            "ToObjectOffset"
        };
        let offset = length(role, offset);
        append_parameter(&mut records, SCOPE, OFFSET_OWNER, 1, offset);
        append_group(&mut records, SCOPE, TARGET_GROUP, OBJECT_ROLE, TARGET);
        records.append((SELECTION_GUID, 3), TARGET, &[0; 10], &[]);
    }
    records.finish(smbh, SCOPE)
}
