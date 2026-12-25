// SPDX-License-Identifier: Apache-2.0
//! Cosmetic thread features (`JMThreadFunction`, `docs/formats/solidedge.md` §7.2).

use std::collections::BTreeMap;

use cadmpeg_core::decode::View;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::dressup::{StandardSize, Thread, ThreadLength, ThreadSpec};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::{Picks, SetSelection};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, PositiveLength};
use cadmpeg_ir::topology::Unstated;

use crate::extents::{
    typed_list1_slot, typed_one_slot, DOUBLE_CLASS, MARK_ALT, MARK_REF, MM_PER_M, TAG_LIST, TAG_ONE,
};
use crate::features::{feature_id, feature_indices, part_functions, Listed};
use crate::layout::{double_value, hole_prop_data};
use crate::loss::SolidEdgeLossCode;
use crate::proxy::{counted_name_end, edge_selection, face_selection, PROXY_CLASS};
use crate::psm::{Cluster, Object, TypeTable};

/// The function name of an external or internal thread feature.
pub(crate) const THREAD_FUNCTION: &str = "JMThreadFunction";
/// The class of the hole and thread properties object.
const PROP_DATA_CLASS: &str = "CLSID_JMHolePropData";
/// The `hole_type` value stored in `CLSID_JMHolePropData` for a thread feature.
const PROP_TYPE_THREAD: u32 = 5;
/// The marker function inside a thread feature's `CLSID_JMHolePropData`.
const THREAD_MARKER: &[u8] = b"JMThreadParamsToHoleDataUpdateFunc\0";
/// Slot count expected after [`THREAD_MARKER`].
const MARKER_SLOTS: u32 = 5;
/// Thread-kind word preceding the three inline thread diameters (§7.2).
const THREAD_INTERNAL: u32 = 0;
const THREAD_EXTERNAL: u32 = 1;
/// Millimetres per inch for inch-unit thread tables (§7.2).
const MM_PER_IN: f64 = 25.4;
/// Byte offsets after the end of `JMThreadFunction\0` (§7.2).
const PROP_SLOT: usize = 60;
const FACE_SLOT: usize = 88;
const DIRECTION_SLOT: usize = 120;
const START_SLOT: usize = 152;
const DEPTH_SLOT: usize = 184;
/// Offset of the thread-length mode word in `CLSID_JMHolePropData` (`0` blind, `1` full).
const DEPTH_MODE_OFFSET: usize = 88;
const DEPTH_MODE_BLIND: u32 = 0;
const DEPTH_MODE_FULL: u32 = 1;
/// Printable ASCII code-unit range accepted in thread strings.
const ASCII_UNITS: std::ops::RangeInclusive<u16> = 0x20..=0x7e;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ThreadKind {
    Internal,
    External,
}

pub(crate) struct InlineThread {
    pub(crate) kind: ThreadKind,
    pub(crate) major_mm: f64,
    pub(crate) minor_mm: f64,
    pub(crate) internal_minor_mm: f64,
    pub(crate) external_minor_mm: f64,
    pub(crate) designation: String,
    pub(crate) standard: Option<String>,
    pub(crate) unit_scale: f64,
}

struct ParsedProp {
    thread: InlineThread,
    depth_mode: Option<u32>,
}

fn skip_slot(bytes: &[u8], at: usize) -> Option<usize> {
    let tag = View::u32_le_at(bytes, at)?;
    let second = View::u32_le_at(bytes, at.checked_add(4)?)?;
    if tag == TAG_ONE && (second == MARK_REF || second == MARK_ALT) {
        let next = at.checked_add(28)?;
        return (next <= bytes.len()).then_some(next);
    }
    if tag == TAG_LIST {
        if second == 0 {
            let next = at.checked_add(8)?;
            return (next <= bytes.len()).then_some(next);
        }
        if View::u32_le_at(bytes, at.checked_add(8)?)? == MARK_REF {
            let count = usize::try_from(second).ok()?;
            let head = at.checked_add(12)?;
            if count > bytes.len().checked_sub(head)? / 20 {
                return None;
            }
            return head.checked_add(count.checked_mul(20)?);
        }
    }
    None
}

/// The counted printable ASCII text at `at`, two bytes a character, and the
/// offset after it.
pub(crate) fn read_utf16_counted(bytes: &[u8], at: usize) -> Option<(String, usize)> {
    let units = usize::try_from(View::u32_le_at(bytes, at)?).ok()?;
    let start = at.checked_add(4)?;
    let byte_len = units.checked_mul(2)?;
    let end = start.checked_add(byte_len)?;
    if end > bytes.len() {
        return None;
    }
    let mut text = String::with_capacity(units);
    for index in 0..units {
        let unit = View::u16_le_at(bytes, start.checked_add(index.checked_mul(2)?)?)?;
        if !ASCII_UNITS.contains(&unit) {
            return None;
        }
        text.push(char::from(u8::try_from(unit).ok()?));
    }
    Some((text, end))
}

fn parse_standard_after_designation(
    bytes: &[u8],
    after_designation: usize,
) -> Result<Option<String>, ()> {
    let mut at = after_designation;
    for expected in [1_u32, 2, 1] {
        if View::u32_le_at(bytes, at).ok_or(())? != expected {
            return Err(());
        }
        at = at.checked_add(4).ok_or(())?;
    }
    // Three f64 values follow the header triple.
    at = at.checked_add(24).ok_or(())?;
    if View::u32_le_at(bytes, at).ok_or(())? != 1 {
        return Err(());
    }
    at = at.checked_add(4).ok_or(())?;
    if bytes
        .get(at..at.checked_add(28).ok_or(())?)
        .ok_or(())?
        .iter()
        .any(|&b| b != 0)
    {
        return Err(());
    }
    at = at.checked_add(28).ok_or(())?;
    let (_, after_prefix) = read_utf16_counted(bytes, at).ok_or(())?;
    at = after_prefix;
    if View::u32_le_at(bytes, at).ok_or(())? != 0
        || View::u32_le_at(bytes, at.checked_add(4).ok_or(())?).ok_or(())? != 3
    {
        return Err(());
    }
    let entry_count =
        usize::try_from(View::u32_le_at(bytes, at.checked_add(8).ok_or(())?).ok_or(())?)
            .map_err(|_| ())?;
    at = at
        .checked_add(12)
        .and_then(|base| base.checked_add(entry_count.checked_mul(6)?))
        .ok_or(())?;
    let (standard, _) = read_utf16_counted(bytes, at).ok_or(())?;
    Ok((!standard.is_empty()).then_some(standard))
}

/// Parse the inline thread block following a counted update function name
/// inside `CLSID_JMHolePropData` (§7.2).
///
/// The `u32` kind word immediately after the reference slots selects the
/// thread's physical minor diameter: `0` (internal) selects the second value
/// (`D1`) and `1` (external) selects the third value (`d3`).
pub(crate) fn parse_inline_thread(bytes: &[u8], marker_end: usize) -> Option<InlineThread> {
    let slot_count = usize::try_from(View::u32_le_at(bytes, marker_end)?).ok()?;
    let mut at = marker_end.checked_add(4)?;
    if slot_count > bytes.len().checked_sub(at)? / 8 {
        return None;
    }
    for _ in 0..slot_count {
        at = skip_slot(bytes, at)?;
    }
    let kind = match View::u32_le_at(bytes, at)? {
        THREAD_INTERNAL => ThreadKind::Internal,
        THREAD_EXTERNAL => ThreadKind::External,
        _ => return None,
    };
    at = at.checked_add(4)?;
    let major = View::f64_le_at(bytes, at)?;
    let internal_minor = View::f64_le_at(bytes, at.checked_add(8)?)?;
    let external_minor = View::f64_le_at(bytes, at.checked_add(16)?)?;
    if !(major.is_finite()
        && internal_minor.is_finite()
        && external_minor.is_finite()
        && internal_minor > 0.0
        && external_minor > 0.0
        && major > internal_minor
        && major > external_minor)
    {
        return None;
    }
    let (designation, after_designation) = read_utf16_counted(bytes, at.checked_add(24)?)?;
    if designation.is_empty() {
        return None;
    }
    let standard = parse_standard_after_designation(bytes, after_designation).ok()?;
    let unit_scale = if standard.as_deref().is_some_and(|s| s.contains("Inch")) {
        MM_PER_IN
    } else {
        1.0
    };
    let major_mm = major * unit_scale;
    let internal_minor_mm = internal_minor * unit_scale;
    let external_minor_mm = external_minor * unit_scale;
    if !(major_mm.is_finite() && internal_minor_mm.is_finite() && external_minor_mm.is_finite()) {
        return None;
    }
    let minor_mm = match kind {
        ThreadKind::Internal => internal_minor_mm,
        ThreadKind::External => external_minor_mm,
    };
    Some(InlineThread {
        kind,
        major_mm,
        minor_mm,
        internal_minor_mm,
        external_minor_mm,
        designation,
        standard,
        unit_scale,
    })
}

fn parse_hole_prop_thread(bytes: &[u8]) -> Option<ParsedProp> {
    if View::u32_le_at(bytes, hole_prop_data::HOLE_TYPE)? != PROP_TYPE_THREAD {
        return None;
    }
    let marker_end = counted_name_end(bytes, THREAD_MARKER)?;
    if View::u32_le_at(bytes, marker_end)? != MARKER_SLOTS {
        return None;
    }
    let thread = parse_inline_thread(bytes, marker_end)?;
    let depth_mode = View::u32_le_at(bytes, DEPTH_MODE_OFFSET);
    Some(ParsedProp { thread, depth_mode })
}

pub(crate) fn standard_size(designation: String, standard: Option<String>) -> Option<StandardSize> {
    let designation = NonBlankString::new(designation)?;
    Some(match standard.and_then(NonBlankString::new) {
        Some(std_name) => StandardSize {
            standard: std_name,
            kind: None,
            size: Some(Dimension::Literal(designation)),
            class: None,
        },
        None => StandardSize {
            standard: designation,
            kind: None,
            size: None,
            class: None,
        },
    })
}

fn read_double_object(cluster: &Cluster<'_>, types: &TypeTable, id: u32) -> Option<f64> {
    let object = cluster.object(id)?;
    if types.class_name(object.form, object.flags) != Some(DOUBLE_CLASS) {
        return None;
    }
    View::f64_le_at(object.bytes, double_value::VALUE).filter(|value| value.is_finite())
}

struct ThreadRead {
    thread: Thread,
    selection_incomplete: bool,
    standard_absent: bool,
    unread_fields: Vec<&'static str>,
}

fn read_thread(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
) -> Result<ThreadRead, String> {
    let prop_id = typed_one_slot(object.bytes, end.checked_add(PROP_SLOT).ok_or("overflow")?)
        .ok_or("missing properties slot")?;
    let prop = cluster
        .object(prop_id)
        .filter(|item| types.class_name(item.form, item.flags) == Some(PROP_DATA_CLASS))
        .ok_or("properties object is absent or has another class")?;
    let parsed = parse_hole_prop_thread(prop.bytes)
        .ok_or("thread properties object does not match the thread layout")?;

    let face_id = typed_list1_slot(object.bytes, end.checked_add(FACE_SLOT).ok_or("overflow")?)
        .ok_or("missing face slot")?;
    let face_obj = cluster
        .object(face_id)
        .filter(|item| types.class_name(item.form, item.flags) == Some(PROXY_CLASS))
        .ok_or("face proxy object is absent or has another class")?;
    let (face, face_complete): (SetSelection, bool) = face_selection(&face_obj);

    let mut native_options = NativeOptions::new();
    let mut unread_fields = Vec::new();
    let key = |name| CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), name);
    if let (Some(name), Some(value)) = (
        key("thread-internal-minor-diameter"),
        FiniteReal::new(parsed.thread.internal_minor_mm),
    ) {
        native_options.insert(name, NativeOption::Real(Dimension::Literal(value)));
    }
    if let (Some(name), Some(value)) = (
        key("thread-external-minor-diameter"),
        FiniteReal::new(parsed.thread.external_minor_mm),
    ) {
        native_options.insert(name, NativeOption::Real(Dimension::Literal(value)));
    }
    match end
        .checked_add(DIRECTION_SLOT)
        .and_then(|at| typed_list1_slot(object.bytes, at))
    {
        Some(0) => {}
        Some(dir_id) => {
            if let Some(dir_val) =
                read_double_object(cluster, types, dir_id).and_then(FiniteReal::new)
            {
                if let Some(name) = key("thread-direction") {
                    native_options.insert(name, NativeOption::Real(Dimension::Literal(dir_val)));
                }
            } else {
                unread_fields.push("direction slot target");
            }
        }
        None => unread_fields.push("direction slot"),
    }

    let mut start = None;
    let selection_incomplete = !face_complete;
    match end
        .checked_add(START_SLOT)
        .and_then(|at| typed_list1_slot(object.bytes, at))
    {
        Some(0) => {}
        Some(start_id) => {
            if let Some(start_obj) = cluster
                .object(start_id)
                .filter(|item| types.class_name(item.form, item.flags) == Some(PROXY_CLASS))
            {
                let (sel, complete): (SetSelection, bool) = edge_selection(&start_obj);
                if matches!(sel.picks, Picks::Named(_)) && complete {
                    start = Some(sel);
                } else {
                    if let Some(name) = key("thread-start-object") {
                        native_options.insert(
                            name,
                            NativeOption::Integer(Dimension::Literal(i64::from(start_id))),
                        );
                    }
                    unread_fields.push("start edge selection");
                }
            } else {
                if let Some(name) = key("thread-start-object") {
                    native_options.insert(
                        name,
                        NativeOption::Integer(Dimension::Literal(i64::from(start_id))),
                    );
                }
                unread_fields.push("start slot target");
            }
        }
        None => unread_fields.push("start slot"),
    }

    let depth_id = typed_one_slot(object.bytes, end.checked_add(DEPTH_SLOT).ok_or("overflow")?)
        .ok_or("missing depth slot")?;
    let length = if depth_id == 0 {
        (parsed.depth_mode == Some(DEPTH_MODE_FULL)).then_some(ThreadLength::Full)
    } else if parsed.depth_mode == Some(DEPTH_MODE_BLIND) {
        read_double_object(cluster, types, depth_id)
            .and_then(|metres| PositiveLength::new(metres * MM_PER_M))
            .map(|len| ThreadLength::Blind(Dimension::Literal(len)))
    } else {
        None
    };
    if length.is_none() {
        unread_fields.push("depth");
    }

    let standard_absent = parsed.thread.standard.is_none();
    let standard = standard_size(parsed.thread.designation, parsed.thread.standard)
        .ok_or("thread designation is blank")?;
    let spec = ThreadSpec {
        standard: Some(standard),
        major_diameter: PositiveLength::new(parsed.thread.major_mm).map(Dimension::Literal),
        minor_diameter: PositiveLength::new(parsed.thread.minor_mm).map(Dimension::Literal),
        pitch_diameter: None,
        pitch: None,
        hand: None,
        length,
        modeled: None,
    };
    Ok(ThreadRead {
        thread: Thread {
            face,
            start,
            spec,
            native_options,
            source_settings: BTreeMap::new(),
        },
        selection_incomplete,
        standard_absent,
        unread_fields,
    })
}

/// Project listed `JMThreadFunction` features onto [`FeatureOperation::Thread`].
pub(crate) fn project(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    let feature_indices = feature_indices(&ir.design.features);
    let mut unread_selections = 0_usize;
    for (id, _function, object, end) in
        part_functions(cluster, types, listed, |name| name == THREAD_FUNCTION)
    {
        let Some(feature) = feature_indices
            .get(&feature_id(id))
            .and_then(|&index| ir.design.features.get_mut(index))
        else {
            continue;
        };
        match read_thread(cluster, types, &object, end) {
            Ok(read) => {
                let has_length = read.thread.spec.length.is_some();
                let has_unread = !read.unread_fields.is_empty();
                feature.definition.operation = FeatureOperation::Thread(Box::new(read.thread));
                if !has_length || has_unread {
                    feature.unstated = Some(Unstated::Members);
                }
                if has_unread {
                    losses.push(SolidEdgeLossCode::FeatureThreadUnread.note(format!(
                        "thread feature {id:#x}: unreadable or incomplete {}",
                        read.unread_fields.join(", ")
                    )));
                }
                let standard_note = if read.standard_absent {
                    "; no thread standard name is stored, so the designation is placed in \
                     standard with size omitted and metric scale is assumed"
                } else {
                    ""
                };
                unread_selections += usize::from(read.selection_incomplete);
                losses.push(SolidEdgeLossCode::FeatureThreadAssumed.note(format!(
                    "thread feature {id:#x} leaves pitch, hand, modeled flag, and the \
                     direction code unread{standard_note}"
                )));
            }
            Err(reason) => {
                feature.unstated = Some(Unstated::Members);
                losses.push(
                    SolidEdgeLossCode::FeatureThreadUnread
                        .note(format!("thread feature {id:#x}: {reason}")),
                );
            }
        }
    }
    if unread_selections > 0 {
        losses.push(SolidEdgeLossCode::FeatureSelectionUnread.note(format!(
            "{unread_selections} thread feature(s) name a face proxy that does not resolve completely"
        )));
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::psm::SpaceMap;
    use crate::test_support::{cluster_and_map, part_body, type_table, Object as TestObject};

    fn utf16_counted(text: &str) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend(u32::try_from(text.len()).unwrap().to_le_bytes());
        for ch in text.encode_utf16() {
            out.extend(ch.to_le_bytes());
        }
        out
    }

    fn one_slot(id: u32) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend(TAG_ONE.to_le_bytes());
        out.extend(MARK_REF.to_le_bytes());
        out.extend(id.to_le_bytes());
        out.extend([0_u8; 16]);
        out
    }

    fn list1_slot(id: u32) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend(TAG_LIST.to_le_bytes());
        out.extend(1_u32.to_le_bytes());
        out.extend(MARK_REF.to_le_bytes());
        out.extend(id.to_le_bytes());
        out.extend([0_u8; 16]);
        out
    }

    fn prop_object(
        depth_mode: u32,
        kind_code: u32,
        major: f64,
        d1: f64,
        d3: f64,
        designation: &str,
        standard: &str,
    ) -> Vec<u8> {
        let mut bytes = vec![0_u8; 120];
        bytes[8..12].copy_from_slice(&PROP_TYPE_THREAD.to_le_bytes());
        bytes[DEPTH_MODE_OFFSET..DEPTH_MODE_OFFSET + 4].copy_from_slice(&depth_mode.to_le_bytes());
        bytes.extend(u32::try_from(THREAD_MARKER.len()).unwrap().to_le_bytes());
        bytes.extend(THREAD_MARKER);
        bytes.extend(MARKER_SLOTS.to_le_bytes());
        for _ in 0..MARKER_SLOTS {
            bytes.extend(one_slot(0));
        }
        bytes.extend(kind_code.to_le_bytes());
        bytes.extend(major.to_le_bytes());
        bytes.extend(d1.to_le_bytes());
        bytes.extend(d3.to_le_bytes());
        bytes.extend(utf16_counted(designation));
        for word in [1_u32, 2, 1] {
            bytes.extend(word.to_le_bytes());
        }
        for val in [0.1_f64, 1.0, 0.0] {
            bytes.extend(val.to_le_bytes());
        }
        bytes.extend(1_u32.to_le_bytes());
        bytes.extend([0_u8; 28]);
        bytes.extend(utf16_counted("M"));
        for word in [0_u32, 3, 2, 0, 0, 0] {
            bytes.extend(word.to_le_bytes());
        }
        bytes.extend(utf16_counted(standard));
        bytes
    }

    fn double_object(value: f64) -> Vec<u8> {
        let mut out = vec![0_u8; 16];
        out[8..16].copy_from_slice(&value.to_le_bytes());
        out
    }

    fn cylinder_proxy() -> Vec<u8> {
        let mut bytes = vec![0_u8; 24];
        bytes.extend(1_u32.to_le_bytes());
        bytes.extend([0_u8; 5]);
        bytes.extend([0xbe, 0xda, 0xbe, 0x91, 0x16, 0x3a]);
        bytes.extend([0xce, 0x11, 0x9a, 0x5e, 0x08, 0x00, 0x36, 0x9b, 0x41, 0x02]);
        bytes.push(1);
        for v in [0.0_f64, 0.0, 0.0, 0.0, 0.0, 1.0, 0.003, 0.0, 0.0] {
            bytes.extend(v.to_le_bytes());
        }
        bytes
    }

    fn thread_part(
        prop_id: u32,
        face_id: u32,
        dir_id: u32,
        start_id: u32,
        depth_id: u32,
    ) -> Vec<u8> {
        let mut bytes = part_body(THREAD_FUNCTION);
        bytes.extend(11_u32.to_le_bytes());
        bytes.extend(one_slot(10));
        bytes.extend(one_slot(0));
        bytes.extend(one_slot(prop_id));
        bytes.extend(list1_slot(face_id));
        bytes.extend(list1_slot(dir_id));
        bytes.extend(list1_slot(start_id));
        bytes.extend(one_slot(depth_id));
        bytes
    }

    #[test]
    fn blind_thread_reads_diameters_standard_and_length() {
        let prop = prop_object(
            DEPTH_MODE_BLIND,
            THREAD_EXTERNAL,
            6.0,
            4.917,
            4.773,
            "M6",
            "ISO Test",
        );
        let parsed = parse_hole_prop_thread(&prop).unwrap();
        assert_eq!(parsed.thread.kind, ThreadKind::External);
        assert_eq!(parsed.thread.designation, "M6");
        assert_eq!(parsed.thread.standard.as_deref(), Some("ISO Test"));
        assert!((parsed.thread.major_mm - 6.0).abs() < 1e-9);
        assert!((parsed.thread.minor_mm - 4.773).abs() < 1e-9);
        assert!((parsed.thread.internal_minor_mm - 4.917).abs() < 1e-9);
        assert!((parsed.thread.external_minor_mm - 4.773).abs() < 1e-9);

        let classes = ["CLSID_JMPart", PROP_DATA_CLASS, PROXY_CLASS, DOUBLE_CLASS];
        let objects = [
            TestObject {
                id: 10,
                form: 0,
                flags: 0,
                body: thread_part(11, 12, 13, 0, 14),
            },
            TestObject {
                id: 11,
                form: 1,
                flags: 0,
                body: prop[8..].to_vec(),
            },
            TestObject {
                id: 12,
                form: 2,
                flags: 0,
                body: cylinder_proxy(),
            },
            TestObject {
                id: 13,
                form: 3,
                flags: 0,
                body: double_object(29.0)[8..].to_vec(),
            },
            TestObject {
                id: 14,
                form: 3,
                flags: 0,
                body: double_object(0.012)[8..].to_vec(),
            },
        ];
        let (cluster_bytes, map_bytes) = cluster_and_map(&objects);
        let map = SpaceMap::parse(&map_bytes).unwrap();
        let maps = [(0, map)];
        let cluster = Cluster::parse_many(&cluster_bytes, &maps).unwrap();
        let types = TypeTable::parse(&type_table(&classes, &[])).unwrap();
        let listed = [Listed {
            object: 10,
            kind: crate::features::Kind::Function(Some(THREAD_FUNCTION.to_owned())),
            suppressed: Some(false),
        }];
        let mut ir = CadIr::empty();
        ir.design
            .features
            .push(cadmpeg_ir::design::feature::Feature {
                id: feature_id(10),
                name: None,
                suppressed: Some(Dimension::Literal(false)),
                definition: cadmpeg_ir::design::feature::FeatureDefinition {
                    operation: FeatureOperation::unresolved(
                        cadmpeg_ir::design::feature::OperationFamily::Thread,
                    ),
                    assembly: None,
                    refine: None,
                    fuzzy_tolerance: None,
                },
                placement: None,
                component: None,
                driven_by: None,
                unstated: None,
                native_ref: None,
            });
        let mut losses = Vec::new();
        project(&cluster, &types, &listed, &mut ir, &mut losses);
        let FeatureOperation::Thread(thread) = &ir.design.features[0].definition.operation else {
            panic!(
                "expected Thread, got {:?}",
                ir.design.features[0].definition.operation
            );
        };
        assert_eq!(
            thread.spec.standard.as_ref().map(|s| s.standard.as_str()),
            Some("ISO Test")
        );
        assert_eq!(
            thread.spec.standard.as_ref().and_then(|s| s.size.as_ref()),
            Some(&Dimension::Literal(NonBlankString::new("M6").unwrap()))
        );
        assert_eq!(
            thread.spec.length,
            Some(ThreadLength::Blind(Dimension::Literal(
                PositiveLength::new(12.0).unwrap()
            )))
        );
        assert_eq!(
            thread.spec.minor_diameter,
            Some(Dimension::Literal(PositiveLength::new(4.773).unwrap()))
        );
        assert_eq!(
            thread.native_options.get(
                &CodecName::new(
                    &cadmpeg_ir::codec_id!("solidedge"),
                    "thread-internal-minor-diameter"
                )
                .unwrap()
            ),
            Some(&NativeOption::Real(Dimension::Literal(
                FiniteReal::new(4.917).unwrap()
            )))
        );
        assert_eq!(
            thread.native_options.get(
                &CodecName::new(
                    &cadmpeg_ir::codec_id!("solidedge"),
                    "thread-external-minor-diameter"
                )
                .unwrap()
            ),
            Some(&NativeOption::Real(Dimension::Literal(
                FiniteReal::new(4.773).unwrap()
            )))
        );
        assert!(losses
            .iter()
            .any(|loss| loss.code.local_code() == "feature.thread-assumed"));
    }

    #[test]
    fn internal_thread_selects_internal_minor_diameter() {
        let prop = prop_object(
            DEPTH_MODE_FULL,
            THREAD_INTERNAL,
            4.5,
            3.959,
            3.887,
            "M4.5 x 0.5",
            "ISO Metric",
        );
        let parsed = parse_hole_prop_thread(&prop).unwrap();
        assert_eq!(parsed.thread.kind, ThreadKind::Internal);
        assert!((parsed.thread.major_mm - 4.5).abs() < 1e-9);
        assert!((parsed.thread.minor_mm - 3.959).abs() < 1e-9);
        assert!((parsed.thread.external_minor_mm - 3.887).abs() < 1e-9);
    }

    #[test]
    fn unknown_thread_kind_word_is_rejected() {
        let prop = prop_object(DEPTH_MODE_FULL, 2, 8.0, 6.647, 6.466, "M8", "ISO Metric");
        assert!(parse_hole_prop_thread(&prop).is_none());
    }

    #[test]
    fn inch_standard_scales_inline_thread_diameters() {
        let prop = prop_object(
            DEPTH_MODE_BLIND,
            THREAD_INTERNAL,
            0.4375,
            0.3834,
            0.3762,
            "7/16-20 UNF",
            "ANSI Inch",
        );
        let parsed = parse_hole_prop_thread(&prop).unwrap();
        assert!((parsed.thread.major_mm - 11.1125).abs() < 1e-9);
        assert!((parsed.thread.minor_mm - 9.73836).abs() < 1e-9);
        assert!((parsed.thread.external_minor_mm - 9.55548).abs() < 1e-9);
    }

    #[test]
    fn inch_scaling_overflow_rejects_inline_thread() {
        let prop = prop_object(
            DEPTH_MODE_BLIND,
            THREAD_INTERNAL,
            f64::MAX / 2.0,
            1.0,
            0.9,
            "7/16-20 UNF",
            "ANSI Inch",
        );
        assert!(parse_hole_prop_thread(&prop).is_none());
    }

    #[test]
    fn full_thread_with_empty_standard_uses_designation_and_full_length() {
        let prop = prop_object(
            DEPTH_MODE_FULL,
            THREAD_EXTERNAL,
            8.0,
            6.647,
            6.466,
            "M8",
            "",
        );
        let classes = ["CLSID_JMPart", PROP_DATA_CLASS, PROXY_CLASS, DOUBLE_CLASS];
        let objects = [
            TestObject {
                id: 10,
                form: 0,
                flags: 0,
                body: thread_part(11, 12, 13, 0, 0),
            },
            TestObject {
                id: 11,
                form: 1,
                flags: 0,
                body: prop[8..].to_vec(),
            },
            TestObject {
                id: 12,
                form: 2,
                flags: 0,
                body: cylinder_proxy(),
            },
            TestObject {
                id: 13,
                form: 3,
                flags: 0,
                body: double_object(29.0)[8..].to_vec(),
            },
        ];
        let (cluster_bytes, map_bytes) = cluster_and_map(&objects);
        let map = SpaceMap::parse(&map_bytes).unwrap();
        let maps = [(0, map)];
        let cluster = Cluster::parse_many(&cluster_bytes, &maps).unwrap();
        let types = TypeTable::parse(&type_table(&classes, &[])).unwrap();
        let object = cluster.object(10).unwrap();
        let (_, end) = crate::features::function_span(&object).unwrap();
        let read = read_thread(&cluster, &types, &object, end).unwrap();
        assert_eq!(read.thread.spec.length, Some(ThreadLength::Full));
        assert_eq!(
            read.thread
                .spec
                .standard
                .as_ref()
                .map(|s| s.standard.as_str()),
            Some("M8")
        );
        assert!(read.unread_fields.is_empty());
        assert!(read.standard_absent);
    }

    #[test]
    fn absent_standard_and_unread_depth_report_notes() {
        let prop = prop_object(99, THREAD_EXTERNAL, 8.0, 6.647, 6.466, "M8", "");
        let classes = ["CLSID_JMPart", PROP_DATA_CLASS, PROXY_CLASS, DOUBLE_CLASS];
        let objects = [
            TestObject {
                id: 10,
                form: 0,
                flags: 0,
                body: thread_part(11, 12, 13, 0, 0),
            },
            TestObject {
                id: 11,
                form: 1,
                flags: 0,
                body: prop[8..].to_vec(),
            },
            TestObject {
                id: 12,
                form: 2,
                flags: 0,
                body: cylinder_proxy(),
            },
            TestObject {
                id: 13,
                form: 3,
                flags: 0,
                body: double_object(29.0)[8..].to_vec(),
            },
        ];
        let (cluster_bytes, map_bytes) = cluster_and_map(&objects);
        let map = SpaceMap::parse(&map_bytes).unwrap();
        let maps = [(0, map)];
        let cluster = Cluster::parse_many(&cluster_bytes, &maps).unwrap();
        let types = TypeTable::parse(&type_table(&classes, &[])).unwrap();
        let listed = [Listed {
            object: 10,
            kind: crate::features::Kind::Function(Some(THREAD_FUNCTION.to_owned())),
            suppressed: Some(false),
        }];
        let mut ir = CadIr::empty();
        ir.design
            .features
            .push(cadmpeg_ir::design::feature::Feature {
                id: feature_id(10),
                name: None,
                suppressed: Some(Dimension::Literal(false)),
                definition: cadmpeg_ir::design::feature::FeatureDefinition {
                    operation: FeatureOperation::unresolved(
                        cadmpeg_ir::design::feature::OperationFamily::Thread,
                    ),
                    assembly: None,
                    refine: None,
                    fuzzy_tolerance: None,
                },
                placement: None,
                component: None,
                driven_by: None,
                unstated: None,
                native_ref: None,
            });
        let mut losses = Vec::new();
        project(&cluster, &types, &listed, &mut ir, &mut losses);
        assert_eq!(ir.design.features[0].unstated, Some(Unstated::Members));
        let unread_note = losses
            .iter()
            .find(|loss| loss.code.local_code() == "feature.thread-unread")
            .unwrap();
        assert!(unread_note.message.contains("depth"));
        let assumed_note = losses
            .iter()
            .find(|loss| loss.code.local_code() == "feature.thread-assumed")
            .unwrap();
        assert!(assumed_note.message.contains("no thread standard name"));
        assert!(assumed_note.message.contains("metric scale is assumed"));
    }

    #[test]
    fn unparseable_standard_tail_rejects_inline_thread() {
        let mut prop = prop_object(
            DEPTH_MODE_BLIND,
            THREAD_INTERNAL,
            0.4375,
            0.3834,
            0.3762,
            "7/16-20 UNF",
            "ANSI Inch",
        );
        prop.truncate(prop.len() - 4);
        assert!(parse_hole_prop_thread(&prop).is_none());
    }

    #[test]
    fn unreadable_direction_and_start_slots_retain_id_and_report_unread() {
        let prop = prop_object(
            DEPTH_MODE_FULL,
            THREAD_EXTERNAL,
            8.0,
            6.647,
            6.466,
            "M8",
            "ISO Test",
        );
        let classes = ["CLSID_JMPart", PROP_DATA_CLASS, PROXY_CLASS, DOUBLE_CLASS];
        let objects = [
            TestObject {
                id: 10,
                form: 0,
                flags: 0,
                body: thread_part(11, 12, 99, 88, 0),
            },
            TestObject {
                id: 11,
                form: 1,
                flags: 0,
                body: prop[8..].to_vec(),
            },
            TestObject {
                id: 12,
                form: 2,
                flags: 0,
                body: cylinder_proxy(),
            },
        ];
        let (cluster_bytes, map_bytes) = cluster_and_map(&objects);
        let map = SpaceMap::parse(&map_bytes).unwrap();
        let maps = [(0, map)];
        let cluster = Cluster::parse_many(&cluster_bytes, &maps).unwrap();
        let types = TypeTable::parse(&type_table(&classes, &[])).unwrap();
        let listed = [Listed {
            object: 10,
            kind: crate::features::Kind::Function(Some(THREAD_FUNCTION.to_owned())),
            suppressed: Some(false),
        }];
        let mut ir = CadIr::empty();
        ir.design
            .features
            .push(cadmpeg_ir::design::feature::Feature {
                id: feature_id(10),
                name: None,
                suppressed: Some(Dimension::Literal(false)),
                definition: cadmpeg_ir::design::feature::FeatureDefinition {
                    operation: FeatureOperation::unresolved(
                        cadmpeg_ir::design::feature::OperationFamily::Thread,
                    ),
                    assembly: None,
                    refine: None,
                    fuzzy_tolerance: None,
                },
                placement: None,
                component: None,
                driven_by: None,
                unstated: None,
                native_ref: None,
            });
        let mut losses = Vec::new();
        project(&cluster, &types, &listed, &mut ir, &mut losses);
        let FeatureOperation::Thread(thread) = &ir.design.features[0].definition.operation else {
            panic!("expected Thread");
        };
        assert_eq!(
            thread.native_options.get(
                &CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), "thread-start-object")
                    .unwrap()
            ),
            Some(&NativeOption::Integer(Dimension::Literal(88)))
        );
        assert_eq!(ir.design.features[0].unstated, Some(Unstated::Members));
        let note = losses
            .iter()
            .find(|loss| loss.code.local_code() == "feature.thread-unread")
            .unwrap();
        assert!(note.message.contains("0xa"));
        assert!(note.message.contains("direction slot target"));
        assert!(note.message.contains("start slot target"));
    }

    #[test]
    fn invalid_marker_count_rejects_hole_prop_thread() {
        let mut prop = prop_object(
            DEPTH_MODE_FULL,
            THREAD_EXTERNAL,
            8.0,
            6.647,
            6.466,
            "M8",
            "ISO Test",
        );
        let end = counted_name_end(&prop, THREAD_MARKER).unwrap();
        prop[end..end + 4].copy_from_slice(&4_u32.to_le_bytes());
        assert!(parse_hole_prop_thread(&prop).is_none());
    }
}
