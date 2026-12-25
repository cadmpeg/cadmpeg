// SPDX-License-Identifier: Apache-2.0
//! Generated designs whose one timeline item is a `Rip` or a `Corner Closure`.

use super::operand_records::{append_group, append_parameter, Parameter};
use super::record_archive::RecordArchive;
use super::sheet_metal_fixture::{append_settings, SCOPE, SETTINGS};
use super::sheet_metal_rule::Rule;
use super::{lp_utf16, push_reference_u64};
use crate::records::presentation::{
    BROWSER_NODE_BASE_TYPE_GUID, BROWSER_NODE_TYPE_GUID, BROWSER_NODE_TYPE_VERSION,
};
use crate::records::sheet_metal_settings::CORNER_GUID;

const RIP_GUID: &str = "DF92E94F-7F86-495F-814D-B3DD2D139C5E";
const CORNER_CLOSURE_GUID: &str = "25C0150F-1326-46F3-8F4F-BAA52D09251E";
const SELECTION_GUID: &str = "5662F619-2281-4AD9-93DC-1FCFDA1062E7";
const BODY_GUID: &str = "9716F783-676D-42E0-93F9-EBF273E7C035";
const POINT_GUID: &str = "69EE2FA7-BCC7-449E-9CA9-976CEFDFED44";
const RESULT: u32 = 1590;
/// The Design entity that the browser node at [`RESULT`] shows.
const RESULT_BODY: u32 = 1595;
const GAP_OWNER: u32 = 1540;
const OFFSET_OWNERS: [u32; 2] = [1550, 1555];
const POINTS: [u32; 2] = [1560, 1565];
const SIZE_OWNER: u32 = 1570;
const RELIEF: u32 = 1575;

/// The first and the second group of either scope.
pub(crate) const GROUPS: [u32; 2] = [1520, 1530];
/// The one member of each group.
pub(crate) const MEMBERS: [u32; 2] = [1525, 1535];
/// The record that selects the vertex or the edge of each point of a rip.
pub(crate) const PICKS: [u32; 2] = [1561, 1566];

/// What a `Rip` scope stores. Lengths are in millimetres.
#[derive(Clone, Copy)]
pub(crate) struct RipFrame {
    pub(crate) mode: u32,
    pub(crate) gap: Option<f64>,
    /// The position of each point and its offset along an edge.
    pub(crate) points: Option<[([f64; 3], Option<f64>); 2]>,
    pub(crate) results: u32,
}

/// What a `Corner Closure` scope stores. Lengths are in millimetres.
#[derive(Clone, Copy)]
pub(crate) struct CornerFrame {
    pub(crate) bend_transition: u32,
    pub(crate) closure_type: u32,
    pub(crate) gap: Option<f64>,
    /// The shape word and the size of its own corner relief.
    pub(crate) relief: Option<(u32, Option<f64>)>,
    /// The type version of the record of that relief.
    pub(crate) relief_version: u32,
    /// Whether the prefix has the zero word of an extension.
    pub(crate) extended: bool,
    /// The number of edge groups that the frame counts.
    pub(crate) edges: u32,
}

impl CornerFrame {
    /// A closure with the gap and the relief of its rule.
    pub(crate) const PLAIN: Self = Self {
        bend_transition: 0,
        closure_type: 1,
        gap: None,
        relief: None,
        relief_version: 1,
        extended: false,
        edges: 2,
    };
}

fn word(bytes: &mut Vec<u8>, value: u32) {
    bytes.extend_from_slice(&value.to_le_bytes());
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

/// Append the browser node of the result body, which the scope creates.
fn append_result(records: &mut RecordArchive) {
    let mut node = vec![0; 10];
    lp_utf16(&mut node, "11111111-2222-8333-A444-000000001590");
    // Not hidden, and one body.
    node.extend_from_slice(&[0, 1]);
    push_reference_u64(&mut node, u64::from(RESULT_BODY));
    push_reference_u64(&mut node, u64::from(SCOPE));
    records.derive(BROWSER_NODE_TYPE_GUID, BROWSER_NODE_BASE_TYPE_GUID);
    let class = (BROWSER_NODE_TYPE_GUID, BROWSER_NODE_TYPE_VERSION);
    records.append(class, RESULT, &node, &[]);
}

/// The body of the point-data record at `position`, picked by `pick`.
fn point_body(position: [f64; 3], pick: u32, offset_owner: Option<u32>) -> Vec<u8> {
    let mut body = vec![0; 30];
    nullable(&mut body, offset_owner);
    for coordinate in position {
        body.extend_from_slice(&(coordinate / 10.0).to_le_bytes());
    }
    word(&mut body, if offset_owner.is_some() { 21 } else { 1 });
    for _ in 0..3 {
        body.extend_from_slice(&(-1.0_f64).to_le_bytes());
    }
    word(&mut body, 1);
    push_reference_u64(&mut body, u64::from(pick));
    body.extend_from_slice(&[0; 2]);
    body
}

/// An archive whose one timeline item is a `Rip` with `frame`.
pub(crate) fn f3d_with_rip(smbh: &[u8], frame: RipFrame) -> Vec<u8> {
    let mut records = RecordArchive::new();
    let offsets = frame
        .points
        .map_or([None; 2], |points| points.map(|(_, offset)| offset));
    let owners = [
        offsets[0].map(|_| OFFSET_OWNERS[0]),
        offsets[1].map(|_| OFFSET_OWNERS[1]),
    ];
    let gap_owner = frame.gap.map(|_| GAP_OWNER);
    let mut body = vec![0; 10];
    push_reference_u64(&mut body, u64::from(GROUPS[0]));
    nullable(&mut body, gap_owner);
    for owner in owners {
        nullable(&mut body, owner);
    }
    for point in POINTS {
        nullable(&mut body, frame.points.map(|_| point));
    }
    word(&mut body, frame.mode);
    word(&mut body, 0);
    word(&mut body, frame.results);
    for _ in 0..frame.results {
        push_reference_u64(&mut body, u64::from(RESULT));
    }
    word(&mut body, 0);
    word(&mut body, 1);
    push_reference_u64(&mut body, u64::from(GROUPS[1]));
    let mut references = vec![GROUPS[0], MEMBERS[0], GROUPS[1], MEMBERS[1]];
    references.extend(gap_owner.into_iter().chain(owners.into_iter().flatten()));
    if frame.points.is_some() {
        references.extend(POINTS.into_iter().chain(PICKS));
    }
    records.append_scope((RIP_GUID, 1), SCOPE, &body, &references, "Rip");
    append_group(&mut records, SCOPE, GROUPS[0], 0x08, MEMBERS[0]);
    records.append((SELECTION_GUID, 3), MEMBERS[0], &[0; 10], &[]);
    append_group(&mut records, SCOPE, GROUPS[1], 0x04, MEMBERS[1]);
    records.append((BODY_GUID, 1), MEMBERS[1], &[0; 10], &[]);
    if let Some(gap) = frame.gap {
        append_parameter(&mut records, SCOPE, GAP_OWNER, 0, length("GapSize", gap));
    }
    for (at, role) in ["Offset1", "Offset2"].into_iter().enumerate() {
        if let Some(offset) = offsets[at] {
            let ordinal = if at == 0 { 1 } else { 2 };
            let offset = length(role, offset);
            append_parameter(&mut records, SCOPE, OFFSET_OWNERS[at], ordinal, offset);
        }
        if let Some(points) = frame.points {
            let point = point_body(points[at].0, PICKS[at], owners[at]);
            records.append((POINT_GUID, 3), POINTS[at], &point, &[]);
            records.append((SELECTION_GUID, 3), PICKS[at], &[0; 10], &[]);
        }
    }
    append_result(&mut records);
    records.finish(smbh, SCOPE)
}

/// An archive whose one timeline item is a `Corner Closure` with `frame`.
pub(crate) fn f3d_with_corner_closure(smbh: &[u8], frame: CornerFrame) -> Vec<u8> {
    let mut records = RecordArchive::new();
    let gap_owner = frame.gap.map(|_| GAP_OWNER);
    let mut body = vec![0; 9];
    body.push(u8::from(frame.extended));
    if frame.extended {
        word(&mut body, 0);
    }
    word(&mut body, 0);
    word(&mut body, frame.bend_transition);
    word(&mut body, frame.closure_type);
    push_reference_u64(&mut body, u64::from(SETTINGS));
    body.extend([1, 0]);
    nullable(&mut body, gap_owner);
    body.push(0);
    word(&mut body, 1);
    push_reference_u64(&mut body, u64::from(RESULT));
    word(&mut body, 1);
    word(&mut body, frame.edges);
    for group in GROUPS {
        push_reference_u64(&mut body, u64::from(group));
    }
    let mut references = vec![GROUPS[0], MEMBERS[0], GROUPS[1], MEMBERS[1], SETTINGS];
    references.extend(gap_owner);
    if let Some((_, size)) = frame.relief {
        references.extend(size.map(|_| SIZE_OWNER).into_iter().chain([RELIEF]));
    }
    let class = (CORNER_CLOSURE_GUID, 1);
    records.append_scope(class, SCOPE, &body, &references, "Corner Closure");
    append_settings(&mut records, Rule::new(1));
    for (group, member) in GROUPS.into_iter().zip(MEMBERS) {
        append_group(&mut records, SCOPE, group, 0x08, member);
        records.append((SELECTION_GUID, 3), member, &[0; 10], &[]);
    }
    if let Some(gap) = frame.gap {
        append_parameter(&mut records, SCOPE, GAP_OWNER, 0, length("Gap", gap));
    }
    if let Some((shape, size)) = frame.relief {
        let mut relief = vec![0; 10];
        nullable(&mut relief, size.map(|_| SIZE_OWNER));
        word(&mut relief, 0);
        word(&mut relief, shape);
        relief.extend_from_slice(&[0; 6]);
        records.append((CORNER_GUID, frame.relief_version), RELIEF, &relief, &[]);
        if let Some(size) = size {
            let size = length("TwoBendReliefSize", size);
            append_parameter(&mut records, SCOPE, SIZE_OWNER, 1, size);
        }
    }
    append_result(&mut records);
    records.finish(smbh, SCOPE)
}
