// SPDX-License-Identifier: Apache-2.0
//! The options of a mesh that shows a body.

use std::collections::BTreeSet;

use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::ids::{BodyId, CurveId};
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector, OrthonormalFrame3, UnitVector3};

use crate::Options;

/// The chord of a mesh per length of the diagonal of its body.
const CHORD_RATIO: f64 = 2e-3;

/// The least chord, in linear tolerances of the document.
const MIN_CHORD_TOLERANCES: f64 = 10.0;

/// The greatest angle between the normals of neighboring facets, in radians.
const MESH_ANGLE: f64 = 0.3;

/// The greatest count of vertices of a face.
const MESH_MAX_VERTICES: usize = 4096;

fn grow_ring(
    center: Point3,
    frame: &OrthonormalFrame3,
    major: f64,
    minor: f64,
    grow: &mut dyn FnMut(Point3),
) {
    let u = frame.reference().as_raw();
    let w = frame.axis().as_raw();
    let [vx, vy, vz] = cadmpeg_ir::math::array::cross([w.x, w.y, w.z], [u.x, u.y, u.z]);
    for su in [-major, major] {
        for sv in [-minor, minor] {
            grow(Point3::new(
                center.x + su * u.x + sv * vx,
                center.y + su * u.y + sv * vy,
                center.z + su * u.z + sv * vz,
            ));
        }
    }
}

fn grow_carrier(
    geometry: &SolvedSurfaceGeometry,
    vertices: &[Point3],
    grow: &mut dyn FnMut(Point3),
) {
    let axial = |origin: Point3, frame: &OrthonormalFrame3| -> [f64; 2] {
        let axis = frame.axis().as_raw();
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for vertex in vertices {
            let h = (vertex.x - origin.x) * axis.x
                + (vertex.y - origin.y) * axis.y
                + (vertex.z - origin.z) * axis.z;
            lo = lo.min(h);
            hi = hi.max(h);
        }
        if lo <= hi {
            [lo, hi]
        } else {
            [0.0, 0.0]
        }
    };
    let shifted = |origin: Point3, frame: &OrthonormalFrame3, h: f64| {
        let axis = frame.axis().as_raw();
        Point3::new(
            origin.x + h * axis.x,
            origin.y + h * axis.y,
            origin.z + h * axis.z,
        )
    };
    match geometry {
        SolvedSurfaceGeometry::Nurbs(nurbs) => {
            for pole in nurbs.poles() {
                grow(pole.get());
            }
        }
        SolvedSurfaceGeometry::Sphere(sphere) => {
            let center = sphere.center().get();
            let radius = sphere.radius().get().abs();
            grow(Point3::new(
                center.x - radius,
                center.y - radius,
                center.z - radius,
            ));
            grow(Point3::new(
                center.x + radius,
                center.y + radius,
                center.z + radius,
            ));
        }
        SolvedSurfaceGeometry::Cylinder(cylinder) => {
            let origin = cylinder.origin().get();
            let frame = cylinder.frame();
            let radius = cylinder.radius().get().abs();
            for h in axial(origin, frame) {
                grow_ring(shifted(origin, frame, h), frame, radius, radius, grow);
            }
        }
        SolvedSurfaceGeometry::Cone(cone) => {
            let origin = cone.origin().get();
            let frame = cone.frame();
            let slope = cone.half_angle().get().portable_tan();
            let ratio = cone.ratio().get();
            for h in axial(origin, frame) {
                let radius = (cone.radius().get() + h * slope).abs();
                grow_ring(
                    shifted(origin, frame, h),
                    frame,
                    radius,
                    radius * ratio,
                    grow,
                );
            }
        }
        SolvedSurfaceGeometry::Torus(torus) => {
            let center = torus.center().get();
            let frame = torus.frame();
            let minor = torus.minor_radius().get().abs();
            let outer = torus.major_radius().get() + minor;
            for h in [-minor, minor] {
                grow_ring(shifted(center, frame, h), frame, outer, outer, grow);
            }
        }
        SolvedSurfaceGeometry::Transformed(placed) => {
            let transform = placed.transform();
            // The basis takes its extent along its axis from the vertices, so
            // it takes them in its own space.
            let local: Vec<Point3> = transform.try_inverse_affine().map_or_else(
                |_| Vec::new(),
                |inverse| {
                    vertices
                        .iter()
                        .filter_map(|&vertex| inverse.apply_point(vertex))
                        .map(FinitePoint3::get)
                        .collect()
                },
            );
            grow_carrier(placed.basis(), &local, &mut |point| {
                if let Some(mapped) = transform.apply_point(point) {
                    grow(mapped.get());
                }
            });
        }
        _ => {}
    }
}

/// How deeply composite curves are followed into their segments.
// resource-cap: MAX_COMPOSITE_NESTING = 2
const MAX_COMPOSITE_NESTING: u8 = 16;

/// Grows the bounds by the points of a conic over `range`, or by the whole
/// conic where no range or a turn or more is stated.
fn grow_conic(
    center: Point3,
    frame: &OrthonormalFrame3,
    [major, minor]: [f64; 2],
    range: Option<[f64; 2]>,
    grow: &mut dyn FnMut(Point3),
) {
    let Some([start, end]) = range.filter(|[start, end]| end - start < std::f64::consts::TAU)
    else {
        grow_ring(center, frame, major, minor, grow);
        return;
    };
    let at = |angle: f64| {
        let (sin, cos) = angle.portable_sin_cos();
        [major * cos, minor * sin]
    };
    grow_plane_curve(center, frame, [start, end], at, grow);
}

/// Grows the bounds by points at even steps over a range of a curve, which
/// `at` states along the reference of `frame` and across it.
fn grow_plane_curve(
    origin: Point3,
    frame: &OrthonormalFrame3,
    [start, end]: [f64; 2],
    at: impl Fn(f64) -> [f64; 2],
    grow: &mut dyn FnMut(Point3),
) {
    let u = frame.reference().as_raw();
    let w = frame.axis().as_raw();
    let [vx, vy, vz] = cadmpeg_ir::math::array::cross([w.x, w.y, w.z], [u.x, u.y, u.z]);
    for step in 0..=8_u8 {
        let [along, across] = at(start + (end - start) * f64::from(step) / 8.0);
        grow(Point3::new(
            origin.x + along * u.x + across * vx,
            origin.y + along * u.y + across * vy,
            origin.z + along * u.z + across * vz,
        ));
    }
}

/// `seen` holds the segments already followed, so each one counts once.
fn grow_curve<'a>(
    index: &ModelIndex<'a>,
    geometry: &'a SolvedCurveGeometry,
    range: Option<[f64; 2]>,
    nesting: u8,
    seen: &mut BTreeSet<&'a CurveId>,
    grow: &mut dyn FnMut(Point3),
) {
    match geometry {
        SolvedCurveGeometry::Nurbs(nurbs) => {
            for point in nurbs.control_points() {
                grow(point.get());
            }
        }
        SolvedCurveGeometry::Circle(circle) => {
            let radius = circle.radius().get().abs();
            grow_conic(
                circle.center().get(),
                circle.frame(),
                [radius, radius],
                range,
                grow,
            );
        }
        SolvedCurveGeometry::Ellipse(ellipse) => {
            grow_conic(
                ellipse.center().get(),
                ellipse.frame(),
                [
                    ellipse.major_radius().get().abs(),
                    ellipse.minor_radius().get().abs(),
                ],
                range,
                grow,
            );
        }
        SolvedCurveGeometry::Transformed(placed) => {
            let transform = placed.transform();
            grow_curve(index, placed.basis(), range, nesting, seen, &mut |point| {
                if let Some(mapped) = transform.apply_point(point) {
                    grow(mapped.get());
                }
            });
        }
        // Without a range a parabola and a hyperbola are unbounded.
        SolvedCurveGeometry::Parabola(parabola) => {
            if let Some(range) = range {
                let focal = parabola.focal_distance().magnitude().get();
                let at = |t: f64| [focal * t * t, 2.0 * focal * t];
                grow_plane_curve(parabola.vertex().get(), parabola.frame(), range, at, grow);
            }
        }
        SolvedCurveGeometry::Hyperbola(hyperbola) => {
            if let Some(range) = range {
                let major = hyperbola.major_radius().get();
                let minor = hyperbola.minor_radius().get();
                let at = |t: f64| [major * t.portable_cosh(), minor * t.portable_sinh()];
                grow_plane_curve(hyperbola.center().get(), hyperbola.frame(), range, at, grow);
            }
        }
        SolvedCurveGeometry::Polyline(polyline) => {
            for point in polyline.points() {
                grow(point.get());
            }
        }
        SolvedCurveGeometry::Composite { segments, .. } => {
            let Some(nesting) = nesting.checked_sub(1) else {
                return;
            };
            for segment in segments {
                if !seen.insert(&segment.curve) {
                    continue;
                }
                let child = index
                    .curves(segment.curve.as_str(), StandardIndex)
                    .and_then(|curve| curve.geometry.solved());
                if let Some(child) = child {
                    grow_curve(index, child, None, nesting, seen, grow);
                }
            }
        }
        _ => {}
    }
}

/// The lowest and the highest height of `points` over `origin` along `axis`.
fn heights<'p>(
    points: impl IntoIterator<Item = &'p Point3>,
    origin: Point3,
    axis: UnitVector3,
) -> Option<[f64; 2]> {
    points
        .into_iter()
        .fold(None, |range: Option<[f64; 2]>, point| {
            let height = point.vector_from(origin).dot(*axis.as_raw());
            let [low, high] = range.unwrap_or([height; 2]);
            Some([low.min(height), high.max(height)])
        })
}

/// Grows the bounds by the whole turn of `profile` and `vertices` about an axis.
fn grow_revolved(
    profile: &[Point3],
    origin: Point3,
    axis: UnitVector3,
    vertices: &[Point3],
    grow: &mut dyn FnMut(Point3),
) {
    let Some(frame) = OrthonormalFrame3::from_units(axis, axis.derived_reference()) else {
        return;
    };
    let points = || profile.iter().chain(vertices);
    let radius = points().fold(0.0_f64, |radius, point| {
        radius.max(axis.perpendicular_part(point.vector_from(origin)).norm())
    });
    for height in heights(points(), origin, axis).into_iter().flatten() {
        let center = origin.translated(*axis.as_raw(), height);
        grow_ring(center, &frame, radius, radius, grow);
    }
}

/// Grows the bounds by a swept or revolved surface without a solved carrier:
/// its directrix, moved as far as the vertices of the face reach.
fn grow_procedural(
    index: &ModelIndex<'_>,
    surface_id: &str,
    vertices: &[Point3],
    grow: &mut impl FnMut(Point3),
) {
    let query = StandardIndex;
    let profile = |directrix: &CurveId| {
        let mut points = Vec::new();
        if let Some(curve) = index.curves(directrix.as_str(), query) {
            if let Some(solved) = curve.geometry.solved() {
                grow_curve(
                    index,
                    solved,
                    None,
                    MAX_COMPOSITE_NESTING,
                    &mut BTreeSet::new(),
                    &mut |point| points.push(point),
                );
            }
        }
        points
    };
    let Some(procedural) = index.procedural_surface_for_surface(surface_id, query) else {
        return;
    };
    let (profile, direction) = match procedural.definition() {
        ProceduralSurfaceDefinition::LinearSweep(sweep) => {
            (profile(sweep.directrix()), sweep.direction().get())
        }
        ProceduralSurfaceDefinition::Extrusion(extrusion) => {
            (profile(extrusion.directrix()), extrusion.direction().get())
        }
        ProceduralSurfaceDefinition::AxisRevolution(revolution) => {
            grow_revolved(
                &profile(revolution.directrix()),
                revolution.axis_origin().get(),
                revolution.axis_direction(),
                vertices,
                grow,
            );
            return;
        }
        ProceduralSurfaceDefinition::Revolution(revolution) => {
            grow_revolved(
                &profile(revolution.directrix()),
                revolution.axis_origin().get(),
                revolution.axis_direction(),
                vertices,
                grow,
            );
            return;
        }
        _ => return,
    };
    let Some(axis) = UnitVector3::normalized(direction) else {
        return;
    };
    let origin = Point3::new(0.0, 0.0, 0.0);
    let Some([low, high]) = heights(&profile, origin, axis) else {
        return;
    };
    let [bottom, top] = heights(vertices, origin, axis).unwrap_or([low, high]);
    for point in &profile {
        for offset in [bottom - low, top - high] {
            grow(point.translated(*axis.as_raw(), offset));
        }
    }
}

/// The options of a mesh that shows `body`: its chord is a share of the size of
/// the body, so that a small part is as smooth as a large one.
#[must_use]
pub fn display_options(index: &ModelIndex<'_>, body: &BodyId) -> Options {
    let query = StandardIndex;
    let mut low = [f64::INFINITY; 3];
    let mut high = [f64::NEG_INFINITY; 3];
    let mut grow = |position: Point3| {
        for (axis, value) in [position.x, position.y, position.z].into_iter().enumerate() {
            low[axis] = low[axis].min(value);
            high[axis] = high[axis].max(value);
        }
    };
    let lists = index.child_lists();
    let mut face_vertices = Vec::new();
    for face in lists.stated_body_faces(body) {
        face_vertices.clear();
        let edges = face
            .loops
            .stated()
            .filter_map(|loop_id| index.loops(loop_id.as_str(), query))
            .flat_map(|loop_| loop_.coedges().iter())
            .filter_map(|coedge| index.coedges(coedge.as_str(), query))
            .filter_map(|coedge| index.edges(coedge.edge.as_str(), query));
        for edge in edges {
            for vertex in edge.vertices() {
                if let Some(point) = index
                    .vertices(vertex.as_str(), query)
                    .and_then(|vertex| index.points(vertex.point.as_str(), query))
                {
                    let position = point.position().get();
                    grow(position);
                    face_vertices.push(position);
                }
            }
            // The vertices of a curved edge do not span its width.
            let curve = edge
                .carrier
                .curve()
                .and_then(|curve| index.curves(curve.as_str(), query))
                .and_then(|curve| curve.geometry.solved());
            if let Some(curve) = curve {
                let range = edge.carrier.param_range().map(FiniteVector::get);
                grow_curve(
                    index,
                    curve,
                    range,
                    MAX_COMPOSITE_NESTING,
                    &mut BTreeSet::new(),
                    &mut grow,
                );
            }
        }
        match index
            .surfaces(face.surface.as_str(), query)
            .and_then(|surface| surface.geometry.solved())
        {
            Some(geometry) => grow_carrier(geometry, &face_vertices, &mut grow),
            None => grow_procedural(index, face.surface.as_str(), &face_vertices, &mut grow),
        }
    }
    let diagonal = (0..3)
        .map(|axis| (high[axis] - low[axis]).powi(2))
        .sum::<f64>()
        .sqrt();
    let tolerance = index.ir().tolerances.linear.get();
    let chord = if diagonal.is_finite() && diagonal > 0.0 {
        (diagonal * CHORD_RATIO).max(tolerance * MIN_CHORD_TOLERANCES)
    } else {
        Options::default().chord
    };
    Options {
        chord,
        angle: MESH_ANGLE,
        pcurve_tolerance: None,
        max_vertices: MESH_MAX_VERTICES,
    }
}
