// SPDX-License-Identifier: Apache-2.0
//! Exact hole constructions and hole face selections.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::point_data::{exact_point_data, ExactPointData, PointDataVersion};
use super::point_direction::{
    point_direction_carrier_at, point_direction_input_loss, FrameTail, PointDirectionBoundary,
};
use super::shared_frames::FACE_SELECTION_TYPE_GUID;
use crate::design::decode::operands::entity_selections::parse_entity_selection_frame;
use crate::design::decode::operands::work_constructions::TRACKED_ENTITY_IDENTITY_TYPE_GUID;
use crate::metastream::IndexedRecordOffsets;
use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::bytes::empty_prologue_end;
use cadmpeg_f3d_native::bytes::finite_reals_at;
use cadmpeg_f3d_native::bytes::lp_ascii_filtered_view;
use cadmpeg_f3d_native::bytes::lp_utf16_bounded;
use cadmpeg_f3d_native::bytes::property_block::{Property, PropertyBlock, PropertyValue};
use cadmpeg_f3d_native::bytes::take_reference;
use cadmpeg_f3d_native::records::feature::hole;
use cadmpeg_f3d_native::records::feature::hole::DesignHoleConstruction;
use cadmpeg_f3d_native::records::feature::hole::DesignHoleEdge;
use cadmpeg_f3d_native::records::feature::hole::DesignHoleFaceSelection;
use cadmpeg_f3d_native::records::feature::hole::DesignHoleLocation;
use cadmpeg_f3d_native::records::feature::hole::DesignHolePlane;
use cadmpeg_f3d_native::records::feature::scope;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::feature::work_geometry::DesignWorkPointRuleForm;
use cadmpeg_f3d_native::records::feature::work_geometry::POINT_DATA_TYPE_GUID;
use cadmpeg_f3d_native::records::feature::work_geometry::POINT_DIRECTION_TYPE_GUID;
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_ir::report::loss::LossNote;

const RECONSTRUCTED_PLANE_TYPE_GUID: &str = "8D424E29-DE23-4B1F-A3AD-84C52A497D1A";

const POINT_DATA_HOST_POINT: u32 = 17;

// resource-cap: MAX_SELECTION_CHAIN = 4
const MAX_SELECTION_CHAIN: u32 = 16;

const EPS_HOLE_DIRECTION_NORM: f64 = 1.0e-12;

// resource-cap: MAX_HOLE_STANDARD_NAME = 2
const MAX_HOLE_STANDARD_NAME: usize = 256;

pub(in crate::design::decode) struct ExactHole {
    pub(in crate::design::decode) construction: DesignHoleConstruction,
    pub(in crate::design::decode) input_loss: Option<LossNote>,
    pub(in crate::design::decode) location_loss: Option<LossNote>,
}

pub(in crate::design::decode) fn exact_hole_construction(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    stream_types: &crate::design::decode::meta::StreamTypes<'_>,
    required_scope_kind: &scope::DesignFeatureKind,
) -> Result<Option<ExactHole>, CodecError> {
    if &scope.kind() != required_scope_kind {
        return Ok(None);
    }
    let face_selection = exact_hole_face_selection(bytes, records, scope, stream_types, None);
    let mut candidate = None;
    for record_index in scope.reference_members().values() {
        let Some(version) = stream_types.version_of(*record_index, POINT_DIRECTION_TYPE_GUID)
        else {
            continue;
        };
        for (start, paired_at) in records.frames(*record_index) {
            let Some(carrier) = point_direction_carrier_at(
                ctx,
                bytes,
                start,
                PointDirectionBoundary::Indexed(paired_at),
                *record_index,
                version,
            )?
            else {
                continue;
            };
            let (Some(position), Some(direction), Some(point_parameters), Some(reference_type)) = (
                carrier.position,
                carrier.direction,
                carrier.point_parameters,
                carrier.reference_type,
            ) else {
                continue;
            };
            let direction_norm = direction
                .iter()
                .map(|component| component.get() * component.get())
                .sum::<f64>();
            if (direction_norm - 1.0).abs() > EPS_HOLE_DIRECTION_NORM {
                continue;
            }
            if !carrier.inputs_complete || carrier.inputs.is_empty() {
                continue;
            }
            let mut local_input_count = 0_usize;
            for input in carrier.local_inputs() {
                input?;
                local_input_count = local_input_count
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("Hole carrier input count overflow"))?;
            }
            let mut input_records = ctx.alloc_filled(
                local_input_count,
                cadmpeg_f3d_native::records::identity::Located {
                    value: 0,
                    offset: 0,
                },
                "Hole carrier inputs",
            )?;
            for (slot, input) in input_records.iter_mut().zip(carrier.local_inputs()) {
                *slot = input?;
            }
            let next = DesignHoleConstruction {
                point_record_index: *record_index,
                point_record_byte_offset: cadmpeg_core::decode::u64_from_index(start),
                position,
                position_offset: cadmpeg_core::decode::u64_from_index(carrier.position_at),
                direction,
                direction_offset: cadmpeg_core::decode::u64_from_index(carrier.direction_at),
                frame: carrier.placement_frame(bytes, version, records, stream_types),
                point_parameters,
                point_parameter_offsets: [
                    cadmpeg_core::decode::u64_from_index(carrier.point_parameters_at),
                    cadmpeg_core::decode::u64_from_index(
                        carrier.point_parameters_at.checked_add(8).ok_or_else(|| {
                            CodecError::malformed("Hole point parameter offset overflow")
                        })?,
                    ),
                ],
                reference_type,
                reference_type_offset: cadmpeg_core::decode::u64_from_index(
                    carrier.reference_type_at,
                ),
                tangent_point_data: carrier.tangent_point_data,
                input_records,
                face_selection: None,
                plane_selection: None,
                locations: Vec::new(),
            };
            let input_loss = point_direction_input_loss(
                scope,
                *record_index,
                carrier
                    .inputs
                    .len()
                    .checked_sub(local_input_count)
                    .ok_or_else(|| CodecError::malformed("Hole carrier input count underflow"))?,
            );
            if candidate
                .replace(ExactHole {
                    construction: next,
                    input_loss,
                    location_loss: None,
                })
                .is_some()
            {
                return Ok(None);
            }
        }
    }
    Ok(candidate.map(|mut candidate| {
        candidate.construction.face_selection = face_selection;
        if *required_scope_kind == scope::DesignFeatureKind::Hole {
            candidate.construction.plane_selection = match candidate.construction.input_records[..]
            {
                [input]
                    if candidate.construction.placed_on_plane()
                        && candidate.input_loss.is_none() =>
                {
                    exact_hole_face_selection(
                        bytes,
                        records,
                        scope,
                        stream_types,
                        Some(input.value),
                    )
                }
                _ => None,
            };
            let (mut locations, unread) = hole_locations(bytes, records, scope, stream_types);
            // The rules over all locations need every location. Sketch points
            // are placed one by one, so the read ones stand.
            if unread != 0 && !candidate.construction.placed_by_sketch_points() {
                locations.clear();
            }
            candidate.construction.locations = locations;
            candidate.location_loss = (unread != 0).then(|| {
                crate::loss::F3dLossCode::FeatureHolePositionUnread.note(format!(
                    "Hole {}: {unread} of its point records are not read.",
                    scope.id
                ))
            });
        }
        candidate
    }))
}

fn hole_locations(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    stream_types: &crate::design::decode::meta::StreamTypes<'_>,
) -> (Vec<DesignHoleLocation>, usize) {
    let read: Vec<Option<DesignHoleLocation>> = scope
        .reference_members()
        .values()
        .filter_map(|record_index| {
            let version = stream_types.version_of(*record_index, POINT_DATA_TYPE_GUID)?;
            Some((record_index, version))
        })
        .map(|(record_index, version)| {
            let ExactPointData {
                construction: point,
                parameters_at,
                tail,
            } = exact_point_data(bytes, records, [record_index], stream_types)?;
            let plane = match point.rule.inputs() {
                [input] if point.rule.reference_type() == POINT_DATA_HOST_POINT => {
                    reconstructed_plane(bytes, records, stream_types, input.record_index())
                }
                _ => None,
            };
            let edge = match (point.rule.reference_type(), point.rule.inputs()) {
                (hole::POINT_DATA_EDGE_CENTER, [input]) => Some(DesignHoleEdge {
                    record_index: input.record_index(),
                    fraction: None,
                }),
                (hole::POINT_DATA_EDGE_POINT, [input]) => Some(DesignHoleEdge {
                    record_index: input.record_index(),
                    fraction: finite_reals_at::<1>(bytes, parameters_at).map(|[value]| Located {
                        value,
                        offset: cadmpeg_core::decode::u64_from_index(parameters_at),
                    }),
                }),
                _ => None,
            };
            Some(DesignHoleLocation {
                record_index: point.point_record_index,
                position: point.position,
                position_offset: point.position_offset,
                frame: FrameTail::read(bytes, &tail).placement_frame(
                    bytes,
                    PointDataVersion::new(version).is_some_and(PointDataVersion::has_settled_tail),
                    records,
                    stream_types,
                ),
                reference_type: point.rule.reference_type(),
                vertex_input: match point.rule.form() {
                    DesignWorkPointRuleForm::Vertex { input } => Some(input.clone()),
                    _ => None,
                },
                vertex_record: match point.rule.form() {
                    DesignWorkPointRuleForm::Vertex { input } => {
                        tracked_record(bytes, records, stream_types, input.record_index())
                    }
                    _ => None,
                },
                plane,
                edge,
            })
        })
        .collect();
    let unread = read.iter().filter(|location| location.is_none()).count();
    (read.into_iter().flatten().collect(), unread)
}

/// The Design record that the tracked identity of the entity selection
/// `selection` names.
fn tracked_record(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    stream_types: &crate::design::decode::meta::StreamTypes<'_>,
    selection: u32,
) -> Option<u32> {
    if stream_types.version_of(selection, FACE_SELECTION_TYPE_GUID) != Some(1) {
        return None;
    }
    let (start, _) = records.sole_frame(bytes, selection)?;
    let mut at = empty_prologue_end(bytes, start)?;
    let (identity, _) = take_reference(bytes, &mut at)?.local()?;
    if stream_types.version_of(identity, TRACKED_ENTITY_IDENTITY_TYPE_GUID) != Some(0) {
        return None;
    }
    let &[identity_at] = records.offsets(u32::try_from(identity).ok()?) else {
        return None;
    };
    u32::try_from(View::u64_le_at(
        bytes,
        empty_prologue_end(bytes, identity_at)?,
    )?)
    .ok()
}

fn reconstructed_plane(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    stream_types: &crate::design::decode::meta::StreamTypes<'_>,
    selection: u32,
) -> Option<DesignHolePlane> {
    if stream_types.version_of(selection, FACE_SELECTION_TYPE_GUID) != Some(1) {
        return None;
    }
    let mut found = None;
    for record_index in selection.checked_add(1)?..=selection.checked_add(MAX_SELECTION_CHAIN)? {
        if stream_types.is(record_index, FACE_SELECTION_TYPE_GUID) {
            break;
        }
        if stream_types.version_of(record_index, RECONSTRUCTED_PLANE_TYPE_GUID) != Some(0) {
            continue;
        }
        if let &[start] = records.offsets(record_index) {
            if let Some(plane) = reconstructed_plane_at(bytes, start, selection, record_index) {
                if found.replace(plane).is_some() {
                    return None;
                }
            }
        }
    }
    found
}

fn reconstructed_plane_at(
    bytes: &[u8],
    start: usize,
    selection: u32,
    record_index: u32,
) -> Option<DesignHolePlane> {
    let (_, after_tag) = lp_ascii_filtered_view(bytes, start, 3..=3, u8::is_ascii_digit)?;
    if View::u32_le_at(bytes, after_tag) != Some(record_index) {
        return None;
    }
    let name_at = after_tag.checked_add(8)?;
    if View::u32_le_at(bytes, name_at)? != 0 {
        return None;
    }
    let payload_at =
        super::parameter_scope::payload_prologue(bytes, name_at.checked_add(4)?, bytes.len())?;
    let frame_at = payload_at.checked_add(17)?;
    let end = frame_at.checked_add(88)?;
    if end > bytes.len() || *bytes.get(payload_at.checked_add(16)?)? != 0 {
        return None;
    }
    let [origin, u_axis, v_axis] = [0, 24, 48].map(|delta| {
        frame_at
            .checked_add(delta)
            .and_then(|at| cadmpeg_f3d_native::bytes::finite_reals_at::<3>(bytes, at))
    });
    Some(DesignHolePlane {
        selection_record_index: selection,
        record_index,
        origin: origin?,
        origin_offset: u64::try_from(frame_at).ok()?,
        u_axis: u_axis?,
        v_axis: v_axis?,
    })
}

pub(super) fn hole_extent(
    bytes: &[u8],
    scope: &DesignParameterScope,
    type_version: Option<u32>,
) -> Option<hole::DesignHoleExtent> {
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let end = usize::try_from(scope.paired_byte_offset()).ok()?;
    let bytes = bytes.get(..end)?;
    let (_, after_tag) = lp_ascii_filtered_view(bytes, start, 3..=3, u8::is_ascii_digit)?;
    let after_index = after_tag.checked_add(4)?;
    let prologue = after_index.checked_add(8)?;
    if bytes.get(after_index..prologue)? != [0; 8] {
        return None;
    }
    hole_extent_payload(bytes, prologue, extent_layout(type_version?)?)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ExtentLayout {
    leading_word: bool,
    control: bool,
}

fn extent_layout(type_version: u32) -> Option<ExtentLayout> {
    let (leading_word, control) = match type_version {
        3 => (false, false),
        4 => (false, true),
        5..=7 => (true, true),
        _ => return None,
    };
    Some(ExtentLayout {
        leading_word,
        control,
    })
}

fn hole_extent_payload(
    bytes: &[u8],
    at: usize,
    layout: ExtentLayout,
) -> Option<hole::DesignHoleExtent> {
    if bytes.get(at) != Some(&0) {
        return None;
    }
    let properties = PropertyBlock::read(bytes, at.checked_add(1)?)?;
    let saved_non_distance_depth = match properties.find("SavedHoleDepthInNonDistanceExtentsCase") {
        Some(Property {
            value: PropertyValue::Real(depth),
            value_at,
            ..
        }) => Some(cadmpeg_f3d_native::records::identity::Located {
            value: cadmpeg_ir::scalar::FiniteReal::try_from(depth).ok()?,
            offset: u64::try_from(value_at).ok()?,
        }),
        Some(_) => return None,
        None => None,
    };
    let mut cursor = properties.end();
    let leading_word = if layout.leading_word {
        let value = View::u32_le_at(bytes, cursor)?;
        let offset = u64::try_from(cursor).ok()?;
        cursor = cursor.checked_add(4)?;
        Some(cadmpeg_f3d_native::records::identity::Located { value, offset })
    } else {
        None
    };
    let (extent_control, block) = if layout.control {
        let [1, 1, control, flag, ..] = bytes.get(cursor..)? else {
            return None;
        };
        if !hole::valid_hole_extent_control(*control) {
            return None;
        }
        if !matches!((layout.leading_word, *flag), (false, 0) | (true, 0 | 1)) {
            return None;
        }
        (Some(*control), hole_standard_block(bytes, cursor, *flag))
    } else {
        let [1, 1, ..] = bytes.get(cursor..)? else {
            return None;
        };
        if saved_non_distance_depth.is_some() {
            return None;
        }
        (None, hole_unnamed_block(bytes, cursor))
    };
    let (standard, hole_type, direction_control) = block.map_or((None, None, None), |block| {
        (
            block.standard,
            Some(block.hole_type),
            block.direction_control,
        )
    });
    Some(hole::DesignHoleExtent {
        leading_word,
        extent_control,
        saved_non_distance_depth,
        direction_control,
        standard,
        hole_type,
    })
}

/// The fields that a Hole scope stores after its extent controls.
struct HoleStandardBlock {
    standard: Option<hole::DesignHoleStandard>,
    direction_control: Option<cadmpeg_f3d_native::records::identity::Located<u8>>,
    hole_type: cadmpeg_f3d_native::records::identity::Located<u32>,
}

/// Read the block after the extent controls at `controls`: u32 `1`, four
/// counted UTF-16 sizing names, a u32 hole type, and the direction control.
/// Flag `0` stores four empty names; flag `1` stores the names of a standard
/// hole. Type version 4 stores only flag `0`.
fn hole_standard_block(bytes: &[u8], controls: usize, flag: u8) -> Option<HoleStandardBlock> {
    let mut at = controls.checked_add(4)?;
    if View::u32_le_at(bytes, at)? != 1 {
        return None;
    }
    at = at.checked_add(4)?;
    let names_at = at;
    let mut names = Vec::new();
    for _ in 0..4 {
        let (name, end) = lp_utf16_bounded(bytes, at, 0..=MAX_HOLE_STANDARD_NAME)?;
        names.push(name);
        at = end;
    }
    let (hole_type, direction_control) = hole_type_and_direction(bytes, at)?;
    let standard = match (flag, names.as_slice()) {
        (0, [standard, fit, size, fastener])
            if standard.is_empty() && fit.is_empty() && size.is_empty() && fastener.is_empty() =>
        {
            None
        }
        (1, [standard, fit, size, fastener]) if !standard.is_empty() => {
            Some(hole::DesignHoleStandard {
                offset: u64::try_from(names_at).ok()?,
                standard: standard.clone(),
                fit: fit.clone(),
                size: size.clone(),
                fastener: fastener.clone(),
            })
        }
        _ => return None,
    };
    Some(HoleStandardBlock {
        standard,
        direction_control,
        hole_type,
    })
}

/// Read the block after the `01 01` marker at `marker` in type version 3: a
/// byte, u32 `1`, a u32 hole type, and the direction control.
fn hole_unnamed_block(bytes: &[u8], marker: usize) -> Option<HoleStandardBlock> {
    let at = marker.checked_add(3)?;
    if View::u32_le_at(bytes, at)? != 1 {
        return None;
    }
    let (hole_type, direction_control) = hole_type_and_direction(bytes, at.checked_add(4)?)?;
    Some(HoleStandardBlock {
        standard: None,
        direction_control,
        hole_type,
    })
}

/// The u32 hole type at `at` and the direction control byte after it.
fn hole_type_and_direction(bytes: &[u8], at: usize) -> Option<(Located<u32>, Option<Located<u8>>)> {
    let hole_type = Located {
        value: View::u32_le_at(bytes, at)?,
        offset: u64::try_from(at).ok()?,
    };
    if !hole::valid_hole_type(hole_type.value) {
        return None;
    }
    let at = at.checked_add(4)?;
    let value = *bytes.get(at)?;
    let offset = u64::try_from(at).ok()?;
    let direction_control =
        hole::valid_hole_direction_control(value).then_some(Located { value, offset });
    Some((hole_type, direction_control))
}

fn exact_hole_face_selection(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    stream_types: &crate::design::decode::meta::StreamTypes<'_>,
    record: Option<u32>,
) -> Option<DesignHoleFaceSelection> {
    let mut candidate = None;
    for record_index in scope.reference_members().values() {
        if stream_types.version_of(*record_index, FACE_SELECTION_TYPE_GUID) != Some(1)
            || record.is_some_and(|record| record != *record_index)
        {
            continue;
        }
        for (start, _paired_at) in records.frames(*record_index) {
            let Some((class_tag, after_tag)) =
                lp_ascii_filtered_view(bytes, start, 3..=3, u8::is_ascii_digit)
            else {
                continue;
            };
            let Ok(class_tag) = crate::design::decode::text::class_tag_from_view(class_tag) else {
                continue;
            };
            if Some(after_tag) != start.checked_add(7)
                || View::u32_le_at(bytes, after_tag) != Some(*record_index)
            {
                continue;
            }
            let Ok(start_offset) = u64::try_from(start) else {
                return None;
            };
            let Some(frame) = parse_entity_selection_frame(
                bytes,
                *record_index,
                start_offset,
                class_tag.as_str(),
            ) else {
                continue;
            };
            let Ok(asset_id) =
                cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText::try_from(frame.asset_id)
            else {
                continue;
            };
            let Ok(context_id) = cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText::try_from(
                frame.context_id,
            ) else {
                continue;
            };
            let next = DesignHoleFaceSelection {
                record_index: frame.record_index,
                byte_offset: frame.byte_offset,
                class_tag,
                asset_id,
                asset_id_offset: frame.asset_id_offset,
                context_id,
                context_id_offset: frame.context_id_offset,
                serialization_form: frame.serialization_form,
                identity_record_index: frame.identity_record_index,
                identity_record_offset: frame.identity_record_offset,
                primary_identity: frame.primary_identity,
                primary_identity_offset: frame.primary_identity_offset,
                secondary: frame.secondary,
                historical_face_candidates: Vec::new(),
                placement_face: None,
                next_record_index: frame.next_record_index,
                next_byte_offset: frame.next_byte_offset,
            };
            if candidate.replace(next).is_some() {
                return None;
            }
        }
    }
    candidate
}

#[cfg(test)]
mod tests;
