// SPDX-License-Identifier: Apache-2.0
//! B-spline basis, interpolation, extruded NURBS helpers, and tabulated-cylinder directrices.

use super::super::holes::placement::ExtrusionSpan;
use super::super::sketch::intersect::{section_point_in_model, section_xyz_in_model};
use crate::decode::analytic::edges::nurbs_intrinsic_parameter_range;
use crate::decode::analytic::planes::valid_positive_nurbs_curve;
use crate::decode::section::SectionGeometry;
use crate::vecmath::normalize;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::{
    nurbs::{NurbsCurve, NurbsSurface},
    pcurve::PcurveGeometry,
    SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};

const EPS_TABULATED_ENDPOINT_ROUNDING: f64 = 1e-4;
const EPS_TABULATED_FRAME_EXACT: f64 = 1.0e-9;
const EPS_PLANAR_COORDINATE: f64 = 1.0e-12;
const EPS_FILLET_ANGULAR_SWEEP: f64 = 1.0e-9;
const EPS_FILLET_QUADRANT_PAD: f64 = 1.0e-6;
const EPS_FILLET_ARC_WEIGHT: f64 = 1.0e-6;

/// Dense matrix entries one interpolation spline curve or surface may build.
/// Interpolating `n` samples solves an `(n + 2) x (n + 2)` system whose
/// entries each evaluate a basis function, and the elimination is cubic in
/// `n`, so the work is bounded before any matrix is built.
// resource-cap: MAX_INTERPOLATION_MATRIX_ENTRIES = 4
const MAX_INTERPOLATION_MATRIX_ENTRIES: usize = 1 << 20;

/// Entries of `solves` dense systems that each interpolate `sample_count`
/// samples, or `None` when the count does not fit in `usize`.
fn interpolation_matrix_entries(sample_count: usize, solves: usize) -> Option<usize> {
    let control_count = sample_count.checked_add(2)?;
    control_count
        .checked_mul(control_count)?
        .checked_mul(solves)
}

fn interpolation_matrix_cap_reason(entries: Option<usize>) -> impl std::fmt::Display {
    struct Reason(Option<usize>);
    impl std::fmt::Display for Reason {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            match self.0 {
                Some(entries) => write!(f, "interpolation needs {entries} dense matrix entries")?,
                None => f.write_str("interpolation needs more dense matrix entries than fit")?,
            }
            write!(
                f,
                ", above MAX_INTERPOLATION_MATRIX_ENTRIES ({MAX_INTERPOLATION_MATRIX_ENTRIES})"
            )
        }
    }
    Reason(entries)
}

/// Names one saved-section spline entity by its stored entity identifier and
/// the byte offset of its entity label. A saved section states the entity
/// identifier only for entities the solver kept, so the byte offset is the
/// identity for the rest.
fn saved_spline_record(
    spline: &crate::feature::definitions::FeatureSavedSpline,
) -> impl std::fmt::Display + '_ {
    struct Record<'a>(&'a crate::feature::definitions::FeatureSavedSpline);
    impl std::fmt::Display for Record<'_> {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            match self.0.entity_id {
                Some(entity_id) => write!(
                    f,
                    "creo saved-spline entity {entity_id} at offset {}",
                    self.0.offset
                ),
                None => write!(f, "creo saved-spline entity at offset {}", self.0.offset),
            }
        }
    }
    Record(spline)
}

pub(in super::super) fn extruded_geometry_surface(
    transform: &crate::placement::FeatureSectionTransform,
    geometry: &SectionGeometry,
) -> Option<SurfaceGeometry> {
    match geometry {
        SectionGeometry::Line { start, end } => {
            let start = section_point_in_model(transform, [start.u, start.v]);
            let end = section_point_in_model(transform, [end.u, end.v]);
            let line = normalize(std::array::from_fn(|axis| end[axis] - start[axis]))?;
            let normal = normalize(<[f64; 3]>::from(
                cadmpeg_ir::math::Vector3::from(line)
                    .cross(cadmpeg_ir::math::Vector3::from(transform.normal())),
            ))?;
            Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    Point3::from(start),
                    Vector3::from(normal),
                    Vector3::from(line),
                )
                .ok()?,
            )))
        }
        SectionGeometry::Arc { center, radius, .. }
        | SectionGeometry::Circle { center, radius } => {
            let center = section_point_in_model(transform, [center.u, center.v]);
            Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                    Point3::from(center),
                    transform.normal_vector(),
                    transform.u_axis_vector(),
                    radius.get(),
                )
                .ok()?,
            )))
        }
        _ => None,
    }
}

pub(in super::super) fn bspline_basis(
    ctx: &DecodeContext<'_>,
    index: usize,
    degree: usize,
    parameter: f64,
    knots: &[f64],
    count: usize,
) -> Result<Option<f64>, CodecError> {
    let _depth = ctx.enter_nested("creo interpolation basis depth")?;
    let Some(end) = index.checked_add(degree).and_then(|end| end.checked_add(1)) else {
        return Ok(None);
    };
    let Some(window) = knots.get(index..=end) else {
        return Ok(None);
    };
    let (Some(&first), Some(&second), Some(&last), Some(&last_knot)) =
        (window.first(), window.get(1), window.last(), knots.last())
    else {
        return Ok(None);
    };
    if parameter == last_knot {
        return Ok(Some(f64::from(index.checked_add(1) == Some(count))));
    }
    if degree == 0 {
        return Ok(Some(f64::from(first <= parameter && parameter < second)));
    }
    let left_denominator = window[degree] - first;
    let right_denominator = last - second;
    let left = if left_denominator > 0.0 {
        let Some(basis) = bspline_basis(ctx, index, degree - 1, parameter, knots, count)? else {
            return Ok(None);
        };
        (parameter - first) / left_denominator * basis
    } else {
        0.0
    };
    let right = if right_denominator > 0.0 {
        let Some(basis) = bspline_basis(ctx, index + 1, degree - 1, parameter, knots, count)?
        else {
            return Ok(None);
        };
        (last - parameter) / right_denominator * basis
    } else {
        0.0
    };
    Ok(Some(left + right))
}

pub(in super::super) fn bspline_basis_derivative(
    ctx: &DecodeContext<'_>,
    index: usize,
    degree: usize,
    parameter: f64,
    knots: &[f64],
    count: usize,
) -> Result<Option<f64>, CodecError> {
    let _depth = ctx.enter_nested("creo interpolation basis depth")?;
    let Some(end) = index.checked_add(degree).and_then(|end| end.checked_add(1)) else {
        return Ok(None);
    };
    let Some(window) = knots.get(index..=end) else {
        return Ok(None);
    };
    if degree == 0 {
        return Ok(Some(0.0));
    }
    let Ok(degree_value) = u32::try_from(degree).map(f64::from) else {
        return Ok(None);
    };
    let left_denominator = window[degree] - window[0];
    let right_denominator = window[degree + 1] - window[1];
    let left = if left_denominator > 0.0 {
        let Some(basis) = bspline_basis(ctx, index, degree - 1, parameter, knots, count)? else {
            return Ok(None);
        };
        degree_value / left_denominator * basis
    } else {
        0.0
    };
    let right = if right_denominator > 0.0 {
        let Some(basis) = bspline_basis(ctx, index + 1, degree - 1, parameter, knots, count)?
        else {
            return Ok(None);
        };
        degree_value / right_denominator * basis
    } else {
        0.0
    };
    Ok(Some(left - right))
}

/// Gauss-Jordan elimination of one square matrix, recorded so that each
/// right-hand side repeats only its own row operations.
#[derive(Debug)]
struct RecordedElimination {
    columns: Vec<EliminatedColumn>,
}

#[derive(Debug)]
struct EliminatedColumn {
    pivot: usize,
    scale: f64,
    /// The multiple of the pivot row subtracted from each row, zero at the
    /// pivot row itself.
    factors: Vec<f64>,
}

impl RecordedElimination {
    fn new(mut matrix: Vec<Vec<f64>>) -> Option<Self> {
        const EPS_INTERPOLATION_PIVOT: f64 = 1e-14;
        let count = matrix.len();
        if matrix.iter().any(|row| row.len() != count) {
            return None;
        }
        let mut columns = Vec::new();
        for column in 0..count {
            let pivot = (column..count).max_by(|left, right| {
                matrix[*left][column]
                    .abs()
                    .total_cmp(&matrix[*right][column].abs())
            })?;
            if matrix[pivot][column].abs() <= EPS_INTERPOLATION_PIVOT
                || matrix[pivot][column].is_nan()
            {
                return None;
            }
            matrix.swap(column, pivot);
            let scale = matrix[column][column];
            for value in &mut matrix[column][column..] {
                *value /= scale;
            }
            let mut factors = Vec::new();
            factors.extend(matrix.iter().map(|row| row[column]));
            factors[column] = 0.0;
            let (before, pivot_and_after) = matrix.split_at_mut(column);
            let (pivot_row, after) = pivot_and_after.split_first_mut()?;
            for row in before.iter_mut().chain(after.iter_mut()) {
                let factor = row[column];
                if factor == 0.0 {
                    continue;
                }
                for (entry, pivot_entry) in row[column..].iter_mut().zip(&pivot_row[column..]) {
                    *entry -= factor * pivot_entry;
                }
            }
            columns.push(EliminatedColumn {
                pivot,
                scale,
                factors,
            });
        }
        Some(Self { columns })
    }

    fn solve(&self, mut values: Vec<[f64; 3]>) -> Option<Vec<[f64; 3]>> {
        if values.len() != self.columns.len() {
            return None;
        }
        for (column, eliminated) in self.columns.iter().enumerate() {
            values.swap(column, eliminated.pivot);
            values[column] = values[column].map(|value| value / eliminated.scale);
            let pivot_value = values[column];
            for (value, &factor) in values.iter_mut().zip(&eliminated.factors) {
                if factor == 0.0 {
                    continue;
                }
                for (value, pivot) in value.iter_mut().zip(pivot_value) {
                    *value -= factor * pivot;
                }
            }
        }
        Some(values)
    }
}

/// The clamped cubic interpolation system of one parameter sequence, shared by
/// every curve that interpolates samples at those parameters.
#[derive(Debug)]
struct InterpolationSystem {
    knots: Vec<f64>,
    elimination: RecordedElimination,
}

impl InterpolationSystem {
    fn new(ctx: &DecodeContext<'_>, parameters: &[f64]) -> Result<Option<Self>, CodecError> {
        const DEGREE: usize = 3;
        let point_count = parameters.len();
        if point_count < 2
            || !parameters
                .windows(2)
                .all(|pair| pair[0].is_finite() && pair[0] < pair[1])
            || !parameters.last().is_some_and(|value| value.is_finite())
        {
            return Ok(None);
        }
        let Some(control_count) = point_count.checked_add(2) else {
            return Ok(None);
        };
        let mut knots =
            ctx.alloc_filled(DEGREE + 1, parameters[0], "creo interpolation curve knots")?;
        knots.extend_from_slice(&parameters[1..point_count - 1]);
        knots.extend(std::iter::repeat_n(parameters[point_count - 1], DEGREE + 1));
        let mut matrix = Vec::new();
        for parameter in parameters {
            let mut row =
                ctx.alloc_filled(control_count, 0.0, "creo interpolation matrix values")?;
            for (index, value) in row.iter_mut().enumerate() {
                let Some(basis) =
                    bspline_basis(ctx, index, DEGREE, *parameter, &knots, control_count)?
                else {
                    return Ok(None);
                };
                *value = basis;
            }
            matrix.push(row);
        }
        for parameter in [parameters[0], parameters[point_count - 1]] {
            let mut row =
                ctx.alloc_filled(control_count, 0.0, "creo interpolation matrix values")?;
            for (index, value) in row.iter_mut().enumerate() {
                let Some(basis) =
                    bspline_basis_derivative(ctx, index, DEGREE, parameter, &knots, control_count)?
                else {
                    return Ok(None);
                };
                *value = basis;
            }
            matrix.push(row);
        }
        Ok(RecordedElimination::new(matrix).map(|elimination| Self { knots, elimination }))
    }

    /// The control points of the curve through `points` with endpoint
    /// tangents, or `None` when the system does not have one sample per point.
    fn controls(
        &self,
        points: &[[f64; 3]],
        endpoint_derivatives: [[f64; 3]; 2],
    ) -> Option<Vec<[f64; 3]>> {
        let mut values = Vec::new();
        values.extend_from_slice(points);
        values.extend(endpoint_derivatives);
        self.elimination.solve(values)
    }
}

/// Clamped cubic B-spline through `points` at `parameters` with endpoint
/// tangents, reused by sampled intersection carriers that need a dense smooth
/// model curve.
pub(in crate::decode) fn interpolation_nurbs_curve(
    ctx: &DecodeContext<'_>,
    points: &[[f64; 3]],
    parameters: &[f64],
    endpoint_derivatives: [[f64; 3]; 2],
) -> Result<Option<NurbsCurve>, CodecError> {
    let Some(system) = InterpolationSystem::new(ctx, parameters)? else {
        return Ok(None);
    };
    let Some(controls) = system.controls(points, endpoint_derivatives) else {
        return Ok(None);
    };
    let control_points = controls.into_iter().map(Point3::from).collect();
    Ok(NurbsCurve::from_lanes(3, system.knots, control_points, None, false).ok())
}

pub(in super::super) fn saved_spline_nurbs(
    ctx: &DecodeContext<'_>,
    spline: &crate::feature::definitions::FeatureSavedSpline,
    refusal: &mut crate::lane_refusal::LaneRefusals,
) -> Result<Option<NurbsCurve>, CodecError> {
    if spline
        .declared_point_count
        .and_then(|count| usize::try_from(count).ok())
        .is_none_or(|count| count != spline.interpolation_points.len())
    {
        return Ok(None);
    }
    let Some(parameters) = spline
        .parameters
        .as_ref()
        .map(|parameters| &parameters.value)
    else {
        return Ok(None);
    };
    let Some(tangents) = spline
        .endpoint_tangents
        .as_ref()
        .map(|tangents| tangents.value)
    else {
        return Ok(None);
    };
    let entries = interpolation_matrix_entries(spline.interpolation_points.len(), 1);
    if entries.is_none_or(|entries| entries > MAX_INTERPOLATION_MATRIX_ENTRIES) {
        refusal.note(
            format_args!("{} NURBS record", saved_spline_record(spline)),
            &interpolation_matrix_cap_reason(entries),
        );
        return Ok(None);
    }
    let Some(system) = InterpolationSystem::new(ctx, parameters)? else {
        return Ok(None);
    };
    let Some(control_points) = system.controls(&spline.interpolation_points, tangents) else {
        return Ok(None);
    };
    let mut converted_controls = Vec::new();
    converted_controls.extend(control_points.into_iter().map(Point3::from));
    match NurbsCurve::from_lanes(3, system.knots, converted_controls, None, false) {
        Ok(curve) => Ok(Some(curve)),
        Err(error) => {
            refusal.note(
                format_args!("{} NURBS record", saved_spline_record(spline)),
                &error,
            );
            Ok(None)
        }
    }
}

/// The first input of `spline` that states a `z` off the sketch plane, named as
/// the record names it, with the `z` the record states.
///
/// The record's own inputs are the subject, not the fitted control points. The
/// fit is a per-coordinate linear solve over the interpolation points and the
/// two endpoint tangents, so a `z` column that is all zeros answers a control
/// polygon whose `z` is all zeros: inputs on the sketch plane fit control
/// points on it. A control point off the plane therefore states an input off
/// the plane, and the input is the number the record's bytes carry.
fn saved_spline_off_plane_input(
    spline: &crate::feature::definitions::FeatureSavedSpline,
) -> Option<(OffPlaneInput, f64)> {
    let point = spline
        .interpolation_points
        .iter()
        .enumerate()
        .find(|(_, point)| point[2].abs() > EPS_PLANAR_COORDINATE)
        .map(|(index, point)| (OffPlaneInput::Point(index), point[2]));
    let tangent = spline.endpoint_tangents.as_ref().and_then(|tangents| {
        ["start", "end"]
            .into_iter()
            .zip(tangents.value)
            .find(|(_, tangent)| tangent[2].abs() > EPS_PLANAR_COORDINATE)
            .map(|(end, tangent)| (OffPlaneInput::Tangent(end), tangent[2]))
    });
    point.or(tangent)
}

enum OffPlaneInput {
    Point(usize),
    Tangent(&'static str),
}

impl std::fmt::Display for OffPlaneInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Point(index) => write!(f, "interpolation point {index}"),
            Self::Tangent(end) => write!(f, "endpoint tangent {end}"),
        }
    }
}

pub(in super::super) fn saved_spline_sketch_geometry(
    ctx: &DecodeContext<'_>,
    spline: &crate::feature::definitions::FeatureSavedSpline,
    refusal: &mut crate::lane_refusal::LaneRefusals,
) -> Result<Option<SectionGeometry>, CodecError> {
    if let Some((subject, z)) = saved_spline_off_plane_input(spline) {
        refusal.note(
            format_args!("{} sketch geometry record", saved_spline_record(spline)),
            &format_args!("{subject} is not on the sketch plane: z states {z}"),
        );
        return Ok(None);
    }
    let Some(nurbs) = saved_spline_nurbs(ctx, spline, refusal)? else {
        return Ok(None);
    };
    let knots = nurbs.knots().clone();
    let mut controls = Vec::new();
    let weights = match nurbs.pole_rows() {
        cadmpeg_ir::geometry::nurbs::NurbsPoles3::Polynomial { points } => {
            for point in points {
                let [x, y, _] = point.coordinates();
                controls.push(cadmpeg_ir::units::FinitePoint2::from_coordinates(x, y));
            }
            None
        }
        cadmpeg_ir::geometry::nurbs::NurbsPoles3::Rational { points } => {
            let mut weights = Vec::new();
            for pole in points {
                let [x, y, _] = pole.point.coordinates();
                controls.push(cadmpeg_ir::units::FinitePoint2::from_coordinates(x, y));
                weights.push(pole.weight);
            }
            Some(weights)
        }
    };
    let poles =
        if let Some(weights) = weights {
            let mut paired = Vec::new();
            paired.extend(controls.into_iter().zip(weights).map(|(point, weight)| {
                cadmpeg_ir::geometry::pcurve::WeightedPole2 { point, weight }
            }));
            cadmpeg_ir::geometry::pcurve::PcurveNurbsPoles::Rational { points: paired }
        } else {
            cadmpeg_ir::geometry::pcurve::PcurveNurbsPoles::Polynomial { points: controls }
        };
    match cadmpeg_ir::geometry::pcurve::PcurveNurbs::new(
        nurbs.degree(),
        knots,
        poles,
        nurbs.periodic(),
    ) {
        Ok(pcurve) => Ok(Some(SectionGeometry::Nurbs { curve: pcurve })),
        Err(error) => {
            refusal.note(
                format_args!("{} sketch geometry record", saved_spline_record(spline)),
                &error,
            );
            Ok(None)
        }
    }
}

pub(in super::super) fn interpolation_spline_surface(
    ctx: &DecodeContext<'_>,
    grid: &crate::interpolation_grid::InterpolationGrid,
    record: &dyn std::fmt::Display,
    refusal: &mut crate::lane_refusal::LaneRefusals,
) -> Result<Option<NurbsSurface>, CodecError> {
    let points = grid.points();
    let u_parameters = grid.u_parameters();
    let v_parameters = grid.v_parameters();
    let end_u_derivatives = grid.u_derivatives();
    let end_v_derivatives = grid.v_derivatives();
    let corner_mixed_derivatives = grid.mixed_derivatives();
    let u_sample_count = u_parameters.len();
    let v_sample_count = v_parameters.len();
    let entries = v_sample_count
        .checked_add(2)
        .and_then(|u_solves| interpolation_matrix_entries(u_sample_count, u_solves))
        .zip(
            u_sample_count
                .checked_add(2)
                .and_then(|v_solves| interpolation_matrix_entries(v_sample_count, v_solves)),
        )
        .and_then(|(u_entries, v_entries)| u_entries.checked_add(v_entries));
    if entries.is_none_or(|entries| entries > MAX_INTERPOLATION_MATRIX_ENTRIES) {
        refusal.note(
            format_args!("creo interpolation-spline surface record for {record}"),
            &interpolation_matrix_cap_reason(entries),
        );
        return Ok(None);
    }
    let Some(u_control_count) = u_sample_count.checked_add(2) else {
        return Ok(None);
    };
    let Some(v_control_count) = v_sample_count.checked_add(2) else {
        return Ok(None);
    };
    let mut position_controls = ctx.alloc_filled(
        u_control_count,
        Vec::<[f64; 3]>::new(),
        "creo interpolation surface position controls",
    )?;
    for row in &mut position_controls {
        *row = ctx.alloc_filled(
            v_sample_count,
            [0.0; 3],
            "creo interpolation surface position row",
        )?;
    }
    let Some(u_system) = InterpolationSystem::new(ctx, u_parameters)? else {
        return Ok(None);
    };
    let Some(v_system) = InterpolationSystem::new(ctx, v_parameters)? else {
        return Ok(None);
    };
    for v in 0..v_sample_count {
        let mut samples = Vec::new();
        samples.extend((0..u_sample_count).map(|u| points[u * v_sample_count + v]));
        let Some(controls) = u_system.controls(
            &samples,
            [end_u_derivatives[v], end_u_derivatives[v_sample_count + v]],
        ) else {
            return Ok(None);
        };
        for (u, control) in controls.into_iter().enumerate() {
            position_controls[u][v] = control;
        }
    }

    let mut v_derivative_controls = ctx.alloc_filled(
        2,
        Vec::<[f64; 3]>::new(),
        "creo interpolation surface derivative controls",
    )?;
    for row in &mut v_derivative_controls {
        *row = ctx.alloc_filled(
            u_control_count,
            [0.0; 3],
            "creo interpolation surface derivative row",
        )?;
    }
    for v_boundary in 0..2 {
        let mut samples = Vec::new();
        samples.extend(
            (0..u_sample_count).map(|u| end_v_derivatives[v_boundary * u_sample_count + u]),
        );
        let Some(controls) = u_system.controls(
            &samples,
            [
                corner_mixed_derivatives[v_boundary * 2],
                corner_mixed_derivatives[v_boundary * 2 + 1],
            ],
        ) else {
            return Ok(None);
        };
        v_derivative_controls[v_boundary] = controls;
    }

    let mut control_points = Vec::new();
    for u in 0..u_control_count {
        let Some(controls) = v_system.controls(
            &position_controls[u],
            [v_derivative_controls[0][u], v_derivative_controls[1][u]],
        ) else {
            return Ok(None);
        };
        control_points.extend(controls.into_iter().map(Point3::from));
    }

    if u32::try_from(v_control_count).is_err() {
        return Ok(None);
    }
    let mut pole_rows = Vec::new();
    for points in control_points.chunks(v_control_count) {
        let mut row = Vec::new();
        row.extend_from_slice(points);
        pole_rows.push(row);
    }
    match NurbsSurface::from_lanes(
        cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(3, u_system.knots, false),
        cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(3, v_system.knots, false),
        cadmpeg_ir::geometry::nurbs::NurbsSurfaceLanes::new(pole_rows, None),
        false,
    ) {
        Ok(surface) => Ok(Some(surface)),
        Err(error) => {
            refusal.note(
                format_args!("creo interpolation-spline surface record for {record}"),
                &error,
            );
            Ok(None)
        }
    }
}

pub(in super::super) fn placed_section_nurbs(
    transform: &crate::placement::FeatureSectionTransform,
    nurbs: &NurbsCurve,
) -> Option<NurbsCurve> {
    nurbs.map_control_points(|point| {
        Point3::from(section_xyz_in_model(transform, [point.x, point.y, point.z]))
    })
}

pub(super) fn translated_nurbs_curve(
    curve: &NurbsCurve,
    translation: [f64; 3],
) -> Option<NurbsCurve> {
    curve.map_control_points(|point| {
        Point3::new(
            point.x + translation[0],
            point.y + translation[1],
            point.z + translation[2],
        )
    })
}

pub(in super::super) fn extruded_nurbs_surface(
    directrix: &NurbsCurve,
    sweep: [f64; 3],
    record: &dyn std::fmt::Display,
    refusal: &mut crate::lane_refusal::LaneRefusals,
) -> Option<NurbsSurface> {
    use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurfaceAxis, WeightedPole3};
    use cadmpeg_ir::scalar::NonZeroReal;
    use cadmpeg_ir::units::FinitePoint3;

    let count = directrix.pole_count();
    let rational = matches!(
        directrix.pole_rows(),
        cadmpeg_ir::geometry::nurbs::NurbsPoles3::Rational { .. }
    );
    let mut polynomial_rows = Vec::new();
    let mut rational_rows = Vec::new();
    for index in 0..count {
        let point = directrix.pole_rows().point_at(index)?;
        let source = point.get();
        let translated = Point3::new(
            source.x + sweep[0],
            source.y + sweep[1],
            source.z + sweep[2],
        );
        let Some(translated) = FinitePoint3::new(translated) else {
            refusal.note(
                format_args!("creo extruded NURBS surface record for {record}"),
                &cadmpeg_ir::geometry::nurbs::NurbsError::Structure(
                    "control_points contains a non-finite point".into(),
                ),
            );
            return None;
        };
        if rational {
            let weight = directrix
                .pole_rows()
                .weight_at(index)
                .and_then(NonZeroReal::new)?;
            let mut row = Vec::new();
            row.extend([
                WeightedPole3 { point, weight },
                WeightedPole3 {
                    point: translated,
                    weight,
                },
            ]);
            rational_rows.push(row);
        } else {
            let mut row = Vec::new();
            row.extend([point, translated]);
            polynomial_rows.push(row);
        }
    }
    let poles = if rational {
        NurbsPoleGrid::Rational {
            rows: rational_rows,
        }
    } else {
        NurbsPoleGrid::Polynomial {
            rows: polynomial_rows,
        }
    };
    let u_knots = directrix.knots().clone();
    let mut v_knots = Vec::new();
    v_knots.extend([0.0, 0.0, 1.0, 1.0]);
    let v_knots = match cadmpeg_ir::geometry::nurbs::KnotVector::new(v_knots) {
        Ok(knots) => knots,
        Err(error) => {
            refusal.note(
                format_args!("creo extruded NURBS surface record for {record}"),
                &error,
            );
            return None;
        }
    };
    match NurbsSurface::new(
        NurbsSurfaceAxis::new(directrix.degree(), u_knots, directrix.periodic()),
        NurbsSurfaceAxis::new(1, v_knots, false),
        poles,
        false,
    ) {
        Ok(surface) => Some(surface),
        Err(error) => {
            refusal.note(
                format_args!("creo extruded NURBS surface record for {record}"),
                &error,
            );
            None
        }
    }
}

/// Build an exact rational-quadratic-in-`u` by cubic-interpolated-in-`v`
/// tensor-product [`NurbsSurface`] for a decoded `fillet_srf` (`0x29`) carrier.
pub(in crate::decode) fn rolling_ball_fillet_nurbs_surface(
    ctx: &DecodeContext<'_>,
    carrier: &crate::surface::fillet::FilletSurfaceCarrier,
) -> Result<Option<NurbsSurface>, CodecError> {
    use crate::vecmath::{add, cross, dot, normalize, scale, sub};
    use cadmpeg_ir::geometry::nurbs::{NurbsSurfaceAxis, NurbsSurfaceLanes};
    use cadmpeg_ir::math::Point3;

    let [u0, u1] = carrier.u_bounds;
    let sweep = u1 - u0;
    if !u0.is_finite() || !u1.is_finite() || sweep <= EPS_FILLET_ANGULAR_SWEEP {
        return Ok(None);
    }
    let segments: u8 = if sweep <= std::f64::consts::FRAC_PI_2 + EPS_FILLET_QUADRANT_PAD {
        1
    } else if sweep <= std::f64::consts::PI + EPS_FILLET_QUADRANT_PAD {
        2
    } else if sweep <= 3.0 * std::f64::consts::FRAC_PI_2 + EPS_FILLET_QUADRANT_PAD {
        3
    } else {
        4
    };
    let delta = sweep / f64::from(segments);
    let half = 0.5 * delta;
    let w_mid = half.cos();
    if !w_mid.is_finite() || w_mid <= EPS_FILLET_ARC_WEIGHT {
        return Ok(None);
    }
    let inv_w_mid = 1.0 / w_mid;

    let mut u_knots = Vec::with_capacity(2 * usize::from(segments) + 4);
    u_knots.extend([u0, u0, u0]);
    for segment in 1..segments {
        let knot = u0 + f64::from(segment) * delta;
        u_knots.push(knot);
        u_knots.push(knot);
    }
    u_knots.extend([u1, u1, u1]);

    let u_count = 2 * usize::from(segments) + 1;
    let mut u_profile = Vec::with_capacity(u_count);
    for segment in 0..segments {
        let start_angle = if segment == 0 {
            u0
        } else {
            u0 + f64::from(segment) * delta
        };
        let mid_angle = u0 + (f64::from(segment) + 0.5) * delta;
        u_profile.push((1.0, start_angle.cos(), start_angle.sin()));
        u_profile.push((
            w_mid,
            mid_angle.cos() * inv_w_mid,
            mid_angle.sin() * inv_w_mid,
        ));
    }
    u_profile.push((1.0, u1.cos(), u1.sin()));

    let station_count = carrier.params.len();
    if station_count < 2
        || carrier.pnt_points.len() != station_count
        || carrier.ctr_points.len() != station_count
        || carrier.tan_points.len() != station_count
    {
        return Ok(None);
    }
    let mut radials = Vec::with_capacity(station_count);
    let mut perp_vectors = Vec::with_capacity(station_count);
    for index in 0..station_count {
        let radial = sub(carrier.pnt_points[index], carrier.ctr_points[index]);
        let Some(t_hat) = normalize(carrier.tan_points[index]) else {
            return Ok(None);
        };
        radials.push(radial);
        perp_vectors.push(cross(t_hat, radial));
    }

    let endpoint_derivatives =
        |end_idx: usize, station_idx: usize| -> Option<([f64; 3], [f64; 3], [f64; 3])> {
            let c_d = carrier.ctr_end_tangents[end_idx];
            let p_d = carrier.pnt_end_tangents[end_idx];
            let t_d = carrier.tan_end_tangents[end_idx];
            let t_vec = carrier.tan_points[station_idx];
            let t_norm = dot(t_vec, t_vec).sqrt();
            let t_hat = normalize(t_vec)?;
            let td_proj = dot(t_d, t_hat);
            let t_hat_d = scale(sub(t_d, scale(t_hat, td_proj)), 1.0 / t_norm);
            let r_d = sub(p_d, c_d);
            let b_d = add(cross(t_hat_d, radials[station_idx]), cross(t_hat, r_d));
            Some((c_d, r_d, b_d))
        };
    let Some((c_d0, r_d0, b_d0)) = endpoint_derivatives(0, 0) else {
        return Ok(None);
    };
    let Some((c_d1, r_d1, b_d1)) = endpoint_derivatives(1, station_count - 1) else {
        return Ok(None);
    };

    let mut pole_rows = Vec::with_capacity(u_count);
    let mut weight_rows = Vec::with_capacity(u_count);
    let Some(system) = InterpolationSystem::new(ctx, &carrier.params)? else {
        return Ok(None);
    };

    for (weight, coeff_r, coeff_b) in u_profile {
        let mut row_points = Vec::with_capacity(station_count);
        for index in 0..station_count {
            let point = add(
                carrier.ctr_points[index],
                add(
                    scale(radials[index], coeff_r),
                    scale(perp_vectors[index], coeff_b),
                ),
            );
            row_points.push(point);
        }
        let deriv0 = add(c_d0, add(scale(r_d0, coeff_r), scale(b_d0, coeff_b)));
        let deriv1 = add(c_d1, add(scale(r_d1, coeff_r), scale(b_d1, coeff_b)));
        let Some(controls) = system.controls(&row_points, [deriv0, deriv1]) else {
            return Ok(None);
        };
        let v_count = controls.len();
        pole_rows.push(
            controls
                .into_iter()
                .map(|[x, y, z]| Point3::new(x, y, z))
                .collect(),
        );
        weight_rows.push(ctx.alloc_filled(v_count, weight, "creo rolling-ball fillet weights")?);
    }
    let Ok(surface) = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(2, u_knots, false),
        NurbsSurfaceAxis::new(3, system.knots, false),
        NurbsSurfaceLanes::new(pole_rows, Some(weight_rows)),
        false,
    ) else {
        return Ok(None);
    };
    Ok(Some(surface))
}

pub(super) fn sketch_nurbs_curve(geometry: &SectionGeometry) -> Option<NurbsCurve> {
    use cadmpeg_ir::geometry::nurbs::{NurbsPoles3, WeightedPole3};
    use cadmpeg_ir::geometry::pcurve::PcurveNurbsPoles;
    use cadmpeg_ir::scalar::FiniteReal;
    use cadmpeg_ir::units::FinitePoint3;

    let SectionGeometry::Nurbs { curve } = geometry else {
        return None;
    };
    let knots = curve.knots().clone();
    let poles = match curve.pole_rows() {
        PcurveNurbsPoles::Polynomial { points } => {
            let mut lifted = Vec::new();
            for point in points {
                let [x, y] = point.coordinates();
                lifted.push(FinitePoint3::from_coordinates(x, y, FiniteReal::ZERO));
            }
            NurbsPoles3::Polynomial { points: lifted }
        }
        PcurveNurbsPoles::Rational { points } => {
            let mut lifted = Vec::new();
            for pole in points {
                let [x, y] = pole.point.coordinates();
                lifted.push(WeightedPole3 {
                    point: FinitePoint3::from_coordinates(x, y, FiniteReal::ZERO),
                    weight: pole.weight,
                });
            }
            NurbsPoles3::Rational { points: lifted }
        }
    };
    let nurbs = NurbsCurve::new(curve.degree(), knots, poles, curve.periodic()).ok()?;
    valid_positive_nurbs_curve(&nurbs).map(|()| nurbs)
}

pub(super) fn oriented_sketch_nurbs_curve(
    geometry: &SectionGeometry,
    reversed: bool,
) -> Option<NurbsCurve> {
    let mut nurbs = sketch_nurbs_curve(geometry)?;
    if !reversed {
        return Some(nurbs);
    }
    let [lower, upper] = nurbs_intrinsic_parameter_range(&nurbs)?;
    nurbs
        .reverse_parameterization_in_range(lower, upper)
        .map(|()| nurbs)
}

pub(super) fn sketch_nurbs_pcurve(
    geometry: &SectionGeometry,
    reversed: bool,
    record: &dyn std::fmt::Display,
    refusal: &mut crate::lane_refusal::LaneRefusals,
) -> Option<PcurveGeometry> {
    use cadmpeg_ir::geometry::nurbs::NurbsPoles3;
    use cadmpeg_ir::geometry::pcurve::{PcurveNurbs, PcurveNurbsPoles, WeightedPole2};

    let nurbs = oriented_sketch_nurbs_curve(geometry, reversed)?;
    let knots = nurbs.knots().clone();
    let poles = match nurbs.pole_rows() {
        NurbsPoles3::Polynomial { points } => {
            let mut projected = Vec::new();
            for point in points {
                let [x, y, _] = point.coordinates();
                projected.push(cadmpeg_ir::units::FinitePoint2::from_coordinates(x, y));
            }
            PcurveNurbsPoles::Polynomial { points: projected }
        }
        NurbsPoles3::Rational { points } => {
            let mut projected = Vec::new();
            for pole in points {
                let [x, y, _] = pole.point.coordinates();
                projected.push(WeightedPole2 {
                    point: cadmpeg_ir::units::FinitePoint2::from_coordinates(x, y),
                    weight: pole.weight,
                });
            }
            PcurveNurbsPoles::Rational { points: projected }
        }
    };
    match PcurveNurbs::new(nurbs.degree(), knots, poles, nurbs.periodic()) {
        Ok(nurbs) => Some(PcurveGeometry::Nurbs { nurbs }),
        Err(error) => {
            refusal.note(
                format_args!("creo sketch NURBS pcurve record for {record}"),
                &error,
            );
            None
        }
    }
}

pub(in super::super) fn extrusion_brep_side_surface(
    transform: &crate::placement::FeatureSectionTransform,
    geometry: &SectionGeometry,
    reversed: bool,
    endpoints: [[f64; 2]; 2],
    span: ExtrusionSpan,
    diagnostics: &mut crate::lane_refusal::LaneRefusalContext<'_, '_>,
) -> Option<SurfaceGeometry> {
    let [start, end] = endpoints;

    if matches!(geometry, SectionGeometry::Nurbs { .. }) {
        let directrix = oriented_sketch_nurbs_curve(geometry, reversed)?;
        let lower_translation = transform.normal().map(|value| value * span.lower());
        let sweep = transform
            .normal()
            .map(|value| value * (span.upper() - span.lower()));
        let placed = placed_section_nurbs(transform, &directrix)?;
        let translated = translated_nurbs_curve(&placed, lower_translation)?;
        let surface =
            extruded_nurbs_surface(&translated, sweep, diagnostics.record, diagnostics.refusals)?;
        return Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
            surface,
        )));
    }
    match geometry {
        SectionGeometry::Line { .. } => {
            let Ok(line) =
                SectionGeometry::line(Point2::new(start[0], start[1]), Point2::new(end[0], end[1]))
            else {
                return None;
            };
            extruded_geometry_surface(transform, &line)
        }
        _ => extruded_geometry_surface(transform, geometry),
    }
}

pub(in super::super) fn signed_unit_chart(
    local: [f64; 2],
    frame: [f64; 2],
    offset: f64,
) -> Option<(f64, f64)> {
    let endpoint_close = |left: f64, right: f64| {
        (left - right).abs()
            <= EPS_TABULATED_ENDPOINT_ROUNDING * left.abs().max(right.abs()).max(1.0)
    };
    let frame_close = |left: f64, right: f64| {
        (left - right).abs() <= EPS_TABULATED_FRAME_EXACT * left.abs().max(right.abs()).max(1.0)
    };
    let mut mapping = None;
    for first_sign in [-1.0, 1.0] {
        for second_sign in [-1.0, 1.0] {
            let frame = [first_sign * frame[0], second_sign * frame[1]];
            for reversed in [false, true] {
                let target = if reversed {
                    [frame[1], frame[0]]
                } else {
                    frame
                };
                let slope = if reversed { -1.0 } else { 1.0 };
                let chart_intercept = target[0] - slope * local[0];
                if endpoint_close(target[1], slope * local[1] + chart_intercept)
                    && frame_close(chart_intercept.abs(), offset)
                {
                    let candidate = (slope, chart_intercept);
                    if mapping.is_some_and(|existing| existing != candidate) {
                        return None;
                    }
                    mapping = Some(candidate);
                }
            }
        }
    }
    mapping
}

fn tabulated_cylinder_placement(
    replay: &crate::surface::TabulatedCylinderCurveReplay,
    parameters: &crate::surface::SurfaceParameterRecord,
    chart_origin: Option<[f64; 3]>,
) -> Option<([Point3; 4], [f64; 3])> {
    #[derive(Clone, Copy)]
    enum FrameLayout {
        LegacyReflected,
        PrototypeOffsetPlanar,
        ZeroOffsetPlanar,
        SelectedPlanar,
    }
    if parameters.boundary != crate::surface::SurfaceBodyBoundary::CompoundClose {
        return None;
    }
    let [Some(p0), Some(p1), Some(p2), Some(p3)] = replay.control_points else {
        return None;
    };
    let points = [p0, p1, p2, p3];
    let (values, layout) = parameters
        .tabulated_cylinder_frame()
        .map(|frame| {
            let values = frame.values().get();
            let heads = frame.prefixes();
            let offset_planar_layout = matches!(heads.as_slice(), [_, 0x46, _, _, 0x46, _]);
            let zero_offset_layout = matches!(heads.as_slice(), [_, 0x42, _, _, 0x18, _]);
            if offset_planar_layout {
                (values, FrameLayout::PrototypeOffsetPlanar)
            } else if zero_offset_layout {
                (values, FrameLayout::ZeroOffsetPlanar)
            } else {
                (values, FrameLayout::SelectedPlanar)
            }
        })
        .or_else(|| {
            let [_, frame] = parameters.scalar_frames.as_slice() else {
                return None;
            };
            let [a0, a1, a2, b0, b1, b2] = frame.slots.as_slice() else {
                return None;
            };
            let values = [
                a0.value?, a1.value?, a2.value?, b0.value?, b1.value?, b2.value?,
            ];
            Some((values, FrameLayout::LegacyReflected))
        })?;
    let [a0, a1, a2, b0, b1, b2] = &values;
    let first = [*a0, *a1, *a2];
    let second = [*b0, *b1, *b2];
    let local_start = points.first()?;
    let local_end = points.last()?;
    let local_span = [
        (local_end[0] - local_start[0]).abs(),
        (local_end[1] - local_start[1]).abs(),
    ];
    if local_span
        .iter()
        .any(|span| !span.is_finite() || *span <= 0.0)
    {
        return None;
    }
    let close = |left: f64, right: f64| {
        (left - right).abs() <= EPS_TABULATED_FRAME_EXACT * left.abs().max(right.abs()).max(1.0)
    };
    let axis_matches = |axis: usize, coordinate: usize| match layout {
        FrameLayout::LegacyReflected => {
            close((second[axis] - first[axis]).abs(), local_span[coordinate])
        }
        FrameLayout::PrototypeOffsetPlanar => chart_origin.is_some_and(|origin| {
            signed_unit_chart(
                [local_start[coordinate], local_end[coordinate]],
                [first[axis], second[axis]],
                if coordinate == 0 {
                    origin[axis].abs()
                } else {
                    0.0
                },
            )
            .is_some()
        }),
        FrameLayout::ZeroOffsetPlanar => signed_unit_chart(
            [local_start[coordinate], local_end[coordinate]],
            [first[axis], second[axis]],
            0.0,
        )
        .is_some(),
        FrameLayout::SelectedPlanar => {
            let zero_offset = signed_unit_chart(
                [local_start[coordinate], local_end[coordinate]],
                [first[axis], second[axis]],
                0.0,
            )
            .is_some();
            let prototype_offset = (coordinate == 0)
                .then(|| chart_origin.map(|origin| origin[axis].abs()))
                .flatten()
                .filter(|offset| offset.is_finite() && !close(*offset, 0.0))
                .is_some_and(|offset| {
                    signed_unit_chart(
                        [local_start[coordinate], local_end[coordinate]],
                        [first[axis], second[axis]],
                        offset,
                    )
                    .is_some()
                });
            zero_offset || prototype_offset
        }
    };
    let mut assignment = None;
    for candidate in (0..3).flat_map(|first_axis| {
        (0..3)
            .filter(move |&second_axis| {
                first_axis != second_axis
                    && axis_matches(first_axis, 0)
                    && axis_matches(second_axis, 1)
            })
            .map(move |second_axis| (first_axis, second_axis, 3 - first_axis - second_axis))
    }) {
        if assignment.replace(candidate).is_some() {
            return None;
        }
    }
    let (first_axis, second_axis, sweep_axis) = assignment?;
    let (signed_chart, reflect_sweep) = match layout {
        FrameLayout::LegacyReflected => (None, false),
        FrameLayout::PrototypeOffsetPlanar => (
            Some((
                signed_unit_chart(
                    [local_start[0], local_end[0]],
                    [first[first_axis], second[first_axis]],
                    chart_origin?[first_axis].abs(),
                )?,
                signed_unit_chart(
                    [local_start[1], local_end[1]],
                    [first[second_axis], second[second_axis]],
                    0.0,
                )?,
            )),
            false,
        ),
        FrameLayout::ZeroOffsetPlanar => (
            Some((
                signed_unit_chart(
                    [local_start[0], local_end[0]],
                    [first[first_axis], second[first_axis]],
                    0.0,
                )?,
                signed_unit_chart(
                    [local_start[1], local_end[1]],
                    [first[second_axis], second[second_axis]],
                    0.0,
                )?,
            )),
            false,
        ),
        FrameLayout::SelectedPlanar => {
            let first_intercepts = [
                Some((0.0, false)),
                chart_origin.and_then(|origin| {
                    let intercept = origin[first_axis].abs();
                    (intercept.is_finite() && !close(intercept, 0.0)).then_some((intercept, true))
                }),
            ];
            let mut selected = None;
            for candidate in first_intercepts.into_iter().flatten().filter_map(
                |(first_offset, reflect_sweep)| {
                    Some((
                        (
                            signed_unit_chart(
                                [local_start[0], local_end[0]],
                                [first[first_axis], second[first_axis]],
                                first_offset,
                            )?,
                            signed_unit_chart(
                                [local_start[1], local_end[1]],
                                [first[second_axis], second[second_axis]],
                                0.0,
                            )?,
                        ),
                        reflect_sweep,
                    ))
                },
            ) {
                if selected.replace(candidate).is_some() {
                    return None;
                }
            }
            let (chart, reflect_sweep) = selected?;
            (Some(chart), reflect_sweep)
        }
    };
    let control_points = points.map(|point| {
        let mut placed = [0.0; 3];
        match signed_chart {
            Some(((first_slope, first_intercept), (second_slope, second_intercept))) => {
                placed[first_axis] = first_slope * point[0] + first_intercept;
                placed[second_axis] = second_slope * point[1] + second_intercept;
                placed[sweep_axis] = if reflect_sweep {
                    -first[sweep_axis]
                } else {
                    first[sweep_axis]
                };
            }
            None => {
                let chart_first =
                    first[first_axis].max(second[first_axis]) - (point[0] - local_start[0]);
                let chart_second =
                    first[second_axis].min(second[second_axis]) + (point[1] - local_start[1]);
                placed[first_axis] = if first_axis < 2 {
                    -chart_first
                } else {
                    chart_first
                };
                placed[second_axis] = if second_axis < 2 {
                    -chart_second
                } else {
                    chart_second
                };
                placed[sweep_axis] = first[sweep_axis];
            }
        }
        Point3::from(placed)
    });
    let mut sweep = [0.0; 3];
    sweep[sweep_axis] = if reflect_sweep {
        first[sweep_axis] - second[sweep_axis]
    } else {
        second[sweep_axis] - first[sweep_axis]
    };
    if !sweep[sweep_axis].is_finite() || sweep[sweep_axis] == 0.0 {
        return None;
    }
    Some((control_points, sweep))
}

pub(in super::super) fn placed_tabulated_cylinder_directrix(
    replay: &crate::surface::TabulatedCylinderCurveReplay,
    parameters: &crate::surface::SurfaceParameterRecord,
    chart_origin: Option<[f64; 3]>,
    refusal: &mut crate::lane_refusal::LaneRefusals,
) -> Option<(NurbsCurve, [f64; 3])> {
    let (control_points, sweep) = tabulated_cylinder_placement(replay, parameters, chart_origin)?;
    let mut controls = Vec::new();
    controls.extend(control_points);
    let mut knots = Vec::new();
    knots.extend([0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]);
    match NurbsCurve::from_lanes(3, knots, controls, None, false) {
        Ok(curve) => Some((curve, sweep)),
        Err(error) => {
            refusal.note(
                format_args!(
                    "creo placed tabulated-cylinder directrix record for surface {} at offset {}",
                    parameters.surface_id, parameters.offset
                ),
                &error,
            );
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        extruded_nurbs_surface, oriented_sketch_nurbs_curve, signed_unit_chart,
        translated_nurbs_curve,
    };
    use crate::decode::section::SectionGeometry;
    use cadmpeg_ir::geometry::nurbs::NurbsCurve;
    use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
    use cadmpeg_ir::math::{Point2, Point3};

    #[test]
    fn interpolation_dense_solver_solves_two_row_system() {
        assert_eq!(
            super::RecordedElimination::new(vec![vec![1.0, 0.0], vec![1.0, 1.0]])
                .and_then(|elimination| elimination.solve(vec![[1.0; 3], [2.0; 3]])),
            Some(vec![[1.0; 3]; 2])
        );
    }

    #[test]
    fn recorded_elimination_solves_each_right_hand_side_of_a_pivoted_system() {
        let matrix = vec![
            vec![0.0, 2.0, 1.0, 0.5],
            vec![4.0, -1.0, 0.0, 2.0],
            vec![1.0, 3.0, -2.0, 0.0],
            vec![-2.0, 0.0, 5.0, 1.0],
        ];
        let elimination = super::RecordedElimination::new(matrix.clone()).expect("regular matrix");
        for solution in [
            [
                [1.0, 2.0, 3.0],
                [-4.0, 0.5, 0.0],
                [2.0; 3],
                [7.0, -1.0, 0.25],
            ],
            [[0.0; 3], [1.0, 0.0, -1.0], [3.0, 9.0, 27.0], [-0.5; 3]],
        ] {
            let values = matrix
                .iter()
                .map(|row| {
                    std::array::from_fn(|axis| {
                        row.iter()
                            .zip(&solution)
                            .map(|(entry, value)| entry * value[axis])
                            .sum()
                    })
                })
                .collect();
            let solved = elimination.solve(values).expect("one value per row");
            for (solved, expected) in solved.iter().zip(solution) {
                for axis in 0..3 {
                    assert!((solved[axis] - expected[axis]).abs() < 1e-12);
                }
            }
        }
        assert!(elimination.solve(vec![[0.0; 3]; 3]).is_none());
    }

    #[test]
    fn reversed_sketch_nurbs_keeps_finite_knots_when_endpoint_sum_overflows() {
        let lower = 9.0e307;
        let upper = f64::MAX;
        let geometry = SectionGeometry::Nurbs {
            curve: PcurveNurbs::from_lanes(
                1,
                vec![lower, lower, upper, upper],
                vec![Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)],
                None,
                false,
            )
            .expect("wide finite sketch NURBS"),
        };
        let reversed =
            oriented_sketch_nurbs_curve(&geometry, true).expect("finite reversed sketch NURBS");
        assert_eq!(reversed.knots().as_slice(), [lower, lower, upper, upper]);
        assert_eq!(reversed.control_points()[0], Point3::new(1.0, 0.0, 0.0));
    }

    #[test]
    fn signed_unit_chart_accepts_bounded_endpoint_rounding_only() {
        assert_eq!(
            signed_unit_chart([1.0, 4.0], [1.0, 4.000_03], 0.0),
            Some((1.0, 0.0))
        );
        assert!(signed_unit_chart([1.0, 4.0], [1.0, 4.001], 0.0).is_none());
    }

    #[test]
    fn translating_nurbs_rejects_nonfinite_poles() {
        let curve = NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point3::new(f64::MAX, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
            None,
            false,
        )
        .expect("finite NURBS fixture");

        assert!(translated_nurbs_curve(&curve, [f64::MAX, 0.0, 0.0]).is_none());
        assert_eq!(curve.control_points()[0], Point3::new(f64::MAX, 0.0, 0.0));
    }

    #[test]
    fn translated_nurbs_offsets_control_points() {
        let curve = NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point3::new(1.0, 2.0, 0.0), Point3::new(3.0, 4.0, 0.0)],
            None,
            false,
        )
        .expect("finite curve");
        assert_eq!(
            translated_nurbs_curve(&curve, [0.0, 0.0, 2.0])
                .expect("finite translation")
                .control_points(),
            vec![Point3::new(1.0, 2.0, 2.0), Point3::new(3.0, 4.0, 2.0)]
        );
    }

    fn planar_or_offset_spline(z: f64) -> crate::feature::definitions::FeatureSavedSpline {
        crate::feature::definitions::FeatureSavedSpline {
            entity_id: Some(11),
            declared_point_count: Some(2),
            interpolation_points: vec![[0.0, 0.0, 0.0], [1.0, 0.0, z]],
            interpolation_points_body: Vec::new(),
            endpoint_tangents: Some(crate::feature::definitions::DecodedField {
                value: [[1.0, 0.0, 0.0], [1.0, 0.0, 0.0]],
                body: Vec::new(),
            }),
            parameters: Some(crate::feature::definitions::DecodedField {
                value: vec![0.0, 1.0],
                body: Vec::new(),
            }),
            offset: 64,
        }
    }

    #[test]
    fn a_planar_saved_spline_is_sketch_geometry_and_states_no_refusal() {
        let mut refusal = crate::lane_refusal::LaneRefusals::new();
        assert!(
            crate::decode::with_service_context(|ctx| super::saved_spline_sketch_geometry(
                ctx,
                &planar_or_offset_spline(0.0),
                &mut refusal
            ))
            .expect("test spline allocation")
            .is_some()
        );
        assert!(refusal.take_records().is_empty());
    }

    #[test]
    fn a_non_planar_saved_spline_states_the_interpolation_point_that_left_the_sketch_plane() {
        let mut refusal = crate::lane_refusal::LaneRefusals::new();
        assert!(
            crate::decode::with_service_context(|ctx| super::saved_spline_sketch_geometry(
                ctx,
                &planar_or_offset_spline(2.0),
                &mut refusal
            ))
            .expect("test spline allocation")
            .is_none()
        );
        let records = refusal.take_records();
        assert_eq!(records.len(), 1);
        // The fixture states `z = 2` at interpolation point 1, and the note
        // names that point and that number: both are bytes of the record.
        assert_eq!(
            records[0],
            "creo saved-spline entity 11 at offset 64 sketch geometry record: interpolation \
             point 1 is not on the sketch plane: z states 2"
        );
    }

    #[test]
    fn a_non_planar_saved_spline_tangent_states_the_tangent_that_left_the_sketch_plane() {
        let mut spline = planar_or_offset_spline(0.0);
        spline
            .endpoint_tangents
            .as_mut()
            .expect("endpoint tangents")
            .value[1] = [1.0, 0.0, 3.0];

        let mut refusal = crate::lane_refusal::LaneRefusals::new();
        assert!(
            crate::decode::with_service_context(|ctx| super::saved_spline_sketch_geometry(
                ctx,
                &spline,
                &mut refusal
            ))
            .expect("test spline allocation")
            .is_none()
        );
        let records = refusal.take_records();
        assert_eq!(records.len(), 1);
        assert_eq!(
            records[0],
            "creo saved-spline entity 11 at offset 64 sketch geometry record: endpoint tangent \
             end is not on the sketch plane: z states 3"
        );
    }

    #[test]
    fn saved_spline_records_name_the_entity_and_its_offset() {
        let mut spline = crate::feature::definitions::FeatureSavedSpline {
            entity_id: Some(7),
            declared_point_count: Some(2),
            interpolation_points: Vec::new(),
            interpolation_points_body: Vec::new(),
            endpoint_tangents: None,
            parameters: None,
            offset: 2048,
        };
        assert_eq!(
            super::saved_spline_record(&spline).to_string(),
            "creo saved-spline entity 7 at offset 2048"
        );
        spline.entity_id = None;
        assert_eq!(
            super::saved_spline_record(&spline).to_string(),
            "creo saved-spline entity at offset 2048"
        );
    }

    #[test]
    fn malformed_basis_knots_are_rejected() {
        for knots in [&[][..], &[0.0][..]] {
            assert_eq!(
                crate::decode::with_service_context(|ctx| super::bspline_basis(
                    ctx, 0, 3, 0.5, knots, 4
                ))
                .expect("evaluate the B-spline basis"),
                None
            );
            assert_eq!(
                crate::decode::with_service_context(|ctx| super::bspline_basis_derivative(
                    ctx, 0, 3, 0.5, knots, 4
                ))
                .expect("evaluate the B-spline basis derivative"),
                None
            );
        }
    }

    #[test]
    fn two_refused_extruded_carriers_state_two_records_each_naming_its_carrier() {
        let directrix = NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![
                Point3::new(f64::MAX, 0.0, 0.0),
                Point3::new(f64::MAX, 1.0, 0.0),
            ],
            None,
            false,
        )
        .expect("valid directrix");
        let mut refusal = crate::lane_refusal::LaneRefusals::new();
        let (first, second) = {
            let first = extruded_nurbs_surface(
                &directrix,
                [f64::MAX, 0.0, 0.0],
                &"surface 11 at offset 64",
                &mut refusal,
            );
            let second = extruded_nurbs_surface(
                &directrix,
                [f64::MAX, 0.0, 0.0],
                &"surface 12 at offset 128",
                &mut refusal,
            );
            (first, second)
        };
        assert!(first.is_none(), "the refused ruling states no surface");
        assert!(second.is_none(), "the refused ruling states no surface");
        let records = refusal.take_records();
        assert_eq!(
            records.len(),
            2,
            "one record per refused ruling: {records:?}"
        );
        assert!(
            records[0]
                .starts_with("creo extruded NURBS surface record for surface 11 at offset 64: "),
            "the record names the instance that stated the lanes: {}",
            records[0]
        );
        assert!(
            records[1]
                .starts_with("creo extruded NURBS surface record for surface 12 at offset 128: "),
            "the record names the instance that stated the lanes: {}",
            records[1]
        );
        assert!(
            refusal.take_records().is_empty(),
            "the sink is empty once its records are taken"
        );
    }
}
