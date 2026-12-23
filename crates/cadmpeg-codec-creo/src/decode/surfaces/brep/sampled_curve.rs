// SPDX-License-Identifier: Apache-2.0
//! Sampled intersection curves and their surface chart paths.

use cadmpeg_core::{decode::DecodeContext, CodecError};
use cadmpeg_ir::geometry::{
    pcurve::{PcurveGeometry, PcurveNurbs},
    CurveGeometry, SolvedCurveGeometry, SurfaceGeometry,
};
use cadmpeg_ir::math::Point2;

use crate::curve::TwoChartPcurveSamples;
use crate::decode::sweep::nurbs::interpolation_nurbs_curve;

const EPS_STORED_SAMPLE: f64 = 2.0e-5;
const EPS_VALIDATION: f64 = 1.0e-4;
const VALIDATION_STEPS: usize = 8;

pub(super) struct SampledIntersection {
    pub(super) geometry: CurveGeometry,
    pub(super) pcurves: [Option<PcurveGeometry>; 2],
}

fn agrees_within_scaled(
    first: [f64; 3],
    second: [f64; 3],
    tolerance: f64,
    chart_scale: f64,
) -> bool {
    let scale = first
        .iter()
        .chain(second.iter())
        .map(|value| value.abs())
        .fold(1.0_f64.max(chart_scale), f64::max);
    first
        .iter()
        .zip(second)
        .all(|(first, second)| (first - second).abs() <= tolerance * scale)
}

fn agrees_within(first: [f64; 3], second: [f64; 3], tolerance: f64) -> bool {
    agrees_within_scaled(first, second, tolerance, 1.0)
}

fn endpoint_derivatives(points: &[[f64; 3]], parameters: &[f64]) -> Option<[[f64; 3]; 2]> {
    let count = points.len();
    if count < 2 || parameters.len() != count {
        return None;
    }
    let derivative = |indices: [usize; 3], at: usize| -> [f64; 3] {
        let t = indices.map(|index| parameters[index]);
        let p = indices.map(|index| points[index]);
        let (t0, t1, t2) = (t[0], t[1], t[2]);
        let d0 = 1.0 / (t0 - t1) + 1.0 / (t0 - t2);
        let d1 = (t0 - t2) / ((t1 - t0) * (t1 - t2));
        let d2 = (t0 - t1) / ((t2 - t0) * (t2 - t1));
        let coefficients = if at == 0 {
            [d0, d1, d2]
        } else {
            let e0 = 1.0 / (t2 - t0) + 1.0 / (t2 - t1);
            let e1 = (t2 - t1) / ((t0 - t1) * (t0 - t2));
            let e2 = (t2 - t0) / ((t1 - t0) * (t1 - t2));
            [e1, e2, e0]
        };
        std::array::from_fn(|axis| {
            p[0][axis] * coefficients[0]
                + p[1][axis] * coefficients[1]
                + p[2][axis] * coefficients[2]
        })
    };
    if count == 2 {
        let delta = parameters[1] - parameters[0];
        if !delta.is_finite() || delta <= 0.0 {
            return None;
        }
        let derivative = std::array::from_fn(|axis| (points[1][axis] - points[0][axis]) / delta);
        return Some([derivative, derivative]);
    }
    let first = derivative([0, 1, 2], 0);
    let last = derivative([count - 3, count - 2, count - 1], 1);
    let finite = |value: [f64; 3]| value.into_iter().all(f64::is_finite);
    (finite(first) && finite(last)).then_some([first, last])
}

fn chart_parameter_derivatives(
    samples: &[[[f64; 2]; 2]],
    face_index: usize,
    parameters: &[f64],
) -> Option<[[f64; 3]; 2]> {
    let points: Vec<[f64; 3]> = samples
        .iter()
        .map(|sample| [sample[face_index][0], sample[face_index][1], 0.0])
        .collect();
    endpoint_derivatives(&points, parameters)
}

fn pcurve_nurbs(
    ctx: &DecodeContext<'_>,
    points: &[[f64; 3]],
    parameters: &[f64],
    derivatives: [[f64; 3]; 2],
) -> Result<Option<PcurveNurbs>, CodecError> {
    let Some(curve) = interpolation_nurbs_curve(ctx, points, parameters, derivatives)? else {
        return Ok(None);
    };
    let poles = curve
        .control_points()
        .into_iter()
        .map(|point| {
            let point = point.get();
            Point2::new(point.x, point.y)
        })
        .collect::<Vec<_>>();
    Ok(PcurveNurbs::from_lanes(
        curve.degree(),
        curve.knots().clone(),
        poles,
        None,
        curve.periodic(),
    )
    .ok())
}

pub(super) fn chart_pcurve(
    ctx: &DecodeContext<'_>,
    scan: &crate::container::ContainerScan<'_>,
    record: &TwoChartPcurveSamples,
    face_index: usize,
    face_id: u32,
) -> Result<Option<PcurveGeometry>, CodecError> {
    if record.samples.len() < 3 {
        return Ok(None);
    }
    let sign = scan
        .surfaces
        .legacy_pcurve_v_signs
        .canonicalize(face_id, [[0.0, 1.0], [0.0, 1.0]])[0][1];
    let samples: Vec<_> = record
        .samples
        .iter()
        .map(|sample| [sample[face_index][0], sample[face_index][1] * sign])
        .collect();
    let chart_points: Vec<[f64; 3]> = samples
        .iter()
        .map(|point| [point[0], point[1], 0.0])
        .collect();
    let mut parameters = Vec::with_capacity(chart_points.len());
    let mut total = 0.0;
    parameters.push(0.0);
    for pair in chart_points.windows(2) {
        let delta = [0, 1, 2].map(|axis| pair[1][axis] - pair[0][axis]);
        let length = delta[0].hypot(delta[1]).hypot(delta[2]);
        if !length.is_finite() || length <= 0.0 {
            return Ok(None);
        }
        total += length;
        parameters.push(total);
    }
    if !total.is_finite() || total <= 0.0 {
        return Ok(None);
    }
    for parameter in &mut parameters {
        *parameter /= total;
    }
    let Some(derivatives) = endpoint_derivatives(&chart_points, &parameters) else {
        return Ok(None);
    };
    Ok(pcurve_nurbs(ctx, &chart_points, &parameters, derivatives)?
        .map(|nurbs| PcurveGeometry::Nurbs { nurbs }))
}

pub(super) fn carrier(
    ctx: &DecodeContext<'_>,
    record: &TwoChartPcurveSamples,
    surfaces: [&SurfaceGeometry; 2],
    endpoints: [[f64; 3]; 2],
) -> Result<Option<SampledIntersection>, CodecError> {
    if record.samples.len() < 2 {
        return Ok(None);
    }
    let chart_scale = record
        .samples
        .iter()
        .flatten()
        .flatten()
        .map(|value| value.abs())
        .fold(1.0, f64::max);
    let mut points = Vec::with_capacity(record.samples.len());
    for sample in &record.samples {
        let mut pair = [[0.0; 3]; 2];
        for index in 0..2 {
            let Some(point) = cadmpeg_ir::eval::finite_or_refusal(
                cadmpeg_ir::eval::decode::outer_refusal(cadmpeg_ir::eval::decode::surface_point(
                    ctx,
                    surfaces[index],
                    sample[index][0],
                    sample[index][1],
                ))?,
            )?
            else {
                return Ok(None);
            };
            pair[index] = [point.x, point.y, point.z];
        }
        if !agrees_within_scaled(pair[0], pair[1], EPS_STORED_SAMPLE, chart_scale) {
            return Ok(None);
        }
        points.push(pair[0]);
    }
    let forward = agrees_within_scaled(points[0], endpoints[0], EPS_STORED_SAMPLE, chart_scale)
        && agrees_within_scaled(
            points[points.len() - 1],
            endpoints[1],
            EPS_STORED_SAMPLE,
            chart_scale,
        );
    let reverse = agrees_within_scaled(points[0], endpoints[1], EPS_STORED_SAMPLE, chart_scale)
        && agrees_within_scaled(
            points[points.len() - 1],
            endpoints[0],
            EPS_STORED_SAMPLE,
            chart_scale,
        );
    let reversed = match (forward, reverse) {
        (true, false) => false,
        (false, true) => true,
        _ => return Ok(None),
    };
    let samples: Vec<_> = if reversed {
        record.samples.iter().rev().copied().collect()
    } else {
        record.samples.clone()
    };
    if reversed {
        points.reverse();
    }
    let mut parameters = Vec::with_capacity(points.len());
    let mut total = 0.0;
    parameters.push(0.0);
    for pair in points.windows(2) {
        let delta = [0, 1, 2].map(|axis| pair[1][axis] - pair[0][axis]);
        let length = delta[0].hypot(delta[1]).hypot(delta[2]);
        if !length.is_finite() || length <= 0.0 {
            return Ok(None);
        }
        total += length;
        parameters.push(total);
    }
    if !total.is_finite() || total <= 0.0 {
        return Ok(None);
    }
    for parameter in &mut parameters {
        *parameter /= total;
    }
    let Some(derivatives) = endpoint_derivatives(&points, &parameters) else {
        return Ok(None);
    };
    let Some(curve) = interpolation_nurbs_curve(ctx, &points, &parameters, derivatives)? else {
        return Ok(None);
    };
    let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve));
    let mut pcurves = [None, None];
    for face_index in 0..2 {
        let Some(chart_points) = samples
            .iter()
            .map(|sample| Some([sample[face_index][0], sample[face_index][1], 0.0]))
            .collect::<Option<Vec<_>>>()
        else {
            return Ok(None);
        };
        let Some(chart_derivatives) =
            chart_parameter_derivatives(&samples, face_index, &parameters)
        else {
            return Ok(None);
        };
        let Some(chart_curve) =
            interpolation_nurbs_curve(ctx, &chart_points, &parameters, chart_derivatives)?
        else {
            return Ok(None);
        };
        let chart_solved = SolvedCurveGeometry::Nurbs(chart_curve);
        let Some(last_interval) = points.len().checked_sub(1) else {
            return Ok(None);
        };
        let Some(total_steps) = last_interval
            .checked_mul(VALIDATION_STEPS)
            .and_then(|steps| u32::try_from(steps).ok())
        else {
            return Ok(None);
        };
        let total_steps_f64 = f64::from(total_steps);
        for interval in 0..=total_steps {
            let parameter = f64::from(interval) / total_steps_f64;
            let Some(model_point) =
                cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                    cadmpeg_ir::eval::decode::curve_point(ctx, &geometry, parameter),
                )?)?
            else {
                return Ok(None);
            };
            let Some(chart_point) =
                cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                    cadmpeg_ir::eval::decode::curve_point_solved(ctx, &chart_solved, parameter),
                )?)?
            else {
                return Ok(None);
            };
            let Some(mapped) = cadmpeg_ir::eval::finite_or_refusal(
                cadmpeg_ir::eval::decode::outer_refusal(cadmpeg_ir::eval::decode::surface_point(
                    ctx,
                    surfaces[face_index],
                    chart_point.x,
                    chart_point.y,
                ))?,
            )?
            else {
                return Ok(None);
            };
            if !agrees_within(
                [model_point.x, model_point.y, model_point.z],
                [mapped.x, mapped.y, mapped.z],
                EPS_VALIDATION,
            ) {
                return Ok(None);
            }
        }
        let Some(nurbs) = pcurve_nurbs(ctx, &chart_points, &parameters, chart_derivatives)? else {
            return Ok(None);
        };
        pcurves[face_index] = Some(PcurveGeometry::Nurbs { nurbs });
    }
    Ok(Some(SampledIntersection { geometry, pcurves }))
}

#[cfg(test)]
mod tests {
    use super::carrier;
    use crate::curve::TwoChartPcurveSamples;
    use cadmpeg_ir::geometry::{
        analytic::{CylinderSurface, PlaneSurface},
        pcurve::PcurveGeometry,
        SolvedSurfaceGeometry, SurfaceGeometry,
    };
    use cadmpeg_ir::math::{Point3, Vector3};

    fn cylinder_and_plane() -> (SurfaceGeometry, SurfaceGeometry) {
        (
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                CylinderSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    1.0,
                )
                .expect("valid cylinder"),
            )),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 0.5),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .expect("valid plane"),
            )),
        )
    }

    fn quarter_circle_samples() -> TwoChartPcurveSamples {
        let samples = (0..=32)
            .map(|index| {
                let angle = std::f64::consts::FRAC_PI_2 * f64::from(index) / 32.0;
                [[angle, 0.5], [angle.cos(), angle.sin()]]
            })
            .collect();
        TwoChartPcurveSamples {
            curve_id: 7,
            faces: [10, 11],
            samples,
            offset: 0,
        }
    }

    #[test]
    fn sampled_intersection_builds_curve_and_both_chart_pcurves() {
        let (cylinder, plane) = cylinder_and_plane();
        let record = quarter_circle_samples();
        let endpoints = [[1.0, 0.0, 0.5], [0.0, 1.0, 0.5]];
        let result = crate::decode::with_service_context(|ctx| {
            carrier(ctx, &record, [&cylinder, &plane], endpoints)
        })
        .expect("carrier evaluation")
        .expect("sampled intersection");
        assert!(result
            .pcurves
            .iter()
            .all(|pcurve| matches!(pcurve, Some(PcurveGeometry::Nurbs { .. }))));

        let mut mismatched = record;
        mismatched.samples[4][1][1] += 0.01;
        assert!(crate::decode::with_service_context(|ctx| {
            carrier(ctx, &mismatched, [&cylinder, &plane], endpoints)
        })
        .expect("carrier evaluation")
        .is_none());
    }

    #[test]
    fn sampled_chart_pcurve_demands_a_complete_sample_path() {
        let mut record = quarter_circle_samples();
        record.samples.truncate(2);
        let scan = crate::test_support::empty_container_scan();
        let result = crate::decode::with_service_context(|ctx| {
            super::chart_pcurve(ctx, &scan, &record, 0, 10)
        })
        .expect("chart pcurve evaluation");
        assert!(result.is_none());
    }
}
