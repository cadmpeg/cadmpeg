// SPDX-License-Identifier: Apache-2.0
//! What the stored copies of a circular pattern show of its axis
//! (`docs/formats/sldprt.md` §2, §5).

use std::collections::HashMap;

use cadmpeg_ir::design::construction::AxisValue;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::{FaceId, ShellId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::Face;
use cadmpeg_parasolid::xt::emitted::carrier::LINEAR_RESOLUTION_MM;

use crate::brep::attrib::NativeIdentity;

#[cfg(test)]
mod tests;

/// The `FACE_ID_2001` codes of a circular-pattern copy hop, each with the
/// number of its own words: the instance, then a zero word for code `124`.
pub(super) const COPY_HOPS: [(u32, usize); 2] = [(52, 1), (124, 2)];

/// The words of a hop before its own words: the code, the producer, the
/// stamp and a zero word.
pub(super) const HOP_HEAD: usize = 4;

/// The word of a hop head that names the feature that made the face.
pub(super) const HOP_PRODUCER: usize = 1;

/// The word of a hop head that is zero.
pub(super) const HOP_ZERO: usize = 3;

/// How far a line may turn from the axis and still count as parallel to it.
const EPS_PARALLEL_SINE: f64 = 1e-6;

/// The least sine between a plane's normal and the axis for which a turn
/// about the axis moves the plane.
const MIN_PLANE_SINE: f64 = 1e-3;

/// Whether the copies of the circular pattern whose source id is `source`
/// contradict `axis`: copies test it, and the copies of no seed face stand
/// about it. A copy is a face whose list in `wrapped` starts with a copy hop
/// of the pattern; the copies of one seed face in one shell carry the same
/// list after the hop, and the seed face carries that list alone, in
/// `wrapped` or in `identities`. A turn about the axis keeps the distance of each face's
/// surface from the axis, so the copies of one seed face stand about the
/// axis where their distances agree within the linear resolution.
pub(super) fn contradicted(
    axis: &AxisValue,
    source: u32,
    wrapped: &[NativeIdentity<FaceId>],
    identities: &[NativeIdentity<FaceId>],
    faces: &[Face],
    surfaces: &[Surface],
) -> bool {
    let geometry = surfaces
        .iter()
        .filter_map(|surface| match &surface.geometry {
            SurfaceGeometry::Solved(solved) => Some((&surface.id, solved)),
            SurfaceGeometry::Procedural { cache, .. } => Some((&surface.id, cache.as_ref()?)),
        })
        .collect::<HashMap<_, _>>();
    let surface_of = faces
        .iter()
        .filter_map(|face| Some((&face.id, *geometry.get(&face.surface)?)))
        .collect::<HashMap<_, _>>();
    let shell_of = faces
        .iter()
        .map(|face| (&face.id, &face.shell))
        .collect::<HashMap<_, _>>();
    let mut groups = HashMap::<(&[u32], &ShellId), Vec<&FaceId>>::new();
    for identity in wrapped {
        if let (Some(seed), Some(shell)) = (
            copied(&identity.values, source),
            shell_of.get(&identity.target),
        ) {
            groups
                .entry((seed, *shell))
                .or_default()
                .push(&identity.target);
        }
    }
    let seeds = identities
        .iter()
        .chain(wrapped)
        .filter_map(|identity| {
            let key = (identity.values.as_slice(), *shell_of.get(&identity.target)?);
            groups.contains_key(&key).then_some((key, &identity.target))
        })
        .collect::<Vec<_>>();
    for (key, face) in seeds {
        if let Some(group) = groups.get_mut(&key) {
            group.push(face);
        }
    }
    let point = axis.origin.get();
    let direction = *axis.direction.as_raw();
    let mut tested = false;
    for members in groups.values_mut() {
        members.sort_unstable();
        members.dedup();
        let Some(distances) = members
            .iter()
            .map(|face| distance(surface_of.get(face)?, point, direction))
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        if distances.len() < 2 || !distances.iter().any(|(_, moves)| *moves) {
            continue;
        }
        tested = true;
        let (low, high) = distances.iter().fold(
            (f64::INFINITY, f64::NEG_INFINITY),
            |(low, high), (at, _)| (low.min(*at), high.max(*at)),
        );
        if high - low <= LINEAR_RESOLUTION_MM {
            return false;
        }
    }
    tested
}

/// The list of the seed face of a copy whose stored list `values` starts
/// with a copy hop of the pattern `source`.
fn copied(values: &[u32], source: u32) -> Option<&[u32]> {
    let (_, own) = COPY_HOPS
        .iter()
        .find(|(code, _)| values.first() == Some(code))?;
    let (head, seed) = values.split_at_checked(HOP_HEAD + own)?;
    (head[HOP_PRODUCER] == source && head[HOP_ZERO] == 0 && head[HOP_HEAD] > 0 && !seed.is_empty())
        .then_some(seed)
}

/// The distance of `surface` from the line through `point` along the unit
/// `direction`, which a turn about that line keeps, and whether such a turn
/// moves the surface. `None` for a surface with no such distance.
fn distance(
    surface: &SolvedSurfaceGeometry,
    point: Point3,
    direction: Vector3,
) -> Option<(f64, bool)> {
    match surface {
        SolvedSurfaceGeometry::Plane(plane) => {
            let normal = *plane.frame().axis().as_raw();
            let at = normal.dot(point.vector_from(plane.origin().get())).abs();
            Some((at, normal.cross(direction).norm() >= MIN_PLANE_SINE))
        }
        SolvedSurfaceGeometry::Cylinder(cylinder) => {
            let at = line_distance(
                point,
                direction,
                cylinder.origin().get(),
                *cylinder.frame().axis().as_raw(),
            );
            Some((at, at > LINEAR_RESOLUTION_MM))
        }
        SolvedSurfaceGeometry::Cone(cone) => {
            let at = line_distance(
                point,
                direction,
                cone.origin().get(),
                *cone.frame().axis().as_raw(),
            );
            Some((at, at > LINEAR_RESOLUTION_MM))
        }
        SolvedSurfaceGeometry::Sphere(sphere) => {
            let at = point_distance(point, direction, sphere.center().get());
            Some((at, at > LINEAR_RESOLUTION_MM))
        }
        SolvedSurfaceGeometry::Torus(torus) => {
            let at = point_distance(point, direction, torus.center().get());
            Some((at, at > LINEAR_RESOLUTION_MM))
        }
        _ => None,
    }
}

/// The distance of `other` from the line through `point` along the unit
/// `direction`.
fn point_distance(point: Point3, direction: Vector3, other: Point3) -> f64 {
    let offset = other.vector_from(point);
    offset.cross(direction).norm()
}

/// The distance between the line through `point` along the unit `direction`
/// and the line through `origin` along the unit `axis`.
fn line_distance(point: Point3, direction: Vector3, origin: Point3, axis: Vector3) -> f64 {
    let normal = direction.cross(axis);
    let sine = normal.norm();
    if sine < EPS_PARALLEL_SINE {
        return point_distance(point, direction, origin);
    }
    origin.vector_from(point).dot(normal).abs() / sine
}
