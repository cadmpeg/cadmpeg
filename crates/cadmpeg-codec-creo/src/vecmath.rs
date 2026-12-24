// SPDX-License-Identifier: Apache-2.0
//! `[f64; 3]` storage facade over [`cadmpeg_ir::math::Vector3`].

use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::units::UnitVector3;

const EPS_NEAR_ZERO: f64 = 1.0e-12;

/// The four row-major vectors of a twelve-slot `[4][3]` local system: the two
/// stored directions, the stored axis, and the origin.
pub(crate) fn local_system_lanes(slots: [f64; 12]) -> [[f64; 3]; 4] {
    let [ax, ay, az, bx, by, bz, cx, cy, cz, ox, oy, oz] = slots;
    [[ax, ay, az], [bx, by, bz], [cx, cy, cz], [ox, oy, oz]]
}

/// Componentwise agreement within `tolerance`, relative to the largest
/// magnitude of the two points.
pub(crate) fn points_agree_within<const N: usize>(
    first: [f64; N],
    second: [f64; N],
    tolerance: f64,
) -> bool {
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

pub(crate) fn dot(left: [f64; 3], right: [f64; 3]) -> f64 {
    Vector3::from(left).dot(Vector3::from(right))
}

pub(crate) fn add(left: [f64; 3], right: [f64; 3]) -> [f64; 3] {
    <[f64; 3]>::from(Vector3::from(left) + Vector3::from(right))
}

pub(crate) fn sub(left: [f64; 3], right: [f64; 3]) -> [f64; 3] {
    <[f64; 3]>::from(Vector3::from(left) - Vector3::from(right))
}

pub(crate) fn cross(left: [f64; 3], right: [f64; 3]) -> [f64; 3] {
    <[f64; 3]>::from(Vector3::from(left).cross(Vector3::from(right)))
}

pub(crate) fn scale(vector: [f64; 3], factor: f64) -> [f64; 3] {
    <[f64; 3]>::from(Vector3::from(vector).scale(factor))
}

/// The components of an admitted direction divided by its length. This is the
/// arithmetic of [`normalize`]; an admitted direction's length is within `1e-9`
/// of one, so there is no degenerate length to refuse.
pub(crate) fn unit_length(direction: UnitVector3) -> [f64; 3] {
    <[f64; 3]>::from(*direction.to_unit_length().as_raw())
}

pub(crate) fn normalize(vector: [f64; 3]) -> Option<[f64; 3]> {
    unit_direction(vector).map(|unit| (*unit.as_raw()).into())
}

/// The admitted direction of a stored vector that [`normalize`] accepts.
pub(crate) fn unit_direction(vector: [f64; 3]) -> Option<UnitVector3> {
    normalize_with_length(vector).map(|(unit, _)| unit)
}

pub(crate) fn normalize_with_length(vector: [f64; 3]) -> Option<(UnitVector3, f64)> {
    let (direction, length) = UnitVector3::normalized_with_length(Vector3::from(vector))?;
    (length.get() > EPS_NEAR_ZERO).then_some((direction, length.get()))
}
