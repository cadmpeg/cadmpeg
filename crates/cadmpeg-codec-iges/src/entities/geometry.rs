// SPDX-License-Identifier: Apache-2.0
//! Point and analytic curve entity projection.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::curve_conversion::angularly_equal;
use super::free_edge::{FreeEdge, FreeSpan};
use super::spline_extension::extended_curve;
use crate::directory::{stated_sequence, stated_target, DirectoryEntry, Subordinate, UseFlag};
use crate::global::{GlobalTable, MatrixContext, ProjectedGlobal, RealPrecision};
use crate::loss::IgesLossCode;
use crate::parameter::{ParameterRecord, SplineLayout, TrailingPointers};
use cadmpeg_core::decode::{index_from_u32, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::brep::wire_body::WireBodyIds;
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::geometry::{
    nurbs::{KnotVector, NurbsCurve},
    Curve, CurveGeometry, SolvedCurveGeometry,
};
use cadmpeg_ir::ids::{BodyId, CurveId, EdgeId, FaceId, PointId, SurfaceId, VertexId};
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::numeric::point_plane::PointPlane;
use cadmpeg_ir::queries::carrier_display::CarrierRef;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::IncreasingParameterInterval;
use cadmpeg_ir::scalar::{FiniteReal, NonZeroReal, PositiveLength, PositiveReal};
use cadmpeg_ir::scalar::{OrthonormalFrame3, UnitVector3};
use cadmpeg_ir::topology::{Point, Vertex};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::unknown::part::Cause;
use cadmpeg_ir::{CadIr, SourceObjectAssociation};
use std::cell::LazyCell;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt;
use std::ops::Range;

// resource-cap: MAX_TRANSFORM_DEPTH = 4
const MAX_TRANSFORM_DEPTH: usize = 64;
const GEOMETRY_OPERATION: &str = "iges_geometry_primitives";
const COMPUTATION_TOLERANCE: f64 = 64.0 * f64::EPSILON;
const CURVE_PLANE_NORMAL_EPSILON: f64 = 1.0e-10;

pub(crate) fn curve_is_line(curve: &Curve) -> bool {
    curve
        .geometry
        .solved()
        .is_some_and(|geometry| matches!(geometry.unplaced(), SolvedCurveGeometry::Line(_)))
}

pub(super) fn planar_polyline_has_self_intersection(points: &[[f64; 2]]) -> bool {
    if points.len() < 3 {
        return false;
    }
    let Some(last) = points.len().checked_sub(1) else {
        return false;
    };
    let point_at = |index: usize| {
        if index == last {
            points[0]
        } else {
            points[index]
        }
    };
    for first_index in 0..last {
        let Some(first_next) = first_index.checked_add(1) else {
            return false;
        };
        for second_index in first_next..last {
            let Some(second_next) = second_index.checked_add(1) else {
                return false;
            };
            let allowed_endpoint = if second_index == first_next {
                Some(point_at(second_index))
            } else if first_index == 0 && second_next == last {
                Some(points[0])
            } else {
                None
            };
            if planar_segments_intersect_beyond_endpoint(
                [point_at(first_index), point_at(first_next)],
                [point_at(second_index), point_at(second_next)],
                allowed_endpoint,
            ) {
                return true;
            }
        }
    }
    false
}

pub(super) fn planar_polylines_intersect(first: &[[f64; 2]], second: &[[f64; 2]]) -> bool {
    for first_segment in first.windows(2) {
        for second_segment in second.windows(2) {
            if planar_segments_intersect_beyond_endpoint(
                [first_segment[0], first_segment[1]],
                [second_segment[0], second_segment[1]],
                None,
            ) {
                return true;
            }
        }
    }
    false
}

pub(super) fn closed_polyline_has_duplicate<T>(
    points: &[T],
    resolution: f64,
    point_of: impl Fn(&T) -> Point3,
) -> bool {
    if points.len() == 2 {
        return true;
    }
    let allowed_endpoint_pair =
        |left: usize, right: usize| left == 0 && right.checked_add(1) == Some(points.len());
    let exact_key = |point: Point3| {
        let key = |value: f64| {
            if value == 0.0 {
                0
            } else {
                value.to_bits()
            }
        };
        (key(point.x), key(point.y), key(point.z))
    };
    let mut exact_points = None;
    let mut cells = std::collections::HashMap::new();
    let cell_size = resolution * 0.5;
    for (index, item) in points.iter().enumerate() {
        let point = point_of(item);
        if cell_size <= 0.0 {
            let exact_points = exact_points.get_or_insert_with(std::collections::HashMap::new);
            if let Some(previous) = exact_points.insert(exact_key(point), index) {
                if !allowed_endpoint_pair(previous, index) {
                    return true;
                }
            }
            continue;
        }
        let cell_index = |value: f64| {
            let index = (value / cell_size).floor();
            cadmpeg_core::convert::truncate_f64_to_i128(index)
        };
        let Some((x, y, z)) = cell_index(point.x)
            .zip(cell_index(point.y))
            .zip(cell_index(point.z))
            .map(|((x, y), z)| (x, y, z))
        else {
            let exact_points = exact_points.get_or_insert_with(std::collections::HashMap::new);
            if let Some(previous) = exact_points.insert(exact_key(point), index) {
                if !allowed_endpoint_pair(previous, index) {
                    return true;
                }
            }
            continue;
        };
        for dx in -2_i128..=2 {
            for dy in -2_i128..=2 {
                for dz in -2_i128..=2 {
                    let Some(neighbor) = x
                        .checked_add(dx)
                        .zip(y.checked_add(dy))
                        .zip(z.checked_add(dz))
                        .map(|((x, y), z)| (x, y, z))
                    else {
                        continue;
                    };
                    let Some(&(previous, previous_point)) = cells.get(&neighbor) else {
                        continue;
                    };
                    if points_coincide(point, previous_point, resolution)
                        && !allowed_endpoint_pair(previous, index)
                    {
                        return true;
                    }
                }
            }
        }
        cells.entry((x, y, z)).or_insert((index, point));
    }
    false
}

pub(super) fn closed_polyline_is_simple<T>(
    points: &[T],
    planar: &[[f64; 2]],
    resolution: f64,
    point_of: impl Fn(&T) -> Point3,
) -> bool {
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return false;
    };
    points.len() >= 3
        && points_coincide(point_of(first), point_of(last), resolution)
        && !closed_polyline_has_duplicate(points, resolution, point_of)
        && !planar_polyline_has_self_intersection(planar)
}

// resource-cap: MAX_PLANAR_POINT_PAIRS = 4
pub(super) const MAX_PLANAR_POINT_PAIRS: usize = 1 << 30;

#[derive(Debug, Clone, Copy)]
pub(crate) struct ProjectionLimits {
    pub(crate) planar_point_pairs: usize,
    pub(crate) boundary_cluster_endpoints: usize,
}

impl ProjectionLimits {
    pub(crate) const DEFAULT: Self = Self {
        planar_point_pairs: MAX_PLANAR_POINT_PAIRS,
        boundary_cluster_endpoints: super::trimming::MAX_BOUNDARY_CLUSTER_ENDPOINTS,
    };
}

pub(super) struct PlanarPairBudget(cadmpeg_core::decode::WorkBudget);

impl PlanarPairBudget {
    pub(super) fn new(limits: ProjectionLimits) -> Self {
        Self(cadmpeg_core::decode::WorkBudget::new(
            limits.planar_point_pairs,
        ))
    }

    pub(super) fn work(&self) -> &cadmpeg_core::decode::WorkBudget {
        &self.0
    }

    pub(super) fn admit(&self, points: usize) -> bool {
        admit_planar_pairs(&self.0, points)
    }
}

pub(super) fn admit_planar_pairs(budget: &cadmpeg_core::decode::WorkBudget, points: usize) -> bool {
    points
        .checked_mul(points)
        .is_some_and(|pairs| budget.charge_if_affordable(pairs))
}

pub(super) fn planar_segments_contain_point(point: [f64; 2], segment: [[f64; 2]; 2]) -> bool {
    planar_point_on_segment(point, segment[0], segment[1])
}

pub(super) fn plane_coordinates(
    points: &[Point3],
    plane: (Point3, Vector3),
) -> Option<Vec<[f64; 2]>> {
    let normal = UnitVector3::normalized(plane.1)?;
    let [u_axis, v_axis] = normal.derived_basis().map(Vector3::from);
    let coordinates = points
        .iter()
        .map(|point| {
            let displacement = point.vector_from(plane.0);
            [displacement.dot(u_axis), displacement.dot(v_axis)]
        })
        .collect::<Vec<_>>();
    coordinates
        .iter()
        .flatten()
        .all(|coordinate| coordinate.is_finite())
        .then_some(coordinates)
}

pub(super) fn linear_samples<P: Copy, S>(
    degree: u32,
    knots: &[f64],
    pole_rows: &cadmpeg_ir::geometry::nurbs::NurbsPoles<P>,
    periodic: bool,
    range: [f64; 2],
    rejects_weight: impl Fn(f64) -> bool,
    mut sample: impl FnMut(f64) -> Result<Option<S>, CodecError>,
) -> Result<Option<Vec<S>>, CodecError> {
    if (0..pole_rows.count()).any(|index| pole_rows.weight_at(index).is_some_and(&rejects_weight)) {
        return Ok(None);
    }
    let Some(parameters) =
        linear_nurbs_parameters(degree, knots, pole_rows.count(), periodic, range)
    else {
        return Ok(None);
    };
    let mut points = Vec::new();
    for parameter in parameters {
        let Some(point) = sample(parameter)? else {
            return Ok(None);
        };
        points.push(point);
    }
    Ok(Some(points))
}

pub(super) fn linear_nurbs_points(
    nurbs: &NurbsCurve,
    range: [f64; 2],
    rejects_weight: impl Fn(f64) -> bool,
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<Point3>>, CodecError> {
    linear_samples(
        nurbs.degree(),
        nurbs.knots(),
        nurbs.pole_rows(),
        nurbs.periodic(),
        range,
        rejects_weight,
        |parameter| {
            Ok(finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                cadmpeg_ir::eval::decode::nurbs_curve_point_at(ctx, nurbs, parameter),
            )?)?
            .map(FinitePoint3::get))
        },
    )
}

pub(super) fn linear_nurbs_parameters(
    degree: u32,
    knots: &[f64],
    control_count: usize,
    periodic: bool,
    range: [f64; 2],
) -> Option<impl Iterator<Item = f64> + Clone + '_> {
    let degree = usize::try_from(degree).ok()?;
    let expected_knot_count = control_count.checked_add(degree)?.checked_add(1)?;
    if periodic
        || degree != 1
        || control_count < 2
        || knots.len() != expected_knot_count
        || !knots.windows(2).all(|pair| pair[0] <= pair[1])
        || knots.iter().any(|knot| !knot.is_finite())
        || !range[0].is_finite()
        || !range[1].is_finite()
        || range[0] >= range[1]
    {
        return None;
    }
    let domain = [knots[degree], knots[control_count]];
    if range[0] < domain[0] || range[1] > domain[1] {
        return None;
    }
    if knots
        .windows(2)
        .any(|pair| pair[0] == pair[1] && range[0] < pair[0] && pair[0] < range[1])
    {
        return None;
    }
    let interior = knots
        .iter()
        .copied()
        .filter(move |knot| *knot > range[0] && *knot < range[1])
        .scan(range[0], |previous, knot| {
            if *previous == knot {
                Some(None)
            } else {
                *previous = knot;
                Some(Some(knot))
            }
        })
        .flatten();
    Some(
        std::iter::once(range[0])
            .chain(interior)
            .chain(std::iter::once(range[1])),
    )
}

fn planar_cross(left: [f64; 2], right: [f64; 2], point: [f64; 2]) -> f64 {
    (right[0] - left[0]) * (point[1] - left[1]) - (right[1] - left[1]) * (point[0] - left[0])
}

fn planar_point_on_segment(point: [f64; 2], start: [f64; 2], end: [f64; 2]) -> bool {
    let scale = [point[0], point[1], start[0], start[1], end[0], end[1]]
        .into_iter()
        .map(f64::abs)
        .fold(0.0_f64, f64::max);
    let tolerance = 16.0 * f64::EPSILON * scale;
    let (Some(point), Some(start), Some(end)) = (
        cadmpeg_ir::scalar::FinitePoint2::new(cadmpeg_ir::math::Point2::new(point[0], point[1])),
        cadmpeg_ir::scalar::FinitePoint2::new(cadmpeg_ir::math::Point2::new(start[0], start[1])),
        cadmpeg_ir::scalar::FinitePoint2::new(cadmpeg_ir::math::Point2::new(end[0], end[1])),
    ) else {
        return false;
    };
    cadmpeg_ir::numeric::planar::point_segment_distance(point, start, end) <= tolerance
}

fn planar_segments_intersect_beyond_endpoint(
    first: [[f64; 2]; 2],
    second: [[f64; 2]; 2],
    allowed_endpoint: Option<[f64; 2]>,
) -> bool {
    let [a, b] = first;
    let [c, d] = second;
    let scale = [a, b, c, d]
        .into_iter()
        .flatten()
        .map(f64::abs)
        .fold(0.0_f64, f64::max);
    let tolerance = 16.0 * f64::EPSILON * scale;
    let sign = |left: [f64; 2], right: [f64; 2], point: [f64; 2]| -> i8 {
        let len = (right[0] - left[0]).hypot(right[1] - left[1]);
        let cross = planar_cross(left, right, point);
        if cross.abs() <= tolerance * len {
            0
        } else if cross > 0.0 {
            1
        } else {
            -1
        }
    };
    let orientations = [sign(a, b, c), sign(a, b, d), sign(c, d, a), sign(c, d, b)];
    let straddles = |first: i8, second: i8| first != 0 && second != 0 && first != second;
    if straddles(orientations[0], orientations[1]) && straddles(orientations[2], orientations[3]) {
        return true;
    }

    let is_allowed = |point: [f64; 2]| {
        allowed_endpoint.is_some_and(|allowed| {
            (point[0] - allowed[0]).hypot(point[1] - allowed[1]) <= tolerance
        })
    };
    let contacts = [(c, orientations[0]), (d, orientations[1])]
        .into_iter()
        .filter_map(|(point, orientation)| {
            (orientation == 0 && planar_point_on_segment(point, a, b)).then_some(point)
        })
        .chain(
            [(a, orientations[2]), (b, orientations[3])]
                .into_iter()
                .filter_map(|(point, orientation)| {
                    (orientation == 0 && planar_point_on_segment(point, c, d)).then_some(point)
                }),
        );
    contacts.into_iter().any(|point| !is_allowed(point))
}

fn point_display_symbol_type_allowed(entity_type: i64, global_table: GlobalTable) -> bool {
    match global_table {
        GlobalTable::Legacy => matches!(entity_type, 308 | 408),
        GlobalTable::V4_0 => entity_type == 408,
        GlobalTable::V5_0 | GlobalTable::V5Later => entity_type == 308,
    }
}

fn flash_shape_valid(
    form: i64,
    dimension_1: Option<f64>,
    dimension_2: Option<f64>,
    rotation: Option<f64>,
) -> bool {
    if form == 0 {
        return true;
    }
    let (Some(length), Some(width), Some(angle)) = (dimension_1, dimension_2, rotation) else {
        return false;
    };
    if !length.is_finite() || !width.is_finite() || !angle.is_finite() {
        return false;
    }
    match form {
        1 => length > 0.0 && width == 0.0 && angle == 0.0,
        2 => length > 0.0 && width > 0.0,
        3 => length > width && width > 0.0 && angle == 0.0,
        4 => length >= width && width > 0.0,
        _ => false,
    }
}

fn point_display_symbol_valid(
    record: &ParameterRecord,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
    global_table: GlobalTable,
) -> bool {
    match record.value(4) {
        None | Some(crate::parameter::TokenValue::Omitted) => true,
        Some(crate::parameter::TokenValue::Integer(0)) => true,
        Some(crate::parameter::TokenValue::Integer(sequence)) => stated_target(*sequence, entries)
            .is_some_and(|target| {
                target.form == 0
                    && point_display_symbol_type_allowed(target.entity_type, global_table)
            }),
        Some(
            crate::parameter::TokenValue::Real(_)
            | crate::parameter::TokenValue::String(_)
            | crate::parameter::TokenValue::Unreadable(_),
        ) => false,
    }
}

type CurveEnds = ([f64; 3], [f64; 3]);

fn parameter_point(
    record: &ParameterRecord,
    first: usize,
    planar: Option<f64>,
) -> Option<[f64; 3]> {
    let point = [
        record.number(first)?,
        record.number(first.checked_add(1)?)?,
        planar.map_or_else(|| record.number(first.checked_add(2)?), Some)?,
    ];
    point.iter().all(|value| value.is_finite()).then_some(point)
}

fn parameter_index(record: &ParameterRecord, index: usize) -> Option<usize> {
    usize::try_from(record.integer(index)?).ok()
}

fn clamped_spline_ends(record: &ParameterRecord) -> Option<CurveEnds> {
    let layout = SplineLayout::<1>::declared(record)?;
    let ([knots], [degree]) = (layout.knots, layout.degrees);
    let last_knot_index = knots.end.checked_sub(1)?;
    let first_knot = record.number(knots.start)?;
    let last_knot = record.number(last_knot_index)?;
    for offset in 0..=degree {
        if record.number(knots.start.checked_add(offset)?)? != first_knot
            || record.number(last_knot_index.checked_sub(offset)?)? != last_knot
        {
            return None;
        }
    }
    Some((
        parameter_point(record, layout.poles.start, None)?,
        parameter_point(record, layout.poles.end.checked_sub(3)?, None)?,
    ))
}

fn curve_ends(
    sequence: u32,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
    records: &BTreeMap<u32, &ParameterRecord>,
    depth: usize,
    members: &mut BTreeMap<(u32, usize), Option<CurveEnds>>,
) -> Option<CurveEnds> {
    let entry = entries.get(sequence)?;
    let record = records.get(&sequence)?;
    if depth > MAX_TRANSFORM_DEPTH || (depth > 0 && entry.transform != 0) {
        return None;
    }
    match (entry.entity_type, entry.form) {
        (100, 0) => {
            let z = record.number(1)?;
            Some((
                parameter_point(record, 4, Some(z))?,
                parameter_point(record, 6, Some(z))?,
            ))
        }
        (104, 0..=3) => {
            let z = record.number(7)?;
            Some((
                parameter_point(record, 8, Some(z))?,
                parameter_point(record, 10, Some(z))?,
            ))
        }
        (110, 0) => Some((
            parameter_point(record, 1, None)?,
            parameter_point(record, 4, None)?,
        )),
        (116, 0) => {
            let point = parameter_point(record, 1, None)?;
            Some((point, point))
        }
        (106, 11 | 12 | 63) => {
            let planar = entry.form != 12;
            if record.integer(1)? != if planar { 1 } else { 2 } {
                return None;
            }
            let count = parameter_index(record, 2).filter(|count| *count > 0)?;
            let point = |index: usize| {
                if planar {
                    parameter_point(
                        record,
                        index.checked_mul(2)?.checked_add(4)?,
                        Some(record.number(3)?),
                    )
                } else {
                    parameter_point(record, index.checked_mul(3)?.checked_add(3)?, None)
                }
            };
            Some((point(0)?, point(count.checked_sub(1)?)?))
        }
        (112, 0) => {
            let segments = parameter_index(record, 4).filter(|count| *count > 0)?;
            let coefficients = 6_usize.checked_add(segments)?;
            let terminal = coefficients.checked_add(segments.checked_mul(12)?)?;
            let start = [
                record.number(coefficients)?,
                record.number(coefficients.checked_add(4)?)?,
                record.number(coefficients.checked_add(8)?)?,
            ];
            let end = [
                record.number(terminal)?,
                record.number(terminal.checked_add(4)?)?,
                record.number(terminal.checked_add(8)?)?,
            ];
            start
                .iter()
                .chain(&end)
                .all(|value| value.is_finite())
                .then_some((start, end))
        }
        (126, 0..=5) => clamped_spline_ends(record),
        (102, 0) => {
            let count = parameter_index(record, 1).filter(|count| *count > 0)?;
            let next_depth = depth.checked_add(1)?;
            let mut member = |index: usize| {
                let pointer = super::pointer(record, index)?;
                let key = (pointer, next_depth);
                if let Some(ends) = members.get(&key) {
                    return *ends;
                }
                let ends = curve_ends(pointer, entries, records, next_depth, members);
                members.insert(key, ends);
                ends
            };
            Some((member(2)?.0, member(count.checked_add(1)?)?.1))
        }
        _ => None,
    }
}

/// Whether a Type 125 Form 0 defining pointer names a live Directory entry
/// that defines a closed area in the definition plane, under IGES 5.3 §4.22.
///
/// The closed curves are an arc or conic with equal start and end, a
/// composite curve, linear path (Type 106 Forms 11, 12, 63), parametric
/// spline or B-spline whose first and last points coincide, and a B-spline
/// whose `PROP2` is 1. Coincidence is the Global minimum resolution.
fn flash_form0_target_valid(
    record: &ParameterRecord,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
    records: &BTreeMap<u32, &ParameterRecord>,
    length_factor_mm: f64,
    minimum_resolution_mm: f64,
) -> bool {
    let Some(sequence) = super::pointer(record, 6) else {
        return false;
    };
    let Some(target) = entries.get(sequence) else {
        return false;
    };
    let Some(target_record) = records.get(&sequence) else {
        return false;
    };
    match (target.entity_type, target.form) {
        (126, 0..=5) if target_record.integer(4) == Some(1) => return true,
        (104, 0) => {
            let [Some(a), Some(b), Some(c)] = [1, 2, 3].map(|index| target_record.number(index))
            else {
                return false;
            };
            if b * b - 4.0 * a * c >= 0.0 {
                return false;
            }
        }
        (104, 1) | (100 | 102 | 112 | 126, 0..=5) | (106, 11 | 12 | 63) => {}
        _ => return false,
    }
    curve_ends(sequence, entries, records, 0, &mut BTreeMap::new()).is_some_and(|(start, end)| {
        let distance = start
            .iter()
            .zip(&end)
            .map(|(first, second)| (first - second) * (first - second))
            .sum::<f64>()
            .sqrt()
            * length_factor_mm;
        distance_coincides(distance, minimum_resolution_mm)
    })
}

fn base_geometry_table_entry(entity_type: i64, form: i64) -> bool {
    match entity_type {
        106 => matches!(form, 1..=3 | 11..=13 | 63),
        100 | 104 | 108 | 110 | 112 | 114 | 116 | 118 | 120 | 122 | 126 | 128 | 130 | 140 | 142
        | 144 => true,
        _ => false,
    }
}

fn base_geometry_use_flag_valid(
    entity_type: i64,
    form: i64,
    use_flag: UseFlag,
    global_table: GlobalTable,
) -> bool {
    !base_geometry_table_entry(entity_type, form)
        || !matches!(global_table, GlobalTable::V4_0)
        || matches!(
            use_flag,
            UseFlag::Geometry | UseFlag::Annotation | UseFlag::Definition | UseFlag::Parametric
        )
}

fn base_geometry_line_font_required(entity_type: i64, form: i64) -> bool {
    base_geometry_table_entry(entity_type, form)
        && !matches!(entity_type, 116)
        && !(entity_type == 106 && matches!(form, 1..=3))
}

fn base_geometry_line_font_valid(
    entity_type: i64,
    form: i64,
    line_font: i64,
    global_table: GlobalTable,
) -> bool {
    !matches!(global_table, GlobalTable::V4_0)
        || !base_geometry_line_font_required(entity_type, form)
        || line_font != 0
}

#[derive(Clone, Copy)]
pub(crate) enum ControlPointPlane {
    Unique(Vector3),
    NonPlanar,
    NoUniquePlane,
}

/// The tolerance of a Type 126 planarity claim: the Global minimum resolution,
/// or `64ε` times the largest distance of a control point from the first, and
/// at least `64ε`, where that is larger. `None` where a distance is not finite:
/// the control points then define no plane.
pub(crate) fn spline_plane_tolerance(points: &[Point3], minimum_resolution: f64) -> Option<f64> {
    let extent = control_point_extent(points);
    extent
        .is_finite()
        .then(|| minimum_resolution.max(extent.max(1.0) * COMPUTATION_TOLERANCE))
}

fn control_point_extent(points: &[Point3]) -> f64 {
    points
        .iter()
        .skip(1)
        .map(|point| point.distance(points[0]))
        .map(|distance| {
            if distance.is_finite() {
                distance
            } else {
                f64::INFINITY
            }
        })
        .fold(0.0_f64, f64::max)
}

/// Whether two points this far apart are one point under IGES 5.3
/// §2.2.4.3.19. The Global minimum resolution is itself a distance that the
/// file resolves.
pub(crate) fn distance_coincides(distance: f64, minimum_resolution: f64) -> bool {
    distance == 0.0 || distance < minimum_resolution
}

pub(crate) fn points_coincide(left: Point3, right: Point3, minimum_resolution: f64) -> bool {
    distance_coincides(left.distance(right), minimum_resolution)
}

/// The plane that holds the control points within `tolerance`. The first turn
/// of the control points about the first one runs counterclockwise around its
/// normal. The area of the polygon does not serve: that of an S-shaped polygon
/// can be zero.
pub(crate) fn classify_control_point_plane(points: &[Point3], tolerance: f64) -> ControlPointPlane {
    let Some(plane) = PointPlane::through(points)
        .filter(|plane| plane.reach > tolerance && plane.width > tolerance)
    else {
        return ControlPointPlane::NoUniquePlane;
    };
    if plane.gap > tolerance {
        return ControlPointPlane::NonPlanar;
    }
    let offsets = || points.iter().map(|point| point.vector_from(points[0]));
    let turn = offsets()
        .find(|offset| offset.norm() > tolerance)
        .and_then(|along| {
            offsets()
                .map(|offset| along.cross(offset).dot(plane.normal))
                .find(|turn| turn.abs() > tolerance * along.norm())
        });
    ControlPointPlane::Unique(if turn.is_some_and(|turn| turn < 0.0) {
        plane.normal.scale(-1.0)
    } else {
        plane.normal
    })
}

fn control_points_fit_plane(points: &[Point3], normal: Vector3, tolerance: f64) -> bool {
    let Some(origin) = points.first().copied() else {
        return false;
    };
    points
        .iter()
        .skip(1)
        .all(|point| normal.dot(point.vector_from(origin)).abs() <= tolerance)
}

#[derive(Clone, Copy)]
pub(super) struct DeclaredInterval {
    lower: f64,
    upper: f64,
}

impl DeclaredInterval {
    fn outward(lower: f64, upper: f64) -> Self {
        Self {
            lower: lower.next_down(),
            upper: upper.next_up(),
        }
    }

    pub(super) fn around(value: f64, uncertainty: f64) -> Self {
        if uncertainty == 0.0 {
            Self {
                lower: value,
                upper: value,
            }
        } else {
            Self::outward(value - uncertainty, value + uncertainty)
        }
    }

    pub(super) fn add(self, other: Self) -> Self {
        Self::outward(self.lower + other.lower, self.upper + other.upper)
    }

    pub(super) fn subtract(self, other: Self) -> Self {
        Self::outward(self.lower - other.upper, self.upper - other.lower)
    }

    pub(super) fn multiply(self, other: Self) -> Self {
        let products = [
            self.lower * other.lower,
            self.lower * other.upper,
            self.upper * other.lower,
            self.upper * other.upper,
        ];
        Self::outward(
            products.into_iter().fold(f64::INFINITY, f64::min),
            products.into_iter().fold(f64::NEG_INFINITY, f64::max),
        )
    }

    pub(super) fn scale(self, factor: f64) -> Self {
        self.multiply(Self::around(factor, 0.0))
    }

    pub(super) fn reciprocal(self) -> Option<Self> {
        if self.contains(0.0) {
            return None;
        }
        let lower = 1.0 / self.lower;
        let upper = 1.0 / self.upper;
        Some(Self::outward(lower.min(upper), lower.max(upper)))
    }

    pub(super) fn sqrt(self) -> Option<Self> {
        if self.upper < 0.0 {
            return None;
        }
        Some(Self::outward(self.lower.max(0.0).sqrt(), self.upper.sqrt()))
    }

    pub(super) fn contains(self, value: f64) -> bool {
        self.lower <= value && value <= self.upper
    }

    pub(super) fn is_finite(self) -> bool {
        self.lower.is_finite() && self.upper.is_finite()
    }

    pub(super) fn is_strictly_positive(self) -> bool {
        self.lower > 0.0
    }

    pub(super) fn lower_bound(self) -> f64 {
        self.lower
    }

    pub(super) fn upper_bound(self) -> f64 {
        self.upper
    }

    pub(super) fn overlaps(self, other: Self) -> bool {
        self.lower <= other.upper && other.lower <= self.upper
    }
}

/// Checks a Type 126 or Type 128 `PROP3` polynomial/rational weight claim
/// against the serialized positive weights and returns whether all serialized
/// weights are bit-identical (allowing a polynomial neutral carrier).
pub(super) fn check_spline_weight_claim(
    (record, entry): (&ParameterRecord, &DirectoryEntry),
    (weight_start, declared_polynomial, kind): (usize, bool, &str),
    native_weights: &[PositiveReal],
    precision: RealPrecision,
    losses: &mut Vec<LossNote>,
) -> bool {
    let non_double_digits = if declared_polynomial {
        precision.single_significance
    } else {
        record.rational_weight_digits(weight_start, native_weights.len(), precision)
    };
    let uncertainty = |index: usize, value: f64| {
        record.weight_uncertainty(index, value, non_double_digits, precision)
    };
    let equal_weights = native_weights.first().is_some_and(|first| {
        native_weights.iter().enumerate().all(|(offset, weight)| {
            weight_start.checked_add(offset).is_some_and(|index| {
                (first.get() - weight.get()).abs()
                    <= uncertainty(weight_start, first.get()) + uncertainty(index, weight.get())
            })
        })
    });
    if declared_polynomial && !equal_weights {
        super::push_attributed_loss(
            losses,
            entry,
            crate::loss::IgesLossCode::SplineClaimRecovered,
            format_args!("polynomial {kind} has unequal weights"),
        );
    }
    if !declared_polynomial && equal_weights {
        super::push_attributed_loss(
            losses,
            entry,
            crate::loss::IgesLossCode::SplineClaimRecovered,
            format_args!("rational {kind} has equal weights but PROP3 declares rational"),
        );
    }
    native_weights.first().is_some_and(|first| {
        native_weights
            .iter()
            .all(|weight| weight.get() == first.get())
    })
}

/// Return declared intervals for the Type 126 pole coordinates.
///
/// The projected NURBS stores coordinates after unit conversion and placement.
/// A later consumer that needs to distinguish source uncertainty from arithmetic
/// roundoff can use this source-space representation before composite-curve
/// degree elevation and concatenation alter the control polygon.
pub(super) fn type126_declared_control_points(
    record: &ParameterRecord,
    precision: RealPrecision,
) -> Option<Vec<[DeclaredInterval; 3]>> {
    let layout = SplineLayout::<1>::declared(record).filter(|layout| {
        layout
            .range_start
            .checked_add(2)
            .is_some_and(|min_end| record.parameter_end() >= min_end)
    })?;
    let mut controls = Vec::new();
    for start in layout.poles.step_by(3) {
        let mut coordinates = [DeclaredInterval::around(0.0, 0.0); 3];
        for (coordinate, value) in coordinates.iter_mut().enumerate() {
            let index = start.checked_add(coordinate)?;
            let number = record.number(index)?;
            *value = DeclaredInterval::around(
                number,
                record.decimal_token_rounding_uncertainty(index, number, precision),
            );
        }
        controls.push(coordinates);
    }
    Some(controls)
}

pub(super) fn type110_declared_endpoints(
    record: &ParameterRecord,
    precision: RealPrecision,
) -> Option<[[DeclaredInterval; 3]; 2]> {
    if record.parameter_end() < 7 {
        return None;
    }
    let mut endpoints = [[DeclaredInterval::around(0.0, 0.0); 3]; 2];
    for (point, endpoint) in endpoints.iter_mut().enumerate() {
        for (coordinate, value) in endpoint.iter_mut().enumerate() {
            let index = point
                .checked_mul(3)?
                .checked_add(1)?
                .checked_add(coordinate)?;
            let number = record.number(index)?;
            *value = DeclaredInterval::around(
                number,
                record.decimal_token_rounding_uncertainty(index, number, precision),
            );
        }
    }
    Some(endpoints)
}

/// Return whether finite declared intervals prove one affine progression.
///
/// A sequence `x[i] = a + i*d` is affine exactly when one value of `d` makes
/// all intervals `[x[i] - i*d]` overlap. Pairwise bounds on `d` express that
/// condition without choosing a representative from any source interval. A
/// non-finite interval or bound is rejected instead of being treated as an
/// unconstrained value after arithmetic overflow.
pub(super) fn declared_affine_progression(values: &[f64], uncertainties: &[f64]) -> bool {
    if values.len() < 2
        || values.len() != uncertainties.len()
        || values
            .iter()
            .zip(uncertainties)
            .any(|(value, uncertainty)| {
                !value.is_finite() || !uncertainty.is_finite() || *uncertainty < 0.0
            })
    {
        return false;
    }
    if values
        .iter()
        .zip(uncertainties)
        .map(|(value, uncertainty)| DeclaredInterval::around(*value, *uncertainty))
        .any(|interval| !interval.lower.is_finite() || !interval.upper.is_finite())
    {
        return false;
    }
    let mut lower = f64::NEG_INFINITY;
    let mut upper = f64::INFINITY;
    for first in 0..values.len() {
        let first_interval = DeclaredInterval::around(values[first], uncertainties[first]);
        let Some(second_start) = first.checked_add(1) else {
            return false;
        };
        for second in second_start..values.len() {
            let second_interval = DeclaredInterval::around(values[second], uncertainties[second]);
            let Some(delta) = second.checked_sub(first) else {
                return false;
            };
            let Some(span) = cadmpeg_core::convert::f64_from_index(delta) else {
                return false;
            };
            let pair_lower = (second_interval.lower - first_interval.upper) / span;
            let pair_upper = (second_interval.upper - first_interval.lower) / span;
            if !pair_lower.is_finite() || !pair_upper.is_finite() {
                return false;
            }
            lower = lower.max(pair_lower);
            upper = upper.min(pair_upper);
        }
    }
    lower <= upper
}

fn interval_dot(left: [DeclaredInterval; 3], right: [DeclaredInterval; 3]) -> DeclaredInterval {
    (0..3).fold(DeclaredInterval::around(0.0, 0.0), |sum, index| {
        sum.add(left[index].multiply(right[index]))
    })
}

fn interval_squared_norm(components: [DeclaredInterval; 3]) -> DeclaredInterval {
    interval_dot(components, components)
}

fn is_finite_nonzero_vector(vector: Vector3) -> bool {
    vector.is_finite() && (vector.x != 0.0 || vector.y != 0.0 || vector.z != 0.0)
}

pub(super) fn unit_vector(vector: Vector3) -> Option<Vector3> {
    let norm = vector.norm();
    (norm.is_finite() && norm > 0.0).then(|| vector.scale(1.0 / norm))
}

pub(super) fn declared_unit_vector(
    record: &ParameterRecord,
    start: usize,
    vector: Vector3,
    precision: RealPrecision,
) -> Option<Vector3> {
    let normalized = unit_vector(vector)?;
    let values = [vector.x, vector.y, vector.z];
    let components = [
        DeclaredInterval::around(
            values[0],
            record.number_uncertainty(start, values[0], precision),
        ),
        DeclaredInterval::around(
            values[1],
            record.number_uncertainty(start.checked_add(1)?, values[1], precision),
        ),
        DeclaredInterval::around(
            values[2],
            record.number_uncertainty(start.checked_add(2)?, values[2], precision),
        ),
    ];
    interval_squared_norm(components)
        .contains(1.0)
        .then_some(normalized)
}

pub(super) fn declared_orthogonal_vectors(
    record: &ParameterRecord,
    left_start: usize,
    left: Vector3,
    right_start: usize,
    right: Vector3,
    precision: RealPrecision,
) -> bool {
    let intervals = |start: usize, vector: Vector3| -> Option<[DeclaredInterval; 3]> {
        let values = [vector.x, vector.y, vector.z];
        Some([
            DeclaredInterval::around(
                values[0],
                record.number_uncertainty(start, values[0], precision),
            ),
            DeclaredInterval::around(
                values[1],
                record.number_uncertainty(start.checked_add(1)?, values[1], precision),
            ),
            DeclaredInterval::around(
                values[2],
                record.number_uncertainty(start.checked_add(2)?, values[2], precision),
            ),
        ])
    };
    let (Some(left), Some(right)) = (intervals(left_start, left), intervals(right_start, right))
    else {
        return false;
    };
    interval_dot(left, right).contains(0.0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DeclaredTransformFrameError {
    NotOrthonormal,
    WrongDeterminant,
}

fn validate_declared_transform_frame(
    coefficient_intervals: [DeclaredInterval; 9],
    expected_determinant: f64,
) -> Result<(), DeclaredTransformFrameError> {
    let [c00, c01, c02, c10, c11, c12, c20, c21, c22] = coefficient_intervals;
    let columns = [[c00, c10, c20], [c01, c11, c21], [c02, c12, c22]];
    if columns
        .into_iter()
        .any(|column| !interval_squared_norm(column).contains(1.0))
        || [(0, 1), (0, 2), (1, 2)]
            .into_iter()
            .any(|(left, right)| !interval_dot(columns[left], columns[right]).contains(0.0))
    {
        return Err(DeclaredTransformFrameError::NotOrthonormal);
    }

    let determinant_interval = c00
        .multiply(c11.multiply(c22).subtract(c12.multiply(c21)))
        .subtract(c01.multiply(c10.multiply(c22).subtract(c12.multiply(c20))))
        .add(c02.multiply(c10.multiply(c21).subtract(c11.multiply(c20))));
    determinant_interval
        .contains(expected_determinant)
        .then_some(())
        .ok_or(DeclaredTransformFrameError::WrongDeterminant)
}

/// The unit part of the second matrix column that is orthogonal to the first
/// axis.
fn second_axis(first: Vector3, column: Vector3) -> Option<Vector3> {
    let projection = first.scale(first.dot(column));
    unit_vector(Vector3::new(
        column.x - projection.x,
        column.y - projection.y,
        column.z - projection.z,
    ))
}

/// The determinant sign of a linear part that places every point of the model
/// less than the Global minimum resolution from where its orthonormal frame
/// places it.
///
/// An entity that states its points bounds their distance from the origin
/// before the placement. For another entity, Global field 20 bounds each
/// model-space coordinate, so the distance is no more than the diagonal of
/// that bound plus the length of the translation. `None` where neither gives a
/// bound, or where the frame moves a point at that distance by the resolution.
fn handedness_within_resolution(
    columns: [Vector3; 3],
    translation: Vector3,
    matrices: MatrixContext,
) -> Option<f64> {
    let reach = match matrices.definition_reach_mm {
        Some(reach) => reach,
        None => matrices.maximum_coordinate_mm? * 3.0_f64.sqrt() + translation.norm(),
    };
    let first = unit_vector(columns[0])?;
    let second = second_axis(first, columns[1])?;
    let perpendicular = first.cross(second);
    let handedness = 1.0_f64.copysign(perpendicular.dot(columns[2]));
    let deviation = [first, second, perpendicular.scale(handedness)]
        .into_iter()
        .zip(columns)
        .map(|(axis, column)| {
            Vector3::new(column.x - axis.x, column.y - axis.y, column.z - axis.z).norm()
        })
        .fold(0.0_f64, f64::hypot);
    (deviation * reach < matrices.minimum_resolution_mm).then_some(handedness)
}

#[derive(Debug)]
pub(crate) enum TransformResolutionError {
    Invalid(TransformFailure),
    Resource(CodecError),
}

#[derive(Debug)]
pub(crate) enum TransformFailure {
    Literal(&'static str),
    Depth,
    MissingEntry(u32),
    WrongTypeForm {
        sequence: u32,
        entity_type: i64,
        form: i64,
    },
    MissingParameters(u32),
    NonNumericCoefficient {
        sequence: u32,
        index: usize,
    },
    NonFiniteCoefficient(u32),
    NotOrthonormal(u32),
    WrongDeterminant {
        sequence: u32,
        form: i64,
    },
    FirstAxis(u32),
    SecondAxis(u32),
    NonFiniteScaled(u32),
    NonFiniteComposed(u32),
}

impl fmt::Display for TransformFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Literal(message) => formatter.write_str(message),
            Self::Depth => write!(
                formatter,
                "transformation chain exceeds {MAX_TRANSFORM_DEPTH} entities"
            ),
            Self::MissingEntry(sequence) => {
                write!(formatter, "transformation D{sequence} is missing")
            }
            Self::WrongTypeForm {
                sequence,
                entity_type,
                form,
            } => write!(
                formatter,
                "transformation D{sequence} is type {entity_type} form {form}, expected \
                 defining type 124 form 0 or 1"
            ),
            Self::MissingParameters(sequence) => write!(
                formatter,
                "transformation D{sequence} parameters are missing"
            ),
            Self::NonNumericCoefficient { sequence, index } => write!(
                formatter,
                "transformation D{sequence} coefficient {index} is not numeric"
            ),
            Self::NonFiniteCoefficient(sequence) => write!(
                formatter,
                "transformation D{sequence} has a non-finite coefficient"
            ),
            Self::NotOrthonormal(sequence) => write!(
                formatter,
                "transformation D{sequence} linear part is not orthonormal within its \
                 declared numeric precision or the minimum resolution"
            ),
            Self::WrongDeterminant { sequence, form } => write!(
                formatter,
                "transformation D{sequence} determinant disagrees with form {form} \
                 within its declared numeric precision"
            ),
            Self::FirstAxis(sequence) => write!(
                formatter,
                "transformation D{sequence} first axis cannot be normalized"
            ),
            Self::SecondAxis(sequence) => write!(
                formatter,
                "transformation D{sequence} second axis cannot be normalized"
            ),
            Self::NonFiniteScaled(sequence) => write!(
                formatter,
                "transformation D{sequence} has non-finite coefficients after length scaling"
            ),
            Self::NonFiniteComposed(sequence) => write!(
                formatter,
                "transformation D{sequence} has non-finite coefficients after composition"
            ),
        }
    }
}

impl From<TransformFailure> for TransformResolutionError {
    fn from(reason: TransformFailure) -> Self {
        Self::Invalid(reason)
    }
}

impl From<&'static str> for TransformResolutionError {
    fn from(message: &'static str) -> Self {
        Self::Invalid(TransformFailure::Literal(message))
    }
}

impl From<CodecError> for TransformResolutionError {
    fn from(error: CodecError) -> Self {
        Self::Resource(error)
    }
}

impl TransformFailure {
    pub(crate) fn needs(&self) -> Option<u32> {
        match self {
            Self::MissingEntry(sequence) => Some(*sequence),
            _ => None,
        }
    }

    /// The cause of the give-up of an entity that this failure keeps from
    /// its placement. A Type 124 coordinate-system form 10, 11, or 12, the
    /// depth cap, a placement that the decoder cannot compute in finite
    /// numbers, and a linear part outside the CADIR orthonormality admission
    /// intervals are forms the decoder does not decode: IGES states no
    /// receiver tolerance for orthonormality. The others break the format. A
    /// determinant whose interval misses the form's sign after the columns
    /// pass gives the matrix the handedness of the other form.
    pub(crate) fn cause(&self) -> Cause {
        match self {
            Self::WrongTypeForm {
                entity_type: 124,
                form: 10..=12,
                ..
            } => Cause::Undecoded,
            Self::Depth
            | Self::FirstAxis(_)
            | Self::SecondAxis(_)
            | Self::NotOrthonormal(_)
            | Self::NonFiniteScaled(_)
            | Self::NonFiniteComposed(_) => Cause::Undecoded,
            Self::Literal(_)
            | Self::MissingEntry(_)
            | Self::WrongTypeForm { .. }
            | Self::MissingParameters(_)
            | Self::NonNumericCoefficient { .. }
            | Self::NonFiniteCoefficient(_)
            | Self::WrongDeterminant { .. } => Cause::Unreadable,
        }
    }
}

impl TransformResolutionError {
    pub(crate) fn non_resource(self) -> Result<TransformFailure, CodecError> {
        match self {
            Self::Invalid(message) => Ok(message),
            Self::Resource(error) => Err(error),
        }
    }
}

pub(crate) fn entry_transform(
    entry: &DirectoryEntry,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
    records: &BTreeMap<u32, &ParameterRecord>,
    matrices: MatrixContext,
    ctx: &DecodeContext<'_>,
) -> Result<Transform, TransformResolutionError> {
    resolve_transform(
        entry.transform,
        entries,
        records,
        matrices,
        &mut BTreeSet::new(),
        ctx,
    )
}

pub(crate) fn resolve_transform(
    sequence: i64,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
    records: &BTreeMap<u32, &ParameterRecord>,
    matrices: MatrixContext,
    path: &mut BTreeSet<u32>,
    ctx: &DecodeContext<'_>,
) -> Result<Transform, TransformResolutionError> {
    if sequence == 0 {
        return Ok(Transform::identity());
    }
    let sequence = stated_sequence(sequence).ok_or(TransformFailure::Literal(
        "transformation pointer is not a positive, odd Directory sequence",
    ))?;
    let _nested = ctx.enter_nested("iges_transform_chain")?;
    let depth_limit = usize::try_from(ctx.policy().limits.max_recursion_depth)
        .ok()
        .map_or(MAX_TRANSFORM_DEPTH, |policy| {
            policy.min(MAX_TRANSFORM_DEPTH)
        });
    if path.len() >= depth_limit {
        return Err(TransformFailure::Depth.into());
    }
    if path.contains(&sequence) {
        return Err("transformation chain is cyclic".into());
    }
    path.insert(sequence);
    let result: Result<Transform, TransformResolutionError> = (|| {
        let entry = entries
            .get(sequence)
            .copied()
            .ok_or(TransformFailure::MissingEntry(sequence))?;
        if entry.entity_type != 124 || !matches!(entry.form, 0 | 1) {
            return Err(TransformFailure::WrongTypeForm {
                sequence,
                entity_type: entry.entity_type,
                form: entry.form,
            }
            .into());
        }
        let record = records
            .get(&sequence)
            .copied()
            .ok_or(TransformFailure::MissingParameters(sequence))?;
        let mut values = [FiniteReal::ZERO; 12];
        for (field_index, value) in (1_usize..=12).zip(values.iter_mut()) {
            let number =
                record
                    .number(field_index)
                    .ok_or(TransformFailure::NonNumericCoefficient {
                        sequence,
                        index: field_index,
                    })?;
            *value =
                FiniteReal::new(number).ok_or(TransformFailure::NonFiniteCoefficient(sequence))?;
        }
        let mut values = values.map(FiniteReal::get);
        for index in [3, 7, 11] {
            values[index] *= matrices.length_factor_mm;
        }
        let interval_at = |value_index: usize, field_index: usize| {
            DeclaredInterval::around(
                values[value_index],
                record.unit_component_uncertainty(
                    field_index,
                    values[value_index],
                    matrices.precision,
                ),
            )
        };
        let coefficient_intervals = [
            interval_at(0, 1),
            interval_at(1, 2),
            interval_at(2, 3),
            interval_at(4, 5),
            interval_at(5, 6),
            interval_at(6, 7),
            interval_at(8, 9),
            interval_at(9, 10),
            interval_at(10, 11),
        ];
        let expected_determinant = if entry.form == 0 { 1.0 } else { -1.0 };
        let raw_columns = [
            Vector3::new(values[0], values[4], values[8]),
            Vector3::new(values[1], values[5], values[9]),
            Vector3::new(values[2], values[6], values[10]),
        ];
        let translation = Vector3::new(values[3], values[7], values[11]);
        let wrong_determinant = TransformFailure::WrongDeterminant {
            sequence,
            form: entry.form,
        };
        match validate_declared_transform_frame(coefficient_intervals, expected_determinant) {
            Ok(()) => {}
            Err(DeclaredTransformFrameError::NotOrthonormal) => {
                // A parent matrix places the result again, so the coordinate
                // bound does not limit the points that this matrix gives.
                let handedness = (entry.transform == 0)
                    .then(|| handedness_within_resolution(raw_columns, translation, matrices))
                    .flatten();
                match handedness {
                    Some(handedness) if handedness == expected_determinant => {}
                    Some(_) => return Err(wrong_determinant.into()),
                    None => return Err(TransformFailure::NotOrthonormal(sequence).into()),
                }
            }
            Err(DeclaredTransformFrameError::WrongDeterminant) => {
                return Err(wrong_determinant.into());
            }
        }

        let first = unit_vector(raw_columns[0]).ok_or(TransformFailure::FirstAxis(sequence))?;
        let second =
            second_axis(first, raw_columns[1]).ok_or(TransformFailure::SecondAxis(sequence))?;
        let perpendicular = first.cross(second);
        let third = perpendicular.scale(expected_determinant);
        let local = Transform::affine([
            [first.x, second.x, third.x, values[3]],
            [first.y, second.y, third.y, values[7]],
            [first.z, second.z, third.z, values[11]],
        ])
        .ok_or(TransformFailure::NonFiniteScaled(sequence))?;
        let parent_matrices = MatrixContext {
            definition_reach_mm: None,
            ..matrices
        };
        let parent = resolve_transform(
            entry.transform,
            entries,
            records,
            parent_matrices,
            path,
            ctx,
        )?;
        parent
            .compose(local)
            .map_err(|_| TransformFailure::NonFiniteComposed(sequence))
            .map_err(TransformResolutionError::from)
    })();
    path.remove(&sequence);
    result
}

pub(super) struct ProjectionOutcome {
    pub(super) decoded: BTreeSet<u32>,
    pub(super) losses: Vec<LossNote>,
}

/// One source endpoint that participates in a face-local boundary vertex.
///
/// Boundary sewing is a topology decision. The endpoint coordinate remains
/// source evidence and must not be replaced by the neutral representative.
#[derive(Debug, Clone)]
pub(crate) struct BoundaryVertexSourceEndpoint {
    pub(crate) edge: String,
    pub(crate) endpoint: BoundaryEndpoint,
    pub(crate) position: FinitePoint3,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum BoundaryEndpoint {
    Start,
    End,
}

#[derive(Debug, Clone)]
pub(crate) struct BoundaryVertexDerivation {
    pub(crate) source_entity: String,
    pub(crate) vertex: VertexId,
    pub(crate) representative: FinitePoint3,
    pub(crate) tolerance: f64,
    pub(crate) source_endpoints: Vec<BoundaryVertexSourceEndpoint>,
}

impl ProjectionOutcome {
    fn merge_into(self, decoded: &mut BTreeSet<u32>, losses: &mut Vec<LossNote>) {
        for sequence in self.decoded {
            decoded.insert(sequence);
        }

        losses.extend(self.losses);
    }
}

fn emit_placed_point(
    entry: &DirectoryEntry,
    local: Point3,
    analytic_surface_locations: &BTreeSet<u32>,
    input: &mut WireProjectionInput<'_, '_>,
    decoded: &mut BTreeSet<u32>,
    losses: &mut Vec<LossNote>,
    free_vertices: &mut Vec<VertexId>,
) -> Result<(), CodecError> {
    let Some(transform) = super::require_geometry_transform(
        entry,
        input.entries,
        input.records,
        input.global,
        input.ctx,
        losses,
    )?
    else {
        return Ok(());
    };
    let Some(position) = transform.apply_point(local) else {
        super::push_geometry_loss(
            losses,
            entry,
            Cause::Undecoded,
            format_args!("placement produces a non-finite point"),
        );
        return Ok(());
    };
    let stem = crate::ids::Stem::directory(entry.sequence);
    let point = crate::ids::point(&stem);
    input.sequences.record_point(&point, &stem);
    input.ctx.charge_entities(1, GEOMETRY_OPERATION)?;
    input.ir.geometry.points.push(Point::new(
        point.clone(),
        position,
        Some(source_object(entry)?),
    ));
    if !entry.status.is_physically_dependent()
        && (entry.status.subordinate() == Some(Subordinate::Independent)
            || !analytic_surface_locations.contains(&entry.sequence))
    {
        let vertex = crate::ids::vertex(&stem);
        input.ctx.charge_entities(1, GEOMETRY_OPERATION)?;
        input
            .ir
            .geometry
            .vertices
            .push(Vertex::new(vertex.clone(), point));
        free_vertices.push(vertex);
    }
    decoded.insert(entry.sequence);
    Ok(())
}

pub(super) struct WireProjectionInput<'a, 'c> {
    pub(super) ir: &'a mut CadIr,
    pub(super) directory: &'a [DirectoryEntry],
    pub(super) entries: &'a crate::directory::SeqIndex<&'a DirectoryEntry>,
    pub(super) records: &'a BTreeMap<u32, &'a ParameterRecord>,
    pub(super) global: &'a ProjectedGlobal,
    pub(super) ctx: &'a DecodeContext<'c>,
    pub(super) sequences: &'a mut SourceSequences,
}

#[derive(Default)]
pub(super) struct WireProjectionOutcome {
    pub(super) decoded: BTreeSet<u32>,
    pub(super) losses: Vec<LossNote>,
    pub(super) wire_edges: Vec<EdgeId>,
    pub(super) free_vertices: Vec<VertexId>,
}

impl WireProjectionOutcome {
    fn merge_into(
        self,
        decoded: &mut BTreeSet<u32>,
        losses: &mut Vec<LossNote>,
        wire_edges: &mut Vec<EdgeId>,
        free_vertices: &mut Vec<VertexId>,
    ) {
        decoded.extend(self.decoded);
        losses.extend(self.losses);
        wire_edges.extend(self.wire_edges);
        free_vertices.extend(self.free_vertices);
    }
}

#[derive(Default)]
pub(crate) struct Projection {
    pub(crate) placement_rejections: BTreeMap<u32, super::structure::PlacementRejection>,
    pub(crate) root_occurrences: Vec<cadmpeg_ir::ids::OccurrenceId>,
    pub(crate) decoded: BTreeSet<u32>,
    pub(crate) consumed: BTreeSet<u32>,
    pub(crate) losses: Vec<LossNote>,
    pub(crate) boundary_vertex_derivations: Vec<BoundaryVertexDerivation>,
    pub(crate) sequences: SourceSequences,
    pub(crate) supports: BTreeMap<u32, BTreeSet<u32>>,
    pub(crate) drawings: Vec<super::drawing::PendingDrawing>,
    pub(crate) notes: Vec<super::annotation::notes::PendingNote>,
}

fn consumed_support_sequences(
    directory: &[DirectoryEntry],
    records: &BTreeMap<u32, &ParameterRecord>,
) -> BTreeSet<u32> {
    let entries = crate::directory::seq_index(directory);
    let mut transform_sequences = BTreeSet::new();
    for entry in directory {
        if let Some(sequence) = stated_sequence(entry.transform).filter(|sequence| {
            entries
                .get(*sequence)
                .is_some_and(|target| target.entity_type == 124)
        }) {
            transform_sequences.insert(sequence);
        }
    }
    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 184 && matches!(entry.form, 0 | 1))
    {
        let Some(record) = records.get(&entry.sequence).copied() else {
            continue;
        };
        let Some(count) = record.count(1) else {
            continue;
        };
        let Some(base) = 2_usize.checked_add(count) else {
            continue;
        };
        for index in 0..count.min(record.parameter_end()) {
            let Some(field_index) = base.checked_add(index) else {
                break;
            };
            if let Some(sequence) = record
                .integer(field_index)
                .and_then(stated_sequence)
                .filter(|sequence| {
                    entries
                        .get(*sequence)
                        .is_some_and(|target| target.entity_type == 124)
                })
            {
                transform_sequences.insert(sequence);
            }
        }
    }
    let mut direction_sequences = BTreeSet::new();
    for entry in directory.iter().filter(|entry| {
        matches!(entry.entity_type, 190 | 192 | 194 | 196 | 198) && matches!(entry.form, 0 | 1)
    }) {
        let Some(record) = records.get(&entry.sequence).copied() else {
            continue;
        };
        let indices: &[usize] = match (entry.entity_type, entry.form) {
            (190 | 192 | 194 | 198, 0) => &[2],
            (190, 1) => &[2, 3],
            (192, 1) => &[2, 4],
            (194 | 198, 1) => &[2, 5],
            (196, 0) => &[],
            (196, 1) => &[3, 4],
            _ => &[],
        };
        for index in indices {
            if let Some(sequence) =
                record
                    .integer(*index)
                    .and_then(stated_sequence)
                    .filter(|sequence| {
                        entries
                            .get(*sequence)
                            .is_some_and(|target| target.entity_type == 123 && target.form == 0)
                    })
            {
                direction_sequences.insert(sequence);
            }
        }
    }

    let mut consumed = direction_sequences;
    while let Some(sequence) = transform_sequences.pop_first() {
        if !consumed.insert(sequence) {
            continue;
        }
        let Some(entry) = entries.get(sequence).copied() else {
            continue;
        };
        if let Some(parent) = stated_sequence(entry.transform).filter(|parent| {
            entries
                .get(*parent)
                .is_some_and(|target| target.entity_type == 124)
        }) {
            transform_sequences.insert(parent);
        }
    }
    consumed
}

fn point_on_plane(point: Point3, plane: (Point3, Vector3), resolution: f64) -> bool {
    let distance = point.vector_from(plane.0).dot(plane.1).abs();
    distance.is_finite() && distance <= resolution
}

fn normal_matches_plane(normal: Vector3, plane_normal: Vector3) -> bool {
    let unit = |vector| {
        cadmpeg_ir::scalar::FiniteVector3::new(vector)
            .and_then(cadmpeg_ir::scalar::FiniteVector3::unit_nonzero)
    };
    let (Some(normal), Some(plane_normal)) = (unit(normal), unit(plane_normal)) else {
        return false;
    };
    normal.cross(plane_normal).norm() <= CURVE_PLANE_NORMAL_EPSILON
}

fn direction_in_plane(direction: Vector3, plane_normal: Vector3) -> bool {
    let direction_norm = direction.norm();
    let plane_norm = plane_normal.norm();
    direction_norm.is_finite()
        && direction_norm > 0.0
        && plane_norm.is_finite()
        && plane_norm > 0.0
        && direction
            .scale(1.0 / direction_norm)
            .dot(plane_normal.scale(1.0 / plane_norm))
            .abs()
            <= CURVE_PLANE_NORMAL_EPSILON
}

pub(super) fn curve_geometry_coplanar(
    geometry: &SolvedCurveGeometry,
    index: &ModelIndex<'_>,
    transform: Transform,
    plane: (Point3, Vector3),
    resolution: f64,
    active: &mut BTreeSet<CurveId>,
    ctx: &DecodeContext<'_>,
) -> Result<bool, CodecError> {
    CoplanarCheck {
        index,
        plane,
        resolution,
        ctx,
        proven: BTreeMap::new(),
    }
    .holds(geometry, transform, active, 0)
}

type PlacedCurve = (CurveId, [[u64; 4]; 3]);

struct CoplanarCheck<'a, 'ir, 'c> {
    index: &'a ModelIndex<'ir>,
    plane: (Point3, Vector3),
    resolution: f64,
    ctx: &'a DecodeContext<'c>,
    proven: BTreeMap<PlacedCurve, usize>,
}

impl CoplanarCheck<'_, '_, '_> {
    fn holds(
        &mut self,
        geometry: &SolvedCurveGeometry,
        transform: Transform,
        active: &mut BTreeSet<CurveId>,
        depth: usize,
    ) -> Result<bool, CodecError> {
        let _depth = self.ctx.enter_nested("iges coplanar curve recursion")?;
        let (index, plane, resolution) = (self.index, self.plane, self.resolution);
        let point_valid = |point: Point3| {
            transform
                .apply_point(point)
                .is_some_and(|point| point_on_plane(point.get(), plane, resolution))
        };
        let normal_valid = |normal: Vector3| {
            transform
                .apply_normal(normal)
                .is_some_and(|normal| normal_matches_plane(*normal.as_raw(), plane.1))
        };
        let direction_valid = |direction: Vector3| {
            transform
                .apply_vector(direction)
                .is_some_and(|direction| direction_in_plane(direction.get(), plane.1))
        };
        let valid = match geometry {
            SolvedCurveGeometry::Line(line_curve) => {
                let origin = line_curve.origin().get();
                let direction = *line_curve.direction().as_raw();
                point_valid(origin) && direction_valid(direction)
            }
            SolvedCurveGeometry::Circle(circle_curve) => {
                let center = circle_curve.center().get();
                let axis = circle_curve.frame().axis().as_raw();
                let ref_direction = circle_curve.frame().reference().as_raw();
                point_valid(center) && normal_valid(*axis) && direction_valid(*ref_direction)
            }
            SolvedCurveGeometry::Ellipse(ellipse_curve) => {
                let center = ellipse_curve.center().get();
                let axis = ellipse_curve.frame().axis().as_raw();
                let major_direction = ellipse_curve.frame().reference().as_raw();
                point_valid(center) && normal_valid(*axis) && direction_valid(*major_direction)
            }
            SolvedCurveGeometry::Parabola(parabola_curve) => {
                let vertex = parabola_curve.vertex().get();
                let axis = parabola_curve.frame().axis().as_raw();
                let major_direction = parabola_curve.frame().reference().as_raw();
                point_valid(vertex) && normal_valid(*axis) && direction_valid(*major_direction)
            }
            SolvedCurveGeometry::Hyperbola(hyperbola_curve) => {
                let center = hyperbola_curve.center().get();
                let axis = hyperbola_curve.frame().axis().as_raw();
                let major_direction = hyperbola_curve.frame().reference().as_raw();
                point_valid(center) && normal_valid(*axis) && direction_valid(*major_direction)
            }
            SolvedCurveGeometry::Degenerate(degenerate_curve) => {
                let point = degenerate_curve.point().get();
                point_valid(point)
            }
            SolvedCurveGeometry::Nurbs(curve) => (0..curve.pole_count()).all(|index| {
                curve
                    .pole_rows()
                    .point_at(index)
                    .is_some_and(|point| point_valid(point.get()))
            }),
            SolvedCurveGeometry::Polyline(polyline) => polyline
                .points()
                .map(cadmpeg_ir::scalar::FinitePoint3::get)
                .all(point_valid),
            SolvedCurveGeometry::Composite { segments, .. } => {
                let mut valid = true;
                for segment in segments {
                    let Some(curve) =
                        index.curves(segment.curve.as_str(), cadmpeg_ir::index::StandardIndex)
                    else {
                        valid = false;
                        break;
                    };
                    if active.contains(&segment.curve) {
                        valid = false;
                        break;
                    }
                    let active_id = segment.curve.clone();
                    active.insert(active_id);
                    let Some(geometry) = curve.geometry.solved() else {
                        valid = false;
                        break;
                    };
                    let placed = matches!(
                        geometry,
                        SolvedCurveGeometry::Composite { .. } | SolvedCurveGeometry::Transformed(_)
                    )
                    .then(|| {
                        (
                            segment.curve.clone(),
                            transform.affine_rows().map(|row| row.map(f64::to_bits)),
                        )
                    });
                    let known = placed
                        .as_ref()
                        .and_then(|placed| self.proven.get(placed))
                        .is_some_and(|proven| depth <= *proven);
                    let segment_valid = if known {
                        true
                    } else if let Some(next_depth) = depth.checked_add(1) {
                        self.holds(geometry, transform, active, next_depth)?
                    } else {
                        false
                    };
                    active.remove(&segment.curve);
                    if let Some(placed) = placed.filter(|_| segment_valid && !known) {
                        self.proven.insert(placed, depth);
                    }
                    if !segment_valid {
                        valid = false;
                        break;
                    }
                }
                valid
            }
            SolvedCurveGeometry::Transformed(placed) => {
                match (transform.compose(*placed.transform()), depth.checked_add(1)) {
                    (Ok(transform), Some(next_depth)) => {
                        self.holds(placed.basis(), transform, active, next_depth)?
                    }
                    _ => false,
                }
            }
            SolvedCurveGeometry::Unknown { .. } => false,
        };
        Ok(valid)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SourceObjectId(u32);

impl SourceObjectId {
    pub(crate) const fn new(sequence: u32) -> Self {
        Self(sequence)
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        text.strip_prefix('D')?.parse().ok().map(Self)
    }

    pub(crate) fn text(self) -> String {
        format!("D{}", self.0)
    }

    pub(crate) const fn sequence(self) -> u32 {
        self.0
    }
}

#[derive(Debug, Default, Clone)]
pub(crate) struct SourceSequences {
    bodies: BTreeMap<BodyId, u32>,
    faces: BTreeMap<FaceId, u32>,
    curves: BTreeMap<CurveId, u32>,
    surfaces: BTreeMap<SurfaceId, u32>,
    points: BTreeMap<PointId, u32>,
    body_neutral_forms: BTreeMap<BodyId, u32>,
    consumed_dependencies: BTreeSet<u32>,
    unjoined_composites: BTreeSet<u32>,
    assumed_offset_sides: BTreeSet<u32>,
}

impl SourceSequences {
    pub(super) fn record_body(&mut self, id: &BodyId, sequence: u32, stem: &crate::ids::Stem) {
        self.bodies.insert(id.clone(), sequence);
        if let Some(origin) = stem.origin() {
            self.body_neutral_forms.insert(id.clone(), origin);
        }
    }

    pub(super) fn record_face(&mut self, id: &FaceId, sequence: u32) {
        self.faces.insert(id.clone(), sequence);
    }

    pub(super) fn record_consumed_dependency(&mut self, sequence: u32) {
        self.consumed_dependencies.insert(sequence);
    }

    /// Records a Type 102 whose children do not join in their own coordinates.
    /// The coordinates of a parameter-space curve are those of its support, so
    /// the support decides whether its children are apart.
    pub(super) fn record_unjoined_composite(&mut self, sequence: u32) {
        self.unjoined_composites.insert(sequence);
    }

    pub(super) fn unjoined_composites(&self) -> &BTreeSet<u32> {
        &self.unjoined_composites
    }

    /// Records a Type 140 that took a likely side of its support. Its faces,
    /// which come later, can show that side.
    pub(super) fn record_assumed_offset_side(&mut self, sequence: u32) {
        self.assumed_offset_sides.insert(sequence);
    }

    pub(super) fn assumed_offset_sides(&self) -> &BTreeSet<u32> {
        &self.assumed_offset_sides
    }

    pub(crate) fn is_consumed_dependency(&self, sequence: u32) -> bool {
        self.consumed_dependencies.contains(&sequence)
    }

    pub(super) fn record_curve(&mut self, id: &CurveId, sequence: u32) {
        self.curves.insert(id.clone(), sequence);
    }

    pub(super) fn record_surface(&mut self, id: &SurfaceId, sequence: u32) {
        self.surfaces.insert(id.clone(), sequence);
    }

    pub(super) fn record_point(&mut self, id: &PointId, stem: &crate::ids::Stem) {
        if let Some(sequence) = stem.origin() {
            self.points.insert(id.clone(), sequence);
        }
    }

    pub(super) fn body(&self, id: &BodyId) -> Option<u32> {
        self.bodies.get(id).copied()
    }

    pub(super) fn face(&self, id: &FaceId) -> Option<u32> {
        self.faces.get(id).copied()
    }

    pub(crate) fn curve(&self, id: &CurveId) -> Option<u32> {
        self.curves.get(id).copied()
    }

    pub(crate) fn surface(&self, id: &SurfaceId) -> Option<u32> {
        self.surfaces.get(id).copied()
    }

    pub(crate) fn point(&self, id: &PointId) -> Option<u32> {
        self.points.get(id).copied()
    }

    pub(super) fn carrier(&self, carrier: CarrierRef<'_>) -> Option<u32> {
        match carrier {
            CarrierRef::Curve(id) => self.curve(id),
            CarrierRef::Surface(id) => self.surface(id),
            CarrierRef::Point(id) => self.point(id),
        }
    }

    fn points_at(&self, sequences: &BTreeSet<u32>) -> HashSet<&PointId> {
        if sequences.is_empty() {
            return HashSet::new();
        }
        self.points
            .iter()
            .filter(|(_, sequence)| sequences.contains(sequence))
            .map(|(id, _)| id)
            .collect()
    }

    pub(crate) fn body_neutral_form(&self, id: &BodyId) -> Option<u32> {
        self.body_neutral_forms.get(id).copied()
    }
}

pub(super) fn source_object(
    entry: &DirectoryEntry,
) -> Result<SourceObjectAssociation, cadmpeg_core::CodecError> {
    let object_id = SourceObjectId::new(entry.sequence).text();
    Ok(SourceObjectAssociation {
        geometry_role: Some(if entry.status.is_physically_dependent() {
            cadmpeg_ir::SourceGeometryRole::Support
        } else {
            cadmpeg_ir::SourceGeometryRole::Independent
        }),
        ..SourceObjectAssociation::new(
            cadmpeg_ir::codec_id!("iges"),
            cadmpeg_core::text::NonBlankString::new(object_id).ok_or_else(|| {
                cadmpeg_core::CodecError::malformed("source object_id must not be empty")
            })?,
        )
    })
}

const TYPE126_CHUNK: usize = 32;

fn stage_type126_entry(
    entry: &DirectoryEntry,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
    records: &BTreeMap<u32, &ParameterRecord>,
    global: &ProjectedGlobal,
    ctx: &DecodeContext<'_>,
) -> Result<(Vec<LossNote>, Option<FreeEdge>), CodecError> {
    let mut losses = Vec::new();
    let factor = global.length_factor_mm();
    let Some(record) = super::require_geometry_record(records, entry, &mut losses) else {
        return Ok((losses, None));
    };
    let Some(k) = record.count(1) else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("upper control-point index K is invalid"),
        );
        return Ok((losses, None));
    };
    let Some(degree) = record
        .integer(2)
        .and_then(|value| u32::try_from(value).ok())
    else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("basis degree M is invalid"),
        );
        return Ok((losses, None));
    };
    let degree_usize = index_from_u32(degree);
    if k < degree_usize {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("control-point count is smaller than degree plus one"),
        );
        return Ok((losses, None));
    }
    let flags = [
        record.integer(3),
        record.integer(4),
        record.integer(5),
        record.integer(6),
    ];
    if flags.iter().any(|flag| !matches!(flag, Some(0 | 1))) {
        super::push_attributed_loss(
            &mut losses,
            entry,
            crate::loss::IgesLossCode::SplineClaimRecovered,
            format_args!("one or more spline flags are not 0 or 1"),
        );
    }
    let Some(layout) = SplineLayout::<1>::declared(record) else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("spline field positions overflow"),
        );
        return Ok((losses, None));
    };
    let SplineLayout {
        pole_counts: [control_count],
        knots: [knots],
        weights,
        poles,
        range_start,
        ..
    } = layout;
    let (knot_start, weight_start, pole_start) = (knots.start, weights.start, poles.start);
    let collect_numbers = |fields: Range<usize>| -> Option<Vec<FiniteReal>> {
        fields
            .map(|index| record.number(index).and_then(FiniteReal::new))
            .collect()
    };
    let Some(finite_knots) = collect_numbers(knots) else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("knot vector is truncated or non-finite"),
        );
        return Ok((losses, None));
    };
    let domain_start = finite_knots[degree_usize];
    let domain_end = finite_knots[control_count];
    let raw_knots = finite_knots.into_iter().map(FiniteReal::get).collect();
    let Ok(knots) = KnotVector::new(raw_knots) else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("knot vector is decreasing"),
        );
        return Ok((losses, None));
    };
    let Some(native_weights) = collect_numbers(weights) else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("weight vector is truncated or non-finite"),
        );
        return Ok((losses, None));
    };
    let Some(native_weights) = native_weights
        .into_iter()
        .map(|weight| PositiveReal::try_from(weight).ok())
        .collect::<Option<Vec<_>>>()
    else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("weights are not strictly positive"),
        );
        return Ok((losses, None));
    };
    let precision = global.real_precision();
    let uncertainty = |index: usize, value: f64| record.number_uncertainty(index, value, precision);
    let equal_within_significance =
        |left_index: usize, left: f64, right_index: usize, right: f64| {
            (left - right).abs() <= uncertainty(left_index, left) + uncertainty(right_index, right)
        };
    let polynomial = check_spline_weight_claim(
        (record, entry),
        (weight_start, flags[2] == Some(1), "spline"),
        &native_weights,
        precision,
        &mut losses,
    );
    let Some(native_poles) = collect_numbers(poles) else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("control-point vector is truncated or non-finite"),
        );
        return Ok((losses, None));
    };
    let (Some(range_end), Some(range_end_index)) =
        (range_start.checked_add(2), range_start.checked_add(1))
    else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("parameter range field index overflows"),
        );
        return Ok((losses, None));
    };
    let Some(mut parameter_range) = collect_numbers(range_start..range_end) else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("parameter range is missing or non-finite"),
        );
        return Ok((losses, None));
    };
    let (Some(domain_start_index), Some(domain_end_index)) = (
        knot_start.checked_add(degree_usize),
        knot_start.checked_add(control_count),
    ) else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("knot domain field index overflows"),
        );
        return Ok((losses, None));
    };
    if parameter_range[0].get() < domain_start.get()
        && equal_within_significance(
            range_start,
            parameter_range[0].get(),
            domain_start_index,
            domain_start.get(),
        )
    {
        parameter_range[0] = domain_start;
    }
    if parameter_range[1].get() > domain_end.get()
        && equal_within_significance(
            range_end_index,
            parameter_range[1].get(),
            domain_end_index,
            domain_end.get(),
        )
    {
        parameter_range[1] = domain_end;
    }
    if IncreasingParameterInterval::between(parameter_range[0], parameter_range[1]).is_none() {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("parameter range lies outside the spline knot domain"),
        );
        return Ok((losses, None));
    }
    let Some(transform) =
        super::require_geometry_transform(entry, entries, records, global, ctx, &mut losses)?
    else {
        return Ok((losses, None));
    };
    let Some(control_points) = native_poles
        .chunks_exact(3)
        .map(|point| {
            transform.apply_point(Point3::new(
                point[0].get() * factor,
                point[1].get() * factor,
                point[2].get() * factor,
            ))
        })
        .collect::<Option<Vec<_>>>()
    else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Undecoded,
            format_args!("transformed control-point vector is non-finite"),
        );
        return Ok((losses, None));
    };
    let mut raw_control_points = Vec::new();
    raw_control_points.extend(native_poles.chunks_exact(3).map(|point| {
        Point3::new(
            point[0].get() * factor,
            point[1].get() * factor,
            point[2].get() * factor,
        )
    }));
    let plane_tolerance =
        spline_plane_tolerance(&raw_control_points, global.minimum_resolution_mm());
    let mut largest_uncertainty = 0.0_f64;
    for (offset, value) in native_poles.iter().enumerate() {
        let Some(index) = pole_start.checked_add(offset) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("control-point field index overflows"),
            );
            return Ok((losses, None));
        };
        largest_uncertainty = largest_uncertainty.max(uncertainty(index, value.get()));
    }
    let stored_tolerance = spline_plane_tolerance(
        &raw_control_points,
        4.0 * 3.0_f64.sqrt() * largest_uncertainty * factor,
    );
    let plane_under = |tolerance: Option<f64>| {
        tolerance.map_or(ControlPointPlane::NoUniquePlane, |tolerance| {
            classify_control_point_plane(&raw_control_points, tolerance)
        })
    };
    let plane = plane_under(plane_tolerance);
    let planar = flags[0] == Some(1);
    let plane_claim_valid = if planar {
        let normal_start = range_end;
        let normal = normal_start
            .checked_add(1)
            .zip(normal_start.checked_add(2))
            .and_then(|(normal_y, normal_z)| {
                record
                    .number(normal_start)
                    .zip(record.number(normal_y))
                    .zip(record.number(normal_z))
            })
            .map(|((x, y), z)| Vector3::new(x, y, z))
            .filter(|normal| {
                declared_unit_vector(record, normal_start, *normal, precision).is_some()
                    || distance_coincides(
                        (normal.norm() - 1.0).abs() * control_point_extent(&raw_control_points),
                        global.minimum_resolution_mm(),
                    )
            });
        normal
            .zip(plane_tolerance)
            .is_some_and(|(normal, tolerance)| {
                let length = normal.norm();
                length.is_finite()
                    && length > 0.0
                    && control_points_fit_plane(
                        &raw_control_points,
                        normal.scale(1.0 / length),
                        tolerance,
                    )
            })
    } else {
        !matches!(plane, ControlPointPlane::Unique(_))
            || !matches!(plane_under(stored_tolerance), ControlPointPlane::Unique(_))
    };
    if !plane_claim_valid {
        super::push_attributed_loss(&mut losses, entry,
        crate::loss::IgesLossCode::SplineClaimRecovered,
        format_args!("spline planarity or normal claim disagrees with its carrier; retained the serialized knots, poles, weights and active bounds"));
    }
    let weights = if polynomial {
        None
    } else {
        let mut values = Vec::new();
        values.extend(native_weights.into_iter().map(NonZeroReal::from));
        Some(values)
    };
    // IGES PROP4 is informational; neutral evaluation uses the
    // serialized active carrier without periodic parameter wrapping.
    let mut nurbs =
        match NurbsCurve::from_checked_lanes(degree, knots, control_points, weights, false) {
            Ok(nurbs) => nurbs,
            Err(error) => {
                super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Undecoded,
                    format_args!("spline cardinalities are inconsistent: {error}"),
                );
                return Ok((losses, None));
            }
        };
    let within_resolution = |bound: f64, excess: f64, inner: f64| -> Result<bool, CodecError> {
        if !(excess > 0.0
            && inner >= domain_start.get()
            && inner <= domain_end.get()
            && global.minimum_resolution_mm() > 0.0)
        {
            return Ok(false);
        }
        let Some(at_bound) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
            cadmpeg_ir::eval::decode::nurbs_curve_point_at(ctx, &nurbs, bound),
        )?)?
        else {
            return Ok(false);
        };
        let Some(at_inner) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
            cadmpeg_ir::eval::decode::nurbs_curve_point_at(ctx, &nurbs, inner),
        )?)?
        else {
            return Ok(false);
        };
        Ok(points_coincide(
            at_bound.get(),
            at_inner.get(),
            global.minimum_resolution_mm(),
        ))
    };
    if parameter_range[0].get() < domain_start.get() {
        let excess = domain_start.get() - parameter_range[0].get();
        if within_resolution(domain_start.get(), excess, domain_start.get() + excess)? {
            parameter_range[0] = domain_start;
        }
    }
    if parameter_range[1].get() > domain_end.get() {
        let excess = parameter_range[1].get() - domain_end.get();
        if within_resolution(domain_end.get(), excess, domain_end.get() - excess)? {
            parameter_range[1] = domain_end;
        }
    }
    let extended = IncreasingParameterInterval::between(parameter_range[0], parameter_range[1])
        .and_then(|interval| {
            let extended = extended_curve(&nurbs, interval.endpoints()).ok()?;
            Some((interval, extended))
        });
    let Some((parameter_interval, extended)) = extended else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("parameter range lies outside the spline knot domain"),
        );
        return Ok((losses, None));
    };
    if let Some(extended) = extended {
        nurbs = extended;
        super::push_attributed_loss(
            &mut losses,
            entry,
            crate::loss::IgesLossCode::SplineDomainExtended,
            format_args!(
                "the parameter range leaves the spline knot domain; the end spans are extended to \
                 the range"
            ),
        );
    }
    let Some(start) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
        cadmpeg_ir::eval::decode::nurbs_curve_point_at(ctx, &nurbs, parameter_range[0].get()),
    )?)?
    else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Undecoded,
            format_args!("spline start point cannot be evaluated"),
        );
        return Ok((losses, None));
    };
    let Some(end) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
        cadmpeg_ir::eval::decode::nurbs_curve_point_at(ctx, &nurbs, parameter_range[1].get()),
    )?)?
    else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Undecoded,
            format_args!("spline end point cannot be evaluated"),
        );
        return Ok((losses, None));
    };
    let endpoint_distance = start.distance(end.get());
    let closed = distance_coincides(endpoint_distance, global.minimum_resolution_mm());
    let closed_as_stored = stored_tolerance.is_some_and(|tolerance| endpoint_distance <= tolerance);
    if ![closed, closed_as_stored]
        .map(|closed| Some(i64::from(closed)))
        .contains(&flags[1])
    {
        super::push_attributed_loss(
            &mut losses,
            entry,
            crate::loss::IgesLossCode::SplineClaimRecovered,
            format_args!("closed spline flag disagrees with evaluated endpoints"),
        );
    }
    let staged = FreeEdge::stage(
        ctx,
        GEOMETRY_OPERATION,
        entry,
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)),
        FreeSpan {
            start,
            end: (!closed).then_some(end),
            parameter_range: Some(parameter_interval.endpoints()),
            tolerance: None,
        },
    )?;
    Ok((losses, Some(staged)))
}

pub(crate) fn project_geometry(
    ir: &mut CadIr,
    directory: &[DirectoryEntry],
    parameters: &[ParameterRecord],
    trailing: &TrailingPointers,
    global: &ProjectedGlobal,
    limits: ProjectionLimits,
    ctx: &DecodeContext<'_>,
) -> Result<Projection, CodecError> {
    let trailing_pointer_analysis = &trailing.analysis;
    let mut sequences = SourceSequences::default();
    let global_table = global.global_table();
    let admitted = |entry: &DirectoryEntry| {
        entry.status.use_flag(global_table).is_some_and(|use_flag| {
            base_geometry_use_flag_valid(entry.entity_type, entry.form, use_flag, global_table)
        }) && crate::profile::envelope_a_admits(entry.entity_type, entry.form, global_table)
    };
    let mut losses = Vec::new();
    for entry in directory {
        let Some(use_flag) = entry.status.use_flag(global_table) else {
            let push_loss = if base_geometry_table_entry(entry.entity_type, entry.form) {
                super::push_geometry_loss
            } else {
                super::push_entity_loss
            };
            push_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!(
                    "Entity Use Flag {:02} is outside the effective specification family",
                    entry.status.use_flag_code()
                ),
            );
            continue;
        };
        if !base_geometry_use_flag_valid(entry.entity_type, entry.form, use_flag, global_table) {
            super::push_geometry_loss(&mut losses, entry, Cause::Unreadable, format_args!(
                    "Entity Use Flag {:02} is outside the IGES 4.0 base geometry values 00, 01, 02, and 05",
                    entry.status.use_flag_code()
                ));
        } else if !entry.line_font.is_none_or(|font| {
            base_geometry_line_font_valid(entry.entity_type, entry.form, font, global_table)
        }) {
            super::push_attributed_loss(
                &mut losses,
                entry,
                IgesLossCode::DirectoryMetadataNoncanonical,
                format_args!(
                    "Directory D{} Line Font must be nonzero for this IGES 4.0 geometry entity; geometry retained",
                    entry.sequence,
                ),
            );
        }
    }
    let admitted_directory = if directory.iter().any(|entry| !admitted(entry)) {
        Some(
            directory
                .iter()
                .filter(|entry| admitted(entry))
                .cloned()
                .collect::<Vec<_>>(),
        )
    } else {
        None
    };
    let directory = admitted_directory.as_deref().unwrap_or(directory);
    let records = crate::parameter::by_directory(parameters);
    let entries = crate::directory::seq_index(directory);
    let mut decoded = BTreeSet::new();
    let mut boundary_vertex_derivations = Vec::new();
    let consumed = consumed_support_sequences(directory, &records);
    let mut analytic_surface_locations = BTreeSet::new();
    for entry in directory.iter().filter(|entry| {
        matches!(entry.entity_type, 190 | 192 | 194 | 196 | 198) && matches!(entry.form, 0 | 1)
    }) {
        if let Some(sequence) = records
            .get(&entry.sequence)
            .and_then(|record| super::pointer(record, 1))
        {
            analytic_surface_locations.insert(sequence);
        }
    }
    let mut free_vertices = Vec::new();
    let mut wire_edges = Vec::new();
    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 123 && entry.form == 0)
    {
        let Some(record) = super::require_geometry_record(&records, entry, &mut losses) else {
            continue;
        };
        let Some([x, y, z]) = super::record_numbers(
            record,
            1,
            entry,
            super::LossDomain::Geometry,
            &mut losses,
            "direction components are not numeric",
        ) else {
            continue;
        };
        let direction = Vector3::new(x, y, z);
        if !is_finite_nonzero_vector(direction) {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("direction is zero or non-finite"),
            );
            continue;
        }
        if !entry.status.is_physically_dependent() {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("Direction Entity is not marked physically dependent"),
            );
            continue;
        }
        if entry.transform != 0 {
            super::push_retained_geometry_loss(
                &mut losses,
                entry,
                format_args!("Direction Entity references a prohibited transformation"),
            );
        }
    }
    let owners = LazyCell::new(|| super::ownership::ArcOwners::new(directory, &records));
    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 100 && entry.form == 0)
    {
        let factor = global.length_factor_mm();
        let Some(record) = super::require_geometry_record(&records, entry, &mut losses) else {
            continue;
        };
        let mut values = [FiniteReal::ZERO; 7];
        let mut malformed = None;
        for (field_index, value) in (1_usize..=7).zip(values.iter_mut()) {
            match record.number(field_index).and_then(FiniteReal::new) {
                Some(number) => *value = number,
                None => malformed = Some(field_index),
            }
        }
        if let Some(index) = malformed {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("arc parameter {index} is not a finite number"),
            );
            continue;
        }
        let values = values.map(|value| value.get() * factor);
        let [plane_z, center_x, center_y, start_x, start_y, end_x, end_y] = values;
        let arc_radius = (start_x - center_x)
            .hypot(start_y - center_y)
            .max((end_x - center_x).hypot(end_y - center_y));
        let matrices = MatrixContext {
            definition_reach_mm: Some((center_x.hypot(center_y) + arc_radius).hypot(plane_z)),
            ..global.matrix_context()
        };
        let Some(transform) = super::require_geometry_transform_in(
            entry,
            &entries,
            &records,
            matrices,
            ctx,
            &mut losses,
        )?
        else {
            continue;
        };
        let Some(basis_x) = transform
            .apply_vector(Vector3::new(1.0, 0.0, 0.0))
            .map(cadmpeg_ir::scalar::FiniteVector3::get)
        else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("placement produces a non-finite vector"),
            );
            continue;
        };
        let Some(basis_y) = transform
            .apply_vector(Vector3::new(0.0, 1.0, 0.0))
            .map(cadmpeg_ir::scalar::FiniteVector3::get)
        else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("placement produces a non-finite vector"),
            );
            continue;
        };
        let scale_x = basis_x.norm();
        let scale_y = basis_y.norm();
        let scale_tolerance = scale_x.max(scale_y).max(1.0) * COMPUTATION_TOLERANCE;
        if !scale_x.is_finite()
            || !scale_y.is_finite()
            || (scale_x - scale_y).abs() > scale_tolerance
            || basis_x.dot(basis_y).abs() > scale_x * scale_y * COMPUTATION_TOLERANCE
        {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("affine placement does not preserve circular geometry"),
            );
            continue;
        }
        let Some(center) = transform.apply_point(Point3::new(values[1], values[2], values[0]))
        else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("placement produces a non-finite point"),
            );
            continue;
        };
        let Some(start) = transform.apply_point(Point3::new(values[3], values[4], values[0]))
        else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("placement produces a non-finite point"),
            );
            continue;
        };
        let Some(end) = transform.apply_point(Point3::new(values[5], values[6], values[0])) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("placement produces a non-finite point"),
            );
            continue;
        };
        let start_delta = start.vector_from(center.get());
        let end_delta = end.vector_from(center.get());
        let radius = start_delta.norm();
        let end_radius = end_delta.norm();
        let Some(ref_raw) = ({
            let n = start_delta.norm();
            (n.is_finite() && n > 0.0).then(|| start_delta.scale(1.0 / n))
        }) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("arc start point equals its center"),
            );
            continue;
        };
        let ref_direction = UnitVector3::normalized_by_reciprocal(start_delta);
        let ref_raw = ref_direction.map_or(ref_raw, |direction| *direction.as_raw());
        let Some(axis_raw) = ({
            let v = basis_x.cross(basis_y);
            let n = v.norm();
            (n.is_finite() && n > 0.0).then(|| v.scale(1.0 / n))
        }) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("arc placement collapses its plane"),
            );
            continue;
        };
        let axis = UnitVector3::normalized_by_reciprocal(basis_x.cross(basis_y));
        let axis_raw = axis.map_or(axis_raw, |direction| *direction.as_raw());
        let radius_tolerance = global
            .minimum_resolution_mm()
            .max(radius.max(end_radius).max(1.0) * COMPUTATION_TOLERANCE);
        if !end_radius.is_finite() || (end_radius - radius).abs() > radius_tolerance {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("arc start and terminate points have different radii"),
            );
            continue;
        }
        let Some(end_raw) = ({
            let n = end_delta.norm();
            (n.is_finite() && n > 0.0).then(|| end_delta.scale(1.0 / n))
        }) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("arc terminate point equals its center"),
            );
            continue;
        };
        let end_direction = UnitVector3::normalized_by_reciprocal(end_delta);
        let end_raw = end_direction.map_or(end_raw, |direction| *direction.as_raw());
        let mut angle = f64::rem_euclid(
            axis_raw
                .dot(ref_raw.cross(end_raw))
                .atan2(ref_raw.dot(end_raw)),
            std::f64::consts::TAU,
        );
        if angularly_equal(angle, 0.0)
            || (points_coincide(start.get(), end.get(), global.minimum_resolution_mm())
                && owners.closes(entry.sequence, angle))
        {
            angle = std::f64::consts::TAU;
        }
        let circle = cadmpeg_ir::geometry::analytic::CircleCurve::new(
            center,
            axis.and_then(|axis| {
                ref_direction.and_then(|reference| OrthonormalFrame3::from_units(axis, reference))
            })
            .ok_or_else(|| {
                CodecError::malformed(
                    "CircleCurve.axis/ref_direction must form an orthonormal frame",
                )
            })?,
            PositiveLength::new(radius).ok_or_else(|| {
                CodecError::malformed("CircleCurve.radius must be positive and finite")
            })?,
        );
        let closed = angle == std::f64::consts::TAU
            && points_coincide(start.get(), end.get(), global.minimum_resolution_mm());
        let staged = FreeEdge::stage(
            ctx,
            GEOMETRY_OPERATION,
            entry,
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)),
            FreeSpan {
                start,
                end: (!closed).then_some(end),
                parameter_range: Some([0.0, angle]),
                tolerance: None,
            },
        )?;
        wire_edges.push(staged.push(ir, &mut sequences));
        decoded.insert(entry.sequence);
    }
    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 116 && entry.form == 0)
    {
        let factor = global.length_factor_mm();
        let Some(record) = super::require_geometry_record(&records, entry, &mut losses) else {
            continue;
        };
        let Some([x, y, z]) = super::record_numbers(
            record,
            1,
            entry,
            super::LossDomain::Geometry,
            &mut losses,
            "X, Y, or Z is not numeric",
        ) else {
            continue;
        };
        if !point_display_symbol_valid(record, &entries, global.global_table()) {
            super::push_attributed_loss(&mut losses, entry, IgesLossCode::DisplayDataNotProjected,
                format_args!("Type 116 display symbol pointer is invalid for the effective specification family"));
        }
        emit_placed_point(
            entry,
            Point3::new(x * factor, y * factor, z * factor),
            &analytic_surface_locations,
            &mut WireProjectionInput {
                ir,
                directory,
                entries: &entries,
                records: &records,
                global,
                ctx,
                sequences: &mut sequences,
            },
            &mut decoded,
            &mut losses,
            &mut free_vertices,
        )?;
    }
    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 125 && (0..=4).contains(&entry.form))
    {
        let factor = global.length_factor_mm();
        let Some(record) = super::require_geometry_record(&records, entry, &mut losses) else {
            continue;
        };
        let Some([x, y]) = super::record_numbers(
            record,
            1,
            entry,
            super::LossDomain::Geometry,
            &mut losses,
            "X or Y reference coordinate is not numeric",
        ) else {
            continue;
        };
        let Some(x) = FiniteReal::new(x) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("X or Y reference coordinate is not finite"),
            );
            continue;
        };
        let Some(y) = FiniteReal::new(y) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("X or Y reference coordinate is not finite"),
            );
            continue;
        };
        let shape_parameters_valid = flash_shape_valid(
            entry.form,
            record.number(3),
            if entry.form == 1 {
                record.number_or(4, 0.0)
            } else {
                record.number(4)
            },
            if matches!(entry.form, 1 | 3) {
                record.number_or(5, 0.0)
            } else {
                record.number(5)
            },
        );
        if !shape_parameters_valid {
            super::push_attributed_loss(
                &mut losses,
                entry,
                IgesLossCode::DisplayDataNotProjected,
                format_args!(
                    "Type 125 flash shape parameters are incomplete or outside the shape domain"
                ),
            );
        }
        if entry.form == 0
            && !flash_form0_target_valid(
                record,
                &entries,
                &records,
                factor,
                global.minimum_resolution_mm(),
            )
        {
            super::push_attributed_loss(
                &mut losses,
                entry,
                IgesLossCode::DisplayDataNotProjected,
                format_args!("Type 125 Form 0 has no defining entity pointer that resolves to a live Directory entry that defines a closed area; the flash keeps its reference point and its shape stays native"),
            );
        }
        emit_placed_point(
            entry,
            Point3::new(x.get() * factor, y.get() * factor, 0.0),
            &analytic_surface_locations,
            &mut WireProjectionInput {
                ir,
                directory,
                entries: &entries,
                records: &records,
                global,
                ctx,
                sequences: &mut sequences,
            },
            &mut decoded,
            &mut losses,
            &mut free_vertices,
        )?;
    }
    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 110 && (0..=2).contains(&entry.form))
    {
        let factor = global.length_factor_mm();
        let Some(record) = super::require_geometry_record(&records, entry, &mut losses) else {
            continue;
        };
        let mut coordinates = [FiniteReal::ZERO; 6];
        let mut malformed = None;
        for (field_index, coordinate) in (1_usize..=6).zip(coordinates.iter_mut()) {
            match record.number(field_index).and_then(FiniteReal::new) {
                Some(value) => *coordinate = value,
                None => malformed = Some(field_index),
            }
        }
        if let Some(index) = malformed {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("endpoint coordinate {index} is not a finite number"),
            );
            continue;
        }
        let coordinates = coordinates.map(|coordinate| coordinate.get() * factor);
        let Some(transform) =
            super::require_geometry_transform(entry, &entries, &records, global, ctx, &mut losses)?
        else {
            continue;
        };
        let Some(start) =
            transform.apply_point(Point3::new(coordinates[0], coordinates[1], coordinates[2]))
        else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("placement produces a non-finite point"),
            );
            continue;
        };
        let Some(end) =
            transform.apply_point(Point3::new(coordinates[3], coordinates[4], coordinates[5]))
        else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("placement produces a non-finite point"),
            );
            continue;
        };
        let delta = end.vector_from(start.get());
        let length = delta.norm();
        if !length.is_finite() || length <= 0.0 {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("transformed endpoints are coincident or non-finite"),
            );
            continue;
        }
        let direction = UnitVector3::normalized_with_length(delta)
            .map(|(direction, _)| direction)
            .ok_or_else(|| CodecError::malformed("LineCurve.direction must have unit length"))?;
        let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Line(
            cadmpeg_ir::geometry::analytic::LineCurve::new(start, direction),
        ));
        if entry.form == 0 {
            let staged = FreeEdge::stage(
                ctx,
                GEOMETRY_OPERATION,
                entry,
                geometry,
                FreeSpan {
                    start,
                    end: Some(end),
                    parameter_range: Some([0.0, length]),
                    tolerance: None,
                },
            )?;
            wire_edges.push(staged.push(ir, &mut sequences));
        } else {
            let curve = crate::ids::curve(&crate::ids::Stem::directory(entry.sequence));
            sequences.record_curve(&curve, entry.sequence);

            ctx.charge_entities(1, GEOMETRY_OPERATION)?;
            ir.geometry.curves.push(Curve {
                source_object: Some(source_object(entry)?),
                ..Curve::new(curve, geometry)
            });
        }
        decoded.insert(entry.sequence);
    }
    let type126_entries: Vec<&DirectoryEntry> = directory
        .iter()
        .filter(|entry| entry.entity_type == 126 && (0..=5).contains(&entry.form))
        .collect();
    let mut commit_type126 =
        |entry: &DirectoryEntry, (entry_losses, staged): (Vec<LossNote>, Option<FreeEdge>)| {
            losses.extend(entry_losses);
            if let Some(staged) = staged {
                wire_edges.push(staged.push(ir, &mut sequences));
                decoded.insert(entry.sequence);
            }
        };
    let staged = ctx.try_map_chunks(&type126_entries, TYPE126_CHUNK, |ctx, entry| {
        match ctx.run_part(|| stage_type126_entry(entry, &entries, &records, global, ctx))? {
            Ok(staged) => Ok::<_, CodecError>(staged),
            Err(error) => {
                let mut entry_losses = Vec::new();
                super::push_geometry_loss(
                    &mut entry_losses,
                    entry,
                    Cause::Unreadable.of(&error),
                    format_args!("{error}"),
                );
                Ok((entry_losses, None))
            }
        }
    })?;
    for (entry, staged) in type126_entries.iter().zip(staged) {
        commit_type126(entry, staged);
    }
    let mut wire = WireProjectionInput {
        ir,
        directory,
        entries: &entries,
        records: &records,
        global,
        ctx,
        sequences: &mut sequences,
    };
    super::conics::project(&mut wire)?.merge_into(
        &mut decoded,
        &mut losses,
        &mut wire_edges,
        &mut free_vertices,
    );
    super::copious::project(&mut wire, limits)?.merge_into(
        &mut decoded,
        &mut losses,
        &mut wire_edges,
        &mut free_vertices,
    );
    super::splines::project(&mut wire)?.merge_into(
        &mut decoded,
        &mut losses,
        &mut wire_edges,
        &mut free_vertices,
    );
    super::composite::project(&mut wire, super::composite::CompositePass::Standard)?.merge_into(
        &mut decoded,
        &mut losses,
        &mut wire_edges,
        &mut free_vertices,
    );
    super::offsets::project(&mut wire)?.merge_into(
        &mut decoded,
        &mut losses,
        &mut wire_edges,
        &mut free_vertices,
    );
    super::composite::project(&mut wire, super::composite::CompositePass::Type130Children)?
        .merge_into(
            &mut decoded,
            &mut losses,
            &mut wire_edges,
            &mut free_vertices,
        );

    super::analytic_surfaces::project(ir, directory, parameters, global, ctx, &mut sequences)?
        .merge_into(&mut decoded, &mut losses);

    super::surfaces::project(ir, directory, parameters, global, ctx, &mut sequences)?
        .merge_into(&mut decoded, &mut losses);

    let mut free_geometry_shell = None;
    if !wire_edges.is_empty() || !free_vertices.is_empty() {
        ctx.charge_entities(3, "iges_geometry_wire_topology")?;
        let stem = crate::ids::Stem::word(crate::ids::Word::FreeGeometry);
        let ids = WireBodyIds {
            body: crate::ids::body(&stem),
            region: crate::ids::region(&stem),
            shell: crate::ids::shell(&stem),
        };
        free_geometry_shell = Some(ids.shell.clone());
        if let Some(body) = ir.geometry.push_wire_body(ids, wire_edges, free_vertices) {
            body.name = Some("IGES free geometry".into());
        }
    }

    let (trimming_projection, trimming_vertex_derivations) = super::trimming::project(
        ir,
        directory,
        parameters,
        global,
        limits,
        ctx,
        &mut sequences,
    )?;

    boundary_vertex_derivations.extend(trimming_vertex_derivations);
    trimming_projection.merge_into(&mut decoded, &mut losses);

    let mut supports = BTreeMap::new();
    let trimmed_faces = ir.geometry.faces.len();
    super::brep::project(
        ir,
        directory,
        parameters,
        global,
        ctx,
        &mut sequences,
        &mut supports,
    )?
    .merge_into(&mut decoded, &mut losses);
    losses.extend(super::surfaces::offset_side::charge_assumed(
        ir,
        &ir.geometry.faces[trimmed_faces..],
        &entries,
        global,
        &sequences,
        ctx,
    )?);

    super::csg::project(ir, directory, parameters, global, ctx)?
        .merge_into(&mut decoded, &mut losses);

    let super::structure::StructureProjection {
        outcome: structure_projection,
        placement_rejections,
        root_occurrences,
    } = super::structure::project(
        ir,
        super::structure::ProjectInputs {
            directory,
            parameters,
            trailing_pointer_analysis,
            property_owners: &trailing.property_owners,
            global,
            limits,
        },
        ctx,
        &mut sequences,
    )?;
    structure_projection.merge_into(&mut decoded, &mut losses);
    if let Some(shell) = free_geometry_shell {
        free_geometry::retain_independent(ir, &shell, &entries, &mut sequences);
    }

    let locations = sequences.points_at(&analytic_surface_locations);
    if !locations.is_empty() {
        let mut vertex_points = HashSet::new();
        for vertex in &ir.geometry.vertices {
            if locations.contains(&vertex.point) {
                vertex_points.insert(&vertex.point);
            }
        }
        ir.geometry
            .points
            .retain(|point| !locations.contains(&point.id) || vertex_points.contains(&point.id));
    }

    let (outcome, line_colors) = super::presentation::project(
        ir,
        directory,
        parameters,
        trailing_pointer_analysis,
        global,
        ctx,
        &super::presentation::Earlier {
            sequences: &sequences,
            admitted: &decoded,
        },
    )?;
    outcome.merge_into(&mut decoded, &mut losses);

    let mut drawings = Vec::new();
    super::drawing::project(
        directory,
        parameters,
        trailing_pointer_analysis,
        global,
        ctx,
        &mut drawings,
    )?
    .merge_into(&mut decoded, &mut losses);

    let mut notes = Vec::new();
    let outcome = super::annotation::project(
        ir,
        directory,
        parameters,
        global,
        ctx,
        &mut super::annotation::notes::Sink {
            pending: &mut notes,
            decoded: &decoded,
            trailing_pointer_analysis,
            line_colors: &line_colors,
            drawings: &mut drawings,
        },
    )?;
    outcome.merge_into(&mut decoded, &mut losses);
    super::settle_given_up(&mut losses, &decoded);

    Ok(Projection {
        placement_rejections,
        root_occurrences,
        decoded,
        consumed,
        losses,
        boundary_vertex_derivations,
        sequences,
        supports,
        drawings,
        notes,
    })
}

mod free_geometry;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod curve_ends_overflow_tests {
    use crate::loss::IgesLossCode;
    use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};
    use crate::test_support::{code_count, decode};

    #[test]
    fn type125_form0_copious_target_count_overflow_does_not_panic_or_wrap() {
        for (form, params) in [
            (11, "106,1,9223372036854775807,0,0,0;"),
            (12, "106,2,6148914691236517206,0,0,0;"),
            (63, "106,1,9223372036854775807,0,0,0;"),
        ] {
            let result = decode(owned_test_file(&[
                OwnedTestEntity::new(125, 0, "FLASH", "00000000", "125,1,2,0,0,0,3;"),
                OwnedTestEntity::new(106, form, "TARGET", "00000000", params),
            ]));
            assert_eq!(
                code_count(result.report(), IgesLossCode::DisplayDataNotProjected),
                1,
                "form {form}: {:?}",
                result.report().losses
            );
        }
    }

    #[test]
    fn surface_parameter_bounds_recovers_part_scoped_recursion_limit() {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let mut policy = cadmpeg_core::decode::DecodePolicy::service();
        policy.limits.max_recursion_depth = 0;
        let (ctx, _) =
            cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let ir = cadmpeg_ir::CadIr::empty();
        let index = cadmpeg_ir::index::ModelIndex::build(&ir);
        let surface_id =
            cadmpeg_ir::ids::SurfaceId::mint("test:model:surface#0").expect("valid id");
        assert_eq!(
            super::super::trimming::surface_parameter_bounds(&index, &surface_id, &ctx).unwrap(),
            None
        );
        assert!(
            ctx.resource_refusal().is_none(),
            "part-scoped recursion limit must not fuse the session"
        );
    }
}
