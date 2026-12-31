// SPDX-License-Identifier: Apache-2.0
//! The inverse of a surface that a circle arc sweeps along a spine, such as
//! the surface of a rolling-ball blend.
//!
//! The first parameter runs along the spine. The second is 0 at the start of
//! the arc and 1 at its end.

use super::foot::nearest_starts;
use super::normal_pair::NormalPair;
use crate::math::period::nearest_turn;
use crate::math::Vector3;
use std::f64::consts::TAU;

/// Places of a grid from which a search starts, the nearest first. The nearest
/// place of a coarse grid can lie on another fold of the surface.
const GRID_STARTS: usize = 4;

/// The section parameter at `angle` from the start of an arc that turns by
/// `sweep`, on the turn nearest to the parameter `near`.
#[must_use]
pub fn section_turn(angle: f64, sweep: f64, near: f64) -> f64 {
    nearest_turn(angle, near * sweep, TAU) / sweep
}

/// The unit radius of a circle section that has turned from `start` toward
/// `across`, a unit radius normal to it, by the angle of which `sine` and
/// `cosine` are given, and the derivative of that radius with respect to the
/// angle.
#[must_use]
pub fn turned_radius(start: Vector3, across: Vector3, (sine, cosine): (f64, f64)) -> [Vector3; 2] {
    [
        super::vector_sum(&[(cosine, start), (sine, across)]),
        super::vector_sum(&[(-sine, start), (cosine, across)]),
    ]
}

/// The first parameters that `admit` gives for a start: `seed`, then the place
/// in the section of the nearest spine point, then the nearest places of a
/// `grid` with their distances.
///
/// # Errors
///
/// Returns the first error of a closure.
pub fn canal_parameters<G: IntoIterator<Item = (f64, [f64; 2])>, E>(
    seed: Option<[f64; 2]>,
    section: impl FnOnce() -> Result<Option<[f64; 2]>, E>,
    grid: impl FnOnce() -> Result<G, E>,
    mut admit: impl FnMut([f64; 2]) -> Result<Option<[f64; 2]>, E>,
) -> Result<Option<[f64; 2]>, E> {
    if let Some(found) = seed.map(&mut admit).transpose()?.flatten() {
        return Ok(Some(found));
    }
    if let Some(found) = section()?.map(&mut admit).transpose()?.flatten() {
        return Ok(Some(found));
    }
    for start in nearest_starts(grid()?, GRID_STARTS) {
        if let Some(found) = admit(start)? {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

/// A symmetric matrix that acts on a vector.
pub type Rows = [Vector3; 3];

fn apply(rows: &Rows, vector: Vector3) -> Vector3 {
    Vector3::new(
        rows[0].dot(vector),
        rows[1].dot(vector),
        rows[2].dot(vector),
    )
}

/// The derivative of the foot of a point on a surface along the point.
/// `reach` runs from the point to the foot, where the surface has the partials
/// `[S_u, S_v]` and `[S_uu, S_uv, S_vv]`. `None` where the foot is not a strict
/// minimum of the distance.
#[inline]
#[must_use]
pub fn surface_follow(
    reach: Vector3,
    [su, sv]: [Vector3; 2],
    second: [Vector3; 3],
) -> Option<Rows> {
    // The foot conditions `(S − C)·S_u = (S − C)·S_v = 0` differentiated:
    // `J·d(u, v) = [S_u, S_v]ᵀ·dC`.
    let along_reach = |bend: Vector3| {
        if bend.x == 0.0 && bend.y == 0.0 && bend.z == 0.0 {
            0.0
        } else {
            reach.dot(bend)
        }
    };
    let j = [
        su.dot(su) + along_reach(second[0]),
        su.dot(sv) + along_reach(second[1]),
        sv.dot(sv) + along_reach(second[2]),
    ];
    let det = j[0] * j[2] - j[1] * j[1];
    if !det.is_finite() || det <= 0.0 {
        return None;
    }
    let (c0, c1, c2) = (j[2] / det, -j[1] / det, j[0] / det);
    let row = |su_r: f64, sv_r: f64| {
        let s0 = c0 * su_r;
        let s1 = c1 * su_r;
        let s2 = c1 * sv_r;
        let s3 = c2 * sv_r;
        let x = (((0.0 + su.x * s0) + sv.x * s1) + su.x * s2) + sv.x * s3;
        let y = (((0.0 + su.y * s0) + sv.y * s1) + su.y * s2) + sv.y * s3;
        let z = (((0.0 + su.z * s0) + sv.z * s1) + su.z * s2) + sv.z * s3;
        Vector3::new(x, y, z)
    };
    Some([row(su.x, sv.x), row(su.y, sv.y), row(su.z, sv.z)])
}

/// The derivative of the foot of a point on a curve along the point, as
/// [`surface_follow`] gives it for a surface.
#[must_use]
pub fn curve_follow(reach: Vector3, tangent: Vector3, bend: Vector3) -> Option<Rows> {
    // The foot condition `(Q(τ) − C)·Q'(τ) = 0` differentiated.
    let stiffness = tangent.dot(tangent) + reach.dot(bend);
    if !stiffness.is_finite() || stiffness <= 0.0 {
        return None;
    }
    let inv = 1.0 / stiffness;
    Some([
        tangent.scale(inv * tangent.x),
        tangent.scale(inv * tangent.y),
        tangent.scale(inv * tangent.z),
    ])
}

/// The Hessian `(I − dP/dC − n·nᵀ) / d` of the distance `d` from a point to a
/// surface or a curve: `follow` is the derivative of the foot and `normal` the
/// unit direction from the foot to the point.
#[inline]
#[must_use]
pub fn distance_hessian(follow: Rows, normal: Vector3, inv_distance: f64) -> Rows {
    let (nx, ny, nz) = (normal.x, normal.y, normal.z);
    let [f0, f1, f2] = follow;
    [
        Vector3::new(
            (1.0 + -f0.x) + nx * -nx,
            (0.0 + -f0.y) + ny * -nx,
            (0.0 + -f0.z) + nz * -nx,
        )
        .scale(inv_distance),
        Vector3::new(
            (0.0 + -f1.x) + nx * -ny,
            (1.0 + -f1.y) + ny * -ny,
            (0.0 + -f1.z) + nz * -ny,
        )
        .scale(inv_distance),
        Vector3::new(
            (0.0 + -f2.x) + nx * -nz,
            (0.0 + -f2.y) + ny * -nz,
            (1.0 + -f2.z) + nz * -nz,
        )
        .scale(inv_distance),
    ]
}

/// The gradient of the section-plane condition `offset·axis = 0`, where `axis`
/// is `scale` times the cross product of the contact directions and turns with
/// them.
#[must_use]
pub fn plane_row(
    offset: Vector3,
    axis: Vector3,
    scale: f64,
    contacts: &NormalPair,
    hessians: &[Rows; 2],
) -> Vector3 {
    let [g0, g1] = contacts.normals();
    let lever = (offset - axis.scale(offset.dot(axis))).scale(scale);
    axis + apply(&hessians[0], g1.cross(lever)) + apply(&hessians[1], lever.cross(g0))
}

/// The derivatives of a rolling-ball section along its spine.
#[derive(Debug, Clone, Copy)]
pub struct SectionRates {
    /// Rate of the ball centre.
    pub centre: Vector3,
    /// Rates of the unit directions from the contacts to the centre.
    pub normals: [Vector3; 2],
    /// Rate of the cross product of those directions.
    pub cross: Vector3,
}

/// The derivatives of the section whose centre is `offset` from its spine
/// point, in the plane across the unit vector `axis`. The spine point moves at
/// `anchor_rate`. `None` where the contact directions are parallel.
#[must_use]
pub fn section_rates(
    contacts: &NormalPair,
    hessians: &[Rows; 2],
    offset: Vector3,
    axis: Vector3,
    anchor_rate: Vector3,
) -> Option<SectionRates> {
    let cross = contacts.cross();
    let length = cross.norm();
    if !length.is_finite() || length <= 0.0 {
        return None;
    }
    let sign = if cross.dot(axis) < 0.0 { -1.0 } else { 1.0 };
    let row = plane_row(offset, axis, sign / length, contacts, hessians);
    let centre = contacts
        .step(row, [0.0, 0.0, anchor_rate.dot(axis)], f64::MIN_POSITIVE)?
        .iter()
        .fold(Vector3::new(0.0, 0.0, 0.0), |sum, (scale, direction)| {
            sum + direction.scale(*scale)
        });
    if !centre.is_finite() {
        return None;
    }
    let normals = [apply(&hessians[0], centre), apply(&hessians[1], centre)];
    let [g0, g1] = contacts.normals();
    Some(SectionRates {
        centre,
        normals,
        cross: normals[0].cross(g1) + g0.cross(normals[1]),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::convert::Infallible;

    #[test]
    fn a_section_turn_is_the_one_nearest_to_the_arc() {
        let sweep = 3.0;
        for (angle, parameter) in [(1.5, 0.5), (-0.6, -0.2), (3.3 - TAU, 1.1)] {
            for sign in [1.0, -1.0] {
                let found = section_turn(sign * angle, sign * sweep, 0.5);
                assert!((found - parameter).abs() < 1.0e-12, "{found}");
            }
        }
    }

    #[test]
    fn a_search_leaves_the_fold_of_the_nearest_grid_place() {
        let grid = [(3.0, [3.0, 0.0]), (1.0, [1.0, 0.0]), (2.0, [2.0, 0.0])];
        let found = canal_parameters(
            Some([9.0, 0.0]),
            || Ok::<_, Infallible>(Some([8.0, 0.0])),
            || Ok(grid),
            |start| Ok((start[0] < 3.0 && start[0] > 1.0).then_some(start)),
        );
        assert_eq!(found, Ok(Some([2.0, 0.0])));
    }
}
