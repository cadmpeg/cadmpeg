// SPDX-License-Identifier: Apache-2.0
//! The corner of a saved section at which trimmed segments meet.

use cadmpeg_ir::math::planar::{
    circle_touch, line_circle_intersections, line_crossing, point_segment_distance,
};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::units::FinitePoint2;

/// The share of its size by which a stored coordinate of a section may be off.
const EPS_CORNER: f64 = 1.0e-9;
/// Sine of the angle below which two lines have no corner.
const EPS_PARALLEL_SINE: f64 = 1.0e-12;

/// The complete curve on which a trimmed segment lies.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Carrier {
    /// The line through two stored ends. It meets a circle only between them.
    Segment([FinitePoint2; 2]),
    /// A line without ends. It meets no circle, because nothing selects one of
    /// the two crossings.
    Line {
        origin: FinitePoint2,
        direction: Point2,
    },
    Circle {
        center: FinitePoint2,
        radius: f64,
    },
}

impl Carrier {
    /// Two points of the line, where the carrier is one.
    fn line(&self) -> Option<[Point2; 2]> {
        match self {
            Self::Segment(ends) => Some(ends.map(FinitePoint2::get)),
            Self::Line { origin, direction } => {
                // A step as long as the coordinates of the origin keeps the
                // digits of the direction in the second point.
                let reach = origin.u.abs().max(origin.v.abs()).max(1.0);
                Some([
                    origin.get(),
                    Point2::new(
                        reach.mul_add(direction.u, origin.u),
                        reach.mul_add(direction.v, origin.v),
                    ),
                ])
            }
            Self::Circle { .. } => None,
        }
    }
}

/// The one point at which each two of `carriers` meet.
pub(crate) fn corner(carriers: &[Carrier]) -> Option<FinitePoint2> {
    let mut first = None;
    let mut scale = 1.0_f64;
    let mut spread = 0.0_f64;
    for (index, left) in carriers.iter().enumerate() {
        for right in &carriers[index + 1..] {
            let point = crossing(left, right)?;
            let start = *first.get_or_insert(point);
            scale = scale.max(point.u.abs()).max(point.v.abs());
            spread = spread.max((point.u - start.u).hypot(point.v - start.v));
        }
    }
    first.filter(|_| spread <= EPS_CORNER * scale)
}

fn crossing(first: &Carrier, second: &Carrier) -> Option<FinitePoint2> {
    match (first, second) {
        (
            Carrier::Circle { center, radius },
            Carrier::Circle {
                center: other,
                radius: other_radius,
            },
        ) => tangent_circles(center.get(), *radius, other.get(), *other_radius),
        (Carrier::Circle { center, radius }, Carrier::Segment(ends))
        | (Carrier::Segment(ends), Carrier::Circle { center, radius }) => {
            segment_circle(*ends, center.get(), *radius)
        }
        _ => {
            let ([a, b], [c, d]) = (first.line()?, second.line()?);
            line_crossing(a, b, c, d, EPS_PARALLEL_SINE)
        }
    }
}

/// The crossing of a circle with the part of its line between `start` and
/// `end`, where there is one.
fn segment_circle(
    [start, end]: [FinitePoint2; 2],
    center: Point2,
    radius: f64,
) -> Option<FinitePoint2> {
    let mut inside = line_circle_intersections(start.get(), end.get(), center, radius)?
        .into_iter()
        .map(|(_, point)| point)
        .filter(|point| point_segment_distance(*point, start, end) <= EPS_CORNER * radius);
    let point = inside.next()?;
    inside.all(|other| other == point).then_some(point)
}

/// The contact of two circles. Circles that cross at two points have no
/// corner, because nothing selects one of them.
fn tangent_circles(
    first: Point2,
    first_radius: f64,
    second: Point2,
    second_radius: f64,
) -> Option<FinitePoint2> {
    let distance = (second.u - first.u).hypot(second.v - first.v);
    let scale = distance.max(first_radius).max(second_radius);
    // The contact is on both circles. An error `e` of their distance moves the
    // crossings apart to `(2 e r s / d)^(1/2)` on each side of the contact,
    // which is far where the circles are almost equal.
    let on_both = 2.0 * first_radius.min(second_radius);
    let apart = 0.5 * (scale / first_radius) * (scale / second_radius) * distance;
    let contact = EPS_CORNER * on_both.min(apart);
    circle_touch(first, first_radius, second, second_radius, contact)
}

#[cfg(test)]
mod tests {
    use super::{corner, Carrier};
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::units::FinitePoint2;

    fn point(u: f64, v: f64) -> FinitePoint2 {
        FinitePoint2::new(Point2::new(u, v)).expect("finite point")
    }

    fn segment(start: [f64; 2], end: [f64; 2]) -> Carrier {
        Carrier::Segment([start, end].map(|[u, v]| point(u, v)))
    }

    fn line(origin: [f64; 2], direction: [f64; 2]) -> Carrier {
        Carrier::Line {
            origin: point(origin[0], origin[1]),
            direction: Point2::new(direction[0], direction[1]),
        }
    }

    fn circle(center: f64, radius: f64) -> Carrier {
        Carrier::Circle {
            center: point(center, 0.0),
            radius,
        }
    }

    #[test]
    fn lines_cross_at_every_scale_with_and_without_ends() {
        for length in [1e-7, 1.0, 1e150] {
            let across = segment([-length, 0.0], [length, 0.0]);
            for upright in [
                segment([0.0, -length], [0.0, length]),
                line([0.0, length], [0.0, 1.0]),
            ] {
                assert_eq!(corner(&[across, upright]), Some(point(0.0, 0.0)));
            }
            let beside = segment([-length, length], [length, length]);
            assert_eq!(corner(&[across, beside]), None);
        }
    }

    #[test]
    fn a_line_without_ends_keeps_its_direction_far_from_the_sketch_origin() {
        let falling = line([-3e6, 4e6], [0.6, -0.8]);
        let found = corner(&[segment([-10.0, 0.0], [10.0, 0.0]), falling]).expect("corner");
        assert!(found.u.abs() <= 1e-8 && found.v.abs() <= 1e-8, "{found:?}");
    }

    #[test]
    fn a_segment_meets_a_circle_at_its_one_crossing() {
        for start in [-1.0, -1e4, -1e8, -1e20] {
            assert_eq!(
                corner(&[segment([start, 0.0], [0.0, 0.0]), circle(0.0, 1e-3)]),
                Some(point(-1e-3, 0.0))
            );
        }
        let start = corner(&[circle(0.0, 2.0), segment([2.0, 0.0], [3.0, 1.0])]).expect("corner");
        assert!((start.u - 2.0).hypot(start.v) <= 1e-15);
        let beside = segment([-1e4, 1e-3], [1e4, 1e-3]);
        assert_eq!(corner(&[beside, circle(0.0, 1e-3)]), Some(point(0.0, 1e-3)));
        for radius in [1e-150, 1e-4, 1.0, 1e150] {
            let at = |height: f64| segment([-radius, height * radius], [radius, height * radius]);
            assert_eq!(
                corner(&[at(1.0), circle(0.0, radius)]),
                Some(point(0.0, radius))
            );
            assert_eq!(corner(&[at(2.0), circle(0.0, radius)]), None);
        }
    }

    #[test]
    fn a_segment_with_two_crossings_or_none_has_no_corner_with_a_circle() {
        for (start, end, height, radius) in [
            (-3.0, 3.0, 0.0, 2.0),
            (3.0, 4.0, 0.0, 2.0),
            (-1.0, 1.0, 0.0, 1e-3),
            (-1e4, 1e4, 0.0, 1e-3),
            (-1e4, 1e4, 2e-3, 1e-3),
        ] {
            let across = segment([start, height], [end, height]);
            assert_eq!(corner(&[across, circle(0.0, radius)]), None);
        }
        let far = segment([-1e200, 1.0], [1e200, 1.0]);
        assert_eq!(corner(&[far, circle(0.0, 1e-6)]), None);
        assert_eq!(
            corner(&[line([0.0, 0.0], [1.0, 0.0]), circle(0.0, 2.0)]),
            None
        );
    }

    #[test]
    fn circles_have_a_corner_only_where_they_touch() {
        for radius in [1e-150, 1e-6, 1.0, 1e150] {
            let at = |center: f64| corner(&[circle(0.0, radius), circle(center * radius, radius)]);
            assert_eq!(at(1.0), None);
            assert_eq!(at(2.0), Some(point(radius, 0.0)));
            assert_eq!(at(3.0), None);
            assert_eq!(at(0.0), None);
        }
        assert_eq!(
            corner(&[circle(0.0, 2.0), circle(3.0, 1.0)]),
            Some(point(2.0, 0.0))
        );
        assert_eq!(
            corner(&[circle(0.0, 3.0), circle(2.0, 1.0)]),
            Some(point(3.0, 0.0))
        );
        assert_eq!(corner(&[circle(0.0, 1e-6), circle(1e200, 1e200)]), None);
    }

    #[test]
    fn circles_touch_past_the_rounding_of_stored_coordinates() {
        for miss in [1e-10, -1e-10] {
            let found = corner(&[circle(0.0, 2.0), circle(3.0 + miss, 1.0)]).expect("corner");
            assert!((found.u - 2.0).abs() <= 1e-10 && found.v == 0.0);
        }
        assert_eq!(corner(&[circle(0.0, 2.0), circle(3.0 + 1e-8, 1.0)]), None);
        // Circles of almost one size leave the place of the contact open.
        assert_eq!(
            corner(&[circle(0.0, 1.0), circle(1e-3 + 1e-10, 1.0 - 1e-3)]),
            None
        );
    }

    #[test]
    fn all_pairs_of_carriers_agree_on_the_corner() {
        let across = segment([-1.0, 0.0], [1.0, 0.0]);
        let upright = segment([0.0, -1.0], [0.0, 1.0]);
        let diagonal = segment([-1.0, -1.0], [1.0, 1.0]);
        let beside = segment([-1.0, 2.0], [2.0, -1.0]);
        assert_eq!(corner(&[across, upright, diagonal]), Some(point(0.0, 0.0)));
        assert_eq!(corner(&[across, upright, beside]), None);
        assert_eq!(corner(&[across]), None);
    }
}
