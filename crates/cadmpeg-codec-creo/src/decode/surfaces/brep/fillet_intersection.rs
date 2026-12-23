// SPDX-License-Identifier: Apache-2.0
//! Sampled intersections of a fillet or other solved surface with an analytic face.

use cadmpeg_core::{decode::DecodeContext, CodecError};
use cadmpeg_ir::geometry::{
    analytic::ConeSurface, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry,
    SurfaceGeometry,
};

use crate::curve::TwoChartPcurveSamples;
use crate::vecmath::dot;

const EPS_STORED_SAMPLE: f64 = 1.0e-5;
const EPS_PARAMETER: f64 = 1.0e-10;
const EPS_RESIDUAL: f64 = 1.0e-9;
const EPS_CONE_RATIO: f64 = 1.0e-9;
const EPS_TANGENT_RESIDUAL: f64 = 1.0e-6;
const EPS_VERTEX_STEP: f64 = 1.0e-12;
const STEP_H: f64 = 1.0e-6;
const EPS_SPLINE_AGREEMENT: f64 = 1.0e-7;
const VALIDATION_INTERVALS: [usize; 4] = [32, 64, 128, 256];

enum AnalyticEquation {
    Plane {
        origin: [f64; 3],
        normal: [f64; 3],
    },
    Cylinder {
        origin: [f64; 3],
        axis: [f64; 3],
        radius: f64,
    },
    Cone {
        origin: [f64; 3],
        axis: [f64; 3],
        radius: f64,
        slope: f64,
    },
}

impl AnalyticEquation {
    fn from_surface(surface: &SurfaceGeometry) -> Option<Self> {
        match surface {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) => Some(Self::Plane {
                origin: plane.origin().get().into(),
                normal: (*plane.frame().axis().as_raw()).into(),
            }),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)) => {
                Some(Self::Cylinder {
                    origin: cylinder.origin().get().into(),
                    axis: (*cylinder.frame().axis().as_raw()).into(),
                    radius: cylinder.radius().get(),
                })
            }
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone)) => Self::from_cone(cone),
            _ => None,
        }
    }

    fn from_cone(cone: &ConeSurface) -> Option<Self> {
        ((cone.ratio().get() - 1.0).abs() <= EPS_CONE_RATIO).then_some(())?;
        let slope = cone.half_angle().get().tan();
        (slope.is_finite() && slope.abs() > EPS_PARAMETER).then_some(())?;
        Some(Self::Cone {
            origin: cone.origin().get().into(),
            axis: (*cone.frame().axis().as_raw()).into(),
            radius: cone.radius().get(),
            slope,
        })
    }

    fn residual(&self, point: [f64; 3]) -> Option<f64> {
        let relative = |origin: [f64; 3]| -> [f64; 3] {
            std::array::from_fn(|index| point[index] - origin[index])
        };
        match self {
            Self::Plane { origin, normal } => Some(dot(*normal, relative(*origin))),
            Self::Cylinder {
                origin,
                axis,
                radius,
            } => {
                let relative = relative(*origin);
                let axial = dot(relative, *axis);
                let radial: [f64; 3] =
                    std::array::from_fn(|index| relative[index] - axial * axis[index]);
                let distance = dot(radial, radial).sqrt();
                distance.is_finite().then_some(distance - radius)
            }
            Self::Cone {
                origin,
                axis,
                radius,
                slope,
            } => {
                let relative = relative(*origin);
                let axial = dot(relative, *axis);
                let radial: [f64; 3] =
                    std::array::from_fn(|index| relative[index] - axial * axis[index]);
                let distance = dot(radial, radial).sqrt();
                let expected = (radius + axial * slope).abs();
                (distance.is_finite() && expected.is_finite()).then_some(distance - expected)
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ParameterAxis {
    U,
    V,
}

impl ParameterAxis {
    const fn fixed(self) -> Self {
        match self {
            Self::U => Self::V,
            Self::V => Self::U,
        }
    }
}

fn evaluate(
    ctx: &DecodeContext<'_>,
    surface: &SurfaceGeometry,
    u: f64,
    v: f64,
) -> Result<Option<[f64; 3]>, CodecError> {
    let Some(point) =
        cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
            cadmpeg_ir::eval::decode::surface_point(ctx, surface, u, v),
        )?)?
    else {
        return Ok(None);
    };
    let point = point.get();
    Ok(Some([point.x, point.y, point.z]))
}

fn agrees_within(first: [f64; 3], second: [f64; 3], tolerance: f64) -> bool {
    let scale = first
        .into_iter()
        .chain(second)
        .map(f64::abs)
        .fold(1.0, f64::max);
    first
        .into_iter()
        .zip(second)
        .all(|(first, second)| (first - second).abs() <= tolerance * scale)
}

struct Sample {
    u: f64,
    v: f64,
    point: [f64; 3],
}

impl Sample {
    fn parameter(&self, axis: ParameterAxis) -> f64 {
        match axis {
            ParameterAxis::U => self.u,
            ParameterAxis::V => self.v,
        }
    }

    fn variable(&self, axis: ParameterAxis) -> f64 {
        self.parameter(axis.fixed())
    }
}

fn interpolate_variable(samples: &[(f64, f64)], value: f64) -> Option<f64> {
    if samples.len() < 2 {
        return None;
    }
    if value <= samples[0].0 {
        return Some(samples[0].1);
    }
    for pair in samples.windows(2) {
        let (s0, x0) = pair[0];
        let (s1, x1) = pair[1];
        if value <= s1 {
            let fraction = (value - s0) / (s1 - s0);
            return Some(x0 + fraction * (x1 - x0));
        }
    }
    Some(samples[samples.len() - 1].1)
}

#[derive(Clone, Copy)]
struct FixedCoordinates {
    u_bounds: [f64; 2],
    v_bounds: [f64; 2],
}

#[derive(Clone, Copy)]
struct VariableSolve {
    bounds: FixedCoordinates,
    parameter_axis: ParameterAxis,
    fixed: f64,
    guess: f64,
    tangent: bool,
}

fn solve_variable(
    ctx: &DecodeContext<'_>,
    surface: &SurfaceGeometry,
    equation: &AnalyticEquation,
    solve: VariableSolve,
) -> Result<Option<(f64, [f64; 3])>, CodecError> {
    let VariableSolve {
        bounds,
        parameter_axis,
        fixed,
        guess,
        tangent,
    } = solve;
    let scale = surface_scale(surface).max(1.0);
    let coordinate = |variable: f64| -> (f64, f64) {
        match parameter_axis {
            ParameterAxis::U => (fixed, variable),
            ParameterAxis::V => (variable, fixed),
        }
    };
    let [variable_min, variable_max] = match parameter_axis {
        ParameterAxis::U => bounds.v_bounds,
        ParameterAxis::V => bounds.u_bounds,
    };
    let evaluate_residual = |variable: f64| -> Result<Option<([f64; 3], f64)>, CodecError> {
        let (u, v) = coordinate(variable);
        let Some(point) = evaluate(ctx, surface, u, v)? else {
            return Ok(None);
        };
        let Some(residual) = equation.residual(point) else {
            return Ok(None);
        };
        Ok(Some((point, residual)))
    };
    if tangent {
        let residual_tolerance = EPS_TANGENT_RESIDUAL * scale;
        let mut variable = guess.clamp(variable_min, variable_max);
        let h = 1.0e-3;
        for _ in 0..40 {
            let Some((_, residual)) = evaluate_residual(variable)? else {
                return Ok(None);
            };
            let near_lower = variable - variable_min < h;
            let near_upper = variable_max - variable < h;
            let (step, curvature) = if near_lower {
                let one = (variable + h).clamp(variable_min, variable_max);
                let two = (variable + 2.0 * h).clamp(variable_min, variable_max);
                if (one - variable).abs() <= EPS_VERTEX_STEP || (two - one).abs() <= EPS_VERTEX_STEP
                {
                    break;
                }
                let Some((_, r1)) = evaluate_residual(one)? else {
                    return Ok(None);
                };
                let Some((_, r2)) = evaluate_residual(two)? else {
                    return Ok(None);
                };
                let a = r1 - residual;
                let b = r2 - residual;
                let denominator = 2.0 * (b - 2.0 * a);
                if !denominator.is_finite() || denominator.abs() <= 1.0e-18 {
                    break;
                }
                (-h * (4.0 * a - b) / denominator, b - 2.0 * a)
            } else if near_upper {
                let one = (variable - h).clamp(variable_min, variable_max);
                let two = (variable - 2.0 * h).clamp(variable_min, variable_max);
                if (variable - one).abs() <= EPS_VERTEX_STEP || (one - two).abs() <= EPS_VERTEX_STEP
                {
                    break;
                }
                let Some((_, r1)) = evaluate_residual(one)? else {
                    return Ok(None);
                };
                let Some((_, r2)) = evaluate_residual(two)? else {
                    return Ok(None);
                };
                let a = r1 - residual;
                let b = r2 - residual;
                let denominator = 2.0 * (b - 2.0 * a);
                if !denominator.is_finite() || denominator.abs() <= 1.0e-18 {
                    break;
                }
                (h * (4.0 * a - b) / denominator, b - 2.0 * a)
            } else {
                let minus = (variable - h).clamp(variable_min, variable_max);
                let plus = (variable + h).clamp(variable_min, variable_max);
                let Some((_, r_minus)) = evaluate_residual(minus)? else {
                    return Ok(None);
                };
                let Some((_, r_plus)) = evaluate_residual(plus)? else {
                    return Ok(None);
                };
                let denominator = 2.0 * (r_minus - 2.0 * residual + r_plus);
                if !denominator.is_finite() || denominator.abs() <= 1.0e-18 {
                    break;
                }
                (
                    0.5 * (plus - minus) * (r_minus - r_plus) / denominator,
                    r_minus - 2.0 * residual + r_plus,
                )
            };
            if !step.is_finite() || curvature.abs() <= 1.0e-18 {
                break;
            }
            let next = (variable + step.clamp(-0.05, 0.05)).clamp(variable_min, variable_max);
            if (next - variable).abs() <= EPS_VERTEX_STEP {
                variable = next;
                break;
            }
            variable = next;
        }
        let Some((point, residual)) = evaluate_residual(variable)? else {
            return Ok(None);
        };
        return Ok((residual.abs() <= residual_tolerance).then_some((variable, point)));
    }
    let tolerance = EPS_RESIDUAL * scale;
    let mut variable = guess.clamp(variable_min, variable_max);
    let Some((mut point, mut residual)) = evaluate_residual(variable)? else {
        return Ok(None);
    };
    if residual.abs() <= tolerance {
        return Ok(Some((variable, point)));
    }
    let mut previous = variable;
    let mut previous_residual = residual;
    variable = (variable + 1.0e-4).clamp(variable_min, variable_max);
    for _ in 0..40 {
        let Some((next_point, next_residual)) = evaluate_residual(variable)? else {
            return Ok(None);
        };
        point = next_point;
        residual = next_residual;
        if residual.abs() <= tolerance {
            return Ok(Some((variable, point)));
        }
        let denominator = residual - previous_residual;
        if !denominator.is_finite() || denominator.abs() <= 1.0e-18 {
            break;
        }
        let step = residual * (variable - previous) / denominator;
        if !step.is_finite() {
            return Ok(None);
        }
        let next = (variable - step.clamp(-0.05, 0.05)).clamp(variable_min, variable_max);
        if (next - variable).abs() <= 1.0e-14 {
            break;
        }
        previous = variable;
        previous_residual = residual;
        variable = next;
    }
    for _ in 0..20 {
        let Some((current_point, current_residual)) = evaluate_residual(variable)? else {
            return Ok(None);
        };
        point = current_point;
        residual = current_residual;
        if residual.abs() <= tolerance {
            return Ok(Some((variable, point)));
        }
        let h = STEP_H;
        let plus = (variable + h).clamp(variable_min, variable_max);
        let minus = (variable - h).clamp(variable_min, variable_max);
        if (plus - minus).abs() <= EPS_VERTEX_STEP {
            break;
        }
        let Some((_, residual_plus)) = evaluate_residual(plus)? else {
            return Ok(None);
        };
        let Some((_, residual_minus)) = evaluate_residual(minus)? else {
            return Ok(None);
        };
        let derivative = (residual_plus - residual_minus) / (plus - minus);
        if !derivative.is_finite() || derivative.abs() <= 1.0e-14 {
            break;
        }
        let step = (residual / derivative).clamp(-0.05, 0.05);
        let next = (variable - step).clamp(variable_min, variable_max);
        if (next - variable).abs() <= 1.0e-14 {
            break;
        }
        variable = next;
    }
    Ok((residual.abs() <= tolerance).then_some((variable, point)))
}

fn surface_scale(surface: &SurfaceGeometry) -> f64 {
    match surface {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) => nurbs
            .poles()
            .into_iter()
            .flat_map(|point| {
                let point = point.get();
                [point.x.abs(), point.y.abs(), point.z.abs()]
            })
            .fold(1.0, f64::max),
        _ => 1.0,
    }
}

fn carrier_with_domain(
    ctx: &DecodeContext<'_>,
    record: &TwoChartPcurveSamples,
    domain_surface: &SurfaceGeometry,
    residual_surface: &SurfaceGeometry,
    domain_index: usize,
    residual_index: usize,
    endpoints: [[f64; 3]; 2],
) -> Result<Option<CurveGeometry>, CodecError> {
    let Some(equation) = AnalyticEquation::from_surface(residual_surface) else {
        return Ok(None);
    };
    if record.samples.len() < 2 {
        return Ok(None);
    }
    let (u_bounds, v_bounds) =
        if let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) = domain_surface {
            let u_knots = nurbs.u_knots().as_slice();
            let v_knots = nurbs.v_knots().as_slice();
            let (Some(u0), Some(u1), Some(v0), Some(v1)) = (
                u_knots.first(),
                u_knots.last(),
                v_knots.first(),
                v_knots.last(),
            ) else {
                return Ok(None);
            };
            ([*u0, *u1], [*v0, *v1])
        } else {
            let mut u_min = f64::INFINITY;
            let mut u_max = f64::NEG_INFINITY;
            let mut v_min = f64::INFINITY;
            let mut v_max = f64::NEG_INFINITY;
            for sample in &record.samples {
                let [u, v] = sample[domain_index];
                if !u.is_finite() || !v.is_finite() {
                    return Ok(None);
                }
                u_min = u_min.min(u);
                u_max = u_max.max(u);
                v_min = v_min.min(v);
                v_max = v_max.max(v);
            }
            let margin = 0.25_f64
                .max(0.5 * (u_max - u_min))
                .max(0.5 * (v_max - v_min));
            (
                [u_min - margin, u_max + margin],
                [v_min - margin, v_max + margin],
            )
        };
    let bounds = FixedCoordinates { u_bounds, v_bounds };

    let mut samples = Vec::with_capacity(record.samples.len());
    for sample in &record.samples {
        let [u, v] = sample[domain_index];
        let [au, av] = sample[residual_index];
        if ![u, v, au, av].into_iter().all(f64::is_finite) {
            return Ok(None);
        }
        let Some(nurbs_point) = evaluate(ctx, domain_surface, u, v)? else {
            return Ok(None);
        };
        let Some(analytic_point) = evaluate(ctx, residual_surface, au, av)? else {
            return Ok(None);
        };
        if !agrees_within(nurbs_point, analytic_point, EPS_STORED_SAMPLE) {
            return Ok(None);
        }
        samples.push(Sample {
            u,
            v,
            point: analytic_point,
        });
    }
    let forward = agrees_within(samples[0].point, endpoints[0], EPS_STORED_SAMPLE)
        && agrees_within(
            samples[samples.len() - 1].point,
            endpoints[1],
            EPS_STORED_SAMPLE,
        );
    let reversed = agrees_within(samples[0].point, endpoints[1], EPS_STORED_SAMPLE)
        && agrees_within(
            samples[samples.len() - 1].point,
            endpoints[0],
            EPS_STORED_SAMPLE,
        );
    match (forward, reversed) {
        (true, false) => {}
        (false, true) => samples.reverse(),
        _ => return Ok(None),
    }
    let monotonic = |axis: ParameterAxis| {
        let increasing = samples
            .windows(2)
            .all(|pair| pair[1].parameter(axis) > pair[0].parameter(axis) + EPS_PARAMETER);
        let decreasing = samples
            .windows(2)
            .all(|pair| pair[1].parameter(axis) < pair[0].parameter(axis) - EPS_PARAMETER);
        if increasing || decreasing {
            Some(())
        } else {
            None
        }
    };
    let parameter_axis = if monotonic(ParameterAxis::V).is_some() {
        ParameterAxis::V
    } else if monotonic(ParameterAxis::U).is_some() {
        ParameterAxis::U
    } else {
        return Ok(None);
    };
    let mut interpolation_samples: Vec<(f64, f64)> = samples
        .iter()
        .map(|sample| {
            (
                sample.parameter(parameter_axis),
                sample.variable(parameter_axis),
            )
        })
        .collect();
    interpolation_samples.sort_by(|left, right| left.0.total_cmp(&right.0));
    let s_start = samples[0].parameter(parameter_axis);
    let s_end = samples[samples.len() - 1].parameter(parameter_axis);
    if !s_start.is_finite() || !s_end.is_finite() || (s_end - s_start).abs() <= EPS_PARAMETER {
        return Ok(None);
    }
    let scale = surface_scale(domain_surface).max(1.0);
    let tangent = samples.iter().all(|sample| {
        let h = 1.0e-4;
        let fixed = sample.parameter(parameter_axis);
        let variable = sample.variable(parameter_axis);
        let coordinate = |x: f64| match parameter_axis {
            ParameterAxis::U => (fixed, x),
            ParameterAxis::V => (x, fixed),
        };
        let residual = |x: f64| -> Option<f64> {
            let (u, v) = coordinate(x);
            let point = evaluate(ctx, domain_surface, u, v).ok()??;
            equation.residual(point)
        };
        let (Some(minus), Some(plus)) = (residual(variable - h), residual(variable + h)) else {
            return false;
        };
        ((plus - minus) / (2.0 * h)).abs() <= 1.0e-3 * scale
    });

    for intervals in VALIDATION_INTERVALS {
        let Ok(intervals_f64) = u32::try_from(intervals).map(f64::from) else {
            return Ok(None);
        };
        let count = intervals + 1;
        let mut points = Vec::with_capacity(count);
        let mut parameters = Vec::with_capacity(count);
        let mut previous_variable = None;
        let mut valid = true;
        for index in 0..count {
            let Some(index_f64) = u32::try_from(index).ok().map(f64::from) else {
                return Ok(None);
            };
            let t = index_f64 / intervals_f64;
            let s = s_start + (s_end - s_start) * t;
            let guess = previous_variable
                .or_else(|| interpolate_variable(&interpolation_samples, s))
                .unwrap_or(samples[0].variable(parameter_axis));
            let Some((variable, point)) = solve_variable(
                ctx,
                domain_surface,
                &equation,
                VariableSolve {
                    bounds,
                    parameter_axis,
                    fixed: s,
                    guess,
                    tangent,
                },
            )?
            else {
                valid = false;
                break;
            };
            previous_variable = Some(variable);
            points.push(point);
            parameters.push(t);
        }
        if !valid {
            return Ok(None);
        }
        let h = 1.0 / intervals_f64;
        let mut derivatives = [[0.0; 3]; 2];
        for axis in 0..3 {
            derivatives[0][axis] = (-25.0 * points[0][axis] + 48.0 * points[1][axis]
                - 36.0 * points[2][axis]
                + 16.0 * points[3][axis]
                - 3.0 * points[4][axis])
                / (12.0 * h);
            let last = points.len() - 1;
            derivatives[1][axis] = (25.0 * points[last][axis] - 48.0 * points[last - 1][axis]
                + 36.0 * points[last - 2][axis]
                - 16.0 * points[last - 3][axis]
                + 3.0 * points[last - 4][axis])
                / (12.0 * h);
        }
        let Some(curve) = crate::decode::sweep::nurbs::interpolation_nurbs_curve(
            ctx,
            &points,
            &parameters,
            derivatives,
        )?
        else {
            return Ok(None);
        };
        let solved = SolvedCurveGeometry::Nurbs(curve);
        let mut accepted = true;
        for sample in &samples {
            let t = (sample.parameter(parameter_axis) - s_start) / (s_end - s_start);
            let Some(point) =
                cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                    cadmpeg_ir::eval::decode::curve_point_solved(ctx, &solved, t),
                )?)?
            else {
                accepted = false;
                break;
            };
            let point = point.get();
            if !agrees_within(
                [point.x, point.y, point.z],
                sample.point,
                EPS_SPLINE_AGREEMENT,
            ) {
                accepted = false;
                break;
            }
        }
        if accepted {
            for index in 0..intervals {
                let Some(index_f64) = u32::try_from(index).ok().map(f64::from) else {
                    return Ok(None);
                };
                let t = (index_f64 + 0.5) / intervals_f64;
                let s = s_start + (s_end - s_start) * t;
                let guess = interpolate_variable(&interpolation_samples, s)
                    .unwrap_or(samples[0].variable(parameter_axis));
                let Some((_, exact)) = solve_variable(
                    ctx,
                    domain_surface,
                    &equation,
                    VariableSolve {
                        bounds,
                        parameter_axis,
                        fixed: s,
                        guess,
                        tangent,
                    },
                )?
                else {
                    accepted = false;
                    break;
                };
                let Some(point) =
                    cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                        cadmpeg_ir::eval::decode::curve_point_solved(ctx, &solved, t),
                    )?)?
                else {
                    accepted = false;
                    break;
                };
                let point = point.get();
                let point = [point.x, point.y, point.z];
                if !agrees_within(point, exact, EPS_SPLINE_AGREEMENT) {
                    accepted = false;
                    break;
                }
                if equation
                    .residual(point)
                    .is_none_or(|residual| residual.abs() > EPS_TANGENT_RESIDUAL * scale)
                {
                    accepted = false;
                    break;
                }
            }
        }
        if accepted {
            let SolvedCurveGeometry::Nurbs(curve) = solved else {
                return Ok(None);
            };
            return Ok(Some(CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                curve,
            ))));
        }
    }
    Ok(None)
}

pub(super) fn carrier(
    ctx: &DecodeContext<'_>,
    record: &TwoChartPcurveSamples,
    surfaces: [&SurfaceGeometry; 2],
    endpoints: [[f64; 3]; 2],
) -> Result<Option<CurveGeometry>, CodecError> {
    let is_nurbs = |surface: &SurfaceGeometry| {
        matches!(
            surface,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_))
        )
    };
    let is_analytic = |surface: &SurfaceGeometry| AnalyticEquation::from_surface(surface).is_some();
    let attempts: &[(usize, usize)] = if is_nurbs(surfaces[0]) && is_analytic(surfaces[1]) {
        &[(0, 1)]
    } else if is_analytic(surfaces[0]) && is_nurbs(surfaces[1]) {
        &[(1, 0)]
    } else if is_analytic(surfaces[0]) && is_analytic(surfaces[1]) {
        &[(0, 1), (1, 0)]
    } else {
        return Ok(None);
    };
    for &(domain, residual) in attempts {
        if let Some(curve) = carrier_with_domain(
            ctx,
            record,
            surfaces[domain],
            surfaces[residual],
            domain,
            residual,
            endpoints,
        )? {
            return Ok(Some(curve));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::geometry::analytic::{CylinderSurface, PlaneSurface};
    use cadmpeg_ir::math::{Point3, Vector3};

    #[test]
    fn sampled_carrier_solves_a_plane_cylinder_circle_intersection() {
        let plane = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .expect("plane"),
        ));
        let cylinder = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                1.0,
            )
            .expect("cylinder"),
        ));
        let parameters = |surface: &SurfaceGeometry, point: [f64; 3]| {
            let value = cadmpeg_ir::eval::analytic_surface_parameters(surface, Point3::from(point))
                .expect("analytic surface parameters")
                .get();
            [value.u, value.v]
        };
        let samples = (0..=16)
            .map(|index| {
                let angle = std::f64::consts::PI * f64::from(index) / 16.0;
                let point = [angle.cos(), angle.sin(), 0.0];
                [parameters(&plane, point), parameters(&cylinder, point)]
            })
            .collect();
        let record = TwoChartPcurveSamples {
            curve_id: 1,
            faces: [1, 2],
            samples,
            offset: 0,
        };
        let geometry = crate::decode::with_service_context(|ctx| {
            carrier(
                ctx,
                &record,
                [&plane, &cylinder],
                [[1.0, 0.0, 0.0], [-1.0, 0.0, 0.0]],
            )
        })
        .expect("carrier operation")
        .expect("analytic circle carrier");
        let CurveGeometry::Solved(solved) = geometry else {
            panic!("solved carrier");
        };
        crate::decode::with_service_context(|ctx| {
            for (parameter, expected) in [
                (0.0, [1.0, 0.0, 0.0]),
                (0.5, [0.0, 1.0, 0.0]),
                (1.0, [-1.0, 0.0, 0.0]),
            ] {
                let point = cadmpeg_ir::eval::decode::curve_point_solved(ctx, &solved, parameter)
                    .expect("curve point")
                    .get();
                for (actual, expected) in [point.x, point.y, point.z].into_iter().zip(expected) {
                    assert!((actual - expected).abs() < 1.0e-7);
                }
            }
            Ok::<_, CodecError>(())
        })
        .expect("curve evaluation");
    }
}
