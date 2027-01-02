// SPDX-License-Identifier: Apache-2.0
//! Sampled intersection curves and their surface chart paths.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::{decode::DecodeContext, CodecError};
use cadmpeg_ir::geometry::{
    pcurve::{PcurveGeometry, PcurveNurbs},
    CurveGeometry, SolvedCurveGeometry, SurfaceGeometry,
};
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::scalar::PositiveReal;

use crate::curve::TwoChartPcurveSamples;
use crate::decode::analytic::stored_samples::chart_point;
use crate::decode::sweep::nurbs::interpolation_nurbs_curve;
use crate::vecmath::points_agree_within;

const EPS_INTERPOLATED_SAMPLE: f64 = 2.0e-5;
const EPS_VALIDATION: f64 = 1.0e-4;
const VALIDATION_STEPS: usize = 8;

pub(super) struct SampledIntersection {
    pub(super) geometry: CurveGeometry,
    pub(super) pcurves: [Option<PcurveGeometry>; 2],
    /// The largest measured distance from the curve to the path on a surface.
    pub(super) gap: f64,
    /// The largest measured distance from each edge endpoint to the curve and
    /// the paths.
    pub(super) end_gaps: [f64; 2],
}

fn distance(first: [f64; 3], second: [f64; 3]) -> f64 {
    Point3::from(first).distance(Point3::from(second))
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
    let (Some(i0), Some(i1), Some(i2)) = (
        count.checked_sub(3),
        count.checked_sub(2),
        count.checked_sub(1),
    ) else {
        return None;
    };
    let last = derivative([i0, i1, i2], 1);
    let finite = |value: [f64; 3]| value.into_iter().all(f64::is_finite);
    (finite(first) && finite(last)).then_some([first, last])
}

fn chord_parameters(points: &[[f64; 3]]) -> Option<Vec<f64>> {
    let mut parameters = Vec::new();
    parameters.try_reserve_exact(points.len()).ok()?;
    let mut total = 0.0;
    parameters.push(0.0);
    for pair in points.windows(2) {
        let delta = [0, 1, 2].map(|axis| pair[1][axis] - pair[0][axis]);
        let length = delta[0].hypot(delta[1]).hypot(delta[2]);
        if !length.is_finite() || length <= 0.0 {
            return None;
        }
        total += length;
        parameters.push(total);
    }
    if !total.is_finite() || total <= 0.0 {
        return None;
    }
    for parameter in &mut parameters {
        *parameter /= total;
    }
    Some(parameters)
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
    record: &TwoChartPcurveSamples,
    face_index: usize,
) -> Result<Option<PcurveGeometry>, CodecError> {
    if record.samples.len() < 3 {
        return Ok(None);
    }
    let samples: Vec<_> = record
        .samples
        .iter()
        .map(|sample| sample[face_index])
        .collect();
    let chart_points: Vec<[f64; 3]> = samples
        .iter()
        .map(|point| [point[0], point[1], 0.0])
        .collect();
    let Some(parameters) = chord_parameters(&chart_points) else {
        return Ok(None);
    };
    let Some(derivatives) = endpoint_derivatives(&chart_points, &parameters) else {
        return Ok(None);
    };
    Ok(pcurve_nurbs(ctx, &chart_points, &parameters, derivatives)?
        .map(|nurbs| PcurveGeometry::Nurbs { nurbs }))
}

/// The distance from the ends of the stored path of `record` on `surface` to
/// the `corners` of its edge, for the direction that fits better.
///
/// The value is absent when an end of the path has no point on the surface.
pub(super) fn chart_path_end_gap(
    ctx: &DecodeContext<'_>,
    record: &TwoChartPcurveSamples,
    face_index: usize,
    surface: &SurfaceGeometry,
    corners: [[f64; 3]; 2],
) -> Result<Option<f64>, CodecError> {
    let (Some(first), Some(last)) = (record.samples.first(), record.samples.last()) else {
        return Ok(None);
    };
    let (Some(first), Some(last)) = (
        chart_point(ctx, surface, first[face_index])?,
        chart_point(ctx, surface, last[face_index])?,
    ) else {
        return Ok(None);
    };
    let [start, end] = corners;
    let forward = distance(first, start).max(distance(last, end));
    let reverse = distance(first, end).max(distance(last, start));
    Ok(Some(forward.min(reverse)))
}

/// The curve through the stored samples of `record`, on each surface that has
/// geometry.
///
/// The two paths and the endpoints agree within the precision of the stored
/// samples or, where it is given, within the `accuracy` that the model states.
/// Between two distinct endpoints that are nearer than that accuracy, the
/// samples run in the order that `stored_reversed` gives.
pub(super) fn carrier(
    ctx: &DecodeContext<'_>,
    record: &TwoChartPcurveSamples,
    surfaces: [Option<&SurfaceGeometry>; 2],
    endpoints: [[f64; 3]; 2],
    accuracy: Option<PositiveReal>,
    stored_reversed: Option<bool>,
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
    let within_accuracy = |first: [f64; 3], second: [f64; 3]| {
        accuracy.is_some_and(|accuracy| distance(first, second) <= accuracy.get())
    };
    let agrees = |first: [f64; 3], second: [f64; 3]| {
        agrees_within_scaled(first, second, EPS_INTERPOLATED_SAMPLE, chart_scale)
            || within_accuracy(first, second)
    };
    let mut points = Vec::new();
    if points.try_reserve_exact(record.samples.len()).is_err() {
        return Ok(None);
    }
    for sample in &record.samples {
        let mut images = [None; 2];
        for (side, surface) in surfaces.into_iter().enumerate() {
            let Some(surface) = surface else {
                continue;
            };
            let Some(image) = chart_point(ctx, surface, sample[side])? else {
                return Ok(None);
            };
            images[side] = Some(image);
        }
        points.push(match images {
            [Some(first), Some(second)] if agrees(first, second) => first,
            [Some(image), None] | [None, Some(image)] => image,
            _ => return Ok(None),
        });
    }
    let meets = |ends: [[f64; 3]; 2]| {
        points
            .first()
            .zip(points.last())
            .is_some_and(|(first, last)| agrees(*first, ends[0]) && agrees(*last, ends[1]))
    };
    let (forward, reverse) = (meets(endpoints), meets([endpoints[1], endpoints[0]]));
    let reversed = match (forward, reverse) {
        (true, false) => false,
        (false, true) => true,
        (true, true) if accuracy.is_some() && endpoints[0] != endpoints[1] => {
            let Some(reversed) = stored_reversed else {
                return Ok(None);
            };
            reversed
        }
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
    let Some(parameters) = chord_parameters(&points) else {
        return Ok(None);
    };
    let Some(derivatives) = endpoint_derivatives(&points, &parameters) else {
        return Ok(None);
    };
    let Some(curve) = interpolation_nurbs_curve(ctx, &points, &parameters, derivatives)? else {
        return Ok(None);
    };
    let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve));
    let mut pcurves = [None, None];
    let mut gap = 0.0_f64;
    let mut end_gaps = [0.0_f64; 2];
    for (face_index, surface) in surfaces.into_iter().enumerate() {
        let Some(surface) = surface else {
            continue;
        };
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
                    cadmpeg_ir::eval::decode::curve_point(ctx, &chart_solved, parameter),
                )?)?
            else {
                return Ok(None);
            };
            let Some(mapped) = cadmpeg_ir::eval::finite_or_refusal(
                cadmpeg_ir::eval::decode::outer_refusal(cadmpeg_ir::eval::decode::surface_point(
                    ctx,
                    surface,
                    chart_point.x,
                    chart_point.y,
                ))?,
            )?
            else {
                return Ok(None);
            };
            let model_point = [model_point.x, model_point.y, model_point.z];
            let mapped = [mapped.x, mapped.y, mapped.z];
            if !points_agree_within(model_point, mapped, EPS_VALIDATION)
                && !within_accuracy(model_point, mapped)
            {
                return Ok(None);
            }
            gap = gap.max(distance(model_point, mapped));
            for (end, station) in [0, total_steps].into_iter().enumerate() {
                if interval == station {
                    end_gaps[end] = end_gaps[end]
                        .max(distance(model_point, endpoints[end]))
                        .max(distance(mapped, endpoints[end]));
                }
            }
        }
        let Some(nurbs) = pcurve_nurbs(ctx, &chart_points, &parameters, chart_derivatives)? else {
            return Ok(None);
        };
        pcurves[face_index] = Some(PcurveGeometry::Nurbs { nurbs });
    }
    Ok(Some(SampledIntersection {
        geometry,
        pcurves,
        gap,
        end_gaps,
    }))
}

#[cfg(test)]
mod tests {
    use super::{carrier, chart_path_end_gap};
    use crate::curve::TwoChartPcurveSamples;
    use cadmpeg_ir::geometry::{
        analytic::{CylinderSurface, PlaneSurface},
        pcurve::PcurveGeometry,
        CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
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
            carrier(
                ctx,
                &record,
                [Some(&cylinder), Some(&plane)],
                endpoints,
                None,
                None,
            )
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
            carrier(
                ctx,
                &mismatched,
                [Some(&cylinder), Some(&plane)],
                endpoints,
                None,
                None,
            )
        })
        .expect("carrier evaluation")
        .is_none());
    }

    #[test]
    fn paths_that_part_within_the_stated_accuracy_measure_their_gap() {
        const PART: f64 = 0.01;
        const EPS_GAP: f64 = 1.0e-9;
        let (cylinder, plane) = cylinder_and_plane();
        let mut record = quarter_circle_samples();
        for sample in &mut record.samples {
            sample[0][1] += PART;
        }
        let endpoints = [[1.0, 0.0, 0.5], [0.0, 1.0, 0.5]];
        let at = |accuracy: f64| {
            crate::decode::with_service_context(|ctx| {
                carrier(
                    ctx,
                    &record,
                    [Some(&cylinder), Some(&plane)],
                    endpoints,
                    cadmpeg_ir::scalar::PositiveReal::new(accuracy),
                    None,
                )
            })
            .expect("carrier evaluation")
        };
        let curve = at(0.02).expect("curve within the stated accuracy");
        assert!((curve.gap - PART).abs() <= EPS_GAP);
        assert!(curve
            .end_gaps
            .iter()
            .all(|gap| (gap - PART).abs() <= EPS_GAP));
        assert!(at(0.005).is_none());
    }

    #[test]
    fn a_curve_shorter_than_the_stated_accuracy_takes_its_stored_direction() {
        let (cylinder, plane) = cylinder_and_plane();
        let record = quarter_circle_samples();
        let (start, end) = ([1.0, 0.0, 0.5], [0.0, 1.0, 0.5]);
        let runs_forward = |endpoints, accuracy: f64, stored_reversed| {
            let curve = crate::decode::with_service_context(|ctx| {
                carrier(
                    ctx,
                    &record,
                    [Some(&cylinder), Some(&plane)],
                    endpoints,
                    cadmpeg_ir::scalar::PositiveReal::new(accuracy),
                    stored_reversed,
                )
            })
            .expect("carrier evaluation")?;
            let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) = curve.geometry else {
                panic!("sampled curve is a NURBS curve");
            };
            nurbs
                .control_points()
                .into_iter()
                .next()
                .map(|pole| pole.get().x > 0.5)
        };
        assert_eq!(runs_forward([start, end], 2.0, Some(false)), Some(true));
        assert_eq!(runs_forward([start, end], 2.0, Some(true)), Some(false));
        assert_eq!(runs_forward([start, end], 0.1, Some(true)), Some(true));
        assert_eq!(runs_forward([start, end], 2.0, None), None);
        assert_eq!(runs_forward([start, start], 2.0, Some(false)), None);
    }

    #[test]
    fn a_path_end_gap_is_measured_in_the_better_direction() {
        const SHORT: f64 = 0.02;
        const EPS_GAP: f64 = 1.0e-9;
        let (cylinder, plane) = cylinder_and_plane();
        let mut record = quarter_circle_samples();
        let gap = |record: &TwoChartPcurveSamples, side, surface, corners| {
            crate::decode::with_service_context(|ctx| {
                chart_path_end_gap(ctx, record, side, surface, corners)
            })
            .expect("path end evaluation")
            .expect("path end gap")
        };
        let (start, end) = ([1.0, 0.0, 0.5], [0.0, 1.0, 0.5]);
        for corners in [[start, end], [end, start]] {
            assert!(gap(&record, 0, &cylinder, corners) <= EPS_GAP);
            assert!(gap(&record, 1, &plane, corners) <= EPS_GAP);
        }
        record.samples.last_mut().expect("last sample")[0][1] += SHORT;
        for corners in [[start, end], [end, start]] {
            assert!((gap(&record, 0, &cylinder, corners) - SHORT).abs() <= EPS_GAP);
            assert!(gap(&record, 1, &plane, corners) <= EPS_GAP);
        }
        record.samples.clear();
        assert!(crate::decode::with_service_context(|ctx| {
            chart_path_end_gap(ctx, &record, 0, &cylinder, [start, end])
        })
        .expect("path end evaluation")
        .is_none());
    }

    #[test]
    fn one_placed_surface_carries_the_sampled_curve() {
        let (cylinder, _) = cylinder_and_plane();
        let record = quarter_circle_samples();
        let from = |endpoints| {
            crate::decode::with_service_context(|ctx| {
                carrier(ctx, &record, [Some(&cylinder), None], endpoints, None, None)
            })
            .expect("carrier evaluation")
        };
        let curve = from([[1.0, 0.0, 0.5], [0.0, 1.0, 0.5]]).expect("one-surface curve");
        assert!(matches!(curve.pcurves, [Some(_), None]));
        assert!(from([[1.0, 0.0, 0.5], [0.0, 1.0, 0.6]]).is_none());
        let none = crate::decode::with_service_context(|ctx| {
            carrier(
                ctx,
                &record,
                [None, None],
                [[1.0, 0.0, 0.5], [0.0, 1.0, 0.5]],
                None,
                None,
            )
        })
        .expect("carrier evaluation");
        assert!(none.is_none());
    }
}
