// SPDX-License-Identifier: Apache-2.0
//! CADIR entity construction.

use cadmpeg_ir::document::Topology;
use cadmpeg_ir::geometry::analytic::{LineCurve, PlaneSurface};
use cadmpeg_ir::geometry::{
    derive_reference_direction, Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry,
    Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, IdentityKey, LoopId, PointId, RegionId, ShellId,
    SurfaceId, VertexId,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Color, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop,
    LoopBoundary, LoopRing, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::units::FinitePoint3;

use super::geom::{norm, sub, to_u32, to_usize, Slot, NONE, V3};
use super::loops::Loops;
use super::mesh::Mesh;
use super::regions::Regions;
use super::runs::RunSet;
use super::MeshBrepError;

macro_rules! mesh_id {
    ($type:ident, $kind:literal, $key:expr) => {
        $type::compose(
            &cadmpeg_ir::identity_namespace!("edrawings", "model", $kind),
            $key,
        )
    };
}

/// Naming inputs of the emitted body.
pub(super) struct Naming<'a> {
    pub(super) scope: &'a IdentityKey,
    pub(super) name: Option<&'a str>,
    pub(super) color: Option<Color>,
    pub(super) closed: bool,
}

/// Shell structure of the mesh: the component of every triangle and, for a
/// void component, the component that holds it.
pub(super) struct Shells<'a> {
    pub(super) component_of: &'a [u32],
    pub(super) void_parent: &'a [Option<usize>],
}

/// Counts of entities emitted for one body.
pub(super) struct EmittedCounts {
    pub(super) body: BodyId,
    pub(super) faces: usize,
    pub(super) edges: usize,
    pub(super) vertices: usize,
    pub(super) shells: usize,
    pub(super) face_groups: Vec<u32>,
}

/// Arena lengths saved so a partial emit rolls back cleanly on error.
struct ArenaLengths {
    points: usize,
    vertices: usize,
    curves: usize,
    edges: usize,
    surfaces: usize,
    coedges: usize,
    loops: usize,
    faces: usize,
    shells: usize,
    regions: usize,
    bodies: usize,
}

impl ArenaLengths {
    fn of(geometry: &Topology) -> Self {
        Self {
            points: geometry.points.len(),
            vertices: geometry.vertices.len(),
            curves: geometry.curves.len(),
            edges: geometry.edges.len(),
            surfaces: geometry.surfaces.len(),
            coedges: geometry.coedges.len(),
            loops: geometry.loops.len(),
            faces: geometry.faces.len(),
            shells: geometry.shells.len(),
            regions: geometry.regions.len(),
            bodies: geometry.bodies.len(),
        }
    }

    fn restore(&self, geometry: &mut Topology) {
        geometry.points.truncate(self.points);
        geometry.vertices.truncate(self.vertices);
        geometry.curves.truncate(self.curves);
        geometry.edges.truncate(self.edges);
        geometry.surfaces.truncate(self.surfaces);
        geometry.coedges.truncate(self.coedges);
        geometry.loops.truncate(self.loops);
        geometry.faces.truncate(self.faces);
        geometry.shells.truncate(self.shells);
        geometry.regions.truncate(self.regions);
        geometry.bodies.truncate(self.bodies);
    }
}

fn model_error(message: impl std::fmt::Display) -> MeshBrepError {
    MeshBrepError::Model(message.to_string())
}

fn vector(v: V3) -> Vector3 {
    Vector3::new(v[0], v[1], v[2])
}

fn point(v: V3) -> Point3 {
    Point3::new(v[0], v[1], v[2])
}

/// Build the entities of one body directly into `geometry`, minting each
/// entity identifier once and sharing its handle across every reference.
pub(super) fn emit_into(
    geometry: &mut Topology,
    mesh: &Mesh,
    regions: &Regions,
    loops: &Loops,
    run_set: &RunSet,
    shells: &Shells<'_>,
    naming: &Naming<'_>,
) -> Result<EmittedCounts, MeshBrepError> {
    let saved = ArenaLengths::of(geometry);
    let result = emit_inner(geometry, mesh, regions, loops, run_set, shells, naming);
    if result.is_err() {
        saved.restore(geometry);
    }
    result
}

fn emit_inner(
    geometry: &mut Topology,
    mesh: &Mesh,
    regions: &Regions,
    loops: &Loops,
    run_set: &RunSet,
    shells: &Shells<'_>,
    naming: &Naming<'_>,
) -> Result<EmittedCounts, MeshBrepError> {
    let scope = naming.scope;
    let key = |index: usize| scope.clone().colon(index);

    // Vertices used by at least one edge, in welded order.
    let mut used = vec![false; mesh.pos.len()];
    let mut live_run_count = 0_usize;
    let mut edge_count_est = 0_usize;
    for (index, run) in run_set.runs.iter().enumerate() {
        if !run.live {
            continue;
        }
        live_run_count += 1;
        if to_usize(run.partner)? >= index {
            edge_count_est += 1;
        }
        *used.slot_mut(to_usize(run.start)?)? = true;
        *used.slot_mut(to_usize(run.end)?)? = true;
    }
    let used_count = used.iter().filter(|&&flag| flag).count();
    geometry.points.reserve(used_count);
    geometry.vertices.reserve(used_count);
    let mut vertex_ids: Vec<Option<VertexId>> = (0..mesh.pos.len()).map(|_| None).collect();
    for (index, &flag) in used.iter().enumerate() {
        if !flag {
            continue;
        }
        let position = FinitePoint3::new(point(*mesh.pos.slot(index)?))
            .ok_or_else(|| model_error(Point::NON_FINITE_POSITION))?;
        let point_id = mesh_id!(PointId, "point", key(index));
        let vertex_id = mesh_id!(VertexId, "vertex", key(index));
        geometry
            .points
            .push(Point::new(point_id.clone(), position, None));
        geometry.vertices.push(Vertex {
            id: vertex_id.clone(),
            point: point_id,
            tolerance: None,
        });
        *vertex_ids.slot_mut(index)? = Some(vertex_id);
    }
    drop(used);

    // Edges: one per run pair, numbered by the lower run.
    geometry.curves.reserve(edge_count_est);
    geometry.edges.reserve(edge_count_est);
    let mut edge_of_run = vec![NONE; run_set.runs.len()];
    let mut edge_ids: Vec<EdgeId> = Vec::with_capacity(edge_count_est);
    for (index, run) in run_set.runs.iter().enumerate() {
        let partner = to_usize(run.partner)?;
        if !run.live || partner < index {
            continue;
        }
        let start_idx = to_usize(run.start)?;
        let end_idx = to_usize(run.end)?;
        let from = *mesh.pos.slot(start_idx)?;
        let to = *mesh.pos.slot(end_idx)?;
        let delta = sub(to, from);
        let length = norm(delta);
        let unit = [delta[0] / length, delta[1] / length, delta[2] / length];
        let line = LineCurve::try_new(point(from), vector(unit)).map_err(model_error)?;
        let edge_index = edge_ids.len();
        let edge_key = key(edge_index);
        let curve_id = mesh_id!(CurveId, "curve", edge_key.clone());
        let edge_id = mesh_id!(EdgeId, "edge", edge_key);
        let start_id = vertex_ids
            .slot(start_idx)?
            .as_ref()
            .ok_or(MeshBrepError::Internal("missing start vertex"))?
            .clone();
        let end_id = vertex_ids
            .slot(end_idx)?
            .as_ref()
            .ok_or(MeshBrepError::Internal("missing end vertex"))?
            .clone();
        geometry.curves.push(Curve {
            parameter_range: None,
            id: curve_id.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(line)),
            source_object: None,
        });
        geometry.edges.push(Edge {
            id: edge_id.clone(),
            carrier: EdgeCarrier::new(Some(curve_id), Some([0.0, length])).map_err(model_error)?,
            ends: Some(EdgeEnds::new(start_id, end_id)),
            tolerance: None,
        });
        let edge_u32 = to_u32(edge_index)?;
        *edge_of_run.slot_mut(index)? = edge_u32;
        *edge_of_run.slot_mut(partner)? = edge_u32;
        edge_ids.push(edge_id);
    }
    drop(vertex_ids);

    // Mint each live coedge id once so `id`, `radial_next`, and `LoopRing`
    // share one allocation.
    let mut coedge_ids: Vec<Option<CoedgeId>> = (0..run_set.runs.len()).map(|_| None).collect();
    for (index, run) in run_set.runs.iter().enumerate() {
        if run.live {
            *coedge_ids.slot_mut(index)? = Some(mesh_id!(CoedgeId, "coedge", key(index)));
        }
    }

    // Faces, loops, coedges. Regions without a boundary cannot occur for a
    // finite planar patch and are skipped.
    let mut face_regions = Vec::new();
    let mut loop_total = 0_usize;
    for (region_index, region_rings) in run_set.rings.iter().enumerate() {
        if region_rings.is_empty() {
            continue;
        }
        face_regions.push(region_index);
        loop_total += region_rings.len();
    }
    geometry.surfaces.reserve(face_regions.len());
    geometry.faces.reserve(face_regions.len());
    geometry.loops.reserve(loop_total);
    geometry.coedges.reserve(live_run_count);

    let mut first_triangle = vec![NONE; regions.list.len()];
    for (t, &region) in regions.region_of.iter().enumerate().rev() {
        *first_triangle.slot_mut(to_usize(region)?)? = to_u32(t)?;
    }

    // Compute shell assignment ahead of emitting faces so every `Face.shell`
    // clones the single `ShellId` allocation for its shell.
    let mut face_groups: Vec<u32> = if mesh.groups.is_empty() {
        Vec::new()
    } else {
        Vec::with_capacity(face_regions.len())
    };
    let mut face_component: Vec<usize> = Vec::with_capacity(face_regions.len());
    let mut shell_of_component: Vec<u32> = (0..shells.void_parent.len()).map(|_| NONE).collect();
    let mut shell_component: Vec<usize> = Vec::new();
    for &region_index in &face_regions {
        let first_t = to_usize(*first_triangle.slot(region_index)?)?;
        if !mesh.groups.is_empty() {
            face_groups.push(*mesh.groups.slot(first_t)?);
        }
        let component = to_usize(*shells.component_of.slot(first_t)?)?;
        let shell_slot = shell_of_component.slot_mut(component)?;
        if *shell_slot == NONE {
            *shell_slot = to_u32(shell_component.len())?;
            shell_component.push(component);
        }
        face_component.push(component);
    }
    drop(first_triangle);
    let shell_count = shell_component.len();
    let shell_ids: Vec<ShellId> = (0..shell_count)
        .map(|shell_index| mesh_id!(ShellId, "shell", key(shell_index)))
        .collect();

    let mut loop_count = 0_usize;
    for (face_index, &region_index) in face_regions.iter().enumerate() {
        let region = regions.list.slot(region_index)?;
        let region_rings = run_set.rings.slot(region_index)?;
        let region_loops = loops.regions.slot(region_index)?;
        let surface_id = mesh_id!(SurfaceId, "surface", key(face_index));
        let frame_normal = vector(region.normal);
        let plane = PlaneSurface::try_new(
            point(region.origin),
            frame_normal,
            derive_reference_direction(frame_normal),
        )
        .map_err(model_error)?;
        geometry.surfaces.push(Surface {
            id: surface_id.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)),
            source_object: None,
        });
        let face_id = mesh_id!(FaceId, "face", key(face_index));
        let mut loop_ids = Vec::with_capacity(region_rings.len());
        for ring in region_rings {
            let loop_id = mesh_id!(LoopId, "loop", key(loop_count));
            loop_count += 1;
            let mut ring_coedge_ids = Vec::with_capacity(ring.len());
            for &run_u32 in ring {
                let run_index = to_usize(run_u32)?;
                let run = run_set.runs.slot(run_index)?;
                let partner_index = to_usize(run.partner)?;
                let forward = partner_index >= run_index;
                let coedge_id = coedge_ids
                    .slot(run_index)?
                    .as_ref()
                    .ok_or(MeshBrepError::Internal("missing coedge id"))?
                    .clone();
                let radial_next = coedge_ids
                    .slot(partner_index)?
                    .as_ref()
                    .ok_or(MeshBrepError::Internal("missing partner coedge id"))?
                    .clone();
                let edge_id = edge_ids
                    .slot(to_usize(*edge_of_run.slot(run_index)?)?)?
                    .clone();
                geometry.coedges.push(Coedge {
                    id: coedge_id.clone(),
                    owner_loop: loop_id.clone(),
                    edge: edge_id,
                    radial_next,
                    sense: if forward {
                        Sense::Forward
                    } else {
                        Sense::Reversed
                    },
                    pcurves: Vec::new(),
                    use_curve: None,
                });
                ring_coedge_ids.push(coedge_id);
            }
            geometry.loops.push(Loop {
                id: loop_id.clone(),
                face: face_id.clone(),
                boundary: LoopBoundary::Ring(
                    LoopRing::new(ring_coedge_ids, Vec::new()).map_err(model_error)?,
                ),
            });
            loop_ids.push(loop_id);
        }
        let loops_of_face = match region_loops.outer {
            Some(outer) => {
                let outer_id = loop_ids.slot(outer)?.clone();
                let inner = loop_ids
                    .iter()
                    .enumerate()
                    .filter(|&(position, _)| position != outer)
                    .map(|(_, id)| id.clone())
                    .collect();
                FaceLoops::classified(outer_id, inner)
            }
            None => FaceLoops::unspecified(loop_ids),
        };
        let shell_index = to_usize(*shell_of_component.slot(*face_component.slot(face_index)?)?)?;
        let shell_id = shell_ids.slot(shell_index)?.clone();
        geometry.faces.push(Face {
            id: face_id,
            shell: shell_id,
            surface: surface_id,
            sense: Sense::Forward,
            loops: loops_of_face,
            name: None,
            color: naming.color,
            tolerance: None,
        });
    }
    drop(coedge_ids);
    drop(edge_of_run);
    drop(edge_ids);
    drop(face_component);

    // Regions: a component with no void parent bounds its own region; a void
    // joins the region of its parent.
    let parent_shell = |shell: usize| -> Result<Option<usize>, MeshBrepError> {
        let component = *shell_component.slot(shell)?;
        let parent = shells.void_parent.get(component).copied().flatten();
        Ok(parent
            .and_then(|p| shell_of_component.get(p).copied())
            .filter(|&p| p != NONE)
            .and_then(|p| usize::try_from(p).ok()))
    };
    let mut region_of_shell: Vec<u32> = (0..shell_count).map(|_| NONE).collect();
    let mut region_shells: Vec<Vec<usize>> = Vec::new();
    for shell_index in 0..shell_count {
        if parent_shell(shell_index)?.is_none() {
            *region_of_shell.slot_mut(shell_index)? = to_u32(region_shells.len())?;
            region_shells.push(vec![shell_index]);
        }
    }
    for shell_index in 0..shell_count {
        if let Some(parent) = parent_shell(shell_index)? {
            let region = *region_of_shell.slot(parent)?;
            *region_of_shell.slot_mut(shell_index)? = region;
            region_shells.slot_mut(to_usize(region)?)?.push(shell_index);
        }
    }
    let region_ids: Vec<RegionId> = (0..region_shells.len())
        .map(|region_index| mesh_id!(RegionId, "region", key(region_index)))
        .collect();
    let body_id = mesh_id!(BodyId, "body", scope.clone());
    geometry.shells.reserve(shell_count);
    for (shell_index, shell_id) in shell_ids.iter().enumerate() {
        let region_id = region_ids
            .slot(to_usize(*region_of_shell.slot(shell_index)?)?)?
            .clone();
        geometry
            .shells
            .push(Shell::new(shell_id.clone(), region_id));
    }
    geometry.regions.reserve(region_shells.len());
    for (region_index, members) in region_shells.iter().enumerate() {
        let region_id = region_ids.slot(region_index)?.clone();
        let member_ids: Vec<ShellId> = members
            .iter()
            .map(|&shell| shell_ids.slot(shell).cloned())
            .collect::<Result<_, _>>()?;
        geometry
            .regions
            .push(Region::new(region_id, body_id.clone(), member_ids));
    }
    geometry.bodies.push(Body {
        id: body_id.clone(),
        kind: if naming.closed {
            BodyKind::Solid
        } else {
            BodyKind::Sheet
        },
        transform: None,
        name: naming.name.map(str::to_owned),
        color: naming.color,
        visible: None,
        unstated: None,
    });
    Ok(EmittedCounts {
        body: body_id,
        faces: face_regions.len(),
        edges: edge_count_est,
        vertices: used_count,
        shells: shell_count,
        face_groups,
    })
}
