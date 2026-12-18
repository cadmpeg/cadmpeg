//! Draft-operation plane and face operands.

use super::axes::without_rounding;
use super::is_class_token;
use super::scalars::FeatureObjectNames;
use super::selections::{
    compact_mixed_component_path, component_vector_path_at, is_component_vector_selector,
    COMPACT_EDGE_VECTOR_MARKER,
};
use crate::classification::{classify, FeatureClass};
use crate::records::{FeatureInputComponentPathEntry, FeatureInputLane};
use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::units::UnitVector3;
use std::collections::HashMap;

use crate::layout::draft_addressed_face_reference as face_ref;
use crate::layout::draft_addressed_normal_frame as addressed_frame;
use crate::layout::draft_aligned_direction_frame as aligned_dir;
use crate::layout::draft_compact_selection_prefix as compact_sel;
use crate::layout::draft_extended_direction_frame as extended_dir;
use crate::layout::draft_plane_reference_prefix as draft_plane;

const EPS_DRAFTS_SAME_DRAFT_OPERANDS_E12: f64 = 1.0e-12;

const DIRECTION_FRAME_PREFIX_LEN: usize = 24;
const HANDLE_WORD: usize = 4;
// resource-cap: MAX_PATH_CELLS = 1
const MAX_PATH_CELLS: usize = 65;

#[derive(Clone, Debug)]
pub(crate) struct DraftOperands {
    /// The neutral plane or the parting element, when that record parses.
    /// A pull-normal alignment stores the direction and leaves this absent.
    pub(crate) anchor: Option<DraftAnchor>,
    pub(crate) faces: Vec<Vec<FeatureInputComponentPathEntry>>,
    pub(crate) pull_direction: UnitVector3,
    /// Whether the roles come from the addressed wrapper order alone, which
    /// does not distinguish a neutral-plane Draft from a step or
    /// parting-line Draft (EV-145).
    pub(crate) roles_assumed: bool,
}

#[derive(Clone, Debug)]
pub(crate) enum DraftAnchor {
    NeutralPlane(Vec<FeatureInputComponentPathEntry>),
    PartingTool(Vec<Vec<FeatureInputComponentPathEntry>>),
}

fn same_draft_operands(left: &DraftOperands, right: &DraftOperands) -> bool {
    let left_direction = left.pull_direction.as_raw();
    let right_direction = right.pull_direction.as_raw();
    left.roles_assumed == right.roles_assumed
        && match (&left.anchor, &right.anchor) {
            (Some(left), Some(right)) => same_draft_anchor(left, right),
            (None, None) => true,
            _ => false,
        }
        && left.faces.len() == right.faces.len()
        && left
            .faces
            .iter()
            .zip(&right.faces)
            .all(|(left, right)| same_component_path_semantics(left, right))
        && (left_direction.x - right_direction.x).abs() <= EPS_DRAFTS_SAME_DRAFT_OPERANDS_E12
        && (left_direction.y - right_direction.y).abs() <= EPS_DRAFTS_SAME_DRAFT_OPERANDS_E12
        && (left_direction.z - right_direction.z).abs() <= EPS_DRAFTS_SAME_DRAFT_OPERANDS_E12
}

fn draft_operands(
    feature: &crate::records::Feature,
    lane: &FeatureInputLane,
    object_start: usize,
    object_end: usize,
) -> Result<Option<DraftOperands>, CodecError> {
    if classify(feature) != Some(FeatureClass::Draft) || object_start >= object_end {
        return Ok(None);
    }
    match declared_draft_operands(lane, object_start, object_end) {
        DeclaredDraftOperands::Absent => {}
        DeclaredDraftOperands::Unresolved => return Ok(None),
        DeclaredDraftOperands::Resolved(operands) => return Ok(Some(operands)),
    }
    if let Some(operands) = addressed_neutral_operands(lane, object_start, object_end) {
        return Ok(Some(operands));
    }
    if let Some(operands) = compact_parting_line_draft_operands(lane, object_start, object_end)? {
        return Ok(Some(operands));
    }
    Ok(sentinel_pull_operands(
        &lane.native_payload,
        object_start,
        object_end,
    ))
}

/// The pull of one sentinel alignment, when the interval holds exactly one.
fn sentinel_pull_operands(payload: &[u8], start: usize, end: usize) -> Option<DraftOperands> {
    Some(DraftOperands {
        anchor: None,
        faces: Vec::new(),
        pull_direction: sentinel_pull_direction(payload, start, end)?,
        roles_assumed: false,
    })
}

/// The signed unit normal 56 bytes after sentinel bounds at +16 or +28.
///
/// More than one parsed alignment in the interval reads none.
fn sentinel_pull_direction(payload: &[u8], start: usize, end: usize) -> Option<UnitVector3> {
    use crate::layout::draft_pull_normal_at_16 as at_16;
    use crate::layout::draft_pull_normal_at_28 as at_28;
    const HANDLES: [u8; 8] = [0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff];
    let alignments = [
        (at_16::LEN, at_16::BOUNDS, at_16::PULL_DIRECTION),
        (at_28::LEN, at_28::BOUNDS, at_28::PULL_DIRECTION),
    ];
    let last = end
        .checked_sub(HANDLES.len())
        .filter(|last| *last >= start)?;
    let mut direction = None;
    for offset in start..=last {
        if payload.get(offset..offset.checked_add(HANDLES.len())?) != Some(HANDLES.as_slice()) {
            continue;
        }
        for (len, bounds, pull) in alignments {
            let Some(normal) = sentinel_normal_at(payload, offset, len, bounds, pull, end) else {
                continue;
            };
            if direction.replace(normal).is_some() {
                return None;
            }
        }
    }
    direction
}

fn sentinel_normal_at(
    payload: &[u8],
    handle: usize,
    len: usize,
    bounds: usize,
    pull: usize,
    end: usize,
) -> Option<UnitVector3> {
    use crate::layout::draft_pull_normal_at_16 as at_16;
    use crate::layout::draft_pull_normal_at_28 as at_28;
    let frame_end = handle.checked_add(len)?;
    if frame_end > end || declared_neutral_frame_shifted_by_one_handle_word(payload, handle, end) {
        return None;
    }
    let frame = payload.get(handle..frame_end)?;
    let (zero_at, zero_value) = if bounds == at_28::BOUNDS {
        (at_28::ZERO_AT_8, at_28::ZERO_AT_8_VALUE)
    } else {
        (at_16::ZERO_AT_8, at_16::ZERO_AT_8_VALUE)
    };
    if View::u32_le_at(frame, zero_at)? != zero_value {
        return None;
    }
    if bounds == at_28::BOUNDS
        && (View::u32_le_at(frame, at_28::EXTRA_ZERO)? != at_28::EXTRA_ZERO_VALUE
            || frame.get(at_28::PAD..at_28::PAD + at_28::PAD_VALUE.len())
                != Some(at_28::PAD_VALUE.as_slice()))
    {
        return None;
    }
    for (index, expected) in [-1.0, 1.0, 1.0, -1.0].into_iter().enumerate() {
        if View::f64_le_at(frame, bounds + index * 8)? != expected {
            return None;
        }
    }
    let vector = Vector3::new(
        View::f64_le_at(frame, pull)?,
        View::f64_le_at(frame, pull + 8)?,
        View::f64_le_at(frame, pull + 16)?,
    );
    UnitVector3::new(vector).map(without_rounding)
}

/// The window is one handle word before a declared neutral frame.
fn declared_neutral_frame_shifted_by_one_handle_word(
    payload: &[u8],
    window: usize,
    end: usize,
) -> bool {
    use crate::layout::draft_declared_neutral_frame as neutral;
    const HANDLES: [u8; 8] = [0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff];
    let Some(declared) = window.checked_add(HANDLE_WORD) else {
        return false;
    };
    let Some(bounds_end) = declared.checked_add(neutral::BOUNDS + 32) else {
        return false;
    };
    if bounds_end > end {
        return false;
    }
    let Some(frame) = payload.get(declared..bounds_end) else {
        return false;
    };
    frame.get(..HANDLES.len()) == Some(HANDLES.as_slice())
        && [-1.0, 1.0, 1.0, -1.0]
            .into_iter()
            .enumerate()
            .all(|(index, expected)| {
                View::f64_le_at(frame, neutral::BOUNDS + index * 8) == Some(expected)
            })
}

fn addressed_neutral_operands(
    lane: &FeatureInputLane,
    start: usize,
    end: usize,
) -> Option<DraftOperands> {
    use crate::layout::draft_declared_neutral_frame as neutral;
    const HANDLES: [u8; 8] = [0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff];
    if !lane
        .classes
        .iter()
        .any(|class| class.name == "moCompFace_c")
    {
        return None;
    }
    let payload = lane.native_payload.get(..end)?;
    let mut records = Vec::new();
    for offset in start..end.checked_sub(face_ref::LEN)? {
        let header = payload.get(offset..offset + face_ref::LEN)?;
        if header[face_ref::ZERO..face_ref::ADDRESS] != [0; 20]
            || View::u32_le_at(header, face_ref::ADDRESS)? == 0
            || header[face_ref::ZERO_TAIL] != 0
        {
            continue;
        }
        let mut prefix = [0; draft_plane::LEN];
        prefix[..face_ref::ZERO].copy_from_slice(&header[..face_ref::ZERO]);
        prefix[draft_plane::INSTANCE_TOKEN..].copy_from_slice(&header[face_ref::INSTANCE_TOKEN..]);
        let Some(_) = draft_plane_reference_marker(&prefix, 0, prefix.len()) else {
            continue;
        };
        // A wrapper whose path does not parse would shift the roles of the
        // wrappers after it, so the read stops.
        let path = component_vector_path_at(payload, offset + face_ref::COMPONENT_MARKER)?;
        let expected_role = if records.is_empty() { 2 } else { 3 };
        if prefix[draft_plane::PATH_KIND + 1] != expected_role {
            return None;
        }
        records.push((offset, path));
    }
    let (neutral_start, neutral) = records.first()?;
    let (face_start, _) = records.get(1)?;
    let mut direction = None;
    for offset in neutral_start + face_ref::LEN..*face_start {
        let Some(frame) = payload
            .get(offset..offset + addressed_frame::LEN)
            .filter(|_| offset + addressed_frame::LEN <= *face_start)
        else {
            continue;
        };
        if frame[..neutral::ZERO_AT_8] != HANDLES
            || frame[neutral::ZERO_AT_8..neutral::ADDRESS] != [0; 4]
            || View::u32_le_at(frame, neutral::ADDRESS)? == 0
            || frame[neutral::PREFIX_ZERO..addressed_frame::SENTINEL] != [0; 12]
            || frame[addressed_frame::SENTINEL..addressed_frame::BOUNDS] != [0xff; 4]
            || frame[addressed_frame::ZERO_TAIL..addressed_frame::LEN] != [0; 16]
            || !(addressed_frame::BOUNDS..addressed_frame::ORIGIN)
                .step_by(8)
                .zip([-1.0, 1.0, 1.0, -1.0])
                .all(|(at, value)| View::f64_le_at(frame, at) == Some(value))
            || !(addressed_frame::ORIGIN..addressed_frame::NORMAL)
                .step_by(8)
                .all(|at| View::f64_le_at(frame, at).is_some_and(f64::is_finite))
        {
            continue;
        }
        let normal = UnitVector3::new(Vector3::new(
            View::f64_le_at(frame, addressed_frame::NORMAL)?,
            View::f64_le_at(frame, addressed_frame::NORMAL + 8)?,
            View::f64_le_at(frame, addressed_frame::NORMAL + 16)?,
        ))?;
        if direction.replace(normal).is_some() {
            return None;
        }
    }
    let mut faces = Vec::new();
    for (_, path) in &records[1..] {
        if !faces
            .iter()
            .any(|existing: &Vec<_>| same_component_path_semantics(existing, path))
        {
            faces.push(path.clone());
        }
    }
    Some(DraftOperands {
        anchor: Some(DraftAnchor::NeutralPlane(neutral.clone())),
        faces,
        pull_direction: direction?,
        roles_assumed: true,
    })
}

enum DeclaredDraftOperands {
    Absent,
    Unresolved,
    Resolved(DraftOperands),
}

fn declared_draft_operands(
    lane: &FeatureInputLane,
    object_start: usize,
    object_end: usize,
) -> DeclaredDraftOperands {
    let Some(token) = unique_declared_plane_reference_token(lane) else {
        return DeclaredDraftOperands::Absent;
    };
    let Some(end) = super::DeclaredEnd::of(object_end, lane.native_payload.len()) else {
        return DeclaredDraftOperands::Absent;
    };
    let end = end.get();
    let Some(final_record_start) = end.checked_sub(draft_plane::LEN) else {
        return DeclaredDraftOperands::Absent;
    };
    let mut records = Vec::new();
    for offset in object_start..=final_record_start {
        if lane.native_payload.get(offset..offset + 2) != Some(token.as_slice()) {
            continue;
        }
        if let Some(record) = draft_plane_reference_at(&lane.native_payload, offset, end) {
            records.push(record);
        }
    }
    if records.is_empty() {
        return DeclaredDraftOperands::Absent;
    }
    let operands = (|| {
        let mut records = records.into_iter();
        let (_, neutral_plane, neutral_end) = records.next()?;
        let pull_direction = unique_declared_draft_direction(
            &lane.native_payload,
            neutral_end,
            records.as_slice().first().map_or(end, |record| record.0),
        )?;
        let mut faces = Vec::<Vec<FeatureInputComponentPathEntry>>::new();
        for path in records.map(|(_, path, _)| path) {
            if !faces
                .iter()
                .any(|existing| same_component_path_semantics(existing, &path))
            {
                faces.push(path);
            }
        }
        (!faces.is_empty()).then_some(DraftOperands {
            anchor: Some(DraftAnchor::NeutralPlane(neutral_plane)),
            roles_assumed: false,
            faces,
            pull_direction,
        })
    })();
    operands.map_or(
        DeclaredDraftOperands::Unresolved,
        DeclaredDraftOperands::Resolved,
    )
}

fn compact_parting_line_draft_operands(
    lane: &FeatureInputLane,
    object_start: usize,
    object_end: usize,
) -> Result<Option<DraftOperands>, CodecError> {
    let Some(end) = super::DeclaredEnd::of(object_end, lane.native_payload.len()) else {
        return Ok(None);
    };
    let end = end.get();
    let Some(final_marker) = end.checked_sub(COMPACT_EDGE_VECTOR_MARKER.len()) else {
        return Ok(None);
    };
    let Some(first_marker) = object_start.checked_add(12) else {
        return Ok(None);
    };
    let mut records = Vec::new();
    for marker in first_marker..=final_marker {
        if lane
            .native_payload
            .get(marker..marker + COMPACT_EDGE_VECTOR_MARKER.len())
            != Some(COMPACT_EDGE_VECTOR_MARKER.as_slice())
        {
            continue;
        }
        if let Some(CompactDraftSelection(role, paths, selection_end)) =
            compact_draft_selection_at(&lane.native_payload, marker)?
        {
            records.push((marker, role, paths, selection_end));
        }
    }
    let mut parting_records = records
        .iter()
        .enumerate()
        .filter(|(_, (_, role, _, _))| *role == CompactDraftSelectionRole::PartingTool);
    let Some((parting_index, parting_record)) = parting_records.next() else {
        return Ok(None);
    };
    if parting_records.next().is_some() {
        return Ok(None);
    }
    let Some(first_face) = records.iter().find(|(marker, role, _, _)| {
        *role == CompactDraftSelectionRole::DraftedFace && *marker > parting_record.0
    }) else {
        return Ok(None);
    };
    let Some(pull_direction) =
        unique_draft_direction(&lane.native_payload, parting_record.3, first_face.0)
    else {
        return Ok(None);
    };
    let parting_start = parting_record.0;
    let mut parting_paths = None;
    let mut faces = Vec::<Vec<FeatureInputComponentPathEntry>>::new();
    for (index, (marker, role, paths, _)) in records.into_iter().enumerate() {
        if index == parting_index {
            parting_paths = Some(paths);
            continue;
        }
        if role != CompactDraftSelectionRole::DraftedFace || marker <= parting_start {
            continue;
        }
        for path in paths {
            if !faces
                .iter()
                .any(|existing| same_component_path_semantics(existing, &path))
            {
                faces.push(path);
            }
        }
    }
    let Some(parting_paths) = parting_paths else {
        return Ok(None);
    };
    Ok((!faces.is_empty()).then_some(DraftOperands {
        anchor: Some(DraftAnchor::PartingTool(parting_paths)),
        roles_assumed: false,
        faces,
        pull_direction,
    }))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CompactDraftSelectionRole {
    PartingTool,
    DraftedFace,
}

#[derive(Debug)]
struct CompactDraftSelection(
    CompactDraftSelectionRole,
    Vec<Vec<FeatureInputComponentPathEntry>>,
    usize,
);

fn compact_draft_selection_at(
    payload: &[u8],
    marker: usize,
) -> Result<Option<CompactDraftSelection>, CodecError> {
    let Some(header) = marker.checked_sub(compact_sel::COMPONENT_MARKER) else {
        return Ok(None);
    };
    let Some(cell_count) = View::u32_le_at(payload, header + compact_sel::CELL_FIELD) else {
        return Ok(None);
    };
    let Some(_cell_count) = usize::try_from(cell_count)
        .ok()
        .filter(|count| (1..=MAX_PATH_CELLS).contains(count))
    else {
        return Ok(None);
    };
    let Some(role_bytes) =
        payload.get(header + compact_sel::SELECTION_ROLE..header + compact_sel::SELECTOR)
    else {
        return Ok(None);
    };
    let role = match role_bytes {
        [_, 2, 0, 0] => CompactDraftSelectionRole::PartingTool,
        [_, 3, 0, 0] => CompactDraftSelectionRole::DraftedFace,
        _ => return Ok(None),
    };
    if payload.get(marker..marker + COMPACT_EDGE_VECTOR_MARKER.len())
        != Some(COMPACT_EDGE_VECTOR_MARKER.as_slice())
        || payload.get(marker + COMPACT_EDGE_VECTOR_MARKER.len()..header + compact_sel::LEN)
            != Some(&[0, 0])
    {
        return Ok(None);
    }
    let mut cursor = header + compact_sel::LEN;
    let mut paths = Vec::new();
    loop {
        let mut candidate = None;
        for length in 1..=MAX_PATH_CELLS {
            let Some((path, path_end)) =
                compact_mixed_component_path(payload, cursor, length, false)
            else {
                continue;
            };
            if payload.get(path_end..path_end + 8) != Some(&[0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0]) {
                continue;
            }
            if candidate
                .as_ref()
                .is_none_or(|(_, previous_end)| path_end < *previous_end)
            {
                candidate = Some((path, path_end));
            }
        }
        let Some((path, path_end)) = candidate else {
            return Ok((!paths.is_empty()).then_some(CompactDraftSelection(role, paths, cursor)));
        };
        paths.push(path);
        cursor = path_end + 8;
    }
}

fn same_draft_anchor(left: &DraftAnchor, right: &DraftAnchor) -> bool {
    match (left, right) {
        (DraftAnchor::NeutralPlane(left), DraftAnchor::NeutralPlane(right)) => {
            same_component_path_semantics(left, right)
        }
        (DraftAnchor::PartingTool(left), DraftAnchor::PartingTool(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .zip(right)
                    .all(|(left, right)| same_component_path_semantics(left, right))
        }
        _ => false,
    }
}

fn same_component_path_semantics(
    left: &[FeatureInputComponentPathEntry],
    right: &[FeatureInputComponentPathEntry],
) -> bool {
    left.len() == right.len()
        && left.iter().zip(right).all(|(left, right)| {
            left.type_signature[4..8] == right.type_signature[4..8]
                && left.local_id == right.local_id
        })
}

fn unique_declared_plane_reference_token(lane: &FeatureInputLane) -> Option<[u8; 2]> {
    let mut tokens = lane.classes.iter().filter_map(|class| {
        if class.name != "moPlaneRef_w" {
            return None;
        }
        let body = usize::try_from(class.offset)
            .ok()?
            .checked_add(6 + class.name.len())?;
        let value = View::u16_le_at(&lane.native_payload, body)?;
        is_class_token(value).then_some(value.to_le_bytes())
    });
    let first = tokens.next()?;
    tokens.all(|token| token == first).then_some(first)
}

fn draft_plane_reference_marker(payload: &[u8], offset: usize, object_end: usize) -> Option<usize> {
    let header = (|| {
        let header = payload.get(offset..offset.checked_add(draft_plane::COMPONENT_MARKER)?)?;
        if offset + draft_plane::LEN > object_end
            || !View::u16_le_at(header, draft_plane::CHILD_TOKEN).is_some_and(is_class_token)
            || header[draft_plane::FORM..draft_plane::WRAPPER_FLAGS] != 2u32.to_le_bytes()
            || !matches!(
                &header[draft_plane::WRAPPER_FLAGS..draft_plane::IDENTITY],
                [0 | 0x40, 0, 0]
            )
            || header[draft_plane::IDENTITY..draft_plane::IDENTITY_COPY] == [0; 4]
            || header[draft_plane::IDENTITY..draft_plane::IDENTITY_COPY]
                != header[draft_plane::IDENTITY_COPY..draft_plane::IDENTITY_COPY + 4]
            || header[19..47] != [0; 28]
            || header[draft_plane::SENTINEL..draft_plane::SENTINEL + 16] != [0xff; 16]
            || header[63..72] != [0; 9]
            || !View::u16_le_at(header, draft_plane::INSTANCE_TOKEN).is_some_and(is_class_token)
            || header[draft_plane::ZERO_AT_78..draft_plane::CELL_COUNT] != [0; 4]
            || !is_component_vector_selector(&header[draft_plane::PATH_KIND..draft_plane::SELECTOR])
        {
            return None;
        }
        usize::try_from(View::u32_le_at(header, draft_plane::CELL_COUNT)?)
            .ok()
            .filter(|count| (2..=MAX_PATH_CELLS).contains(count))?;
        let marker = offset + draft_plane::COMPONENT_MARKER;
        if payload.get(marker..marker + COMPACT_EDGE_VECTOR_MARKER.len())?
            != COMPACT_EDGE_VECTOR_MARKER
            || payload.get(marker + COMPACT_EDGE_VECTOR_MARKER.len()..offset + draft_plane::LEN)?
                != [0, 0]
        {
            return None;
        }
        Some(marker)
    })();
    header
}

fn draft_plane_reference_at(
    payload: &[u8],
    offset: usize,
    object_end: usize,
) -> Option<(usize, Vec<FeatureInputComponentPathEntry>, usize)> {
    let marker = draft_plane_reference_marker(payload, offset, object_end)?;
    let components = component_vector_path_at(payload, marker)?;
    let path_start = offset.checked_add(draft_plane::LEN)?;
    (path_start <= object_end).then_some((offset, components, path_start))
}

fn unique_declared_draft_direction(
    payload: &[u8],
    start: usize,
    end: usize,
) -> Option<UnitVector3> {
    use crate::layout::draft_declared_neutral_frame as neutral;
    const HANDLES: [u8; 8] = [0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff];
    let last = end
        .checked_sub(HANDLES.len())
        .filter(|last| *last >= start)?;
    let mut direction = None;
    for offset in start..=last {
        if payload.get(offset..offset.checked_add(HANDLES.len())?) != Some(HANDLES.as_slice()) {
            continue;
        }
        if direction.is_some() || offset.checked_add(neutral::LEN)? > end {
            return None;
        }
        let frame = payload.get(offset..offset.checked_add(neutral::LEN)?)?;
        if frame[neutral::ZERO_AT_8..neutral::ADDRESS] != [0; 4]
            || View::u32_le_at(frame, neutral::ADDRESS)? == 0
            || frame[neutral::PREFIX_ZERO..neutral::BOUNDS] != [0; 8]
        {
            return None;
        }
        for (relative, expected) in (neutral::BOUNDS..neutral::ORIGIN)
            .step_by(8)
            .zip([-1.0, 1.0, 1.0, -1.0])
        {
            if View::f64_le_at(frame, relative)? != expected {
                return None;
            }
        }
        if !(neutral::ORIGIN..neutral::PULL_DIRECTION)
            .step_by(8)
            .all(|relative| View::f64_le_at(frame, relative).is_some_and(f64::is_finite))
            || frame[neutral::ZERO_TAIL..neutral::LEN] != [0; 16]
        {
            return None;
        }
        let vector = Vector3::new(
            View::f64_le_at(frame, neutral::PULL_DIRECTION)?,
            View::f64_le_at(frame, neutral::PULL_DIRECTION + 8)?,
            View::f64_le_at(frame, neutral::PULL_DIRECTION + 16)?,
        );
        direction = Some(without_rounding(UnitVector3::new(vector)?));
    }
    direction
}

fn unique_draft_direction(payload: &[u8], start: usize, end: usize) -> Option<UnitVector3> {
    const HANDLES: [u8; 8] = [0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff];
    let final_frame_start = end
        .checked_sub(aligned_dir::LEN)
        .filter(|end| *end >= start)?;
    let mut candidates = (start..=final_frame_start)
        .filter(|offset| payload.get(*offset..*offset + HANDLES.len()) == Some(HANDLES.as_slice()))
        .filter_map(|offset| {
            let frame = payload.get(offset..end)?;
            if frame[aligned_dir::ZERO_AT_8..aligned_dir::ADDRESS] != [0; 4]
                || frame[aligned_dir::ADDRESS..aligned_dir::ADDRESS + 4] == [0; 4]
                || frame[16..DIRECTION_FRAME_PREFIX_LEN] != [0; 8]
            {
                return None;
            }
            let scalar = |relative: usize| {
                let value = View::f64_le_at(frame, relative)?;
                value.is_finite().then_some(value)
            };
            if !(DIRECTION_FRAME_PREFIX_LEN..aligned_dir::LEN)
                .step_by(8)
                .all(|relative| scalar(relative).is_some())
            {
                return None;
            }
            let direction_at = |relative: usize| {
                let direction = Vector3::new(
                    View::f64_le_at(frame, relative)?,
                    View::f64_le_at(frame, relative + 8)?,
                    View::f64_le_at(frame, relative + 16)?,
                );
                UnitVector3::new(direction).map(without_rounding)
            };
            direction_at(aligned_dir::PULL_DIRECTION).or_else(|| {
                (frame.len() >= extended_dir::LEN
                    && frame[aligned_dir::LEN..extended_dir::PULL_DIRECTION] == [0; 9])
                    .then(|| direction_at(extended_dir::PULL_DIRECTION))
                    .flatten()
            })
        });
    let direction = candidates.next()?;
    if candidates.any(|candidate| candidate != direction) {
        return None;
    }
    Some(direction)
}

/// The operands of each draft, by its history record, where every lane that
/// holds them agrees.
pub(crate) fn draft_operands_of(
    histories: &[crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
) -> Result<HashMap<String, DraftOperands>, CodecError> {
    let mut candidates = HashMap::<String, Vec<DraftOperands>>::new();
    for lane in lanes {
        for (feature, operands) in draft_operand_candidates(histories, lane)? {
            candidates.entry(feature).or_default().push(operands);
        }
    }
    Ok(candidates
        .into_iter()
        .filter_map(|(feature, operands)| {
            let (first, rest) = operands.split_first()?;
            rest.iter()
                .all(|other| same_draft_operands(first, other))
                .then(|| (feature, first.clone()))
        })
        .collect())
}

fn draft_operand_candidates(
    histories: &[crate::records::FeatureHistory],
    lane: &FeatureInputLane,
) -> Result<Vec<(String, DraftOperands)>, CodecError> {
    let names = FeatureObjectNames::new(&lane.names);
    let mut objects = Vec::new();
    for feature in histories.iter().flat_map(|history| &history.features) {
        if let Some(name) = names.of(feature) {
            objects.push((name.offset, feature));
        }
    }
    objects.sort_unstable_by_key(|(left, _)| *left);
    let mut candidates = Vec::new();
    for (index, (start, feature)) in objects.iter().enumerate() {
        let Ok(start) = usize::try_from(*start) else {
            continue;
        };
        let end = objects
            .get(index + 1)
            .and_then(|(offset, _)| usize::try_from(*offset).ok())
            .unwrap_or(lane.native_payload.len());
        if let Some(operands) = draft_operands(feature, lane, start, end)? {
            let mut id = String::new();
            id.push_str(&feature.id);
            candidates.push((id, operands));
        }
    }
    Ok(candidates)
}

#[cfg(test)]
mod tests {
    mod declared_neutral;

    use super::super::selections::COMPACT_EDGE_VECTOR_MARKER;
    use super::{
        compact_draft_selection_at, draft_operands, draft_plane_reference_at,
        unique_draft_direction as typed_unique_draft_direction, DraftAnchor,
    };
    use crate::layout::draft_extended_direction_frame as extended_dir;
    use crate::layout::draft_plane_reference_prefix as draft_plane;
    use crate::records::FeatureInputLane;
    use crate::records::FeatureSource;
    use crate::records::ObjectId;
    use crate::records::{Feature, FeatureHistory, FeatureInputClass, FeatureInputName};
    use cadmpeg_core::decode::u64_from_index;
    use cadmpeg_ir::math::Vector3;
    use std::collections::BTreeMap;

    fn unique_draft_direction(payload: &[u8], start: usize, end: usize) -> Option<Vector3> {
        typed_unique_draft_direction(payload, start, end).map(|direction| *direction.as_raw())
    }

    fn component(instance: u16, source: u32, identity: u32, local_id: u32) -> Vec<u8> {
        let mut bytes = instance.to_le_bytes().to_vec();
        bytes.extend([0, 0]);
        bytes.extend([0x2a, 0x80, 0x35, 0]);
        bytes.extend(source.to_le_bytes());
        bytes.extend(identity.to_le_bytes());
        bytes.extend(local_id.to_le_bytes());
        bytes
    }

    fn plane_reference(token: u16, flags: [u8; 2], source: u32, local_id: u32) -> Vec<u8> {
        let mut bytes = token.to_le_bytes().to_vec();
        bytes.extend(0x802fu16.to_le_bytes());
        bytes.extend(2u32.to_le_bytes());
        bytes.extend(flags);
        bytes.push(0);
        bytes.extend(source.to_le_bytes());
        bytes.extend(source.to_le_bytes());
        bytes.extend([0; 28]);
        bytes.extend([0xff; 16]);
        bytes.extend([0; 9]);
        bytes.extend(0x8099u16.to_le_bytes());
        bytes.extend(1u32.to_le_bytes());
        bytes.extend(0u32.to_le_bytes());
        bytes.extend(2u32.to_le_bytes());
        bytes.extend([0, 2, 0, 0]);
        bytes.extend(17u32.to_le_bytes());
        bytes.extend(COMPACT_EDGE_VECTOR_MARKER);
        bytes.extend([0, 0]);
        bytes.extend(component(0x8194, source, 91, local_id));
        bytes
    }

    fn draft_feature() -> Feature {
        Feature {
            id: "draft".into(),
            parent: "history".into(),
            xml_tag: "Draft".into(),
            tree_parent: None,
            source_id: FeatureSource::from_value(7),
            ordinal: 0,
            name: "Draft1".into(),
            kind: "Draft".into(),
            input_class: Some("moDraft_c".into()),
            suppressed: false,
            parameters: BTreeMap::new(),
            dimension_properties: BTreeMap::new(),
            properties: BTreeMap::new(),
            text: None,
            content: Vec::new(),
        }
    }

    fn compact_selection(role: u8, paths: &[&[(u16, u32, u32, u32)]]) -> Vec<u8> {
        let mut bytes = 6u32.to_le_bytes().to_vec();
        bytes.extend([0, role, 0, 0]);
        bytes.extend(17u32.to_le_bytes());
        bytes.extend(COMPACT_EDGE_VECTOR_MARKER);
        bytes.extend([0, 0]);
        for path in paths {
            for (instance, source, identity, local_id) in *path {
                bytes.extend(component(*instance, *source, *identity, *local_id));
            }
            bytes.extend([0xff; 4]);
            bytes.extend([0; 4]);
        }
        bytes
    }

    fn aligned_direction(direction: [f64; 3]) -> Vec<u8> {
        let mut bytes = vec![0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff];
        bytes.extend(0u32.to_le_bytes());
        bytes.extend(5000u32.to_le_bytes());
        bytes.extend([0; 8]);
        for value in [
            1.0f64,
            1.0,
            -1.0,
            0.0,
            0.0,
            0.0,
            0.0,
            0.0,
            0.0,
            direction[0],
            direction[1],
            direction[2],
        ] {
            bytes.extend(value.to_le_bytes());
        }
        bytes
    }

    #[test]
    fn extended_draft_direction_uses_its_unaligned_discriminated_vector() {
        let mut payload = vec![0; 8];
        let frame = payload.len();
        payload.extend([0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff]);
        payload.extend(0u32.to_le_bytes());
        payload.extend(5000u32.to_le_bytes());
        payload.extend([0; 8]);
        for value in [
            -1.0f64, 1.0, 1.0, -1.0, 0.25, -0.5, 0.75, -1.0, 0.0, 0.0, 0.0, 0.0,
        ] {
            payload.extend(value.to_le_bytes());
        }
        payload.extend([0; 9]);
        for value in [0.0f64, -1.0, 0.0] {
            payload.extend(value.to_le_bytes());
        }
        let end = payload.len();
        assert_eq!(
            end - frame,
            extended_dir::LEN,
            "named fields define the fixed frame length"
        );
        assert_eq!(
            unique_draft_direction(&payload, frame, end),
            Some(Vector3::new(0.0, -1.0, 0.0))
        );
    }

    #[test]
    fn compact_draft_separates_parting_tool_faces_and_direction() {
        let parting_a = [(0x8083, 80, 900, 1)];
        let parting_b = [(0x8041, 80, 901, 1), (0x8041, 80, 902, 12)];
        let face_a = [(0x8036, 80, 903, 4), (0x8041, 80, 904, 1)];
        let face_b = [(0x8021, 80, 905, 3)];
        let mut payload = vec![0; 64];
        let object_start = payload.len();
        payload.extend(compact_selection(2, &[&parting_a, &parting_b]));
        let parting_selection_end = payload.len();
        payload.extend([0; 24]);
        payload.extend(aligned_direction([0.0, -1.0, 0.0]));
        payload.extend([0; 16]);
        let face_marker = payload.len() + 12;
        payload.extend(compact_selection(3, &[&face_a, &face_b]));
        payload.extend([0; 32]);
        let object_end = payload.len();
        let feature = draft_feature();
        let lane = FeatureInputLane {
            id: "lane".into(),
            configuration: None,
            native_payload: payload.into(),
            classes: Vec::new(),
            names: vec![FeatureInputName {
                id: "name".into(),
                parent: "lane".into(),
                ordinal: 0,
                offset: u64_from_index(object_start),
                value: "Draft1".into(),
                object_id: ObjectId::from_value(7),
            }],
            scalars: Vec::new(),
            relation_bindings: Vec::new(),
            relation_instances: Vec::new(),
            body_selections: Vec::new(),
            edge_selections: Vec::new(),
            surface_selections: Vec::new(),
            generated_surface_identities: Vec::new(),
            references: Vec::new(),
            sketch_entities: Vec::new(),
        };

        let super::CompactDraftSelection(_, parting_paths, parsed_parting_end) =
            compact_draft_selection_at(&lane.native_payload, object_start + 12)
                .expect("compact selection parse")
                .expect("compact parting-tool selection");
        assert_eq!(parting_paths.len(), 2);
        assert_eq!(parsed_parting_end, parting_selection_end);
        assert_eq!(
            unique_draft_direction(&lane.native_payload, parsed_parting_end, face_marker),
            Some(Vector3::new(0.0, -1.0, 0.0))
        );
        assert_eq!(
            compact_draft_selection_at(&lane.native_payload, face_marker)
                .expect("compact selection parse")
                .expect("compact drafted-face selection")
                .1
                .len(),
            2
        );

        let operands = draft_operands(&feature, &lane, object_start, object_end)
            .expect("draft parse")
            .expect("compact parting-line draft operands");
        assert!(
            matches!(operands.anchor, Some(DraftAnchor::PartingTool(ref paths)) if paths.len() == 2)
        );
        assert_eq!(operands.faces.len(), 2);
        assert_eq!(
            *operands.pull_direction.as_raw(),
            Vector3::new(0.0, -1.0, 0.0)
        );
    }

    #[test]
    fn addressed_neutral_wrapper_checks_its_header() {
        let bytes = plane_reference(0x8096, [0x40, 0], 101, 3);
        assert!(super::draft_plane_reference_marker(&bytes, 0, bytes.len()).is_some());
        let mut malformed = bytes.clone();
        malformed[15..19].copy_from_slice(&102u32.to_le_bytes());
        assert!(super::draft_plane_reference_marker(&malformed, 0, malformed.len()).is_none());
        assert!(super::draft_plane_reference_marker(&bytes, 0, 111).is_none());
    }

    #[test]
    fn declared_draft_separates_neutral_plane_faces_and_direction() {
        let token = 0x8096;
        let mut payload = vec![0; 64];
        let object_start = payload.len();
        payload.extend(plane_reference(token, [0x40, 0], 101, 3));
        payload.extend([0; 8]);
        let declared_frame_start = payload.len();
        payload.extend(declared_neutral::frame([0.0, 0.0, 1.0]));
        payload.extend([0; 16]);
        let first_face = payload.len();
        payload.extend(plane_reference(token, [0x40, 0], 102, 8));
        let class_offset = payload.len();
        let class_name = "moPlaneRef_w";
        payload.extend([0; 6]);
        payload.extend(class_name.as_bytes());
        payload.extend(token.to_le_bytes());
        let feature = draft_feature();
        let lane = FeatureInputLane {
            id: "lane".into(),
            configuration: None,
            native_payload: payload.into(),
            classes: vec![FeatureInputClass {
                id: "plane-ref".into(),
                parent: "lane".into(),
                ordinal: 0,
                offset: u64_from_index(class_offset),
                name: class_name.into(),
            }],
            names: vec![FeatureInputName {
                id: "name".into(),
                parent: "lane".into(),
                ordinal: 0,
                offset: u64_from_index(object_start),
                value: "Draft1".into(),
                object_id: ObjectId::from_value(7),
            }],
            scalars: Vec::new(),
            relation_bindings: Vec::new(),
            relation_instances: Vec::new(),
            body_selections: Vec::new(),
            edge_selections: Vec::new(),
            surface_selections: Vec::new(),
            generated_surface_identities: Vec::new(),
            references: Vec::new(),
            sketch_entities: Vec::new(),
        };
        let neutral = draft_plane_reference_at(&lane.native_payload, object_start, class_offset)
            .expect("neutral-plane record");
        assert_eq!(
            super::unique_declared_draft_direction(&lane.native_payload, neutral.2, first_face)
                .map(|direction| *direction.as_raw()),
            Some(Vector3::new(0.0, 0.0, 1.0))
        );
        let operands = draft_operands(&feature, &lane, object_start, class_offset)
            .expect("draft parse")
            .expect("complete draft operands");
        assert!(matches!(
            operands.anchor,
            Some(DraftAnchor::NeutralPlane(ref path)) if path.last().unwrap().local_id == Some(3)
        ));
        assert_eq!(operands.faces.len(), 1);
        assert_eq!(operands.faces[0].last().unwrap().local_id, Some(8));
        assert_eq!(
            *operands.pull_direction.as_raw(),
            Vector3::new(0.0, 0.0, 1.0)
        );
        assert!(!operands.roles_assumed);

        let addressed_reference = |local_id| {
            let bytes = plane_reference(token, [0x40, 0], 101, local_id);
            let mut addressed = bytes[..63].to_vec();
            addressed.extend([0; 20]);
            addressed.extend(17u32.to_le_bytes());
            addressed.push(0);
            addressed.extend_from_slice(&bytes[72..]);
            addressed[draft_plane::PATH_KIND + 16 + 1] = if local_id == 3 { 2 } else { 3 };
            addressed
        };
        let mut addressed = lane.clone();
        let mut payload = addressed_reference(3);
        let frame = declared_neutral::frame([0.0, -1.0, 0.0]);
        payload.extend_from_slice(&frame[..24]);
        payload.extend([0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff]);
        payload.extend_from_slice(&frame[24..]);
        payload.extend(addressed_reference(8));
        payload.push(0);
        addressed.native_payload = payload.into();
        addressed.classes[0].name = "moCompFace_c".into();
        let operands =
            super::addressed_neutral_operands(&addressed, 0, addressed.native_payload.len())
                .expect("addressed operands");
        assert!(
            matches!(operands.anchor, Some(DraftAnchor::NeutralPlane(ref path))
            if path.last().unwrap().local_id == Some(3))
        );
        assert_eq!(operands.faces[0].last().unwrap().local_id, Some(8));
        assert_eq!(
            *operands.pull_direction.as_raw(),
            Vector3::new(0.0, -1.0, 0.0)
        );
        assert!(operands.roles_assumed);

        // A drafted-face wrapper whose path does not parse stops the read
        // rather than giving its role slot to the next wrapper.
        let with_faces = |second: Vec<u8>| {
            let mut payload = addressed_reference(3);
            payload.extend_from_slice(&frame[..24]);
            payload.extend([0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff]);
            payload.extend_from_slice(&frame[24..]);
            payload.extend(second);
            payload.extend(addressed_reference(9));
            payload.push(0);
            let mut lane = addressed.clone();
            lane.native_payload = payload.into();
            super::addressed_neutral_operands(&lane, 0, lane.native_payload.len())
        };
        let read = with_faces(addressed_reference(8)).expect("two drafted faces");
        assert_eq!(read.faces.len(), 2);
        let mut unparsed = addressed_reference(8);
        let count = super::face_ref::COMPONENT_MARKER - 12;
        unparsed[count..count + 4].copy_from_slice(&65u32.to_le_bytes());
        assert!(with_faces(unparsed).is_none());

        let mut malformed = lane.clone();
        malformed.native_payload[object_start + 15..object_start + 19]
            .copy_from_slice(&103u32.to_le_bytes());
        assert!(
            draft_operands(&feature, &malformed, object_start, class_offset)
                .expect("malformed draft parse")
                .is_none()
        );

        let mut invalid_direction = lane.clone();
        invalid_direction.native_payload[declared_frame_start + 80..declared_frame_start + 104]
            .fill(0);
        assert!(matches!(
            super::declared_draft_operands(&invalid_direction, object_start, class_offset),
            super::DeclaredDraftOperands::Unresolved
        ));
        assert!(
            draft_operands(&feature, &invalid_direction, object_start, class_offset)
                .expect("recognized declared draft")
                .is_none()
        );

        let history = FeatureHistory {
            id: "history".into(),
            part_name: None,
            properties: BTreeMap::new(),
            content: Vec::new(),
            configurations: Vec::new(),
            features: vec![feature],
        };
        let stated = super::draft_operands_of(&[history], &[lane]).expect("draft readings");
        let operands = &stated["draft"];
        assert!(
            matches!(&operands.anchor, Some(DraftAnchor::NeutralPlane(path)) if path.last().unwrap().local_id == Some(3))
        );
        assert_eq!(operands.faces[0].last().unwrap().local_id, Some(8));
        assert_eq!(
            *operands.pull_direction.as_raw(),
            Vector3::new(0.0, 0.0, 1.0)
        );
    }

    #[test]
    fn pull_normal_alignments_emit_the_signed_normal_through_decode() {
        use std::io::Cursor;

        use cadmpeg_ir::codec::{Codec, DecodeOptions};
        use cadmpeg_ir::design::feature::FeatureOperation;
        use cadmpeg_ir::design::selection::Picks;

        use crate::layout::draft_pull_normal_at_16 as at_16;
        use crate::layout::draft_pull_normal_at_28 as at_28;
        use crate::loss::SldprtLossCode;
        use crate::test_support::container::{make_block, sldprt_with_body};
        use crate::test_support::history::resolved_feature_classes_with_ids;
        use crate::test_support::parasolid::triangle_body;
        use crate::SldprtCodec;

        fn frame(bounds_at: usize, normal: [f64; 3], version: u32) -> Vec<u8> {
            let mut bytes = vec![0; bounds_at + 56 + 24];
            bytes[..8].copy_from_slice(&[0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff]);
            bytes[12..16].copy_from_slice(&version.to_le_bytes());
            for (index, value) in [-1.0f64, 1.0, 1.0, -1.0]
                .into_iter()
                .chain([0.1, 0.2, 0.3])
                .chain(normal)
                .enumerate()
            {
                let at = bounds_at + index * 8;
                bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
            }
            bytes
        }

        fn declared_frame(origin_z: f64, tail: u8) -> Vec<u8> {
            use crate::layout::draft_declared_neutral_frame as neutral;
            let mut bytes = vec![0; neutral::LEN];
            bytes[..8].copy_from_slice(&[0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff]);
            bytes[neutral::ADDRESS..neutral::ADDRESS + 4].copy_from_slice(&13u32.to_le_bytes());
            for (index, value) in [-1.0f64, 1.0, 1.0, -1.0, 0.0, 0.0, origin_z, 0.0, 0.0, 1.0]
                .into_iter()
                .enumerate()
            {
                let at = neutral::BOUNDS + index * 8;
                bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
            }
            bytes[neutral::ZERO_TAIL] = tail;
            let mut window = vec![0xc7, 0xcf, 0xff, 0xff];
            window.extend(bytes);
            window
        }

        fn decode(frames: &[Vec<u8>]) -> (Option<(f64, f64, f64)>, String) {
            let mut payload = resolved_feature_classes_with_ids(&[("moDraft_c", "Draft1", 9)]);
            for frame in frames {
                payload.extend_from_slice(frame);
            }
            let mut source = sldprt_with_body(&triangle_body());
            source.extend(make_block(
                0x42,
                "swXmlContents/KeyWords",
                br#"<Keywords Name="Part"><Draft Name="Draft1" Type="Draft" id="9"><Dimension Name="D1">15deg</Dimension></Draft></Keywords>"#,
            ));
            source.extend(make_block(
                0x42,
                "Contents/Config-0-ResolvedFeatures",
                &payload,
            ));
            let decoded = SldprtCodec
                .decode(&mut Cursor::new(source), &DecodeOptions::default())
                .expect("decode");
            let feature = decoded
                .ir()
                .design
                .features
                .iter()
                .find(|feature| feature.name.as_deref() == Some("Draft1"))
                .expect("draft feature");
            let FeatureOperation::Draft(draft) = &feature.definition.operation else {
                panic!("draft operation");
            };
            assert!(draft.sets[0].angle.is_some());
            assert!(draft.neutral.is_none());
            assert!(draft.parting.is_none());
            assert!(matches!(
                draft.sets[0].faces.as_ref().map(|faces| &faces.picks),
                Some(Picks::Unread)
            ));
            let pull = draft.pull.as_ref().and_then(|pull| {
                pull.resolved.as_ref().map(|direction| {
                    let raw = direction.as_raw();
                    (raw.x, raw.y, raw.z)
                })
            });
            let note = decoded
                .report()
                .losses
                .iter()
                .find(|loss| loss.code == SldprtLossCode::DesignOperandUnread.kind())
                .map(|loss| loss.message.clone())
                .unwrap_or_default();
            assert!(note.contains(feature.id.as_str()));
            assert!(note.contains("the faces of a draft"));
            assert!(note.contains("the neutral plane or the parting element of a draft"));
            assert!(!decoded.report().losses.iter().any(|loss| {
                loss.code == SldprtLossCode::FeatureDraftAddressedRolesAssumed.kind()
            }));
            (pull, note)
        }

        assert_eq!(at_16::PULL_DIRECTION, at_16::BOUNDS + 56);
        assert_eq!(at_28::PULL_DIRECTION, at_28::BOUNDS + 56);
        assert_eq!(at_16::LEN, at_16::PULL_DIRECTION + 24);
        assert_eq!(at_28::LEN, at_28::PULL_DIRECTION + 24);
        assert_eq!(at_16::ZERO_AT_8, 8);
        assert_eq!(at_28::ZERO_AT_8, at_16::ZERO_AT_8);
        assert_eq!(at_16::ZERO_AT_8_VALUE, 0);
        assert_eq!(at_28::ZERO_AT_8_VALUE, at_16::ZERO_AT_8_VALUE);
        assert_eq!(at_16::VERSION_WORD, at_16::ZERO_AT_8 + 4);
        assert_eq!(at_28::VERSION_WORD, at_16::VERSION_WORD);
        assert_eq!(at_28::EXTRA_ZERO, 16);
        assert_eq!(at_28::EXTRA_ZERO_VALUE, 0);
        assert_eq!(at_28::PAD, at_28::EXTRA_ZERO + 4);
        assert_eq!(at_28::PAD_VALUE, [0; 8]);
        assert_eq!(at_28::BOUNDS, at_28::PAD + at_28::PAD_VALUE.len());

        let (pull, note) = decode(&[frame(at_16::BOUNDS, [-1.0, 0.0, 0.0], 7000)]);
        assert_eq!(pull, Some((-1.0, 0.0, 0.0)));
        assert!(note.contains("the pull reference of a draft"));

        let (pull, note) = decode(&[frame(at_28::BOUNDS, [0.0, 0.0, 1.0], 12000)]);
        assert_eq!(pull, Some((0.0, 0.0, 1.0)));
        assert!(note.contains("the pull reference of a draft"));

        let (pull, note) = decode(&[frame(at_16::BOUNDS, [2.0, 0.0, 0.0], 7000)]);
        assert_eq!(pull, None);
        assert!(!note.contains("the pull reference of a draft"));

        let (pull, note) = decode(&[
            frame(at_16::BOUNDS, [1.0, 0.0, 0.0], 7000),
            frame(at_28::BOUNDS, [0.0, 1.0, 0.0], 12000),
        ]);
        assert_eq!(pull, None);
        assert!(!note.contains("the pull reference of a draft"));

        let mut missing_zero = frame(at_16::BOUNDS, [0.0, 0.0, 1.0], 7000);
        missing_zero[8] = 1;
        let (pull, note) = decode(&[missing_zero]);
        assert_eq!(pull, None);
        assert!(!note.contains("the pull reference of a draft"));

        let mut missing_extra = frame(at_28::BOUNDS, [0.0, 1.0, 0.0], 12000);
        missing_extra[16] = 1;
        let (pull, note) = decode(&[missing_extra]);
        assert_eq!(pull, None);
        assert!(!note.contains("the pull reference of a draft"));

        let mut missing_pad = frame(at_28::BOUNDS, [0.0, 1.0, 0.0], 12000);
        missing_pad[20] = 1;
        let (pull, note) = decode(&[missing_pad]);
        assert_eq!(pull, None);
        assert!(!note.contains("the pull reference of a draft"));

        for window in [
            declared_frame(1.0, 0),
            declared_frame(f64::NAN, 0),
            declared_frame(1.0, 1),
        ] {
            let (pull, note) = decode(&[window]);
            assert_eq!(pull, None);
            assert!(!note.contains("the pull reference of a draft"));
        }

        let (pull, note) = decode(&[
            frame(at_16::BOUNDS, [-1.0, 0.0, 0.0], 7000),
            declared_frame(1.0, 0),
        ]);
        assert_eq!(pull, Some((-1.0, 0.0, 0.0)));
        assert!(note.contains("the pull reference of a draft"));
    }
}
