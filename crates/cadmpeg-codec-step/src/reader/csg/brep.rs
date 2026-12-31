// SPDX-License-Identifier: Apache-2.0
//! Analytic boundary representations of CSG primitives and swept areas.
//!
//! Every body is one solid region bounded by one closed shell. A face's ring
//! runs counterclockwise about the face's outward normal, and each edge is
//! used once in each direction. A closed side surface carries a seam: the
//! profile segment or profile vertex the sweep starts from.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, HashMap};
use std::f64::consts::TAU;

use cadmpeg_check::draft::ModelDraft;
use cadmpeg_ir::design::regions::linear_form::Side;
use cadmpeg_ir::geometry::analytic::{
    CircleCurve, ConeSurface, CylinderSurface, LineCurve, PlaneSurface, SphereSurface, TorusSurface,
};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, IdentityKey, LoopId, PointId, RegionId, ShellId,
    SurfaceId, VertexId,
};
use cadmpeg_ir::math::point_grid::PointGrid;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::is_full_turn;
use cadmpeg_ir::scalar::reference::ReferenceRule;
use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};
use cadmpeg_ir::topology::{
    AnchoredVertexUse, Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop,
    LoopBoundary, LoopRing, Point, Region, Sense, Shell, Vertex,
};

use cadmpeg_ir::transform::Turn;

use super::angles::FULL_TURN_RELATIVE_TOLERANCE;
use super::frame::{unit, Frame};
use super::profile::{Profile, Segment, PROFILE_RELATIVE_RESOLUTION};
use crate::ids::{self, kind};

const ARC_AXIS_PARALLEL_TOLERANCE: f64 = 1.0e-9;

type PoledRing = (Vec<(usize, Sense)>, Vec<(usize, usize)>);

pub(super) struct SolidBuilder {
    item: u64,
    serial: u64,
    tolerance: f64,
    component: usize,
    positions: PointGrid<Point3, 3>,
    points: Vec<Point>,
    vertices: Vec<Vertex>,
    curves: Vec<Curve>,
    edges: Vec<Edge>,
    surfaces: Vec<Surface>,
    faces: Vec<Face>,
    face_components: Vec<usize>,
    loops: Vec<Loop>,
    coedges: Vec<Coedge>,
}

pub(super) struct BuiltSolid {
    pub(super) draft: ModelDraft,
    pub(super) body: BodyId,
    pub(super) identities: Vec<cadmpeg_ir::annotations::AnnotationKey>,
    pub(super) faces: usize,
}

impl SolidBuilder {
    pub(super) fn new(item: u64, tolerance: f64) -> Self {
        Self {
            item,
            serial: 0,
            tolerance,
            component: 0,
            positions: PointGrid::new(tolerance),
            points: Vec::new(),
            vertices: Vec::new(),
            curves: Vec::new(),
            edges: Vec::new(),
            surfaces: Vec::new(),
            faces: Vec::new(),
            face_components: Vec::new(),
            loops: Vec::new(),
            coedges: Vec::new(),
        }
    }

    fn key(&mut self) -> Result<IdentityKey, String> {
        let next = self
            .serial
            .checked_add(1)
            .ok_or_else(|| format!("CSG item #{} identity serial overflow", self.item))?;
        self.serial = next;
        Ok(IdentityKey::from(self.item).dash(next))
    }

    fn set_component(&mut self, component: usize) {
        self.component = component;
    }

    fn shell_id(&self) -> ShellId {
        ShellId::from(ids::csg(kind!("shell"), self.item))
    }

    pub(super) fn vertex(&mut self, position: Point3) -> Result<usize, String> {
        if let Some(index) = self.positions.first_near(position) {
            return Ok(index);
        }
        let finite = FinitePoint3::new(position)
            .ok_or_else(|| format!("CSG item #{} has a non-finite vertex", self.item))?;
        let key = self.key()?;
        let point = PointId::from(ids::csg(kind!("point"), key.clone()));
        let vertex = VertexId::from(ids::csg(kind!("vertex"), key));
        self.points.push(Point::new(point.clone(), finite, None));
        self.vertices.push(Vertex::new(vertex, point));
        Ok(self.positions.push(position))
    }

    fn position(&self, vertex: usize) -> Point3 {
        self.positions.points()[vertex]
    }

    fn curve(&mut self, geometry: SolvedCurveGeometry) -> Result<CurveId, String> {
        let key = self.key()?;
        let curve = CurveId::from(ids::csg(kind!("curve"), key));
        self.curves
            .push(Curve::new(curve.clone(), CurveGeometry::Solved(geometry)));
        Ok(curve)
    }

    fn edge(&mut self, carrier: EdgeCarrier, start: usize, end: usize) -> Result<usize, String> {
        let key = self.key()?;
        let index = self.edges.len();
        self.edges.push(Edge {
            ends: Some(EdgeEnds::new(
                self.vertices[start].id.clone(),
                self.vertices[end].id.clone(),
            )),
            ..Edge::new(EdgeId::from(ids::csg(kind!("edge"), key)), carrier)
        });
        Ok(index)
    }

    pub(super) fn line(&mut self, start: usize, end: usize) -> Result<usize, String> {
        let from = self.position(start);
        let offset = self.position(end).vector_from(from);
        let length = offset.norm();
        let direction = unit(offset)
            .ok_or_else(|| format!("CSG item #{} has a zero-length edge", self.item))?;
        let line = LineCurve::try_new(from, direction).map_err(str::to_owned)?;
        let curve = self.curve(SolvedCurveGeometry::Line(line))?;
        let carrier = EdgeCarrier::new(Some(curve), Some([0.0, length])).map_err(str::to_owned)?;
        self.edge(carrier, start, end)
    }

    /// A circular edge about `center` counterclockwise about the unit
    /// `normal` from `start` through `sweep` radians to `end`; a full turn
    /// is a closed edge.
    pub(super) fn arc(
        &mut self,
        center: Point3,
        normal: Vector3,
        start: usize,
        end: usize,
        sweep: f64,
    ) -> Result<usize, String> {
        let normal = unit(normal)
            .ok_or_else(|| format!("CSG item #{} has an arc with no axis", self.item))?;
        let offset = in_plane(self.position(start).vector_from(center), normal);
        let radius = offset.norm();
        let reference = unit(offset)
            .ok_or_else(|| format!("CSG item #{} has an arc of zero radius", self.item))?;
        let circle =
            CircleCurve::try_new(center, normal, reference, radius).map_err(str::to_owned)?;
        let curve = self.curve(SolvedCurveGeometry::Circle(circle))?;
        let carrier = if is_full_turn(sweep, FULL_TURN_RELATIVE_TOLERANCE * TAU) {
            EdgeCarrier::unbounded(Some(curve))
        } else {
            EdgeCarrier::new(Some(curve), Some([0.0, sweep])).map_err(str::to_owned)?
        };
        self.edge(carrier, start, end)
    }

    pub(super) fn segment_edge(
        &mut self,
        segment: &Segment,
        start: usize,
        end: usize,
    ) -> Result<usize, String> {
        match *segment {
            Segment::Line { .. } => self.line(start, end),
            Segment::Arc {
                center,
                normal,
                sweep,
                ..
            } => self.arc(center, normal, start, end, sweep),
        }
    }

    pub(super) fn face(
        &mut self,
        geometry: SolvedSurfaceGeometry,
        sense: Sense,
        rings: Vec<Vec<(usize, Sense)>>,
    ) -> Result<(), String> {
        let rings = rings.into_iter().map(|ring| (ring, Vec::new())).collect();
        self.face_with_poles(geometry, sense, rings)
    }

    pub(super) fn face_with_poles(
        &mut self,
        geometry: SolvedSurfaceGeometry,
        sense: Sense,
        rings: Vec<PoledRing>,
    ) -> Result<(), String> {
        let key = self.key()?;
        let surface = SurfaceId::from(ids::csg(kind!("surface"), key.clone()));
        let face = FaceId::from(ids::csg(kind!("face"), key));
        self.surfaces.push(Surface::new(
            surface.clone(),
            SurfaceGeometry::Solved(geometry),
        ));
        let mut loop_ids = Vec::new();
        for (ring, poles) in rings {
            let loop_key = self.key()?;
            let loop_id = LoopId::from(ids::csg(kind!("loop"), loop_key));
            let mut coedges = Vec::new();
            for (edge, coedge_sense) in ring {
                let coedge_key = self.key()?;
                let coedge = CoedgeId::from(ids::csg(kind!("coedge"), coedge_key));
                self.coedges.push(Coedge::new(
                    coedge.clone(),
                    loop_id.clone(),
                    self.edges[edge].id.clone(),
                    coedge.clone(),
                    coedge_sense,
                ));
                coedges.push(coedge);
            }
            let vertex_uses = poles
                .into_iter()
                .map(|(after, vertex)| {
                    AnchoredVertexUse::new(self.vertices[vertex].id.clone(), coedges[after].clone())
                })
                .collect();
            let ring = LoopRing::new(coedges, vertex_uses).map_err(|error| error.to_string())?;
            self.loops.push(Loop {
                id: loop_id.clone(),
                face: face.clone(),
                boundary: LoopBoundary::Ring(ring),
            });
            loop_ids.push(loop_id);
        }
        let mut loop_ids = loop_ids.into_iter();
        let loops = match loop_ids.next() {
            Some(outer) => FaceLoops::classified(outer, loop_ids.collect()),
            None => FaceLoops::unspecified(Vec::new()),
        };
        let shell = self.shell_id();
        self.faces
            .push(Face::new(face, shell, surface, sense, loops));
        self.face_components.push(self.component);
        Ok(())
    }

    pub(super) fn finish(mut self, name: Option<String>) -> Result<BuiltSolid, String> {
        cadmpeg_ir::topology::radial_rings::link(&mut self.coedges);
        let used: std::collections::BTreeSet<&EdgeId> =
            self.coedges.iter().map(|coedge| &coedge.edge).collect();
        self.edges.retain(|edge| used.contains(&edge.id));
        let carriers: std::collections::BTreeSet<CurveId> = self
            .edges
            .iter()
            .filter_map(|edge| edge.carrier.curve().cloned())
            .collect();
        self.curves.retain(|curve| carriers.contains(&curve.id));
        let body = BodyId::from(ids::csg(kind!("body"), self.item));
        let first_region = RegionId::from(ids::csg(kind!("region"), self.item));
        let first_shell = self.shell_id();
        let mut identities = vec![cadmpeg_ir::annotations::AnnotationKey::from(&body)];
        let faces = self.faces.len();
        let mut draft = ModelDraft::new();
        let failed = |error: cadmpeg_check::draft::DraftError| error.to_string();
        let components: std::collections::BTreeSet<usize> =
            self.face_components.iter().copied().collect();
        let mut shell_map = std::collections::BTreeMap::new();
        let mut groups = Vec::new();
        if components.len() <= 1 && components.iter().all(|&component| component == 0) {
            groups.push((first_shell, first_region));
        } else {
            for (index, component) in components.into_iter().enumerate() {
                let pair = if index == 0 {
                    (first_shell.clone(), first_region.clone())
                } else {
                    let shell_key = self.key()?;
                    let region_key = self.key()?;
                    (
                        ShellId::from(ids::csg(kind!("shell"), shell_key)),
                        RegionId::from(ids::csg(kind!("region"), region_key)),
                    )
                };
                shell_map.insert(component, pair.0.clone());
                groups.push(pair);
            }
        }
        for (shell, region) in &groups {
            identities.push(cadmpeg_ir::annotations::AnnotationKey::from(region));
            identities.push(cadmpeg_ir::annotations::AnnotationKey::from(shell));
        }
        for point in self.points {
            identities.push(cadmpeg_ir::annotations::AnnotationKey::from(&point.id));
            draft.insert(point).map_err(failed)?;
        }
        for vertex in self.vertices {
            identities.push(cadmpeg_ir::annotations::AnnotationKey::from(&vertex.id));
            draft.insert(vertex).map_err(failed)?;
        }
        for curve in self.curves {
            identities.push(cadmpeg_ir::annotations::AnnotationKey::from(&curve.id));
            draft.insert(curve).map_err(failed)?;
        }
        for edge in self.edges {
            identities.push(cadmpeg_ir::annotations::AnnotationKey::from(&edge.id));
            draft.insert(edge).map_err(failed)?;
        }
        for coedge in self.coedges {
            identities.push(cadmpeg_ir::annotations::AnnotationKey::from(&coedge.id));
            draft.insert(coedge).map_err(failed)?;
        }
        for face_loop in self.loops {
            identities.push(cadmpeg_ir::annotations::AnnotationKey::from(&face_loop.id));
            draft.insert(face_loop).map_err(failed)?;
        }
        for surface in self.surfaces {
            identities.push(cadmpeg_ir::annotations::AnnotationKey::from(&surface.id));
            draft.insert(surface).map_err(failed)?;
        }
        for (mut face, component) in self.faces.into_iter().zip(self.face_components) {
            if let Some(shell) = shell_map.get(&component) {
                face.shell = shell.clone();
            }
            identities.push(cadmpeg_ir::annotations::AnnotationKey::from(&face.id));
            draft.insert(face).map_err(failed)?;
        }
        for (shell, region) in groups {
            draft
                .insert(Shell::new(shell.clone(), region.clone()))
                .map_err(failed)?;
            draft
                .insert(Region::new(region, body.clone(), vec![shell]))
                .map_err(failed)?;
        }
        draft
            .insert(Body {
                name,
                ..Body::new(body.clone(), BodyKind::Solid)
            })
            .map_err(failed)?;
        Ok(BuiltSolid {
            draft,
            body,
            identities,
            faces,
        })
    }
}

fn in_plane(vector: Vector3, normal: Vector3) -> Vector3 {
    let proj = normal.scale(normal.dot(vector));
    Vector3::new(vector.x - proj.x, vector.y - proj.y, vector.z - proj.z)
}

fn sense_of(forward: bool) -> Sense {
    if forward {
        Sense::Forward
    } else {
        Sense::Reversed
    }
}

fn plane(origin: Point3, normal: Vector3) -> Result<SolvedSurfaceGeometry, String> {
    let normal = UnitVector3::normalized(normal).ok_or("a plane has a zero normal")?;
    let reference = ReferenceRule::STEP_CSG.direction(normal);
    PlaneSurface::try_new(origin, *normal.as_raw(), *reference.as_raw())
        .map(SolvedSurfaceGeometry::Plane)
        .map_err(str::to_owned)
}

fn loop_edges(
    builder: &mut SolidBuilder,
    loops: &[Vec<Segment>],
) -> Result<Vec<Vec<usize>>, String> {
    let mut edges = Vec::new();
    for profile_loop in loops {
        let starts = loop_vertices(builder, profile_loop)?;
        let mut ring = Vec::new();
        for (index, segment) in profile_loop.iter().enumerate() {
            let end_index = index
                .checked_add(1)
                .and_then(|n| n.checked_rem(starts.len()))
                .ok_or("loop vertex index overflow")?;
            let end = starts[end_index];
            ring.push(builder.segment_edge(segment, starts[index], end)?);
        }
        edges.push(ring);
    }
    Ok(edges)
}

fn loop_vertices(
    builder: &mut SolidBuilder,
    profile_loop: &[Segment],
) -> Result<Vec<usize>, String> {
    profile_loop
        .iter()
        .map(|segment| builder.vertex(segment.start()))
        .collect()
}

fn assign_components<T>(groups: &[Vec<usize>], loops: &[T]) -> Vec<usize> {
    let mut component_of_loop = vec![0; loops.len()];
    for (group_index, group) in groups.iter().enumerate() {
        for &loop_index in group {
            component_of_loop[loop_index] = group_index;
        }
    }
    component_of_loop
}

fn oriented_rings(edges: &[Vec<usize>], group: &[usize], sense: Sense) -> Vec<Vec<(usize, Sense)>> {
    group
        .iter()
        .map(|&index| {
            let mut oriented: Vec<_> = edges[index].iter().map(|&edge| (edge, sense)).collect();
            if sense == Sense::Reversed {
                oriented.reverse();
            }
            oriented
        })
        .collect()
}

pub(super) fn extrude(
    builder: &mut SolidBuilder,
    profile: &Profile,
    direction: Vector3,
    depth: f64,
) -> Result<(), String> {
    let along = profile.normal.dot(direction);
    if along == 0.0 {
        return Err("the extrusion direction lies in the profile plane".to_owned());
    }
    let bottom_normal = profile.normal.scale(-along.signum());
    let (origin, normal) = (profile.origin, profile.normal);
    let (profile, groups) = profile
        .mapped(
            origin,
            normal,
            |point| point.translated(normal, -normal.dot(point.vector_from(origin))),
            |_| None,
        )
        .oriented_groups(bottom_normal);
    let offset = direction.scale(depth);
    let place = |point: Point3| point.translated(offset, 1.0);
    let keep = |vector: Vector3| vector;
    let top_loops: Vec<Vec<Segment>> = profile
        .loops
        .iter()
        .map(|profile_loop| {
            profile_loop
                .iter()
                .map(|segment| segment.moved(&place, &keep))
                .collect()
        })
        .collect();
    let bottom = loop_edges(builder, &profile.loops)?;
    let top = loop_edges(builder, &top_loops)?;
    let component_of_loop = assign_components(&groups, &profile.loops);
    for (group_index, group) in groups.iter().enumerate() {
        builder.set_component(group_index);
        builder.face(
            plane(profile.origin, bottom_normal)?,
            Sense::Forward,
            oriented_rings(&bottom, group, Sense::Forward),
        )?;
        builder.face(
            plane(place(profile.origin), bottom_normal.scale(-1.0))?,
            Sense::Forward,
            oriented_rings(&top, group, Sense::Reversed),
        )?;
    }
    for (loop_index, profile_loop) in profile.loops.iter().enumerate() {
        builder.set_component(component_of_loop[loop_index]);
        let count = profile_loop.len();
        let mut rails = Vec::with_capacity(count);
        for segment in profile_loop {
            let start = builder.vertex(segment.start())?;
            let end = builder.vertex(place(segment.start()))?;
            rails.push(builder.line(start, end)?);
        }
        for (index, segment) in profile_loop.iter().enumerate() {
            let tangent = segment
                .tangent_at(0.5)
                .ok_or("a profile segment has no direction")?;
            let outward = direction.cross(tangent);
            let geometry = match *segment {
                Segment::Line { start, .. } => plane(start, outward)?,
                Segment::Arc {
                    center,
                    normal,
                    radius,
                    ..
                } => {
                    let parallel = unit(normal).map_or(0.0, |normal| normal.dot(direction).abs());
                    if (1.0 - parallel).abs() > ARC_AXIS_PARALLEL_TOLERANCE {
                        return Err(
                            "an arc extruded off its circle's axis sweeps an elliptic cylinder"
                                .to_owned(),
                        );
                    }
                    let radial = in_plane(segment.point_at(0.5).vector_from(center), direction);
                    let reference = unit(radial).ok_or("an arc has zero radius")?;
                    let surface = CylinderSurface::try_new(center, direction, reference, radius)
                        .map_err(str::to_owned)?;
                    let forward = outward.dot(radial) > 0.0;
                    builder.face(
                        SolvedSurfaceGeometry::Cylinder(surface),
                        sense_of(forward),
                        vec![side_ring(
                            bottom[loop_index][index],
                            rails[index],
                            top[loop_index][index],
                            rails[index
                                .checked_add(1)
                                .and_then(|n| n.checked_rem(count))
                                .ok_or("rail index overflow")?],
                        )],
                    )?;
                    continue;
                }
            };
            builder.face(
                geometry,
                Sense::Forward,
                vec![side_ring(
                    bottom[loop_index][index],
                    rails[index],
                    top[loop_index][index],
                    rails[index
                        .checked_add(1)
                        .and_then(|n| n.checked_rem(count))
                        .ok_or("rail index overflow")?],
                )],
            )?;
        }
    }
    builder.set_component(0);
    Ok(())
}

fn side_ring(
    segment: usize,
    start_rail: usize,
    moved: usize,
    end_rail: usize,
) -> Vec<(usize, Sense)> {
    vec![
        (segment, Sense::Reversed),
        (start_rail, Sense::Forward),
        (moved, Sense::Forward),
        (end_rail, Sense::Reversed),
    ]
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Axis {
    pub(super) point: Point3,
    pub(super) direction: Vector3,
}

impl Axis {
    fn radial(&self, point: Point3) -> Vector3 {
        let offset = point.vector_from(self.point);
        let proj = self.direction.scale(offset.dot(self.direction));
        Vector3::new(offset.x - proj.x, offset.y - proj.y, offset.z - proj.z)
    }

    fn height(&self, point: Point3) -> f64 {
        point.vector_from(self.point).dot(self.direction)
    }

    fn foot(&self, point: Point3) -> Point3 {
        self.point.translated(self.direction, self.height(point))
    }
}

/// The solid swept by turning `profile` about `axis` through `angle`
/// radians, counterclockwise about the axis direction. The profile lies in a
/// plane through the axis, on one side of it.
pub(super) fn revolve(
    builder: &mut SolidBuilder,
    profile: &Profile,
    axis: Axis,
    angle: f64,
) -> Result<(), String> {
    let samples = profile.sample_points();
    let away = samples
        .iter()
        .map(|point| axis.radial(*point))
        .max_by(|left, right| left.norm().total_cmp(&right.norm()))
        .and_then(unit)
        .ok_or("the profile lies on the revolution axis")?;
    let tolerance = builder
        .tolerance
        .max(PROFILE_RELATIVE_RESOLUTION * diagonal(&samples));
    let sweep_direction = axis.direction.cross(away);
    for point in &samples {
        let offset = point.vector_from(axis.point);
        if offset.dot(sweep_direction).abs() > tolerance {
            return Err("the profile plane does not contain the revolution axis".to_owned());
        }
    }
    let distances = samples.iter().map(|point| axis.radial(*point).dot(away));
    if Side::of_values(distances, tolerance) == Side::Both {
        return Err("the profile crosses the revolution axis".to_owned());
    }
    let cap_normal = sweep_direction.scale(-1.0);
    let (profile, groups) = meridian(profile, axis, away, tolerance).oriented_groups(cap_normal);
    let full = is_full_turn(angle, FULL_TURN_RELATIVE_TOLERANCE * TAU);
    let turned = Turn::new(
        UnitVector3::normalized(axis.direction).ok_or("the revolution axis has no direction")?,
        angle,
    );
    let place = |point: Point3| turned.point(axis.point, point);
    let spin = |vector: Vector3| turned.vector(vector);
    let on_axis = |point: Point3| axis.radial(point).norm() <= tolerance;
    let start = loop_edges(builder, &profile.loops)?;
    let end = if full {
        start.clone()
    } else {
        let mut end = Vec::with_capacity(start.len());
        for (profile_loop, start_ring) in profile.loops.iter().zip(&start) {
            let moved: Vec<Segment> = profile_loop
                .iter()
                .map(|segment| segment.moved(&place, &spin))
                .collect();
            let starts = loop_vertices(builder, &moved)?;
            let mut ring = Vec::with_capacity(start_ring.len());
            for (index, (segment, &edge)) in profile_loop.iter().zip(start_ring).enumerate() {
                let fixed = matches!(segment, Segment::Line { .. })
                    && on_axis(segment.start())
                    && on_axis(segment.end());
                ring.push(if fixed {
                    edge
                } else {
                    builder.segment_edge(
                        &moved[index],
                        starts[index],
                        starts[index
                            .checked_add(1)
                            .and_then(|n| n.checked_rem(starts.len()))
                            .ok_or("loop vertex index overflow")?],
                    )?
                });
            }
            end.push(ring);
        }
        end
    };
    let component_of_loop = assign_components(&groups, &profile.loops);
    if !full {
        for (group_index, group) in groups.iter().enumerate() {
            builder.set_component(group_index);
            builder.face(
                plane(profile.origin, cap_normal)?,
                Sense::Forward,
                oriented_rings(&start, group, Sense::Forward),
            )?;
            builder.face(
                plane(place(profile.origin), spin(cap_normal).scale(-1.0))?,
                Sense::Forward,
                oriented_rings(&end, group, Sense::Reversed),
            )?;
        }
    }
    for (loop_index, profile_loop) in profile.loops.iter().enumerate() {
        builder.set_component(component_of_loop[loop_index]);
        let count = profile_loop.len();
        let mut rails = Vec::with_capacity(count);
        for segment in profile_loop {
            let point = segment.start();
            if on_axis(point) {
                rails.push(None);
                continue;
            }
            let from = builder.vertex(point)?;
            let to = if full {
                from
            } else {
                builder.vertex(place(point))?
            };
            rails.push(Some(builder.arc(
                axis.foot(point),
                axis.direction,
                from,
                to,
                angle,
            )?));
        }
        for (index, segment) in profile_loop.iter().enumerate() {
            if matches!(segment, Segment::Line { .. })
                && on_axis(segment.start())
                && on_axis(segment.end())
            {
                continue;
            }
            let start_pole = match rails[index] {
                Some(_) => None,
                None => Some(builder.vertex(segment.start())?),
            };
            let next_rail = index
                .checked_add(1)
                .and_then(|n| n.checked_rem(count))
                .ok_or("rail index overflow")?;
            let end_pole = match rails[next_rail] {
                Some(_) => None,
                None => Some(builder.vertex(segment.end())?),
            };
            let mut ring = vec![(start[loop_index][index], Sense::Reversed, start_pole)];
            if let Some(rail) = rails[index] {
                ring.push((rail, Sense::Forward, None));
            }
            ring.push((end[loop_index][index], Sense::Forward, end_pole));
            if let Some(rail) = rails[next_rail] {
                ring.push((rail, Sense::Reversed, None));
            }
            if end_pole.is_some() && start_pole.is_none() {
                ring.rotate_left(1);
            }
            let poles = ring
                .iter()
                .enumerate()
                .filter_map(|(position, entry)| entry.2.map(|pole| (position, pole)))
                .collect();
            let coedges = ring.iter().map(|entry| (entry.0, entry.1)).collect();
            let (geometry, sense) = revolved_surface(segment, axis, sweep_direction, tolerance)?;
            builder.face_with_poles(geometry, sense, vec![(coedges, poles)])?;
        }
    }
    builder.set_component(0);
    Ok(())
}

fn diagonal(points: &[Point3]) -> f64 {
    let mut low = [f64::INFINITY; 3];
    let mut high = [f64::NEG_INFINITY; 3];
    for point in points {
        for (axis, value) in [point.x, point.y, point.z].into_iter().enumerate() {
            low[axis] = low[axis].min(value);
            high[axis] = high[axis].max(value);
        }
    }
    (0..3)
        .map(|axis| (high[axis] - low[axis]).max(0.0).powi(2))
        .sum::<f64>()
        .sqrt()
}

fn ord_bits(value: f64) -> u64 {
    let bits = if value == 0.0 { 0.0 } else { value }.to_bits();
    if bits >> 63 != 0 {
        !bits
    } else {
        bits ^ (1 << 63)
    }
}

fn meridian(profile: &Profile, axis: Axis, away: Vector3, tolerance: f64) -> Profile {
    let mut next_order = 0usize;
    let mut snap = |values: &mut BTreeMap<u64, (usize, f64)>, value: f64| {
        if !value.is_finite() {
            return value;
        }
        let best = values
            .range(ord_bits(value - tolerance)..=ord_bits(value + tolerance))
            .map(|(_, &entry)| entry)
            .min_by_key(|&(order, _)| order);
        if let Some((_, known)) = best {
            return known;
        }
        let order = next_order;
        next_order = next_order.checked_add(1).unwrap_or(next_order);
        values.entry(ord_bits(value)).or_insert((order, value));
        value
    };
    let point_key = |point: Point3| {
        let bits = |v: f64| {
            if v == 0.0 {
                0.0_f64.to_bits()
            } else {
                v.to_bits()
            }
        };
        [bits(point.x), bits(point.y), bits(point.z)]
    };
    let mut radii = BTreeMap::new();
    let mut heights = BTreeMap::new();
    snap(&mut radii, 0.0);
    let mut points = profile.sample_points();
    for segment in profile.loops.iter().flatten() {
        if let Segment::Arc { center, .. } = segment {
            points.push(*center);
        }
    }
    let mut table = HashMap::with_capacity(points.len());
    for point in points {
        let radius = snap(&mut radii, axis.radial(point).norm());
        let height = snap(&mut heights, axis.height(point));
        table.entry(point_key(point)).or_insert((radius, height));
    }
    let place = |point: Point3| {
        let (radius, height) = table
            .get(&point_key(point))
            .copied()
            .unwrap_or_else(|| (axis.radial(point).norm(), axis.height(point)));
        axis.point
            .translated(axis.direction, height)
            .translated(away, radius)
    };
    let on_axis =
        |point: Point3| (axis.radial(place(point)).norm() <= tolerance).then_some(axis.direction);
    profile.mapped(axis.point, axis.direction.cross(away), place, on_axis)
}

fn revolved_surface(
    segment: &Segment,
    axis: Axis,
    sweep_direction: Vector3,
    tolerance: f64,
) -> Result<(SolvedSurfaceGeometry, Sense), String> {
    let tangent = segment
        .tangent_at(0.5)
        .ok_or("a profile segment has no direction")?;
    let outward = sweep_direction.cross(tangent);
    let middle = segment.point_at(0.5);
    let reference = unit(axis.radial(middle)).ok_or("a profile segment lies on the axis")?;
    match *segment {
        Segment::Line { start, end } => {
            let (radius_start, radius_end) = (axis.radial(start).norm(), axis.radial(end).norm());
            let (height_start, height_end) = (axis.height(start), axis.height(end));
            if (height_end - height_start).abs() <= tolerance {
                let normal = axis.direction;
                let surface = PlaneSurface::try_new(axis.foot(start), normal, reference)
                    .map_err(str::to_owned)?;
                return Ok((
                    SolvedSurfaceGeometry::Plane(surface),
                    sense_of(outward.dot(normal) > 0.0),
                ));
            }
            if (radius_end - radius_start).abs() <= tolerance {
                let surface =
                    CylinderSurface::try_new(axis.point, axis.direction, reference, radius_start)
                        .map_err(str::to_owned)?;
                return Ok((
                    SolvedSurfaceGeometry::Cylinder(surface),
                    sense_of(outward.dot(reference) > 0.0),
                ));
            }
            let slope = (radius_end - radius_start) / (height_end - height_start);
            let surface = ConeSurface::try_new(
                axis.foot(start),
                axis.direction,
                reference,
                radius_start,
                1.0,
                slope.atan(),
            )
            .map_err(str::to_owned)?;
            let proj = axis.direction.scale(slope);
            let natural = Vector3::new(
                reference.x - proj.x,
                reference.y - proj.y,
                reference.z - proj.z,
            );
            Ok((
                SolvedSurfaceGeometry::Cone(surface),
                sense_of(outward.dot(natural) > 0.0),
            ))
        }
        Segment::Arc { center, radius, .. } => {
            let natural = middle.vector_from(center);
            let sense = sense_of(outward.dot(natural) > 0.0);
            let major = axis.radial(center).norm();
            if major <= tolerance {
                let surface = SphereSurface::try_new(center, axis.direction, reference, radius)
                    .map_err(str::to_owned)?;
                return Ok((SolvedSurfaceGeometry::Sphere(surface), sense));
            }
            let tube_reference =
                unit(axis.radial(center)).ok_or("an arc centre lies on the axis")?;
            let surface = TorusSurface::try_new(
                axis.foot(center),
                axis.direction,
                tube_reference,
                major,
                radius,
            )
            .map_err(str::to_owned)?;
            Ok((SolvedSurfaceGeometry::Torus(surface), sense))
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) enum ProfilePlane {
    Xy,
    Xz,
}

impl ProfilePlane {
    fn point(self, frame: &Frame, u: f64, v: f64) -> Point3 {
        match self {
            Self::Xy => frame.point(u, v, 0.0),
            Self::Xz => frame.point(u, 0.0, v),
        }
    }

    fn normal(self, frame: &Frame) -> Vector3 {
        match self {
            Self::Xy => frame.z,
            Self::Xz => frame.y,
        }
    }
}

pub(super) fn polygon_profile(frame: &Frame, plane: ProfilePlane, corners: &[[f64; 2]]) -> Profile {
    let points: Vec<Point3> = corners
        .iter()
        .map(|&[u, v]| plane.point(frame, u, v))
        .collect();
    closed_polyline(frame.origin, plane.normal(frame), &points)
}

fn closed_polyline(origin: Point3, normal: Vector3, points: &[Point3]) -> Profile {
    let count = points.len();
    let loop_segments = (0..count)
        .filter_map(|index| {
            let next = index.checked_add(1)?.checked_rem(count)?;
            Some(Segment::Line {
                start: *points.get(index)?,
                end: *points.get(next)?,
            })
        })
        .collect();
    Profile {
        origin,
        normal,
        loops: vec![loop_segments],
    }
}

pub(super) fn circle_profile(
    frame: &Frame,
    plane: ProfilePlane,
    center_x: f64,
    radius: f64,
) -> Profile {
    let center = frame.point(center_x, 0.0, 0.0);
    let normal = plane.normal(frame);
    Profile {
        origin: frame.origin,
        normal,
        loops: vec![vec![Segment::Arc {
            center,
            normal,
            radius,
            start: frame.point(center_x + radius, 0.0, 0.0),
            sweep: TAU,
        }]],
    }
}

pub(super) fn half_disc_profile(frame: &Frame, radius: f64) -> Profile {
    let south = frame.point(0.0, 0.0, -radius);
    let north = frame.point(0.0, 0.0, radius);
    Profile {
        origin: frame.origin,
        normal: frame.y,
        loops: vec![vec![
            Segment::Arc {
                center: frame.origin,
                normal: frame.y.scale(-1.0),
                radius,
                start: south,
                sweep: std::f64::consts::PI,
            },
            Segment::Line {
                start: north,
                end: south,
            },
        ]],
    }
}

pub(super) fn frame_axis(frame: &Frame) -> Axis {
    Axis {
        point: frame.origin,
        direction: frame.z,
    }
}
