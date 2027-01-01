// SPDX-License-Identifier: Apache-2.0
//! CADIR entity construction.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::geometry::analytic::{
    CircleCurve, ConeSurface, CylinderSurface, LineCurve, PlaneSurface, SphereSurface, TorusSurface,
};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, IdentityKey, IdentityNamespace, LoopId, PointId,
    RegionId, ShellId, SurfaceId, VertexId,
};
use cadmpeg_ir::math::array::{add, norm, scale, sub};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::reference::derive_reference_direction;
use cadmpeg_ir::scalar::{FinitePoint3, PositiveLength};
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Color, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop,
    LoopBoundary, LoopRing, Point, Region, Sense, Shell, Vertex,
};

use super::edges::EdgeCurve;
use super::geom::{to_u32, to_usize, Slot, NONE, V3};
use super::loops::Loops;
use super::mesh::Mesh;
use super::regions::Regions;
use super::runs::RunSet;
use super::shape::{perpendicular, Shape};
use super::MeshBrepError;

/// The linear tolerance of a document that states none.
const STANDARD_LINEAR_MM: f64 = 1.0e-6;
/// A stated tolerance is this much greater than the measured distance.
const ROUNDING: f64 = 1.01;

/// The identity namespaces of the entities of one mesh.
struct Names {
    point: IdentityNamespace,
    vertex: IdentityNamespace,
    curve: IdentityNamespace,
    edge: IdentityNamespace,
    surface: IdentityNamespace,
    coedge: IdentityNamespace,
    loops: IdentityNamespace,
    face: IdentityNamespace,
    shell: IdentityNamespace,
    region: IdentityNamespace,
    body: IdentityNamespace,
}

impl Names {
    fn new([format, scope]: [&str; 2]) -> Result<Self, MeshBrepError> {
        let of = |kind: &str| IdentityNamespace::new(format, scope, kind).map_err(model_error);
        Ok(Self {
            point: of("point")?,
            vertex: of("vertex")?,
            curve: of("curve")?,
            edge: of("edge")?,
            surface: of("surface")?,
            coedge: of("coedge")?,
            loops: of("loop")?,
            face: of("face")?,
            shell: of("shell")?,
            region: of("region")?,
            body: of("body")?,
        })
    }
}

pub(super) struct Naming<'a> {
    pub(super) namespace: [&'a str; 2],
    pub(super) scope: &'a IdentityKey,
    pub(super) name: Option<&'a str>,
    pub(super) color: Option<Color>,
    pub(super) closed: bool,
    pub(super) separate_bodies: bool,
}

pub(super) struct Shells<'a> {
    /// For each component, whether it bounds a solid.
    pub(super) bounds_solid: &'a [bool],
    pub(super) component_of: &'a [u32],
    pub(super) void_parent: &'a [Option<usize>],
}

pub(super) struct EmittedCounts {
    pub(super) body: BodyId,
    pub(super) further_bodies: Vec<BodyId>,
    pub(super) faces: usize,
    pub(super) edges: usize,
    pub(super) vertices: usize,
    pub(super) shells: usize,
    pub(super) face_groups: Vec<u32>,
}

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

fn surface(shape: &Shape, frame: Option<(V3, V3)>) -> Result<SolvedSurfaceGeometry, MeshBrepError> {
    let reference = |axis| frame.map_or_else(|| perpendicular(axis), |(_, reference)| reference);
    Ok(match *shape {
        Shape::Plane { origin, normal } => {
            let normal = vector(normal);
            SolvedSurfaceGeometry::Plane(
                PlaneSurface::try_new(point(origin), normal, derive_reference_direction(normal))
                    .map_err(model_error)?,
            )
        }
        Shape::Cylinder {
            origin,
            axis,
            radius,
        } => SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(point(origin), vector(axis), vector(reference(axis)), radius)
                .map_err(model_error)?,
        ),
        Shape::Cone {
            apex,
            axis,
            half_angle,
        } => SolvedSurfaceGeometry::Cone(
            ConeSurface::try_new(
                point(apex),
                vector(axis),
                vector(reference(axis)),
                0.0,
                1.0,
                half_angle,
            )
            .map_err(model_error)?,
        ),
        Shape::Sphere { center, radius } => {
            let (axis, reference) = frame.unwrap_or(([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]));
            SolvedSurfaceGeometry::Sphere(
                SphereSurface::try_new(point(center), vector(axis), vector(reference), radius)
                    .map_err(model_error)?,
            )
        }
        Shape::Torus {
            center,
            axis,
            major,
            minor,
        } => SolvedSurfaceGeometry::Torus(
            TorusSurface::try_new(
                point(center),
                vector(axis),
                vector(reference(axis)),
                major,
                minor,
            )
            .map_err(model_error)?,
        ),
    })
}

/// The distance of a curve from a surface as a multiple of the one at its
/// samples.
const BETWEEN_SAMPLES: f64 = 1.25;

/// How far the geometry lies from the surfaces of the faces around it.
struct Offsets {
    vertices: Vec<f64>,
    runs: Vec<f64>,
}

impl Offsets {
    fn of(mesh: &Mesh, regions: &Regions, run_set: &RunSet) -> Result<Self, MeshBrepError> {
        let mut offsets = Self {
            vertices: vec![0.0; mesh.pos.len()],
            runs: vec![0.0; run_set.runs.len()],
        };
        for (region, rings) in run_set.rings.iter().enumerate() {
            if rings.is_empty() {
                continue;
            }
            let carrier = regions.list.slot(region)?.carrier();
            for &index in rings.iter().flatten() {
                let index = to_usize(index)?;
                let run = run_set.runs.slot(index)?;
                let (start, end) = (to_usize(run.start)?, to_usize(run.end)?);
                let (from, to) = (*mesh.pos.slot(start)?, *mesh.pos.slot(end)?);
                let middle = scale(add(from, to), 0.5);
                let [at_start, at_end, at_middle] =
                    [from, to, middle].map(|point| carrier.distance(point).abs());
                for (vertex, distance) in [(start, at_start), (end, at_end)] {
                    let slot = offsets.vertices.slot_mut(vertex)?;
                    *slot = slot.max(distance);
                }
                // Both runs of an edge hold the greater distance.
                let mut along = at_start.max(at_end).max(at_middle);
                let points = super::clash::along(run_set, mesh, index)?;
                if points.len() > 2 {
                    let farthest = (points.into_iter())
                        .map(|point| carrier.distance(point).abs())
                        .fold(at_start.max(at_end), f64::max);
                    along = BETWEEN_SAMPLES * farthest;
                }
                for side in [index, to_usize(run.partner)?] {
                    let slot = offsets.runs.slot_mut(side)?;
                    *slot = slot.max(along);
                }
            }
        }
        Ok(offsets)
    }
}

/// The tolerance to state for geometry this far from its surfaces, or `None`
/// where the tolerance of the document covers it.
fn stated(distance: f64) -> Option<PositiveLength> {
    let with_rounding = distance * ROUNDING;
    (with_rounding > STANDARD_LINEAR_MM)
        .then(|| PositiveLength::new(with_rounding))
        .flatten()
}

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
    let names = Names::new(naming.namespace)?;
    let scope = naming.scope;
    let key = |index: usize| scope.clone().colon(index);
    let offsets = Offsets::of(mesh, regions, run_set)?;

    let mut used = vec![false; mesh.pos.len()];
    let mut live_run_count = 0_usize;
    let mut edge_count_est = 0_usize;
    for (index, run) in run_set.runs.iter().enumerate() {
        if !run.live {
            continue;
        }
        live_run_count = live_run_count
            .checked_add(1)
            .ok_or(MeshBrepError::Internal("live run count overflow"))?;
        if to_usize(run.partner)? >= index {
            edge_count_est = edge_count_est
                .checked_add(1)
                .ok_or(MeshBrepError::Internal("edge count overflow"))?;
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
        let point_id = PointId::compose(&names.point, key(index));
        let vertex_id = VertexId::compose(&names.vertex, key(index));
        geometry
            .points
            .push(Point::new(point_id.clone(), position, None));
        geometry.vertices.push(Vertex {
            tolerance: stated(*offsets.vertices.slot(index)?),
            ..Vertex::new(vertex_id.clone(), point_id)
        });
        *vertex_ids.slot_mut(index)? = Some(vertex_id);
    }
    drop(used);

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
        let (curve, range) = match &run.curve {
            EdgeCurve::Line => (
                SolvedCurveGeometry::Line(
                    LineCurve::try_new(point(from), vector(unit)).map_err(model_error)?,
                ),
                [0.0, length],
            ),
            EdgeCurve::Arc {
                center,
                axis,
                start,
                radius,
                sweep,
            } => (
                SolvedCurveGeometry::Circle(
                    CircleCurve::try_new(point(*center), vector(*axis), vector(*start), *radius)
                        .map_err(model_error)?,
                ),
                [0.0, *sweep],
            ),
            EdgeCurve::Spline { knots, poles } => (
                SolvedCurveGeometry::Nurbs(
                    NurbsCurve::new(
                        3,
                        knots.clone(),
                        NurbsPoles3::Polynomial {
                            points: poles.iter().copied().map(point).collect(),
                        },
                        false,
                    )
                    .map_err(model_error)?,
                ),
                [0.0, knots.last().copied().unwrap_or(0.0)],
            ),
        };
        let edge_index = edge_ids.len();
        let edge_key = key(edge_index);
        let curve_id = CurveId::compose(&names.curve, edge_key.clone());
        let edge_id = EdgeId::compose(&names.edge, edge_key);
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
        geometry
            .curves
            .push(Curve::new(curve_id.clone(), CurveGeometry::Solved(curve)));
        geometry.edges.push(Edge {
            ends: Some(EdgeEnds::new(start_id, end_id)),
            tolerance: stated((run.tolerance.unwrap_or(0.0)).max(*offsets.runs.slot(index)?)),
            ..Edge::new(
                edge_id.clone(),
                EdgeCarrier::new(Some(curve_id), Some(range)).map_err(model_error)?,
            )
        });
        let edge_u32 = to_u32(edge_index)?;
        *edge_of_run.slot_mut(index)? = edge_u32;
        *edge_of_run.slot_mut(partner)? = edge_u32;
        edge_ids.push(edge_id);
    }
    drop(vertex_ids);

    let mut coedge_ids: Vec<Option<CoedgeId>> = (0..run_set.runs.len()).map(|_| None).collect();
    for (index, run) in run_set.runs.iter().enumerate() {
        if run.live {
            *coedge_ids.slot_mut(index)? = Some(CoedgeId::compose(&names.coedge, key(index)));
        }
    }

    let mut face_regions = Vec::new();
    let mut loop_total = 0_usize;
    for (region_index, region_rings) in run_set.rings.iter().enumerate() {
        if region_rings.is_empty() {
            continue;
        }
        face_regions.push(region_index);
        loop_total = loop_total
            .checked_add(region_rings.len())
            .ok_or(MeshBrepError::Internal("loop count overflow"))?;
    }
    geometry.surfaces.reserve(face_regions.len());
    geometry.faces.reserve(face_regions.len());
    geometry.loops.reserve(loop_total);
    geometry.coedges.reserve(live_run_count);

    let mut first_triangle = vec![NONE; regions.list.len()];
    for (t, &region) in regions.region_of.iter().enumerate().rev() {
        *first_triangle.slot_mut(to_usize(region)?)? = to_u32(t)?;
    }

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
        .map(|shell_index| ShellId::compose(&names.shell, key(shell_index)))
        .collect();

    let mut loop_count = 0_usize;
    for (face_index, &region_index) in face_regions.iter().enumerate() {
        let region = regions.list.slot(region_index)?;
        let region_rings = run_set.rings.slot(region_index)?;
        let region_loops = loops.regions.slot(region_index)?;
        let surface_id = SurfaceId::compose(&names.surface, key(face_index));
        geometry.surfaces.push(Surface::new(
            surface_id.clone(),
            SurfaceGeometry::Solved(surface(&region.carrier(), region.frame)?),
        ));
        let face_id = FaceId::compose(&names.face, key(face_index));
        let mut loop_ids = Vec::with_capacity(region_rings.len());
        for ring in region_rings {
            let loop_id = LoopId::compose(&names.loops, key(loop_count));
            loop_count = loop_count
                .checked_add(1)
                .ok_or(MeshBrepError::Internal("loop index overflow"))?;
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
                geometry.coedges.push(Coedge::new(
                    coedge_id.clone(),
                    loop_id.clone(),
                    edge_id,
                    radial_next,
                    if forward {
                        Sense::Forward
                    } else {
                        Sense::Reversed
                    },
                ));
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
        let loops_of_face = match region_loops.outer.filter(|_| region.shape.is_none()) {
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
            color: naming.color,
            ..Face::new(
                face_id,
                shell_id,
                surface_id,
                match region.shape {
                    Some((_, side)) if side < 0.0 => Sense::Reversed,
                    _ => Sense::Forward,
                },
                loops_of_face,
            )
        });
    }
    drop(coedge_ids);
    drop(edge_of_run);
    drop(edge_ids);
    drop(face_component);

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
        .map(|region_index| RegionId::compose(&names.region, key(region_index)))
        .collect();
    let body_id = BodyId::compose(&names.body, scope.clone());
    let body_ids: Vec<BodyId> = if naming.separate_bodies {
        (0..region_ids.len())
            .map(|region_index| BodyId::compose(&names.body, key(region_index)))
            .collect()
    } else {
        vec![body_id]
    };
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
        geometry.regions.push(Region::new(
            region_id,
            body_ids
                .slot(if naming.separate_bodies {
                    region_index
                } else {
                    0
                })?
                .clone(),
            member_ids,
        ));
    }
    for (body_index, body_id) in body_ids.iter().enumerate() {
        let closed = if naming.separate_bodies {
            let mut closed = true;
            for &shell in region_shells.slot(body_index)? {
                closed &= *shells.bounds_solid.slot(*shell_component.slot(shell)?)?;
            }
            closed
        } else {
            naming.closed
        };
        geometry.bodies.push(Body {
            name: naming.name.map(str::to_owned),
            color: naming.color,
            ..Body::new(
                body_id.clone(),
                if closed {
                    BodyKind::Solid
                } else {
                    BodyKind::Sheet
                },
            )
        });
    }
    let mut body_ids = body_ids.into_iter();
    Ok(EmittedCounts {
        body: body_ids
            .next()
            .ok_or(MeshBrepError::Internal("a mesh without a body"))?,
        further_bodies: body_ids.collect(),
        faces: face_regions.len(),
        edges: edge_count_est,
        vertices: used_count,
        shells: shell_count,
        face_groups,
    })
}
