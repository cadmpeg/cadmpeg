// SPDX-License-Identifier: Apache-2.0
//! In which order the two ends of a parameter range meet the start and the end
//! of an edge.
//!
//! A caller maps the ends of a range on a curve or a parameter curve to model
//! space and compares them here with the two vertices of the edge. The
//! allowance, the ranges to try and the answer where no order is right belong
//! to the caller.

use crate::math::Point3;
use crate::topology::Sense;

/// The orders in which both ends of a range meet both ends of an edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndOrder {
    /// The first end meets the start and the second end the end, and the
    /// opposite order does not hold.
    Along,
    /// The first end meets the end and the second end the start, and the
    /// opposite order does not hold.
    Against,
    /// Both orders hold, as on a closed edge or on one no longer than the
    /// allowance.
    Either,
}

impl EndOrder {
    /// The order that two separate tests give, `None` where neither holds.
    #[must_use]
    pub fn of(along: bool, against: bool) -> Option<Self> {
        match (along, against) {
            (true, true) => Some(Self::Either),
            (true, false) => Some(Self::Along),
            (false, true) => Some(Self::Against),
            (false, false) => None,
        }
    }

    /// The direction of the range along the edge, `None` where the ends do not
    /// tell it.
    #[must_use]
    pub fn sense(self) -> Option<Sense> {
        match self {
            Self::Along => Some(Sense::Forward),
            Self::Against => Some(Sense::Reversed),
            Self::Either => None,
        }
    }
}

/// How far the images of the two ends of a range lie from the two ends of an
/// edge, for both orders. Each miss is the larger of its two distances.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EndMisses {
    /// The miss with the first image at the start of the edge.
    pub along: f64,
    /// The miss with the first image at the end of the edge.
    pub against: f64,
}

impl EndMisses {
    /// The misses of `images`, in the order of the range, against `ends`, the
    /// start and the end of the edge. A miss is not a number where one of its
    /// distances is not.
    #[must_use]
    pub fn new(images: [Point3; 2], ends: [Point3; 2]) -> Self {
        Self::by(images, ends, |first, second| {
            if first.is_nan() || first >= second {
                first
            } else {
                second
            }
        })
    }

    /// The misses of [`Self::new`] where the image of one end can have no
    /// value: a distance that is not a number leaves the miss to the other
    /// end.
    #[must_use]
    pub fn of_known_images(images: [Point3; 2], ends: [Point3; 2]) -> Self {
        Self::by(images, ends, f64::max)
    }

    fn by(
        [first, second]: [Point3; 2],
        [start, end]: [Point3; 2],
        larger: fn(f64, f64) -> f64,
    ) -> Self {
        Self {
            along: larger(first.distance(start), second.distance(end)),
            against: larger(first.distance(end), second.distance(start)),
        }
    }

    /// The orders whose miss is at most `allowance`.
    #[must_use]
    pub fn within(self, allowance: f64) -> Option<EndOrder> {
        EndOrder::of(self.along <= allowance, self.against <= allowance)
    }

    /// The direction with the smaller miss, `None` where both are equal.
    #[must_use]
    pub fn nearer(self) -> Option<Sense> {
        nearer(self.along, self.against)
    }
}

/// The direction of a range along an edge whose vertices have their own
/// allowances, `None` where neither direction fits. `meets` tells whether an
/// image lies at the end of the edge with that index. The nearer direction
/// holds where both fit, and the range as it runs where both are as near.
#[must_use]
pub fn sense_at_vertices(
    images: [Point3; 2],
    ends: [Point3; 2],
    meets: impl Fn(Point3, usize) -> bool,
) -> Option<Sense> {
    let [first, second] = images;
    let order = EndOrder::of(
        meets(first, 0) && meets(second, 1),
        meets(first, 1) && meets(second, 0),
    )?;
    let nearer = || EndMisses::new(images, ends).nearer();
    Some(order.sense().or_else(nearer).unwrap_or(Sense::Forward))
}

/// Whether the images of a chain of ranges lead from the start to the end of an
/// edge: the first image starts at the start, each image starts where the one
/// before it ends, and the last one ends at the end. `meets` tells whether the
/// two points at the joint with that index are one, where joint `n` lies before
/// image `n`. A chain without an image leads nowhere.
#[must_use]
pub fn chain_follows(
    images: &[[Point3; 2]],
    [start, end]: [Point3; 2],
    meets: impl Fn(usize, Point3, Point3) -> bool,
) -> bool {
    let mut at = start;
    for (joint, [first, last]) in images.iter().enumerate() {
        if !meets(joint, at, *first) {
            return false;
        }
        at = *last;
    }
    !images.is_empty() && meets(images.len(), at, end)
}

/// The direction of a range along a closed edge, where the ends do not tell it.
/// `probe` is the image of the range a fraction of its length from its first
/// end; `early` and `late` are the edge points the same fraction from the start
/// and from the end of the edge. `None` where the probe is as near to both.
#[must_use]
pub fn sense_from_inside(probe: Point3, [early, late]: [Point3; 2]) -> Option<Sense> {
    nearer(probe.distance(early), probe.distance(late))
}

/// Largest fraction of the shorter edge length that an edge-matching tolerance
/// may reach, so distinct short edges do not match across their whole length.
pub const EDGE_SNAP_LENGTH_FRACTION: f64 = 0.25;

/// Clamps `base` to [`EDGE_SNAP_LENGTH_FRACTION`] of the shorter of two edge
/// lengths.
#[must_use]
pub fn clamped_edge_tolerance(base: f64, left_length: f64, right_length: f64) -> f64 {
    base.min(left_length.min(right_length) * EDGE_SNAP_LENGTH_FRACTION)
}

/// `divisions - 1` interior points along the polyline `samples` spaced at
/// equal fractions of `length`.
#[must_use]
pub fn points_at_equal_lengths(samples: &[Point3], length: f64, divisions: usize) -> Vec<Point3> {
    if divisions <= 1 || !length.is_finite() || length <= 0.0 {
        return Vec::new();
    }
    let Ok(div_u32) = u32::try_from(divisions) else {
        return Vec::new();
    };
    let part = length / f64::from(div_u32);
    let mut points = Vec::with_capacity(divisions);
    let mut to_next = part;
    for ends in samples.windows(2) {
        let chord = ends[1].vector_from(ends[0]);
        let seg_len = chord.norm();
        if seg_len <= 0.0 || !seg_len.is_finite() {
            continue;
        }
        while to_next <= seg_len {
            points.push(ends[0].translated(chord, to_next / seg_len));
            to_next += part;
            if points.len() >= divisions - 1 {
                return points;
            }
        }
        to_next -= seg_len;
    }
    points.truncate(divisions - 1);
    points
}

/// Disambiguates the relative direction of two coincident edges whose ends
/// match in either order by resampling both at equal arc-length intervals and
/// comparing summed forward versus reversed distances. Returns `None` when the
/// two sums are equal or cannot be compared.
#[must_use]
pub fn sense_from_arc_length(
    left: &[Point3],
    left_length: f64,
    right: &[Point3],
    right_length: f64,
    divisions: usize,
) -> Option<Sense> {
    let left_pts = points_at_equal_lengths(left, left_length, divisions);
    let right_pts = points_at_equal_lengths(right, right_length, divisions);
    if left_pts.is_empty() || right_pts.is_empty() {
        return None;
    }
    let apart = |(a, b): (&Point3, &Point3)| a.distance(*b);
    let along: f64 = left_pts.iter().zip(&right_pts).map(apart).sum();
    let back: f64 = left_pts.iter().zip(right_pts.iter().rev()).map(apart).sum();
    nearer(along, back)
}

fn nearer(along: f64, against: f64) -> Option<Sense> {
    if along < against {
        Some(Sense::Forward)
    } else if against < along {
        Some(Sense::Reversed)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::{sense_at_vertices, sense_from_inside, EndMisses, EndOrder};
    use crate::math::Point3;
    use crate::topology::Sense;

    const fn point(x: f64, y: f64) -> Point3 {
        Point3 { x, y, z: 0.0 }
    }

    const START: Point3 = point(0.0, 0.0);
    const END: Point3 = point(10.0, 0.0);

    #[test]
    fn a_range_meets_an_edge_in_the_order_of_its_ends() {
        let edge = [START, END];
        let order = |images| EndMisses::new(images, edge).within(0.1);
        assert_eq!(order([START, END]), Some(EndOrder::Along));
        assert_eq!(order([END, START]), Some(EndOrder::Against));
        assert_eq!(
            order([START, START]),
            None,
            "both ends at one vertex of an open edge"
        );
        assert_eq!(
            EndMisses::new([START, START], [START, START]).within(0.1),
            Some(EndOrder::Either)
        );
        assert_eq!(EndOrder::Either.sense(), None);
    }

    #[test]
    fn a_miss_is_the_larger_of_the_two_distances() {
        let misses = EndMisses::new([point(0.0, 3.0), point(10.0, 1.0)], [START, END]);
        assert_eq!(misses.along, 3.0);
        assert_eq!(misses.nearer(), Some(Sense::Forward));
        assert_eq!(misses.within(2.0), None);
        assert_eq!(
            EndMisses::new([START, START], [START, START]).nearer(),
            None
        );
        let unknown = point(f64::NAN, 0.0);
        for images in [[START, unknown], [unknown, END]] {
            assert_eq!(EndMisses::new(images, [START, END]).within(f64::MAX), None);
            assert_eq!(
                EndMisses::of_known_images(images, [START, END]).within(0.1),
                Some(EndOrder::Along)
            );
        }
        assert_eq!(
            EndMisses::of_known_images([unknown; 2], [START, END]).within(f64::MAX),
            None
        );
    }

    #[test]
    fn each_vertex_applies_its_own_allowance() {
        let ends = [START, END];
        let sense = |images, allowances: [f64; 2]| {
            sense_at_vertices(images, ends, |image, end| {
                image.distance(ends[end]) <= allowances[end]
            })
        };
        let near_end = [START, point(9.0, 0.0)];
        assert_eq!(sense(near_end, [0.1, 2.0]), Some(Sense::Forward));
        assert_eq!(sense(near_end, [2.0, 0.1]), None);
        assert_eq!(sense([END, START], [0.1, 0.1]), Some(Sense::Reversed));
        assert_eq!(sense([END, START], [20.0, 20.0]), Some(Sense::Reversed));
        assert_eq!(sense([START, START], [20.0, 20.0]), Some(Sense::Forward));
    }

    #[test]
    fn a_point_inside_a_closed_range_tells_its_direction() {
        let [early, late] = [point(0.0, 1.0), point(0.0, -1.0)];
        assert_eq!(
            sense_from_inside(early, [early, late]),
            Some(Sense::Forward)
        );
        assert_eq!(
            sense_from_inside(late, [early, late]),
            Some(Sense::Reversed)
        );
        assert_eq!(sense_from_inside(START, [early, late]), None);
    }

    #[test]
    fn clamped_tolerance_and_arc_length_sense_distinguish_short_and_skewed_edges() {
        let len = 1.5e-5;
        let tol = super::clamped_edge_tolerance(2.0e-5, len, len);
        assert_eq!(tol, len * super::EDGE_SNAP_LENGTH_FRACTION);
        let left = [
            point(0.0, 0.0),
            point(2.0, 0.0),
            point(4.0, 0.0),
            point(4.0, 4.0),
        ];
        let right_rev = [
            point(4.0, 4.0),
            point(4.0, 3.0),
            point(4.0, 0.0),
            point(0.0, 0.0),
        ];
        assert_eq!(
            super::sense_from_arc_length(&left, 8.0, &right_rev, 8.0, 8),
            Some(Sense::Reversed)
        );
        let right_fwd = [
            point(0.0, 0.0),
            point(3.0, 0.0),
            point(4.0, 0.0),
            point(4.0, 4.0),
        ];
        assert_eq!(
            super::sense_from_arc_length(&left, 8.0, &right_fwd, 8.0, 8),
            Some(Sense::Forward)
        );
        let sym = [point(0.0, 0.0), point(4.0, 0.0), point(0.0, 0.0)];
        assert_eq!(super::sense_from_arc_length(&sym, 8.0, &sym, 8.0, 8), None);
    }
}
