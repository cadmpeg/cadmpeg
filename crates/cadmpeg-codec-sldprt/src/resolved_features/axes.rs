//! Line reference directions and revolution axis inputs.
use cadmpeg_ir::features::profiles::PlanarProfileRef;

use super::component_paths::is_profile_feature_object;
use super::curves::compact_bounded_curve_tangent;
use super::endpoints::{
    compact_indexed_curve_endpoint_indices, extended_wide_horizontal_relation_endpoint_indices,
    marker_is_selected_construction_line, roster_curve_endpoint_markers,
    wide_indexed_curve_endpoint_indices,
};
use super::grid::quantize;
use super::scalars::FeatureObjectNames;
use super::transforms::{frame_marker_transform, local_markers, Frame, MarkerTransform};
use super::turn_sense::{turn_sense, TurnSense};
use super::{is_class_token, CLASS_MARKER, SKETCH_MARKER};
use crate::design_read::nodes::Node;
use crate::design_read::sketches::Sketch;
use crate::layout::revolution_line_reference_nested_end as nested_end;
use crate::layout::revolution_line_reference_record_tail as record_tail;
use crate::layout::temporary_axis_compact_boundary as axis_compact_end;
use crate::layout::temporary_axis_declared_boundary_prefix as axis_declared_end;
use crate::layout::temporary_axis_reference_nine_scalar as temporary_axis;
use crate::records::FeatureSource;
use crate::records::ObjectId;
use crate::records::{FeatureInputLane, FeatureInputName, SketchInputEntity, SketchInputKind};
use cadmpeg_core::convert::f64_from_i64;
use cadmpeg_core::decode::index_from_u64;
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::decode::View;
use cadmpeg_ir::design::construction::AxisValue;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::sketches::SketchId;
use cadmpeg_ir::units::{SumSquaresUnitVector3, UnitVector3};
use cadmpeg_ir::{
    features::{FeatureDefinition, FeatureOperation},
    scalar::PositiveLength,
};
use std::collections::{HashMap, HashSet};

const EPS_AXES_BIND_PROFILE_REVOLUTION_AXES_E9: f64 = 1e-9;
const EPS_AXES_PROFILE_ROSTER_CONSTRUCTION_AXIS_E9: f64 = 1e-9;
const EPS_AXES_PROFILE_GENERATED_SURFACE_AXIS_E9: f64 = 1e-9;
const EPS_AXES_PROFILE_ROSTER_ORIGIN_AXIS_ENDPOINTS_E9: f64 = 1e-9;
const EPS_AXES_PROFILE_ROSTER_PRINCIPAL_AXIS_ENDPOINTS_E9: f64 = 1e-9;
const EPS_AXES_AXIS_IN_PLANE_DIRECTION_E9: f64 = 1e-9;

/// `direction` without the components that rounding leaves.
pub(super) fn without_rounding(direction: UnitVector3) -> UnitVector3 {
    const EPS_ROUNDED_COMPONENT: f64 = 1.0e-12;
    let component = |value: f64| {
        if value.abs() <= EPS_ROUNDED_COMPONENT {
            0.0
        } else {
            value
        }
    };
    let Vector3 { x, y, z } = *direction.as_raw();
    let rounded = Vector3::new(component(x), component(y), component(z));
    UnitVector3::new(rounded).unwrap_or(direction)
}

fn square_sum_unit_direction(values: [f64; 3]) -> Option<UnitVector3> {
    let [x, y, z] = values;
    SumSquaresUnitVector3::new(Vector3::new(x, y, z)).map(SumSquaresUnitVector3::normalized)
}

/// A direction stored with unit length.
fn stored_unit_direction(values: [f64; 3]) -> Option<UnitVector3> {
    const UNIT_TOLERANCE: f64 = 1e-9;
    let [x, y, z] = values;
    if ((x * x + y * y + z * z) - 1.0).abs() > UNIT_TOLERANCE {
        return None;
    }
    square_sum_unit_direction(values)
}

/// The axis an `moLineRef_w` record tail states: its scalar is positive, its
/// point is in metres and its direction has unit length.
fn line_reference_tail_axis(
    payload: &[u8],
    tail: usize,
) -> Option<(cadmpeg_ir::features::geometry::FinitePoint3, UnitVector3)> {
    const NATIVE_TO_IR: f64 = 1000.0;
    let value = |offset: usize| {
        let value = View::f64_le_at(payload, tail.checked_add(offset)?)?;
        (value.is_finite() && value.abs() <= 1.0e6).then_some(value)
    };
    if value(record_tail::SCALAR)? <= 0.0 {
        return None;
    }
    let point = record_tail::POINT;
    let direction = record_tail::DIRECTION;
    Some((
        cadmpeg_ir::features::geometry::FinitePoint3::new(Point3::new(
            value(point)? * NATIVE_TO_IR,
            value(point + 8)? * NATIVE_TO_IR,
            value(point + 16)? * NATIVE_TO_IR,
        ))?,
        stored_unit_direction([
            value(direction)?,
            value(direction + 8)?,
            value(direction + 16)?,
        ])?,
    ))
}

/// Axes read from the tail of every `moLineRef_w` record in an object
/// interval whose handle run is followed by zero bytes, an optional stream
/// address, and the tail with its zero byte before a class declaration or an
/// instance token. The words before the handles are not read (DI-86). The
/// handle run at `+223` of an `moTempAxisRef_w` declaration belongs to that
/// record, which [`temporary_axis_reference`] reads.
fn line_reference_tail_axes(
    payload: &[u8],
    object_start: usize,
    object_end: usize,
) -> Vec<(cadmpeg_ir::features::geometry::FinitePoint3, UnitVector3)> {
    const HANDLE: [u8; 4] = [0xc7, 0xcf, 0xff, 0xff];
    const ADDRESS: std::ops::Range<usize> = 4..8;
    const GAPS: std::ops::RangeInclusive<usize> = 8..=40;
    let Some(end) = super::DeclaredEnd::of(object_end, payload.len()).map(super::DeclaredEnd::get)
    else {
        return Vec::new();
    };
    let payload = &payload[..end];
    let is_handle =
        |offset: usize| payload.get(offset..offset + HANDLE.len()) == Some(HANDLE.as_slice());
    let is_temporary_axis_declaration = |declaration: usize| {
        let field = |offset: usize, len: usize| payload.get(declaration + offset..)?.get(..len);
        field(
            temporary_axis::CLASS_MARKER,
            temporary_axis::CLASS_MARKER_VALUE.len(),
        ) == Some(temporary_axis::CLASS_MARKER_VALUE.as_slice())
            && View::u16_le_at(payload, declaration + temporary_axis::NAME_LENGTH)
                == Some(temporary_axis::NAME_LENGTH_VALUE)
            && field(temporary_axis::NAME, temporary_axis::NAME_VALUE.len())
                == Some(temporary_axis::NAME_VALUE.as_slice())
    };
    let mut axes = Vec::new();
    for handle_start in object_start..end {
        if !is_handle(handle_start)
            || handle_start
                .checked_sub(HANDLE.len())
                .is_some_and(|previous| previous >= object_start && is_handle(previous))
            || handle_start
                .checked_sub(temporary_axis::HANDLES)
                .is_some_and(is_temporary_axis_declaration)
        {
            continue;
        }
        let handle_count = (0..4)
            .take_while(|index| is_handle(handle_start + index * HANDLE.len()))
            .count();
        if !(2..=3).contains(&handle_count) {
            continue;
        }
        let handles_end = handle_start + handle_count * HANDLE.len();
        for gap in GAPS.step_by(4) {
            let tail = handles_end + gap;
            let zero_gap = payload.get(handles_end..tail).is_some_and(|bytes| {
                bytes
                    .iter()
                    .enumerate()
                    .all(|(index, byte)| ADDRESS.contains(&index) || *byte == 0)
            });
            let terminated = payload.get(tail + record_tail::ZERO..tail + record_tail::LEN)
                == Some(record_tail::ZERO_VALUE.as_slice())
                && (payload
                    .get(tail + record_tail::LEN..tail + record_tail::LEN + CLASS_MARKER.len())
                    == Some(CLASS_MARKER)
                    || View::u16_le_at(payload, tail + record_tail::LEN)
                        .is_some_and(is_class_token));
            if !zero_gap || !terminated {
                continue;
            }
            if let Some(axis) = line_reference_tail_axis(payload, tail) {
                if !axes.contains(&axis) {
                    axes.push(axis);
                }
            }
        }
    }
    axes
}

pub(super) fn line_reference_direction(payload: &[u8], class_offset: u64) -> Option<UnitVector3> {
    let class_offset = usize::try_from(class_offset).ok()?;
    let direction_at = |offset: usize| {
        square_sum_unit_direction([
            View::f64_le_at(payload, offset)?,
            View::f64_le_at(payload, offset + 8)?,
            View::f64_le_at(payload, offset + 16)?,
        ])
    };
    let mut directions = Vec::new();
    if payload.get(class_offset + 136..class_offset + 144)
        == Some(&[0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff])
        && payload.get(class_offset + 148..class_offset + 152) == Some(&[0xf8, 0x2a, 0, 0])
    {
        if let Some(direction) = direction_at(class_offset + 200) {
            directions.push(direction);
        }
    }
    if payload.get(class_offset + 144..class_offset + 156)
        == Some(&[
            0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff,
        ])
        && payload.get(class_offset + 160..class_offset + 164) == Some(&[0xf8, 0x2a, 0, 0])
    {
        if let Some(direction) = direction_at(class_offset + 220) {
            directions.push(direction);
        }
    }
    // Both declared layouts are evaluated before selecting the direction so
    // a future overlapping layout cannot win merely by branch order.
    directions.dedup();
    let [direction] = directions.as_slice() else {
        return None;
    };
    Some(*direction)
}

pub(super) fn declared_line_reference_directions(
    payload: &[u8],
    class_offset: u64,
    object_end: usize,
) -> Vec<UnitVector3> {
    const HANDLES: [u8; 8] = [0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff];

    let Ok(class_offset) = usize::try_from(class_offset) else {
        return Vec::new();
    };
    let Some(end) = super::DeclaredEnd::of(object_end, payload.len()).map(super::DeclaredEnd::get)
    else {
        return Vec::new();
    };
    let mut directions = Vec::new();
    if let Some(direction) = line_reference_direction(&payload[..end], u64_from_index(class_offset))
    {
        directions.push(direction);
    }
    let Some(final_handle) = end
        .checked_sub(88)
        .filter(|final_handle| *final_handle >= class_offset)
    else {
        return directions;
    };
    for handle in class_offset..=final_handle {
        if payload.get(handle..handle + HANDLES.len()) != Some(HANDLES.as_slice()) {
            continue;
        }
        let scalar = |relative: usize| {
            let offset = handle.checked_add(relative)?;
            let value = View::f64_le_at(payload, offset)?;
            value.is_finite().then_some(value)
        };
        let direction_at = |relative: usize| {
            square_sum_unit_direction([
                View::f64_le_at(payload, handle.checked_add(relative)?)?,
                View::f64_le_at(payload, handle.checked_add(relative + 8)?)?,
                View::f64_le_at(payload, handle.checked_add(relative + 16)?)?,
            ])
        };
        let addressed = payload.get(handle + 8..handle + 12) == Some(&[0; 4])
            && View::u32_le_at(payload, handle + 12).is_some_and(|address| address != 0);
        let compact_long_form = (payload.get(handle + 88..handle + 104) == Some(&[0; 16])
            && payload.get(handle + 104..handle + 112) == Some(&[1, 0, 0, 0, 1, 0, 0, 0])
            && payload.get(handle + 112..handle + 136) == Some(&[0; 24]))
            || (payload.get(handle + 104..handle + 112) == Some(&[1, 0, 0, 0, 1, 0, 0, 0])
                && payload.get(handle + 112..handle + 124) == Some(&[0; 12]));
        let candidate = if addressed
            && !compact_long_form
            && payload.get(handle + 16..handle + 32) == Some(&[0; 16])
            && (32..88)
                .step_by(8)
                .all(|relative| scalar(relative).is_some())
        {
            direction_at(64)
        } else {
            None
        };
        if let Some(candidate) = candidate {
            if !directions.contains(&candidate) {
                directions.push(candidate);
            }
        }
    }
    directions
}

pub(super) fn linear_pattern_display_directions(
    payload: &[u8],
    object_start: usize,
    object_end: usize,
    names: &[FeatureInputName],
    expected_spacing_m: [Option<f64>; 2],
) -> Vec<UnitVector3> {
    const VALUE_OFFSET: usize = 32;
    const DIRECTION_OFFSET: usize = 161;
    const LENGTH_TOLERANCE_M: f64 = 1e-8;

    let Some(end) = super::DeclaredEnd::of(object_end, payload.len()).map(super::DeclaredEnd::get)
    else {
        return Vec::new();
    };
    ["D3", "D4"]
        .into_iter()
        .zip(expected_spacing_m)
        .filter_map(|(dimension_name, expected)| {
            let expected = expected?;
            let mut records = names.iter().filter(|name| {
                name.object_id == Some(ObjectId::Absent)
                    && name.value == dimension_name
                    && (u64_from_index(object_start)..u64_from_index(end)).contains(&name.offset)
            });
            let name = records.next()?;
            if records.next().is_some() {
                return None;
            }
            let offset = usize::try_from(name.offset).ok()?;
            let value_offset = offset.checked_add(VALUE_OFFSET)?;
            let direction_offset = offset.checked_add(DIRECTION_OFFSET)?;
            if direction_offset.checked_add(24)? > end {
                return None;
            }
            let stored_spacing = View::f64_le_at(payload, value_offset)?;
            if !stored_spacing.is_finite()
                || stored_spacing <= 0.0
                || (stored_spacing - expected).abs() > LENGTH_TOLERANCE_M
            {
                return None;
            }
            square_sum_unit_direction([
                View::f64_le_at(payload, direction_offset)?,
                View::f64_le_at(payload, direction_offset.checked_add(8)?)?,
                View::f64_le_at(payload, direction_offset.checked_add(16)?)?,
            ])
        })
        .collect()
}

/// The run of a linear pattern whose count and spacing its typed dimension
/// objects name: each the name of a dimension and its value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TypedRun<'a> {
    pub(crate) count: (&'a str, u32),
    pub(crate) spacing: (&'a str, PositiveLength),
}

pub(super) fn typed_linear_pattern_dimensions<'a>(
    feature: &'a crate::records::Feature,
    lane: &FeatureInputLane,
    object_start: usize,
    object_end: usize,
) -> Option<TypedRun<'a>> {
    let parameter = |class_name: &str| {
        let mut classes = lane.classes.iter().filter(|class| {
            class.name == class_name
                && (u64_from_index(object_start)..u64_from_index(object_end))
                    .contains(&class.offset)
        });
        let class = classes.next().filter(|_| classes.next().is_none())?;
        let class_offset = usize::try_from(class.offset).ok()?;
        let name_end = class_offset.checked_add(128)?.min(object_end);
        let mut names = lane.names.iter().filter(|name| {
            name.object_id == Some(ObjectId::Absent)
                && (u64_from_index(class_offset)..u64_from_index(name_end)).contains(&name.offset)
                && feature.parameters.contains_key(name.value.as_str())
        });
        let name = names.next().filter(|_| names.next().is_none())?;
        feature.parameters.get_key_value(name.value.as_str())
    };
    let (count, text) = parameter("moNumberDim_c")?;
    let count = (
        count.as_str(),
        text.trim().parse::<u32>().ok().filter(|count| *count > 0)?,
    );
    let (spacing, text) = parameter("ParallelPlaneDistanceDim_c")?;
    let spacing = (
        spacing.as_str(),
        crate::history::literals::parse_positive_dimension_length_mm(text)?,
    );
    Some(TypedRun { count, spacing })
}

#[cfg(test)]
pub(super) fn compact_line_reference_direction(
    payload: &[u8],
    object_start: usize,
    object_end: usize,
    excluded_handles: &[usize],
) -> Option<UnitVector3> {
    let directions =
        compact_line_reference_directions(payload, object_start, object_end, excluded_handles);
    let [direction] = directions.as_slice() else {
        return None;
    };
    Some(*direction)
}

pub(super) fn compact_line_reference_directions(
    payload: &[u8],
    object_start: usize,
    object_end: usize,
    excluded_handles: &[usize],
) -> Vec<UnitVector3> {
    const HANDLES: [u8; 8] = [0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff];
    let Some(end) = super::DeclaredEnd::of(object_end, payload.len()).map(super::DeclaredEnd::get)
    else {
        return Vec::new();
    };
    let Some(final_handle) = end.checked_sub(80).filter(|end| *end >= object_start) else {
        return Vec::new();
    };
    let mut unique_directions = Vec::new();
    for handle in object_start..=final_handle {
        if excluded_handles.contains(&handle) {
            continue;
        }
        let Some(record) = payload.get(handle..end) else {
            continue;
        };
        let Some(address) = View::u32_le_at(record, 12) else {
            continue;
        };
        if record[..8] != HANDLES || record[8..12] != [0; 4] {
            continue;
        }
        let direction_at = |offset: usize| {
            square_sum_unit_direction([
                View::f64_le_at(record, offset)?,
                View::f64_le_at(record, offset + 8)?,
                View::f64_le_at(record, offset + 16)?,
            ])
        };
        let mut directions = Vec::new();
        let tagged_token = |offset: usize| {
            record
                .get(offset..offset + 2)
                .and_then(|bytes| View::u16_le_at(bytes, 0))
                .is_some_and(is_class_token)
        };
        if address == 0 {
            let unshifted_termination = record.get(88..104) == Some(&[0; 16])
                && record.get(104..112) == Some(&[1, 0, 0, 0, 1, 0, 0, 0])
                && record.get(112..136) == Some(&[0; 24]);
            if record.get(16..32) == Some(&[0; 16]) && unshifted_termination {
                directions.extend(direction_at(64));
            }
            let terminated =
                record.get(80..84) == Some(&[0; 4]) && (tagged_token(84) || record.len() == 84);
            if record.get(16..24) == Some(&[0; 8]) && terminated {
                directions.extend(direction_at(56));
            }
            directions.dedup();
            if directions.len() == 1 {
                let candidate = directions[0];
                if !unique_directions.contains(&candidate) {
                    unique_directions.push(candidate);
                }
            }
            continue;
        }
        let shifted_nine_scalar_trailer = record.get(96..104) == Some(&[1, 0, 0, 0, 1, 0, 0, 0])
            && record.get(104..116) == Some(&[0; 12])
            && tagged_token(116)
            && record.get(118..134) == Some(&[0; 16])
            && record.get(134..136) == Some(&[0xff; 2]);
        if record.get(16..24) == Some(&[0; 8]) && shifted_nine_scalar_trailer {
            if let Some(direction) = direction_at(72) {
                directions.push(direction);
            }
        }
        let shifted_seven_scalar_trailer = (record.get(80..116) == Some(&[0; 36])
            && tagged_token(116)
            && record.get(118..134) == Some(&[0; 16])
            && record.get(134..136) == Some(&[0xff; 2]))
            || (record.get(80..88) == Some(&[0; 8])
                && record
                    .get(88..96)
                    .and_then(|bytes| {
                        Some([View::u32_le_at(bytes, 0)?, View::u32_le_at(bytes, 4)?])
                    })
                    .is_some_and(|values| values.into_iter().all(|value| value != 0)));
        if record.get(16..24) == Some(&[0; 8]) && shifted_seven_scalar_trailer {
            if let Some(direction) = direction_at(56) {
                directions.push(direction);
            }
        }
        let tagged_trailer = record.get(88..104) == Some(&[0; 16])
            && ((record.get(104..124) == Some(&[0; 20])
                && tagged_token(124)
                && record.get(126..142) == Some(&[0; 16])
                && record.get(142..144) == Some(&[0xff; 2]))
                || (record.get(104..112) == Some(&[1, 0, 0, 0, 1, 0, 0, 0])
                    && record.get(112..122) == Some(&[0; 10])
                    && tagged_token(122)
                    && record.get(124..140) == Some(&[0; 16])
                    && record.get(140..142) == Some(&[0xff; 2]))
                || (record.get(104..112) == Some(&[1, 0, 0, 0, 1, 0, 0, 0])
                    && record.get(112..124) == Some(&[0; 12])
                    && tagged_token(124)
                    && record.get(126..142) == Some(&[0; 16])
                    && record.get(142..144) == Some(&[0xff; 2])));
        if directions.is_empty() && record.get(16..32) == Some(&[0; 16]) && tagged_trailer {
            if let Some(direction) = direction_at(64) {
                directions.push(direction);
            }
        }
        let seven_scalar_trailer = record.get(88..96).is_some_and(|bytes| bytes != [0; 8])
            || (record.get(88..122) == Some(&[0; 34])
                && tagged_token(122)
                && record.get(124..140) == Some(&[0; 16])
                && record.get(140..142) == Some(&[0xff; 2]))
            || (record.get(88..102) == Some(&[0; 14])
                && record.get(102..110) == Some(&[1, 0, 0, 0, 1, 0, 0, 0])
                && record.get(110..122) == Some(&[0; 12])
                && tagged_token(122)
                && record.get(124..140) == Some(&[0; 16])
                && record.get(140..142) == Some(&[0xff; 2]));
        if directions.is_empty() && record.get(16..32) == Some(&[0; 16]) && seven_scalar_trailer {
            if let Some(direction) = direction_at(64) {
                directions.push(direction);
            }
        }
        if directions.is_empty()
            && record.get(16..32) == Some(&[0; 16])
            && record.get(88..104) == Some(&[0; 16])
            && record.get(104..112) == Some(&[1, 0, 0, 0, 1, 0, 0, 0])
            && record.get(112..136) == Some(&[0; 24])
        {
            if let Some(direction) = direction_at(64) {
                directions.push(direction);
            }
        }
        if directions.is_empty()
            && record.get(16..32) == Some(&[0; 16])
            && record.get(104..112) == Some(&[1, 0, 0, 0, 1, 0, 0, 0])
            && (record.get(112..128) == Some(&[0; 16])
                || record.get(112..126).is_some_and(|tail| {
                    tail[..12] == [0; 12] && View::u16_le_at(tail, 12).is_some_and(is_class_token)
                }))
        {
            if let Some(direction) = direction_at(80) {
                directions.push(direction);
            }
        }
        // The final branch is the legacy unshifted fallback.  It is only a
        // candidate when no addressed layout matched; otherwise its
        // overlapping scalar window would manufacture a second width.
        if directions.is_empty() && record.get(16..24) == Some(&[0; 8]) {
            if record.get(80..88) == Some(&[0; 8]) {
                let candidates = [direction_at(64), direction_at(72)]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>();
                let mut distinct = Vec::new();
                for candidate in candidates {
                    if !distinct.contains(&candidate) {
                        distinct.push(candidate);
                    }
                }
                if let [direction] = distinct.as_slice() {
                    directions.push(*direction);
                }
            } else {
                directions.extend(direction_at(56));
            }
        }
        // A record is usable only when every matching layout agrees.  Never
        // let the order of the recognizers choose between distinct vectors.
        directions.dedup();
        if directions.len() == 1 {
            let candidate = directions[0];
            if !unique_directions.contains(&candidate) {
                unique_directions.push(candidate);
            }
        }
    }
    unique_directions
}

fn revolution_line_reference_inputs(
    payload: &[u8],
    object_start: usize,
    object_end: usize,
    profile_sources: &HashSet<u32>,
) -> Option<(
    u32,
    cadmpeg_ir::features::geometry::FinitePoint3,
    UnitVector3,
)> {
    const HANDLE: [u8; 4] = [0xc7, 0xcf, 0xff, 0xff];

    let search_end = super::DeclaredEnd::of(object_end, payload.len())?;
    let search_end = search_end.get();
    let scalar = |offset: usize| {
        let value = View::f64_le_at(payload, offset)?;
        (value.is_finite() && value.abs() <= 1.0e6).then_some(value)
    };
    let source_cell = |offset: usize| {
        let source = View::u32_le_at(payload, offset)?;
        let identity = View::u32_le_at(payload, offset + 4)?;
        let token = View::u16_le_at(payload, offset + 8)?;
        (profile_sources.contains(&source)
            && identity != 0
            && is_class_token(token)
            && payload.get(offset + 12..offset + 16) == Some(&[0xff; 4]))
        .then_some(source)
    };
    let axis_record = |frame: usize, scalar_count: usize| {
        let record_end = frame.checked_add(scalar_count.checked_mul(8)?)?;
        let tail = record_end.checked_sub(record_tail::ZERO)?;
        if tail < frame {
            return None;
        }
        for offset in (frame..tail).step_by(8) {
            scalar(offset)?;
        }
        line_reference_tail_axis(payload, tail)
    };
    let next_boundary_after_zeros = |record_end: usize, maximum_padding: usize| {
        (record_end..=record_end + maximum_padding).find(|offset| {
            payload.get(record_end..*offset).is_some_and(|padding| {
                padding.iter().all(|byte| *byte == 0)
                    && (payload.get(*offset..*offset + 4) == Some(CLASS_MARKER)
                        || View::u16_le_at(payload, *offset).is_some_and(is_class_token))
            })
        })
    };
    let longest_terminated = |frame: usize, scalar_counts: &[usize]| {
        scalar_counts.iter().rev().find_map(|&scalar_count| {
            next_boundary_after_zeros(frame + scalar_count * 8, 24)?;
            Some((scalar_count, axis_record(frame, scalar_count)?))
        })
    };
    let scan_end = search_end.checked_sub(64)?;
    let mut candidates = Vec::new();
    for handle_start in object_start..scan_end {
        if payload.get(handle_start..handle_start + 4) != Some(HANDLE.as_slice()) {
            continue;
        }
        if handle_start >= object_start + 44
            && payload.get(handle_start + 4..handle_start + 8) == Some(HANDLE.as_slice())
            && payload.get(handle_start - 28..handle_start - 24) == Some(&1u32.to_le_bytes())
            && payload.get(handle_start - 24..handle_start - 20) == Some(&1u32.to_le_bytes())
            && payload.get(handle_start - 20..handle_start - 16) == Some(&[0; 4])
            && payload.get(handle_start - 12..handle_start) == Some(&[0; 12])
            && View::u32_le_at(payload, handle_start - 16).is_some_and(|address| address != 0)
            && payload.get(handle_start + 8..handle_start + 24) == Some(&[0; 16])
        {
            let source_offset = handle_start - 44;
            if let Some(source) = source_cell(source_offset) {
                let handles_end = handle_start + 8;
                let frame_gap = 16;
                let frame = handles_end + frame_gap;
                if let Some((scalar_count, (origin, direction))) = longest_terminated(frame, &[7]) {
                    candidates.push((handle_start, scalar_count, (source, origin, direction)));
                }
            }
        }
        if handle_start >= object_start + 48
            && payload.get(handle_start + 4..handle_start + 8) == Some(HANDLE.as_slice())
            && payload.get(handle_start + 8..handle_start + 12) == Some(HANDLE.as_slice())
            && payload.get(handle_start - 32..handle_start - 28) == Some(&[0; 4])
            && View::u32_le_at(payload, handle_start - 28).is_some_and(|variant| variant != 0)
            && payload.get(handle_start - 24..handle_start - 20) == Some(&1u32.to_le_bytes())
            && payload.get(handle_start - 20..handle_start - 16) == Some(&[0; 4])
            && View::u32_le_at(payload, handle_start - 16).is_some_and(|address| address != 0)
            && payload.get(handle_start - 12..handle_start) == Some(&[0; 12])
        {
            let source_offset = handle_start - 48;
            if let Some(source) = source_cell(source_offset) {
                let handles_end = handle_start + 12;
                let compact_frame = handles_end + 4;
                if payload.get(handles_end..handles_end + 4) == Some(&[0; 4])
                    && payload.get(handles_end + 4..handles_end + 12) == Some(&[0; 8])
                {
                    if let Some((scalar_count, axis)) = longest_terminated(compact_frame, &[10]) {
                        candidates.push((handle_start, scalar_count, (source, axis.0, axis.1)));
                    }
                }
                let addressed_frame = handles_end + 24;
                let addressed_end = addressed_frame + 8 * 8;
                if payload.get(handles_end..handles_end + 4) == Some(&[0; 4])
                    && View::u32_le_at(payload, handles_end + 4).is_some_and(|address| address != 0)
                    && payload.get(handles_end + 8..handles_end + 20) == Some(&[0; 12])
                    && payload.get(handles_end + 20..handles_end + 24) == Some(&[0xff; 4])
                    && next_boundary_after_zeros(addressed_end, 24).is_some()
                {
                    if let Some(axis) = axis_record(addressed_frame, 8) {
                        candidates.push((handle_start, 8, (source, axis.0, axis.1)));
                    }
                }
            }
        }
        if handle_start >= object_start + 48
            && payload.get(handle_start + 4..handle_start + 8) == Some(HANDLE.as_slice())
            && payload.get(handle_start - 32..handle_start - 28) == Some(&[0; 4])
            && View::u32_le_at(payload, handle_start - 28).is_some_and(|variant| variant != 0)
            && payload.get(handle_start - 24..handle_start - 20) == Some(&1u32.to_le_bytes())
            && payload.get(handle_start - 20..handle_start - 16) == Some(&[0; 4])
            && View::u32_le_at(payload, handle_start - 16).is_some_and(|address| address != 0)
            && payload.get(handle_start - 12..handle_start) == Some(&[0; 12])
        {
            let source_offset = handle_start - 48;
            let frame = handle_start + 8;
            if let Some(source) = source_cell(source_offset) {
                if payload.get(frame..frame + 8) == Some(&[0; 8]) {
                    if let Some((scalar_count, axis)) = longest_terminated(frame, &[10]) {
                        candidates.push((handle_start, scalar_count, (source, axis.0, axis.1)));
                    }
                }
            }
        }
        if handle_start >= object_start + 44
            && payload.get(handle_start + 4..handle_start + 8) == Some(HANDLE.as_slice())
            && View::u32_le_at(payload, handle_start - 28).is_some_and(|variant| variant != 0)
            && payload.get(handle_start - 24..handle_start - 20) == Some(&1u32.to_le_bytes())
            && payload.get(handle_start - 20..handle_start - 16) == Some(&[0; 4])
            && View::u32_le_at(payload, handle_start - 16).is_some_and(|address| address != 0)
            && payload.get(handle_start - 12..handle_start) == Some(&[0; 12])
            && payload.get(handle_start + 8..handle_start + 12) == Some(&[0; 4])
            && View::u32_le_at(payload, handle_start + 12).is_some_and(|address| address != 0)
            && payload.get(handle_start + 16..handle_start + 24) == Some(&[0; 8])
            && payload
                .get(handle_start + 80..handle_start + 80 + nested_end::LEN)
                .is_some_and(|record_end| {
                    record_end[nested_end::ZERO..nested_end::SELECTOR] == nested_end::ZERO_VALUE
                        && record_end[nested_end::SELECTOR] != 0
                })
        {
            let source_offset = handle_start - 44;
            if let (Some(source), Some(axis)) = (
                source_cell(source_offset),
                axis_record(handle_start + 24, 7),
            ) {
                candidates.push((handle_start, 7, (source, axis.0, axis.1)));
                continue;
            }
        }
        if handle_start >= object_start + 48
            && payload.get(handle_start - 32..handle_start - 28) == Some(&[0; 4])
            && payload.get(handle_start - 28..handle_start - 24) == Some(&1u32.to_le_bytes())
            && payload.get(handle_start - 24..handle_start - 20) == Some(&1u32.to_le_bytes())
            && payload.get(handle_start - 20..handle_start - 16) == Some(&[0; 4])
            && View::u32_le_at(payload, handle_start - 16).is_some_and(|address| address != 0)
            && payload.get(handle_start - 12..handle_start) == Some(&[0; 12])
        {
            let source_offset = handle_start - 48;
            if let Some(source) = source_cell(source_offset) {
                let two_handles = payload.get(handle_start + 4..handle_start + 8)
                    == Some(HANDLE.as_slice())
                    && payload.get(handle_start + 8..handle_start + 12) == Some(&[0; 4])
                    && View::u32_le_at(payload, handle_start + 12)
                        .is_some_and(|address| address != 0);
                let three_handles = payload.get(handle_start + 4..handle_start + 8)
                    == Some(HANDLE.as_slice())
                    && payload.get(handle_start + 8..handle_start + 12) == Some(HANDLE.as_slice())
                    && payload.get(handle_start + 12..handle_start + 16) == Some(&[0; 4])
                    && View::u32_le_at(payload, handle_start + 16)
                        .is_some_and(|address| address != 0)
                    && payload.get(handle_start + 20..handle_start + 24) == Some(&[0; 4]);
                let layout: Option<(usize, &[usize])> = if two_handles {
                    Some((handle_start + 16, &[8, 9]))
                } else if three_handles {
                    Some((handle_start + 24, &[9]))
                } else {
                    None
                };
                if let Some((frame, scalar_counts)) = layout {
                    if let Some((scalar_count, axis)) = longest_terminated(frame, scalar_counts) {
                        candidates.push((handle_start, scalar_count, (source, axis.0, axis.1)));
                        continue;
                    }
                }
            }
        }
        if handle_start >= object_start + 4
            && payload.get(handle_start - 4..handle_start) == Some(HANDLE.as_slice())
        {
            continue;
        }
        for handle_count in [2usize, 3] {
            let handles_end = handle_start.checked_add(handle_count * HANDLE.len())?;
            if (0..handle_count).any(|index| {
                let offset = handle_start + index * HANDLE.len();
                payload.get(offset..offset + HANDLE.len()) != Some(HANDLE.as_slice())
            }) || payload.get(handles_end..handles_end + 4) != Some(&[0; 4])
            {
                continue;
            }
            let address = View::u32_le_at(payload, handles_end + 4)?;
            if address == 0 {
                continue;
            }
            let mut unique_source = None;
            let mut conflicting_source = false;
            let Some(source_end) = handle_start.checked_sub(15) else {
                continue;
            };
            for offset in object_start..source_end {
                if let Some(source) = source_cell(offset) {
                    if unique_source.is_some_and(|known| known != source) {
                        conflicting_source = true;
                        break;
                    }
                    unique_source = Some(source);
                }
            }
            let Some(source) = unique_source.filter(|_| !conflicting_source) else {
                continue;
            };
            for frame_gap in [0usize, 4, 8] {
                if payload
                    .get(handles_end + 8..handles_end + 8 + frame_gap)
                    .is_none_or(|bytes| bytes.iter().any(|byte| *byte != 0))
                {
                    continue;
                }
                let frame = handles_end + 8 + frame_gap;
                for scalar_count in [7usize, 8, 9] {
                    let record_end = frame + scalar_count * 8;
                    let Some(next_record) = (record_end..=record_end + 24).find(|offset| {
                        payload.get(*offset..*offset + 4) == Some(CLASS_MARKER)
                            || View::u16_le_at(payload, *offset).is_some_and(is_class_token)
                    }) else {
                        continue;
                    };
                    if payload
                        .get(record_end..next_record)
                        .is_some_and(|bytes| bytes.iter().any(|byte| *byte != 0))
                    {
                        continue;
                    }
                    let Some((origin, direction)) = axis_record(frame, scalar_count) else {
                        continue;
                    };
                    let candidate = (source, origin, direction);
                    let ranked = (handle_start, scalar_count, candidate);
                    if !candidates.contains(&ranked) {
                        candidates.push(ranked);
                    }
                }
            }
        }
    }
    let mut ranks = HashMap::<usize, usize>::new();
    for (handle, rank, _) in &candidates {
        if let Some(current) = ranks.get_mut(handle) {
            *current = (*current).max(*rank);
        } else {
            ranks.insert(*handle, *rank);
        }
    }
    let mut selected = Vec::new();
    for (handle, rank, candidate) in candidates {
        if ranks.get(&handle) == Some(&rank) {
            selected.push(candidate);
        }
    }
    let mut candidates = selected;
    candidates.sort_by(|left, right| {
        (
            left.0,
            [
                left.1.x.to_bits(),
                left.1.y.to_bits(),
                left.1.z.to_bits(),
                left.2.as_raw().x.to_bits(),
                left.2.as_raw().y.to_bits(),
                left.2.as_raw().z.to_bits(),
            ],
        )
            .cmp(&(
                right.0,
                [
                    right.1.x.to_bits(),
                    right.1.y.to_bits(),
                    right.1.z.to_bits(),
                    right.2.as_raw().x.to_bits(),
                    right.2.as_raw().y.to_bits(),
                    right.2.as_raw().z.to_bits(),
                ],
            ))
    });
    candidates.dedup();
    let [candidate] = candidates.as_slice() else {
        return None;
    };
    Some(*candidate)
}

pub(super) fn temporary_axis_reference(
    payload: &[u8],
    object_start: usize,
    object_end: usize,
) -> Option<(cadmpeg_ir::features::geometry::FinitePoint3, UnitVector3)> {
    const NATIVE_TO_IR: f64 = 1000.0;

    let end = super::DeclaredEnd::of(object_end, payload.len())?.get();
    let last_declaration = end.checked_sub(temporary_axis::LEN)?;
    let mut candidates = (object_start..=last_declaration).filter_map(|declaration| {
        if payload.get(
            declaration + temporary_axis::CLASS_MARKER
                ..declaration
                    + temporary_axis::CLASS_MARKER
                    + temporary_axis::CLASS_MARKER_VALUE.len(),
        ) != Some(&temporary_axis::CLASS_MARKER_VALUE)
            || View::u16_le_at(payload, declaration + temporary_axis::NAME_LENGTH)
                != Some(temporary_axis::NAME_LENGTH_VALUE)
            || payload.get(
                declaration + temporary_axis::NAME
                    ..declaration + temporary_axis::NAME + temporary_axis::NAME_VALUE.len(),
            ) != Some(&temporary_axis::NAME_VALUE)
            || payload.get(
                declaration + temporary_axis::HANDLES
                    ..declaration + temporary_axis::HANDLES + temporary_axis::HANDLES_VALUE.len(),
            ) != Some(&temporary_axis::HANDLES_VALUE)
            || payload.get(
                declaration + temporary_axis::ZERO_BEFORE_ADDRESS
                    ..declaration
                        + temporary_axis::ZERO_BEFORE_ADDRESS
                        + temporary_axis::ZERO_BEFORE_ADDRESS_VALUE.len(),
            ) != Some(&temporary_axis::ZERO_BEFORE_ADDRESS_VALUE)
        {
            return None;
        }
        let mut frame = [0.0; 9];
        for (index, scalar) in frame.iter_mut().enumerate() {
            let offset = declaration + temporary_axis::AXIS_FRAME + index * 8;
            let value = View::f64_le_at(payload, offset)?;
            if !value.is_finite() || value.abs() > 1.0e6 {
                return None;
            }
            *scalar = value;
        }
        let origin = cadmpeg_ir::features::geometry::FinitePoint3::new(Point3::new(
            frame[3] * NATIVE_TO_IR,
            frame[4] * NATIVE_TO_IR,
            frame[5] * NATIVE_TO_IR,
        ))?;
        let direction = square_sum_unit_direction([frame[6], frame[7], frame[8]])?;
        let tail = payload.get(declaration + temporary_axis::LEN..end)?;
        let compact = tail.get(axis_compact_end::ZERO..axis_compact_end::PROLOGUE)
            == Some(axis_compact_end::ZERO_VALUE.as_slice())
            && tail.get(axis_compact_end::PROLOGUE..axis_compact_end::LEN)
                == Some(axis_compact_end::PROLOGUE_VALUE.as_slice());
        let declared = (|| {
            if tail.get(axis_declared_end::ZERO..axis_declared_end::CLASS_MARKER)
                != Some(axis_declared_end::ZERO_VALUE.as_slice())
                || tail.get(axis_declared_end::CLASS_MARKER..axis_declared_end::NAME_LENGTH)
                    != Some(axis_declared_end::CLASS_MARKER_VALUE.as_slice())
            {
                return None;
            }
            let length = usize::from(View::u16_le_at(tail, axis_declared_end::NAME_LENGTH)?);
            let name =
                tail.get(axis_declared_end::LEN..axis_declared_end::LEN.checked_add(length)?)?;
            (!name.is_empty()
                && name
                    .iter()
                    .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_'))
            .then_some(())
        })()
        .is_some();
        (compact != declared).then_some((origin, direction))
    });
    let first = candidates.next()?;
    candidates
        .all(|candidate| candidate == first)
        .then_some(first)
}

/// What the objects of a revolution record state, where every lane that
/// holds it agrees.
#[derive(Clone, Default)]
pub(crate) struct RevolutionInput {
    /// The source id of the profile.
    pub(crate) profile: Option<u32>,
    /// The axis, whose direction is the one the record stores.
    pub(crate) axis: Option<AxisValue>,
    /// The turn sense of a revolution whose axis is read.
    pub(crate) sense: Option<TurnSense>,
    tails: Tails,
}

/// The `moLineRef_w` records of a revolution whose words before the scalar
/// record no branch reads (DI-86).
#[derive(Clone, Default, PartialEq)]
enum Tails {
    #[default]
    Absent,
    /// The axis is taken from the tail of one.
    Taken,
    /// Their tails state different axes.
    Untaken,
}

impl RevolutionInput {
    /// State what `base` states where this input does not.
    pub(crate) fn inherit(&mut self, base: &Self) {
        self.profile = self.profile.or(base.profile);
        if self.axis.is_none() {
            self.axis.clone_from(&base.axis);
            self.sense = base.sense;
        }
    }

    /// The axis, about whose direction the revolution turns.
    pub(crate) fn turned_axis(&self) -> Option<AxisValue> {
        let AxisValue { origin, direction } = self.axis.as_ref()?;
        let turned = |value: f64| match self.sense {
            Some(TurnSense::Reversed) => 0.0 - value,
            Some(TurnSense::Stored) | None => value,
        };
        let stored = direction.as_raw();
        let direction = UnitVector3::new(Vector3::new(
            turned(stored.x),
            turned(stored.y),
            turned(stored.z),
        ))?;
        Some(AxisValue {
            origin: *origin,
            direction,
        })
    }
}

/// What the lanes state of the revolutions of `histories`.
pub(crate) struct RevolutionInputs<'a> {
    /// The source id of each profile whose record states none, by record id.
    pub(crate) sources: HashMap<&'a str, u32>,
    /// What the objects of each revolution state, by record id.
    pub(crate) inputs: HashMap<String, RevolutionInput>,
}

pub(crate) fn revolution_inputs<'a>(
    histories: &'a [crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
) -> RevolutionInputs<'a> {
    let mut name_counts = HashMap::<String, usize>::new();
    for feature in histories.iter().flat_map(|history| &history.features) {
        *name_counts.entry(feature.name.clone()).or_default() += 1;
    }
    let lane_names = lanes
        .iter()
        .map(|lane| FeatureObjectNames::new(&lane.names))
        .collect::<Vec<_>>();
    let mut sources = HashMap::new();
    for feature in histories
        .iter()
        .flat_map(|history| &history.features)
        .filter(|feature| feature.source_id.is_none() && is_profile_feature_object(feature))
    {
        if name_counts.get(feature.name.as_str()) != Some(&1) {
            continue;
        }
        let mut object_ids = Vec::new();
        for names in &lane_names {
            if let Some(id) = names.of(feature).and_then(|name| name.object_id?.value()) {
                object_ids.push(id);
            }
        }
        object_ids.sort_unstable_by(Ord::cmp);
        object_ids.dedup();
        if let [object_id] = object_ids.as_slice() {
            sources.insert(feature.id.as_str(), *object_id);
        }
    }
    let mut profile_sources = Vec::new();
    let mut profile_source_owner = HashMap::<String, usize>::new();
    for (history_index, history) in histories.iter().enumerate() {
        let mut known = HashSet::new();
        for feature in history
            .features
            .iter()
            .filter(|feature| is_profile_feature_object(feature))
        {
            known.extend(feature.source_value());
            known.extend(
                lane_names
                    .iter()
                    .filter_map(|names| names.of(feature)?.object_id?.value()),
            );
        }
        profile_sources.push(known);
        for feature in &history.features {
            profile_source_owner.insert(feature.id.clone(), history_index);
        }
    }
    let mut profiles = HashMap::<String, Vec<Option<u32>>>::new();
    let mut inputs = HashMap::<
        String,
        Vec<Option<(cadmpeg_ir::features::geometry::FinitePoint3, UnitVector3)>>,
    >::new();
    let mut senses = HashMap::<String, Vec<Option<TurnSense>>>::new();
    let mut tail_read = HashSet::<String>::new();
    let mut tail_conflict = HashSet::<String>::new();
    for (lane, names) in lanes.iter().zip(&lane_names) {
        for history in histories {
            let mut objects = Vec::new();
            for feature in &history.features {
                if let Some(name) = names.of(feature) {
                    objects.push((name.offset, feature));
                }
            }
            objects.sort_unstable_by_key(|(left, _)| *left);
            for (index, &(start, feature)) in objects.iter().enumerate() {
                if !matches!(
                    feature.input_class.as_deref(),
                    Some("moRevolution_c" | "moRevCut_c")
                ) {
                    continue;
                }
                let immediate_profile = index
                    .checked_sub(1)
                    .and_then(|index| objects.get(index))
                    .map(|(_, feature)| *feature)
                    .filter(|feature| is_profile_feature_object(feature))
                    .and_then(|feature| names.of(feature)?.object_id?.value());
                let Some(known_profiles) = profile_source_owner
                    .get(feature.id.as_str())
                    .and_then(|owner| profile_sources.get(*owner))
                else {
                    continue;
                };
                let Some(start) = usize::try_from(start).ok() else {
                    continue;
                };
                let end = objects
                    .get(index + 1)
                    .and_then(|(offset, _)| usize::try_from(*offset).ok())
                    .unwrap_or(lane.native_payload.len());
                let line_reference = revolution_line_reference_inputs(
                    &lane.native_payload,
                    start,
                    end,
                    known_profiles,
                );
                let tail_axes = if line_reference.is_none() {
                    line_reference_tail_axes(&lane.native_payload, start, end)
                } else {
                    Vec::new()
                };
                let placed_axis = match (line_reference, tail_axes.as_slice()) {
                    (Some((_, origin, direction)), _) => Some((origin, direction)),
                    (None, []) => temporary_axis_reference(&lane.native_payload, start, end),
                    (None, [axis]) => {
                        tail_read.insert(feature.id.clone());
                        Some(*axis)
                    }
                    (None, _) => {
                        tail_conflict.insert(feature.id.clone());
                        temporary_axis_reference(&lane.native_payload, start, end)
                    }
                };
                profiles
                    .entry(feature.id.clone())
                    .or_default()
                    .push(immediate_profile.or_else(|| line_reference.map(|input| input.0)));
                inputs
                    .entry(feature.id.clone())
                    .or_default()
                    .push(placed_axis);
                senses
                    .entry(feature.id.clone())
                    .or_default()
                    .push(turn_sense(&lane.native_payload, start, end));
            }
        }
    }
    let mut stated = HashMap::new();
    for (id, votes) in inputs {
        let known = profile_source_owner
            .get(&id)
            .and_then(|owner| profile_sources.get(*owner));
        let axis = agreed(&votes);
        stated.insert(
            id.clone(),
            RevolutionInput {
                profile: profiles
                    .get(&id)
                    .and_then(|votes| agreed(votes))
                    .filter(|profile| known.is_some_and(|known| known.contains(profile))),
                axis: axis.map(|(origin, direction)| AxisValue { origin, direction }),
                sense: axis.and_then(|_| agreed(senses.get(&id)?)),
                tails: if axis.is_some() && tail_read.contains(&id) {
                    Tails::Taken
                } else if tail_read.contains(&id) || tail_conflict.contains(&id) {
                    Tails::Untaken
                } else {
                    Tails::Absent
                },
            },
        );
    }
    RevolutionInputs {
        sources,
        inputs: stated,
    }
}

/// The value that every one of `votes` states.
fn agreed<T: Copy + PartialEq>(votes: &[Option<T>]) -> Option<T> {
    let first = (*votes.first()?)?;
    votes
        .iter()
        .all(|vote| *vote == Some(first))
        .then_some(first)
}

/// Add profile ownership and placed axes carried by revolution reference
/// records, and name the revolutions whose record words before the scalar
/// record no branch reads (DI-86).
pub(crate) fn enrich_history_revolution_inputs(
    histories: &mut [crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let RevolutionInputs { sources, inputs } = revolution_inputs(histories, lanes);
    let sources = sources
        .into_iter()
        .map(|(id, source)| (id.to_owned(), source))
        .collect::<HashMap<_, _>>();
    let mut noted = HashSet::new();
    let mut taken = crate::loss::NamedCount::default();
    let mut untaken = crate::loss::NamedCount::default();
    for feature in histories
        .iter_mut()
        .flat_map(|history| &mut history.features)
    {
        if let Some(source) = sources.get(&feature.id) {
            feature.source_id = FeatureSource::from_value(*source);
        }
        let Some(input) = inputs.get(&feature.id) else {
            continue;
        };
        if let Some(profile) = input.profile {
            if !feature.properties.contains_key("Profile") {
                feature.properties.insert(
                    cadmpeg_core::nonblank_literal!("Profile"),
                    profile.to_string(),
                );
            }
        }
        if feature.states_any(&crate::records::REVOLUTION_AXIS_PROPERTIES) {
            continue;
        }
        if input.tails != Tails::Absent && noted.insert(feature.id.clone()) {
            if input.tails == Tails::Taken {
                taken.push(&feature.name);
            } else {
                untaken.push(&feature.name);
            }
        }
        if let Some(AxisValue { origin, direction }) = input.turned_axis() {
            if let Some(sense) = input.sense {
                feature.properties.insert(
                    cadmpeg_core::nonblank_literal!("TurnSense"),
                    sense.property().into(),
                );
            }
            let (origin, direction) = (origin.get(), direction.as_raw());
            feature.properties.insert(
                cadmpeg_core::nonblank_literal!("AxisOrigin"),
                format!("{}mm,{}mm,{}mm", origin.x, origin.y, origin.z),
            );
            feature.properties.insert(
                cadmpeg_core::nonblank_literal!("AxisDirection"),
                format!("{},{},{}", direction.x, direction.y, direction.z),
            );
        }
    }
    let code = crate::loss::SldprtLossCode::FeatureRevolveAxisRecordPrefixUnread;
    let mut notes = Vec::new();
    if !taken.is_empty() {
        notes.push(code.note(format!(
            "{} revolution(s) take their axis from the tail of an `moLineRef_w` record \
             whose words before the scalar record are not read (sldprt-open-items.md \
             DI-86): {taken}.",
            taken.count(),
        )));
    }
    if !untaken.is_empty() {
        notes.push(code.note(format!(
            "{} revolution(s) hold `moLineRef_w` records whose words before the scalar \
             record are not read and whose tails state different axes; the axis is not \
             taken from them and comes from the temporary-axis record or the profile \
             sketch where either states one (sldprt-open-items.md DI-86): {untaken}.",
            untaken.count(),
        )));
    }
    notes
}

/// Bind revolution axes from profile records or complete coaxial generated
/// geometry.
pub(crate) fn bind_profile_revolution_axes(
    model_features: &mut [cadmpeg_ir::features::Feature],
    nodes: &[Node],
    histories: &[crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
    sketches: &[Sketch],
    surfaces: &[Surface],
) {
    let native_by_id = crate::records::HistoryFeatures::new(histories);
    let mut model_by_id = HashMap::new();
    for (index, feature) in model_features.iter().enumerate() {
        model_by_id.insert(&feature.id, index);
    }
    let mut sketch_by_id = HashMap::new();
    for sketch in sketches {
        sketch_by_id.insert(&sketch.id, sketch);
    }
    let mut assignments = Vec::<(usize, cadmpeg_ir::features::revolve::RevolutionAxis)>::new();

    for (feature_index, feature) in model_features.iter().enumerate() {
        let FeatureDefinition::Operation(FeatureOperation::Revolve { construction, .. }) =
            feature.evaluation.definition()
        else {
            continue;
        };
        if construction.axis().is_some() {
            continue;
        }
        let Some(profile) = construction.profile() else {
            continue;
        };
        let (profile_native, sketch_id) = match profile {
            PlanarProfileRef::Feature(profile_id) => {
                let Some(&profile_index) = model_by_id.get(profile_id) else {
                    continue;
                };
                let profile_feature = &model_features[profile_index];
                let FeatureDefinition::Operation(FeatureOperation::Sketch {
                    sketch: cadmpeg_ir::features::SketchFeatureBinding::Planar(Some(sketch)),
                }) = profile_feature.evaluation.definition()
                else {
                    continue;
                };
                let Some(native) = profile_feature.native_ref.as_deref() else {
                    continue;
                };
                (native, sketch)
            }
            PlanarProfileRef::Sketch(sketch_id) => {
                let mut owners = model_features.iter().filter(|candidate| {
                    matches!(
                    candidate.evaluation.definition(),
                    FeatureDefinition::Operation(FeatureOperation::Sketch {
                        sketch: cadmpeg_ir::features::SketchFeatureBinding::Planar(Some(candidate)),
                    }) if candidate == sketch_id
                        )
                });
                let Some(owner) = owners.next() else {
                    continue;
                };
                if owners.next().is_some() {
                    continue;
                }
                let Some(native) = owner.native_ref.as_deref() else {
                    continue;
                };
                (native, sketch_id)
            }
            PlanarProfileRef::Generated { .. }
            | PlanarProfileRef::SketchProfiles { .. }
            | PlanarProfileRef::SketchRegions { .. }
            | PlanarProfileRef::SketchEntities { .. }
            | PlanarProfileRef::SketchSelection { .. }
            | PlanarProfileRef::HistoricalFaces { .. }
            | PlanarProfileRef::Unresolved(_)
            | PlanarProfileRef::Native(_)
            | PlanarProfileRef::Faces(_) => continue,
        };
        if !native_by_id
            .get(profile_native)
            .is_some_and(is_profile_feature_object)
        {
            continue;
        }
        let Some(sketch) = sketch_by_id.get(sketch_id).copied() else {
            continue;
        };
        let generated_axis_surfaces = if matches!(
            construction.extent(),
            Some(cadmpeg_ir::features::revolve::RevolveExtent::OneSided {
                termination: cadmpeg_ir::features::extents::AngularTermination::Angle { angle },
            }) if (angle.get().abs() - std::f64::consts::TAU).abs() <= EPS_AXES_BIND_PROFILE_REVOLUTION_AXES_E9
        ) {
            surfaces
        } else {
            &[]
        };
        let Some(frame) = sketch.resolved_placement() else {
            continue;
        };
        let placed = PlacedProfile {
            record: profile_native,
            sketch: sketch_id,
            frame,
            local: local_markers(sketch_id, nodes),
        };
        if let Some(axis) = profile_axis(lanes, &placed, generated_axis_surfaces) {
            assignments.push((
                feature_index,
                cadmpeg_ir::features::revolve::RevolutionAxis {
                    origin: axis.origin,
                    direction: cadmpeg_ir::features::geometry::FeatureDirection3::from(
                        axis.direction,
                    ),
                    reference: None,
                },
            ));
        }
    }

    for (index, axis) in assignments {
        model_features[index].evaluation.edit(|definition, _| {
            if let FeatureDefinition::Operation(FeatureOperation::Revolve {
                construction, ..
            }) = definition
            {
                if construction.axis().is_none() {
                    construction.set_axis(Some(axis));
                }
            }
        });
    }
}

/// The profile of a revolution, as its sketch is placed.
pub(crate) struct PlacedProfile<'a> {
    /// The id of its history record.
    pub(crate) record: &'a str,
    pub(crate) sketch: &'a SketchId,
    pub(crate) frame: Frame,
    /// Whether its marker pairs are sketch coordinates in the frame of the
    /// principal plane that its own component record names.
    pub(crate) local: bool,
}

/// The axis that the records of `profile` in `lanes` give, or that `surfaces`
/// share, where every lane that gives one gives the same.
pub(crate) fn profile_axis<'a>(
    lanes: impl IntoIterator<Item = &'a FeatureInputLane>,
    profile: &PlacedProfile<'_>,
    surfaces: &[Surface],
) -> Option<AxisValue> {
    let mut candidates = lanes
        .into_iter()
        .filter_map(|lane| profile_roster_construction_axis(lane, profile, surfaces));
    let axis = candidates.next()?;
    candidates.all(|other| other == axis).then_some(axis)
}

/// Name the revolutions whose axis lies outside the plane the decoder binds
/// their profile sketch to (open item DI-85). The axis is kept: the stored record is the only
/// axis the revolution states. The plane origin and the axis point are model
/// positions, which coincide within the linear resolution.
pub(crate) fn revolution_axis_off_profile_plane_note<'a>(
    features: &'a [cadmpeg_ir::features::Feature],
    configuration_states: impl IntoIterator<
        Item = (&'a cadmpeg_ir::features::FeatureId, &'a FeatureDefinition),
    >,
    sketches: &[Sketch],
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    let mut by_id = HashMap::new();
    for feature in features {
        by_id.insert(&feature.id, feature);
    }
    let mut sketch_by_id = HashMap::new();
    for sketch in sketches {
        sketch_by_id.insert(&sketch.id, sketch);
    }
    let profile_sketch = |profile: &PlanarProfileRef| {
        let sketch_id = match profile {
            PlanarProfileRef::Sketch(sketch_id) => sketch_id,
            PlanarProfileRef::Feature(profile_id) => {
                let FeatureDefinition::Operation(FeatureOperation::Sketch {
                    sketch: cadmpeg_ir::features::SketchFeatureBinding::Planar(Some(sketch_id)),
                }) = by_id.get(profile_id)?.evaluation.definition()
                else {
                    return None;
                };
                sketch_id
            }
            _ => return None,
        };
        sketch_by_id.get(sketch_id).copied()
    };
    let mut seen = HashSet::new();
    let mut named = crate::loss::NamedCount::default();
    let definitions = features
        .iter()
        .map(|feature| (&feature.id, feature.evaluation.definition()))
        .chain(configuration_states);
    for (id, definition) in definitions {
        let FeatureDefinition::Operation(FeatureOperation::Revolve { construction, .. }) =
            definition
        else {
            continue;
        };
        let (Some(axis), Some(profile)) = (construction.axis(), construction.profile()) else {
            continue;
        };
        let Some((origin, normal, _)) =
            profile_sketch(profile).and_then(Sketch::resolved_placement)
        else {
            continue;
        };
        let Some(in_plane) =
            axis_in_plane(axis.origin.get(), axis.direction.into(), origin, normal)
        else {
            continue;
        };
        if !in_plane && seen.insert(id) {
            let name = by_id
                .get(id)
                .and_then(|feature| feature.name.as_deref())
                .unwrap_or(id.as_str());
            named.push(name);
        }
    }
    (!named.is_empty()).then(|| {
        crate::loss::SldprtLossCode::FeatureRevolveAxisOffProfilePlane.note(format!(
            "{} revolution(s) keep a stored axis that lies outside the plane the decoder \
             binds their profile sketch to (sldprt-open-items.md DI-85): {named}.",
            named.count(),
        ))
    })
}

/// Whether the axis through `point` along `direction` lies in the plane through `origin` with
/// normal `normal`: its direction within `1e-9` of the plane and its point
/// within the linear resolution of it. `None` where the normal is degenerate.
pub(crate) fn axis_in_plane(
    point: Point3,
    direction: Vector3,
    origin: cadmpeg_ir::features::geometry::FinitePoint3,
    normal: cadmpeg_ir::features::geometry::FiniteVector3,
) -> Option<bool> {
    let normal = normal.get();
    let length = normal.norm();
    if !length.is_finite() || length <= 0.0 {
        return None;
    }
    let offset = Vector3::new(point.x - origin.x, point.y - origin.y, point.z - origin.z);
    Some(
        (direction.dot(normal) / length).abs() <= EPS_AXES_AXIS_IN_PLANE_DIRECTION_E9
            && (offset.dot(normal) / length).abs() <= crate::brep::graph::LINEAR_RESOLUTION_MM,
    )
}

fn profile_roster_construction_axis(
    lane: &FeatureInputLane,
    profile: &PlacedProfile<'_>,
    surfaces: &[Surface],
) -> Option<AxisValue> {
    const QUANTUM: f64 = 1e-8;
    const NATIVE_TO_IR: f64 = 1000.0;
    let (origin, normal, u_axis) = profile.frame;
    let profile_native = profile.record;

    let mut markers = Vec::new();
    for marker in &lane.sketch_entities {
        markers.push(marker);
    }
    let markers = super::endpoints::coordinate_rosters::CoordinateRosters::new(markers);
    let mut first_axis = None;
    let mut second_axis = None;
    for marker in lane
        .sketch_entities
        .iter()
        .filter(|marker| marker.feature_ref.as_deref() == Some(profile_native))
    {
        let Some(offset) = index_from_u64(marker.offset()) else {
            continue;
        };
        if !marker_is_selected_construction_line(&lane.native_payload, offset) {
            continue;
        }
        let endpoints = roster_curve_endpoint_markers(&lane.native_payload, marker, &markers);
        let [start, end] = endpoints.as_slice() else {
            continue;
        };
        let endpoints = [*start, *end];
        if first_axis.is_none() {
            first_axis = Some(endpoints);
        } else {
            second_axis = Some(endpoints);
            break;
        }
    }
    let native_endpoints = match (first_axis, second_axis) {
        (Some(endpoints), None) => {
            let (Some(start), Some(end)) = (endpoints[0].coordinates_m, endpoints[1].coordinates_m)
            else {
                return None;
            };
            Some([start.get(), end.get()])
        }
        (None, None) => {
            if let Some(endpoints) =
                profile_roster_implicit_axis_endpoints(lane, profile_native, &markers)
            {
                let (Some(start), Some(end)) =
                    (endpoints[0].coordinates_m, endpoints[1].coordinates_m)
                else {
                    return None;
                };
                Some([start.get(), end.get()])
            } else {
                match profile_roster_origin_axis_endpoints(lane, profile_native, &markers) {
                    Some(endpoints) => Some(endpoints),
                    None => profile_roster_principal_axis_endpoints(lane, profile_native, &markers),
                }
            }
        }
        _ => return None,
    };
    let transform = frame_marker_transform(profile.sketch, profile.frame, QUANTUM, profile.local)?;
    let Some([native_start, native_end]) = native_endpoints else {
        return profile_generated_surface_axis(lane, profile, &markers, &transform, surfaces);
    };
    let project = |point: [f64; 2]| {
        let point = transform.apply(quantize(
            Point2::new(point[0] * NATIVE_TO_IR, point[1] * NATIVE_TO_IR),
            QUANTUM,
        ))?;
        Some(Point2::new(
            f64_from_i64(point.0)? * QUANTUM,
            f64_from_i64(point.1)? * QUANTUM,
        ))
    };
    let (Some(start), Some(end)) = (project(native_start), project(native_end)) else {
        return None;
    };
    let v_axis = normal.cross(u_axis.get());
    let point = |point: Point2| {
        Point3::new(
            origin.x + point.u * u_axis.x + point.v * v_axis.x,
            origin.y + point.u * u_axis.y + point.v * v_axis.y,
            origin.z + point.u * u_axis.z + point.v * v_axis.z,
        )
    };
    let start = point(start);
    let end = point(end);
    let delta = Vector3::new(end.x - start.x, end.y - start.y, end.z - start.z);
    let length = (delta.x * delta.x + delta.y * delta.y + delta.z * delta.z).sqrt();
    if !length.is_finite() || length <= EPS_AXES_PROFILE_ROSTER_CONSTRUCTION_AXIS_E9 {
        return None;
    }
    let (Some(origin), Some(direction)) = (
        cadmpeg_ir::features::geometry::FinitePoint3::new(start),
        UnitVector3::normalized_by_square_sum_division(delta),
    ) else {
        return None;
    };
    Some(AxisValue { origin, direction })
}

fn profile_generated_surface_axis(
    lane: &FeatureInputLane,
    profile: &PlacedProfile<'_>,
    markers: &[&SketchInputEntity],
    transform: &MarkerTransform,
    surfaces: &[Surface],
) -> Option<AxisValue> {
    const QUANTUM: f64 = 1e-8;
    const NATIVE_TO_IR: f64 = 1000.0;
    const LINE_TOLERANCE: f64 = 1e-6;
    let coordinate_rosters =
        super::endpoints::coordinate_rosters::CoordinateRosters::borrowed(markers);
    let (origin, normal, u_axis) = profile.frame;

    let mut axis = common_generated_surface_axis(surfaces)?;
    let relative_origin = Vector3::new(
        axis.origin.x - origin.x,
        axis.origin.y - origin.y,
        axis.origin.z - origin.z,
    );
    let direction = *axis.direction.as_raw();
    if direction.dot(normal.get()).abs() > EPS_AXES_PROFILE_GENERATED_SURFACE_AXIS_E9
        || relative_origin.dot(normal.get()).abs() > LINE_TOLERANCE
    {
        return None;
    }
    let origin_offset = Vector3::new(
        origin.x - axis.origin.x,
        origin.y - axis.origin.y,
        origin.z - axis.origin.z,
    );
    let perpendicular = origin_offset.cross(direction);
    if perpendicular.norm() <= LINE_TOLERANCE {
        axis.origin = origin;
    } else {
        let projection = origin_offset.dot(direction);
        let projected_origin = cadmpeg_ir::features::geometry::FinitePoint3::new(Point3::new(
            axis.origin.x + projection * direction.x,
            axis.origin.y + projection * direction.y,
            axis.origin.z + projection * direction.z,
        ))?;
        axis.origin = projected_origin;
    }
    let mut endpoint_ids = HashSet::new();
    let v_axis = normal.cross(u_axis.get());
    let mut observed_one = false;
    let mut observed_two = false;
    let mut off_axis = false;
    let mut positive = false;
    let mut negative = false;
    for curve in markers
        .iter()
        .copied()
        .filter(|marker| marker.feature_ref.as_deref() == Some(profile.record))
    {
        let curve_endpoints =
            roster_curve_endpoint_markers(&lane.native_payload, curve, &coordinate_rosters);
        for endpoint in curve_endpoints
            .into_iter()
            .filter(|endpoint| endpoint.object_index().is_some())
        {
            if endpoint_ids.contains(endpoint.id()) {
                continue;
            }
            endpoint_ids.insert(endpoint.id());
            let coordinates = endpoint.coordinates_m?;
            let [u, v] = coordinates.get();
            let point = transform.apply(quantize(
                Point2::new(u * NATIVE_TO_IR, v * NATIVE_TO_IR),
                QUANTUM,
            ))?;
            let (Some(u_cells), Some(v_cells)) = (f64_from_i64(point.0), f64_from_i64(point.1))
            else {
                return None;
            };
            let point = Point3::new(
                origin.x + u_cells * QUANTUM * u_axis.x + v_cells * QUANTUM * v_axis.x,
                origin.y + u_cells * QUANTUM * u_axis.y + v_cells * QUANTUM * v_axis.y,
                origin.z + u_cells * QUANTUM * u_axis.z + v_cells * QUANTUM * v_axis.z,
            );
            let relative = Vector3::new(
                point.x - axis.origin.x,
                point.y - axis.origin.y,
                point.z - axis.origin.z,
            );
            let side = direction.cross(relative).dot(normal.get());
            observed_two |= observed_one;
            observed_one = true;
            off_axis |= side.abs() > LINE_TOLERANCE;
            positive |= side > LINE_TOLERANCE;
            negative |= side < -LINE_TOLERANCE;
        }
    }
    if !observed_two || !off_axis || (positive && negative) {
        return None;
    }
    Some(axis)
}

fn common_generated_surface_axis(surfaces: &[Surface]) -> Option<AxisValue> {
    const DIRECTION_TOLERANCE: f64 = 1e-9;
    const LINE_TOLERANCE: f64 = 1e-6;

    let mut axes = surfaces
        .iter()
        .filter_map(|surface| match &surface.geometry {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface)) => Some((
                cylinder_surface.origin().get(),
                *cylinder_surface.frame().axis(),
            )),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone_surface)) => {
                Some((cone_surface.origin().get(), *cone_surface.frame().axis()))
            }
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus_surface)) => {
                Some((torus_surface.center().get(), *torus_surface.frame().axis()))
            }
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_)) => None,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(_)) => None,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_)) => None,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Polygonal(_)) => None,
            SurfaceGeometry::Procedural { .. } => None,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Transformed(_)) => None,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. }) => None,
        });
    let (origin, mut direction) = axes.next()?;
    let second = axes.next()?;
    for (candidate_origin, candidate_direction) in std::iter::once(second).chain(axes) {
        let origin_delta = Vector3::new(
            candidate_origin.x - origin.x,
            candidate_origin.y - origin.y,
            candidate_origin.z - origin.z,
        );
        let direction_cross = direction.as_raw().cross(*candidate_direction.as_raw());
        let line_offset = origin_delta.cross(*direction.as_raw());
        if direction_cross.norm() > DIRECTION_TOLERANCE || line_offset.norm() > LINE_TOLERANCE {
            return None;
        }
    }
    let raw = *direction.as_raw();
    if raw.x < -DIRECTION_TOLERANCE
        || (raw.x.abs() <= DIRECTION_TOLERANCE && raw.y < -DIRECTION_TOLERANCE)
        || (raw.x.abs() <= DIRECTION_TOLERANCE && raw.y.abs() <= DIRECTION_TOLERANCE && raw.z < 0.0)
    {
        direction = direction.reversed();
    }
    let direction_raw = *direction.as_raw();
    let origin_projection = Vector3::new(origin.x, origin.y, origin.z).dot(direction_raw);
    let origin = Point3::new(
        origin.x - origin_projection * direction_raw.x,
        origin.y - origin_projection * direction_raw.y,
        origin.z - origin_projection * direction_raw.z,
    );
    Some(AxisValue {
        origin: cadmpeg_ir::features::geometry::FinitePoint3::new(origin)?,
        direction,
    })
}

fn profile_curve_endpoint_ids<'a>(
    lane: &FeatureInputLane,
    profile_native: &str,
    markers: &[&'a SketchInputEntity],
    indexed_only: bool,
) -> HashSet<&'a str> {
    let coordinate_rosters =
        super::endpoints::coordinate_rosters::CoordinateRosters::borrowed(markers);
    let mut ids = HashSet::new();
    for curve in markers
        .iter()
        .copied()
        .filter(|marker| marker.feature_ref.as_deref() == Some(profile_native))
    {
        for endpoint in
            roster_curve_endpoint_markers(&lane.native_payload, curve, &coordinate_rosters)
        {
            if (indexed_only && endpoint.object_index().is_none()) || ids.contains(endpoint.id()) {
                continue;
            }
            ids.insert(endpoint.id());
        }
    }
    ids
}

fn profile_roster_origin_axis_endpoints(
    lane: &FeatureInputLane,
    profile_native: &str,
    markers: &[&SketchInputEntity],
) -> Option<[[f64; 2]; 2]> {
    let curve_endpoints = profile_curve_endpoint_ids(lane, profile_native, markers, true);
    let mut unreferenced_points = markers.iter().copied().filter(|marker| {
        marker.feature_ref.as_deref() == Some(profile_native)
            && matches!(
                marker.kind(),
                SketchInputKind::Point | SketchInputKind::ConstrainedPoint
            )
            && marker.coordinates_m.is_some()
            && !curve_endpoints.contains(marker.id())
    });
    let (Some(origin), None) = (unreferenced_points.next(), unreferenced_points.next()) else {
        return None;
    };
    let coordinates = origin.coordinates_m?;
    let [origin_u, origin_v] = coordinates.get();
    if origin_u.abs() > EPS_AXES_PROFILE_ROSTER_ORIGIN_AXIS_ENDPOINTS_E9
        || origin_v.abs() > EPS_AXES_PROFILE_ROSTER_ORIGIN_AXIS_ENDPOINTS_E9
    {
        return None;
    }
    let candidates = markers
        .iter()
        .copied()
        .filter(|marker| marker.object_index().is_some() && curve_endpoints.contains(marker.id()))
        .filter_map(|marker| {
            let end = marker.coordinates_m?.get();
            let endpoints = [[origin_u, origin_v], end];
            bounded_profile_axis_coordinates(profile_native, markers, &curve_endpoints, endpoints)
                .then_some(endpoints)
        });
    let mut candidates_sorted = Vec::new();
    for candidate in candidates {
        candidates_sorted.push(candidate);
    }
    candidates_sorted.sort_by(|left, right| {
        left[1][0]
            .total_cmp(&right[1][0])
            .then(left[1][1].total_cmp(&right[1][1]))
    });
    let mut lines = Vec::<[[f64; 2]; 2]>::new();
    for candidate in candidates_sorted {
        let [u, v] = [candidate[1][0] - origin_u, candidate[1][1] - origin_v];
        if lines.iter().any(|line| {
            let [line_u, line_v] = [line[1][0] - origin_u, line[1][1] - origin_v];
            (u * line_v - v * line_u).abs()
                <= EPS_AXES_PROFILE_ROSTER_ORIGIN_AXIS_ENDPOINTS_E9
                    * u.hypot(v)
                    * line_u.hypot(line_v)
        }) {
            continue;
        }
        lines.push(candidate);
    }
    let incidence = |line: &[[f64; 2]; 2]| {
        let [line_u, line_v] = [line[1][0] - origin_u, line[1][1] - origin_v];
        markers
            .iter()
            .filter(|marker| {
                marker.object_index().is_some() && curve_endpoints.contains(marker.id())
            })
            .filter_map(|marker| {
                marker
                    .coordinates_m
                    .map(cadmpeg_ir::units::FiniteVector::get)
            })
            .filter(|[u, v]| {
                let relative_u = u - origin_u;
                let relative_v = v - origin_v;
                (relative_u * line_v - relative_v * line_u).abs()
                    <= EPS_AXES_PROFILE_ROSTER_ORIGIN_AXIS_ENDPOINTS_E9
                        * relative_u.hypot(relative_v)
                        * line_u.hypot(line_v)
            })
            .count()
    };
    let maximum_incidence = lines.iter().map(incidence).max()?;
    let mut selected = lines
        .iter()
        .filter(|line| incidence(line) == maximum_incidence);
    let (Some(axis), None) = (selected.next(), selected.next()) else {
        return None;
    };
    Some(*axis)
}

fn profile_roster_principal_axis_endpoints(
    lane: &FeatureInputLane,
    profile_native: &str,
    markers: &[&SketchInputEntity],
) -> Option<[[f64; 2]; 2]> {
    let curve_endpoints = profile_curve_endpoint_ids(lane, profile_native, markers, true);
    let incidence = |axis: &[[f64; 2]; 2]| {
        let [axis_u, axis_v] = axis[1];
        markers
            .iter()
            .filter(|marker| curve_endpoints.contains(marker.id()))
            .filter_map(|marker| {
                marker
                    .coordinates_m
                    .map(cadmpeg_ir::units::FiniteVector::get)
            })
            .filter(|[u, v]| {
                (u * axis_v - v * axis_u).abs()
                    <= EPS_AXES_PROFILE_ROSTER_PRINCIPAL_AXIS_ENDPOINTS_E9
            })
            .count()
    };
    let axes = [[[0.0, 0.0], [1.0, 0.0]], [[0.0, 0.0], [0.0, 1.0]]];
    let candidates = axes
        .into_iter()
        .filter(|axis| {
            bounded_profile_axis_coordinates(profile_native, markers, &curve_endpoints, *axis)
        })
        .map(|axis| (incidence(&axis), axis))
        .collect::<Vec<_>>();
    let maximum_incidence = candidates.iter().map(|(count, _)| *count).max()?;
    if maximum_incidence < 2 {
        return None;
    }
    let selected = candidates
        .iter()
        .filter(|(count, _)| *count == maximum_incidence)
        .collect::<Vec<_>>();
    let [(_, axis)] = selected.as_slice() else {
        return None;
    };
    Some(*axis)
}

fn profile_roster_implicit_axis_endpoints<'a>(
    lane: &FeatureInputLane,
    profile_native: &str,
    markers: &[&'a SketchInputEntity],
) -> Option<[&'a SketchInputEntity; 2]> {
    let coordinate_rosters =
        super::endpoints::coordinate_rosters::CoordinateRosters::borrowed(markers);
    let curve_candidates = markers.iter().copied().filter(|marker| {
        let Ok(offset) = usize::try_from(marker.offset()) else {
            return false;
        };
        if marker.feature_ref.as_deref() != Some(profile_native) {
            return false;
        }
        let current_code_two = lane
            .native_payload
            .get(offset..offset + SKETCH_MARKER.len())
            == Some(SKETCH_MARKER)
            && lane.native_payload.get(offset + 17..offset + 21) == Some(&2u32.to_le_bytes())
            && (compact_indexed_curve_endpoint_indices(&lane.native_payload, offset).is_some()
                || wide_indexed_curve_endpoint_indices(&lane.native_payload, offset).is_some());
        let detailed_indexed_curve = View::u32_le_at(&lane.native_payload, offset + 17)
            .is_some_and(|code| matches!(code, 0 | 2))
            && compact_bounded_curve_tangent(&lane.native_payload, offset).is_some();
        current_code_two || detailed_indexed_curve
    });
    let curve_candidates = curve_candidates.take(2).collect::<Vec<_>>();
    let curve_endpoints = profile_curve_endpoint_ids(lane, profile_native, markers, false);
    let candidates = markers.iter().copied().filter(|marker| {
        marker.feature_ref.as_deref() == Some(profile_native)
            && matches!(
                marker.kind(),
                SketchInputKind::Point | SketchInputKind::ConstrainedPoint
            )
            && marker.coordinates_m.is_some()
            && !curve_endpoints.contains(marker.id())
    });
    let mut unreferenced_points = Vec::new();
    for marker in candidates {
        unreferenced_points.push(marker);
    }
    if let [start, end] = unreferenced_points.as_slice() {
        let endpoints = [*start, *end];
        if bounded_profile_axis_endpoints(profile_native, markers, &curve_endpoints, endpoints) {
            return Some(endpoints);
        }
    }
    let selected_endpoints = unreferenced_points
        .iter()
        .copied()
        .filter(|marker| {
            index_from_u64(marker.offset()).is_some_and(|offset| {
                lane.native_payload.get(offset + 76..offset + 80) == Some(&1u32.to_le_bytes())
            })
        })
        .take(3)
        .collect::<Vec<_>>();
    if let [start, end] = selected_endpoints.as_slice() {
        let endpoints = [*start, *end];
        if bounded_profile_axis_endpoints(profile_native, markers, &curve_endpoints, endpoints) {
            return Some(endpoints);
        }
    }
    if let [end] = selected_endpoints.as_slice() {
        let owned_markers = markers
            .iter()
            .copied()
            .filter(|marker| marker.feature_ref.as_deref() == Some(profile_native));
        let mut owned = Vec::new();
        for marker in owned_markers {
            owned.push(marker);
        }
        owned.sort_unstable_by_key(|left| left.offset());
        if let Some(start) = owned
            .windows(2)
            .find_map(|pair| (pair[1].id() == end.id()).then_some(pair[0]))
            .filter(|marker| {
                marker.coordinates_m.is_some()
                    && matches!(
                        marker.kind(),
                        SketchInputKind::Point | SketchInputKind::ConstrainedPoint
                    )
            })
        {
            let endpoints = [start, *end];
            if bounded_profile_axis_endpoints(profile_native, markers, &curve_endpoints, endpoints)
            {
                return Some(endpoints);
            }
        }
    }
    let mut boundary_relations = Vec::new();
    for candidate in markers
        .iter()
        .copied()
        .filter(|marker| marker.feature_ref.as_deref() == Some(profile_native))
    {
        if !index_from_u64(candidate.offset()).is_some_and(|offset| {
            extended_wide_horizontal_relation_endpoint_indices(&lane.native_payload, offset)
                .is_some()
        }) {
            continue;
        }
        let endpoints =
            roster_curve_endpoint_markers(&lane.native_payload, candidate, &coordinate_rosters);
        let [start, end] = endpoints.as_slice() else {
            continue;
        };
        let endpoints = [*start, *end];
        if !bounded_profile_axis_endpoints(profile_native, markers, &curve_endpoints, endpoints) {
            continue;
        }
        boundary_relations.push(endpoints);
    }
    boundary_relations.sort_unstable_by(|left, right| {
        [left[0].offset(), left[1].offset()].cmp(&[right[0].offset(), right[1].offset()])
    });
    boundary_relations.dedup_by_key(|endpoints| [endpoints[0].id(), endpoints[1].id()]);
    match boundary_relations.as_slice() {
        [endpoints] => return Some(*endpoints),
        [] => {}
        _ => return None,
    }
    let [candidate] = curve_candidates.as_slice() else {
        return None;
    };
    let endpoints =
        roster_curve_endpoint_markers(&lane.native_payload, candidate, &coordinate_rosters);
    let [start, end] = endpoints.as_slice() else {
        return None;
    };
    let endpoints = [*start, *end];
    bounded_profile_axis_endpoints(profile_native, markers, &curve_endpoints, endpoints)
        .then_some(endpoints)
}

fn bounded_profile_axis_endpoints(
    profile_native: &str,
    markers: &[&SketchInputEntity],
    curve_endpoints: &HashSet<&str>,
    endpoints: [&SketchInputEntity; 2],
) -> bool {
    let [Some(start), Some(end)] = endpoints.map(|endpoint| {
        endpoint
            .coordinates_m
            .map(cadmpeg_ir::units::FiniteVector::get)
    }) else {
        return false;
    };
    bounded_profile_axis_coordinates(profile_native, markers, curve_endpoints, [start, end])
}

fn bounded_profile_axis_coordinates(
    profile_native: &str,
    markers: &[&SketchInputEntity],
    curve_endpoints: &HashSet<&str>,
    endpoints: [[f64; 2]; 2],
) -> bool {
    const TOLERANCE_M: f64 = 1e-9;

    let [[start_u, start_v], [end_u, end_v]] = endpoints;
    let delta_u = end_u - start_u;
    let delta_v = end_v - start_v;
    let length = delta_u.hypot(delta_v);
    if !length.is_finite() || length <= TOLERANCE_M {
        return false;
    }
    let tangent_u = delta_u / length;
    let tangent_v = delta_v / length;
    let mut minimum_side = f64::INFINITY;
    let mut maximum_side = f64::NEG_INFINITY;
    let mut observed = false;
    for [u, v] in markers.iter().filter_map(|marker| {
        (marker.feature_ref.as_deref() == Some(profile_native)
            && matches!(
                marker.kind(),
                SketchInputKind::Point | SketchInputKind::ConstrainedPoint
            )
            && marker.object_index().is_some()
            && curve_endpoints.contains(marker.id()))
        .then_some(
            marker
                .coordinates_m
                .map(cadmpeg_ir::units::FiniteVector::get),
        )
        .flatten()
    }) {
        let relative_u = u - start_u;
        let relative_v = v - start_v;
        let side = relative_u * -tangent_v + relative_v * tangent_u;
        observed = true;
        minimum_side = minimum_side.min(side);
        maximum_side = maximum_side.max(side);
    }
    observed && (minimum_side >= -TOLERANCE_M || maximum_side <= TOLERANCE_M)
}

#[cfg(test)]
mod axes_tests;
