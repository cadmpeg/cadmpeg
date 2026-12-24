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
use cadmpeg_ir::CadIr;

use super::super::Builder;

/// The points of an edge that its extent holds.
const SAMPLES: u32 = 16;

/// A box parallel to the axes of its frame.
#[derive(Clone, Copy)]
pub(super) struct Extent([[f64; 2]; 3]);

impl Extent {
    const EMPTY: Self = Self([[f64::INFINITY, f64::NEG_INFINITY]; 3]);

    fn hold(&mut self, point: Point3) {
        for (side, value) in self.0.iter_mut().zip([point.x, point.y, point.z]) {
            *side = [side[0].min(value), side[1].max(value)];
        }
    }

    /// Holds each point that is nearer to `center` than `radius`.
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

    /// The corners of the box, none of an empty one.
    fn corners(self) -> impl Iterator<Item = Point3> {
        let [x, y, z] = self.0;
        let corners = if self.is_empty() { 0..0 } else { 0..8_usize };
        corners.map(move |at| Point3::new(x[at & 1], y[(at >> 1) & 1], z[at >> 2]))
    }

    /// The extent along each of `axes` from `origin`.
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

/// What a shape reaches.
#[derive(Clone, Copy)]
pub(super) struct Bounds {
    /// What is known to lie on the shape, so that its centre is near the shape.
    pub(super) part: Extent,
    /// The whole shape, and what its untrimmed carriers reach beyond it.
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

    /// Adds `other` at `placement`.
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

/// The extents of the bodies and the definitions, each computed once. `None` is
/// an extent that is not known.
pub(super) struct Extents<'a> {
    definitions: HashMap<&'a str, &'a ProductDefinition>,
    occurrences: HashMap<&'a str, &'a Occurrence>,
    bodies: HashMap<&'a str, Option<Bounds>>,
    contents: HashMap<&'a str, Option<Bounds>>,
    /// The limit that ended an evaluation.
    pub(super) refusal: Option<ResourceLimit>,
}

impl<'a> Extents<'a> {
    pub(super) fn new(ir: &'a CadIr) -> Self {
        let absent = ir.rolled_back_occurrences();
        Self {
            definitions: ir
                .model
                .product_definitions
                .iter()
                .map(|definition| (definition.id.as_str(), definition))
                .collect(),
            occurrences: ir
                .model
                .occurrences
                .iter()
                .filter(|occurrence| !absent.contains(&occurrence.id))
                .map(|occurrence| (occurrence.id.as_str(), occurrence))
                .collect(),
            bodies: HashMap::new(),
            contents: HashMap::new(),
            refusal: None,
        }
    }

    pub(super) fn definition(&self, id: &str) -> Option<&'a ProductDefinition> {
        self.definitions.get(id).copied()
    }

    /// The extent of `bodies` in the coordinates of their definition.
    pub(super) fn of_bodies(
        &mut self,
        b: &Builder<'a>,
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

    /// The extent of a definition with its occurrences.
    pub(super) fn of_definition(&mut self, b: &Builder<'a>, id: &'a str) -> Option<Bounds> {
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
        occurrences
            .filter_map(|id| self.occurrences.get(id.as_str()).copied())
            .filter(|occurrence| occurrence.suppressed != Some(true))
    }

    /// The extent of a definition whose prototypes have one.
    fn content(&mut self, b: &Builder<'a>, id: &'a str) -> Option<Bounds> {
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
    for region in b.children.complete_body_regions(&body.id)? {
        for shell in b.children.complete_shells(region)? {
            let shell = b.shells.get(shell.as_str()).copied()?;
            if shell.subds().next().is_some() {
                return None;
            }
            edges.extend(shell.wire_edges().map(EdgeId::as_str));
            for vertex in shell.free_vertices() {
                vertex_bounds(b, vertex.as_str(), &mut bounds)?;
            }
            for face in b.children.complete_shell_faces(&shell.id)? {
                face_bounds(b, face, &mut edges, &mut bounds)?;
            }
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

/// Holds the vertices and the surface of a face, and lists its edges.
fn face_bounds<'a>(
    b: &Builder<'a>,
    face: &Face,
    edges: &mut HashSet<&'a str>,
    bounds: &mut Bounds,
) -> Option<()> {
    let mut uses = HashMap::<&str, usize>::new();
    for id in face.loops.stated() {
        let boundary = b.loops.get(id.as_str()).copied()?;
        for vertex in boundary.vertices() {
            vertex_bounds(b, vertex.as_str(), bounds)?;
        }
        for coedge in boundary.coedges() {
            let edge = b.coedges.get(coedge.as_str()).copied()?.edge.as_str();
            *uses.entry(edge).or_default() += 1;
        }
    }
    // A closed surface is covered where each boundary is a seam or a pole.
    let covered = uses.iter().all(|(edge, uses)| {
        let curve = b.edges.get(edge).and_then(|edge| edge.curve());
        let curve = curve.and_then(|curve| b.curves.get(curve.as_str()));
        let pole = curve.is_none_or(|curve| {
            matches!(
                curve.geometry.solved(),
                Some(SolvedCurveGeometry::Degenerate(_))
            )
        });
        pole || *uses > 1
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

/// Holds the ends of an edge, points on it, and what its curve reaches.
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

/// Holds the ends of an edge and what its curve reaches. Returns the curve and
/// the range in which points of it are on the edge.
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
        _ => return None,
    };
    Some((Some(curve), range))
}
