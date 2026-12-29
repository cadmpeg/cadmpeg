// SPDX-License-Identifier: Apache-2.0
//! Arithmetic on points and directions held as coordinate arrays.

/// The cross product from plain componentwise products, without the
/// cancellation recovery of [`Vector3::cross`](super::Vector3::cross).
#[inline]
#[must_use]
pub fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// The componentwise sum.
#[inline]
#[must_use]
pub fn add<const N: usize>(a: [f64; N], b: [f64; N]) -> [f64; N] {
    std::array::from_fn(|index| a[index] + b[index])
}

/// The vector from `b` to `a`.
#[inline]
#[must_use]
pub fn sub<const N: usize>(a: [f64; N], b: [f64; N]) -> [f64; N] {
    std::array::from_fn(|index| a[index] - b[index])
}

/// Each component of `a` times `factor`.
#[inline]
#[must_use]
pub fn scale<const N: usize>(a: [f64; N], factor: f64) -> [f64; N] {
    a.map(|value| value * factor)
}

/// The dot product from plain products.
#[inline]
#[must_use]
pub fn dot<const N: usize>(a: [f64; N], b: [f64; N]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// The length from the plain sum of squares.
#[inline]
#[must_use]
pub fn norm<const N: usize>(a: [f64; N]) -> f64 {
    dot(a, a).sqrt()
}

/// The distance between two points.
#[inline]
#[must_use]
pub fn distance<const N: usize>(a: [f64; N], b: [f64; N]) -> f64 {
    norm(sub(a, b))
}

/// The distance from `point` to the segment between `start` and `end`.
///
/// For 3D points this delegates to [`Point3::segment_distance`](super::Point3::segment_distance),
/// preserving [`Vector3::dot`](super::Vector3::dot), [`Point3::translated`](super::Point3::translated),
/// and [`Point3::distance`](super::Point3::distance) (`portable_hypot`).
#[must_use]
pub fn segment_distance<const N: usize>(point: [f64; N], start: [f64; N], end: [f64; N]) -> f64 {
    if N == 3 {
        let to_point = |coords: [f64; N]| super::Point3::new(coords[0], coords[1], coords[2]);
        return to_point(point).segment_distance(to_point(start), to_point(end));
    }
    let along = sub(end, start);
    let length = dot(along, along);
    let foot = if length > 0.0 && length.is_finite() {
        let part = (dot(sub(point, start), along) / length).clamp(0.0, 1.0);
        std::array::from_fn(|index| part.mul_add(along[index], start[index]))
    } else {
        start
    };
    sub(point, foot)
        .into_iter()
        .fold(0.0_f64, super::portable::Portable::portable_hypot)
}

#[cfg(test)]
mod tests {
    use super::segment_distance;

    #[test]
    fn a_segment_is_as_far_as_its_nearest_point() {
        let (start, end) = ([0.0, 0.0, 0.0], [4.0, 0.0, 0.0]);
        for (point, expected) in [
            ([2.0, 3.0, 4.0], 5.0),
            ([-3.0, 4.0, 0.0], 5.0),
            ([7.0, 0.0, 4.0], 5.0),
        ] {
            assert!((segment_distance(point, start, end) - expected).abs() < 1.0e-12);
        }
        assert!((segment_distance([0.0, 3.0, 4.0], start, start) - 5.0).abs() < 1.0e-12);
    }

    #[test]
    fn segment_distance_preserves_tiny_coordinates_and_matches_point3() {
        let tiny = segment_distance([1.0e-200, 1.0e-200, 0.0], [0.0; 3], [1.0e-200, 0.0, 0.0]);
        let expected = (2.0_f64).sqrt() * 1.0e-200;
        assert!(
            (tiny - expected).abs() <= 1.0e-215,
            "tiny={tiny:e} expected={expected:e}"
        );
        let p = super::super::Point3::new(1.3, 2.7, 3.1);
        let a = super::super::Point3::new(0.1, 0.2, 0.3);
        let b = super::super::Point3::new(4.9, 5.3, 6.1);
        assert_eq!(
            segment_distance([p.x, p.y, p.z], [a.x, a.y, a.z], [b.x, b.y, b.z]),
            p.segment_distance(a, b)
        );
        assert_eq!(p.segment_distance(a, b), 0.962_554_448_031_425_8);
    }
}
