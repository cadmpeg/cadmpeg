// SPDX-License-Identifier: Apache-2.0
//! The two-dimensional `PARABOLA` and the parabola of a CADIR pcurve.
//!
//! ISO 10303-42 gives the point at `u` as `vertex + F (u² x + 2 u y)` with unit
//! axes. A CADIR parabola has the point `vertex + t² / (4 f) x + t y` at `t`,
//! and its axes hold the speed of the parameter.

use cadmpeg_ir::geometry::pcurve::ParabolaPcurve;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::PositiveReal;
use cadmpeg_ir::units::{FinitePoint2, HypotDirection2};

/// Two values that differ by less than this fraction are one value.
const SAME_RELATIVE_TOLERANCE: f64 = 1.0e-12;

/// The parabola of a `PARABOLA` record, at the parameter of the record.
pub(crate) fn from_step(
    vertex: Point2,
    x_axis: HypotDirection2,
    y_axis: HypotDirection2,
    focal_distance: f64,
) -> Option<ParabolaPcurve> {
    let scaled = |axis: HypotDirection2, speed: f64| {
        let [u, v] = axis.get();
        FinitePoint2::new(Point2::new(u * speed, v * speed))
    };
    ParabolaPcurve::from_parts(
        FinitePoint2::new(vertex)?,
        scaled(x_axis, 4.0 * focal_distance * focal_distance)?,
        scaled(y_axis, 2.0 * focal_distance)?,
        PositiveReal::new(focal_distance)?,
    )
}

/// The attributes of the `PARABOLA` record of a parabola, and the map
/// `scale * t + offset` from a parameter of the parabola to one of the record.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct WrittenParabola {
    pub(super) vertex: Point2,
    pub(super) x_axis: Point2,
    pub(super) focal_distance: f64,
    scale: f64,
    offset: f64,
}

impl WrittenParabola {
    pub(super) fn of(parabola: &ParabolaPcurve) -> Option<Self> {
        let start = parabola.vertex().get();
        let (x, y) = (parabola.x_axis().get(), parabola.y_axis().get());
        let focal = parabola.focal_distance().get();
        let length = |axis: Point2| axis.u.portable_hypot(axis.v);
        let dot = x.u * y.u + x.v * y.v;
        // The vertex of the shape is where the tangent is square to its axis.
        let at_vertex = if dot.abs() <= SAME_RELATIVE_TOLERANCE * length(x) * length(y) {
            0.0
        } else {
            -2.0 * focal * dot / (length(x) * length(x))
        };
        let along = at_vertex * at_vertex / (4.0 * focal);
        let vertex = Point2::new(
            start.u + along * x.u + at_vertex * y.u,
            start.v + along * x.v + at_vertex * y.v,
        );
        let tilt = at_vertex / (2.0 * focal);
        let tangent = Point2::new(y.u + tilt * x.u, y.v + tilt * x.v);
        let snapped = |value: f64, to: f64| {
            if (value - to).abs() <= SAME_RELATIVE_TOLERANCE * to {
                to
            } else {
                value
            }
        };
        let focal_distance = snapped(length(tangent) * length(tangent) / length(x) * focal, focal);
        let speed = snapped(length(x) / (2.0 * focal * length(tangent)), 1.0);
        let scale = speed.copysign(x.u * tangent.v - x.v * tangent.u);
        let written = Self {
            vertex,
            x_axis: x,
            focal_distance,
            scale,
            offset: -scale * at_vertex,
        };
        let finite = [vertex.u, vertex.v, focal_distance, scale, written.offset]
            .into_iter()
            .all(f64::is_finite);
        (finite && focal_distance > 0.0).then_some(written)
    }

    /// `range` in the parameter of the record, and whether the record runs the
    /// other way.
    pub(super) fn range(self, range: [f64; 2]) -> ([f64; 2], bool) {
        (
            range.map(|parameter| self.scale * parameter + self.offset),
            self.scale < 0.0,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{from_step, WrittenParabola};
    use cadmpeg_ir::eval::admission::EvaluationAdmission;
    use cadmpeg_ir::eval::decode::pcurve_uv;
    use cadmpeg_ir::geometry::pcurve::{ParabolaPcurve, PcurveGeometry};
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::units::HypotDirection2;

    fn point(parabola: ParabolaPcurve, parameter: f64) -> Point2 {
        *pcurve_uv(
            EvaluationAdmission::Standard,
            &PcurveGeometry::Parabola(parabola),
            parameter,
        )
        .expect("point of the parabola")
    }

    fn assert_close(actual: Point2, expected: Point2) {
        assert!(
            (actual.u - expected.u).hypot(actual.v - expected.v) <= 1.0e-12,
            "{actual:?} is not {expected:?}"
        );
    }

    /// ISO 10303-42: `C + F (u² x + 2 u y)`.
    fn step_point(center: Point2, x: [f64; 2], focal: f64, u: f64) -> Point2 {
        let (along, across) = (focal * u * u, 2.0 * focal * u);
        Point2::new(
            center.u + along * x[0] - across * x[1],
            center.v + along * x[1] + across * x[0],
        )
    }

    #[test]
    fn a_parabola_has_the_point_of_its_record_at_each_parameter() {
        let center = Point2::new(2.0, 3.0);
        let (x, _) = HypotDirection2::normalized_with_length([3.0, 4.0]).expect("direction");
        let parabola = from_step(center, x, x.quarter_turn(), 1.5).expect("parabola");
        for u in [-1.0, 0.0, 0.5, 1.0, 2.0] {
            assert_close(point(parabola, u), step_point(center, x.get(), 1.5, u));
        }
    }

    #[test]
    fn a_written_parabola_keeps_the_shape_of_every_axis_pair() {
        let center = Point2::new(2.0, 3.0);
        for (x, y) in [
            ([1.0, 0.0], [0.0, 1.0]),
            ([1.0, 0.0], [0.0, -1.0]),
            ([9.0, 0.0], [0.0, 3.0]),
            ([2.0, 1.0], [0.5, 3.0]),
        ] {
            let axis = |[u, v]: [f64; 2]| Point2::new(u, v);
            let parabola =
                ParabolaPcurve::try_new(center, axis(x), axis(y), 1.5).expect("parabola");
            let written = WrittenParabola::of(&parabola).expect("written parabola");
            let (direction, _) =
                HypotDirection2::normalized_with_length([written.x_axis.u, written.x_axis.v])
                    .expect("direction");
            let parameters = [-1.0, 2.0];
            let (range, reversed) = written.range(parameters);
            assert_eq!(reversed, range[0] > range[1]);
            for (t, u) in parameters.into_iter().zip(range) {
                assert_close(
                    step_point(written.vertex, direction.get(), written.focal_distance, u),
                    point(parabola, t),
                );
            }
        }
    }
}
