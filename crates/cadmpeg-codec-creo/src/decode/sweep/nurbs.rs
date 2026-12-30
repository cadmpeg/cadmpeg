// SPDX-License-Identifier: Apache-2.0
//! B-spline basis, interpolation, extruded NURBS helpers, and tabulated-cylinder directrices.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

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
use cadmpeg_ir::scalar::DirectionAboveEpsilon;

const EPS_TABULATED_ENDPOINT_ROUNDING: f64 = 1e-4;
const EPS_TABULATED_FRAME_EXACT: f64 = 1.0e-9;
const EPS_PLANAR_COORDINATE: f64 = 1.0e-12;
const EPS_FILLET_ANGULAR_SWEEP: f64 = 1.0e-9;
const EPS_FILLET_ARC_WEIGHT: f64 = 1.0e-6;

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

#[derive(Debug)]
struct InterpolationSystem {
    knots: Vec<f64>,
    end_thirds: [f64; 2],
    interior: Vec<InteriorRow>,
}

#[derive(Debug)]
struct InteriorRow {
    lower: f64,
    pivot: f64,
    upper: f64,
}

impl InterpolationSystem {
    fn new(ctx: &DecodeContext<'_>, parameters: &[f64]) -> Result<Option<Self>, CodecError> {
        const DEGREE: usize = 3;
        const END_KNOT_COUNT: usize = DEGREE + 1;
        let (&[first, second, ..], &[.., before_last, last]) = (parameters, parameters) else {
            return Ok(None);
        };
        if !parameters
            .windows(2)
            .all(|pair| pair[0].is_finite() && pair[0] < pair[1])
            || !last.is_finite()
        {
            return Ok(None);
        }
        let Some(last_parameter_index) = parameters.len().checked_sub(1) else {
            return Ok(None);
        };
        let mut knots =
            ctx.alloc_filled(END_KNOT_COUNT, first, "creo interpolation curve knots")?;
        knots.extend_from_slice(&parameters[1..last_parameter_index]);
        knots.extend([last; END_KNOT_COUNT]);
        let Some(interior_knot_end) = knots.len().checked_sub(2) else {
            return Ok(None);
        };
        let mut interior = Vec::<InteriorRow>::new();
        for window in knots[2..interior_knot_end].windows(5) {
            let &[outer_before, before, at, after, outer_after] = window else {
                return Ok(None);
            };
            let span = after - before;
            let lower = (after - at) / span * ((after - at) / (after - outer_before));
            let upper = (at - before) / span * ((at - before) / (outer_after - before));
            let center = (after - at) / span * ((at - outer_before) / (after - outer_before))
                + (at - before) / span * ((outer_after - at) / (outer_after - before));
            let pivot = center - lower * interior.last().map_or(0.0, |row| row.upper);
            if !(pivot.is_finite() && pivot > 0.0) {
                return Ok(None);
            }
            interior.push(InteriorRow {
                lower,
                pivot,
                upper: upper / pivot,
            });
        }
        Ok(Some(Self {
            knots,
            end_thirds: [(second - first) / 3.0, (last - before_last) / 3.0],
            interior,
        }))
    }

    fn controls(
        &self,
        points: &[[f64; 3]],
        [start_derivative, end_derivative]: [[f64; 3]; 2],
    ) -> Option<Vec<[f64; 3]>> {
        let [first, interior @ .., last] = points else {
            return None;
        };
        if interior.len() != self.interior.len() {
            return None;
        }
        let along = |origin: &[f64; 3], direction: [f64; 3], step: f64| -> [f64; 3] {
            std::array::from_fn(|axis| origin[axis] + step * direction[axis])
        };
        let mut previous = along(first, start_derivative, self.end_thirds[0]);
        let mut controls = Vec::new();
        controls.extend([*first, previous]);
        for (row, point) in self.interior.iter().zip(interior) {
            previous = along(point, previous, -row.lower).map(|value| value / row.pivot);
            controls.push(previous);
        }
        let mut next = along(last, end_derivative, -self.end_thirds[1]);
        for (row, control) in self.interior.iter().zip(&mut controls[2..]).rev() {
            *control = along(control, next, -row.upper);
            next = *control;
        }
        controls.extend([along(last, end_derivative, -self.end_thirds[1]), *last]);
        Some(controls)
    }
}

/// The clamped cubic through `points` at `parameters`, or the reason that there
/// is none.
fn interpolated_curve(
    ctx: &DecodeContext<'_>,
    points: &[[f64; 3]],
    parameters: &[f64],
    endpoint_derivatives: [[f64; 3]; 2],
) -> Result<Result<NurbsCurve, String>, CodecError> {
    let Some(system) = InterpolationSystem::new(ctx, parameters)? else {
        return Ok(Err("its parameters do not form an increasing row".into()));
    };
    let Some(controls) = system.controls(points, endpoint_derivatives) else {
        return Ok(Err("it has not one parameter for each point".into()));
    };
    let control_points = controls.into_iter().map(Point3::from).collect();
    Ok(
        NurbsCurve::from_lanes(3, system.knots, control_points, None, false)
            .map_err(|error| error.to_string()),
    )
}

pub(in crate::decode) fn interpolation_nurbs_curve(
    ctx: &DecodeContext<'_>,
    points: &[[f64; 3]],
    parameters: &[f64],
    endpoint_derivatives: [[f64; 3]; 2],
) -> Result<Option<NurbsCurve>, CodecError> {
    Ok(interpolated_curve(ctx, points, parameters, endpoint_derivatives)?.ok())
}

/// The curve of a saved spline, or the reason that it forms none.
pub(in super::super) fn saved_spline_nurbs(
    ctx: &DecodeContext<'_>,
    spline: &crate::feature::definitions::FeatureSavedSpline,
) -> Result<Result<NurbsCurve, String>, CodecError> {
    let points = &spline.interpolation_points;
    let Some(declared) = spline.declared_point_count else {
        return Ok(Err("it declares no point count".into()));
    };
    if usize::try_from(declared).ok() != Some(points.len()) {
        return Ok(Err(format!(
            "it declares {declared} interpolation points and {} are read",
            points.len()
        )));
    }
    let Some(parameters) = &spline.parameters else {
        return Ok(Err("its point parameters are not read".into()));
    };
    let Some(tangents) = &spline.endpoint_tangents else {
        return Ok(Err("its end tangents are not read".into()));
    };
    interpolated_curve(ctx, points, &parameters.value, tangents.value)
}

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
) -> Result<Result<SectionGeometry, String>, CodecError> {
    if let Some((subject, z)) = saved_spline_off_plane_input(spline) {
        return Ok(Err(format!(
            "{subject} is not on the sketch plane: z states {z}"
        )));
    }
    let nurbs = match saved_spline_nurbs(ctx, spline)? {
        Ok(nurbs) => nurbs,
        Err(reason) => return Ok(Err(reason)),
    };
    let knots = nurbs.knots().clone();
    let mut controls = Vec::new();
    let weights = match nurbs.pole_rows() {
        cadmpeg_ir::geometry::nurbs::NurbsPoles3::Polynomial { points } => {
            for point in points {
                let [x, y, _] = point.coordinates();
                controls.push(cadmpeg_ir::scalar::FinitePoint2::from_coordinates(x, y));
            }
            None
        }
        cadmpeg_ir::geometry::nurbs::NurbsPoles3::Rational { points } => {
            let mut weights = Vec::new();
            for pole in points {
                let [x, y, _] = pole.point.coordinates();
                controls.push(cadmpeg_ir::scalar::FinitePoint2::from_coordinates(x, y));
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
    Ok(cadmpeg_ir::geometry::pcurve::PcurveNurbs::new(
        nurbs.degree(),
        knots,
        poles,
        nurbs.periodic(),
    )
    .map(|curve| SectionGeometry::Nurbs { curve })
    .map_err(|error| error.to_string()))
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
    let Some(start_u_derivatives) = end_u_derivatives.get(..v_sample_count) else {
        return Ok(None);
    };
    for (v, &start_derivative) in start_u_derivatives.iter().enumerate() {
        let mut samples = Vec::new();
        for u in 0..u_sample_count {
            let Some(point_index) = u
                .checked_mul(v_sample_count)
                .and_then(|row_start| row_start.checked_add(v))
            else {
                return Ok(None);
            };
            let Some(&point) = points.get(point_index) else {
                return Ok(None);
            };
            samples.push(point);
        }
        let Some(end_u_index) = v_sample_count.checked_add(v) else {
            return Ok(None);
        };
        let Some(&end_derivative) = end_u_derivatives.get(end_u_index) else {
            return Ok(None);
        };
        let Some(controls) = u_system.controls(&samples, [start_derivative, end_derivative]) else {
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
    for (v_boundary, boundary_controls) in v_derivative_controls.iter_mut().enumerate() {
        let mut samples = Vec::new();
        for u in 0..u_sample_count {
            let Some(derivative_index) = v_boundary
                .checked_mul(u_sample_count)
                .and_then(|row_start| row_start.checked_add(u))
            else {
                return Ok(None);
            };
            let Some(&derivative) = end_v_derivatives.get(derivative_index) else {
                return Ok(None);
            };
            samples.push(derivative);
        }
        let Some(end_mixed_index) = v_boundary.checked_add(2) else {
            return Ok(None);
        };
        let (Some(&start_mixed), Some(&end_mixed)) = (
            corner_mixed_derivatives.get(v_boundary),
            corner_mixed_derivatives.get(end_mixed_index),
        ) else {
            return Ok(None);
        };
        let Some(controls) = u_system.controls(&samples, [start_mixed, end_mixed]) else {
            return Ok(None);
        };
        *boundary_controls = controls;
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
    NurbsSurface::extruded(directrix, Vector3::from(sweep), [0.0, 1.0])
        .map_err(|error| {
            refusal.note(
                format_args!("creo extruded NURBS surface record for {record}"),
                &error,
            );
        })
        .ok()
}

pub(in super::super) fn tabulated_extruded_nurbs_surface(
    directrix: &NurbsCurve,
    sweep: [f64; 3],
    record: &dyn std::fmt::Display,
    refusal: &mut crate::lane_refusal::LaneRefusals,
) -> Option<NurbsSurface> {
    let (unit, length) = crate::vecmath::normalize_with_length(sweep)?;
    NurbsSurface::extruded(
        directrix,
        Vector3::from(crate::vecmath::unit_length(unit)),
        [0.0, length],
    )
    .map_err(|error| {
        refusal.note(
            format_args!("creo extruded NURBS surface record for {record}"),
            &error,
        );
    })
    .ok()
}

/// Build an exact rational-quadratic-in-`u` by cubic-interpolated-in-`v`
/// tensor-product [`NurbsSurface`] for a decoded `fillet_srf` (`0x29`) carrier.
///
/// The native `u` chart is the rolling-ball sweep angle. A rational
/// quadratic arc is exact in its own rational parameter, not in angle, so
/// the sweep is split into short rational-quadratic spans whose knots are the
/// native angles. Each span stays an exact circular arc, while evaluation at
/// the native angle matches the source chart within stored-sample precision.
pub(in crate::decode) fn rolling_ball_fillet_nurbs_surface(
    ctx: &DecodeContext<'_>,
    carrier: &crate::surface::fillet::FilletSurfaceCarrier,
) -> Result<Option<NurbsSurface>, CodecError> {
    use crate::vecmath::{add, cross, dot, normalize, scale, sub};
    use cadmpeg_ir::geometry::nurbs::{NurbsSurfaceAxis, NurbsSurfaceLanes};
    use cadmpeg_ir::math::Point3;

    const FILLET_ANGLE_STEP: f64 = 0.01;

    let [u0, u1] = carrier.u_bounds;
    let sweep = u1 - u0;
    if !u0.is_finite() || !u1.is_finite() || sweep <= EPS_FILLET_ANGULAR_SWEEP {
        return Ok(None);
    }
    let segment_count_f64 = (sweep / FILLET_ANGLE_STEP).ceil();
    if !segment_count_f64.is_finite() || segment_count_f64 > f64::from(u16::MAX) {
        return Ok(None);
    }
    let Some(segments_u16) = (1..=u16::MAX).find(|&count| f64::from(count) >= segment_count_f64)
    else {
        return Ok(None);
    };
    let segments = usize::from(segments_u16);
    let delta = sweep / f64::from(segments_u16);
    let half = 0.5 * delta;
    let w_mid = half.cos();
    if !w_mid.is_finite() || w_mid <= EPS_FILLET_ARC_WEIGHT {
        return Ok(None);
    }
    let inv_w_mid = 1.0 / w_mid;

    let Some(u_count) = segments
        .checked_mul(2)
        .and_then(|count| count.checked_add(1))
    else {
        return Ok(None);
    };
    let Some(u_knot_count) = u_count.checked_add(3) else {
        return Ok(None);
    };
    let mut u_knots = Vec::with_capacity(u_knot_count);
    u_knots.extend([u0, u0, u0]);
    for segment in 1..segments {
        let Some(segment_f64) = u16::try_from(segment).ok().map(f64::from) else {
            return Ok(None);
        };
        let knot = u0 + segment_f64 * delta;
        u_knots.push(knot);
        u_knots.push(knot);
    }
    u_knots.extend([u1, u1, u1]);

    let mut u_profile = Vec::with_capacity(u_count);
    for segment in 0..segments {
        let Some(segment_f64) = u16::try_from(segment).ok().map(f64::from) else {
            return Ok(None);
        };
        let start_angle = u0 + segment_f64 * delta;
        let mid_angle = u0 + (segment_f64 + 0.5) * delta;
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
    let Some(last_station) = station_count.checked_sub(1) else {
        return Ok(None);
    };
    let Some((c_d1, r_d1, b_d1)) = endpoint_derivatives(1, last_station) else {
        return Ok(None);
    };

    let Some(system) = InterpolationSystem::new(ctx, &carrier.params)? else {
        return Ok(None);
    };
    let Some(c_controls) = system.controls(&carrier.ctr_points, [c_d0, c_d1]) else {
        return Ok(None);
    };
    let Some(r_controls) = system.controls(&radials, [r_d0, r_d1]) else {
        return Ok(None);
    };
    let Some(b_controls) = system.controls(&perp_vectors, [b_d0, b_d1]) else {
        return Ok(None);
    };
    if c_controls.len() != r_controls.len() || c_controls.len() != b_controls.len() {
        return Ok(None);
    }
    let v_count = c_controls.len();

    let mut pole_rows = Vec::with_capacity(u_count);
    let mut weight_rows = Vec::with_capacity(u_count);
    for (weight, coeff_r, coeff_b) in u_profile {
        let mut row = Vec::with_capacity(v_count);
        for index in 0..v_count {
            let point = add(
                c_controls[index],
                add(
                    scale(r_controls[index], coeff_r),
                    scale(b_controls[index], coeff_b),
                ),
            );
            row.push(Point3::new(point[0], point[1], point[2]));
        }
        pole_rows.push(row);
        weight_rows.push(ctx.alloc_filled(v_count, weight, "creo rolling-ball fillet weights")?);
    }
    let par_v_span = carrier.par_v[1] - carrier.par_v[0];
    if !par_v_span.is_finite() || par_v_span <= 0.0 {
        return Ok(None);
    }
    let v_knots = system
        .knots
        .into_iter()
        .map(|knot| (knot - carrier.par_v[0]) / par_v_span)
        .collect::<Vec<_>>();
    let Ok(surface) = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(2, u_knots, false),
        NurbsSurfaceAxis::new(3, v_knots, false),
        NurbsSurfaceLanes::new(pole_rows, Some(weight_rows)),
        false,
    ) else {
        return Ok(None);
    };
    Ok(Some(surface))
}

fn eval_legacy_hermite(
    spline: &crate::legacy_geometry::LegacyHermiteSpline,
    norm_u: f64,
) -> Option<([f64; 3], [f64; 3])> {
    let p0 = *spline.params.first()?;
    let p_last = *spline.params.last()?;
    let span = p_last - p0;
    if !span.is_finite() || span <= 0.0 {
        return None;
    }
    let param = (p0 + norm_u * span).clamp(p0, p_last);
    let last_seg = spline.params.len().checked_sub(2)?;
    let seg = (0..=last_seg)
        .find(|&idx| {
            idx == last_seg
                || idx
                    .checked_add(1)
                    .and_then(|next| spline.params.get(next))
                    .is_some_and(|&next_param| param <= next_param)
        })
        .unwrap_or(last_seg);
    let next_seg = seg.checked_add(1)?;
    let dt = spline.params[next_seg] - spline.params[seg];
    if !dt.is_finite() || dt <= 0.0 {
        return None;
    }
    let frac = ((param - spline.params[seg]) / dt).clamp(0.0, 1.0);
    let s2 = frac * frac;
    let s3 = s2 * frac;
    let h00 = 2.0 * s3 - 3.0 * s2 + 1.0;
    let h10 = s3 - 2.0 * s2 + frac;
    let h01 = -2.0 * s3 + 3.0 * s2;
    let h11 = s3 - s2;
    let d00 = 6.0 * s2 - 6.0 * frac;
    let d10 = 3.0 * s2 - 4.0 * frac + 1.0;
    let d01 = -6.0 * s2 + 6.0 * frac;
    let d11 = 3.0 * s2 - 2.0 * frac;
    let start_pt = spline.points[seg];
    let end_pt = spline.points[next_seg];
    let start_tan = spline.tangents[seg];
    let end_tan = spline.tangents[next_seg];
    let pos = std::array::from_fn(|axis| {
        h00 * start_pt[axis]
            + h10 * dt * start_tan[axis]
            + h01 * end_pt[axis]
            + h11 * dt * end_tan[axis]
    });
    let deriv_t = std::array::from_fn(|axis| {
        (d00 * start_pt[axis] + d01 * end_pt[axis]) / dt
            + d10 * start_tan[axis]
            + d11 * end_tan[axis]
    });
    let deriv_u = deriv_t.map(|value| value * span);
    (pos.into_iter().all(f64::is_finite) && deriv_u.into_iter().all(f64::is_finite))
        .then_some((pos, deriv_u))
}

fn normalized_hermite_knots(
    spline: &crate::legacy_geometry::LegacyHermiteSpline,
) -> Option<Vec<f64>> {
    let p0 = *spline.params.first()?;
    let p_last = *spline.params.last()?;
    let span = p_last - p0;
    if !span.is_finite() || span <= 0.0 {
        return None;
    }
    let mut knots = Vec::with_capacity(spline.params.len());
    for (index, &value) in spline.params.iter().enumerate() {
        let u = if index == 0 {
            0.0
        } else if index.checked_add(1) == Some(spline.params.len()) {
            1.0
        } else {
            (value - p0) / span
        };
        if !u.is_finite() {
            return None;
        }
        knots.push(u);
    }
    Some(knots)
}

fn hermite_bezier_poles_and_knots(
    spline: &crate::legacy_geometry::LegacyHermiteSpline,
    stations: &[f64],
) -> Option<(Vec<[f64; 3]>, Vec<f64>)> {
    let segments = stations.len().checked_sub(1)?;
    if segments == 0 {
        return None;
    }
    let pole_capacity = segments.checked_mul(3)?.checked_add(1)?;
    let knot_capacity = segments.checked_mul(3)?.checked_add(5)?;
    let mut poles = Vec::with_capacity(pole_capacity);
    let mut knots = Vec::with_capacity(knot_capacity);
    knots.extend([stations[0], stations[0], stations[0], stations[0]]);
    for seg in 0..segments {
        let next_seg = seg.checked_add(1)?;
        let u0 = stations[seg];
        let u1 = stations[next_seg];
        let du = u1 - u0;
        if !du.is_finite() || du <= 0.0 {
            return None;
        }
        let (p0, d0) = eval_legacy_hermite(spline, u0)?;
        let (p3, d1) = eval_legacy_hermite(spline, u1)?;
        let p1 = std::array::from_fn(|c| p0[c] + (du / 3.0) * d0[c]);
        let p2 = std::array::from_fn(|c| p3[c] - (du / 3.0) * d1[c]);
        if seg == 0 {
            poles.push(p0);
        }
        poles.push(p1);
        poles.push(p2);
        poles.push(p3);
        if next_seg < segments {
            knots.extend([u1, u1, u1]);
        }
    }
    let end = stations[segments];
    knots.extend([end, end, end, end]);
    Some((poles, knots))
}

fn transform_frame_point(
    frame: crate::surface::PositionalFrame,
    local: [f64; 3],
) -> Option<Point3> {
    let origin = frame.origin();
    let ref_dir = frame.ref_direction();
    let axis = frame.axis();
    let transverse = [
        axis[1] * ref_dir[2] - axis[2] * ref_dir[1],
        axis[2] * ref_dir[0] - axis[0] * ref_dir[2],
        axis[0] * ref_dir[1] - axis[1] * ref_dir[0],
    ];
    let world: [f64; 3] = std::array::from_fn(|c| {
        origin[c] + ref_dir[c] * local[0] + transverse[c] * local[1] + axis[c] * local[2]
    });
    world
        .into_iter()
        .all(f64::is_finite)
        .then(|| Point3::new(world[0], world[1], world[2]))
}

pub(in crate::decode) fn legacy_revolved_spline_nurbs_surface(
    ctx: &DecodeContext<'_>,
    frame: crate::surface::PositionalFrame,
    profile: &crate::legacy_geometry::LegacyHermiteSpline,
    u_bounds: [f64; 2],
) -> Result<Option<NurbsSurface>, CodecError> {
    use cadmpeg_ir::geometry::nurbs::{NurbsSurfaceAxis, NurbsSurfaceLanes};

    const REVOLUTION_ANGLE_STEP: f64 = 0.01;

    let [u0, u1] = u_bounds;
    let sweep = u1 - u0;
    if !u0.is_finite() || !u1.is_finite() || sweep <= EPS_FILLET_ANGULAR_SWEEP {
        return Ok(None);
    }
    let segment_count_f64 = (sweep / REVOLUTION_ANGLE_STEP).ceil();
    if !segment_count_f64.is_finite() || segment_count_f64 > f64::from(u16::MAX) {
        return Ok(None);
    }
    let Some(segments_u16) = (1..=u16::MAX).find(|&count| f64::from(count) >= segment_count_f64)
    else {
        return Ok(None);
    };
    let segments = usize::from(segments_u16);
    let delta = sweep / f64::from(segments_u16);
    let half = 0.5 * delta;
    let w_mid = half.cos();
    if !w_mid.is_finite() || w_mid <= EPS_FILLET_ARC_WEIGHT {
        return Ok(None);
    }
    let inv_w_mid = 1.0 / w_mid;

    let Some(u_count) = segments
        .checked_mul(2)
        .and_then(|count| count.checked_add(1))
    else {
        return Ok(None);
    };
    let Some(u_knot_count) = u_count.checked_add(3) else {
        return Ok(None);
    };
    let mut u_knots = Vec::with_capacity(u_knot_count);
    u_knots.extend([u0, u0, u0]);
    for segment in 1..segments {
        let Some(segment_f64) = u16::try_from(segment).ok().map(f64::from) else {
            return Ok(None);
        };
        let knot = u0 + segment_f64 * delta;
        u_knots.push(knot);
        u_knots.push(knot);
    }
    u_knots.extend([u1, u1, u1]);

    let mut u_profile = Vec::with_capacity(u_count);
    for segment in 0..segments {
        let Some(segment_f64) = u16::try_from(segment).ok().map(f64::from) else {
            return Ok(None);
        };
        let start_angle = u0 + segment_f64 * delta;
        let mid_angle = u0 + (segment_f64 + 0.5) * delta;
        u_profile.push((1.0, start_angle.cos(), start_angle.sin()));
        u_profile.push((
            w_mid,
            mid_angle.cos() * inv_w_mid,
            mid_angle.sin() * inv_w_mid,
        ));
    }
    u_profile.push((1.0, u1.cos(), u1.sin()));

    let Some(stations) = normalized_hermite_knots(profile) else {
        return Ok(None);
    };
    let Some((v_poles, v_knots)) = hermite_bezier_poles_and_knots(profile, &stations) else {
        return Ok(None);
    };
    let v_count = v_poles.len();
    let mut pole_rows = Vec::with_capacity(u_count);
    let mut weight_rows = Vec::with_capacity(u_count);
    for (weight, cos_u, sin_u) in u_profile {
        let mut row = Vec::with_capacity(v_count);
        for pole in &v_poles {
            let local = [
                pole[0] * cos_u - pole[1] * sin_u,
                pole[0] * sin_u + pole[1] * cos_u,
                pole[2],
            ];
            let Some(world) = transform_frame_point(frame, local) else {
                return Ok(None);
            };
            row.push(world);
        }
        pole_rows.push(row);
        weight_rows.push(ctx.alloc_filled(v_count, weight, "creo revolved spline weights")?);
    }
    let Ok(surface) = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(2, u_knots, false),
        NurbsSurfaceAxis::new(3, v_knots, false),
        NurbsSurfaceLanes::new(pole_rows, Some(weight_rows)),
        false,
    ) else {
        return Ok(None);
    };
    Ok(Some(surface))
}

pub(in crate::decode) fn legacy_tabulated_cylinder_nurbs_surface(
    frame: crate::surface::PositionalFrame,
    directrix: &crate::legacy_geometry::LegacyHermiteSpline,
    v_bounds: [f64; 2],
) -> Option<NurbsSurface> {
    use cadmpeg_ir::geometry::nurbs::{NurbsSurfaceAxis, NurbsSurfaceLanes};
    let [v0, v1] = v_bounds;
    if !v0.is_finite() || !v1.is_finite() || v1 <= v0 {
        return None;
    }
    let stations = normalized_hermite_knots(directrix)?;
    let (poles, u_knots) = hermite_bezier_poles_and_knots(directrix, &stations)?;
    let mut pole_rows = Vec::with_capacity(poles.len());
    for pole in poles {
        let start = transform_frame_point(frame, [pole[0], pole[1], pole[2] + v0])?;
        let end = transform_frame_point(frame, [pole[0], pole[1], pole[2] + v1])?;
        pole_rows.push(vec![start, end]);
    }
    NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(3, u_knots, false),
        NurbsSurfaceAxis::new(1, vec![v0, v0, v1, v1], false),
        NurbsSurfaceLanes::new(pole_rows, None),
        false,
    )
    .ok()
}

pub(in crate::decode) fn legacy_ruled_spline_nurbs_surface(
    frame: crate::surface::PositionalFrame,
    first: &crate::legacy_geometry::LegacyHermiteSpline,
    second: &crate::legacy_geometry::LegacyHermiteSpline,
    v_bounds: [f64; 2],
) -> Option<NurbsSurface> {
    use cadmpeg_ir::geometry::nurbs::{NurbsSurfaceAxis, NurbsSurfaceLanes};
    const EPS_MERGED_KNOT: f64 = 1.0e-9;
    let [v0, v1] = v_bounds;
    if !v0.is_finite() || !v1.is_finite() || v1 <= v0 {
        return None;
    }
    let mut merged = normalized_hermite_knots(first)?;
    merged.extend(normalized_hermite_knots(second)?);
    merged.sort_by(f64::total_cmp);
    let mut stations = Vec::with_capacity(merged.len());
    for knot in merged {
        if stations
            .last()
            .is_none_or(|&prev: &f64| (knot - prev).abs() > EPS_MERGED_KNOT)
        {
            stations.push(knot);
        }
    }
    if stations.len() < 2 {
        return None;
    }
    *stations.first_mut()? = 0.0;
    *stations.last_mut()? = 1.0;
    let (poles_1, u_knots) = hermite_bezier_poles_and_knots(first, &stations)?;
    let (poles_2, _) = hermite_bezier_poles_and_knots(second, &stations)?;
    if poles_1.len() != poles_2.len() {
        return None;
    }
    let mut pole_rows = Vec::with_capacity(poles_1.len());
    for (p1, p2) in poles_1.into_iter().zip(poles_2) {
        let blend = |v: f64| std::array::from_fn(|c| (1.0 - v) * p1[c] + v * p2[c]);
        let start = transform_frame_point(frame, blend(v0))?;
        let end = transform_frame_point(frame, blend(v1))?;
        pole_rows.push(vec![start, end]);
    }
    NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(3, u_knots, false),
        NurbsSurfaceAxis::new(1, vec![v0, v0, v1, v1], false),
        NurbsSurfaceLanes::new(pole_rows, None),
        false,
    )
    .ok()
}

fn sketch_nurbs_curve(geometry: &SectionGeometry) -> Option<NurbsCurve> {
    use cadmpeg_ir::geometry::nurbs::{NurbsPoles3, WeightedPole3};
    use cadmpeg_ir::geometry::pcurve::PcurveNurbsPoles;
    use cadmpeg_ir::scalar::FinitePoint3;
    use cadmpeg_ir::scalar::FiniteReal;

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
                projected.push(cadmpeg_ir::scalar::FinitePoint2::from_coordinates(x, y));
            }
            PcurveNurbsPoles::Polynomial { points: projected }
        }
        NurbsPoles3::Rational { points } => {
            let mut projected = Vec::new();
            for pole in points {
                let [x, y, _] = pole.point.coordinates();
                projected.push(WeightedPole2 {
                    point: cadmpeg_ir::scalar::FinitePoint2::from_coordinates(x, y),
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
    for slope in [1.0, -1.0] {
        for reversed in [false, true] {
            let target = if reversed {
                [frame[1], frame[0]]
            } else {
                frame
            };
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
    let mut points = [p0, p1, p2, p3];
    // Tabulated-cylinder directrix point bodies use the symmetric `+0x19`
    // sign-pair table (`0x28`/`0x41` -> `0x3f`/`0xbf`, `0x2d`/`0x46` ->
    // `0x40`/`0xc0`), whereas the shared surface-row scalar lanes keep
    // opposite signs for other surface families (`cap_envelopes`, rotation
    // frames, plane support, and paired-short partner lookups). Flip those
    // signs strictly here during tabulated-cylinder placement.
    let default_cache = crate::scalar::ScalarCache::default();
    for (point, body) in points.iter_mut().zip(&replay.control_point_bodies) {
        let body = body.as_ref();
        let Some(&first_head) = body.first() else {
            continue;
        };
        if first_head == 0x41 && body.len() >= 8 {
            point[0] = -point[0];
        }
        let first_len =
            crate::scalar::decode_tabulated_cylinder_first_coordinate(body, 0, &default_cache)
                .map_or(
                    if matches!(first_head, 0x28 | 0x2d | 0x41 | 0x46) {
                        8
                    } else {
                        7
                    },
                    |(_, end)| end,
                );
        if matches!(body.get(first_len), Some(0x41 | 0x2d | 0x46))
            && first_len.checked_add(8) == Some(body.len())
        {
            point[1] = -point[1];
        }
    }
    let (values, layout) = parameters
        .tabulated_cylinder_frame()
        .map(|frame| {
            let mut values = frame.values().get();
            let heads = frame.prefixes();
            // Apply the tabulated-cylinder sign-pair table per frame lane
            // without changing the shared scalar decoders used by other
            // surface families:
            // - slots 0/3 (first frame lane): `0x41` (`0x3f` -> `0xbf`) and
            //   `0x4a` (`0x40` -> `0xc0`).
            // - slots 1/4 (sweep lane; `0x2d` uses first frame lane): `0x41`
            //   (`0x3f` -> `0xbf`) and `0x46` (`0x40` -> `0xc0`).
            // - slots 2/5 (second lane): `0x41` (`0x3f` -> `0xbf`), `0x2d`
            //   (`0xc0` -> `0x40`), and `0x46` (`0x40` -> `0xc0`).
            for (slot, value) in values.iter_mut().enumerate() {
                let Some(&head) = heads.get(slot) else {
                    continue;
                };
                let negate = match slot {
                    0 | 3 => matches!(head, 0x41 | 0x4a),
                    1 | 4 => matches!(head, 0x41 | 0x46),
                    2 | 5 => matches!(head, 0x41 | 0x2d | 0x46),
                    _ => false,
                };
                if negate {
                    *value = -*value;
                }
            }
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
    for first_axis in 0..3_usize {
        for second_axis in 0..3_usize {
            if first_axis != second_axis
                && axis_matches(first_axis, 0)
                && axis_matches(second_axis, 1)
            {
                let sweep_axis = 3_usize.checked_sub(first_axis)?.checked_sub(second_axis)?;
                if assignment
                    .replace((first_axis, second_axis, sweep_axis))
                    .is_some()
                {
                    return None;
                }
            }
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
    DirectionAboveEpsilon::new(Vector3::from(sweep))?;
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
    use super::{oriented_sketch_nurbs_curve, signed_unit_chart, translated_nurbs_curve};
    use crate::decode::section::SectionGeometry;
    use cadmpeg_ir::geometry::nurbs::NurbsCurve;
    use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
    use cadmpeg_ir::math::{Point2, Point3};

    #[test]
    fn interpolation_reproduces_a_cubic_on_uneven_parameters() {
        let cubic = |t: f64| [t, 2.0 - t * t, t * t * t - 4.0 * t];
        let derivative = |t: f64| [1.0, -2.0 * t, 3.0 * t * t - 4.0];
        let parameters = [-1.0, -0.99, 0.5, 0.75, 2.0, 5.0];
        for count in 2..=parameters.len() {
            let parameters = &parameters[..count];
            let ends = [parameters[0], parameters[count - 1]];
            let curve = crate::decode::with_service_context(|ctx| {
                super::interpolation_nurbs_curve(
                    ctx,
                    &parameters.iter().copied().map(cubic).collect::<Vec<_>>(),
                    parameters,
                    ends.map(derivative),
                )
            })
            .expect("test spline allocation")
            .expect("interpolating curve");
            for step in 0..=20 {
                let t = ends[0] + (ends[1] - ends[0]) * f64::from(step) / 20.0;
                let point = cadmpeg_ir::eval::decode::nurbs_curve_point_at(
                    cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                    &curve,
                    t,
                )
                .expect("point on the curve")
                .get();
                assert!(
                    point.distance(Point3::from(cubic(t))) < 1e-10,
                    "{count} at {t}"
                );
            }
        }
    }

    #[test]
    fn interpolation_needs_one_increasing_parameter_per_point() {
        let interpolate = |points: usize, parameters: &[f64]| {
            crate::decode::with_service_context(|ctx| {
                super::interpolation_nurbs_curve(
                    ctx,
                    &[[0.0; 3]].repeat(points),
                    parameters,
                    [[1.0; 3]; 2],
                )
            })
            .expect("test spline allocation")
            .is_some()
        };
        assert!(interpolate(3, &[0.0, 1.0, 2.0]));
        assert!(!interpolate(2, &[0.0, 1.0, 2.0]));
        assert!(!interpolate(3, &[0.0, 2.0, 1.0]));
        assert!(!interpolate(1, &[0.0]));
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
    fn legacy_tabulated_cylinder_and_ruled_spline_nurbs_evaluate_exact_hermite() {
        let cubic_a = |t: f64| [t, t * t, t * t * t];
        let deriv_a = |t: f64| [1.0, 2.0 * t, 3.0 * t * t];
        let cubic_b = |t: f64| [t + 1.0, 2.0 - t * t, 4.0 + 0.5 * t * t * t];
        let deriv_b = |t: f64| [1.0, -2.0 * t, 1.5 * t * t];

        let params_a = vec![0.0, 0.3, 1.0];
        let params_b = vec![0.0, 0.6, 1.0];
        let spline_a = crate::legacy_geometry::LegacyHermiteSpline {
            points: params_a.iter().copied().map(cubic_a).collect(),
            tangents: params_a.iter().copied().map(deriv_a).collect(),
            params: params_a,
        };
        let spline_b = crate::legacy_geometry::LegacyHermiteSpline {
            points: params_b.iter().copied().map(cubic_b).collect(),
            tangents: params_b.iter().copied().map(deriv_b).collect(),
            params: params_b,
        };
        let frame = crate::surface::PositionalFrame::new(
            [10.0, -2.0, 3.0],
            [0.0, 0.0, 1.0],
            [0.0, 1.0, 0.0],
        )
        .expect("valid orthonormal frame");
        let to_world = |local: [f64; 3]| {
            let o = frame.origin();
            let u = frame.ref_direction();
            let w = frame.axis();
            let v = [
                w[1] * u[2] - w[2] * u[1],
                w[2] * u[0] - w[0] * u[2],
                w[0] * u[1] - w[1] * u[0],
            ];
            Point3::new(
                o[0] + local[0] * u[0] + local[1] * v[0] + local[2] * w[0],
                o[1] + local[0] * u[1] + local[1] * v[1] + local[2] * w[1],
                o[2] + local[0] * u[2] + local[1] * v[2] + local[2] * w[2],
            )
        };

        let tab = super::legacy_tabulated_cylinder_nurbs_surface(frame, &spline_a, [0.0, 5.0])
            .expect("tabulated cylinder NURBS");
        let ruled =
            super::legacy_ruled_spline_nurbs_surface(frame, &spline_a, &spline_b, [0.0, 1.0])
                .expect("ruled spline NURBS");

        for ui in 0..=10 {
            let u = f64::from(ui) / 10.0;
            let pa = cubic_a(u);
            let pb = cubic_b(u);
            for vi in 0..=4 {
                let frac = f64::from(vi) / 4.0;
                let v_tab = 5.0 * frac;
                let expected_tab = to_world([pa[0], pa[1], pa[2] + v_tab]);
                let got_tab = cadmpeg_ir::eval::decode::nurbs_surface_point(
                    cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                    &tab,
                    u,
                    v_tab,
                )
                .expect("tab_cyl evaluation")
                .get();
                assert!(
                    got_tab.distance(expected_tab) < 1.0e-12,
                    "tab_cyl mismatch at ({u}, {v_tab})"
                );

                let expected_ruled = to_world([
                    pa[0] + frac * (pb[0] - pa[0]),
                    pa[1] + frac * (pb[1] - pa[1]),
                    pa[2] + frac * (pb[2] - pa[2]),
                ]);
                let got_ruled = cadmpeg_ir::eval::decode::nurbs_surface_point(
                    cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                    &ruled,
                    u,
                    frac,
                )
                .expect("ruled_srf evaluation")
                .get();
                assert!(
                    got_ruled.distance(expected_ruled) < 1.0e-12,
                    "ruled_srf mismatch at ({u}, {frac})"
                );
            }
        }
    }

    #[test]
    fn legacy_revolved_spline_matches_revolved_hermite_profile() {
        let frame = crate::surface::PositionalFrame::new(
            [1.0, -2.0, 3.0],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
        )
        .expect("frame");
        let profile = crate::legacy_geometry::LegacyHermiteSpline {
            points: vec![[2.0, 0.0, 0.0], [3.0, 0.0, 1.0]],
            tangents: vec![[1.0, 0.0, 1.0], [1.0, 0.0, 1.0]],
            params: vec![0.0, 1.0],
        };
        let nurbs = crate::decode::with_service_context(|ctx| {
            super::legacy_revolved_spline_nurbs_surface(
                ctx,
                frame,
                &profile,
                [0.0, std::f64::consts::PI],
            )
        })
        .expect("revolved spline NURBS")
        .expect("valid revolved NURBS");
        for (u, v, expected) in [
            (0.0, 0.0, [3.0, -2.0, 3.0]),
            (std::f64::consts::FRAC_PI_2, 0.5, [1.0, 0.5, 3.5]),
            (std::f64::consts::PI, 1.0, [-2.0, -2.0, 4.0]),
        ] {
            let pt = cadmpeg_ir::eval::decode::nurbs_surface_point(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                &nurbs,
                u,
                v,
            )
            .expect("surface point")
            .get();
            assert!((pt.x - expected[0]).abs() < 1.0e-7);
            assert!((pt.y - expected[1]).abs() < 1.0e-7);
            assert!((pt.z - expected[2]).abs() < 1.0e-7);
        }
    }
}
