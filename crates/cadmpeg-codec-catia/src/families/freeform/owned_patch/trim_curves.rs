// SPDX-License-Identifier: Apache-2.0
//! Native conic trim parameters and their STEP spline representation.

use cadmpeg_core::decode::View;
use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::PositiveReal;
use cadmpeg_ir::topology::IncreasingParameterInterval;

use crate::analytic::{sphere_circle_chart_u, sphere_circle_uses_affine_station};
use crate::families::b2::records::B2Circle;
use crate::layout::sphere_pcurve_coordinate_selector as sphere_selector;
use crate::wire::bytes::compact_int;

use super::super::rolling_ball_patch::fit_edge_with_error;
use super::near;

const CHART_FIT_ERROR: f64 = 1.0e-7;

fn fit_curve(
    range: [f64; 2],
    evaluate: impl Fn(f64) -> [f64; 2],
) -> Option<(PcurveGeometry, [f64; 2])> {
    let curve = fit_edge_with_error(
        range,
        |t| {
            let [u, v] = evaluate(t);
            (u.is_finite() && v.is_finite()).then_some([u, v, 0.0])
        },
        CHART_FIT_ERROR,
    )?;
    let points = curve
        .control_points()
        .into_iter()
        .map(|point| {
            let p = point.get();
            Point2::new(p.x, p.y)
        })
        .collect();
    let nurbs =
        PcurveNurbs::from_lanes(curve.degree(), curve.knots().clone(), points, None, false).ok()?;
    Some((PcurveGeometry::Nurbs { nurbs }, range))
}

pub(super) fn circle(circle: &B2Circle) -> Option<(PcurveGeometry, [f64; 2])> {
    let [u, v] = circle.center_pair.get();
    fit_circle([u, v], circle.radius.get(), circle.range.endpoints())
}

pub(super) fn plain_circle(bytes: &[u8]) -> Option<(PcurveGeometry, [f64; 2])> {
    let mut at = 0;
    compact_int(bytes, &mut at)?;
    let mut view = View::over_retained(bytes.get(at..)?);
    let center = [view.f64_le()?, view.f64_le()?];
    circle_trailer(view, center)
}

pub(super) fn owned_circle(bytes: &[u8]) -> Option<(PcurveGeometry, [f64; 2])> {
    let mut at = 0;
    compact_int(bytes, &mut at)?;
    let mut view = View::over_retained(bytes.get(at..)?);
    let center = [view.f64_le()?, view.f64_le()?];
    let marked = match view.u8()? {
        0x05 if view.u8()? == 0x05 => true,
        0x0d => true,
        _ => false,
    };
    marked.then(|| circle_trailer(view, center)).flatten()
}

/// The radius, angular range and closing fields that end a circle trim.
fn circle_trailer(mut view: View<'_>, center: [f64; 2]) -> Option<(PcurveGeometry, [f64; 2])> {
    let radius = PositiveReal::new(view.f64_le()?)?.get();
    let range = IncreasingParameterInterval::new([view.f64_le()?, view.f64_le()?])?;
    if view.u8()? != 1 || !view.f64_le()?.is_finite() || !view.is_empty() {
        return None;
    }
    fit_circle(center, radius, range.endpoints())
}

fn fit_circle([u, v]: [f64; 2], r: f64, range: [f64; 2]) -> Option<(PcurveGeometry, [f64; 2])> {
    fit_curve(range, |t| {
        let (sin, cos) = (t / r).sin_cos();
        [r.mul_add(cos, u), r.mul_add(sin, v)]
    })
}

#[derive(Clone, Copy)]
pub(super) struct SphereCircle {
    /// Increasing chart-U interval of the curve.
    pub(super) range: [f64; 2],
    /// Increasing intrinsic station interval of the curve.
    station_range: [f64; 2],
    pub(super) equator_reflected: bool,
    radius: f64,
    slope: f64,
    phase: f64,
    shift: f64,
    direction: f64,
}

impl SphereCircle {
    pub(super) fn chart_station(self, station: f64) -> f64 {
        sphere_circle_chart_u(self.equator_reflected, self.shift, self.direction, station)
    }

    pub(super) fn native_range(self) -> [f64; 2] {
        self.station_range
    }

    pub(super) fn fit(self, range: [f64; 2]) -> Option<PcurveGeometry> {
        fit_curve(range, |t| {
            [
                t,
                self.radius * (self.slope * (t / self.radius - self.phase).cos()).atan(),
            ]
        })
        .map(|(curve, _)| curve)
    }
}

pub(super) fn sphere_circle(bytes: &[u8], radius: f64) -> Option<SphereCircle> {
    let mut at = 0;
    compact_int(bytes, &mut at)?;
    let mut view = View::over_retained(bytes.get(at..)?);
    let u = IncreasingParameterInterval::new([view.f64_le()?, view.f64_le()?])?;
    let v = IncreasingParameterInterval::new([view.f64_le()?, view.f64_le()?])?;
    let mut prefix = view;
    let reflected = prefix.take(sphere_selector::TAG_VALUE.len())? == sphere_selector::TAG_VALUE;
    let mut circle = if reflected {
        sphere_coordinate(&mut view, [1.0, 0.0, 0.0])?;
        let mut first = view;
        let circle = sphere_equation(&mut view, u.endpoints(), radius, v.upper() - v.lower())?;
        let length = view.position() - first.position();
        sphere_coordinate(&mut view, [0.0, -1.0, 0.0])?;
        let mut second = view;
        sphere_equation(&mut view, u.endpoints(), radius, v.upper() - v.lower())?;
        if view.position() - second.position() != length
            || first.take(length)? != second.take(length)?
        {
            return None;
        }
        circle
    } else {
        sphere_equation(&mut view, u.endpoints(), radius, v.upper() - v.lower())?
    };
    if !view.is_empty() {
        return None;
    }
    if reflected {
        circle.slope = -circle.slope;
        circle.equator_reflected = true;
        let mut range = circle.range.map(|u| (u - circle.shift) / circle.direction);
        if circle.direction < 0.0 {
            range.reverse();
        }
        circle.station_range = IncreasingParameterInterval::new(range)?.endpoints();
    } else if sphere_circle_uses_affine_station(false, circle.direction) {
        let mut range = circle.station_range.map(|t| circle.chart_station(t));
        range.reverse();
        circle.range = IncreasingParameterInterval::new(range)?.endpoints();
    }
    Some(circle)
}

fn sphere_coordinate(view: &mut View<'_>, coefficients: [f64; 3]) -> Option<()> {
    if view.take(sphere_selector::TAG_VALUE.len())? != sphere_selector::TAG_VALUE {
        return None;
    }
    for coefficient in coefficients {
        if view.f64_le()? != coefficient {
            return None;
        }
    }
    Some(())
}

fn sphere_equation(
    view: &mut View<'_>,
    range: [f64; 2],
    radius: f64,
    latitude_span: f64,
) -> Option<SphereCircle> {
    if view.take(3)? != [0x41, 0x05, 0x81] {
        return None;
    }
    let shift = view.f64_le()?;
    let direction = view.f64_le()?;
    if direction.abs() != 1.0 || view.f64_le()? != 0.0 || view.take(2)? != [0x41, 0x1d] {
        return None;
    }
    let scale = PositiveReal::new(view.f64_le()?)?.get();
    let slope = view.f64_le()?;
    let reciprocal = view.f64_le()?;
    let phase = view.f64_le()? + shift / scale;
    if !near(scale, radius)
        || !near(reciprocal, -direction / scale)
        || !near(latitude_span, std::f64::consts::TAU * scale)
        || view.f64_le()? != 0.0
        || !phase.is_finite()
        || !slope.is_finite()
    {
        return None;
    }
    Some(SphereCircle {
        range,
        station_range: range,
        equator_reflected: false,
        radius: scale,
        slope,
        phase,
        shift,
        direction,
    })
}

#[cfg(test)]
mod tests {
    use super::{owned_circle, plain_circle, sphere_circle, CHART_FIT_ERROR};
    use cadmpeg_ir::eval::admission::EvaluationAdmission;
    use cadmpeg_ir::eval::decode::pcurve_uv;

    #[test]
    fn plain_circle_accepts_wide_surface_reference() {
        let mut bytes = vec![0x0c, 0x01, 0x02, 0x00];
        for value in [1.0_f64, -2.0, 3.0, 0.0, 1.5] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.push(1);
        bytes.extend(0.0_f64.to_le_bytes());
        assert_eq!(bytes.len(), 53);
        let (_, range) = super::plain_circle(&bytes).expect("wide plain circle");
        assert_eq!(range, [0.0, 1.5]);
    }

    #[test]
    fn owned_circle_keeps_its_chart_across_compact_operand_widths() {
        let operands: &[&[u8]] = &[
            &[5],
            &[4, 64],
            &[8, 0, 1],
            &[12, 0, 0, 1],
            &[16, 0, 0, 0, 1],
        ];
        let markers: &[&[u8]] = &[&[], &[0x0d], &[0x05, 0x05]];
        for operand in operands {
            for marker in markers {
                let mut bytes = operand.to_vec();
                for value in [3.0_f64, -2.0] {
                    bytes.extend(value.to_le_bytes());
                }
                bytes.extend_from_slice(marker);
                for value in [2.0_f64, 0.5, 2.5] {
                    bytes.extend(value.to_le_bytes());
                }
                bytes.push(1);
                bytes.extend(0.0_f64.to_le_bytes());
                let decode = if marker.is_empty() {
                    plain_circle
                } else {
                    owned_circle
                };
                let (curve, range) = decode(&bytes).expect("complete circle");
                assert_eq!(range, [0.5, 2.5]);
                for t in [0.5_f64, 1.5, 2.5] {
                    let point = pcurve_uv(EvaluationAdmission::Standard, &curve, t)
                        .expect("circle point")
                        .get();
                    let (sin, cos) = (t / 2.0).sin_cos();
                    assert!(
                        (point.u - (3.0 + 2.0 * cos)).hypot(point.v - (-2.0 + 2.0 * sin))
                            <= CHART_FIT_ERROR
                    );
                }
                bytes.push(0);
                assert!(decode(&bytes).is_none());
            }
        }
    }

    #[test]
    fn owned_circle_requires_a_complete_marked_layout() {
        let mut prefix = vec![5];
        for value in [3.0_f64, -2.0] {
            prefix.extend(value.to_le_bytes());
        }
        let mut tail = Vec::new();
        for value in [2.0_f64, 0.5, 2.5] {
            tail.extend(value.to_le_bytes());
        }
        tail.push(1);
        tail.extend(0.0_f64.to_le_bytes());
        let mut unmarked = prefix.clone();
        unmarked.extend_from_slice(&tail);
        assert!(owned_circle(&unmarked).is_none());
        assert!(plain_circle(&unmarked).is_some());
        for marker in [&[0x0d][..], &[0x05, 0x05][..]] {
            let mut corrupt = prefix.clone();
            let mut truncated_tail = tail.clone();
            truncated_tail[..marker.len()].copy_from_slice(marker);
            corrupt.extend(truncated_tail);
            assert!(owned_circle(&corrupt).is_none());
        }
    }

    fn equation(slope: f64, direction: f64) -> Vec<u8> {
        let mut bytes = vec![0x41, 0x05, 0x81];
        for value in [0.6_f64, direction, 0.0] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend([0x41, 0x1d]);
        for value in [2.0_f64, slope, -direction / 2.0, 0.25, 0.0] {
            bytes.extend(value.to_le_bytes());
        }
        bytes
    }

    fn sphere_trim(reflected: bool, second_slope: f64, direction: f64) -> Vec<u8> {
        let mut bytes = vec![5];
        for value in [-2.0_f64, 3.0, -std::f64::consts::TAU, std::f64::consts::TAU] {
            bytes.extend(value.to_le_bytes());
        }
        if reflected {
            bytes.extend([0x41, 0x11, 0x82]);
            for value in [1.0_f64, 0.0, 0.0] {
                bytes.extend(value.to_le_bytes());
            }
        }
        bytes.extend(equation(0.75, direction));
        if reflected {
            bytes.extend([0x41, 0x11, 0x82]);
            for value in [0.0_f64, -1.0, 0.0] {
                bytes.extend(value.to_le_bytes());
            }
            bytes.extend(equation(second_slope, direction));
        }
        bytes
    }

    #[test]
    fn sphere_circle_coordinate_reflection_lifts_to_the_reflected_great_circle() {
        for reflected in [false, true] {
            for direction in [-1.0, 1.0] {
                let bytes = sphere_trim(reflected, 0.75, direction);
                let circle = sphere_circle(&bytes, 2.0).expect("complete sphere expression");
                let curve = circle.fit(circle.range).expect("fitted sphere trim");
                let [lo, hi] = circle.range;
                let sign = if reflected { -1.0 } else { 1.0 };
                for sample in 0..=40 {
                    let t = (hi - lo).mul_add(f64::from(sample) / 40.0, lo);
                    let uv = pcurve_uv(EvaluationAdmission::Standard, &curve, t)
                        .expect("finite chart point")
                        .get();
                    let azimuth = uv.u / 2.0;
                    let latitude = uv.v / 2.0;
                    let expected = sign * (0.75 * (t / 2.0 - 0.55).cos()).atan();
                    assert!((uv.u - t).abs() < 1.0e-7);
                    assert!((latitude - expected).abs() < 1.0e-7);
                    let x = latitude.cos() * azimuth.cos();
                    let y = latitude.cos() * azimuth.sin();
                    let z = latitude.sin();
                    let plane = z - sign * 0.75 * (0.55_f64.cos() * x + 0.55_f64.sin() * y);
                    assert!(plane.abs() < 1.0e-7);
                }
            }
        }
    }

    #[test]
    fn reversed_principal_sphere_circle_uses_the_affine_station_map() {
        let circle = sphere_circle(&sphere_trim(false, 0.75, -1.0), 2.0)
            .expect("reversed principal sphere expression");
        let [s_lo, s_hi] = circle.native_range();
        assert_eq!([s_lo, s_hi], [-2.0, 3.0]);
        assert!((circle.range[0] - (-2.4)).abs() < 1.0e-12);
        assert!((circle.range[1] - 2.6).abs() < 1.0e-12);
        assert!((circle.chart_station(s_lo) - 2.6).abs() < 1.0e-12);
        assert!((circle.chart_station(s_hi) - (-2.4)).abs() < 1.0e-12);
        let curve = circle.fit(circle.range).expect("fitted sphere trim");
        for sample in 0..=40 {
            let station = (s_hi - s_lo).mul_add(f64::from(sample) / 40.0, s_lo);
            let u = circle.chart_station(station);
            let point = pcurve_uv(EvaluationAdmission::Standard, &curve, u)
                .expect("finite chart point")
                .get();
            let expected_u = 0.6 - station;
            let expected_v = 2.0 * (0.75 * (-station / 2.0 - 0.25).cos()).atan();
            assert!((point.u - expected_u).abs() < 1.0e-7);
            assert!((point.v - expected_v).abs() < 1.0e-7);
        }
    }

    #[test]
    fn composed_sphere_stations_preserve_the_intrinsic_circle_equation() {
        for direction in [-1.0, 1.0] {
            let circle = sphere_circle(&sphere_trim(true, 0.75, direction), 2.0)
                .expect("composed sphere expression");
            let curve = circle.fit(circle.range).expect("fitted sphere trim");
            let [lo, hi] = circle.native_range();
            let expected_range = if direction > 0.0 {
                [-2.6, 2.4]
            } else {
                [-2.4, 2.6]
            };
            assert_eq!([lo, hi], expected_range);
            for sample in 0..=40 {
                let station = (hi - lo).mul_add(f64::from(sample) / 40.0, lo);
                let u = circle.chart_station(station);
                let point = pcurve_uv(EvaluationAdmission::Standard, &curve, u)
                    .expect("finite chart point")
                    .get();
                let expected_u = 0.6 + direction * station;
                let expected_v = -2.0 * (0.75 * (-direction * station / 2.0 + 0.25).cos()).atan();
                assert!((point.u - expected_u).abs() < 1.0e-7);
                assert!((point.v - expected_v).abs() < 1.0e-7);
            }
        }
    }

    #[test]
    fn sphere_circle_reflection_requires_equal_complete_operands() {
        assert!(sphere_circle(&sphere_trim(true, 0.8, 1.0), 2.0).is_none());
        let bytes = sphere_trim(true, 0.75, 1.0);
        for length in 0..bytes.len() {
            assert!(sphere_circle(&bytes[..length], 2.0).is_none());
        }
        let mut trailing = bytes;
        trailing.push(0);
        assert!(sphere_circle(&trailing, 2.0).is_none());
    }
}
