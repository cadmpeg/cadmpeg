// SPDX-License-Identifier: Apache-2.0
//! The mesh of a B-rep body with no tessellation of its own.

use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::tessellation::{Tessellation, TessellationMesh};
use cadmpeg_ir::topology::Body;

use cadmpeg_tessellate::{FaceBatch, FaceMesh, Refusal};

/// The tessellation of each face that a write has already meshed.
pub(super) type FaceMeshes = std::collections::BTreeMap<FaceId, Result<FaceMesh, Refusal>>;

/// Mesh chord as a share of a body's box diagonal.
const CHORD_RATIO: f64 = 2e-3;
/// Smallest mesh chord, in model tolerances.
const MIN_CHORD_TOLERANCES: f64 = 10.0;
/// Largest normal turn across one mesh triangle, in radians.
const MESH_ANGLE: f64 = 0.3;
/// Largest vertex count of one face mesh. Angle refinement cannot converge
/// across a singular parametrization, so the cap bounds that grind; the
/// reported deviation stays honest for the returned mesh.
const MESH_MAX_VERTICES: usize = 4096;
/// Faces of a body meshed per worker thread before their meshes are copied
/// into the body mesh.
const MESHES_PER_WORKER: usize = 8;

/// Expands `grow` by the axis-aligned box of an untrimmed analytic sphere or
/// the control net of a NURBS face. A complete sphere has no vertices.
fn grow_carrier(geometry: &SolvedSurfaceGeometry, grow: &mut impl FnMut(Point3)) {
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
        _ => {}
    }
}

/// The display tessellation limits of a body: a chord of a fixed share of
/// its vertex-and-carrier box diagonal, with no derived pcurves.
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
    let faces = lists
        .stated_body_regions(&body.id)
        .iter()
        .flat_map(|region| region.stated_shells())
        .flat_map(|shell| lists.stated_shell_faces(shell));
    for face in faces {
        if let Some(geometry) = index
            .surfaces(face.surface.as_str(), query)
            .and_then(|surface| surface.geometry.solved())
        {
            grow_carrier(geometry, &mut grow);
        }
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
                grow(point.position().get());
            }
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

/// The tessellation limits of a body whose B-rep is exported: its display
/// limits `display` of [`mesh_options`], and pcurves derived to half the
/// model tolerance.
pub(super) fn pcurve_options(
    index: &ModelIndex<'_>,
    display: cadmpeg_tessellate::Options,
) -> cadmpeg_tessellate::Options {
    cadmpeg_tessellate::Options {
        pcurve_tolerance: Some(index.ir().tolerances.linear.get() / 2.0),
        ..display
    }
}

/// A face and the range of its triangles in a body mesh.
pub(super) type FaceTriangles = (FaceId, std::ops::Range<usize>);

/// The faces of a body that a write reports.
#[derive(Debug, Default)]
pub(super) struct FaceFaults {
    /// Faces with no mesh, with the reason.
    pub(super) unmeshed: Vec<String>,
    /// Faces whose mesh stopped short of its chord and angle limits.
    pub(super) coarse: Vec<String>,
}

/// The mesh of `faces` of `body`, in order, with the triangles of each face;
/// each face keeps its own points. A face in `meshed` keeps that mesh; the
/// tessellator meshes the others.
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
        // Points in the order the triangles first reach them.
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
