// SPDX-License-Identifier: Apache-2.0
//! The extents of bodies and of product definitions.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::ResourceLimit;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode::curve_point_solved;
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::ids::{BodyId, EdgeId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::products::{Occurrence, ProductDefinition};
use cadmpeg_ir::topology::Face;
use cadmpeg_ir::transform::Transform;

use super::super::instances::ProductGraph;
use super::super::Builder;

const SAMPLES: u32 = 16;

#[derive(Clone, Copy)]
pub(super) struct Extent([[f64; 2]; 3]);

impl Extent {
    const EMPTY: Self = Self([[f64::INFINITY, f64::NEG_INFINITY]; 3]);

    fn hold(&mut self, point: Point3) {
        for (side, value) in self.0.iter_mut().zip([point.x, point.y, point.z]) {
            *side = [side[0].min(value), side[1].max(value)];
        }
    }

    fn hold_ball(&mut self, center: Point3, radius: f64) {
        let reach = radius.abs();
        for value in [-reach, reach] {
            self.hold(Point3::new(
                center.x + value,
                center.y + value,
                center.z + value,
            ));
        }
    }

    pub(super) fn is_empty(self) -> bool {
        self.0[0][0] > self.0[0][1]
    }

    pub(super) fn centre(self) -> Point3 {
        let [x, y, z] = self.0.map(|[low, high]| f64::midpoint(low, high));
        Point3::new(x, y, z)
    }

    fn corners(self) -> impl Iterator<Item = Point3> {
        let [x, y, z] = self.0;
        let corners = if self.is_empty() { 0..0 } else { 0..8_usize };
        corners.map(move |at| Point3::new(x[at & 1], y[(at >> 1) & 1], z[at >> 2]))
    }

    pub(super) fn along(self, origin: Point3, axes: [Vector3; 3]) -> [[f64; 2]; 3] {
        let mut along = Self::EMPTY;
        for corner in self.corners() {
            let offset = corner.vector_from(origin);
            let [x, y, z] = axes.map(|axis| axis.dot(offset));
            along.hold(Point3::new(x, y, z));
        }
        along.0
    }
}

#[derive(Clone, Copy)]
pub(super) struct Bounds {
    pub(super) part: Extent,
    pub(super) hull: Extent,
}

impl Bounds {
    pub(super) const EMPTY: Self = Self {
        part: Extent::EMPTY,
        hull: Extent::EMPTY,
    };

    fn hold(&mut self, point: Point3) {
        self.part.hold(point);
        self.hull.hold(point);
    }

    pub(super) fn add(&mut self, other: Self, placement: Option<Transform>) -> Option<()> {
        for (extent, other) in [(&mut self.part, other.part), (&mut self.hull, other.hull)] {
            for corner in other.corners() {
                extent.hold(match placement {
                    Some(placement) => placement.apply_point(corner)?.get(),
                    None => corner,
                });
            }
        }
        Some(())
    }
}

pub(super) struct Extents<'a> {
    definitions: HashMap<&'a str, &'a ProductDefinition>,
    occurrences: HashMap<&'a str, &'a Occurrence>,
    bodies: HashMap<&'a str, Option<Bounds>>,
    contents: HashMap<&'a str, Option<Bounds>>,
    pub(super) refusal: Option<ResourceLimit>,
}

impl<'a> Extents<'a> {
    /// Measures the definitions as `graph` writes them.
    pub(super) fn new(graph: &'a ProductGraph<'_>) -> Self {
        Self {
            definitions: graph
                .definitions
                .iter()
                .map(|definition| (definition.id.as_str(), &**definition))
                .collect(),
            occurrences: graph
                .occurrences
                .iter()
                .map(|occurrence| (occurrence.id.as_str(), &**occurrence))
                .collect(),
            bodies: HashMap::new(),
            contents: HashMap::new(),
            refusal: None,
        }
    }

    pub(super) fn definition(&self, id: &str) -> Option<&'a ProductDefinition> {
        self.definitions.get(id).copied()
    }

    pub(super) fn occurrence(&self, id: &str) -> Option<&'a Occurrence> {
        self.occurrences.get(id).copied()
    }

    pub(super) fn of_bodies(
        &mut self,
        b: &Builder<'_>,
        bodies: impl IntoIterator<Item = &'a str>,
    ) -> Option<Bounds> {
        let mut bounds = Bounds::EMPTY;
        for id in bodies {
            let refusal = &mut self.refusal;
            let body = self.bodies.entry(id);
            let body = *body.or_insert_with(|| of_body(b, id, refusal));
            bounds.add(body?, None)?;
        }
        Some(bounds)
    }

    pub(super) fn of_definition(&mut self, b: &Builder<'_>, id: &'a str) -> Option<Bounds> {
        let mut open = HashSet::new();
        let mut path = vec![id];
        while let Some(id) = path.last().copied() {
            if self.contents.contains_key(id) {
                path.pop();
            } else if open.insert(id) {
                path.extend(self.placed(id).filter_map(|occurrence| {
                    let prototype = occurrence.prototype.as_str();
                    (!open.contains(prototype)).then_some(prototype)
                }));
            } else {
                let content = self.content(b, id);
                self.contents.insert(id, content);
                path.pop();
            }
        }
        self.contents.get(id).copied().flatten()
    }

    fn placed(&self, id: &str) -> impl Iterator<Item = &'a Occurrence> + use<'_, 'a> {
        let definition = self.definition(id);
        let occurrences = definition.into_iter().flat_map(|one| &one.occurrences);
        occurrences.filter_map(|id| self.occurrences.get(id.as_str()).copied())
    }

    fn content(&mut self, b: &Builder<'_>, id: &'a str) -> Option<Bounds> {
        let definition = self.definition(id)?;
        let bodies = definition.bodies.iter().map(BodyId::as_str);
        let mut bounds = self.of_bodies(b, bodies)?;
        for occurrence in self.placed(id) {
            let content = *self.contents.get(occurrence.prototype.as_str())?;
            bounds.add(content?, occurrence.transform)?;
        }
        Some(bounds)
    }
}

fn of_body(b: &Builder<'_>, id: &str, refusal: &mut Option<ResourceLimit>) -> Option<Bounds> {
    let body = b.bodies.get(id).copied()?;
    let mut bounds = Bounds::EMPTY;
    let mut edges = HashSet::new();
    for shell in b
        .children
        .complete_body_shells(&body.id)?
        .into_iter()
        .flatten()
    {
        let shell = b.shells.get(shell.as_str()).copied()?;
        if shell.subds().next().is_some() {
            return None;
        }
        edges.extend(shell.wire_edges().map(EdgeId::as_str));
        for vertex in shell.free_vertices() {
            vertex_bounds(b, vertex.as_str(), &mut bounds)?;
        }
        for face in b.children.stated_shell_faces(&shell.id) {
            face_bounds(b, face, &mut edges, &mut bounds)?;
        }
    }
    for edge in edges {
        match edge_bounds(b, edge, &mut bounds) {
            Ok(known) => known?,
            Err(limit) => {
                refusal.get_or_insert(limit);
                return None;
            }
        }
    }
    let mut placed = Bounds::EMPTY;
    placed.add(bounds, body.transform)?;
    Some(placed)
}

fn face_bounds<'a>(
    b: &Builder<'a>,
    face: &Face,
    edges: &mut HashSet<&'a str>,
    bounds: &mut Bounds,
) -> Option<()> {
    let mut uses = HashMap::<&str, Option<()>>::new();
    for id in face.loops.stated() {
        let boundary = b.loops.get(id.as_str()).copied()?;
        for vertex in boundary.vertices() {
            vertex_bounds(b, vertex.as_str(), bounds)?;
        }
        for coedge in boundary.coedges() {
            let edge = b.coedges.get(coedge.as_str()).copied()?.edge.as_str();
            cadmpeg_core::decode::insert_unique(&mut uses, edge, ());
        }
    }
    let covered = uses.iter().all(|(edge, single)| {
        let curve = b.edges.get(edge).and_then(|edge| edge.curve());
        let curve = curve.and_then(|curve| b.curves.get(curve.as_str()));
        let pole = curve.is_none_or(|curve| {
            matches!(
                curve.geometry.solved(),
                Some(SolvedCurveGeometry::Degenerate(_))
            )
        });
        pole || single.is_none()
    });
    edges.extend(uses.into_keys());
    let surface = b.surfaces.get(face.surface.as_str())?;
    let ball = match surface.geometry.solved()? {
        SolvedSurfaceGeometry::Plane(_)
        | SolvedSurfaceGeometry::Cylinder(_)
        | SolvedSurfaceGeometry::Cone(_) => None,
        SolvedSurfaceGeometry::Sphere(sphere) => {
            Some((sphere.center().get(), sphere.radius().get()))
        }
        SolvedSurfaceGeometry::Torus(torus) => {
            let radius = torus.major_radius().get() + torus.minor_radius().get().abs();
            Some((torus.center().get(), radius))
        }
        SolvedSurfaceGeometry::Nurbs(nurbs) => {
            for pole in nurbs.poles() {
                bounds.hull.hold(pole.get());
            }
            None
        }
        SolvedSurfaceGeometry::Polygonal(mesh) => {
            for vertex in mesh.vertices() {
                bounds.hull.hold(vertex.get());
            }
            None
        }
        _ => return None,
    };
    if let Some((center, radius)) = ball {
        bounds.hull.hold_ball(center, radius);
        if covered {
            bounds.part.hold_ball(center, radius);
        }
    }
    Some(())
}

fn vertex_bounds(b: &Builder<'_>, id: &str, bounds: &mut Bounds) -> Option<()> {
    let vertex = b.vertices.get(id)?;
    let point = b.points.get(vertex.point.as_str())?;
    bounds.hold(point.position().get());
    Some(())
}

fn edge_bounds(
    b: &Builder<'_>,
    id: &str,
    bounds: &mut Bounds,
) -> Result<Option<()>, ResourceLimit> {
    let Some((curve, range)) = carrier_bounds(b, id, bounds) else {
        return Ok(None);
    };
    if let Some((curve, [start, end])) = curve.zip(range) {
        for sample in 0..=SAMPLES {
            let part = f64::from(sample) / f64::from(SAMPLES);
            let at = start + (end - start) * part;
            let admission = EvaluationAdmission::Write(b.context);
            if let Some(point) = finite_or_refusal(curve_point_solved(admission, curve, at))? {
                bounds.hold(point.get());
            }
        }
    }
    Ok(Some(()))
}

fn carrier_bounds<'a>(
    b: &Builder<'a>,
    id: &str,
    bounds: &mut Bounds,
) -> Option<(Option<&'a SolvedCurveGeometry>, Option<[f64; 2]>)> {
    let edge = b.edges.get(id).copied()?;
    for vertex in edge.vertices() {
        vertex_bounds(b, vertex.as_str(), bounds)?;
    }
    let Some(curve) = edge.curve() else {
        return Some((None, None));
    };
    let curve = b.curves.get(curve.as_str())?.geometry.solved()?;
    let range = edge.param_range().map(|range| *range.as_raw());
    let range = match curve {
        SolvedCurveGeometry::Line(_) | SolvedCurveGeometry::Degenerate(_) => None,
        SolvedCurveGeometry::Circle(circle) => {
            let (center, radius) = (circle.center().get(), circle.radius().get());
            bounds.hull.hold_ball(center, radius);
            range.or(Some([0.0, std::f64::consts::TAU]))
        }
        SolvedCurveGeometry::Ellipse(ellipse) => {
            let radius = ellipse.major_radius().get();
            bounds.hull.hold_ball(ellipse.center().get(), radius);
            range.or(Some([0.0, std::f64::consts::TAU]))
        }
        SolvedCurveGeometry::Nurbs(nurbs) => {
            for pole in nurbs.control_points() {
                bounds.hull.hold(pole.get());
            }
            range
        }
        SolvedCurveGeometry::Polyline(polyline) => {
            for point in polyline.points() {
                bounds.hull.hold(point.get());
            }
            range
        }
        SolvedCurveGeometry::Parabola(_)
        | SolvedCurveGeometry::Hyperbola(_)
        | SolvedCurveGeometry::Composite { .. }
        | SolvedCurveGeometry::Transformed(_) => Some(range?),
        SolvedCurveGeometry::Unknown { .. } => return None,
    };
    Some((Some(curve), range))
}
