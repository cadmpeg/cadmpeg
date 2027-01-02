// SPDX-License-Identifier: Apache-2.0
//! Planar intersection arithmetic with scaled products.

use crate::math::portable::Portable;
use crate::math::Point2;
use crate::scalar::sum::{fast_dot, two_sum, ExactSignedSum};
use crate::scalar::FinitePoint2;
use crate::scalar::{Angle, FiniteReal};
use std::cmp::Ordering;

pub mod circle;
pub mod ellipse;
/// Bounded lines and circular arcs.
pub mod rings;
pub mod segment;

/// Orientation of three finite points. Returns `None` for nonfinite input.
/// The exact-product fallback preserves the sign at extreme scales and at cancellation.
pub fn orientation(a: Point2, b: Point2, p: Point2) -> Option<Ordering> {
    if !a.is_finite() || !b.is_finite() || !p.is_finite() {
        return None;
    }
    let left = (b.u - a.u) * (p.v - a.v);
    let right = (b.v - a.v) * (p.u - a.u);
    let determinant = left - right;
    if determinant.is_finite()
        && determinant.abs() > 4.0 * f64::EPSILON * (left.abs() + right.abs())
    {
        return determinant.partial_cmp(&0.0);
    }
    let mut sum = ExactSignedSum::default();
    for (x, y) in [
        (b.u, p.v),
        (-b.u, a.v),
        (-a.u, p.v),
        (-b.v, p.u),
        (b.v, a.u),
        (a.v, p.u),
    ] {
        sum.add_product(x, y);
    }
    match sum.finish() {
        Some(value) => value.rescale(value.exponent())?.get().partial_cmp(&0.0),
        None => Some(Ordering::Equal),
    }
}

/// Whether the ray from `point` toward increasing `u` crosses the segment
/// from `start` to `end`. The segment holds its lower end and not its upper
/// end, so the ray through a corner of a ring crosses the ring once there where
/// the ring passes the ray and an even number of times where it turns back. A
/// point on the segment does not cross it.
#[inline]
pub fn ray_crosses(point: Point2, start: Point2, end: Point2) -> bool {
    let side = match (start.v > point.v, end.v > point.v) {
        (false, true) => Ordering::Greater,
        (true, false) => Ordering::Less,
        _ => return false,
    };
    orientation(start, end, point) == Some(side)
}

/// The lowest and the highest coordinates of `points`. Without a point the
/// lowest are infinite and the highest are negatively infinite.
#[must_use]
pub fn bounds(points: &[[f64; 2]]) -> [[f64; 2]; 2] {
    let nothing = [f64::INFINITY, f64::NEG_INFINITY].map(|end| Point2::new(end, end));
    points
        .iter()
        .fold(nothing, |found, point| {
            joined_bounds(found, [Point2::from(*point); 2])
        })
        .map(|corner| [corner.u, corner.v])
}

/// The box that holds two boxes, each a low and a high corner.
#[must_use]
pub fn joined_bounds(
    [low, high]: [Point2; 2],
    [other_low, other_high]: [Point2; 2],
) -> [Point2; 2] {
    [
        Point2::new(low.u.min(other_low.u), low.v.min(other_low.v)),
        Point2::new(high.u.max(other_high.u), high.v.max(other_high.v)),
    ]
}

/// The box that holds all of `boxes`, each a low and a high corner.
pub fn merged_bounds(boxes: impl IntoIterator<Item = [Point2; 2]>) -> Option<[Point2; 2]> {
    boxes.into_iter().reduce(joined_bounds)
}

/// The low and the high corner of the box of `points`.
pub fn points_bounds(points: impl IntoIterator<Item = Point2>) -> Option<[Point2; 2]> {
    merged_bounds(points.into_iter().map(|point| [point; 2]))
}

/// Whether two boxes are at most `tolerance` apart along each axis.
pub fn boxes_overlap(left: [Point2; 2], right: [Point2; 2], tolerance: f64) -> bool {
    left[0].u <= right[1].u + tolerance
        && left[1].u >= right[0].u - tolerance
        && left[0].v <= right[1].v + tolerance
        && left[1].v >= right[0].v - tolerance
}

/// Whether `point` is at most `tolerance` outside a box along each axis.
pub fn point_in_box(point: Point2, bounds: [Point2; 2], tolerance: f64) -> bool {
    boxes_overlap([point; 2], bounds, tolerance)
}

/// Whether the closed ring of `corners` encloses `point` by the even-odd rule.
/// The side of a point on the ring itself is not defined.
pub fn encloses(
    corners: impl IntoIterator<Item = impl Into<Point2>>,
    point: impl Into<Point2>,
) -> bool {
    let point = point.into();
    let mut corners = corners.into_iter().map(Into::into);
    let Some(first) = corners.next() else {
        return false;
    };
    let mut start = first;
    let mut inside = false;
    for end in corners.chain(std::iter::once(first)) {
        inside ^= ray_crosses(point, start, end);
        start = end;
    }
    inside
}

/// The angle from the positive axis to `(along, across)`, using portable `atan2`.
#[inline]
#[must_use]
pub fn planar_angle(along: f64, across: f64) -> f64 {
    across.portable_atan2(along)
}

/// Wraps a negative angle in `[-2π, 0)` into `[0, 2π)`.
#[inline]
#[must_use]
pub fn wrap_angle_tau(turn: f64) -> f64 {
    if turn < 0.0 {
        turn + std::f64::consts::TAU
    } else {
        turn
    }
}

/// The angle from the positive axis to `(along, across)`, wrapped into `[0, 2π)`.
#[inline]
#[must_use]
pub fn planar_angle_turn(along: f64, across: f64) -> f64 {
    wrap_angle_tau(planar_angle(along, across))
}

/// The range of the arc about `center` that runs counterclockwise from the
/// direction of `from` to the direction of `to`: the end lies above the start
/// by at most one turn. Two points in one direction span the full turn.
/// `None` for a direction that is not finite.
pub fn ccw_range(center: Point2, from: Point2, to: Point2) -> Option<[Angle; 2]> {
    let [start, mut end] =
        [from, to].map(|point| planar_angle(point.u - center.u, point.v - center.v));
    while end <= start {
        end += std::f64::consts::TAU;
    }
    Some([Angle::new(start)?, Angle::new(end)?])
}

/// The corners of the rectangle that two values of each coordinate span, in
/// the order `(u0, v0)`, `(u1, v0)`, `(u1, v1)`, `(u0, v1)`.
pub fn product_corners<T: Copy>(u: [T; 2], v: [T; 2]) -> [(T, T); 4] {
    [(u[0], v[0]), (u[1], v[0]), (u[1], v[1]), (u[0], v[1])]
}

/// Twice the signed area of a finite polygon. Exact products preserve small
/// areas under translation and cancel intermediate products outside f64 range.
pub fn polygon_area_twice<P: Copy + Into<Point2>>(points: &[P]) -> Option<FiniteReal> {
    if points.iter().any(|&point| !point.into().is_finite()) {
        return None;
    }
    if let Some(exact) = fast_polygon_area_twice(points) {
        return Some(exact);
    }
    let mut area = ExactSignedSum::default();
    for (&first, &second) in points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .take(points.len())
    {
        let (first, second) = (first.into(), second.into());
        area.add_product(first.u, second.v);
        area.add_product(-first.v, second.u);
    }
    area.finish()
        .map_or(Some(FiniteReal::ZERO), |value| value.finite().ok())
}

/// Bit-exact compensated-summation fast path for [`polygon_area_twice`].
/// Returns `Some` only when every `two_prod` is exact (no overflow/underflow)
/// and the accumulated error margin cannot cross an `f64` rounding boundary.
fn fast_polygon_area_twice<P: Copy + Into<Point2>>(points: &[P]) -> Option<FiniteReal> {
    const SAFE_LOW: f64 = 1.0e-150;
    const SAFE_HIGH: f64 = 1.0e150;
    #[inline]
    fn in_safe_range(v: f64) -> bool {
        let a = v.abs();
        a == 0.0 || (SAFE_LOW..=SAFE_HIGH).contains(&a)
    }
    let n = points.len();
    if !(3..=(1 << 20)).contains(&n) {
        return (n < 3).then_some(FiniteReal::ZERO);
    }
    let mut hi = 0.0_f64;
    let mut lo = 0.0_f64;
    let mut lo_abs = 0.0_f64;
    let mut prev = points[n - 1].into();
    if !in_safe_range(prev.u) || !in_safe_range(prev.v) {
        return None;
    }
    for &next in points {
        let next = next.into();
        if !in_safe_range(next.u) || !in_safe_range(next.v) {
            return None;
        }
        let p1_hi = prev.u * next.v;
        let p1_lo = prev.u.mul_add(next.v, -p1_hi);
        let (s1, e1) = two_sum(hi, p1_hi);
        lo += e1 + p1_lo;
        lo_abs += e1.abs() + p1_lo.abs();

        let neg_v = -prev.v;
        let p2_hi = neg_v * next.u;
        let p2_lo = neg_v.mul_add(next.u, -p2_hi);
        let (s2, e2) = two_sum(s1, p2_hi);
        hi = s2;
        lo += e2 + p2_lo;
        lo_abs += e2.abs() + p2_lo.abs();

        prev = next;
    }
    let terms = cadmpeg_core::convert::f64_from_index(4 * n)?;
    let margin = 2.0 * (terms * f64::EPSILON * lo_abs + terms * f64::MIN_POSITIVE);
    if !hi.is_finite() || !lo.is_finite() || !margin.is_finite() {
        return None;
    }
    let low = hi + (lo - margin);
    let high = hi + (lo + margin);
    if low == high && low.is_finite() && (low != 0.0 || margin == 0.0) {
        FiniteReal::new(if low == 0.0 { 0.0 } else { low })
    } else {
        None
    }
}

/// Distance to a closed segment, with projection from the nearer endpoint.
/// Reversing that origin retains short offsets when the other endpoint is distant.
/// Interior distances use the line determinant, without reconstructing a rounded point.
pub fn point_segment_distance(point: FinitePoint2, start: FinitePoint2, end: FinitePoint2) -> f64 {
    let distance = |a: FinitePoint2, b: FinitePoint2| (a.u - b.u).portable_hypot(a.v - b.v);
    let first_distance = distance(point, start);
    let last_distance = distance(point, end);
    let (start, end) = if last_distance < first_distance {
        (end, start)
    } else {
        (start, end)
    };
    let Some(parameter) = finite_line_projection_parameter(start, end, point) else {
        return first_distance.min(last_distance);
    };
    if parameter.get() <= 0.0 {
        return distance(point, start);
    }
    if parameter.get() >= 1.0 {
        return distance(point, end);
    }
    let (point, start, end) = (point.get(), start.get(), end.get());
    let (direction, scale) = scaled_displacement(start, end, 0.0);
    let mut length = ExactSignedSum::default();
    length.add_product(direction.u.portable_hypot(direction.v), scale);
    let Some(length) = length.finish() else {
        return f64::NAN;
    };
    line_offset_determinant(start, end, point)
        .finish()
        .map_or(Some(FiniteReal::ZERO), |value| value.quotient(length).ok())
        .map_or(f64::NAN, |distance| distance.abs().get())
}

/// Intersection of closed segments, with a distance tolerance for endpoint contact.
/// Proper crossings use exact orientation signs independent of segment length.
pub fn segments_intersect(a: Point2, b: Point2, c: Point2, d: Point2, tolerance: f64) -> bool {
    if !tolerance.is_finite() || tolerance < 0.0 {
        return false;
    }
    let [Some(finite_a), Some(finite_b), Some(finite_c), Some(finite_d)] =
        [a, b, c, d].map(FinitePoint2::new)
    else {
        return false;
    };
    let bounds_overlap = |a: f64, b: f64, c: f64, d: f64| {
        a.min(b) <= c.max(d) + tolerance && c.min(d) <= a.max(b) + tolerance
    };
    if !bounds_overlap(a.u, b.u, c.u, d.u) || !bounds_overlap(a.v, b.v, c.v, d.v) {
        return false;
    }
    if point_segment_distance(finite_a, finite_c, finite_d) <= tolerance
        || point_segment_distance(finite_b, finite_c, finite_d) <= tolerance
        || point_segment_distance(finite_c, finite_a, finite_b) <= tolerance
        || point_segment_distance(finite_d, finite_a, finite_b) <= tolerance
    {
        return true;
    }
    let opposite = |first, second| {
        matches!(
            (first, second),
            (Some(Ordering::Less), Some(Ordering::Greater))
                | (Some(Ordering::Greater), Some(Ordering::Less))
        )
    };
    opposite(orientation(a, b, c), orientation(a, b, d))
        && opposite(orientation(c, d, a), orientation(c, d, b))
}

fn scaled_displacement(start: Point2, end: Point2, minimum_scale: f64) -> (Point2, f64) {
    let delta = Point2::new(end.u - start.u, end.v - start.v);
    if delta.is_finite() {
        let scale = delta.u.abs().max(delta.v.abs()).max(minimum_scale);
        if scale == 0.0 {
            return (delta, scale);
        }
        (Point2::new(delta.u / scale, delta.v / scale), scale)
    } else {
        let scale = start
            .u
            .abs()
            .max(start.v.abs())
            .max(end.u.abs())
            .max(end.v.abs())
            .max(minimum_scale);
        (
            Point2::new(
                end.u / scale - start.u / scale,
                end.v / scale - start.v / scale,
            ),
            scale,
        )
    }
}

fn line_offset_determinant(start: Point2, end: Point2, point: Point2) -> ExactSignedSum {
    let mut determinant = ExactSignedSum::default();
    for (left, right) in [
        (end.u, start.v),
        (-end.u, point.v),
        (start.u, point.v),
        (-end.v, start.u),
        (end.v, point.u),
        (-start.v, point.u),
    ] {
        determinant.add_product(left, right);
    }
    determinant
}

/// The half chord of a circle cut at a perpendicular distance, both lengths
/// divided by the larger of the two so that one of them is exactly one.
/// `None` states a cut that misses the circle.
///
/// A tangent touches at one point, so the difference is read against the
/// rounding error its own two sides carry. Round to nearest moves a value by at
/// most `f64::EPSILON / 2` of itself, and both callers form the perpendicular
/// distance through the same five stages: a displacement scaled by its own
/// largest component, the hypotenuse of that displacement, two exact sums, and
/// one quotient of those sums. Those stages hold eight such steps — three in the
/// scaled displacement, whose overflow form divides each coordinate before it
/// subtracts, one ulp for the hypotenuse, the final rounding of each of the two
/// exact sums, and the quotient. Dividing by the larger of the two lengths
/// rounds one side once more and leaves the other exactly one, which the
/// `radius` term counts. Products of those relative errors are second order
/// against the half ulp each step rounds up to, and the subtraction itself is
/// exact while the two sides stay within a factor of two, which is every case
/// the band decides.
fn half_chord(radius: f64, perpendicular: f64) -> Option<f64> {
    let difference = radius - perpendicular;
    let tangency_error = 0.5 * f64::EPSILON * (8.0 * perpendicular + radius);
    if difference.abs() <= tangency_error {
        return Some(0.0);
    }
    if difference < 0.0 {
        return None;
    }
    Some(difference.sqrt() * (radius + perpendicular).sqrt())
}

/// Parameters and points where an infinite line intersects a circle.
/// Points are constructed in the circle frame, independently of rounded line
/// parameters. A tangent returns the same pair twice. Invalid, degenerate,
/// disjoint or unrepresentable inputs return `None`.
pub fn line_circle_intersections(
    start: Point2,
    end: Point2,
    center: Point2,
    radius: f64,
) -> Option<[(FiniteReal, FinitePoint2); 2]> {
    let [start_u, start_v] = FinitePoint2::new(start)?.coordinates();
    if !end.is_finite() || !center.is_finite() || !radius.is_finite() || radius <= 0.0 {
        return None;
    }
    let (direction, direction_scale) = scaled_displacement(start, end, 0.0);
    if direction_scale == 0.0 {
        return None;
    }
    let length = direction.u.portable_hypot(direction.v);
    if direction_scale.is_normal() && length.is_normal() {
        let du = end.u - start.u;
        let dv = end.v - start.v;
        let cu = center.u - start.u;
        let cv = center.v - start.v;
        let cross = du * cv - dv * cu;
        let cross_bound = du.abs() * cv.abs() + dv.abs() * cu.abs();
        let seg_len = length * direction_scale;
        if du.is_finite()
            && dv.is_finite()
            && cu.is_finite()
            && cv.is_finite()
            && cross.is_finite()
            && cross_bound.is_finite()
            && seg_len.is_normal()
        {
            let err_margin = 16.0 * f64::EPSILON * cross_bound;
            let rhs = radius * seg_len * (1.0 + 16.0 * f64::EPSILON) + err_margin;
            if rhs.is_finite() && cross.abs() > rhs {
                return None;
            }
        }
    }
    let mut denominator = ExactSignedSum::default();
    denominator.add_factors([direction.u, direction.u, direction_scale]);
    denominator.add_factors([direction.v, direction.v, direction_scale]);
    let denominator = denominator.finish()?;
    let mut segment = ExactSignedSum::default();
    segment.add_product(length, direction_scale);
    let segment = segment.finish()?;
    let mut determinant = line_offset_determinant(start, end, center);
    let perpendicular = determinant
        .finish()
        .map_or(Some(FiniteReal::ZERO), |value| value.quotient(segment).ok())?
        .get();
    let radial_scale = radius.max(perpendicular.abs());
    let normalized_radius = radius / radial_scale;
    let half_chord = half_chord(normalized_radius, perpendicular.abs() / radial_scale)?;
    let parameter = |sign: f64| {
        let mut numerator = ExactSignedSum::default();
        for (coordinate, component) in [
            (center.u, direction.u),
            (-start.u, direction.u),
            (center.v, direction.v),
            (-start.v, direction.v),
        ] {
            numerator.add_product(coordinate, component);
        }
        numerator.add_factors([sign * half_chord, radial_scale, length]);
        numerator.finish().map_or(Some(FiniteReal::ZERO), |value| {
            value.quotient(denominator).ok()
        })
    };
    let intersection = |sign| {
        let along = sign * half_chord * radial_scale;
        let mut u = crate::scalar::sum::finite_dot(
            [1.0, -perpendicular, along],
            [center.u, direction.v / length, direction.u / length],
        )
        .ok()?;
        let mut v = crate::scalar::sum::finite_dot(
            [1.0, perpendicular, along],
            [center.v, direction.u / length, direction.v / length],
        )
        .ok()?;
        if start.u == end.u {
            u = start_u;
        }
        if start.v == end.v {
            v = start_v;
        }
        Some((parameter(sign)?, FinitePoint2::from_coordinates(u, v)))
    };
    Some([intersection(-1.0)?, intersection(1.0)?])
}

/// Projection parameter on a nondegenerate infinite line. Exact products retain
/// the quotient when direction differences or their squares exceed f64 range.
/// A point that is not finite has no projection.
pub fn line_projection_parameter(start: Point2, end: Point2, point: Point2) -> Option<FiniteReal> {
    let [Some(start), Some(end), Some(point)] = [start, end, point].map(FinitePoint2::new) else {
        return None;
    };
    finite_line_projection_parameter(start, end, point)
}

fn finite_line_projection_parameter(
    start: FinitePoint2,
    end: FinitePoint2,
    point: FinitePoint2,
) -> Option<FiniteReal> {
    let (start, end, point) = (start.get(), end.get(), point.get());
    let delta = Point2::new(end.u - start.u, end.v - start.v);
    let relative = Point2::new(point.u - start.u, point.v - start.v);
    let denominator = fast_dot(
        [delta.u, delta.v],
        [delta.u, delta.v],
        [delta.u * delta.u, delta.v * delta.v],
    );
    let numerator = fast_dot(
        [relative.u, relative.v],
        [delta.u, delta.v],
        [relative.u * delta.u, relative.v * delta.v],
    );
    if let (Some(denominator), Some(numerator)) = (denominator, numerator) {
        if denominator.get() > 0.0 {
            if let Some(parameter) = FiniteReal::new(numerator.get() / denominator.get()) {
                return Some(parameter);
            }
        }
    }
    let mut numerator = ExactSignedSum::default();
    let mut denominator = ExactSignedSum::default();
    for (start, end, point) in [(start.u, end.u, point.u), (start.v, end.v, point.v)] {
        for (a, b) in [(point, end), (-point, start), (-start, end), (start, start)] {
            numerator.add_product(a, b);
        }
        denominator.add_product(start, start);
        denominator.add_product(end, end);
        denominator.add_factors([-2.0, start, end]);
    }
    let denominator = denominator.finish()?;
    numerator.finish().map_or(Some(FiniteReal::ZERO), |value| {
        value.quotient(denominator).ok()
    })
}

/// Parameters at the intersection of two finite nonparallel infinite lines.
/// Parallel, degenerate or unrepresentable intersections return `None`.
pub fn line_line_parameters(a: Point2, b: Point2, c: Point2, d: Point2) -> Option<[FiniteReal; 2]> {
    if [a, b, c, d].iter().any(|point| !point.is_finite()) {
        return None;
    }
    let ab = Point2::new(b.u - a.u, b.v - a.v);
    let cd = Point2::new(d.u - c.u, d.v - c.v);
    let ac = Point2::new(c.u - a.u, c.v - a.v);
    let positive = ab.u * cd.v;
    let negative = ab.v * cd.u;
    let fast_cross = |first: Point2, second: Point2| {
        fast_dot(
            [first.u, -first.v],
            [second.v, second.u],
            [first.u * second.v, -(first.v * second.u)],
        )
    };
    if let Some(denominator) = fast_cross(ab, cd) {
        let denominator = denominator.get();
        if denominator.abs() > 4.0 * f64::EPSILON * (positive.abs() + negative.abs()) {
            if let (Some(first), Some(second)) = (fast_cross(ac, cd), fast_cross(ac, ab)) {
                if let [Some(first), Some(second)] =
                    [first.get() / denominator, second.get() / denominator].map(FiniteReal::new)
                {
                    return Some([first, second]);
                }
            }
        }
    }
    let cross = |a: Point2, b: Point2, c: Point2, d: Point2| {
        let mut sum = ExactSignedSum::default();
        for (x, y) in [
            (b.u, d.v),
            (-b.u, c.v),
            (-a.u, d.v),
            (a.u, c.v),
            (-b.v, d.u),
            (b.v, c.u),
            (a.v, d.u),
            (-a.v, c.u),
        ] {
            sum.add_product(x, y);
        }
        sum.finish()
    };
    let denominator = cross(a, b, c, d)?;
    Some([
        cross(a, c, c, d).map_or(Some(FiniteReal::ZERO), |value| {
            value.quotient(denominator).ok()
        })?,
        cross(a, c, a, b).map_or(Some(FiniteReal::ZERO), |value| {
            value.quotient(denominator).ok()
        })?,
    ])
}

/// The crossing of the infinite lines through `a` and `b` and through `c` and
/// `d`. `None` where the sine of the angle between them is at most `sine`.
pub fn line_crossing(
    a: Point2,
    b: Point2,
    c: Point2,
    d: Point2,
    sine: f64,
) -> Option<FinitePoint2> {
    let (ab, cd) = ([b.u - a.u, b.v - a.v], [d.u - c.u, d.v - c.v]);
    let cross = ab[0] * cd[1] - ab[1] * cd[0];
    if cross.abs() <= sine * ab[0].portable_hypot(ab[1]) * cd[0].portable_hypot(cd[1]) {
        return None;
    }
    let along = line_line_parameters(a, b, c, d)?[0].get();
    FinitePoint2::new(Point2::new(
        along.mul_add(ab[0], a.u),
        along.mul_add(ab[1], a.v),
    ))
}

/// Contact points of an infinite line through two endpoints with a circle,
/// testing [`line_circle_touch`] before [`line_circle_intersections`] so
/// grazing tangencies within `contact` always yield a single contact.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LineCircleContacts {
    /// Neither a tangency within `contact` nor a real intersection exists.
    None,
    /// The line passes within `contact` of being tangent at `(parameter, point)`.
    Touch(FiniteReal, FinitePoint2),
    /// Two distinct crossings with the circle.
    Crossings([(FiniteReal, FinitePoint2); 2]),
}

/// Find the contact(s) of the infinite line through `start` and `end` with the
/// circle `(center, radius)`, classifying any line within `contact` of tangency
/// as [`LineCircleContacts::Touch`] before falling back to
/// [`line_circle_intersections`].
pub fn line_circle_contacts(
    start: Point2,
    end: Point2,
    center: Point2,
    radius: f64,
    contact: f64,
) -> LineCircleContacts {
    if let Some((parameter, point)) = line_circle_touch(start, end, center, radius, contact) {
        return LineCircleContacts::Touch(parameter, point);
    }
    match line_circle_intersections(start, end, center, radius) {
        Some(crossings) => LineCircleContacts::Crossings(crossings),
        None => LineCircleContacts::None,
    }
}

/// Where the infinite line through `start` and `end` touches a circle: the
/// parameter and the point of the line nearest to `center`, if its distance
/// from the center is `radius` to within `contact`.
///
/// Call it before [`line_circle_intersections`] to read two crossings of so
/// shallow a chord as one contact, or after it to admit only a line that
/// misses the circle.
pub fn line_circle_touch(
    start: Point2,
    end: Point2,
    center: Point2,
    radius: f64,
    contact: f64,
) -> Option<(FiniteReal, FinitePoint2)> {
    let parameter = line_projection_parameter(start, end, center)?;
    let foot = Point2::new(
        parameter.get().mul_add(end.u - start.u, start.u),
        parameter.get().mul_add(end.v - start.v, start.v),
    );
    let distance = (foot.u - center.u).portable_hypot(foot.v - center.v);
    ((distance - radius).abs() <= contact).then_some((parameter, FinitePoint2::new(foot)?))
}

/// Whether two circles are one within `tolerance`: their centers, and their
/// radii, are no farther apart.
pub fn same_circle(
    (center, radius): (Point2, f64),
    (other_center, other_radius): (Point2, f64),
    tolerance: f64,
) -> bool {
    (center.u - other_center.u).portable_hypot(center.v - other_center.v) <= tolerance
        && (radius - other_radius).abs() <= tolerance
}

/// Where two circles touch, from the outside or from the inside, to within
/// `contact`: the point of their line of centers midway between them.
///
/// Call it before or after [`circle_intersections`], as
/// [`line_circle_touch`] states. `None` for centers at most `contact` apart:
/// such circles run along each other.
pub fn circle_touch(
    first: Point2,
    first_radius: f64,
    second: Point2,
    second_radius: f64,
    contact: f64,
) -> Option<FinitePoint2> {
    let (du, dv) = (second.u - first.u, second.v - first.v);
    let distance = du.portable_hypot(dv);
    if distance <= contact {
        return None;
    }
    let [own, other] = [
        [first_radius, distance - second_radius],
        [first_radius, distance + second_radius],
        [-first_radius, distance - second_radius],
    ]
    .into_iter()
    .find(|[own, other]| (own - other).abs() <= contact)?;
    let along = f64::midpoint(own, other);
    FinitePoint2::new(Point2::new(
        along.mul_add(du / distance, first.u),
        along.mul_add(dv / distance, first.v),
    ))
}

/// The finite intersections of two positive-radius circles.
/// Coincident circles and invalid or unrepresentable results return `None`.
/// Disjoint circles return two empty slots; a tangent returns one point.
pub fn circle_intersections(
    first: Point2,
    first_radius: f64,
    second: Point2,
    second_radius: f64,
) -> Option<[Option<FinitePoint2>; 2]> {
    if !first.is_finite()
        || !second.is_finite()
        || !first_radius.is_finite()
        || !second_radius.is_finite()
        || first_radius <= 0.0
        || second_radius <= 0.0
    {
        return None;
    }
    if first_radius > second_radius {
        return circle_intersections(second, second_radius, first, first_radius);
    }
    let (delta, scale) = scaled_displacement(first, second, 0.0);
    let distance = delta.u.portable_hypot(delta.v);
    if distance == 0.0 {
        return (first_radius != second_radius).then_some([None; 2]);
    }
    let mut denominator = ExactSignedSum::default();
    denominator.add_factors([2.0, distance, scale]);
    let denominator = denominator.finish()?;
    let mut numerator = ExactSignedSum::default();
    for (start, end) in [(first.u, second.u), (first.v, second.v)] {
        numerator.add_product(start, start);
        numerator.add_product(end, end);
        numerator.add_factors([-2.0, start, end]);
    }
    numerator.add_product(first_radius, first_radius);
    numerator.add_product(-second_radius, second_radius);
    let Some(along) = numerator.finish().map_or(Some(FiniteReal::ZERO), |value| {
        value.quotient(denominator).ok()
    }) else {
        return Some([None; 2]);
    };
    let along = along.get();
    let perpendicular = along.abs();
    let radial_scale = first_radius.max(perpendicular);
    let Some(half_chord) = half_chord(first_radius / radial_scale, perpendicular / radial_scale)
    else {
        return Some([None; 2]);
    };
    let height = radial_scale * half_chord;
    let unit = Point2::new(delta.u / distance, delta.v / distance);
    let mut points = [None; 2];
    for (index, height) in [height, -height].into_iter().enumerate() {
        let point = FinitePoint2::from_coordinates(
            crate::scalar::sum::finite_dot([1.0, along, -height], [first.u, unit.u, unit.v])
                .ok()?,
            crate::scalar::sum::finite_dot([1.0, along, height], [first.v, unit.v, unit.u]).ok()?,
        );
        if !points.contains(&Some(point)) {
            points[index] = Some(point);
        }
    }
    Some(points)
}

/// Whether `point` lies strictly inside `polygon`, excluding edges within `tolerance`.
#[must_use]
pub fn strictly_inside_polygon(point: Point2, polygon: &[Point2], tolerance: f64) -> bool {
    let within = |at: f64, a: f64, b: f64| at >= a.min(b) - tolerance && at <= a.max(b) + tolerance;
    let mut inside = false;
    for (left, right) in polygon.iter().zip(polygon.iter().cycle().skip(1)) {
        if within(point.u, left.u, right.u)
            && within(point.v, left.v, right.v)
            && matches!(
                [point, *left, *right].map(FinitePoint2::new),
                [Some(p), Some(a), Some(b)] if point_segment_distance(p, a, b) <= tolerance
            )
        {
            return false;
        }
        inside ^= ray_crosses(point, *left, *right);
    }
    inside
}

/// Axis-aligned bounding box `[low, high]` of `polygon`.
#[must_use]
pub fn polygon_box(polygon: &[Point2]) -> [Point2; 2] {
    let empty = [f64::INFINITY, f64::NEG_INFINITY].map(|at| Point2::new(at, at));
    polygon.iter().fold(empty, |[low, high], point| {
        [
            Point2::new(low.u.min(point.u), low.v.min(point.v)),
            Point2::new(high.u.max(point.u), high.v.max(point.v)),
        ]
    })
}

struct PolygonSegment {
    index: usize,
    start: Point2,
    end: Point2,
    min_u: f64,
    max_u: f64,
    min_v: f64,
    max_v: f64,
}

fn sorted_polygon_segments(
    polygon: &[Point2],
    clip: [Point2; 2],
    tolerance: f64,
) -> Vec<PolygonSegment> {
    let [low, high] = clip;
    let mut segments = polygon
        .iter()
        .zip(polygon.iter().cycle().skip(1))
        .take(polygon.len())
        .enumerate()
        .filter_map(|(index, (&start, &end))| {
            let min_u = start.u.min(end.u);
            let max_u = start.u.max(end.u);
            let min_v = start.v.min(end.v);
            let max_v = start.v.max(end.v);
            (max_u >= low.u - tolerance
                && min_u <= high.u + tolerance
                && max_v >= low.v - tolerance
                && min_v <= high.v + tolerance)
                .then_some(PolygonSegment {
                    index,
                    start,
                    end,
                    min_u,
                    max_u,
                    min_v,
                    max_v,
                })
        })
        .collect::<Vec<_>>();
    segments.sort_unstable_by(|left, right| left.min_u.total_cmp(&right.min_u));
    segments
}

/// Whether the boundaries of `left` and `right` intersect within `tolerance`.
/// When `same_polygon` is true, shared and adjacent edges are skipped.
#[must_use]
pub fn polygon_boundaries_intersect(
    left: &[Point2],
    right: &[Point2],
    tolerance: f64,
    same_polygon: bool,
) -> bool {
    let [left_box, right_box] = [left, right].map(polygon_box);
    let left_segments = sorted_polygon_segments(left, right_box, tolerance);
    let right_segments = sorted_polygon_segments(right, left_box, tolerance);
    let mut first_right = 0usize;
    for left_seg in &left_segments {
        while first_right < right_segments.len()
            && right_segments[first_right].max_u < left_seg.min_u - tolerance
        {
            first_right += 1;
        }
        for right_seg in &right_segments[first_right..] {
            if right_seg.min_u > left_seg.max_u + tolerance {
                break;
            }
            if right_seg.max_v < left_seg.min_v - tolerance
                || right_seg.min_v > left_seg.max_v + tolerance
            {
                continue;
            }
            if same_polygon
                && (left_seg.index == right_seg.index
                    || (left_seg.index + 1) % left.len() == right_seg.index
                    || (right_seg.index + 1) % right.len() == left_seg.index)
            {
                continue;
            }
            if segments_intersect(
                left_seg.start,
                left_seg.end,
                right_seg.start,
                right_seg.end,
                tolerance,
            ) {
                return true;
            }
        }
    }
    false
}

/// Whether the closed ring of `corners`, the first not repeated, is simple:
/// at least three finite corners, each side longer than `tolerance`, no side
/// that turns back along the one before it, and no two sides that are not
/// neighbors within `tolerance` of each other.
#[must_use]
pub fn polygon_is_simple(corners: &[Point2], tolerance: f64) -> bool {
    let after = |skip| corners.iter().cycle().skip(skip);
    corners.len() >= 3
        && corners.iter().all(Point2::is_finite)
        && corners
            .iter()
            .zip(after(1))
            .zip(after(2))
            .all(|((a, b), c)| {
                let first = [b.u - a.u, b.v - a.v];
                let second = [c.u - b.u, c.v - b.v];
                let length = first[0].portable_hypot(first[1]);
                let turn = first[0] * second[1] - first[1] * second[0];
                let along = first[0] * second[0] + first[1] * second[1];
                length.is_finite()
                    && length > tolerance
                    && turn.is_finite()
                    && along.is_finite()
                    && (along >= 0.0
                        || turn.abs() > tolerance * length.max(second[0].portable_hypot(second[1])))
            })
        && !polygon_boundaries_intersect(corners, corners, tolerance, true)
}

/// Shifts `point` by whole multiples of `periods` inside `[low, high]` and
/// returns the first lifted point accepted by `accept`.
///
/// # Errors
///
/// Returns [`crate::math::period::LiftError`] when coordinates or periods are
/// non-finite/unresolved, or when the combined number of `(u, v)` lift pairs
/// tested exceeds `MAX_PERIOD_LIFTS`.
pub fn find_periodic_lift(
    [low, high]: [Point2; 2],
    point: Point2,
    periods: [Option<f64>; 2],
    mut accept: impl FnMut(Point2) -> bool,
) -> Result<Option<Point2>, crate::math::period::LiftError> {
    use crate::math::period::{LiftError, PeriodLifts};
    // resource-cap: MAX_PERIOD_LIFTS = 4
    const MAX_PERIOD_LIFTS: usize = 1 << 16;
    let axis_lifts = |value: f64, span: [f64; 2], period: Option<f64>| match period {
        Some(period) => PeriodLifts::in_span(value, span, period, MAX_PERIOD_LIFTS, true),
        None => Ok(PeriodLifts::fixed(value, span, true)),
    };
    let u_lifts = axis_lifts(point.u, [low.u, high.u], periods[0])?;
    let v_lifts = axis_lifts(point.v, [low.v, high.v], periods[1])?;
    let mut remaining = MAX_PERIOD_LIFTS;
    for u in u_lifts {
        for v in v_lifts.clone() {
            remaining = remaining.checked_sub(1).ok_or(LiftError::Exhausted)?;
            let candidate = Point2::new(u, v);
            if accept(candidate) {
                return Ok(Some(candidate));
            }
        }
    }
    Ok(None)
}

/// Whether `polygon` encloses any integer-period lift of `point` under
/// `periods` (checking every lift that overlaps `polygon`'s bounding box).
///
/// # Errors
///
/// Propagates [`crate::math::period::LiftError`] from [`find_periodic_lift`].
pub fn encloses_periodic<P: Copy + Into<Point2>>(
    polygon: &[P],
    point: impl Into<Point2>,
    periods: [Option<f64>; 2],
) -> Result<bool, crate::math::period::LiftError> {
    let point = point.into();
    let Some(span) = points_bounds(polygon.iter().copied().map(Into::into)) else {
        return Ok(false);
    };
    if periods == [None, None] {
        return Ok(point_in_box(point, span, 0.0) && encloses(polygon.iter().copied(), point));
    }
    Ok(find_periodic_lift(span, point, periods, |lifted| {
        encloses(polygon.iter().copied(), lifted)
    })?
    .is_some())
}

/// Shifts each polygon by whole multiples of `periods` so a vertex lands
/// inside `polygons[outer]` when any overlapping period achieves that, else so
/// its box center is nearest to the box center of `polygons[outer]`.
///
/// # Errors
///
/// Propagates [`crate::math::period::LiftError`] from [`find_periodic_lift`].
pub fn align_polygons_periodic(
    polygons: &mut [Vec<Point2>],
    outer: usize,
    [u, v]: [Option<f64>; 2],
) -> Result<(), crate::math::period::LiftError> {
    let middle = |polygon: &[Point2]| {
        let [low, high] = polygon_box(polygon);
        Point2::new(low.u.midpoint(high.u), low.v.midpoint(high.v))
    };
    let shift = |value: f64, target: f64, period: Option<f64>| {
        period.map_or(0.0, |period| {
            crate::math::period::nearest_turn(value, target, period) - value
        })
    };
    let outer_box = polygon_box(&polygons[outer]);
    let target = Point2::new(
        outer_box[0].u.midpoint(outer_box[1].u),
        outer_box[0].v.midpoint(outer_box[1].v),
    );
    let outer_points: Vec<Point2> = polygons[outer].clone();
    for (index, polygon) in polygons.iter_mut().enumerate() {
        if index == outer || polygon.is_empty() {
            continue;
        }
        let chosen = if u.is_some() || v.is_some() {
            find_periodic_lift(outer_box, polygon[0], [u, v], |lifted| {
                encloses(outer_points.iter().copied(), lifted)
            })?
            .map(|lifted| [lifted.u - polygon[0].u, lifted.v - polygon[0].v])
        } else {
            None
        };
        let [du, dv] = chosen.unwrap_or_else(|| {
            let from = middle(polygon);
            [shift(from.u, target.u, u), shift(from.v, target.v, v)]
        });
        for point in polygon {
            *point = Point2::new(point.u + du, point.v + dv);
        }
    }
    Ok(())
}

/// Whether all polygons other than `polygons[outer]` are pairwise disjoint
/// and lie strictly inside `polygons[outer]` without nesting inside one another.
#[must_use]
pub fn holes_nest_once(polygons: &[Vec<Point2>], outer: usize, tolerance: f64) -> bool {
    let apart = polygons.iter().enumerate().all(|(index, polygon)| {
        !polygons[index + 1..]
            .iter()
            .any(|other| polygon_boundaries_intersect(polygon, other, tolerance, false))
    });
    let inside = |hole: &[Point2], of: &[Point2]| {
        hole.first()
            .is_some_and(|point| strictly_inside_polygon(*point, of, tolerance))
    };
    apart
        && polygons.iter().enumerate().all(|(index, hole)| {
            index == outer
                || polygons
                    .iter()
                    .enumerate()
                    .all(|(of, polygon)| of == index || inside(hole, polygon) == (of == outer))
        })
}

/// Whether each of `polygons` bounds an area of its own: no two sides of one
/// polygon that are not neighbors meet, no two polygons meet, and none lies
/// inside another. A touch within `tolerance` is a meeting.
#[must_use]
pub fn polygons_bound_separate_areas<P: AsRef<[Point2]>>(polygons: &[P], tolerance: f64) -> bool {
    let holds = |of: &[Point2], other: &[Point2]| {
        other
            .first()
            .is_some_and(|point| strictly_inside_polygon(*point, of, tolerance))
    };
    polygons.iter().enumerate().all(|(index, polygon)| {
        let polygon = polygon.as_ref();
        !polygon_boundaries_intersect(polygon, polygon, tolerance, true)
            && polygons[index + 1..].iter().all(|other| {
                let other = other.as_ref();
                !polygon_boundaries_intersect(polygon, other, tolerance, false)
                    && !holds(polygon, other)
                    && !holds(other, polygon)
            })
    })
}

#[cfg(test)]
mod tests {
    use std::cmp::Ordering;

    use super::{
        circle_intersections, encloses, line_circle_intersections, orientation, ray_crosses, Point2,
    };
    use crate::scalar::FinitePoint2;
    use crate::scalar::FiniteReal;

    #[test]
    fn a_ring_encloses_by_the_even_odd_rule() {
        let square = [[0.0, 0.0], [2.0, 0.0], [2.0, 2.0], [0.0, 2.0]];
        assert!(encloses(square, [1.0, 1.0]));
        assert!(!encloses(square, [3.0, 1.0]));
        assert!(!encloses(square, [1.0, -0.5]));
        let reversed = square.into_iter().rev();
        assert!(encloses(reversed, [1.0, 1.0]));
        let bow = [[0.0, 0.0], [2.0, 2.0], [2.0, 0.0], [0.0, 2.0]];
        assert!(encloses(bow, [0.25, 1.0]));
        assert!(!encloses(bow, [1.0, 0.25]));
        assert!(!encloses(square.into_iter().take(0), [0.0, 0.0]));
    }

    #[test]
    fn a_ray_through_a_corner_counts_it_once_or_as_a_pair() {
        let diamond = [[0.0, -1.0], [1.0, 0.0], [0.0, 1.0], [-1.0, 0.0]];
        assert!(encloses(diamond, [0.0, 0.0]));
        assert!(!encloses(diamond, [-2.0, 0.0]));
        assert!(!encloses(diamond, [-2.0, 1.0]));
        assert!(!encloses(diamond, [-2.0, -1.0]));
    }

    #[test]
    fn a_crossing_next_to_the_point_keeps_its_side() {
        let (start, end) = (Point2::new(0.0, 0.0), Point2::new(1.0, 3.0));
        let third = 1.0_f64 / 3.0;
        for (u, crosses) in [
            (third.next_down(), true),
            (third, true),
            (third.next_up(), false),
        ] {
            assert_eq!(ray_crosses(Point2::new(u, 1.0), start, end), crosses);
            assert_eq!(ray_crosses(Point2::new(u, 1.0), end, start), crosses);
        }
    }

    #[test]
    fn a_counterclockwise_range_ends_at_most_one_turn_above_its_start() {
        use std::f64::consts::{FRAC_PI_2, PI, TAU};
        let center = Point2::new(1.0, 2.0);
        let (right, top) = (Point2::new(3.0, 2.0), Point2::new(1.0, 5.0));
        let (left, below) = (Point2::new(-1.0, 2.0), Point2::new(1.0, 1.0));
        for (from, to, expected) in [
            (right, top, [0.0, FRAC_PI_2]),
            (top, right, [FRAC_PI_2, TAU]),
            (left, below, [PI, 3.0 * FRAC_PI_2]),
            (top, top, [FRAC_PI_2, FRAC_PI_2 + TAU]),
        ] {
            let range = super::ccw_range(center, from, to).unwrap();
            assert_eq!(range.map(crate::scalar::Angle::get), expected);
        }
    }

    #[test]
    fn a_direction_on_the_branch_cut_spans_the_full_turn_with_itself() {
        use std::f64::consts::{PI, TAU};
        let center = Point2::new(0.0, 0.0);
        let range = super::ccw_range(center, Point2::new(-1.0, 0.0), Point2::new(-1.0, -0.0));
        assert_eq!(
            range.map(|range| range.map(crate::scalar::Angle::get)),
            Some([PI, PI + TAU])
        );
    }

    #[test]
    fn numerical_audit_projection_preserves_underflowed_product_ratio() {
        let expected = 1e-200 / 1e-150;
        let actual = super::line_projection_parameter(
            Point2::new(0.0, 0.0),
            Point2::new(1e-150, 0.0),
            Point2::new(1e-200, 0.0),
        )
        .unwrap()
        .get();
        assert!((actual / expected - 1.0).abs() <= 8.0 * f64::EPSILON);
    }

    #[test]
    fn numerical_audit_collinear_interior_point_has_zero_segment_distance() {
        let point = |u, v| FinitePoint2::new(Point2::new(u, v)).unwrap();
        assert_eq!(
            super::point_segment_distance(point(1e-200, 0.0), point(0.0, 0.0), point(1e-150, 0.0)),
            0.0
        );
    }

    #[test]
    fn numerical_audit_closed_segment_contains_interior_point_segment() {
        let point = Point2::new(1e-200, 0.0);
        assert!(super::segments_intersect(
            Point2::new(0.0, 0.0),
            Point2::new(1e-150, 0.0),
            point,
            point,
            0.0,
        ));
    }

    #[test]
    fn numerical_audit_line_intersection_preserves_underflowed_product_ratio() {
        let expected = 1e-200 / 1e-150;
        let actual = super::line_line_parameters(
            Point2::new(0.0, 0.0),
            Point2::new(1e-150, 0.0),
            Point2::new(1e-200, -1e-150),
            Point2::new(1e-200, 1e-150),
        )
        .unwrap()
        .map(FiniteReal::get);
        assert!((actual[0] / expected - 1.0).abs() <= 8.0 * f64::EPSILON);
        assert_eq!(actual[1], 0.5);
    }

    fn line_circle_parameters(
        start: Point2,
        end: Point2,
        center: Point2,
        radius: f64,
    ) -> Option<[f64; 2]> {
        line_circle_intersections(start, end, center, radius)
            .map(|hits| hits.map(|(parameter, _)| parameter.get()))
    }
    #[test]
    fn distant_diagonal_line_preserves_exact_circle_incidence() {
        const RADIUS: f64 = 1e-10;
        for exponent in [-600, 0, 600] {
            let scale = 2.0_f64.powi(exponent);
            let roots = line_circle_parameters(
                Point2::new(1e8 * scale, 3e8 * scale),
                Point2::new((1e8 + 1.0) * scale, (3e8 + 3.0) * scale),
                Point2::new(0.0, 0.0),
                RADIUS * scale,
            )
            .unwrap();
            for root in roots {
                assert!((root + 1e8).abs() <= 2.0 * f64::EPSILON * 1e8);
            }
        }
    }

    #[test]
    fn distant_line_origin_does_not_change_circle_intersections() {
        let center = Point2::new(0.0, 0.0);
        assert!(line_circle_parameters(
            Point2::new(1e8, 2.0),
            Point2::new(1e8 + 1.0, 2.0),
            center,
            1.0
        )
        .is_none());
        let mut roots = line_circle_parameters(
            Point2::new(1e8, 0.0),
            Point2::new(1e8 + 1.0, 0.0),
            center,
            1.0,
        )
        .unwrap();
        roots.sort_by(f64::total_cmp);
        assert_eq!(roots, [-1e8 - 1.0, -1e8 + 1.0]);
        assert_eq!(
            line_circle_parameters(
                Point2::new(1e8, 1.0),
                Point2::new(1e8 + 1.0, 1.0),
                center,
                1.0
            )
            .unwrap(),
            [-1e8; 2]
        );
    }

    #[test]
    fn intersections_preserve_independent_direction_and_position_scales() {
        let mut roots = line_circle_parameters(
            Point2::new(0.0, 0.0),
            Point2::new(1e-200, 0.0),
            Point2::new(0.0, 0.0),
            1.0,
        )
        .unwrap();
        roots.sort_by(f64::total_cmp);
        assert_eq!(roots, [-1e200, 1e200]);
        let points = circle_intersections(
            Point2::new(-1e308, 0.0),
            1e308,
            Point2::new(1e308, 0.0),
            1e308,
        )
        .unwrap();
        assert_eq!(
            points.into_iter().flatten().collect::<Vec<_>>(),
            vec![Point2::new(0.0, 0.0)]
        );
    }

    #[test]
    fn intersections_and_orientation_preserve_scale() {
        for r in [1e-200, 1., 1e200] {
            let a = Point2::new(0., 0.);
            let b = Point2::new(r, 0.);
            let points = circle_intersections(a, r, b, r).unwrap();
            assert_eq!(points.iter().flatten().count(), 2);
            for p in points.into_iter().flatten() {
                assert!((p.u / r - 0.5).abs() <= 4. * f64::EPSILON);
                assert!((p.v.abs() / r - 0.75_f64.sqrt()).abs() <= 4. * f64::EPSILON);
            }
            let mut parameters =
                line_circle_parameters(Point2::new(-2. * r, 0.), Point2::new(2. * r, 0.), a, r)
                    .unwrap();
            parameters.sort_by(f64::total_cmp);
            assert_eq!(parameters, [0.25, 0.75]);
            assert_eq!(
                orientation(a, b, Point2::new(0., r)),
                Some(Ordering::Greater)
            );
            assert_eq!(orientation(a, b, Point2::new(0., -r)), Some(Ordering::Less));
        }
    }

    #[test]
    fn a_tangent_line_states_one_repeated_root_at_every_scale() {
        let center = Point2::new(0.0, 0.0);
        for radius in [1e-150, 1e-4, 1.0, 1e150] {
            assert_eq!(
                line_circle_parameters(
                    Point2::new(-radius, radius),
                    Point2::new(radius, radius),
                    center,
                    radius
                )
                .unwrap(),
                [0.5; 2]
            );
            assert!(line_circle_parameters(
                Point2::new(-radius, 2.0 * radius),
                Point2::new(radius, 2.0 * radius),
                center,
                radius
            )
            .is_none());
        }
        assert_eq!(
            line_circle_parameters(
                Point2::new(1.0, 0.0),
                Point2::new(2.0, 1.0),
                center,
                0.5 * 2.0_f64.sqrt()
            )
            .unwrap(),
            [-0.5; 2]
        );
    }

    fn unit_circles_cut(distance: f64) -> Vec<Point2> {
        circle_intersections(Point2::new(0.0, 0.0), 1.0, Point2::new(distance, 0.0), 1.0)
            .unwrap()
            .into_iter()
            .flatten()
            .map(FinitePoint2::get)
            .collect()
    }

    #[test]
    fn a_radical_line_inside_the_tangency_band_states_one_point() {
        assert_eq!(unit_circles_cut(2.0), vec![Point2::new(1.0, 0.0)]);
        assert_eq!(
            unit_circles_cut(2.0 + 2.0 * f64::EPSILON),
            vec![Point2::new(1.0 + f64::EPSILON, 0.0)]
        );
        assert_eq!(
            unit_circles_cut(2.0 - 2.0 * f64::EPSILON),
            vec![Point2::new(1.0 - f64::EPSILON, 0.0)]
        );
        let secant = unit_circles_cut(2.0 - 64.0 * f64::EPSILON);
        assert_eq!(secant.len(), 2);
        for point in secant {
            assert_eq!(point.u, 1.0 - 32.0 * f64::EPSILON);
            assert!((point.v.abs() - (64.0 * f64::EPSILON).sqrt()).abs() <= 8.0 * f64::EPSILON);
        }
    }

    #[test]
    fn a_radical_line_past_the_tangency_band_states_no_point() {
        assert_eq!(
            unit_circles_cut(2.0 + 32.0 * f64::EPSILON),
            Vec::<Point2>::new()
        );
    }

    #[test]
    fn numerical_seventh_unequal_circles_preserve_the_small_circle() {
        for large in [1.0e20, 1.0e200, 1.0e300] {
            for reversed in [false, true] {
                let small_center = Point2::new(0.0, 0.0);
                let large_center = Point2::new(large, 0.0);
                let points = if reversed {
                    circle_intersections(large_center, large, small_center, 1.0)
                } else {
                    circle_intersections(small_center, 1.0, large_center, large)
                }
                .unwrap();
                assert_eq!(points.iter().flatten().count(), 2);
                for point in points.into_iter().flatten() {
                    assert!((point.u * large - 0.5).abs() <= 8.0 * f64::EPSILON);
                    assert!((point.v.abs() - 1.0).abs() <= 8.0 * f64::EPSILON);
                }
            }
        }
    }

    #[test]
    fn numerical_0922b_line_circle_points_preserve_distant_origin() {
        for extent in [1.0, 1e4, 1e8, 1e200] {
            let hits = line_circle_intersections(
                Point2::new(-extent, 0.),
                Point2::new(extent, 0.),
                Point2::new(0., 0.),
                0.001,
            )
            .unwrap();
            assert_eq!(
                hits.map(|(_, point)| point),
                [Point2::new(-0.001, 0.), Point2::new(0.001, 0.)]
            );
            assert!(line_circle_intersections(
                Point2::new(-extent, 0.002),
                Point2::new(extent, 0.002),
                Point2::new(0., 0.),
                0.001
            )
            .is_none());
        }
        for radius in [0.0001, 0.001, 1.0, 1e200] {
            for (start, end, expected) in [
                (
                    Point2::new(-radius, radius),
                    Point2::new(radius, radius),
                    Point2::new(0., radius),
                ),
                (
                    Point2::new(radius, -radius),
                    Point2::new(radius, radius),
                    Point2::new(radius, 0.),
                ),
            ] {
                let hits =
                    line_circle_intersections(start, end, Point2::new(0., 0.), radius).unwrap();
                assert_eq!(hits.map(|(_, point)| point), [expected; 2]);
            }
        }
    }

    #[test]
    fn a_line_touches_a_circle_from_either_side_within_the_contact() {
        let touch = |height: f64| {
            super::line_circle_touch(
                Point2::new(-3.0, height),
                Point2::new(1.0, height),
                Point2::new(0.0, 0.0),
                2.0,
                1e-3,
            )
        };
        for height in [2.0 - 5e-4, 2.0, 2.0 + 5e-4] {
            let (parameter, point) = touch(height).expect("contact");
            assert!((parameter.get() - 0.75).abs() <= 1e-15);
            assert_eq!(point.get(), Point2::new(0.0, height));
        }
        assert_eq!(touch(2.0 - 2e-3), None);
        assert_eq!(touch(2.0 + 2e-3), None);
    }

    #[test]
    fn circles_touch_midway_between_them_from_outside_and_inside() {
        const GAP: f64 = 5e-4;
        let touch = |first_radius: f64, distance: f64, second_radius: f64| {
            super::circle_touch(
                Point2::new(1.0, -2.0),
                first_radius,
                Point2::new(1.0, -2.0 + distance),
                second_radius,
                1e-3,
            )
            .map(|point| point.get().v + 2.0)
        };
        for (first, distance, second, expected) in [
            (3.0, 5.0 + GAP, 2.0, 3.0 + 0.5 * GAP),
            (3.0, 5.0 - GAP, 2.0, 3.0 - 0.5 * GAP),
            (3.0, 1.0 - GAP, 2.0, 3.0 - 0.5 * GAP),
            (2.0, 1.0 - GAP, 3.0, -2.0 - 0.5 * GAP),
            (3.0, 0.01 - GAP, 2.99, 3.0 - 0.5 * GAP),
        ] {
            let along = touch(first, distance, second).expect("contact");
            assert!((along - expected).abs() <= 1e-14, "{along} {expected}");
        }
        assert_eq!(touch(3.0, 5.0 + 4.0 * GAP, 2.0), None);
        assert_eq!(touch(3.0, 3.0, 2.0), None);
        assert_eq!(touch(3.0, 1e-3, 3.0), None);
        assert_eq!(touch(1.0, 1e200, 1e200), None);
    }

    #[test]
    fn lines_cross_only_past_the_least_sine() {
        let crossing = |rise: f64, sine: f64| {
            super::line_crossing(
                Point2::new(0.0, 0.0),
                Point2::new(2.0, 0.0),
                Point2::new(1.0, 0.0),
                Point2::new(2.0, rise),
                sine,
            )
            .map(FinitePoint2::get)
        };
        assert_eq!(crossing(1e-6, 1e-7), Some(Point2::new(1.0, 0.0)));
        assert_eq!(crossing(1e-6, 1e-5), None);
        assert_eq!(crossing(0.0, 0.0), None);
    }

    #[test]
    fn numerical_audit_segment_distance_keeps_near_endpoint_offsets() {
        use super::point_segment_distance;
        let point = |u, v| FinitePoint2::new(Point2::new(u, v)).unwrap();
        for length in [1e-200, 1., 1e200] {
            assert_eq!(
                point_segment_distance(point(length * 0.5, 0.), point(0., 0.), point(length, 0.)),
                0.
            );
        }
        assert_eq!(
            point_segment_distance(point(-0.001, 0.), point(-1., 0.), point(1., 0.)),
            0.
        );
        let a = point(-1e20, 0.);
        let b = point(0., 0.);
        assert_eq!(point_segment_distance(point(-0.001, 0.), a, b), 0.);
        assert_eq!(point_segment_distance(point(0.001, 0.), a, b), 0.001);
    }
    #[test]
    fn numerical_audit_polygon_area_keeps_translation_and_orientation() {
        for offset in [0., 1e8] {
            let mut raw =
                [[0., 0.], [1., 0.], [1., 1.], [0., 1.]].map(|p| [offset + p[0], offset + p[1]]);
            assert_eq!(
                super::polygon_area_twice(&raw).map(FiniteReal::get),
                Some(2.)
            );
            let mut p = raw.map(Point2::from);
            assert_eq!(super::polygon_area_twice(&p).map(FiniteReal::get), Some(2.));
            raw.reverse();
            p.reverse();
            assert_eq!(
                super::polygon_area_twice(&raw).map(FiniteReal::get),
                Some(-2.)
            );
            assert_eq!(
                super::polygon_area_twice(&p).map(FiniteReal::get),
                Some(-2.)
            );
        }
    }

    #[test]
    fn fast_polygon_area_twice_matches_exact_signed_sum() {
        let cases: Vec<Vec<Point2>> = vec![
            vec![
                Point2::new(0.0, 0.0),
                Point2::new(3.25, -1.5),
                Point2::new(2.75, 4.125),
                Point2::new(-1.0, 2.5),
            ],
            vec![
                Point2::new(1e7, 1e7),
                Point2::new(1e7 + 1.0, 1e7),
                Point2::new(1e7 + 1.0, 1e7 + 1.0),
                Point2::new(1e7, 1e7 + 1.0),
            ],
            vec![
                Point2::new(0.0, 0.0),
                Point2::new(1.0, 1.0),
                Point2::new(2.0, 2.0),
            ],
        ];
        for poly in &cases {
            let mut exact = super::ExactSignedSum::default();
            for (i, &cur) in poly.iter().enumerate() {
                let next = poly[(i + 1) % poly.len()];
                exact.add_product(cur.u, next.v);
                exact.add_product(-next.u, cur.v);
            }
            let expected = exact.finite_sum();
            assert_eq!(super::polygon_area_twice(poly), expected);
        }
    }

    #[test]
    fn holes_nest_once_checks_disjointness_and_single_level_nesting() {
        let square = |x0: f64, y0: f64, x1: f64, y1: f64| {
            vec![
                Point2::new(x0, y0),
                Point2::new(x1, y0),
                Point2::new(x1, y1),
                Point2::new(x0, y1),
            ]
        };
        let outer = square(0.0, 0.0, 10.0, 10.0);
        let hole = square(1.0, 1.0, 8.0, 8.0);
        let island = square(2.0, 2.0, 4.0, 4.0);
        let disjoint = square(20.0, 0.0, 22.0, 2.0);
        assert!(super::holes_nest_once(
            &[outer.clone(), hole.clone()],
            0,
            1e-10
        ));
        assert!(!super::holes_nest_once(
            &[outer.clone(), disjoint],
            0,
            1e-10
        ));
        assert!(!super::holes_nest_once(&[outer, hole, island], 0, 1e-10));
    }

    #[test]
    fn encloses_periodic_and_align_handle_helical_multi_period_loops() {
        const TAU: f64 = std::f64::consts::TAU;
        let ribbon = vec![
            Point2::new(0.0, 0.0),
            Point2::new(2.0, 0.0),
            Point2::new(7.0, 5.0),
            Point2::new(5.0, 5.0),
        ];
        let hole = vec![
            Point2::new(0.2, 0.05),
            Point2::new(0.4, 0.05),
            Point2::new(0.4, 0.15),
            Point2::new(0.2, 0.15),
        ];
        assert_eq!(
            super::encloses_periodic(&ribbon, [0.2, 0.1], [Some(TAU), None]),
            Ok(true)
        );
        assert_eq!(
            super::encloses_periodic(&ribbon, [0.2 + 3.0 * TAU, 0.1], [Some(TAU), None]),
            Ok(true)
        );
        assert_eq!(
            super::encloses_periodic(&ribbon, [0.2, 3.0], [Some(TAU), None]),
            Ok(false)
        );
        let mut polygons = vec![ribbon, hole];
        super::align_polygons_periodic(&mut polygons, 0, [Some(TAU), None]).unwrap();
        assert!(super::holes_nest_once(&polygons, 0, 1e-10));
    }

    #[test]
    fn find_periodic_lift_caps_combined_doubly_periodic_pairs() {
        let span = [Point2::new(0.0, 0.0), Point2::new(400.0, 400.0)];
        let result =
            super::find_periodic_lift(span, Point2::new(0.5, 0.5), [Some(1.0), Some(1.0)], |_| {
                false
            });
        assert_eq!(result, Err(crate::math::period::LiftError::Exhausted));
    }

    #[test]
    fn line_circle_contacts_checks_touch_before_crossings() {
        let center = Point2::new(0.0, 0.0);
        let radius = 1.0;
        let contact = 1.0e-9;
        for y in [radius + 1.0e-12, radius - 1.0e-12] {
            let found = super::line_circle_contacts(
                Point2::new(-2.0, y),
                Point2::new(2.0, y),
                center,
                radius,
                contact,
            );
            assert!(
                matches!(found, super::LineCircleContacts::Touch(_, _)),
                "expected Touch at y={y}, got {found:?}"
            );
        }
        let secant = super::line_circle_contacts(
            Point2::new(-2.0, radius - 1.0e-6),
            Point2::new(2.0, radius - 1.0e-6),
            center,
            radius,
            contact,
        );
        assert!(matches!(secant, super::LineCircleContacts::Crossings(_)));
        let miss = super::line_circle_contacts(
            Point2::new(-2.0, radius + 1.0e-6),
            Point2::new(2.0, radius + 1.0e-6),
            center,
            radius,
            contact,
        );
        assert_eq!(miss, super::LineCircleContacts::None);
    }
}
