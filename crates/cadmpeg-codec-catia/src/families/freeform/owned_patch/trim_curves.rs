// SPDX-License-Identifier: Apache-2.0
//! Native conic trim parameters and their STEP spline representation.

use cadmpeg_core::decode::View;
use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs, SphericalGreatCirclePcurve};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::IncreasingParameterInterval;
use cadmpeg_ir::scalar::PositiveReal;

use crate::analytic::{
    sphere_circle_chart_u, sphere_circle_expression_agrees, sphere_circle_stations,
    sphere_circle_uses_affine_station,
};
use crate::families::b2::records::B2Circle;
use crate::layout::sphere_pcurve_coordinate_selector as sphere_selector;
use crate::wire::bytes::compact_int;

use super::super::rolling_ball_patch::fit_edge_with_error;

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
    /// Lower latitude chart bound (`v0`) of the record.
    pub(super) v0: f64,
    /// Increasing intrinsic station interval of the curve.
    station_range: [f64; 2],
    pub(super) equator_reflected: bool,
    pub(super) radius: f64,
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

    /// The curve over chart U, in the angles of the sphere.
    pub(super) fn pcurve(self) -> Option<PcurveGeometry> {
        let rate = self.radius.recip();
        SphericalGreatCirclePcurve::try_new(0.0, rate, self.phase, self.slope)
            .ok()
            .map(PcurveGeometry::SphericalGreatCircle)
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
        let circle = sphere_equation(
            &mut view,
            u.endpoints(),
            v.lower(),
            radius,
            v.upper() - v.lower(),
        )?;
        let length = view.position() - first.position();
        sphere_coordinate(&mut view, [0.0, -1.0, 0.0])?;
        let mut second = view;
        sphere_equation(
            &mut view,
            u.endpoints(),
            v.lower(),
            radius,
            v.upper() - v.lower(),
        )?;
        if view.position() - second.position() != length
            || first.take(length)? != second.take(length)?
        {
            return None;
        }
        circle
    } else {
        sphere_equation(
            &mut view,
            u.endpoints(),
            v.lower(),
            radius,
            v.upper() - v.lower(),
        )?
    };
    if !view.is_empty() {
        return None;
    }
    if reflected {
        circle.slope = -circle.slope;
        circle.equator_reflected = true;
        circle.station_range =
            sphere_circle_stations(circle.range, circle.shift, circle.direction)?.endpoints();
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
    v0: f64,
    radius: f64,
    latitude_span: f64,
) -> Option<SphereCircle> {
    if view.take(3)? != [0x41, 0x05, 0x81] {
        return None;
    }
    let affine = [view.f64_le()?, view.f64_le()?, view.f64_le()?];
    if view.take(2)? != [0x41, 0x1d] {
        return None;
    }
    let mut circle = [0.0; 5];
    for value in &mut circle {
        *value = view.f64_le()?;
    }
    if !sphere_circle_expression_agrees(affine, circle, radius, latitude_span) {
        return None;
    }
    let ([shift, direction, _], [scale, slope, _, phase, _]) = (affine, circle);
    let phase = phase + shift / scale;
    if !phase.is_finite() || !slope.is_finite() {
        return None;
    }
    Some(SphereCircle {
        range,
        v0,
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
    use super::sphere_circle;
    use cadmpeg_ir::eval::admission::EvaluationAdmission;
    use cadmpeg_ir::eval::decode::pcurve_uv;
    use cadmpeg_ir::geometry::pcurve::PcurveGeometry;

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
                let curve = circle.pcurve().expect("sphere trim");
                let [lo, hi] = circle.range;
                let sign = if reflected { -1.0 } else { 1.0 };
                for sample in 0..=40 {
                    let t = (hi - lo).mul_add(f64::from(sample) / 40.0, lo);
                    let uv = pcurve_uv(EvaluationAdmission::Standard, &curve, t)
                        .expect("finite chart point")
                        .get();
                    let azimuth = uv.u;
                    let latitude = uv.v;
                    let expected = sign * (0.75 * (t / 2.0 - 0.55).cos()).atan();
                    assert!((uv.u - t / 2.0).abs() < 1.0e-12);
                    assert!((latitude - expected).abs() < 1.0e-12);
                    let x = latitude.cos() * azimuth.cos();
                    let y = latitude.cos() * azimuth.sin();
                    let z = latitude.sin();
                    let plane = z - sign * 0.75 * (0.55_f64.cos() * x + 0.55_f64.sin() * y);
                    assert!(plane.abs() < 1.0e-12);
                }
            }
        }
    }

    #[test]
    fn a_sphere_circle_trim_is_a_great_circle() {
        let circle = sphere_circle(&sphere_trim(false, 0.75, 1.0), 2.0).expect("sphere trim");
        let Some(PcurveGeometry::SphericalGreatCircle(great)) = circle.pcurve() else {
            panic!("a great circle");
        };
        for (value, expected) in [
            (great.azimuth_origin(), 0.0),
            (great.azimuth_rate(), 0.5),
            (great.plane_phase(), 0.55),
            (great.plane_slope(), 0.75),
        ] {
            assert!((value.get() - expected).abs() < 1.0e-12, "{great:?}");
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
        let curve = circle.pcurve().expect("sphere trim");
        for sample in 0..=40 {
            let station = (s_hi - s_lo).mul_add(f64::from(sample) / 40.0, s_lo);
            let u = circle.chart_station(station);
            let point = pcurve_uv(EvaluationAdmission::Standard, &curve, u)
                .expect("finite chart point")
                .get();
            let expected_u = (0.6 - station) / 2.0;
            let expected_v = (0.75 * (-station / 2.0 - 0.25).cos()).atan();
            assert!((point.u - expected_u).abs() < 1.0e-12);
            assert!((point.v - expected_v).abs() < 1.0e-12);
        }
    }

    #[test]
    fn sphere_circle_rejects_offset_v0_and_out_of_range_u_bounds() {
        let within = crate::analytic::sphere_circle_within_chart;
        assert!(within([0.0, 2.0], 0.5, 2.0, [0.0, 1.5], 0.5, 1.0e-9));
        assert!(!within([0.0, 2.0], 0.6, 2.0, [0.0, 1.5], 0.5, 1.0e-9));
        assert!(!within([0.0, 3.5], 0.5, 2.0, [0.0, 1.5], 0.5, 1.0e-9));
    }
}
