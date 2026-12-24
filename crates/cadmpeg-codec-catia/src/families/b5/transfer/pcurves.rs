// SPDX-License-Identifier: Apache-2.0
//! Pcurve-layer transfer: surface-chart curve lowering, orientation solving,
//! and the pcurve emit pass.

use std::collections::{BTreeMap, HashMap};

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::arc_chart::ArcChart;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface};
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry};
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::PcurveId;
use cadmpeg_ir::math::{reflected_knots, Point2, Vector3};
use cadmpeg_ir::scalar::{FiniteReal, PositiveLength, PositiveReal};
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::units::{FiniteVector, OrthonormalFrame3, UnitVector3};
use cadmpeg_ir::{AnnotationBuilder, Exactness};

use super::super::graph::{
    bounded_occurrence_range, edge_pcurve_parameters, evaluate_pcurve, interval_end,
    pcurve_nurbs_knots, B5Graph, B5Pcurve, B5SphereGreatCirclePcurve, B5Surface,
};
use super::super::vecmath::{add, components, coordinates, scale};
use super::edges::ordered_subrange;
use super::{dot, point3, subtract, vector, CurvePlan, HelixPlan, TransferPlan, POINT_TOLERANCE};
use crate::analytic::signed_reference_frame;
use crate::math::{distance, unit_vector};
use crate::nurbs::reverse_nurbs_curve;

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
        construction_radius,
        ..
    } = surface
    else {
        return None;
    };
    let chart_scale = pcurve.chart_scale.get();
    if chart_scale != construction_radius.get() {
        return None;
    }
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
    let (azimuth_origin, azimuth_rate, bounds) = match pcurve.reflected {
        Some((direction, t_bounds)) => (
            pcurve.chart_shift.get() / chart_scale,
            direction.get() / chart_scale,
            t_bounds.finite_endpoints(),
        ),
        None => (0.0, chart_scale.recip(), pcurve.u_bounds.finite_endpoints()),
    };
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
        let start =
            match cadmpeg_ir::eval::finite_or_refusal(
                match cadmpeg_ir::eval::decode::outer_refusal(
                    cadmpeg_ir::eval::decode::curve_point(ctx, &geometry, parameter_range[0]),
                ) {
                    Ok(value) => value,
                    Err(error) => return Some(Err(error.into())),
                },
            ) {
                Ok(Some(point)) => point,
                Ok(None) => return None,
                Err(limit) => return Some(Err(limit.into())),
            };
        let end =
            match cadmpeg_ir::eval::finite_or_refusal(
                match cadmpeg_ir::eval::decode::outer_refusal(
                    cadmpeg_ir::eval::decode::curve_point(ctx, &geometry, parameter_range[1]),
                ) {
                    Ok(value) => value,
                    Err(error) => return Some(Err(error.into())),
                },
            ) {
                Ok(Some(point)) => point,
                Ok(None) => return None,
                Err(limit) => return Some(Err(limit.into())),
            };
        let residual = distance([start.x, start.y, start.z], edge_start)
            .max(distance([end.x, end.y, end.z], edge_end));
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

/// Sign of the stored azimuth about the axis of a frame whose quarter-turn
/// direction is `direction_y`.
fn azimuth_sense(frame: &OrthonormalFrame3, direction_y: [f64; 3]) -> f64 {
    dot(
        Vector3::from(components(frame.reference()))
            .cross(Vector3::from(direction_y))
            .into(),
        components(frame.axis()),
    )
    .signum()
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
            let handedness = azimuth_sense(frame, components(direction_y));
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
            let handedness = azimuth_sense(frame, direction_y.get());
            Some((0, FiniteReal::new(major_scale.get() * handedness)?))
        }
        _ => None,
    }
}

/// Run a lifted NURBS curve from the first to the second vertex of an edge.
/// The range is absent when a vertex is off the curve.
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
        let domain = cadmpeg_ir::eval::nurbs_curve_parameter_domain(curve)?.endpoints();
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
        let start = match cadmpeg_ir::eval::finite_or_refusal(
            match cadmpeg_ir::eval::decode::outer_refusal(cadmpeg_ir::eval::decode::curve_point(
                ctx, &geometry, range[0],
            )) {
                Ok(value) => value,
                Err(error) => return Some(Err(error.into())),
            },
        ) {
            Ok(Some(point)) => point,
            Ok(None) => return None,
            Err(limit) => return Some(Err(limit.into())),
        };
        let end = match cadmpeg_ir::eval::finite_or_refusal(
            match cadmpeg_ir::eval::decode::outer_refusal(cadmpeg_ir::eval::decode::curve_point(
                ctx, &geometry, range[1],
            )) {
                Ok(value) => value,
                Err(error) => return Some(Err(error.into())),
            },
        ) {
            Ok(Some(point)) => point,
            Ok(None) => return None,
            Err(limit) => return Some(Err(limit.into())),
        };
        let residual = distance([start.x, start.y, start.z], edge_start)
            .max(distance([end.x, end.y, end.z], edge_end));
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
) -> Point2 {
    match surface {
        B5Surface::Cylinder { angular_scale, .. } => {
            Point2::new(point[0] / angular_scale.get(), point[1])
        }
        B5Surface::Cone {
            frame,
            direction_y,
            radial_angle,
            slant_range,
            slant_shift,
            angular_scale,
            ..
        } => Point2::new(
            azimuth_sense(frame, components(direction_y)) * point[0] / angular_scale.get(),
            (point[1] - slant_shift.get() - slant_range.lower()) * radial_angle.get().sin(),
        ),
        B5Surface::Torus {
            major_scale,
            minor_scale,
            frame,
            direction_y,
            ..
        } => Point2::new(
            azimuth_sense(frame, direction_y.get()) * point[0] / major_scale.get(),
            point[1] / minor_scale.get(),
        ),
        B5Surface::Sphere {
            construction_radius,
            ..
        } => Point2::new(
            point[0] / construction_radius.get(),
            point[1] / construction_radius.get(),
        ),
        B5Surface::RollingBall { .. } => Point2::new(
            point[0],
            point[1] / rolling_ball_width.map_or(1.0, PositiveLength::get),
        ),
        _ => Point2::new(point[0], point[1]),
    }
}

/// Lift in the pcurve's parameter gauge, as required by an extrusion directrix.
pub(super) fn parameterized_lift(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    pcurve: &B5Pcurve,
    surface: &B5Surface,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<CurveGeometry>, cadmpeg_core::CodecError> {
    if matches!(surface, B5Surface::Plane { .. }) {
        return lifted_curve_geometry(ctx, pcurve, surface);
    }
    let Some(knots) = pcurve_nurbs_knots(pcurve) else {
        return Ok(None);
    };
    if let B5Surface::Nurbs(surface) = surface {
        // Only a clamped polynomial line states an affine coordinate map.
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
        let (Some(first), Some(last)) = (knots.first(), knots.last()) else {
            return Ok(None);
        };
        let range = [first.get(), last.get()];
        if !range[0].is_finite() || !range[1].is_finite() || range[0] >= range[1] {
            return Ok(None);
        }
        let eval_error = std::cell::RefCell::new(None);
        let eval_3d = |t: f64| -> Option<[f64; 3]> {
            let uv = match evaluate_pcurve(ctx, pcurve, t) {
                Ok(Some(uv)) => uv,
                Ok(None) => return None,
                Err(error) => {
                    *eval_error.borrow_mut() = Some(error);
                    return None;
                }
            };
            let point = match cadmpeg_ir::eval::finite_or_refusal(
                cadmpeg_ir::eval::decode::nurbs_surface_point(ctx, surface, uv[0], uv[1]),
            ) {
                Ok(Some(point)) => point.get(),
                Ok(None) => return None,
                Err(error) => {
                    *eval_error.borrow_mut() = Some(cadmpeg_core::CodecError::ResourceLimit(error));
                    return None;
                }
            };
            Some([point.x, point.y, point.z])
        };
        let fitted = crate::families::freeform::rolling_ball_patch::fit_edge_with_error(
            range, eval_3d, 0.00015,
        )
        .or_else(|| {
            if eval_error.borrow().is_some() {
                return None;
            }
            crate::families::freeform::rolling_ball_patch::fit_edge_with_error(
                range, eval_3d, 0.001,
            )
        });
        if let Some(error) = eval_error.borrow_mut().take() {
            return Err(error);
        }
        let Some(curve) = fitted else {
            return Ok(None);
        };
        let mut max_err_mm = 0.0_f64;
        for step in 0..=64 {
            let f = f64::from(step) / 64.0;
            let t = (range[1] - range[0]).mul_add(f, range[0]);
            let target = eval_3d(t);
            if let Some(error) = eval_error.borrow_mut().take() {
                return Err(error);
            }
            let Some(target) = target else {
                return Ok(None);
            };
            let Some(fitted_point) = cadmpeg_ir::eval::finite_or_refusal(
                cadmpeg_ir::eval::decode::nurbs_curve_point_at(ctx, &curve, t),
            )?
            else {
                return Ok(None);
            };
            let p = fitted_point.get();
            let d = (p.x - target[0])
                .hypot(p.y - target[1])
                .hypot(p.z - target[2]);
            max_err_mm = max_err_mm.max(d);
        }
        refusal.push_directrix_curve_fitted(
            "pcurve lift",
            "object id",
            u64::from(pcurve.object_id),
            max_err_mm,
            "NURBS",
        );
        return Ok(Some(CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            curve,
        ))));
    }
    let B5Surface::Cylinder {
        origin,
        frame,
        radius,
        angular_scale,
        ..
    } = surface
    else {
        return Ok(None);
    };
    if constant_coordinate(&pcurve.control_points, 0).is_none() {
        return Ok(None);
    }
    let points = (pcurve.control_points.iter().map(|uv| {
        point3(cylinder_point(
            coordinates(*origin),
            components(frame.reference()),
            components(frame.axis()),
            radius.get(),
            angular_scale.get(),
            uv.get(),
        ))
    }))
    .collect::<Vec<_>>();
    let knots = (knots.into_iter().map(FiniteReal::get)).collect::<Vec<_>>();
    let weights = pcurve
        .weights
        .as_ref()
        .map(|weights| (weights.iter().copied().map(PositiveReal::get)).collect::<Vec<_>>());
    Ok(
        NurbsCurve::from_lanes(pcurve.degree, knots, points, weights, false)
            .ok()
            .map(SolvedCurveGeometry::Nurbs)
            .map(CurveGeometry::Solved),
    )
}

pub(super) fn lifted_curve_geometry(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    pcurve: &B5Pcurve,
    surface: &B5Surface,
) -> Result<Option<CurveGeometry>, cadmpeg_core::CodecError> {
    let Some(native_knots) = pcurve_nurbs_knots(pcurve) else {
        return Ok(None);
    };
    if let B5Surface::Plane {
        origin,
        frame,
        direction_v,
        ..
    } = surface
    {
        let knots = native_knots
            .into_iter()
            .map(FiniteReal::get)
            .collect::<Vec<_>>();
        let (origin, direction_u) = (coordinates(*origin), components(frame.reference()));
        let points = pcurve
            .control_points
            .iter()
            .map(|uv| {
                point3(add(
                    origin,
                    add(scale(direction_u, uv[0]), scale(direction_v.get(), uv[1])),
                ))
            })
            .collect::<Vec<_>>();
        let weights = pcurve.weights.as_ref().map(|weights| {
            weights
                .iter()
                .copied()
                .map(PositiveReal::get)
                .collect::<Vec<_>>()
        });
        return Ok(cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
            pcurve.degree,
            knots,
            points,
            weights,
            false,
        )
        .ok()
        .map(SolvedCurveGeometry::Nurbs)
        .map(CurveGeometry::Solved));
    }
    if let B5Surface::Nurbs(surface) = surface {
        return Ok(nurbs_isocurve(ctx, pcurve, surface, &ArcChart::default())?
            .map(SolvedCurveGeometry::Nurbs)
            .map(CurveGeometry::Solved));
    }
    Ok((|| -> Option<CurveGeometry> {
        match surface {
            B5Surface::UnresolvedNurbs { .. }
            | B5Surface::Unknown { .. }
            | B5Surface::RollingBall { .. }
            | B5Surface::Sphere { .. }
            | B5Surface::Nurbs(_) => None,
            B5Surface::Plane { .. } => None,
            B5Surface::Cylinder {
                origin,
                frame,
                radius,
                angular_scale,
                ..
            } if constant_coordinate(&pcurve.control_points, 0).is_some() => {
                let first = pcurve.control_points.first()?;
                let line_origin = cylinder_point(
                    coordinates(*origin),
                    components(frame.reference()),
                    components(frame.axis()),
                    radius.get(),
                    angular_scale.get(),
                    first.get(),
                );
                Some(CurveGeometry::Solved(SolvedCurveGeometry::Line(
                    cadmpeg_ir::geometry::analytic::LineCurve::new(
                        FinitePoint3::new(point3(line_origin))?,
                        *frame.axis(),
                    ),
                )))
            }
            B5Surface::Cone {
                origin,
                frame,
                direction_y,
                radial_angle,
                angular_scale,
                reference_radius,
                ..
            } if constant_coordinate(&pcurve.control_points, 0).is_some() => {
                let [u, _] = pcurve.control_points.first()?.get();
                let angle = u / angular_scale.get();
                let radial = add(
                    scale(components(frame.reference()), angle.cos()),
                    scale(components(direction_y), angle.sin()),
                );
                Some(CurveGeometry::Solved(SolvedCurveGeometry::Line(
                    cadmpeg_ir::geometry::analytic::LineCurve::new(
                        FinitePoint3::new(point3(add(
                            coordinates(*origin),
                            scale(radial, reference_radius.get()),
                        )))?,
                        UnitVector3::new(vector(add(
                            scale(components(frame.axis()), radial_angle.get().sin()),
                            scale(radial, radial_angle.get().cos()),
                        )))?,
                    ),
                )))
            }
            B5Surface::Torus {
                center,
                frame,
                direction_y,
                major_radius,
                minor_radius,
                major_scale,
                ..
            } if constant_coordinate(&pcurve.control_points, 0).is_some() => {
                let u = pcurve.control_points.first()?[0];
                let angle = u / major_scale.get();
                let radial = add(
                    scale(components(frame.reference()), angle.cos()),
                    scale(direction_y.get(), angle.sin()),
                );
                Some(CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                    cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                        point3(add(coordinates(*center), scale(radial, major_radius.get()))),
                        vector(
                            Vector3::from(radial)
                                .cross(Vector3::from(components(frame.axis())))
                                .into(),
                        ),
                        vector(radial),
                        minor_radius.get(),
                    )
                    .ok()?,
                )))
            }
            B5Surface::Torus {
                center,
                frame,
                major_radius,
                minor_radius,
                minor_scale,
                ..
            } => {
                let v = constant_coordinate(&pcurve.control_points, 1)?;
                let angle = v / minor_scale.get();
                let signed_radius = major_radius.get() + minor_radius.get() * angle.cos();
                Some(CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                    cadmpeg_ir::geometry::analytic::CircleCurve::new(
                        FinitePoint3::new(point3(add(
                            coordinates(*center),
                            scale(components(frame.axis()), minor_radius.get() * angle.sin()),
                        )))?,
                        signed_reference_frame(*frame, signed_radius),
                        PositiveLength::new(signed_radius.abs())?,
                    ),
                )))
            }
            B5Surface::Cone {
                origin,
                frame,
                radial_angle,
                reference_radius,
                slant_shift,
                ..
            } => {
                let slant = constant_coordinate(&pcurve.control_points, 1)? - slant_shift.get();
                let radius = reference_radius.get() + slant * radial_angle.get().cos();
                Some(CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                    cadmpeg_ir::geometry::analytic::CircleCurve::new(
                        FinitePoint3::new(point3(add(
                            coordinates(*origin),
                            scale(components(frame.axis()), slant * radial_angle.get().sin()),
                        )))?,
                        signed_reference_frame(*frame, radius),
                        PositiveLength::new(radius.abs())?,
                    ),
                )))
            }
            B5Surface::Cylinder {
                origin,
                frame,
                radius,
                ..
            } => {
                let v = constant_coordinate(&pcurve.control_points, 1)?;
                Some(CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                    cadmpeg_ir::geometry::analytic::CircleCurve::new(
                        FinitePoint3::new(point3(add(
                            coordinates(*origin),
                            scale(components(frame.axis()), v),
                        )))?,
                        *frame,
                        *radius,
                    ),
                )))
            }
            B5Surface::Revolution { .. } => None,
        }
    })())
}

pub(super) fn nurbs_isocurve(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    pcurve: &B5Pcurve,
    surface: &NurbsSurface,
    arcs: &ArcChart,
) -> Result<Option<NurbsCurve>, cadmpeg_core::CodecError> {
    use cadmpeg_ir::geometry::nurbs::SurfaceParameterAxis;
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

pub(super) fn cylinder_point(
    origin: [f64; 3],
    reference_x: [f64; 3],
    axis: [f64; 3],
    radius: f64,
    angular_scale: f64,
    uv: [f64; 2],
) -> [f64; 3] {
    let reference_y = Vector3::from(axis).cross(Vector3::from(reference_x)).into();
    let angle = uv[0] / angular_scale;
    add(
        origin,
        add(
            scale(
                add(
                    scale(reference_x, angle.cos()),
                    scale(reference_y, angle.sin()),
                ),
                radius,
            ),
            scale(axis, uv[1]),
        ),
    )
}

pub(super) fn cylinder_helix(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    pcurve: &B5Pcurve,
    surface: &B5Surface,
    endpoint_parameters: [f64; 2],
    edge_start: [f64; 3],
    edge_end: [f64; 3],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<HelixPlan>, cadmpeg_core::CodecError> {
    const FIT_TOLERANCE: PositiveReal = match PositiveReal::new(1e-4) {
        Some(tolerance) => tolerance,
        None => panic!("the helix cache fit tolerance must be positive and finite"),
    };

    let B5Surface::Cylinder {
        origin,
        frame,
        radius,
        angular_scale,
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
    let Some((definition, sweep)) = (|| -> Option<_> {
        let endpoints = [first, second];
        let lifted = endpoints
            .map(|uv| cylinder_point(origin, reference_x, axis, radius, angular_scale.get(), uv));
        let forward_error = distance(lifted[0], edge_start).max(distance(lifted[1], edge_end));
        if !forward_error.is_finite() || forward_error > POINT_TOLERANCE {
            return None;
        }
        let angles = endpoints.map(|point| point[0] / angular_scale.get());
        let delta_angle = angles[1] - angles[0];
        let delta_height = endpoints[1][1] - endpoints[0][1];
        if delta_angle == 0.0 || delta_height == 0.0 {
            return None;
        }
        let reference_y = Vector3::from(axis).cross(Vector3::from(reference_x)).into();
        let radial = add(
            scale(reference_x, angles[0].cos()),
            scale(reference_y, angles[0].sin()),
        );
        let tangent = Vector3::from(axis).cross(Vector3::from(radial)).into();
        let sweep = delta_angle.abs();
        let definition = ProceduralCurveDefinition::Helix(
            cadmpeg_ir::geometry::helix::HelixCurveConstruction::try_new(
                [0.0, sweep],
                cadmpeg_ir::geometry::helix::HelixFrame {
                    center: point3(add(origin, scale(axis, endpoints[0][1]))),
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
            .ok()?,
        );
        Some((definition, sweep))
    })() else {
        return Ok(None);
    };
    let Some(cache) = crate::nurbs::circular_helix_cache(
        &definition,
        FIT_TOLERANCE,
        refusal,
        "b5 helix edge construction",
    ) else {
        return Ok(None);
    };
    let poles = cache.curve.pole_rows();
    let Some(cache_start) = poles.point_at(0) else {
        return Ok(None);
    };
    let Some(last) = poles.count().checked_sub(1) else {
        return Ok(None);
    };
    let Some(cache_end) = poles.point_at(last) else {
        return Ok(None);
    };
    if distance([cache_start.x, cache_start.y, cache_start.z], edge_start) > POINT_TOLERANCE
        || distance([cache_end.x, cache_end.y, cache_end.z], edge_end) > POINT_TOLERANCE
    {
        return Ok(None);
    }
    Ok(Some(HelixPlan {
        definition,
        cache: cache.curve,
        parameter_range: [0.0, sweep],
        fit_tolerance: cache.fit_tolerance,
    }))
}

/// Emitted pcurve carriers and intervals indexed by native loop and member.
pub(super) type PcurveUses = HashMap<(u32, usize), (PcurveId, [FiniteReal; 2])>;

/// Emit distinct pcurve occurrences grouped by native parameter range,
/// returning each emitted carrier and its forward interval by
/// `(loop_id, member_index)`.
pub(super) fn emit_pcurves(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    graph: &B5Graph,
    plan: &TransferPlan,
    admission: &mut crate::families::FamilyEntityAdmission<'_, '_>,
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
                    Some(cadmpeg_ir::units::FiniteVector::from(parameter_range)),
                    None,
                ),
            });
        }
    }
    Ok(pcurve_uses)
}

#[cfg(test)]
mod tests;
