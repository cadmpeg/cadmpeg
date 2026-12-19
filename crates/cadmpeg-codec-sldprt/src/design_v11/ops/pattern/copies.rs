// SPDX-License-Identifier: Apache-2.0
//! What the stored copies of a circular pattern show of its axis
//! (`docs/formats/sldprt.md` §2, §5).

use std::collections::HashMap;

use cadmpeg_ir::design::construction::AxisValue;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::{FaceId, ShellId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::Face;
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};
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

/// The groups of copies of the circular pattern whose source id is `source`,
/// each with its seed face, and the solved surface of each face. A copy is a
/// face whose list in `wrapped` starts with a copy hop of the pattern; the
/// copies of one seed face in one shell carry the same list after the hop,
/// and the seed face carries that list alone, in `wrapped` or in
/// `identities`.
struct Groups<'a> {
    members: Vec<Vec<&'a FaceId>>,
    surface_of: HashMap<&'a FaceId, &'a SolvedSurfaceGeometry>,
    /// The instance that the copy hop of each copy names.
    instance_of: HashMap<&'a FaceId, u32>,
}

impl<'a> Groups<'a> {
    fn new(
        source: u32,
        wrapped: &'a [NativeIdentity<FaceId>],
        identities: &'a [NativeIdentity<FaceId>],
        faces: &'a [Face],
        surfaces: &'a [Surface],
    ) -> Self {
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
        let mut instance_of = HashMap::new();
        for identity in wrapped {
            if let (Some(seed), Some(shell)) = (
                copied(&identity.values, source),
                shell_of.get(&identity.target),
            ) {
                instance_of.insert(&identity.target, identity.values[HOP_HEAD]);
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
        let mut members = groups.into_values().collect::<Vec<_>>();
        for group in &mut members {
            group.sort_unstable();
            group.dedup();
        }
        members.sort_unstable();
        Self {
            members,
            surface_of,
            instance_of,
        }
    }
}

/// Whether the copies of the circular pattern whose source id is `source`
/// contradict `axis`: copies test it, and the copies of no seed face stand
/// about it. A turn about the axis keeps the distance of each face's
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
    let groups = Groups::new(source, wrapped, identities, faces, surfaces);
    let point = axis.origin.get();
    let direction = *axis.direction.as_raw();
    let mut tested = false;
    for members in &groups.members {
        let Some(distances) = members
            .iter()
            .map(|face| distance(groups.surface_of.get(face)?, point, direction))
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

/// The axis along the direction of `axis` about which the copies of the
/// circular pattern whose source id is `source` stand, where they contradict
/// `axis`. A group whose faces are cylinders, cones or tori with axes
/// parallel to the direction, or spheres, places the axis where the axis
/// points or centres of its faces, seen along the direction, lie on one
/// circle of at least three distinct points within the linear resolution:
/// the axis runs through the circle's centre. Groups that place the axis
/// agree within the linear resolution, and the copies hold the placed axis.
pub(super) fn placed_axis(
    axis: &AxisValue,
    source: u32,
    wrapped: &[NativeIdentity<FaceId>],
    identities: &[NativeIdentity<FaceId>],
    faces: &[Face],
    surfaces: &[Surface],
) -> Option<AxisValue> {
    let groups = Groups::new(source, wrapped, identities, faces, surfaces);
    let origin = axis.origin.get();
    let direction = *axis.direction.as_raw();
    let mut placed: Option<Point3> = None;
    for members in &groups.members {
        let Some(centres) = members
            .iter()
            .map(|face| centre(groups.surface_of.get(face)?, direction))
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        let Some(point) = circle_centre(&centres, origin, direction) else {
            continue;
        };
        match placed {
            Some(earlier) if earlier.distance(point) > LINEAR_RESOLUTION_MM => return None,
            Some(_) => {}
            None => placed = Some(point),
        }
    }
    let placed = AxisValue {
        origin: FinitePoint3::new(placed?)?,
        direction: axis.direction,
    };
    (!contradicted(&placed, source, wrapped, identities, faces, surfaces)).then_some(placed)
}

/// The axis about which the copies of the circular pattern whose source id
/// is `source` stand, for a pattern whose objects state no axis. A group
/// whose faces are cylinders, cones or tori with parallel axes places it
/// where their axis points, seen along that direction, are at least three
/// distinct points on one circle within the linear resolution: the axis runs
/// along that direction through the circle's centre, directed so that a
/// right-hand turn about it carries the seed face towards the copy of least
/// instance. Groups that place the axis agree, and the copies hold it.
pub(super) fn unstated_axis(
    source: u32,
    wrapped: &[NativeIdentity<FaceId>],
    identities: &[NativeIdentity<FaceId>],
    faces: &[Face],
    surfaces: &[Surface],
) -> Option<AxisValue> {
    let groups = Groups::new(source, wrapped, identities, faces, surfaces);
    let mut found: Option<(Point3, Vector3)> = None;
    for members in &groups.members {
        let Some(lines) = members
            .iter()
            .map(|face| axis_line(groups.surface_of.get(face)?))
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        let Some(&(start, along)) = lines.first() else {
            continue;
        };
        if lines
            .iter()
            .any(|(_, axis)| axis.cross(along).norm() >= EPS_PARALLEL_SINE)
        {
            continue;
        }
        let points = lines.iter().map(|(point, _)| *point).collect::<Vec<_>>();
        let Some(centre) = circle_centre(&points, start, along) else {
            continue;
        };
        let Some(direction) = turn_sense(&groups, members, &lines, centre, along) else {
            continue;
        };
        match found {
            Some((point, earlier))
                if earlier.dot(direction) < 1.0 - EPS_PARALLEL_SINE
                    || point_distance(point, earlier, centre) > LINEAR_RESOLUTION_MM =>
            {
                return None;
            }
            Some(_) => {}
            None => found = Some((centre, direction)),
        }
    }
    let (point, direction) = found?;
    let axis = AxisValue {
        origin: FinitePoint3::new(point)?,
        direction: UnitVector3::normalized(direction)?,
    };
    (!contradicted(&axis, source, wrapped, identities, faces, surfaces)).then_some(axis)
}

/// The axis point and unit axis direction of a cylinder, cone or torus.
fn axis_line(surface: &SolvedSurfaceGeometry) -> Option<(Point3, Vector3)> {
    match surface {
        SolvedSurfaceGeometry::Cylinder(cylinder) => {
            Some((cylinder.origin().get(), *cylinder.frame().axis().as_raw()))
        }
        SolvedSurfaceGeometry::Cone(cone) => {
            Some((cone.origin().get(), *cone.frame().axis().as_raw()))
        }
        SolvedSurfaceGeometry::Torus(torus) => {
            Some((torus.center().get(), *torus.frame().axis().as_raw()))
        }
        _ => None,
    }
}

/// `along` or its opposite: the direction about which a right-hand turn
/// carries the seed face of the group `members`, whose faces have the axis
/// points `lines`, towards its copy of least instance about the line through
/// `centre`. `None` where the group holds no seed face or no copy, or where
/// the two lie opposite each other.
fn turn_sense(
    groups: &Groups<'_>,
    members: &[&FaceId],
    lines: &[(Point3, Vector3)],
    centre: Point3,
    along: Vector3,
) -> Option<Vector3> {
    let seed = members
        .iter()
        .position(|face| !groups.instance_of.contains_key(face))?;
    let copy = members
        .iter()
        .enumerate()
        .filter_map(|(at, face)| Some((*groups.instance_of.get(face)?, at)))
        .min()
        .map(|(_, at)| at)?;
    let from = lines[seed].0.vector_from(centre);
    let to = lines[copy].0.vector_from(centre);
    let sine = from.cross(to).dot(along);
    if sine.abs() <= LINEAR_RESOLUTION_MM * LINEAR_RESOLUTION_MM {
        return None;
    }
    Some(if sine > 0.0 { along } else { along.scale(-1.0) })
}

/// The point that a turn about a line along the unit `direction` carries
/// around that line: the axis point of a cylinder, cone or torus whose axis
/// is parallel to the direction, or the centre of a sphere.
fn centre(surface: &SolvedSurfaceGeometry, direction: Vector3) -> Option<Point3> {
    let parallel = |axis: Vector3| axis.cross(direction).norm() < EPS_PARALLEL_SINE;
    match surface {
        SolvedSurfaceGeometry::Cylinder(cylinder) => {
            parallel(*cylinder.frame().axis().as_raw()).then(|| cylinder.origin().get())
        }
        SolvedSurfaceGeometry::Cone(cone) => {
            parallel(*cone.frame().axis().as_raw()).then(|| cone.origin().get())
        }
        SolvedSurfaceGeometry::Torus(torus) => {
            parallel(*torus.frame().axis().as_raw()).then(|| torus.center().get())
        }
        SolvedSurfaceGeometry::Sphere(sphere) => Some(sphere.center().get()),
        _ => None,
    }
}

/// The centre of the circle that `points`, seen along the unit `direction`,
/// lie on, as the point of the line through that centre nearest `origin`:
/// where at least three of them are distinct and each lies on the circle
/// within the linear resolution.
fn circle_centre(points: &[Point3], origin: Point3, direction: Vector3) -> Option<Point3> {
    let first = if direction.x.abs() < 0.9 {
        Vector3::new(1.0, 0.0, 0.0)
    } else {
        Vector3::new(0.0, 1.0, 0.0)
    };
    let u = first.cross(direction).unit()?;
    let v = direction.cross(u);
    let mut planar: Vec<(f64, f64)> = Vec::new();
    for point in points {
        let offset = point.vector_from(origin);
        let at = (offset.dot(u), offset.dot(v));
        if planar
            .iter()
            .all(|seen| (seen.0 - at.0).hypot(seen.1 - at.1) > LINEAR_RESOLUTION_MM)
        {
            planar.push(at);
        }
    }
    if planar.len() < 3 {
        return None;
    }
    let (centre_u, centre_v, radius) = fit_circle(&planar)?;
    if radius <= LINEAR_RESOLUTION_MM
        || planar.iter().any(|(a, b)| {
            ((a - centre_u).hypot(b - centre_v) - radius).abs() > LINEAR_RESOLUTION_MM
        })
    {
        return None;
    }
    Some(origin.translated(u, centre_u).translated(v, centre_v))
}

/// The least-squares circle `(u, v, radius)` through the planar points: the
/// solution of `2 u x + 2 v y + c = x² + y²` with `radius² = c + u² + v²`.
fn fit_circle(points: &[(f64, f64)]) -> Option<(f64, f64, f64)> {
    let mut normal = [[0.0; 3]; 3];
    let mut right = [0.0; 3];
    for &(x, y) in points {
        let row = [2.0 * x, 2.0 * y, 1.0];
        let value = x * x + y * y;
        for i in 0..3 {
            for j in 0..3 {
                normal[i][j] += row[i] * row[j];
            }
            right[i] += row[i] * value;
        }
    }
    let det = |m: [[f64; 3]; 3]| {
        m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
            - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
    };
    let whole = det(normal);
    if !whole.is_finite() || whole.abs() <= f64::MIN_POSITIVE {
        return None;
    }
    let solve = |column: usize| {
        let mut m = normal;
        for (row, value) in m.iter_mut().zip(right) {
            row[column] = value;
        }
        det(m) / whole
    };
    let (u, v, c) = (solve(0), solve(1), solve(2));
    let squared = c + u * u + v * v;
    (squared.is_finite() && squared > 0.0).then(|| (u, v, squared.sqrt()))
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
