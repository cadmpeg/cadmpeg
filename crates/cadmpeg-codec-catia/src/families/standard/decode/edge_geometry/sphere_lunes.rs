// SPDX-License-Identifier: Apache-2.0
//! The meridian between two faces of one sphere, from the boxes of the faces.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::f64::consts::{PI, TAU};

use cadmpeg_ir::geometry::analytic::CircleCurve;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::reference::derive_reference_direction;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::scalar::{FinitePoint3, OrthonormalFrame3, UnitVector3};

use crate::families::standard::records::StandardFaceBounds;

use super::arc_bounds::source_roundoff;
use super::{SPHERE_CENTER_COINCIDENCE_TOLERANCE, SPHERE_SECTION_ENDPOINT_TOLERANCE};

const MERIDIAN_MM: f64 = 5.0e-3;
const EQUATORIAL_PART: f64 = 1.0e-6;

struct Lunes {
    center: Point3,
    radius: f64,
    pole: Vector3,
    across: [Vector3; 2],
}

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
    let arm_sum = Vector3::new(
        arms[0].x + arms[1].x,
        arms[0].y + arms[1].y,
        arms[0].z + arms[1].z,
    );
    if arms
        .iter()
        .any(|arm| (arm.norm() - radius).abs() > SPHERE_SECTION_ENDPOINT_TOLERANCE)
        || arm_sum.norm() > SPHERE_SECTION_ENDPOINT_TOLERANCE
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
    let along_x = lunes.across[0].scale(azimuth.cos());
    let along_y = lunes.across[1].scale(azimuth.sin());
    let equator = Vector3::new(
        along_x.x + along_y.x,
        along_x.y + along_y.y,
        along_x.z + along_y.z,
    );
    let frame = OrthonormalFrame3::new(pole.cross(equator), pole)?;
    Some(CircleCurve::new(admitted_center, frame, admitted_radius))
}

fn turn_between(from: f64, to: f64) -> f64 {
    f64::rem_euclid(to - from + PI, TAU) - PI
}

impl Lunes {
    fn equal(&self, left: f64, right: f64) -> bool {
        turn_between(left, right).abs() * self.radius <= MERIDIAN_MM
    }

    fn coordinates(&self) -> [[f64; 4]; 3] {
        let [x, y] = self.across;
        [
            [self.center.x, self.pole.x, x.x, y.x],
            [self.center.y, self.pole.y, x.y, y.y],
            [self.center.z, self.pole.z, x.z, y.z],
        ]
        .map(|[center, pole, x, y]| [center, pole, x.hypot(y), y.atan2(x)])
    }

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

    fn has_box(&self, start: f64, end: f64, bounds: &StandardFaceBounds) -> bool {
        let sweep = f64::rem_euclid(end - start, TAU);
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
                        let equator = if f64::rem_euclid(phase - start, TAU) <= sweep {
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
