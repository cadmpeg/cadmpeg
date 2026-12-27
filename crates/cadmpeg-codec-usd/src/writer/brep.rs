// SPDX-License-Identifier: Apache-2.0
//! The mesh of a B-rep body with no tessellation of its own.

use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::tessellation::{Tessellation, TessellationMesh};
use cadmpeg_ir::topology::Body;

use cadmpeg_tessellate::{FaceBatch, FaceMesh, Refusal};

pub(super) type FaceMeshes = std::collections::BTreeMap<FaceId, Result<FaceMesh, Refusal>>;

const CHORD_RATIO: f64 = 2e-3;
const MIN_CHORD_TOLERANCES: f64 = 10.0;
const MESH_ANGLE: f64 = 0.3;
const MESH_MAX_VERTICES: usize = 4096;
const MESHES_PER_WORKER: usize = 8;

fn grow_ring(
    center: Point3,
    frame: &cadmpeg_ir::units::OrthonormalFrame3,
    major: f64,
    minor: f64,
    grow: &mut impl FnMut(Point3),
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
    grow: &mut impl FnMut(Point3),
) {
    let axial = |origin: Point3, frame: &cadmpeg_ir::units::OrthonormalFrame3| -> [f64; 2] {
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
    let shifted = |origin: Point3, frame: &cadmpeg_ir::units::OrthonormalFrame3, h: f64| {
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
            use cadmpeg_ir::math::portable::Portable;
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
        _ => {}
    }
}

fn grow_curve(geometry: &SolvedCurveGeometry, grow: &mut impl FnMut(Point3)) {
    match geometry {
        SolvedCurveGeometry::Nurbs(nurbs) => {
            for point in nurbs.control_points() {
                grow(point.get());
            }
        }
        SolvedCurveGeometry::Circle(circle) => {
            let radius = circle.radius().get().abs();
            grow_ring(circle.center().get(), circle.frame(), radius, radius, grow);
        }
        SolvedCurveGeometry::Ellipse(ellipse) => {
            grow_ring(
                ellipse.center().get(),
                ellipse.frame(),
                ellipse.major_radius().get().abs(),
                ellipse.minor_radius().get().abs(),
                grow,
            );
        }
        SolvedCurveGeometry::Transformed(placed) => {
            let transform = placed.transform();
            grow_curve(placed.basis(), &mut |point| {
                if let Some(mapped) = transform.apply_point(point) {
                    grow(mapped.get());
                }
            });
        }
        _ => {}
    }
}

fn grow_procedural(
    index: &ModelIndex<'_>,
    surface_id: &str,
    vertices: &[Point3],
    grow: &mut impl FnMut(Point3),
) {
    let query = StandardIndex;
    let Some(procedural) = index.procedural_surface_for_surface(surface_id, query) else {
        return;
    };
    let (directrix, extrusion, revolution) = match procedural.definition() {
        ProceduralSurfaceDefinition::LinearSweep(sweep) => {
            (sweep.directrix(), Some(sweep.direction().get()), None)
        }
        ProceduralSurfaceDefinition::Extrusion(extrusion) => (
            extrusion.directrix(),
            Some(extrusion.direction().get()),
            None,
        ),
        ProceduralSurfaceDefinition::AxisRevolution(revolution) => (
            revolution.directrix(),
            None,
            Some((revolution.axis_origin().get(), revolution.axis_direction())),
        ),
        _ => return,
    };
    let Some(curve) = index
        .curves(directrix.as_str(), query)
        .and_then(|curve| curve.geometry.solved())
    else {
        return;
    };
    let mut profile = Vec::new();
    grow_curve(curve, &mut |point| profile.push(point));
    if let Some(direction) = extrusion {
        let length =
            (direction.x * direction.x + direction.y * direction.y + direction.z * direction.z)
                .sqrt();
        if length == 0.0 || !length.is_finite() {
            return;
        }
        let unit = Vector3::new(
            direction.x / length,
            direction.y / length,
            direction.z / length,
        );
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for vertex in vertices {
            let h = vertex.x * unit.x + vertex.y * unit.y + vertex.z * unit.z;
            lo = lo.min(h);
            hi = hi.max(h);
        }
        if lo <= hi && !profile.is_empty() {
            let (mut plo, mut phi) = (f64::INFINITY, f64::NEG_INFINITY);
            for point in &profile {
                let h = point.x * unit.x + point.y * unit.y + point.z * unit.z;
                plo = plo.min(h);
                phi = phi.max(h);
            }
            for point in &profile {
                for offset in [lo - plo, hi - phi] {
                    grow(Point3::new(
                        point.x + offset * unit.x,
                        point.y + offset * unit.y,
                        point.z + offset * unit.z,
                    ));
                }
            }
        } else {
            for point in &profile {
                grow(*point);
            }
        }
    } else if let Some((origin, axis)) = revolution {
        let w = *axis.as_raw();
        let ref_dir = if w.x.abs() < 0.9 {
            Vector3::new(1.0, 0.0, 0.0)
        } else {
            Vector3::new(0.0, 1.0, 0.0)
        };
        let [rx, ry, rz] =
            cadmpeg_ir::math::array::cross([w.x, w.y, w.z], [ref_dir.x, ref_dir.y, ref_dir.z]);
        let Some(frame) = cadmpeg_ir::units::OrthonormalFrame3::new(w, Vector3::new(rx, ry, rz))
        else {
            return;
        };
        let mut radius = 0.0_f64;
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for point in profile.iter().chain(vertices) {
            let [dx, dy, dz] = [point.x - origin.x, point.y - origin.y, point.z - origin.z];
            let h = dx * w.x + dy * w.y + dz * w.z;
            let [px, py, pz] = [dx - h * w.x, dy - h * w.y, dz - h * w.z];
            radius = radius.max((px * px + py * py + pz * pz).sqrt());
            lo = lo.min(h);
            hi = hi.max(h);
        }
        if lo <= hi && radius > 0.0 {
            for h in [lo, hi] {
                let center =
                    Point3::new(origin.x + h * w.x, origin.y + h * w.y, origin.z + h * w.z);
                grow_ring(center, &frame, radius, radius, grow);
            }
        }
    }
}

pub(super) fn mesh_options(index: &ModelIndex<'_>, body: &Body) -> cadmpeg_tessellate::Options {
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
    for face in lists.stated_body_faces(&body.id) {
        face_vertices.clear();
        let edges = face
            .loops
            .stated()
            .filter_map(|loop_id| index.loops(loop_id.as_str(), query))
            .flat_map(|loop_| loop_.coedges().iter())
            .filter_map(|coedge| index.coedges(coedge.as_str(), query))
            .filter_map(|coedge| index.edges(coedge.edge.as_str(), query));
        for vertex in edges.flat_map(cadmpeg_ir::topology::Edge::vertices) {
            if let Some(point) = index
                .vertices(vertex.as_str(), query)
                .and_then(|vertex| index.points(vertex.point.as_str(), query))
            {
                let position = point.position().get();
                grow(position);
                face_vertices.push(position);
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
        cadmpeg_tessellate::Options::default().chord
    };
    cadmpeg_tessellate::Options {
        chord,
        angle: MESH_ANGLE,
        pcurve_tolerance: None,
        max_vertices: MESH_MAX_VERTICES,
    }
}

pub(super) fn pcurve_options(
    index: &ModelIndex<'_>,
    display: cadmpeg_tessellate::Options,
) -> cadmpeg_tessellate::Options {
    cadmpeg_tessellate::Options {
        pcurve_tolerance: Some(index.ir().tolerances.linear.get() / 2.0),
        ..display
    }
}

pub(super) type FaceTriangles = (FaceId, std::ops::Range<usize>);

#[derive(Debug, Default)]
pub(super) struct FaceFaults {
    pub(super) unmeshed: Vec<String>,
    pub(super) coarse: Vec<String>,
}

pub(super) fn mesh(
    body: &Body,
    faces: &[&FaceId],
    tessellator: &mut FaceBatch<'_, '_>,
    mut meshed: FaceMeshes,
) -> (Option<(Tessellation, Vec<FaceTriangles>)>, FaceFaults) {
    let mut ranges = Vec::new();
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut triangles = Vec::new();
    let mut faults = FaceFaults::default();
    let mut renumbered = Vec::new();
    let mut kept = std::collections::BTreeSet::new();
    let batch = MESHES_PER_WORKER * cadmpeg_core::parallelism();
    let mut fresh = Vec::new().into_iter();
    for (at, face) in faces.iter().enumerate() {
        if at % batch == 0 {
            let missing: Vec<&FaceId> = faces[at..]
                .iter()
                .take(batch)
                .copied()
                .filter(|face| !(meshed.contains_key(*face) && kept.insert(*face)))
                .collect();
            fresh = tessellator.faces(&missing).into_iter();
        }
        let Some(tessellated) = meshed.remove(*face).or_else(|| fresh.next()) else {
            continue;
        };
        let mesh = match tessellated {
            Ok(mesh) => mesh,
            Err(refusal) => {
                faults.unmeshed.push(format!("{face}: {refusal}"));
                continue;
            }
        };
        if mesh.refinement_exhausted {
            faults.coarse.push(face.to_string());
        }
        let first = triangles.len();
        renumbered.clear();
        renumbered.resize(mesh.positions.len(), None);
        for corners in &mesh.triangles {
            let mut triangle = [0_u32; 3];
            for (slot, corner) in triangle.iter_mut().zip(corners) {
                if let Some(index) = renumbered[*corner] {
                    *slot = index;
                    continue;
                }
                let Ok(index) = u32::try_from(positions.len()) else {
                    faults
                        .unmeshed
                        .push(format!("{face}: the mesh exceeds the u32 index range"));
                    return (None, faults);
                };
                renumbered[*corner] = Some(index);
                positions.push(mesh.positions[*corner]);
                normals.push(mesh.normals[*corner]);
                *slot = index;
            }
            triangles.push(triangle);
        }
        if triangles.len() > first {
            ranges.push(((*face).clone(), first..triangles.len()));
        }
    }
    if triangles.is_empty() {
        return (None, faults);
    }
    let tessellation = TessellationMesh::from_list_lanes(positions, triangles, Some(normals))
        .map_err(|error| error.to_string())
        .and_then(|lanes| {
            Tessellation::new(
                crate::ids::tessellation(body.id.as_str()),
                lanes,
                Vec::new(),
            )
            .map_err(|error| error.to_string())
        });
    match tessellation {
        Ok(tessellation) => (
            Some((
                tessellation.with_of(cadmpeg_ir::tessellation::Meshed::Body {
                    body: body.id.clone(),
                    faces: Vec::new(),
                }),
                ranges,
            )),
            faults,
        ),
        Err(reason) => {
            faults.unmeshed.push(format!("{}: {reason}", body.id));
            (None, faults)
        }
    }
}

#[cfg(test)]
mod tests;
