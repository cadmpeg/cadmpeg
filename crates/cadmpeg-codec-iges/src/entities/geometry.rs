// SPDX-License-Identifier: Apache-2.0
//! Point and analytic curve entity projection.

use super::curve_conversion::angularly_equal;
use crate::directory::{DirectoryEntry, Subordinate, UseFlag};
use crate::global::{GlobalTable, ProjectedGlobal, RealPrecision};
use crate::loss::IgesLossCode;
use crate::parameter::{ParameterRecord, TrailingPointers};
use cadmpeg_core::decode::{index_from_u32, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::geometry::{
    nurbs::{KnotVector, NurbsCurve},
    Curve, CurveGeometry, SolvedCurveGeometry,
};
use cadmpeg_ir::ids::{BodyId, CurveId, EdgeId, FaceId, PointId, SurfaceId, VertexId};
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, NonZeroReal, PositiveLength, PositiveReal};
use cadmpeg_ir::topology::{
    Body, BodyKind, Edge, IncreasingParameterInterval, Point, Region, Shell, Vertex,
};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::units::{OrthonormalFrame3, UnitVector3};
use cadmpeg_ir::unknown::part::Cause;
use cadmpeg_ir::{CadIr, SourceObjectAssociation};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt;

// resource-cap: MAX_TRANSFORM_DEPTH = 4
const MAX_TRANSFORM_DEPTH: usize = 64;
const COMPUTATION_TOLERANCE: f64 = 64.0 * f64::EPSILON;
const CURVE_PLANE_NORMAL_EPSILON: f64 = 1.0e-10;

pub(crate) fn curve_is_line(curve: &Curve) -> bool {
    // PlacedCurve construction bounds the transformed basis chain.
    fn is_line(geometry: &SolvedCurveGeometry) -> bool {
        match geometry {
            SolvedCurveGeometry::Line(_) => true,
            SolvedCurveGeometry::Transformed(placed) => is_line(placed.basis()),
            _ => false,
        }
    }
    curve.geometry.solved().is_some_and(is_line)
}

pub(super) fn planar_polyline_has_self_intersection(points: &[[f64; 2]]) -> bool {
    if points.len() < 3 {
        return false;
    }
    let last = points.len() - 1;
    let point_at = |index: usize| {
        if index == last {
            points[0]
        } else {
            points[index]
        }
    };
    for first_index in 0..last {
        for second_index in first_index + 1..last {
            let allowed_endpoint = if second_index == first_index + 1 {
                Some(point_at(second_index))
            } else if first_index == 0 && second_index + 1 == last {
                Some(points[0])
            } else {
                None
            };
            if planar_segments_intersect_beyond_endpoint(
                [point_at(first_index), point_at(first_index + 1)],
                [point_at(second_index), point_at(second_index + 1)],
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
    coincident: impl Fn(&T, &T) -> bool,
) -> bool {
    for (first, left) in points.iter().enumerate() {
        for (second, right) in points.iter().enumerate().skip(first + 1) {
            if first == 0 && second + 1 == points.len() {
                continue;
            }
            if coincident(left, right) {
                return true;
            }
        }
    }
    false
}

/// Point pairs that the planar polyline checks of one projection pass compare.
///
/// The duplicate, self-intersection, ring-intersection and containment checks
/// compare every pair of their points, and many items may name one boundary.
/// An item whose pairs do not fit the remainder is not checked; its caller
/// drops that item and reports a geometry loss naming this limit.
// resource-cap: MAX_PLANAR_POINT_PAIRS = 4
pub(super) const MAX_PLANAR_POINT_PAIRS: usize = 1 << 30;

/// The caps a geometry projection applies: [`MAX_PLANAR_POINT_PAIRS`] and
/// the trimming pass's `MAX_BOUNDARY_CLUSTER_ENDPOINTS` unless a test lowers
/// them.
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

/// The point-pair allowance of one projection pass's planar polyline checks.
pub(super) struct PlanarPairBudget(cadmpeg_core::decode::WorkBudget);

impl PlanarPairBudget {
    pub(super) fn new(limits: ProjectionLimits) -> Self {
        Self(cadmpeg_core::decode::WorkBudget::new(
            limits.planar_point_pairs,
        ))
    }

    pub(super) fn remaining(&self) -> usize {
        self.0.remaining()
    }

    /// Charges the pairs of `points` points, or charges nothing and answers
    /// `false` when they do not fit the remainder, so later items still fit.
    pub(super) fn admit(&self, points: usize) -> bool {
        points
            .checked_mul(points)
            .is_some_and(|pairs| pairs <= self.0.remaining() && self.0.charge_by(pairs))
    }
}

pub(super) fn planar_segments_contain_point(point: [f64; 2], segment: [[f64; 2]; 2]) -> bool {
    planar_point_on_segment(point, segment[0], segment[1])
}

pub(super) fn plane_coordinates(
    points: &[Point3],
    plane: (Point3, Vector3),
) -> Option<Vec<[f64; 2]>> {
    let normal = plane.1.unit()?;
    let reference = if normal.x.abs() <= normal.y.abs() && normal.x.abs() <= normal.z.abs() {
        Vector3::new(1.0, 0.0, 0.0)
    } else if normal.y.abs() <= normal.z.abs() {
        Vector3::new(0.0, 1.0, 0.0)
    } else {
        Vector3::new(0.0, 0.0, 1.0)
    };
    let u_axis = normal.cross(reference).unit()?;
    let v_axis = normal.cross(u_axis).unit()?;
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

/// The points of a degree-one curve at the parameters that fix its polyline over
/// `range`. A pole weight that `rejects_weight` accepts gives `None`.
pub(super) fn linear_nurbs_points(
    nurbs: &NurbsCurve,
    range: [f64; 2],
    rejects_weight: impl Fn(f64) -> bool,
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<Point3>>, CodecError> {
    if (0..nurbs.pole_count()).any(|index| {
        nurbs
            .pole_rows()
            .weight_at(index)
            .is_some_and(&rejects_weight)
    }) {
        return Ok(None);
    }
    let Some(parameters) = linear_nurbs_parameters(
        nurbs.degree(),
        nurbs.knots(),
        nurbs.pole_count(),
        nurbs.periodic(),
        range,
    ) else {
        return Ok(None);
    };
    let mut points = Vec::new();
    for parameter in parameters {
        let Some(point) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
            cadmpeg_ir::eval::decode::nurbs_curve_point_at(ctx, nurbs, parameter),
        )?)?
        else {
            return Ok(None);
        };
        points.push(point.get());
    }
    Ok(Some(points))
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
    planar_cross(start, end, point) == 0.0
        && point[0] >= start[0].min(end[0])
        && point[0] <= start[0].max(end[0])
        && point[1] >= start[1].min(end[1])
        && point[1] <= start[1].max(end[1])
}

fn planar_segments_intersect_beyond_endpoint(
    first: [[f64; 2]; 2],
    second: [[f64; 2]; 2],
    allowed_endpoint: Option<[f64; 2]>,
) -> bool {
    let [a, b] = first;
    let [c, d] = second;
    let orientations = [
        planar_cross(a, b, c),
        planar_cross(a, b, d),
        planar_cross(c, d, a),
        planar_cross(c, d, b),
    ];
    let opposite =
        |left: f64, right: f64| (left > 0.0 && right < 0.0) || (left < 0.0 && right > 0.0);
    if opposite(orientations[0], orientations[1]) && opposite(orientations[2], orientations[3]) {
        return true;
    }

    let mut contacts = [(c, orientations[0]), (d, orientations[1])]
        .into_iter()
        .filter_map(|(point, orientation)| {
            (orientation == 0.0 && planar_point_on_segment(point, a, b)).then_some(point)
        })
        .chain(
            [(a, orientations[2]), (b, orientations[3])]
                .into_iter()
                .filter_map(|(point, orientation)| {
                    (orientation == 0.0 && planar_point_on_segment(point, c, d)).then_some(point)
                }),
        );
    contacts.any(|point| Some(point) != allowed_endpoint)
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
    entries: &BTreeMap<u32, &DirectoryEntry>,
    global_table: GlobalTable,
) -> bool {
    match record.value(4) {
        None | Some(crate::parameter::TokenValue::Omitted) => true,
        Some(crate::parameter::TokenValue::Integer(0)) => true,
        Some(crate::parameter::TokenValue::Integer(sequence)) => {
            u32::try_from(*sequence).ok().is_some_and(|sequence| {
                sequence % 2 == 1
                    && entries.get(&sequence).is_some_and(|target| {
                        target.form == 0
                            && point_display_symbol_type_allowed(target.entity_type, global_table)
                    })
            })
        }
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
        record.number(first + 1)?,
        planar.map_or_else(|| record.number(first + 2), Some)?,
    ];
    point.iter().all(|value| value.is_finite()).then_some(point)
}

fn parameter_index(record: &ParameterRecord, index: usize) -> Option<usize> {
    usize::try_from(record.integer(index)?).ok()
}

fn clamped_spline_ends(record: &ParameterRecord) -> Option<CurveEnds> {
    let upper = parameter_index(record, 1)?;
    let degree = parameter_index(record, 2)?;
    let knots = 7_usize;
    let knot_count = upper.checked_add(degree)?.checked_add(2)?;
    let first_knot = record.number(knots)?;
    let last_knot = record.number(knots.checked_add(knot_count)?.checked_sub(1)?)?;
    for offset in 0..=degree {
        if record.number(knots + offset)? != first_knot
            || record.number(knots + knot_count - 1 - offset)? != last_knot
        {
            return None;
        }
    }
    let poles = knots
        .checked_add(knot_count)?
        .checked_add(upper.checked_add(1)?)?;
    let last = poles.checked_add(upper.checked_mul(3)?)?;
    Some((
        parameter_point(record, poles, None)?,
        parameter_point(record, last, None)?,
    ))
}

/// The start and end points of a curve entity in its own definition space.
/// `None` where the entity is no curve of a kind that this reads, or where a
/// value needed is not a finite number.
///
/// `members` holds the ends of each composite member read so far, by its
/// sequence and depth.
fn curve_ends(
    sequence: u32,
    entries: &BTreeMap<u32, &DirectoryEntry>,
    records: &BTreeMap<u32, &ParameterRecord>,
    depth: usize,
    members: &mut BTreeMap<(u32, usize), Option<CurveEnds>>,
) -> Option<CurveEnds> {
    let entry = entries.get(&sequence)?;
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
                    parameter_point(record, 4 + 2 * index, Some(record.number(3)?))
                } else {
                    parameter_point(record, 3 + 3 * index, None)
                }
            };
            Some((point(0)?, point(count - 1)?))
        }
        (112, 0) => {
            let segments = parameter_index(record, 4).filter(|count| *count > 0)?;
            let coefficients = 6_usize.checked_add(segments)?;
            let terminal = coefficients.checked_add(segments.checked_mul(12)?)?;
            let start = [
                record.number(coefficients)?,
                record.number(coefficients + 4)?,
                record.number(coefficients + 8)?,
            ];
            let end = [
                record.number(terminal)?,
                record.number(terminal + 4)?,
                record.number(terminal + 8)?,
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
            let mut member = |index: usize| {
                let pointer = u32::try_from(record.integer(index)?).ok()?;
                if pointer % 2 != 1 {
                    return None;
                }
                let key = (pointer, depth + 1);
                if let Some(ends) = members.get(&key) {
                    return *ends;
                }
                let ends = curve_ends(pointer, entries, records, depth + 1, members);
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
    entries: &BTreeMap<u32, &DirectoryEntry>,
    records: &BTreeMap<u32, &ParameterRecord>,
    length_factor_mm: f64,
    minimum_resolution_mm: f64,
) -> bool {
    let Some(sequence) = record
        .integer(6)
        .and_then(|pointer| u32::try_from(pointer).ok())
        .filter(|pointer| pointer % 2 == 1)
    else {
        return false;
    };
    let Some(target) = entries.get(&sequence) else {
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
        spline_endpoints_coincide(distance, minimum_resolution_mm)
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
    /// The unit normal of the one plane that holds the control points.
    Unique(Vector3),
    NonPlanar,
    NoUniquePlane,
}

/// The tolerance of a Type 126 planarity claim: the Global minimum resolution,
/// or `64ε` times the largest distance of a control point from the first, and
/// at least `64ε`, where that is larger. `None` where a distance is not finite:
/// the control points then define no plane.
pub(crate) fn spline_plane_tolerance(points: &[Point3], minimum_resolution: f64) -> Option<f64> {
    let mut point_scale = 1.0_f64;
    for point in points.iter().skip(1) {
        let distance = point.distance(points[0]);
        if !distance.is_finite() {
            return None;
        }
        point_scale = point_scale.max(distance);
    }
    Some(minimum_resolution.max(point_scale * COMPUTATION_TOLERANCE))
}

/// Whether the active-range endpoints of a Type 126 curve coincide, which its
/// `PROP2` states.
pub(crate) fn spline_endpoints_coincide(distance: f64, minimum_resolution: f64) -> bool {
    distance == 0.0 || distance < minimum_resolution
}

pub(crate) fn classify_control_point_plane(points: &[Point3], tolerance: f64) -> ControlPointPlane {
    let Some(origin) = points.first().copied() else {
        return ControlPointPlane::NoUniquePlane;
    };
    let Some((first_direction, first_length)) = points.iter().skip(1).find_map(|point| {
        let direction = point.vector_from(origin);
        let length = direction.norm();
        (length.is_finite() && length > tolerance).then_some((direction, length))
    }) else {
        return ControlPointPlane::NoUniquePlane;
    };
    let Some(normal) = points.iter().skip(1).find_map(|point| {
        let candidate = first_direction.cross(point.vector_from(origin));
        let length = candidate.norm();
        (length.is_finite() && length > tolerance * first_length).then_some(candidate)
    }) else {
        return ControlPointPlane::NoUniquePlane;
    };
    let normal_length = normal.norm();
    if !normal_length.is_finite() || normal_length <= 0.0 {
        return ControlPointPlane::NonPlanar;
    }
    let normal = normal.scale(1.0 / normal_length);
    if points
        .iter()
        .skip(1)
        .any(|point| normal.dot(point.vector_from(origin)).abs() > tolerance)
    {
        ControlPointPlane::NonPlanar
    } else {
        ControlPointPlane::Unique(normal)
    }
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
    let (control_count, pole_start) = (|| {
        let control_count = record.count(1)?.checked_add(1)?;
        let degree = usize::try_from(record.integer(2)?).ok()?;
        let knot_count = control_count.checked_add(degree)?.checked_add(1)?;
        let weight_start = 7usize.checked_add(knot_count)?;
        let pole_start = weight_start.checked_add(control_count)?;
        let pole_value_count = control_count.checked_mul(3)?;
        let range_start = pole_start.checked_add(pole_value_count)?;
        (record.parameter_end() >= range_start.checked_add(2)?)
            .then_some((control_count, pole_start))
    })()?;
    let mut controls = Vec::new();
    for point in 0..control_count {
        let mut coordinates = [DeclaredInterval::around(0.0, 0.0); 3];
        for (coordinate, value) in coordinates.iter_mut().enumerate() {
            let index = point
                .checked_mul(3)
                .and_then(|offset| pole_start.checked_add(offset))
                .and_then(|offset| offset.checked_add(coordinate))?;
            let number = record.number(index)?;
            *value = DeclaredInterval::around(
                number,
                record.number_uncertainty(index, number, precision),
            );
        }
        controls.push(coordinates);
    }
    Some(controls)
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
        for second in first + 1..values.len() {
            let second_interval = DeclaredInterval::around(values[second], uncertainties[second]);
            let Some(span) = cadmpeg_core::convert::f64_from_index(second - first) else {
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

/// The normalized finite vector, when its length is nonzero and finite.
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
    // CADIR admission for an IGES unit-vector field uses its declared-real
    // interval; IGES defines no separate receiver epsilon.
    let normalized = unit_vector(vector)?;
    let values = [vector.x, vector.y, vector.z];
    let components = std::array::from_fn::<_, 3, _>(|offset| {
        DeclaredInterval::around(
            values[offset],
            record.number_uncertainty(start + offset, values[offset], precision),
        )
    });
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
    // The same CADIR policy admits an orthogonal pair when its dot-product
    // interval contains zero.
    let left_values = [left.x, left.y, left.z];
    let right_values = [right.x, right.y, right.z];
    let left = std::array::from_fn::<_, 3, _>(|offset| {
        DeclaredInterval::around(
            left_values[offset],
            record.number_uncertainty(left_start + offset, left_values[offset], precision),
        )
    });
    let right = std::array::from_fn::<_, 3, _>(|offset| {
        DeclaredInterval::around(
            right_values[offset],
            record.number_uncertainty(right_start + offset, right_values[offset], precision),
        )
    });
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
    // CADIR admission for the IGES Type 124 invariants uses declared-real
    // intervals; IGES does not define a separate receiver epsilon.
    let columns = std::array::from_fn::<_, 3, _>(|column| {
        [
            coefficient_intervals[column],
            coefficient_intervals[3 + column],
            coefficient_intervals[6 + column],
        ]
    });
    if columns
        .into_iter()
        .any(|column| !interval_squared_norm(column).contains(1.0))
        || [(0, 1), (0, 2), (1, 2)]
            .into_iter()
            .any(|(left, right)| !interval_dot(columns[left], columns[right]).contains(0.0))
    {
        return Err(DeclaredTransformFrameError::NotOrthonormal);
    }

    let interval = |row: usize, column: usize| coefficient_intervals[row * 3 + column];
    let determinant_interval = interval(0, 0)
        .multiply(
            interval(1, 1)
                .multiply(interval(2, 2))
                .subtract(interval(1, 2).multiply(interval(2, 1))),
        )
        .subtract(
            interval(0, 1).multiply(
                interval(1, 0)
                    .multiply(interval(2, 2))
                    .subtract(interval(1, 2).multiply(interval(2, 0))),
            ),
        )
        .add(
            interval(0, 2).multiply(
                interval(1, 0)
                    .multiply(interval(2, 1))
                    .subtract(interval(1, 1).multiply(interval(2, 0))),
            ),
        );
    determinant_interval
        .contains(expected_determinant)
        .then_some(())
        .ok_or(DeclaredTransformFrameError::WrongDeterminant)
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
                 declared numeric precision"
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
    /// The transformation entity that has no Directory Entry in the
    /// projection.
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

/// [`resolve_transform`] of the matrix that `entry` names, on a fresh path.
pub(crate) fn entry_transform(
    entry: &DirectoryEntry,
    entries: &BTreeMap<u32, &DirectoryEntry>,
    records: &BTreeMap<u32, &ParameterRecord>,
    length_factor: f64,
    precision: RealPrecision,
    ctx: &DecodeContext<'_>,
) -> Result<Transform, TransformResolutionError> {
    resolve_transform(
        entry.transform,
        entries,
        records,
        length_factor,
        precision,
        &mut BTreeSet::new(),
        ctx,
    )
}

pub(crate) fn resolve_transform(
    sequence: i64,
    entries: &BTreeMap<u32, &DirectoryEntry>,
    records: &BTreeMap<u32, &ParameterRecord>,
    length_factor: f64,
    precision: RealPrecision,
    path: &mut BTreeSet<u32>,
    ctx: &DecodeContext<'_>,
) -> Result<Transform, TransformResolutionError> {
    if sequence == 0 {
        return Ok(Transform::identity());
    }
    let sequence = u32::try_from(sequence).map_err(|_| {
        TransformFailure::Literal("transformation pointer is not a positive sequence")
    })?;
    if sequence % 2 == 0 {
        return Err("transformation pointer names an even Directory sequence".into());
    }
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
            .get(&sequence)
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
        for (index, value) in values.iter_mut().enumerate() {
            let number =
                record
                    .number(index + 1)
                    .ok_or(TransformFailure::NonNumericCoefficient {
                        sequence,
                        index: index + 1,
                    })?;
            *value =
                FiniteReal::new(number).ok_or(TransformFailure::NonFiniteCoefficient(sequence))?;
        }
        let mut values = values.map(FiniteReal::get);
        for index in [3, 7, 11] {
            values[index] *= length_factor;
        }
        let coefficient_intervals = std::array::from_fn::<_, 9, _>(|offset| {
            let row = offset / 3;
            let column = offset % 3;
            let value_index = row * 4 + column;
            DeclaredInterval::around(
                values[value_index],
                record.number_uncertainty(value_index + 1, values[value_index], precision),
            )
        });
        let expected_determinant = if entry.form == 0 { 1.0 } else { -1.0 };
        match validate_declared_transform_frame(coefficient_intervals, expected_determinant) {
            Ok(()) => {}
            Err(DeclaredTransformFrameError::NotOrthonormal) => {
                return Err(TransformFailure::NotOrthonormal(sequence).into());
            }
            Err(DeclaredTransformFrameError::WrongDeterminant) => {
                return Err(TransformFailure::WrongDeterminant {
                    sequence,
                    form: entry.form,
                }
                .into());
            }
        }

        let raw_columns = [
            Vector3::new(values[0], values[4], values[8]),
            Vector3::new(values[1], values[5], values[9]),
            Vector3::new(values[2], values[6], values[10]),
        ];
        let first = {
            let v = raw_columns[0];
            let n = v.norm();
            (n.is_finite() && n > 0.0).then(|| v.scale(1.0 / n))
        }
        .ok_or(TransformFailure::FirstAxis(sequence))?;
        let second_projection = first.dot(raw_columns[1]);
        let second_residual = raw_columns[1] - first.scale(second_projection);
        let second = {
            let n = second_residual.norm();
            (n.is_finite() && n > 0.0).then(|| second_residual.scale(1.0 / n))
        }
        .ok_or(TransformFailure::SecondAxis(sequence))?;
        let perpendicular = first.cross(second);
        let third = perpendicular.scale(expected_determinant);
        let local = Transform::affine([
            [first.x, second.x, third.x, values[3]],
            [first.y, second.y, third.y, values[7]],
            [first.z, second.z, third.z, values[11]],
        ])
        .ok_or(TransformFailure::NonFiniteScaled(sequence))?;
        let parent = resolve_transform(
            entry.transform,
            entries,
            records,
            length_factor,
            precision,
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

/// One sub-projector's result: the directory sequences whose records emitted
/// a neutral entity, and the losses the pass charged. The generic retention
/// pass spares a record only when it is decoded, consumed, or already
/// attributed, so membership in `decoded` is what marks projection success.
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

/// The complete derivation of one neutral vertex created by boundary sewing.
#[derive(Debug, Clone)]
pub(crate) struct BoundaryVertexDerivation {
    pub(crate) source_entity: String,
    pub(crate) vertex: VertexId,
    pub(crate) representative: FinitePoint3,
    pub(crate) tolerance: f64,
    pub(crate) source_endpoints: Vec<BoundaryVertexSourceEndpoint>,
}

// The `merge_into` drains on the outcome types take `self` by value: every
// field a sub-projector returns has to be handed to an accumulator, so an
// outcome field cannot be dropped silently at the merge site. The accumulator
// element types are pairwise distinct, so arguments cannot be transposed.
impl ProjectionOutcome {
    fn merge_into(self, decoded: &mut BTreeSet<u32>, losses: &mut Vec<LossNote>) {
        for sequence in self.decoded {
            decoded.insert(sequence);
        }

        losses.extend(self.losses);
    }
}

/// A curve projector's result: the two-field outcome extended with the edges
/// the caller collects into the free-geometry wire shell.
pub(super) struct WireProjectionOutcome {
    pub(super) decoded: BTreeSet<u32>,
    pub(super) losses: Vec<LossNote>,
    pub(super) wire_edges: Vec<EdgeId>,
}

impl WireProjectionOutcome {
    fn merge_into(
        self,
        decoded: &mut BTreeSet<u32>,
        losses: &mut Vec<LossNote>,
        wire_edges: &mut Vec<EdgeId>,
    ) {
        for sequence in self.decoded {
            decoded.insert(sequence);
        }

        losses.extend(self.losses);

        wire_edges.extend(self.wire_edges);
    }
}

#[derive(Default)]
pub(crate) struct Projection {
    pub(crate) placement_rejections: BTreeMap<u32, super::structure::PlacementRejection>,
    pub(crate) decoded: BTreeSet<u32>,
    /// Source records consumed as construction data without a standalone
    /// neutral entity. The generic retention pass suppresses its loss for
    /// these records; membership here is the only suppression channel.
    pub(crate) consumed: BTreeSet<u32>,
    pub(crate) losses: Vec<LossNote>,
    pub(crate) boundary_vertex_derivations: Vec<BoundaryVertexDerivation>,
    /// The Directory sequence each projected record was decoded from.
    pub(crate) sequences: SourceSequences,
    /// For each parsed explicit B-rep input entity, the entities that read
    /// it. An input that a given-up entity reads is dropped with it.
    pub(crate) supports: BTreeMap<u32, BTreeSet<u32>>,
    /// The view and sheet records of the drawing pass, views first, for
    /// [`super::drawing::admit`] once every other record is charged.
    pub(crate) drawings: Vec<super::drawing::PendingDrawing>,
    /// The note presentations of the annotation pass, for
    /// [`super::annotation::notes::admit`] once every other record is
    /// charged.
    pub(crate) notes: Vec<super::annotation::notes::PendingNote>,
}

fn positive_sequence(value: i64) -> Option<u32> {
    u32::try_from(value)
        .ok()
        .filter(|sequence| sequence % 2 == 1)
}

fn consumed_support_sequences(
    directory: &[DirectoryEntry],
    records: &BTreeMap<u32, &ParameterRecord>,
) -> BTreeSet<u32> {
    let entries = crate::directory::by_sequence(directory);
    let mut transform_sequences = BTreeSet::new();
    for entry in directory {
        if let Some(sequence) = positive_sequence(entry.transform).filter(|sequence| {
            entries
                .get(sequence)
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
        for index in 0..count.min(record.parameter_end()) {
            if let Some(sequence) = record
                .integer(2 + count + index)
                .and_then(positive_sequence)
                .filter(|sequence| {
                    entries
                        .get(sequence)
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
                    .and_then(positive_sequence)
                    .filter(|sequence| {
                        entries
                            .get(sequence)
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
        let Some(entry) = entries.get(&sequence).copied() else {
            continue;
        };
        if let Some(parent) = positive_sequence(entry.transform).filter(|parent| {
            entries
                .get(parent)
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
        cadmpeg_ir::units::FiniteVector3::new(vector)
            .and_then(cadmpeg_ir::units::FiniteVector3::unit_nonzero)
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

/// A curve under a placement, with the placement rows by their bits.
type PlacedCurve = (CurveId, [[u64; 4]; 3]);

/// One [`curve_geometry_coplanar`] test.
struct CoplanarCheck<'a, 'ir, 'c> {
    index: &'a ModelIndex<'ir>,
    plane: (Point3, Vector3),
    resolution: f64,
    ctx: &'a DecodeContext<'c>,
    /// The deepest nesting at which each composite member passed. A member
    /// that passed holds no curve above it, so the active set does not matter.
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
                .map(cadmpeg_ir::units::FinitePoint3::get)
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
                    let segment_valid =
                        known || self.holds(geometry, transform, active, depth + 1)?;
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
                match transform.compose(*placed.transform()) {
                    Ok(transform) => self.holds(placed.basis(), transform, active, depth + 1)?,
                    Err(_) => false,
                }
            }
            SolvedCurveGeometry::Unknown { .. } => false,
        };
        Ok(valid)
    }
}

/// Records an entity loss when geometry admission fails.
pub(super) fn admit<T>(
    result: Result<T, &str>,
    entry: &DirectoryEntry,
    losses: &mut Vec<LossNote>,
) -> Option<T> {
    match result {
        Ok(value) => Some(value),
        Err(message) => {
            super::push_geometry_loss(losses, entry, Cause::Undecoded, format_args!("{message}"));
            None
        }
    }
}

/// The Directory sequence a source-object association names, spelled
/// `D{sequence}` in the object-id text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SourceObjectId(u32);

impl SourceObjectId {
    /// Names the Directory entry a projected record was decoded from.
    pub(crate) const fn new(sequence: u32) -> Self {
        Self(sequence)
    }

    /// The id an object-id text `D{sequence}` names.
    pub(crate) fn parse(text: &str) -> Option<Self> {
        text.strip_prefix('D')?.parse().ok().map(Self)
    }

    /// The object-id text every source association carries.
    pub(crate) fn text(self) -> String {
        format!("D{}", self.0)
    }

    /// The Directory sequence of the entry.
    pub(crate) const fn sequence(self) -> u32 {
        self.0
    }
}

/// The Directory sequence each projected body and face was decoded from.
///
/// Recorded where the id is minted, so appearance binding reads the sequence
/// the decoder held rather than parsing it back out of the identity.
#[derive(Debug, Default, Clone)]
pub(crate) struct SourceSequences {
    bodies: BTreeMap<BodyId, u32>,
    faces: BTreeMap<FaceId, u32>,
    curves: BTreeMap<CurveId, u32>,
    surfaces: BTreeMap<SurfaceId, u32>,
    points: BTreeMap<PointId, u32>,
    body_neutral_forms: BTreeMap<BodyId, u32>,
    consumed_dependencies: BTreeSet<u32>,
}

impl SourceSequences {
    /// Records the entry a body was decoded from, and -- when the body's key is
    /// rooted at that entry -- that the body is its neutral form.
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

    pub(crate) fn is_consumed_dependency(&self, sequence: u32) -> bool {
        self.consumed_dependencies.contains(&sequence)
    }

    pub(super) fn record_curve(&mut self, id: &CurveId, sequence: u32) {
        self.curves.insert(id.clone(), sequence);
    }

    pub(super) fn record_surface(&mut self, id: &SurfaceId, sequence: u32) {
        self.surfaces.insert(id.clone(), sequence);
    }

    /// Records the entry a point is the neutral form of, when its key is rooted
    /// at one.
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

    /// The Directory sequence this curve was decoded from.
    pub(crate) fn curve(&self, id: &CurveId) -> Option<u32> {
        self.curves.get(id).copied()
    }

    /// The Directory sequence this surface was decoded from.
    pub(crate) fn surface(&self, id: &SurfaceId) -> Option<u32> {
        self.surfaces.get(id).copied()
    }

    /// The Directory sequence this point is the neutral form of.
    pub(crate) fn point(&self, id: &PointId) -> Option<u32> {
        self.points.get(id).copied()
    }

    /// The points recorded from any of `sequences`.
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

    /// The Directory sequence this body is the neutral form of.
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
        format: cadmpeg_ir::codec_id!("iges"),
        object_id: cadmpeg_core::text::NonBlankString::new(object_id).ok_or_else(|| {
            cadmpeg_core::CodecError::malformed("source object_id must not be empty")
        })?,
        instance_path: Vec::new(),
    })
}

const TYPE126_PARALLEL_THRESHOLD: usize = 64;
const TYPE126_CHUNK: usize = 32;

struct StagedType126 {
    sequence: u32,
    stem: crate::ids::Stem,
    start_point: Point,
    end_point: Point,
    start_vertex: Vertex,
    end_vertex: Vertex,
    curve: Curve,
    edge: Edge,
}

fn stage_type126_entry(
    entry: &DirectoryEntry,
    entries: &BTreeMap<u32, &DirectoryEntry>,
    records: &BTreeMap<u32, &ParameterRecord>,
    global: &ProjectedGlobal,
    ctx: &DecodeContext<'_>,
) -> Result<(Vec<LossNote>, Option<StagedType126>), CodecError> {
    let mut losses = Vec::new();
    let factor = global.length_factor_mm();
    let Some(record) = records.get(&entry.sequence).copied() else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("Parameter Data record is missing"),
        );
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
    let Some(control_count) = k.checked_add(1) else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("control-point count overflows"),
        );
        return Ok((losses, None));
    };
    let Some(knot_count) = control_count
        .checked_add(degree_usize)
        .and_then(|value| value.checked_add(1))
    else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("knot count overflows"),
        );
        return Ok((losses, None));
    };
    let knot_start = 7_usize;
    let Some(weight_start) = knot_start.checked_add(knot_count) else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("weight offset overflows"),
        );
        return Ok((losses, None));
    };
    let Some(pole_start) = weight_start.checked_add(control_count) else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("control-point offset overflows"),
        );
        return Ok((losses, None));
    };
    let Some(pole_value_count) = control_count.checked_mul(3) else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("control-point value count overflows"),
        );
        return Ok((losses, None));
    };
    let Some(range_start) = pole_start.checked_add(pole_value_count) else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("parameter-range offset overflows"),
        );
        return Ok((losses, None));
    };
    let collect_numbers = |start: usize, count: usize| -> Option<Vec<FiniteReal>> {
        let end = start.checked_add(count)?;
        (start..end)
            .map(|index| record.number(index).and_then(FiniteReal::new))
            .collect()
    };
    let Some(finite_knots) = collect_numbers(knot_start, knot_count) else {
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
    let Some(native_weights) = collect_numbers(weight_start, control_count) else {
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
    let equal_weights = native_weights.first().is_some_and(|first| {
        native_weights.iter().enumerate().all(|(offset, weight)| {
            equal_within_significance(
                weight_start,
                first.get(),
                weight_start + offset,
                weight.get(),
            )
        })
    });
    let declared_polynomial = flags[2] == Some(1);
    if declared_polynomial && !equal_weights {
        super::push_attributed_loss(
            &mut losses,
            entry,
            crate::loss::IgesLossCode::SplineClaimRecovered,
            format_args!("polynomial spline has unequal weights"),
        );
    }
    if !declared_polynomial && equal_weights {
        super::push_attributed_loss(
            &mut losses,
            entry,
            crate::loss::IgesLossCode::SplineClaimRecovered,
            format_args!("rational spline has equal weights but PROP3 declares rational"),
        );
    }
    let polynomial = native_weights.first().is_some_and(|first| {
        native_weights
            .iter()
            .all(|weight| weight.get() == first.get())
    });
    let Some(native_poles) = collect_numbers(pole_start, pole_value_count) else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("control-point vector is truncated or non-finite"),
        );
        return Ok((losses, None));
    };
    let Some(mut parameter_range) = collect_numbers(range_start, 2) else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("parameter range is missing or non-finite"),
        );
        return Ok((losses, None));
    };
    if parameter_range[0].get() < domain_start.get()
        && equal_within_significance(
            range_start,
            parameter_range[0].get(),
            knot_start + degree_usize,
            domain_start.get(),
        )
    {
        parameter_range[0] = domain_start;
    }
    if parameter_range[1].get() > domain_end.get()
        && equal_within_significance(
            range_start + 1,
            parameter_range[1].get(),
            knot_start + control_count,
            domain_end.get(),
        )
    {
        parameter_range[1] = domain_end;
    }
    let parameter_interval =
        IncreasingParameterInterval::between(parameter_range[0], parameter_range[1]).filter(|_| {
            parameter_range[0].get() >= domain_start.get()
                && parameter_range[1].get() <= domain_end.get()
        });
    let Some(parameter_interval) = parameter_interval else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("parameter range lies outside the spline knot domain"),
        );
        return Ok((losses, None));
    };
    let transform = match entry_transform(
        entry,
        entries,
        records,
        factor,
        global.real_precision(),
        ctx,
    ) {
        Ok(transform) => transform,
        Err(error) => {
            let message = error.non_resource()?;
            super::push_geometry_loss_needing(
                &mut losses,
                entry,
                message.needs(),
                message.cause(),
                format_args!("{message}"),
            );
            return Ok((losses, None));
        }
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
    let plane = plane_tolerance.map_or(ControlPointPlane::NoUniquePlane, |tolerance| {
        classify_control_point_plane(&raw_control_points, tolerance)
    });
    let planar = flags[0] == Some(1);
    let plane_claim_valid = if planar {
        let normal_start = range_start + 2;
        let normal = record
            .number(normal_start)
            .zip(record.number(normal_start + 1))
            .zip(record.number(normal_start + 2))
            .map(|((x, y), z)| Vector3::new(x, y, z))
            .filter(|normal| {
                declared_unit_vector(record, normal_start, *normal, precision).is_some()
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
                    && !matches!(plane, ControlPointPlane::NonPlanar)
            })
    } else {
        !matches!(plane, ControlPointPlane::Unique(_))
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
    let nurbs = match NurbsCurve::from_checked_lanes(degree, knots, control_points, weights, false)
    {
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
    let closed = spline_endpoints_coincide(endpoint_distance, global.minimum_resolution_mm());
    if flags[1] != Some(i64::from(closed)) {
        super::push_attributed_loss(
            &mut losses,
            entry,
            crate::loss::IgesLossCode::SplineClaimRecovered,
            format_args!("closed spline flag disagrees with evaluated endpoints"),
        );
    }
    let stem = crate::ids::Stem::directory(entry.sequence);
    let start_point_id = crate::ids::point(&stem.tail(crate::ids::Word::Start));
    let end_point_id = crate::ids::point(&stem.tail(crate::ids::Word::End));
    let start_vertex_id = crate::ids::vertex(&stem.tail(crate::ids::Word::Start));
    let end_vertex_id = crate::ids::vertex(&stem.tail(crate::ids::Word::End));
    let curve_id = crate::ids::curve(&stem);
    let edge_id = crate::ids::edge(&stem);

    ctx.charge_entities(2, "iges_geometry_primitives")?;
    let start_point = Point::new(start_point_id.clone(), start, None);
    let end_point = Point::new(end_point_id.clone(), end, None);

    ctx.charge_entities(2, "iges_geometry_primitives")?;
    let start_vertex = Vertex {
        id: start_vertex_id.clone(),
        point: start_point_id,
        tolerance: None,
    };
    let end_vertex = Vertex {
        id: end_vertex_id.clone(),
        point: end_point_id,
        tolerance: None,
    };

    ctx.charge_entities(1, "iges_geometry_primitives")?;
    let curve = Curve {
        parameter_range: None,
        id: curve_id.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)),
        source_object: Some(source_object(entry)?),
    };

    ctx.charge_entities(1, "iges_geometry_primitives")?;
    let edge = Edge {
        id: edge_id,
        carrier: cadmpeg_ir::topology::EdgeCarrier::Bounded(curve_id, parameter_interval.into()),
        ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
            start_vertex_id,
            end_vertex_id,
        )),
        tolerance: None,
    };

    Ok((
        losses,
        Some(StagedType126 {
            sequence: entry.sequence,
            stem,
            start_point,
            end_point,
            start_vertex,
            end_vertex,
            curve,
            edge,
        }),
    ))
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
            losses.push(IgesLossCode::DirectoryMetadataNoncanonical.note(format!(
                "Directory D{} Line Font must be nonzero for this IGES 4.0 geometry entity; geometry retained",
                entry.sequence,
            )));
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
    let entries = crate::directory::by_sequence(directory);
    let mut decoded = BTreeSet::new();
    let mut boundary_vertex_derivations = Vec::new();
    let consumed = consumed_support_sequences(directory, &records);
    let mut analytic_surface_locations = BTreeSet::new();
    for entry in directory.iter().filter(|entry| {
        matches!(entry.entity_type, 190 | 192 | 194 | 196 | 198) && matches!(entry.form, 0 | 1)
    }) {
        if let Some(sequence) = records
            .get(&entry.sequence)
            .and_then(|record| record.integer(1))
            .and_then(|value| u32::try_from(value).ok())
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
        let Some(record) = records.get(&entry.sequence).copied() else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("Parameter Data record is missing"),
            );
            continue;
        };
        let components = [record.number(1), record.number(2), record.number(3)];
        let [Some(x), Some(y), Some(z)] = components else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("direction components are not numeric"),
            );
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
    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 100 && entry.form == 0)
    {
        let factor = global.length_factor_mm();
        let Some(record) = records.get(&entry.sequence).copied() else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("Parameter Data record is missing"),
            );
            continue;
        };
        let mut values = [FiniteReal::ZERO; 7];
        let mut malformed = None;
        for (index, value) in values.iter_mut().enumerate() {
            match record.number(index + 1).and_then(FiniteReal::new) {
                Some(number) => *value = number,
                None => malformed = Some(index + 1),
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
        let transform = match entry_transform(
            entry,
            &entries,
            &records,
            factor,
            global.real_precision(),
            ctx,
        ) {
            Ok(transform) => transform,
            Err(error) => {
                let message = error.non_resource()?;
                super::push_geometry_loss_needing(
                    &mut losses,
                    entry,
                    message.needs(),
                    message.cause(),
                    format_args!("{message}"),
                );
                continue;
            }
        };
        let Some(basis_x) = transform
            .apply_vector(Vector3::new(1.0, 0.0, 0.0))
            .map(cadmpeg_ir::units::FiniteVector3::get)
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
            .map(cadmpeg_ir::units::FiniteVector3::get)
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
        let mut angle = axis_raw
            .dot(ref_raw.cross(end_raw))
            .atan2(ref_raw.dot(end_raw))
            .rem_euclid(std::f64::consts::TAU);
        if angularly_equal(angle, 0.0) {
            angle = std::f64::consts::TAU;
        }
        let stem = crate::ids::Stem::directory(entry.sequence);
        let start_point = crate::ids::point(&stem.tail(crate::ids::Word::Start));
        sequences.record_point(&start_point, &stem);
        let end_point = crate::ids::point(&stem.tail(crate::ids::Word::End));
        sequences.record_point(&end_point, &stem);
        let start_vertex = crate::ids::vertex(&stem.tail(crate::ids::Word::Start));
        let end_vertex = crate::ids::vertex(&stem.tail(crate::ids::Word::End));
        let curve = crate::ids::curve(&stem);
        let edge = crate::ids::edge(&stem);

        ctx.charge_entities(2, "iges_geometry_primitives")?;
        ir.geometry.points.extend([
            Point::new(start_point.clone(), start, None),
            Point::new(end_point.clone(), end, None),
        ]);

        ctx.charge_entities(2, "iges_geometry_primitives")?;
        ir.geometry.vertices.extend([
            Vertex {
                id: start_vertex.clone(),
                point: start_point,
                tolerance: None,
            },
            Vertex {
                id: end_vertex.clone(),
                point: end_point,
                tolerance: None,
            },
        ]);
        sequences.record_curve(&curve, entry.sequence);

        ctx.charge_entities(1, "iges_geometry_primitives")?;
        ir.geometry.curves.push(Curve {
            parameter_range: None,
            id: curve.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                cadmpeg_ir::geometry::analytic::CircleCurve::new(
                    center,
                    axis.and_then(|axis| {
                        ref_direction
                            .and_then(|reference| OrthonormalFrame3::from_units(axis, reference))
                    })
                    .ok_or_else(|| {
                        CodecError::malformed(
                            "CircleCurve.axis/ref_direction must form an orthonormal frame",
                        )
                    })?,
                    PositiveLength::new(radius).ok_or_else(|| {
                        CodecError::malformed("CircleCurve.radius must be positive and finite")
                    })?,
                ),
            )),
            source_object: Some(source_object(entry)?),
        });

        ctx.charge_entities(1, "iges_geometry_primitives")?;
        ir.geometry.edges.push(Edge {
            id: edge.clone(),
            carrier: cadmpeg_ir::topology::EdgeCarrier::new(Some(curve), Some([0.0, angle]))
                .map_err(CodecError::malformed)?,
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                start_vertex,
                end_vertex,
            )),
            tolerance: None,
        });

        wire_edges.push(edge);
        decoded.insert(entry.sequence);
    }
    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 116 && entry.form == 0)
    {
        let factor = global.length_factor_mm();
        let Some(record) = records.get(&entry.sequence).copied() else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("Parameter Data record is missing"),
            );
            continue;
        };
        let coordinates = [record.number(1), record.number(2), record.number(3)];
        let [Some(x), Some(y), Some(z)] = coordinates else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("X, Y, or Z is not numeric"),
            );
            continue;
        };
        if !point_display_symbol_valid(record, &entries, global.global_table()) {
            super::push_attributed_loss(&mut losses, entry, IgesLossCode::DisplayDataNotProjected,
                format_args!("Type 116 display symbol pointer is invalid for the effective specification family"));
        }
        let transform = match entry_transform(
            entry,
            &entries,
            &records,
            factor,
            global.real_precision(),
            ctx,
        ) {
            Ok(transform) => transform,
            Err(error) => {
                let message = error.non_resource()?;
                super::push_geometry_loss_needing(
                    &mut losses,
                    entry,
                    message.needs(),
                    message.cause(),
                    format_args!("{message}"),
                );
                continue;
            }
        };
        let Some(position) = transform.apply_point(Point3::new(x * factor, y * factor, z * factor))
        else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("placement produces a non-finite point"),
            );
            continue;
        };
        let point = crate::ids::point(&crate::ids::Stem::directory(entry.sequence));
        sequences.record_point(&point, &crate::ids::Stem::directory(entry.sequence));

        ctx.charge_entities(1, "iges_geometry_primitives")?;
        ir.geometry.points.push(Point::new(
            point.clone(),
            position,
            Some(source_object(entry)?),
        ));
        if !entry.status.is_physically_dependent()
            && (entry.status.subordinate() == Some(Subordinate::Independent)
                || !analytic_surface_locations.contains(&entry.sequence))
        {
            let vertex = crate::ids::vertex(&crate::ids::Stem::directory(entry.sequence));

            ctx.charge_entities(1, "iges_geometry_primitives")?;
            ir.geometry.vertices.push(Vertex {
                id: vertex.clone(),
                point,
                tolerance: None,
            });

            free_vertices.push(vertex);
        }
        decoded.insert(entry.sequence);
    }
    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 125 && (0..=4).contains(&entry.form))
    {
        let factor = global.length_factor_mm();
        let Some(record) = records.get(&entry.sequence).copied() else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("Parameter Data record is missing"),
            );
            continue;
        };
        let coordinates = [record.number(1), record.number(2)];
        let [Some(x), Some(y)] = coordinates else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("X or Y reference coordinate is not numeric"),
            );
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
        let transform = match entry_transform(
            entry,
            &entries,
            &records,
            factor,
            global.real_precision(),
            ctx,
        ) {
            Ok(transform) => transform,
            Err(error) => {
                let message = error.non_resource()?;
                super::push_geometry_loss_needing(
                    &mut losses,
                    entry,
                    message.needs(),
                    message.cause(),
                    format_args!("{message}"),
                );
                continue;
            }
        };
        let Some(position) =
            transform.apply_point(Point3::new(x.get() * factor, y.get() * factor, 0.0))
        else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("placement produces a non-finite point"),
            );
            continue;
        };
        let point = crate::ids::point(&crate::ids::Stem::directory(entry.sequence));
        sequences.record_point(&point, &crate::ids::Stem::directory(entry.sequence));

        ctx.charge_entities(1, "iges_geometry_primitives")?;
        ir.geometry.points.push(Point::new(
            point.clone(),
            position,
            Some(source_object(entry)?),
        ));
        if !entry.status.is_physically_dependent()
            && (entry.status.subordinate() == Some(Subordinate::Independent)
                || !analytic_surface_locations.contains(&entry.sequence))
        {
            let vertex = crate::ids::vertex(&crate::ids::Stem::directory(entry.sequence));

            ctx.charge_entities(1, "iges_geometry_primitives")?;
            ir.geometry.vertices.push(Vertex {
                id: vertex.clone(),
                point,
                tolerance: None,
            });

            free_vertices.push(vertex);
        }
        decoded.insert(entry.sequence);
    }
    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 110 && (0..=2).contains(&entry.form))
    {
        let factor = global.length_factor_mm();
        let Some(record) = records.get(&entry.sequence).copied() else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("Parameter Data record is missing"),
            );
            continue;
        };
        let mut coordinates = [FiniteReal::ZERO; 6];
        let mut malformed = None;
        for (index, coordinate) in coordinates.iter_mut().enumerate() {
            match record.number(index + 1).and_then(FiniteReal::new) {
                Some(value) => *coordinate = value,
                None => malformed = Some(index + 1),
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
        let transform = match entry_transform(
            entry,
            &entries,
            &records,
            factor,
            global.real_precision(),
            ctx,
        ) {
            Ok(transform) => transform,
            Err(error) => {
                let message = error.non_resource()?;
                super::push_geometry_loss_needing(
                    &mut losses,
                    entry,
                    message.needs(),
                    message.cause(),
                    format_args!("{message}"),
                );
                continue;
            }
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
        let stem = crate::ids::Stem::directory(entry.sequence);
        let curve = crate::ids::curve(&stem);
        sequences.record_curve(&curve, entry.sequence);

        ctx.charge_entities(1, "iges_geometry_primitives")?;
        ir.geometry.curves.push(Curve {
            parameter_range: None,
            id: curve.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
                cadmpeg_ir::geometry::analytic::LineCurve::new(start, direction),
            )),
            source_object: Some(source_object(entry)?),
        });
        if entry.form != 0 {
            decoded.insert(entry.sequence);
            continue;
        }
        let start_point = crate::ids::point(&stem.tail(crate::ids::Word::Start));
        sequences.record_point(&start_point, &stem);
        let end_point = crate::ids::point(&stem.tail(crate::ids::Word::End));
        sequences.record_point(&end_point, &stem);
        let start_vertex = crate::ids::vertex(&stem.tail(crate::ids::Word::Start));
        let end_vertex = crate::ids::vertex(&stem.tail(crate::ids::Word::End));
        let edge = crate::ids::edge(&stem);

        ctx.charge_entities(2, "iges_geometry_primitives")?;
        ir.geometry.points.extend([
            Point::new(start_point.clone(), start, None),
            Point::new(end_point.clone(), end, None),
        ]);

        ctx.charge_entities(2, "iges_geometry_primitives")?;
        ir.geometry.vertices.extend([
            Vertex {
                id: start_vertex.clone(),
                point: start_point,
                tolerance: None,
            },
            Vertex {
                id: end_vertex.clone(),
                point: end_point,
                tolerance: None,
            },
        ]);

        ctx.charge_entities(1, "iges_geometry_primitives")?;
        ir.geometry.edges.push(Edge {
            id: edge.clone(),
            carrier: cadmpeg_ir::topology::EdgeCarrier::new(Some(curve), Some([0.0, length]))
                .map_err(CodecError::malformed)?,
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                start_vertex,
                end_vertex,
            )),
            tolerance: None,
        });

        wire_edges.push(edge);
        decoded.insert(entry.sequence);
    }
    let type126_entries: Vec<&DirectoryEntry> = directory
        .iter()
        .filter(|entry| entry.entity_type == 126 && (0..=5).contains(&entry.form))
        .collect();
    let mut commit_type126 = |entry_losses: Vec<LossNote>, staged: Option<StagedType126>| {
        losses.extend(entry_losses);
        if let Some(staged) = staged {
            sequences.record_point(&staged.start_point.id, &staged.stem);
            sequences.record_point(&staged.end_point.id, &staged.stem);
            sequences.record_curve(&staged.curve.id, staged.sequence);
            ir.geometry
                .points
                .extend([staged.start_point, staged.end_point]);
            ir.geometry
                .vertices
                .extend([staged.start_vertex, staged.end_vertex]);
            ir.geometry.curves.push(staged.curve);
            wire_edges.push(staged.edge.id.clone());
            ir.geometry.edges.push(staged.edge);
            decoded.insert(staged.sequence);
        }
    };
    if type126_entries.len() < TYPE126_PARALLEL_THRESHOLD {
        for entry in type126_entries {
            let (entry_losses, staged) =
                stage_type126_entry(entry, &entries, &records, global, ctx)?;
            commit_type126(entry_losses, staged);
        }
    } else {
        let chunks: Vec<&[&DirectoryEntry]> = type126_entries.chunks(TYPE126_CHUNK).collect();
        let results = ctx.map_ordered(&chunks, |ctx, chunk| {
            chunk
                .iter()
                .map(|entry| stage_type126_entry(entry, &entries, &records, global, ctx))
                .collect::<Result<Vec<_>, CodecError>>()
        });
        for chunk_result in results {
            for (entry_losses, staged) in chunk_result? {
                commit_type126(entry_losses, staged);
            }
        }
    }
    // The stanza sequence keeps source order in losses, wire edges, and free
    // vertices. Each projection admits its model entities before creation.
    super::conics::project(ir, directory, parameters, global, ctx, &mut sequences)?.merge_into(
        &mut decoded,
        &mut losses,
        &mut wire_edges,
    );

    super::copious::project(
        ir,
        directory,
        parameters,
        global,
        limits,
        ctx,
        &mut sequences,
    )?
    .merge_into(
        &mut decoded,
        &mut losses,
        &mut wire_edges,
        &mut free_vertices,
    );

    super::splines::project(ir, directory, parameters, global, ctx, &mut sequences)?.merge_into(
        &mut decoded,
        &mut losses,
        &mut wire_edges,
    );

    super::composite::project(ir, directory, parameters, global, ctx, &mut sequences)?.merge_into(
        &mut decoded,
        &mut losses,
        &mut wire_edges,
    );

    super::offsets::project(ir, directory, parameters, global, ctx, &mut sequences)?.merge_into(
        &mut decoded,
        &mut losses,
        &mut wire_edges,
    );

    // A valid V5 Type 130 constituent is deferred until its exact offset
    // carrier has been projected above. The second composite pass consumes
    // that carrier while retaining each entity's ordered child list.
    super::composite::project_type_130_children(
        ir,
        directory,
        parameters,
        global,
        ctx,
        &mut sequences,
    )?
    .merge_into(&mut decoded, &mut losses, &mut wire_edges);

    super::analytic_surfaces::project(ir, directory, parameters, global, ctx, &mut sequences)?
        .merge_into(&mut decoded, &mut losses);

    super::surfaces::project(ir, directory, parameters, global, ctx, &mut sequences)?
        .merge_into(&mut decoded, &mut losses);

    let mut free_geometry_shell = None;
    if !wire_edges.is_empty() || !free_vertices.is_empty() {
        let body = crate::ids::body(&crate::ids::Stem::word(crate::ids::Word::FreeGeometry));
        let region = crate::ids::region(&crate::ids::Stem::word(crate::ids::Word::FreeGeometry));
        let shell = crate::ids::shell(&crate::ids::Stem::word(crate::ids::Word::FreeGeometry));

        ctx.charge_entities(1, "iges_geometry_wire_topology")?;
        ir.geometry.bodies.push(Body {
            id: body.clone(),
            kind: BodyKind::Wire,
            transform: None,
            name: Some("IGES free geometry".into()),
            color: None,
            visible: None,
            unstated: None,
        });
        let region_shells = vec![shell.clone()];

        ctx.charge_entities(1, "iges_geometry_wire_topology")?;
        ir.geometry
            .regions
            .push(Region::new(region.clone(), body, region_shells));

        ctx.charge_entities(1, "iges_geometry_wire_topology")?;
        if wire_edges.is_empty() && free_vertices.is_empty() {
            return Err(CodecError::malformed(
                cadmpeg_ir::members::BodySelectionError::Empty,
            ));
        }
        let shell = Shell::with_members(shell, region, wire_edges, free_vertices);
        free_geometry_shell = Some(shell.id.clone());
        ir.geometry.shells.push(shell);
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

    super::csg::project(ir, directory, parameters, global, ctx)?
        .merge_into(&mut decoded, &mut losses);

    let (structure_projection, placement_rejections) = super::structure::project(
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

    // A point recorded from an analytic surface's location stays only where
    // a vertex stands on it; every other point stays.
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

    super::presentation::project(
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
    )?
    .merge_into(&mut decoded, &mut losses);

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
        },
    )?;
    outcome.merge_into(&mut decoded, &mut losses);
    super::settle_given_up(&mut losses, &decoded);

    Ok(Projection {
        placement_rejections,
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
