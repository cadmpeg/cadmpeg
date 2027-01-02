// SPDX-License-Identifier: Apache-2.0
//! Part and assembly records of the `Public Access` stream (`ironcad.md` §5).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::bytes::find_from;
use cadmpeg_core::decode::{utf16le, View};
use cadmpeg_ir::scalar::Magnification;
use cadmpeg_ir::transform::Transform;

use crate::layout::{scene_object_header, scene_record_matrix, scene_record_matrix_short};

pub(crate) const FEATURE: [u8; 6] = [0, 0, 0, 0, 1, 0];

/// The last 12 bytes of every scene object class GUID.
pub(crate) const CLASS_TAIL: [u8; 12] = [
    0x2d, 0x92, 0xcf, 0x11, 0xac, 0x2e, 0x00, 0xa0, 0x24, 0x58, 0x1e, 0x5c,
];

pub(crate) const PART_CLASS: u32 = 0x3de1_004a;

pub(crate) const PART_COPY_CLASS: u32 = 0x3de1_004b;

pub(crate) const PART_COPY_VERSION: u32 = 2;

pub(crate) const COPY_VERSION: u32 = 1;

pub(crate) const OBJECT_MARKER: [u8; 6] = [0xff, 0xff, 0xff, 0xff, 0xe1, 0xff];

/// Modern `Public Access` tree node tag (`0xffe1`).
pub(crate) const TREE_NODE_TAG: [u8; 2] = [0xe1, 0xff];

/// Empty-handle item prefix inside a non-root `0xffe1` node header (`+38..+50`).
const TREE_NODE_SENTINEL: [u8; 12] = [
    0x04, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
];

const TREE_ROOT_KIND_OFFSET: usize = 122;
const TREE_CHILD_KIND_OFFSET: usize = 114;
const TREE_NODE_SENTINEL_OFFSET: usize = 38;
const TREE_KIND_CONTAINER: u32 = 1;
const TREE_KIND_LEAF: u32 = 4;
const TREE_KIND_FEATURE: u32 = 5;

// resource-cap: MAX_TREE_DEPTH = 1
const MAX_TREE_DEPTH: usize = 64;

const PATH_LEAD: usize = 12;

const PATH_OPEN: u32 = 1;

// resource-cap: MAX_PATHS = 1
const MAX_PATHS: usize = 4;

// resource-cap: MAX_PATH_DEPTH = 1
const MAX_PATH_DEPTH: usize = 32;

pub(crate) const PART_VERSIONS: [u32; 2] = [2, 3];

pub(crate) const BODY_SET_CLASS: u32 = 0x3de5_0020;

/// Marker before a record name: `ff ff fe` and a UTF-16 code-unit count.
pub(crate) const NAME_MARKER: [u8; 3] = [0xff, 0xff, 0xfe];

pub(crate) const PROPERTY_MARKER: [u8; 2] = [0xf4, 0xff];

pub(crate) const REAL_PROPERTY: u16 = 5;

pub(crate) const STRING_PROPERTY: u16 = 8;

pub(crate) const INTEGER_PROPERTY: u16 = 3;

pub(crate) const EMPTY_PROPERTY: u16 = 0;

const MATRIX_BYTES: usize = 128;

const ORTHONORMAL_TOLERANCE: f64 = 1.0e-9;

const UNSET_REAL: f64 = -1.0e300;

// resource-cap: MAX_PROPERTY_NAME = 1
const MAX_PROPERTY_NAME: u32 = 256;

pub(crate) const M_TO_MM: f64 = Magnification::MILLIMETERS_PER_METER.get();

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SceneRecord {
    pub(crate) name: String,
    pub(crate) role: Role,
    pub(crate) id: Option<u32>,
    /// Root-to-node identifier path from the `0xffe1` node tree when present
    /// and complete.
    pub(crate) tree_path: Option<Vec<u32>>,
    pub(crate) copy: bool,
    pub(crate) paths: Vec<Vec<u32>>,
    pub(crate) transform: Option<Transform>,
    pub(crate) matrix_searched: bool,
    /// The record stores a version that the specification does not give for
    /// its class.
    pub(crate) version_unrecognized: bool,
    pub(crate) embedded: Option<(u32, Vec<(String, PropertyValue)>)>,
    pub(crate) properties: Vec<(String, PropertyValue)>,
    pub(crate) unread_property: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    Part,
    Assembly,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PropertyValue {
    Real(f64),
    Integer(i32),
    Text(String),
}

impl SceneRecord {
    pub(crate) fn property(&self, name: &str) -> Option<&PropertyValue> {
        self.properties
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value)
    }
}

impl SceneRecord {
    pub(crate) fn is_part(&self) -> bool {
        self.role == Role::Part
    }
}

pub(crate) fn records(payload: &[u8]) -> Vec<SceneRecord> {
    let markers = object_markers(payload);
    let mut out = Vec::new();
    let mut features = false;
    let mut at = 0_usize;
    let mut previous = 0;
    while let Some(found) = find_from(payload, &NAME_MARKER, at) {
        let Some(next_at) = found.checked_add(NAME_MARKER.len()) else {
            break;
        };
        at = next_at;
        let Some((name, after)) = record_name(payload, found) else {
            continue;
        };
        if after
            .checked_add(FEATURE.len())
            .and_then(|end| payload.get(after..end))
            == Some(FEATURE.as_slice())
        {
            features = true;
            continue;
        }
        let Some((version, class)) = object_header(payload, after) else {
            continue;
        };
        let copy = class == PART_COPY_CLASS && version == COPY_VERSION;
        let role = match class {
            PART_CLASS if features => Role::Part,
            PART_CLASS => Role::Assembly,
            PART_COPY_CLASS => Role::Part,
            _ => continue,
        };
        if class == PART_CLASS {
            features = false;
        }
        let opened = first_marker(&markers, previous, found);
        let next = next_name(payload, after).unwrap_or(payload.len());
        let record = payload.get(after..next).unwrap_or_default();
        let mut scene = scene_record(name, role, class, record);
        scene.version_unrecognized = match class {
            PART_CLASS => !PART_VERSIONS.contains(&version),
            _ => ![COPY_VERSION, PART_COPY_VERSION].contains(&version),
        };
        scene.id = opened.map(|(_, id)| id);
        scene.copy = copy;
        if copy {
            let from = opened.map_or(previous, |(position, _)| position);
            scene.paths = payload.get(from..found).map(copy_paths).unwrap_or_default();
        }
        out.push(scene);
        previous = after;
        at = after;
    }
    attach_tree_paths(payload, &mut out);
    out
}

struct TreeNodeInfo {
    id: u32,
    is_part: bool,
    path: Vec<u32>,
}

/// Walks the `0xffe1` recursive scene-node tree when `payload` opens with a
/// valid root node (`id == 0`) and attaches exact `(id, tree_path)` to every
/// scene record in post-order when the tree closes cleanly and matches the
/// parsed records 1-to-1.
fn attach_tree_paths(payload: &[u8], records: &mut [SceneRecord]) {
    if records.is_empty() || records.iter().any(|record| record.copy) {
        return;
    }
    let Some(nodes) = post_order_tree_nodes(payload) else {
        return;
    };
    if nodes.len() != records.len() {
        return;
    }
    let roles_agree = records.iter().zip(&nodes).all(|(record, node)| {
        let expected = if node.is_part {
            Role::Part
        } else {
            Role::Assembly
        };
        record.role == expected
    });
    if !roles_agree {
        return;
    }
    for (record, node) in records.iter_mut().zip(nodes) {
        record.id = Some(node.id);
        record.tree_path = Some(node.path);
    }
}

fn post_order_tree_nodes(payload: &[u8]) -> Option<Vec<TreeNodeInfo>> {
    struct Frame {
        id: u32,
        kind: u32,
        is_part: bool,
        remaining_children: u32,
        path: Vec<u32>,
    }
    if payload.get(..2) != Some(TREE_NODE_TAG.as_slice()) {
        return None;
    }
    if View::u32_le_at(payload, 2) != Some(0) {
        return None;
    }
    let mut headers = Vec::new();
    let mut at = 0usize;
    while let Some(found) = find_from(payload, &TREE_NODE_TAG, at) {
        let Some(next_at) = found.checked_add(TREE_NODE_TAG.len()) else {
            break;
        };
        at = next_at;
        let valid = if found == 0 {
            found
                .checked_add(TREE_ROOT_KIND_OFFSET)
                .and_then(|off| off.checked_add(20))
                .is_some_and(|end| end <= payload.len())
        } else {
            let child_ok = found
                .checked_add(TREE_CHILD_KIND_OFFSET)
                .and_then(|off| off.checked_add(8))
                .is_some_and(|end| end <= payload.len());
            let sentinel_ok = found
                .checked_add(TREE_NODE_SENTINEL_OFFSET)
                .and_then(|start| start.checked_add(12).map(|end| (start, end)))
                .and_then(|(start, end)| payload.get(start..end))
                == Some(TREE_NODE_SENTINEL.as_slice());
            child_ok && sentinel_ok
        };
        if valid {
            headers.push(found);
        }
    }
    let mut stack: Vec<Frame> = Vec::new();
    let mut out = Vec::new();
    for (index, &offset) in headers.iter().enumerate() {
        let is_root = offset == 0;
        if index > 0 && stack.is_empty() {
            return None;
        }
        let id = View::u32_le_at(payload, offset.checked_add(2)?)?;
        let kind_offset = if is_root {
            TREE_ROOT_KIND_OFFSET
        } else {
            TREE_CHILD_KIND_OFFSET
        };
        let kind_at = offset.checked_add(kind_offset)?;
        let kind = View::u32_le_at(payload, kind_at)?;
        if !matches!(
            kind,
            TREE_KIND_CONTAINER | TREE_KIND_LEAF | TREE_KIND_FEATURE
        ) {
            return None;
        }
        let (is_part, child_count) = if kind == TREE_KIND_LEAF {
            if View::u32_le_at(payload, kind_at.checked_add(4)?) != Some(u32::MAX) {
                return None;
            }
            (false, 0)
        } else {
            let flag = View::u32_le_at(payload, kind_at.checked_add(12)?)?;
            let count = View::u32_le_at(payload, kind_at.checked_add(16)?)?;
            (flag == 1, count)
        };
        if stack.len() >= MAX_TREE_DEPTH {
            return None;
        }
        let mut path = stack
            .last()
            .map(|parent| parent.path.clone())
            .unwrap_or_default();
        if let Some(parent) = stack.last_mut() {
            parent.remaining_children = parent.remaining_children.checked_sub(1)?;
        }
        if !is_root {
            path.push(id);
        }
        stack.push(Frame {
            id,
            kind,
            is_part,
            remaining_children: child_count,
            path,
        });
        while stack
            .last()
            .is_some_and(|frame| frame.remaining_children == 0)
        {
            let Some(closed) = stack.pop() else {
                break;
            };
            if closed.kind == TREE_KIND_CONTAINER && closed.id != 0 {
                out.push(TreeNodeInfo {
                    id: closed.id,
                    is_part: closed.is_part,
                    path: closed.path,
                });
            }
        }
    }
    stack.is_empty().then_some(out)
}

/// The name of the record whose name marker is at `at`, and its end. A name is
/// empty only in front of the header of a part copy record of a nonzero version.
fn record_name(payload: &[u8], at: usize) -> Option<(String, usize)> {
    marked_text(payload, at).filter(|(name, after)| {
        !name.is_empty()
            || object_header(payload, *after)
                .is_some_and(|(version, class)| class == PART_COPY_CLASS && version != 0)
    })
}

fn object_markers(payload: &[u8]) -> Vec<(usize, u32)> {
    let mut out = Vec::new();
    let mut at = 0_usize;
    while let Some(found) = find_from(payload, &OBJECT_MARKER, at) {
        let Some(next_at) = found.checked_add(1) else {
            break;
        };
        at = next_at;
        if let Some(id) = found
            .checked_add(OBJECT_MARKER.len())
            .and_then(|off| View::u32_le_at(payload, off))
        {
            out.push((found, id));
        }
    }
    out
}

fn first_marker(markers: &[(usize, u32)], from: usize, to: usize) -> Option<(usize, u32)> {
    let start = markers.partition_point(|(position, _)| *position < from);
    markers
        .get(start)
        .copied()
        .filter(|(position, _)| *position < to)
}

fn copy_paths(bytes: &[u8]) -> Vec<Vec<u32>> {
    let mut out = Vec::new();
    let mut at = PATH_LEAD;
    while at < bytes.len() && out.len() < MAX_PATHS {
        let Some(lead_start) = at.checked_sub(PATH_LEAD) else {
            break;
        };
        let open = bytes
            .get(lead_start..at)
            .is_some_and(|lead| lead.iter().all(|byte| *byte == 0))
            && View::u32_le_at(bytes, at) == Some(PATH_OPEN);
        if !open {
            let Some(next_at) = at.checked_add(1) else {
                break;
            };
            at = next_at;
            continue;
        }
        let path: Vec<u32> = (1..=MAX_PATH_DEPTH)
            .map_while(|index| {
                index
                    .checked_mul(4)
                    .and_then(|off| at.checked_add(off))
                    .and_then(|pos| View::u32_le_at(bytes, pos))
            })
            .take_while(|id| *id > PATH_OPEN)
            .collect();
        let Some(step) = path
            .len()
            .checked_add(1)
            .and_then(|words| words.checked_mul(4))
            .and_then(|bytes_len| at.checked_add(bytes_len))
        else {
            break;
        };
        at = step;
        if !path.is_empty() {
            out.push(path);
        }
    }
    out
}

fn object_header(payload: &[u8], at: usize) -> Option<(u32, u32)> {
    let tail = at.checked_add(scene_object_header::CLASS_TAIL)?;
    let tail_end = tail.checked_add(CLASS_TAIL.len())?;
    let tail_matches = payload.get(tail..tail_end) == Some(CLASS_TAIL.as_slice());
    tail_matches.then_some(())?;
    Some((
        View::u32_le_at(payload, at.checked_add(scene_object_header::VERSION)?)?,
        View::u32_le_at(payload, at.checked_add(scene_object_header::CLASS)?)?,
    ))
}

fn scene_record(name: String, role: Role, class: u32, record: &[u8]) -> SceneRecord {
    let (mut parsed, mut unread_property) = properties(record);
    let guid_end = parsed
        .iter()
        .find(|property| property.name == "ModelGUID")
        .map(|guid| guid.end);
    let located = guid_end.and_then(|end| locate_matrix(record, end));
    let between = guid_end
        .and_then(|start| record.get(start..located.map_or(record.len(), |(at, _, _)| at)))
        .unwrap_or_default();
    let mut embedded = None;
    if class == PART_COPY_CLASS {
        let (copied, unread) = properties(between);
        parsed.extend(copied);
        unread_property = unread_property.or(unread);
    } else if let Some((set_class, set)) = embedded_set(between) {
        let (found, unread) = properties(set);
        unread_property = unread_property.or(unread);
        embedded = Some((set_class, kept(found)));
    }
    SceneRecord {
        name,
        role,
        id: None,
        tree_path: None,
        copy: false,
        paths: Vec::new(),
        transform: located.map(|(_, transform, _)| transform),
        matrix_searched: located.is_some_and(|(_, _, searched)| searched),
        version_unrecognized: false,
        embedded,
        properties: kept(parsed),
        unread_property,
    }
}

/// The class of the first property set that `bytes` holds and the bytes
/// after its class GUID.
fn embedded_set(bytes: &[u8]) -> Option<(u32, &[u8])> {
    let tail = find_from(bytes, &CLASS_TAIL, scene_object_header::CLASS_TAIL)?;
    let class_at = tail
        .checked_sub(scene_object_header::CLASS_TAIL)?
        .checked_add(scene_object_header::CLASS)?;
    let class = View::u32_le_at(bytes, class_at)?;
    Some((class, bytes.get(tail.checked_add(CLASS_TAIL.len())?..)?))
}

fn kept(parsed: Vec<Property>) -> Vec<(String, PropertyValue)> {
    parsed
        .into_iter()
        .filter(|property| property.value != PropertyValue::Real(UNSET_REAL))
        .filter(|property| !matches!(&property.value, PropertyValue::Text(text) if text.is_empty()))
        .map(|property| (property.name, property.value))
        .collect()
}

fn locate_matrix(record: &[u8], guid_end: usize) -> Option<(usize, Transform, bool)> {
    let flag = |offset: usize, value: u8| {
        guid_end.checked_add(offset).and_then(|pos| record.get(pos)) == Some(&value)
    };
    let fixed = if flag(
        scene_record_matrix_short::FLAG,
        scene_record_matrix_short::FLAG_VALUE,
    ) {
        guid_end.checked_add(scene_record_matrix_short::MATRIX)
    } else if flag(scene_record_matrix::FLAG, scene_record_matrix::FLAG_VALUE) {
        guid_end.checked_add(scene_record_matrix::MATRIX)
    } else {
        None
    };
    if let Some(found) =
        fixed.and_then(|at| matrix(record, at).map(|transform| (at, transform, false)))
    {
        return Some(found);
    }
    let last = record.len().checked_sub(MATRIX_BYTES)?;
    let search_start = guid_end.checked_add(1)?;
    (search_start..=last)
        .filter(|&at| {
            at.checked_sub(1).and_then(|prev| record.get(prev))
                == Some(&scene_record_matrix::FLAG_VALUE)
        })
        .find_map(|at| {
            let transform = matrix(record, at)?;
            (transform.rigid_deviation() <= ORTHONORMAL_TOLERANCE).then_some((at, transform, true))
        })
}

fn next_name(payload: &[u8], mut from: usize) -> Option<usize> {
    loop {
        let found = find_from(payload, &NAME_MARKER, from)?;
        if record_name(payload, found).is_some() {
            return Some(found);
        }
        from = found.checked_add(NAME_MARKER.len())?;
    }
}

/// The text behind the name marker at `at`, counted in code units by one
/// byte, and the offset after it.
pub(crate) fn marked_text(bytes: &[u8], at: usize) -> Option<(String, usize)> {
    let (units, end) = marked_units(bytes, at)?;
    Some((printable(units)?, end))
}

/// The UTF-16LE code units of the counted text whose name marker is at `at`,
/// and their end.
pub(crate) fn marked_units(bytes: &[u8], at: usize) -> Option<(&[u8], usize)> {
    let count_at = at.checked_add(NAME_MARKER.len())?;
    if bytes.get(at..count_at)? != NAME_MARKER {
        return None;
    }
    let (units, start) = text_count(bytes, count_at)?;
    let end = start.checked_add(units.checked_mul(2)?)?;
    Some((bytes.get(start..end)?, end))
}

/// The count of a text at `at` and the start of its characters. The count byte
/// `0xff` is followed by the count as a `u16`.
pub(crate) fn text_count(bytes: &[u8], at: usize) -> Option<(usize, usize)> {
    let short = *bytes.get(at)?;
    let after = at.checked_add(1)?;
    if short != u8::MAX {
        return Some((usize::from(short), after));
    }
    let long = View::u16_le_at(bytes, after)?;
    Some((usize::from(long), after.checked_add(2)?))
}

fn printable(bytes: &[u8]) -> Option<String> {
    utf16le(bytes).filter(|text| !text.chars().any(char::is_control))
}

struct Property {
    name: String,
    value: PropertyValue,
    end: usize,
}

fn properties(record: &[u8]) -> (Vec<Property>, Option<String>) {
    let mut out = Vec::new();
    let mut unread = None;
    let mut at = 0_usize;
    while let Some(found) = find_from(record, &PROPERTY_MARKER, at) {
        let Some(next_at) = found.checked_add(PROPERTY_MARKER.len()) else {
            break;
        };
        at = next_at;
        let Some(length) = View::u32_le_at(record, at)
            .filter(|length| *length >= 2 && *length <= MAX_PROPERTY_NAME && length % 2 == 0)
        else {
            continue;
        };
        let Some(name_at) = at.checked_add(4) else {
            break;
        };
        let Some(name) = utf16(record, name_at, length) else {
            continue;
        };
        let Ok(name_bytes) = usize::try_from(length) else {
            continue;
        };
        let Some(value_at) = name_at.checked_add(name_bytes) else {
            break;
        };
        let Some(kind) = View::u16_le_at(record, value_at) else {
            break;
        };
        let Some(body_at) = value_at.checked_add(2) else {
            break;
        };
        let (value, end) = match kind {
            REAL_PROPERTY => {
                let Some(value) = View::f64_le_at(record, body_at) else {
                    break;
                };
                let Some(end) = body_at.checked_add(8) else {
                    break;
                };
                (PropertyValue::Real(value), end)
            }
            STRING_PROPERTY => {
                let Some(length) = View::u32_le_at(record, body_at) else {
                    break;
                };
                let Some(text_at) = body_at.checked_add(4) else {
                    break;
                };
                let Some(text) = utf16(record, text_at, length) else {
                    break;
                };
                let Ok(text_bytes) = usize::try_from(length) else {
                    break;
                };
                let Some(end) = text_at.checked_add(text_bytes) else {
                    break;
                };
                (PropertyValue::Text(text), end)
            }
            INTEGER_PROPERTY => {
                let Some(value) = View::i32_le_at(record, body_at) else {
                    break;
                };
                let Some(end) = body_at.checked_add(4) else {
                    break;
                };
                (PropertyValue::Integer(value), end)
            }
            EMPTY_PROPERTY => {
                at = body_at;
                continue;
            }
            _ => {
                unread.get_or_insert(name);
                at = body_at;
                continue;
            }
        };
        let last = name == "ModelGUID";
        out.push(Property { name, value, end });
        if last {
            break;
        }
        at = end;
    }
    (out, unread)
}

fn utf16(bytes: &[u8], at: usize, length: u32) -> Option<String> {
    let end = at.checked_add(usize::try_from(length).ok()? & !1)?;
    printable(bytes.get(at..end)?.strip_suffix(&[0, 0])?)
}

fn matrix(payload: &[u8], at: usize) -> Option<Transform> {
    let m = View::finite_f64s_le_at::<16>(payload, at)?;
    Transform::from_matrix([
        [m[0], m[4], m[8], m[12]],
        [m[1], m[5], m[9], m[13]],
        [m[2], m[6], m[10], m[14]],
        [m[3], m[7], m[11], m[15]],
    ])?
    .scaled_translation(Magnification::MILLIMETERS_PER_METER.into())
}

#[cfg(test)]
mod tests;
