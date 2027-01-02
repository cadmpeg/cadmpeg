// SPDX-License-Identifier: Apache-2.0
//! `[f64; 3]` storage facade over [`cadmpeg_ir::math::Vector3`].

use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::transform::Transform;

/// The relative difference within which two statements of one radius agree.
pub(crate) const EPS_RADIUS_AGREEMENT: f64 = 1.0e-9;

const EPS_NEAR_ZERO: f64 = 1.0e-12;

pub(crate) fn local_system_lanes(slots: [f64; 12]) -> [[f64; 3]; 4] {
    let [ax, ay, az, bx, by, bz, cx, cy, cz, ox, oy, oz] = slots;
    [[ax, ay, az], [bx, by, bz], [cx, cy, cz], [ox, oy, oz]]
}

/// The three columns of the row-major matrix of a `local_sys`, then its origin.
pub(crate) fn local_system_columns(slots: [f64; 12]) -> [[f64; 3]; 4] {
    let [[ax, ay, az], [bx, by, bz], [cx, cy, cz], origin] = local_system_lanes(slots);
    [[ax, bx, cx], [ay, by, cy], [az, bz, cz], origin]
}

/// The map of a `local_sys` whose slots hold a row-major matrix and then the
/// origin.
pub(crate) fn local_system_transform(slots: [f64; 12]) -> Option<Transform> {
    let [x, y, z, [ox, oy, oz]] = local_system_lanes(slots);
    let row = |[a, b, c]: [f64; 3], origin| [a, b, c, origin];
    Transform::affine([row(x, ox), row(y, oy), row(z, oz)])
}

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

pub(crate) fn unit_length(direction: UnitVector3) -> [f64; 3] {
    <[f64; 3]>::from(*direction.to_unit_length().as_raw())
}

pub(crate) fn normalize(vector: [f64; 3]) -> Option<[f64; 3]> {
    unit_direction(vector).map(|unit| (*unit.as_raw()).into())
}

pub(crate) fn unit_direction(vector: [f64; 3]) -> Option<UnitVector3> {
    normalize_with_length(vector).map(|(unit, _)| unit)
}

pub(crate) fn normalize_with_length(vector: [f64; 3]) -> Option<(UnitVector3, f64)> {
    let (direction, length) = UnitVector3::normalized_with_length(Vector3::from(vector))?;
    (length.get() > EPS_NEAR_ZERO).then_some((direction, length.get()))
}
