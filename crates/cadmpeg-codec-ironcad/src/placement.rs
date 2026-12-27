// SPDX-License-Identifier: Apache-2.0
//! Part and assembly records of the `Public Access` stream (`ironcad.md` §5).

use cadmpeg_core::bytes::find_from;
use cadmpeg_core::decode::View;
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
    let mut at = 0;
    let mut previous = 0;
    while let Some(found) = find_from(payload, &NAME_MARKER, at) {
        at = found + NAME_MARKER.len();
        let Some((name, after)) = record_name(payload, found) else {
            continue;
        };
        if payload.get(after..after + FEATURE.len()) == Some(FEATURE.as_slice()) {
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
        at = found + TREE_NODE_TAG.len();
        let valid = if found == 0 {
            found + TREE_ROOT_KIND_OFFSET + 20 <= payload.len()
        } else {
            found + TREE_CHILD_KIND_OFFSET + 8 <= payload.len()
                && payload
                    .get(found + TREE_NODE_SENTINEL_OFFSET..found + TREE_NODE_SENTINEL_OFFSET + 12)
                    == Some(TREE_NODE_SENTINEL.as_slice())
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
        let id = View::u32_le_at(payload, offset + 2)?;
        let kind_offset = if is_root {
            TREE_ROOT_KIND_OFFSET
        } else {
            TREE_CHILD_KIND_OFFSET
        };
        let kind = View::u32_le_at(payload, offset + kind_offset)?;
        if !matches!(
            kind,
            TREE_KIND_CONTAINER | TREE_KIND_LEAF | TREE_KIND_FEATURE
        ) {
            return None;
        }
        let (is_part, child_count) = if kind == TREE_KIND_LEAF {
            if View::u32_le_at(payload, offset + kind_offset + 4) != Some(u32::MAX) {
                return None;
            }
            (false, 0)
        } else {
            let flag = View::u32_le_at(payload, offset + kind_offset + 12)?;
            let count = View::u32_le_at(payload, offset + kind_offset + 16)?;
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
/// empty only in front of the header of a version 1 or 2 part copy record.
fn record_name(payload: &[u8], at: usize) -> Option<(String, usize)> {
    marked_text(payload, at).filter(|(name, after)| {
        !name.is_empty()
            || object_header(payload, *after).is_some_and(|(version, class)| {
                class == PART_COPY_CLASS
                    && (version == COPY_VERSION || version == PART_COPY_VERSION)
            })
    })
}

fn object_markers(payload: &[u8]) -> Vec<(usize, u32)> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(found) = find_from(payload, &OBJECT_MARKER, at) {
        at = found + 1;
        if let Some(id) = View::u32_le_at(payload, found + OBJECT_MARKER.len()) {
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
        let open = bytes[at - PATH_LEAD..at].iter().all(|byte| *byte == 0)
            && View::u32_le_at(bytes, at) == Some(PATH_OPEN);
        if !open {
            at += 1;
            continue;
        }
        let path: Vec<u32> = (1..=MAX_PATH_DEPTH)
            .map_while(|index| View::u32_le_at(bytes, at + 4 * index))
            .take_while(|id| *id > PATH_OPEN)
            .collect();
        at += 4 * (path.len() + 1);
        if !path.is_empty() {
            out.push(path);
        }
    }
    out
}

fn object_header(payload: &[u8], at: usize) -> Option<(u32, u32)> {
    let tail = at + scene_object_header::CLASS_TAIL;
    let tail_matches = payload.get(tail..tail + CLASS_TAIL.len()) == Some(CLASS_TAIL.as_slice());
    tail_matches.then_some(())?;
    Some((
        View::u32_le_at(payload, at + scene_object_header::VERSION)?,
        View::u32_le_at(payload, at + scene_object_header::CLASS)?,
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
    let class = View::u32_le_at(
        bytes,
        tail - scene_object_header::CLASS_TAIL + scene_object_header::CLASS,
    )?;
    Some((class, bytes.get(tail + CLASS_TAIL.len()..)?))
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
    let flag = |offset: usize, value: u8| record.get(guid_end + offset) == Some(&value);
    let fixed = if flag(
        scene_record_matrix_short::FLAG,
        scene_record_matrix_short::FLAG_VALUE,
    ) {
        Some(guid_end + scene_record_matrix_short::MATRIX)
    } else if flag(scene_record_matrix::FLAG, scene_record_matrix::FLAG_VALUE) {
        Some(guid_end + scene_record_matrix::MATRIX)
    } else {
        None
    };
    if let Some(found) =
        fixed.and_then(|at| matrix(record, at).map(|transform| (at, transform, false)))
    {
        return Some(found);
    }
    let last = record.len().checked_sub(MATRIX_BYTES)?;
    (guid_end + 1..=last)
        .filter(|&at| record[at - 1] == scene_record_matrix::FLAG_VALUE)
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
        from = found + NAME_MARKER.len();
    }
}

/// The UTF-16LE text behind the name marker and its `u8` count at `at`, and
/// the end of the text.
pub(crate) fn marked_text(payload: &[u8], at: usize) -> Option<(String, usize)> {
    let start = at + NAME_MARKER.len() + 1;
    let (marker, count) = payload.get(at..start)?.split_at(NAME_MARKER.len());
    if marker != NAME_MARKER {
        return None;
    }
    let units: Vec<u16> = (0..usize::from(count[0]))
        .map(|index| View::u16_le_at(payload, start + 2 * index))
        .collect::<Option<_>>()?;
    let text = String::from_utf16(&units).ok()?;
    let end = start + 2 * units.len();
    text.chars().all(|c| !c.is_control()).then_some((text, end))
}

struct Property {
    name: String,
    value: PropertyValue,
    end: usize,
}

fn properties(record: &[u8]) -> (Vec<Property>, Option<String>) {
    let mut out = Vec::new();
    let mut unread = None;
    let mut at = 0;
    while let Some(found) = find_from(record, &PROPERTY_MARKER, at) {
        at = found + PROPERTY_MARKER.len();
        let Some(length) = View::u32_le_at(record, at)
            .filter(|length| *length >= 2 && *length <= MAX_PROPERTY_NAME && length % 2 == 0)
        else {
            continue;
        };
        let Some(name) = utf16(record, at + 4, length) else {
            continue;
        };
        let Ok(name_bytes) = usize::try_from(length) else {
            continue;
        };
        let value_at = at + 4 + name_bytes;
        let Some(kind) = View::u16_le_at(record, value_at) else {
            break;
        };
        let (value, end) = match kind {
            REAL_PROPERTY => {
                let Some(value) = View::f64_le_at(record, value_at + 2) else {
                    break;
                };
                (PropertyValue::Real(value), value_at + 10)
            }
            STRING_PROPERTY => {
                let Some(length) = View::u32_le_at(record, value_at + 2) else {
                    break;
                };
                let Some(text) = utf16(record, value_at + 6, length) else {
                    break;
                };
                let Ok(text_bytes) = usize::try_from(length) else {
                    break;
                };
                (PropertyValue::Text(text), value_at + 6 + text_bytes)
            }
            INTEGER_PROPERTY => {
                let Some(value) = View::i32_le_at(record, value_at + 2) else {
                    break;
                };
                (PropertyValue::Integer(value), value_at + 6)
            }
            EMPTY_PROPERTY => {
                at = value_at + 2;
                continue;
            }
            _ => {
                unread.get_or_insert(name);
                at = value_at + 2;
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
    let units = usize::try_from(length).ok()? / 2;
    let units: Vec<u16> = (0..units)
        .map(|index| View::u16_le_at(bytes, at + 2 * index))
        .collect::<Option<_>>()?;
    let (&last, text) = units.split_last()?;
    (last == 0).then_some(())?;
    let text = String::from_utf16(text).ok()?;
    text.chars().all(|c| !c.is_control()).then_some(text)
}

fn matrix(payload: &[u8], at: usize) -> Option<Transform> {
    let m = View::finite_f64s_le_at::<16>(payload, at)?;
    Transform::from_matrix(std::array::from_fn(|row| {
        [m[row], m[4 + row], m[8 + row], m[12 + row]]
    }))?
    .scaled_translation(Magnification::MILLIMETERS_PER_METER.into())
}

#[cfg(test)]
mod tests;
