// SPDX-License-Identifier: Apache-2.0
//! Pcurve-layer transfer: surface-chart curve lowering, orientation solving,
//! and the pcurve emit pass.

use std::collections::{BTreeMap, HashMap};

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::arc_chart::ArcChart;
use cadmpeg_ir::eval::helix_nurbs::{helix_nurbs, HelixNurbsError};
use cadmpeg_ir::geometry::analytic::{CylinderSurface, TorusSurface};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsError, NurbsSurface, SurfaceParameterAxis};
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry, PcurveNurbs};
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::revolved::{RevolvedForm, RevolvedProfile};
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::PcurveId;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::reflected_knots;
use cadmpeg_ir::scalar::{FiniteReal, PositiveLength, PositiveReal};
use cadmpeg_ir::scalar::{FiniteVector, OrthonormalFrame3, UnitVector3};
use cadmpeg_ir::{AnnotationBuilder, Exactness};

use super::super::graph::{
    analytic_point, bounded_occurrence_range, edge_pcurve_parameters, evaluate_pcurve,
    interval_end, pcurve_nurbs_knots, B5Graph, B5Pcurve, B5SphereGreatCirclePcurve, B5Surface,
    POINT_TOLERANCE,
};
use super::super::vecmath::{components, coordinates};
use super::edges::ordered_subrange;
use super::{point3, vector, CurvePlan, HelixPlan, TransferPlan};
use crate::analytic::{azimuth_sense, ChartMap};
use crate::families::freeform::rolling_ball_patch::{fit_profile, PROFILE_FIT_TOLERANCE_MM};
use crate::math::{distance, unit_vector};
use crate::nurbs::reverse_nurbs_curve;
use cadmpeg_ir::math::array::{add, dot, scale, sub as subtract};

const EPS_PCURVE_RESIDUAL: f64 = 1.0e-9;
const EPS_PCURVE_PARAMETER: f64 = 1.0e-12;

pub(super) fn sphere_great_circle_geometry(
    pcurve: &B5SphereGreatCirclePcurve,
    surface: &B5Surface,
) -> Option<CurveGeometry> {
    let B5Surface::Sphere {
        center,
        frame,
        direction_y,
        radius,
        ..
    } = surface
    else {
        return None;
    };
    let chart_scale = pcurve.chart_scale.get();
    let (sphere_axis, direction_x, direction_y) = (
        components(frame.axis()),
        components(frame.reference()),
        components(direction_y),
    );
    let phase = pcurve.chart_shift.get() / chart_scale + pcurve.phase.get();
    let slope = pcurve.slope.get();
    let plane_axis = unit_vector(add(
        scale(sphere_axis, 1.0),
        add(
            scale(direction_x, -slope * phase.cos()),
            scale(direction_y, -slope * phase.sin()),
        ),
    ))?;
    let ref_direction = add(
        scale(direction_x, -phase.sin()),
        scale(direction_y, phase.cos()),
    );
    let frame =
        OrthonormalFrame3::from_units(plane_axis, UnitVector3::new(vector(ref_direction))?)?;
    Some(CurveGeometry::Solved(SolvedCurveGeometry::Circle(
        cadmpeg_ir::geometry::analytic::CircleCurve::new(*center, frame, *radius),
    )))
}

pub(super) fn sphere_great_circle_pcurve(
    pcurve: &B5SphereGreatCirclePcurve,
) -> Option<(PcurveGeometry, [FiniteReal; 2])> {
    let chart_scale = pcurve.chart_scale.get();
    let (azimuth_origin, azimuth_rate) = if pcurve.uses_affine_parameter() {
        (
            pcurve.chart_shift.get() / chart_scale,
            pcurve.direction.get() / chart_scale,
        )
    } else {
        (0.0, chart_scale.recip())
    };
    let bounds = pcurve.parameter_bounds().finite_endpoints();
    Some((
        PcurveGeometry::SphericalGreatCircle(
            cadmpeg_ir::geometry::pcurve::SphericalGreatCirclePcurve::try_new(
                azimuth_origin,
                azimuth_rate,
                pcurve.chart_shift.get() / chart_scale + pcurve.phase.get(),
                pcurve.slope.get(),
            )
            .ok()?,
        ),
        bounds,
    ))
}

pub(super) fn oriented_line_plan(
    geometry: &CurveGeometry,
    edge_start: [f64; 3],
    edge_end: [f64; 3],
    reach: f64,
) -> Option<CurvePlan> {
    let CurveGeometry::Solved(SolvedCurveGeometry::Line(line_curve)) = geometry else {
        return None;
    };
    let line_origin = line_curve.origin();
    let mut line_direction = line_curve.direction();
    let origin = coordinates(line_origin);
    let direction = components(&line_direction);
    let parameter = |point| dot(subtract(point, origin), direction);
    let mut range = [parameter(edge_start), parameter(edge_end)];
    if !range.into_iter().all(f64::is_finite) || range[0] == range[1] {
        return None;
    }
    let projected = range.map(|value| add(origin, scale(direction, value)));
    let residual = distance(projected[0], edge_start).max(distance(projected[1], edge_end));
    if residual > reach {
        return None;
    }
    if range[0] > range[1] {
        line_direction = line_direction.reversed();
        range = [-range[0], -range[1]];
    }
    Some(CurvePlan {
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
            cadmpeg_ir::geometry::analytic::LineCurve::new(line_origin, line_direction),
        )),
        parameter_range: Some(range),
        cache_fit_tolerance: None,
    })
}

pub(super) fn oriented_circle_plan(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    pcurve: &B5Pcurve,
    surface: &B5Surface,
    geometry: &CurveGeometry,
    endpoint_parameters: [f64; 2],
    [edge_start, edge_end]: [[f64; 3]; 2],
    reach: f64,
) -> Result<Option<CurvePlan>, cadmpeg_core::CodecError> {
    let Some((dimension, scale)) = isoparametric_angle_coordinate(pcurve, surface) else {
        return Ok(None);
    };
    let scale = scale.get();
    if scale == 0.0 {
        return Ok(None);
    }
    if pcurve
        .weights
        .as_ref()
        .is_some_and(|weights| weights.len() != pcurve.control_points.len())
    {
        return Ok(None);
    }
    let Some(start_uv) = evaluate_pcurve(ctx, pcurve, endpoint_parameters[0])? else {
        return Ok(None);
    };
    let Some(end_uv) = evaluate_pcurve(ctx, pcurve, endpoint_parameters[1])? else {
        return Ok(None);
    };
    (|| -> Option<Result<CurvePlan, cadmpeg_core::CodecError>> {
        let angles = [start_uv[dimension] / scale, end_uv[dimension] / scale];
        let delta = angles[1] - angles[0];
        if !delta.is_finite()
            || delta == 0.0
            || delta.abs() > std::f64::consts::TAU + EPS_PCURVE_RESIDUAL
        {
            return None;
        }
        let direction = delta.signum();
        if pcurve.control_points.windows(2).any(|points| {
            direction * (points[1][dimension] - points[0][dimension]) / scale
                < -EPS_PCURVE_PARAMETER
        }) {
            return None;
        }

        let CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve)) = geometry else {
            return None;
        };
        let mut circle_curve = *circle_curve;
        let oriented_angles = if delta < 0.0 {
            circle_curve.reverse_parameterization();
            [-angles[0], -angles[1]]
        } else {
            angles
        };
        let parameter_range = crate::nurbs::canonical_periodic_range(oriented_angles)?;
        let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve));
        let residual = match end_residual(ctx, &geometry, parameter_range, [edge_start, edge_end]) {
            Ok(residual) => residual?,
            Err(error) => return Some(Err(error)),
        };
        if residual > reach {
            return None;
        }
        Some(Ok(CurvePlan {
            geometry,
            parameter_range: Some(parameter_range),
            cache_fit_tolerance: None,
        }))
    })()
    .transpose()
}

/// The greatest distance of the ends of `geometry` over `range` from the ends
/// of the edge.
fn end_residual(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    geometry: &CurveGeometry,
    range: [f64; 2],
    ends: [[f64; 3]; 2],
) -> Result<Option<f64>, cadmpeg_core::CodecError> {
    let mut residual = 0.0_f64;
    for (parameter, end) in range.into_iter().zip(ends) {
        let point = cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
            cadmpeg_ir::eval::decode::curve_point(ctx, geometry, parameter),
        )?)?;
        let Some(point) = point else {
            return Ok(None);
        };
        residual = residual.max(distance(point.get().into(), end));
    }
    Ok(Some(residual))
}

fn isoparametric_angle_coordinate(
    pcurve: &B5Pcurve,
    surface: &B5Surface,
) -> Option<(usize, FiniteReal)> {
    match surface {
        B5Surface::Cylinder { angular_scale, .. }
            if constant_coordinate(&pcurve.control_points, 1).is_some() =>
        {
            Some((0, *angular_scale))
        }
        B5Surface::Cone {
            angular_scale,
            frame,
            direction_y,
            ..
        } if constant_coordinate(&pcurve.control_points, 1).is_some() => {
            let handedness = azimuth_sense(frame, Vector3::from(components(direction_y)));
            Some((0, FiniteReal::new(angular_scale.get() * handedness)?))
        }
        B5Surface::Torus { minor_scale, .. }
            if constant_coordinate(&pcurve.control_points, 0).is_some() =>
        {
            Some((1, (*minor_scale).into()))
        }
        B5Surface::Torus {
            major_scale,
            frame,
            direction_y,
            ..
        } if constant_coordinate(&pcurve.control_points, 1).is_some() => {
            let handedness = azimuth_sense(frame, Vector3::from(direction_y.get()));
            Some((0, FiniteReal::new(major_scale.get() * handedness)?))
        }
        _ => None,
    }
}

pub(super) fn oriented_nurbs_range(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    geometry: &CurveGeometry,
    endpoint_parameters: [f64; 2],
    edge_start: [f64; 3],
    edge_end: [f64; 3],
    reach: f64,
) -> Result<Option<CurvePlan>, cadmpeg_core::CodecError> {
    let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)) = geometry else {
        return Ok(None);
    };
    (|| -> Option<Result<CurvePlan, cadmpeg_core::CodecError>> {
        let domain = cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain(curve)?.endpoints();
        let finite =
            |[first, second]: [f64; 2]| Some([FiniteReal::new(first)?, FiniteReal::new(second)?]);
        let domain_ends = finite(domain)?;
        let ends = finite(endpoint_parameters)?
            .map(|parameter| interval_end(parameter, domain_ends).unwrap_or(parameter));
        let range = bounded_occurrence_range(ends, domain_ends)?.map(FiniteReal::get);
        let (curve, range) = if range[0] > range[1] {
            let reflected = reflected_knots(&[range[1], range[0]], domain);
            (
                reverse_nurbs_curve(curve, domain).ok()?,
                [*reflected.first()?, *reflected.last()?],
            )
        } else {
            (curve.clone(), range)
        };
        let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve));
        let residual = match end_residual(ctx, &geometry, range, [edge_start, edge_end]) {
            Ok(residual) => residual?,
            Err(error) => return Some(Err(error)),
        };
        Some(Ok(CurvePlan {
            geometry,
            parameter_range: (residual <= reach).then_some(range),
            cache_fit_tolerance: None,
        }))
    })()
    .transpose()
}

pub(super) fn isocurve_endpoint_parameters(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    pcurve: &B5Pcurve,
    endpoint_parameters: [f64; 2],
    arcs: &ArcChart,
) -> Result<Option<[f64; 2]>, cadmpeg_core::CodecError> {
    let varying_dimension = if constant_coordinate(&pcurve.control_points, 0).is_some() {
        1
    } else if constant_coordinate(&pcurve.control_points, 1).is_some() {
        0
    } else {
        return Ok(None);
    };
    if pcurve
        .weights
        .as_ref()
        .is_some_and(|weights| weights.len() != pcurve.control_points.len())
    {
        return Ok(None);
    }
    if !pcurve
        .control_points
        .windows(2)
        .all(|pair| pair[0][varying_dimension] <= pair[1][varying_dimension])
        && !pcurve
            .control_points
            .windows(2)
            .all(|pair| pair[0][varying_dimension] >= pair[1][varying_dimension])
    {
        return Ok(None);
    }
    let Some(start) = evaluate_pcurve(ctx, pcurve, endpoint_parameters[0])? else {
        return Ok(None);
    };
    let Some(end) = evaluate_pcurve(ctx, pcurve, endpoint_parameters[1])? else {
        return Ok(None);
    };
    Ok(Some([start, end].map(|native| {
        let point = arcs.point(Point2::new(native[0], native[1]));
        [point.u, point.v][varying_dimension]
    })))
}

pub(super) fn neutral_pcurve_point(
    point: [f64; 2],
    surface: &B5Surface,
    rolling_ball_width: Option<PositiveLength>,
) -> Option<Point2> {
    let straight = |map: ChartMap, scale: PositiveReal| ChartMap {
        factor: [map.factor[0], map.factor[1] * scale.get()],
        ..map
    };
    let map = match surface {
        B5Surface::Plane { chart_scale, .. } => ChartMap {
            factor: [chart_scale.get(); 2],
            ..ChartMap::IDENTITY
        },
        B5Surface::Cylinder {
            angular_scale,
            chart_scale,
            ..
        } => straight(
            ChartMap::arc_lengths(1.0, [angular_scale.get(), 1.0]),
            *chart_scale,
        ),
        B5Surface::Cone {
            frame,
            direction_y,
            radial_angle,
            slant_range,
            slant_shift,
            angular_scale,
            chart_scale,
            ..
        } => straight(
            ChartMap::cone(
                azimuth_sense(frame, Vector3::from(components(direction_y))),
                *angular_scale,
                slant_shift.get() + slant_range.lower(),
                radial_angle.get(),
            ),
            *chart_scale,
        ),
        B5Surface::Torus {
            major_scale,
            minor_scale,
            frame,
            direction_y,
            ..
        } => ChartMap::arc_lengths(
            azimuth_sense(frame, Vector3::from(direction_y.get())),
            [major_scale.get(), minor_scale.get()],
        ),
        B5Surface::Sphere {
            construction_radius,
            ..
        } => ChartMap::arc_lengths(1.0, [construction_radius.get(); 2]),
        B5Surface::RollingBall { .. } => {
            ChartMap::arc_lengths(1.0, [1.0, rolling_ball_width?.get()])
        }
        B5Surface::Nurbs(_)
        | B5Surface::Revolution { .. }
        | B5Surface::UnresolvedNurbs { .. }
        | B5Surface::Unknown { .. } => ChartMap::IDENTITY,
    };
    Some(map.point(point).into())
}

pub(super) fn parameterized_lift(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    pcurve: &B5Pcurve,
    surface: &B5Surface,
    profiles: &std::collections::BTreeMap<u32, crate::families::b5::graph::B5Profile>,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<CurveGeometry>, cadmpeg_core::CodecError> {
    if matches!(surface, B5Surface::Plane { .. }) {
        return lifted_curve_geometry(ctx, pcurve, surface);
    }
    let Some(knots) = pcurve_nurbs_knots(pcurve) else {
        return Ok(None);
    };
    if let B5Surface::Nurbs(surface) = surface {
        if pcurve.degree == 1
            && pcurve.weights.is_none()
            && pcurve.control_points.len() == 2
            && knots.len() == 4
            && knots[0] == knots[1]
            && knots[2] == knots[3]
        {
            let variable = if constant_coordinate(&pcurve.control_points, 0).is_some() {
                Some(1)
            } else if constant_coordinate(&pcurve.control_points, 1).is_some() {
                Some(0)
            } else {
                None
            };
            if let Some(variable) = variable {
                let q0 = pcurve.control_points[0][variable];
                let q1 = pcurve.control_points[1][variable];
                let scale = (knots[2].get() - knots[0].get()) / (q1 - q0);
                if !scale.is_finite() || scale == 0.0 {
                    return Ok(None);
                }
                let Some(mut curve) = nurbs_isocurve(ctx, pcurve, surface, &ArcChart::default())?
                else {
                    return Ok(None);
                };
                if scale < 0.0 {
                    curve.reverse_parameterization();
                }
                let mut mapped = Vec::new();
                for knot in curve.knots() {
                    let coordinate = if scale < 0.0 { -*knot } else { *knot };
                    mapped.push(knots[0].get() + (coordinate - q0) * scale);
                }
                if curve
                    .edit_knots(|knots| knots.copy_from_slice(&mapped))
                    .is_err()
                {
                    return Ok(None);
                }
                return Ok(Some(CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                    curve,
                ))));
            }
        }
    } else if matches!(surface, B5Surface::Cylinder { .. })
        && constant_coordinate(&pcurve.control_points, 0).is_some()
    {
        return Ok(lifted_spline(pcurve, surface));
    } else if let Some(curve) = revolved_isocurve(pcurve, surface) {
        return Ok(Some(CurveGeometry::Solved(curve)));
    }
    let kind = match surface {
        B5Surface::Nurbs(_) => "NURBS",
        B5Surface::Cylinder { .. } => "cylinder",
        B5Surface::Cone { .. } => "cone",
        B5Surface::Sphere { .. } => "sphere",
        B5Surface::Torus { .. } => "torus",
        B5Surface::Revolution { .. } => "revolution",
        _ => return Ok(None),
    };
    let (Some(first), Some(last)) = (knots.first(), knots.last()) else {
        return Ok(None);
    };
    let range = [first.get(), last.get()];
    if !range[0].is_finite() || !range[1].is_finite() || range[0] >= range[1] {
        return Ok(None);
    }
    let eval_3d = |t: f64| -> Result<Option<[f64; 3]>, cadmpeg_core::CodecError> {
        let Some(uv) = evaluate_pcurve(ctx, pcurve, t)? else {
            return Ok(None);
        };
        match surface {
            B5Surface::Nurbs(surface) => {
                let point = cadmpeg_ir::eval::finite_or_refusal(
                    cadmpeg_ir::eval::decode::nurbs_surface_point(ctx, surface, uv[0], uv[1]),
                )?;
                Ok(point.map(|point| point.get().into()))
            }
            B5Surface::Revolution { .. } => {
                Ok(super::super::graph::surface_point(surface, profiles, uv)
                    .map(|point| point.coordinates().map(FiniteReal::get)))
            }
            _ => Ok(analytic_point(surface, uv)),
        }
    };
    let seeds: Vec<f64> = pcurve
        .distinct_knots
        .iter()
        .map(|knot| knot.get())
        .collect();
    let Some((curve, max_err_mm)) = fit_profile(range, &seeds, eval_3d, PROFILE_FIT_TOLERANCE_MM)?
    else {
        return Ok(None);
    };
    refusal.push_directrix_curve_fitted(
        "pcurve lift",
        "object id",
        u64::from(pcurve.object_id),
        max_err_mm,
        kind,
    );
    Ok(Some(CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
        curve,
    ))))
}

pub(super) fn record_spline(
    pcurve: &B5Pcurve,
    map: impl Fn([f64; 2]) -> Option<Point2>,
) -> Option<Result<PcurveNurbs, NurbsError>> {
    let knots: Vec<_> = pcurve_nurbs_knots(pcurve)?
        .into_iter()
        .map(FiniteReal::get)
        .collect();
    let points: Vec<_> = pcurve
        .control_points
        .iter()
        .map(|point| map(point.get()))
        .collect::<Option<_>>()?;
    let weights = pcurve.weights.as_ref();
    let weights = weights.map(|weights| weights.iter().copied().map(PositiveReal::get).collect());
    Some(PcurveNurbs::from_lanes(
        pcurve.degree,
        knots,
        points,
        weights,
        false,
    ))
}

fn lifted_spline(pcurve: &B5Pcurve, surface: &B5Surface) -> Option<CurveGeometry> {
    let nurbs = record_spline(pcurve, |uv| Some(uv.into()))?.ok()?;
    let nurbs = nurbs
        .lift(|uv| {
            analytic_point(surface, [uv.u, uv.v])
                .map_or(Point3::new(f64::NAN, f64::NAN, f64::NAN), Point3::from)
        })
        .ok()?;
    Some(CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)))
}

pub(super) fn lifted_curve_geometry(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    pcurve: &B5Pcurve,
    surface: &B5Surface,
) -> Result<Option<CurveGeometry>, cadmpeg_core::CodecError> {
    if matches!(surface, B5Surface::Plane { .. }) {
        return Ok(lifted_spline(pcurve, surface));
    }
    if let B5Surface::Nurbs(surface) = surface {
        return Ok(nurbs_isocurve(ctx, pcurve, surface, &ArcChart::default())?
            .map(SolvedCurveGeometry::Nurbs)
            .map(CurveGeometry::Solved));
    }
    Ok(revolved_isocurve(pcurve, surface).map(CurveGeometry::Solved))
}

fn revolved_isocurve(pcurve: &B5Pcurve, surface: &B5Surface) -> Option<SolvedCurveGeometry> {
    let first = pcurve.control_points.first()?.get();
    let fixed = if constant_coordinate(&pcurve.control_points, 0).is_some() {
        SurfaceParameterAxis::U
    } else {
        constant_coordinate(&pcurve.control_points, 1)?;
        SurfaceParameterAxis::V
    };
    let Point2 { u, v } = neutral_pcurve_point(first, surface, None)?;
    let (form, v, line_start) = match surface {
        B5Surface::Cylinder {
            origin,
            frame,
            radius,
            ..
        } => (
            RevolvedForm::from(&CylinderSurface::new(*origin, *frame, *radius)),
            v,
            v,
        ),
        B5Surface::Cone {
            origin,
            frame,
            direction_y,
            radial_angle,
            reference_radius,
            slant_shift,
            angular_scale,
            chart_scale,
            ..
        } => {
            let (sine, cosine) = radial_angle.get().sin_cos();
            let profile = RevolvedProfile::Ruled {
                radius: reference_radius.get(),
                slope: cosine / sine,
                ratio: 1.0,
            };
            let handedness = azimuth_sense(frame, Vector3::from(components(direction_y)));
            let cone_map = ChartMap::cone(
                handedness,
                *angular_scale,
                slant_shift.get(),
                radial_angle.get(),
            );
            let map = ChartMap {
                factor: [cone_map.factor[0], cone_map.factor[1] * chart_scale.get()],
                ..cone_map
            };
            let height = map.point(first)[1];
            (RevolvedForm::new(*origin, frame, profile), height, 0.0)
        }
        B5Surface::Torus {
            center,
            frame,
            major_radius,
            minor_radius,
            ..
        } => {
            let torus = TorusSurface::new(*center, *frame, *major_radius, (*minor_radius).into());
            (RevolvedForm::from(&torus), v, 0.0)
        }
        B5Surface::Plane { .. }
        | B5Surface::Sphere { .. }
        | B5Surface::Nurbs(_)
        | B5Surface::UnresolvedNurbs { .. }
        | B5Surface::Unknown { .. }
        | B5Surface::RollingBall { .. }
        | B5Surface::Revolution { .. } => return None,
    };
    let at = match fixed {
        SurfaceParameterAxis::U => u,
        SurfaceParameterAxis::V => v,
    };
    let curve = form.isoline(fixed, at)?.curve(line_start)?;
    Some(curve.geometry)
}

pub(super) fn nurbs_isocurve(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    pcurve: &B5Pcurve,
    surface: &NurbsSurface,
    arcs: &ArcChart,
) -> Result<Option<NurbsCurve>, cadmpeg_core::CodecError> {
    let fixed = if let Some(u) = constant_coordinate(&pcurve.control_points, 0) {
        (SurfaceParameterAxis::U, arcs.point(Point2::new(u, 0.0)).u)
    } else if let Some(v) = constant_coordinate(&pcurve.control_points, 1) {
        (SurfaceParameterAxis::V, arcs.point(Point2::new(0.0, v)).v)
    } else {
        return Ok(None);
    };
    cadmpeg_ir::eval::nurbs_surface_isocurve(ctx, surface, fixed.0, fixed.1).map_err(Into::into)
}

fn constant_coordinate(points: &[FiniteVector<2>], dimension: usize) -> Option<f64> {
    let value = points.first()?[dimension];
    points
        .iter()
        .all(|point| point[dimension] == value)
        .then_some(value)
}

pub(super) fn cylinder_helix(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    pcurve: &B5Pcurve,
    surface: &B5Surface,
    endpoint_parameters: [f64; 2],
    edge_start: [f64; 3],
    edge_end: [f64; 3],
) -> Result<Option<HelixPlan>, cadmpeg_core::CodecError> {
    const FIT_TOLERANCE: PositiveLength = match PositiveLength::new(1e-4) {
        Some(tolerance) => tolerance,
        None => panic!("the helix cache fit tolerance must be positive and finite"),
    };

    let B5Surface::Cylinder {
        origin,
        frame,
        radius,
        ..
    } = surface
    else {
        return Ok(None);
    };
    let (origin, reference_x, axis, radius) = (
        coordinates(*origin),
        components(frame.reference()),
        components(frame.axis()),
        radius.get(),
    );
    if pcurve.degree != 1 || pcurve.control_points.len() != 2 {
        return Ok(None);
    }
    let Some(first) = evaluate_pcurve(ctx, pcurve, endpoint_parameters[0])? else {
        return Ok(None);
    };
    let Some(second) = evaluate_pcurve(ctx, pcurve, endpoint_parameters[1])? else {
        return Ok(None);
    };
    let Some((helix, sweep)) = (|| -> Option<_> {
        let endpoints = [first, second];
        let lifted = endpoints.map(|uv| analytic_point(surface, uv));
        let forward_error = distance(lifted[0]?, edge_start).max(distance(lifted[1]?, edge_end));
        if !forward_error.is_finite() || forward_error > POINT_TOLERANCE {
            return None;
        }
        let mapped = endpoints.map(|point| neutral_pcurve_point(point, surface, None));
        let [Some(start_uv), Some(end_uv)] = mapped else {
            return None;
        };
        let angles = [start_uv.u, end_uv.u];
        let delta_angle = angles[1] - angles[0];
        let heights = [start_uv.v, end_uv.v];
        let delta_height = heights[1] - heights[0];
        if !crate::math::is_helical(radius, delta_angle, delta_height) {
            return None;
        }
        let reference_y = Vector3::from(axis).cross(Vector3::from(reference_x)).into();
        let radial = add(
            scale(reference_x, angles[0].cos()),
            scale(reference_y, angles[0].sin()),
        );
        let tangent = Vector3::from(axis).cross(Vector3::from(radial)).into();
        let sweep = delta_angle.abs();
        let helix = cadmpeg_ir::geometry::helix::HelixCurveConstruction::try_new(
            [0.0, sweep],
            cadmpeg_ir::geometry::helix::HelixFrame {
                center: point3(add(origin, scale(axis, heights[0]))),
                major: vector(scale(radial, radius)),
                minor: vector(scale(tangent, radius * delta_angle.signum())),
                pitch: vector(scale(
                    axis,
                    delta_height / sweep * 2.0 * std::f64::consts::PI,
                )),
                axis: vector(axis),
            },
            0.0,
            None,
        )
        .ok()?;
        Some((helix, sweep))
    })() else {
        return Ok(None);
    };
    let fit = match helix_nurbs(&helix, FIT_TOLERANCE) {
        Ok(fit) => fit,
        Err(HelixNurbsError::Refused(limit)) => return Err(limit.into()),
        Err(HelixNurbsError::NotFinite | HelixNurbsError::ToleranceNotMet) => return Ok(None),
    };
    Ok(Some(HelixPlan {
        definition: ProceduralCurveDefinition::Helix(helix),
        cache: fit.curve,
        parameter_range: [0.0, sweep],
        fit_tolerance: fit.error,
    }))
}

pub(super) type PcurveUses = HashMap<(u32, usize), (PcurveId, [FiniteReal; 2])>;

pub(super) fn emit_pcurves(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    graph: &B5Graph,
    plan: &TransferPlan,
    admission: &mut crate::admission::FamilyEntityAdmission<'_, '_>,
) -> Result<PcurveUses, cadmpeg_core::CodecError> {
    let pcurve_plan = &plan.pcurve_plan;
    let mut occurrence_groups =
        BTreeMap::<u32, BTreeMap<[u64; 2], ([FiniteReal; 2], Vec<(u32, usize)>)>>::new();
    for loop_ in graph.loops.values() {
        for (index, member) in loop_.members.iter().enumerate() {
            let object_id = member.pcurve;
            let edge_id = member.edge;
            let Some((_, _, native_range)) = pcurve_plan.get(&object_id) else {
                continue;
            };
            let parameter_range = edge_pcurve_parameters(graph, edge_id, object_id)
                .and_then(|parameters| ordered_subrange(parameters, *native_range))
                .unwrap_or(*native_range)
                .map(|parameter| {
                    if parameter.get() == 0.0 {
                        FiniteReal::ZERO
                    } else {
                        parameter
                    }
                });

            let ranges = occurrence_groups.entry(object_id).or_default();
            let key = parameter_range.map(|parameter| parameter.get().to_bits());

            let occurrences = &mut ranges
                .entry(key)
                .or_insert_with(|| (parameter_range, Vec::new()))
                .1;
            occurrences.push((loop_.object_id, index));
        }
    }
    let mut pcurve_uses = HashMap::new();
    for (object_id, ranges) in occurrence_groups {
        let (geometry, cylinder_reparameterized, _) = &pcurve_plan[&object_id];
        let range_count = ranges.len();
        for (rank, (parameter_range, occurrences)) in ranges.into_values().enumerate() {
            let id = if range_count == 1 {
                format!("catia:b5:pcurve#{object_id}")
            } else {
                format!("catia:b5:pcurve#{object_id}@{rank}")
            };
            let id = PcurveId::mint(id).map_err(cadmpeg_core::CodecError::malformed)?;
            annotations.exactness(&id, Exactness::ByteExact);
            if *cylinder_reparameterized {
                annotations.derived(&id, "geometry")?;
            }
            if graph
                .pcurves
                .get(&object_id)
                .and_then(|pcurve| pcurve.parameter_range)
                != Some(parameter_range)
            {
                annotations.derived(&id, "metadata.form.parameter_range")?;
            }
            for occurrence in occurrences {
                let use_id = id.clone();
                pcurve_uses.insert(occurrence, (use_id, parameter_range));
            }
            let geometry = geometry.clone();
            admission.charge()?;
            ir.geometry.pcurves.push(Pcurve {
                id,
                geometry,
                metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::general(
                    None,
                    Some(cadmpeg_ir::scalar::FiniteVector::from(parameter_range)),
                    None,
                ),
            });
        }
    }
    Ok(pcurve_uses)
}

#[cfg(test)]
mod tests;
