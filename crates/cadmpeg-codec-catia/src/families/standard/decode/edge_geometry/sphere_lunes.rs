// SPDX-License-Identifier: Apache-2.0
//! The meridian between two faces of one sphere, from the boxes of the faces.

use std::f64::consts::{PI, TAU};

use cadmpeg_ir::geometry::analytic::CircleCurve;
use cadmpeg_ir::geometry::{derive_reference_direction, SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::units::{FinitePoint3, OrthonormalFrame3, UnitVector3};

use crate::families::standard::records::StandardFaceBounds;

use super::arc_bounds::source_roundoff;
use super::{SPHERE_CENTER_COINCIDENCE_TOLERANCE, SPHERE_SECTION_ENDPOINT_TOLERANCE};

/// Largest distance, in millimetres, between equal meridians at the equator. The
/// azimuth of a meridian at an extremum of a box has the square root of the
/// error of the box.
const MERIDIAN_MM: f64 = 5.0e-3;
/// Smallest part of a coordinate axis in the plane of the equator that states
/// an azimuth.
const EQUATORIAL_PART: f64 = 1.0e-6;

/// The sphere of the two faces with its poles at the vertices.
struct Lunes {
    center: Point3,
    radius: f64,
    /// The direction of the first vertex and the two axes of the azimuth.
    pole: Vector3,
    across: [Vector3; 2],
}

/// The half of `circle` from the first pole to the second one that two faces of
/// one sphere have in common. Its parameters are `[0, π]`.
///
/// The stored circle has the center and the radius of the sphere, so its plane
/// is free about the poles. Each face lies between two meridians. Its box gives
/// both when only one pair of meridians has that box.
pub(in crate::families::standard::decode) fn common_meridian(
    circle: (FinitePoint3, PositiveLength),
    surfaces: [Option<&SurfaceGeometry>; 2],
    bounds: &[Option<StandardFaceBounds>; 2],
    ends: [Point3; 2],
) -> Option<CircleCurve> {
    let (admitted_center, admitted_radius) = circle;
    let (center, radius) = (admitted_center.get(), admitted_radius.get());
    for surface in surfaces {
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere)) = surface? else {
            return None;
        };
        if center.distance(sphere.center().get()) > SPHERE_CENTER_COINCIDENCE_TOLERANCE
            || (radius - sphere.radius().abs().get()).abs() > SPHERE_CENTER_COINCIDENCE_TOLERANCE
        {
            return None;
        }
    }
    let arms = ends.map(|end| end.vector_from(center));
    if arms
        .iter()
        .any(|arm| (arm.norm() - radius).abs() > SPHERE_SECTION_ENDPOINT_TOLERANCE)
        || (arms[0] + arms[1]).norm() > SPHERE_SECTION_ENDPOINT_TOLERANCE
    {
        return None;
    }
    let pole = *UnitVector3::new(arms[0].unit()?)?.as_raw();
    let reference = derive_reference_direction(pole);
    let lunes = Lunes {
        center,
        radius,
        pole,
        across: [reference, pole.cross(reference)],
    };
    let [first, second] = bounds.map(|bounds| bounds.and_then(|bounds| lunes.interval(&bounds)));
    let (first, second) = (first?, second?);
    let joins = [[first[1], second[0]], [second[1], first[0]]].map(|[end, start]| {
        lunes
            .equal(end, start)
            .then(|| end + 0.5 * turn_between(end, start))
    });
    let ([Some(azimuth), None] | [None, Some(azimuth)]) = joins else {
        return None;
    };
    let equator = lunes.across[0].scale(azimuth.cos()) + lunes.across[1].scale(azimuth.sin());
    let frame = OrthonormalFrame3::new(pole.cross(equator), pole)?;
    Some(CircleCurve::new(admitted_center, frame, admitted_radius))
}

/// The turn in `[-π, π)` from one azimuth to another.
fn turn_between(from: f64, to: f64) -> f64 {
    (to - from + PI).rem_euclid(TAU) - PI
}

impl Lunes {
    fn equal(&self, left: f64, right: f64) -> bool {
        turn_between(left, right).abs() * self.radius <= MERIDIAN_MM
    }

    /// Per coordinate: the center, the part of the pole, the greatest part of
    /// the equator, and the azimuth of that part.
    fn coordinates(&self) -> [[f64; 4]; 3] {
        let [x, y] = self.across;
        [
            [self.center.x, self.pole.x, x.x, y.x],
            [self.center.y, self.pole.y, x.y, y.y],
            [self.center.z, self.pole.z, x.z, y.z],
        ]
        .map(|[center, pole, x, y]| [center, pole, x.hypot(y), y.atan2(x)])
    }

    /// The azimuths of the start and the end of the only lune with this box.
    fn interval(&self, bounds: &StandardFaceBounds) -> Option<[f64; 2]> {
        let mut meridians = Vec::new();
        for (index, [center, pole, part, phase]) in self.coordinates().into_iter().enumerate() {
            if part < EQUATORIAL_PART {
                continue;
            }
            let allowance = self.allowance(bounds, index) / self.radius;
            let middle = bounds.aabb_center[index].get() - center;
            let half = bounds.aabb_half_extents[index].get();
            for (reach, phase) in [(middle + half, phase), (half - middle, phase + PI)] {
                // The poles alone give a reach of `pole`, and no azimuth.
                let reach = reach / self.radius;
                if reach <= pole.abs() + allowance {
                    continue;
                }
                let cosine = (reach * reach - pole * pole).sqrt() / part;
                let turn = if cosine >= 1.0 - allowance {
                    0.0
                } else {
                    cosine.acos()
                };
                meridians.extend([phase - turn, phase + turn]);
            }
        }
        let mut found = None::<[f64; 2]>;
        for &start in &meridians {
            for &end in &meridians {
                if self.equal(start, end) || !self.has_box(start, end, bounds) {
                    continue;
                }
                match found {
                    None => found = Some([start, end]),
                    Some(known) if self.equal(known[0], start) && self.equal(known[1], end) => {}
                    Some(_) => return None,
                }
            }
        }
        found
    }

    fn allowance(&self, bounds: &StandardFaceBounds, index: usize) -> f64 {
        let center = bounds.aabb_center[index].get();
        source_roundoff([center, bounds.aabb_half_extents[index].get(), self.radius])
    }

    /// Whether the lune from `start` to `end` has the box `bounds`.
    fn has_box(&self, start: f64, end: f64, bounds: &StandardFaceBounds) -> bool {
        let sweep = (end - start).rem_euclid(TAU);
        self.coordinates()
            .into_iter()
            .enumerate()
            .all(|(index, [center, pole, part, phase])| {
                let allowance = self.allowance(bounds, index);
                let middle = bounds.aabb_center[index].get() - center;
                let half = bounds.aabb_half_extents[index].get();
                [(middle + half, phase), (half - middle, phase + PI)]
                    .into_iter()
                    .all(|(stated, phase)| {
                        let equator = if (phase - start).rem_euclid(TAU) <= sweep {
                            part
                        } else {
                            part * (start - phase).cos().max((end - phase).cos())
                        };
                        let reach = self.radius * pole.hypot(equator.max(0.0));
                        (reach - stated).abs() <= allowance
                    })
            })
    }
}

#[cfg(test)]
mod tests;
