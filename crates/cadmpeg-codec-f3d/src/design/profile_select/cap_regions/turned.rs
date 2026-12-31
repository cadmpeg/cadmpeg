// SPDX-License-Identifier: Apache-2.0
//! Read the profile of a Revolve from the faces that its full turn makes.
//!
//! Each boundary piece of the profile that lies off the axis sweeps one face,
//! and each face of the body is swept by one curve. In the half plane of the
//! axis, a plane, a cylinder, or a cone gives a straight trace, and a torus or a
//! sphere gives an arc of a known circle. Another face gives the ends and the
//! middle of its seam. The sense of a face gives the side of its trace that has
//! material. The profile is the set of regions on one side of the axis whose
//! outline equals the traces, when exactly one set does.
//!
//! A Join has no new face where its profile meets an older face. A plane across
//! the axis that keeps its loops and gains one circle about the axis loses the
//! disc in this circle, so the radius of the circle is a trace too. A region
//! inside the older material changes no face, so each other region must lie
//! outside a new face or across the axis.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{HashMap, HashSet};

use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::history_records::body_index::{inserted_bodies_kind, CompleteBodyIndex};
use cadmpeg_f3d_native::history_records::fast_map::FastSet;
use cadmpeg_f3d_native::history_records::keyed_rows::KeyedRows;
use cadmpeg_f3d_native::history_records::{
    AsmHistoricalCone, AsmHistoricalFaceSample, AsmHistoricalTopology, HistoricalFaceSurface,
};
use cadmpeg_ir::design::construction::AxisValue;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::disjoint_set;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::numeric::planar::segment::{point_chord_distance, PlanarSegment};
use cadmpeg_ir::topology::BodyKind;

use super::new_body::states_whole_pieces;
use super::{
    atomic_regions_with, boundary_use_carrier, boundary_use_samples, chosen_regions, distance,
    parallel_vectors, refined_samples, HistoricalTopologyIndex, PlaneFrame, Sampled, Step,
    CURVE_SAMPLES, PARALLEL_CAP,
};
use crate::design::geometry::elliptical_arcs::EllipticalArcs;
use crate::design::geometry::ProfileGeometryWork;
use crate::design::profile_select::{ResolvedProfileSelection, ScopedExtrudeProfileResolution};
use crate::design::profiles::{PlanarProfileRef, SketchProfileRegion};
use crate::design::sketches::Sketch;

// resource-cap: MAX_OPEN_REGIONS = 4
const MAX_OPEN_REGIONS: usize = 12;

/// The line that a body turns about.
#[derive(Clone, Copy)]
struct Axis {
    origin: Point3,
    direction: Vector3,
}

impl Axis {
    /// The place of a point along the axis, and its distance from the axis.
    fn place(&self, point: Point3) -> Point2 {
        let offset = point.vector_from(self.origin);
        Point2::new(
            offset.dot(self.direction),
            offset.cross(self.direction).norm(),
        )
    }

    fn is_parallel(&self, direction: Vector3) -> bool {
        parallel_vectors(direction, self.direction)
    }

    fn is_line(&self, origin: Point3, direction: Vector3, tolerance: f64) -> bool {
        self.is_parallel(direction) && self.place(origin).v <= tolerance
    }
}

/// The curve in the half plane of the axis that sweeps one face.
enum Trace {
    Line {
        ends: [Point2; 2],
        /// The outward normal of the face, along the axis and off it.
        outward: Option<[f64; 2]>,
    },
    Curve(CurveTrace),
}

struct CurveTrace {
    start: Point2,
    /// The other end. A trace without it ends on the axis.
    end: Option<Point2>,
    tube: Option<Tube>,
    /// A point between the ends.
    middle: Option<Point2>,
}

/// The circle that sweeps a torus, or a sphere when its center is on the axis.
struct Tube {
    /// The place of its center along the axis.
    place: f64,
    /// The distance of its center from the axis.
    major: f64,
    radius: f64,
    /// Whether the outward normal of the face points away from the center. It is
    /// the other way round for a center on the other side of the axis.
    away: bool,
}

impl Tube {
    fn holds(&self, center: Point2, radius: f64, tolerance: f64) -> bool {
        (center.u - self.place).abs() <= tolerance
            && (center.v.abs() - self.major).abs() <= tolerance
            && (radius - self.radius).abs() <= tolerance
    }

    fn has_material_at(&self, center: Point2) -> bool {
        self.away != (self.major > 0.0 && center.v < 0.0)
    }
}

/// A face that does not turn about the axis.
struct NotSwept;

/// One use of an edge by a face.
#[derive(Clone, Copy, PartialEq)]
struct EdgeUse {
    edge: i64,
    start: Point3,
    /// A closed edge has none.
    end: Option<Point3>,
    middle: Option<Point3>,
}

/// Some faces of one state.
struct StateFaces<'a> {
    index: HistoricalTopologyIndex<'a>,
    cones: KeyedRows<'a, AsmHistoricalCone>,
    samples: KeyedRows<'a, AsmHistoricalFaceSample>,
    faces: &'a [i64],
}

impl<'a> StateFaces<'a> {
    fn new(topology: &'a AsmHistoricalTopology, faces: &'a [i64]) -> Self {
        Self {
            index: HistoricalTopologyIndex::new(topology),
            cones: KeyedRows::new(&topology.surface_cones),
            samples: KeyedRows::new(&topology.face_samples),
            faces,
        }
    }

    /// The faces of the bodies that a step makes, when it changes nothing else.
    fn of_new_bodies(step: &'a Step<'_>) -> Option<Self> {
        let faces = &step.transition.topology.faces;
        if faces.inserted.is_empty() || !faces.deleted.is_empty() || !faces.updated.is_empty() {
            return None;
        }
        let before = step.before()?;
        let topology = &*step.after;
        if inserted_bodies_kind(&before, topology)
            != Some(cadmpeg_ir::design::options::BodyForm::Solid)
        {
            return None;
        }
        let bodies = CompleteBodyIndex::new(topology);
        let mut owned = FastSet::default();
        for body in &topology.bodies {
            if !before.bodies.contains(body) && !bodies.is_faceless(*body) {
                owned.extend(bodies.sole_owner_body_faces(*body)?);
            }
        }
        (owned.len() == faces.inserted.len()
            && faces.inserted.iter().all(|face| owned.contains(face)))
        .then(|| Self::new(topology, &faces.inserted))
    }

    /// The faces that a step adds to solid bodies of the state `before`, when it
    /// deletes no face.
    fn added_to(before: &AsmHistoricalTopology, step: &'a Step<'_>) -> Option<Self> {
        let faces = &step.transition.topology.faces;
        if faces.inserted.is_empty() || !faces.deleted.is_empty() {
            return None;
        }
        let topology = &*step.after;
        let bodies = CompleteBodyIndex::new(topology);
        let mut open = faces.inserted.iter().copied().collect::<FastSet<_>>();
        for body in &topology.bodies {
            let Some(held) = bodies.sole_owner_body_faces(*body) else {
                continue;
            };
            let count = open.len();
            for face in &held {
                open.remove(face);
            }
            if open.len() != count
                && (!before.bodies.contains(body)
                    || bodies.complete_solid_kind(*body) != Some(BodyKind::Solid))
            {
                return None;
            }
        }
        open.is_empty()
            .then(|| Self::new(topology, &faces.inserted))
    }

    /// The traces of the parts of older faces that the material of a Join covers.
    /// `None` when the step changes an older face in another way than by one
    /// circle about `axis` in a plane across it, or changes none.
    fn contacts(
        &self,
        before: &AsmHistoricalTopology,
        updated: &[i64],
        axis: &Axis,
        tolerance: f64,
    ) -> Option<Vec<Trace>> {
        let older = StateFaces::new(before, &[]);
        let mut contacts = Vec::new();
        for face in updated {
            let held = older.rings(*face)?;
            let rings = self.rings(*face)?;
            if older.index.face_surface(*face).ok()?? != self.index.face_surface(*face).ok()??
                || !held.iter().all(|ring| rings.contains(ring))
            {
                return None;
            }
            let mut gained = rings.iter().filter(|ring| !held.contains(ring));
            match (gained.next(), gained.next()) {
                (None, _) => {}
                (Some(ring), None) if !held.is_empty() => {
                    contacts.push(self.contact(*face, ring, axis, tolerance)?);
                }
                _ => return None,
            }
        }
        (!contacts.is_empty()).then_some(contacts)
    }

    /// The trace of the disc in the circle `ring` that the plane `face` lost.
    fn contact(&self, face: i64, ring: &[EdgeUse], axis: &Axis, tolerance: f64) -> Option<Trace> {
        let [EdgeUse {
            edge,
            start,
            end: None,
            ..
        }] = *ring
        else {
            return None;
        };
        let surface = self.index.face_surface(face).ok()??;
        let plane = self.index.surface_plane(surface).ok()??;
        let place = axis.place(start);
        (place.v > tolerance
            && axis.is_parallel(plane.normal)
            && self.turns(edge, place, axis, tolerance)?)
        .then(|| Trace::Line {
            ends: [place, Point2::new(place.u, 0.0)],
            outward: self.outward(face, axis).map(|[along, off]| [-along, -off]),
        })
    }

    /// The edges of each loop of a face, one for each use.
    fn loops(&self, face: i64) -> Option<Vec<Vec<i64>>> {
        let mut loops = Vec::new();
        for loop_ in self.index.face_loops(face).ok()?? {
            let mut edges = Vec::new();
            for coedge in self.index.loop_coedges(*loop_).ok()?? {
                edges.push(self.index.points.boundaries().coedges.sole(*coedge)?.edge);
            }
            loops.push(edges);
        }
        Some(loops)
    }

    fn edges(&self, face: i64) -> Option<Vec<i64>> {
        Some(self.loops(face)?.concat())
    }

    fn rings(&self, face: i64) -> Option<Vec<Vec<EdgeUse>>> {
        let edge_use = |edge| {
            let (start, end) = self.ends(edge)?;
            Some(EdgeUse {
                edge,
                start,
                end,
                middle: self.middle(edge),
            })
        };
        self.loops(face)?
            .into_iter()
            .map(|edges| edges.into_iter().map(edge_use).collect::<Option<Vec<_>>>())
            .collect()
    }

    /// The start and the end of an edge. A closed edge has one vertex.
    fn ends(&self, edge: i64) -> Option<(Point3, Option<Point3>)> {
        let row = self.index.points.edge_vertices(edge).ok()??;
        let position = |vertex| self.index.points.sole_vertex_position(vertex);
        let start = position(row.start_vertex)?;
        if row.start_vertex == row.end_vertex {
            return Some((start, None));
        }
        Some((start, Some(position(row.end_vertex)?)))
    }

    fn curve_axis(&self, edge: i64) -> Option<(Point3, Vector3)> {
        let curve = self.index.edge_curve(edge).ok()??.carrier?;
        let axis = self.index.curve_axis(curve).ok()??;
        Some((axis.origin, axis.direction))
    }

    fn middle(&self, edge: i64) -> Option<Point3> {
        Some(self.index.edge_samples.at_most_one(edge).ok()??.interior)
    }

    /// Whether the closed `edge` through `place` is a circle about `axis`.
    fn turns(&self, edge: i64, place: Point2, axis: &Axis, tolerance: f64) -> Option<bool> {
        let (origin, direction) = self.curve_axis(edge)?;
        let middle = axis.place(self.middle(edge)?);
        Some(axis.is_line(origin, direction, tolerance) && distance(place, middle) <= tolerance)
    }

    /// The common axis of the closed edges. `None` when two of them have
    /// different axes.
    fn axis(&self, tolerance: f64) -> Option<Axis> {
        let mut found: Option<Axis> = None;
        for face in self.faces {
            for edge in self.edges(*face)? {
                let (start, None) = self.ends(edge)? else {
                    continue;
                };
                let Some((origin, direction)) = self.curve_axis(edge) else {
                    continue;
                };
                let axis = Axis {
                    origin,
                    direction: direction.unit()?,
                };
                if axis.place(start).v <= tolerance {
                    continue;
                }
                match &found {
                    None => found = Some(axis),
                    Some(held) if held.is_line(origin, axis.direction, tolerance) => {}
                    Some(_) => return None,
                }
            }
        }
        found
    }

    fn traces(&self, axis: &Axis, tolerance: f64) -> Option<Vec<Trace>> {
        self.faces
            .iter()
            .map(|face| self.trace(*face, axis, tolerance))
            .collect()
    }

    /// The ends of the trace of a face, and its seam. A trace without a second
    /// end ends on the axis. `None` when the edges are not those of a face that a
    /// full turn about `axis` sweeps.
    fn swept_ends(
        &self,
        face: i64,
        axis: &Axis,
        tolerance: f64,
    ) -> Option<(Point2, Option<Point2>, Option<i64>)> {
        let mut circles: Vec<(i64, Point2)> = Vec::new();
        let mut tips = Vec::new();
        let mut open = Vec::new();
        for edge in self.edges(face)? {
            let (start, end) = self.ends(edge)?;
            if end.is_some() {
                open.push(edge);
                continue;
            }
            let place = axis.place(start);
            if place.v <= tolerance {
                tips.push(place);
                continue;
            }
            if !self.turns(edge, place, axis, tolerance)?
                || circles.iter().any(|(other, _)| *other == edge)
            {
                return None;
            }
            circles.push((edge, place));
        }
        let circles = circles
            .into_iter()
            .map(|(_, place)| place)
            .collect::<Vec<_>>();
        let seam = match open.as_slice() {
            [] => None,
            [first, second] if first == second => Some(*first),
            _ => return None,
        };
        match seam {
            Some(seam) => {
                let (from, to) = self.ends(seam)?;
                let ends = [axis.place(from), axis.place(to?)];
                let meets = |end: &Point2| {
                    end.v <= tolerance
                        || circles
                            .iter()
                            .any(|circle| distance(*circle, *end) <= tolerance)
                };
                let off_axis = ends.iter().filter(|end| end.v > tolerance).count();
                if off_axis != circles.len() || !ends.iter().all(meets) {
                    return None;
                }
                Some((ends[0], Some(ends[1]), Some(seam)))
            }
            None => match (circles.as_slice(), tips.as_slice()) {
                ([start], []) => Some((*start, None, None)),
                ([start], [tip]) => Some((*start, Some(*tip), None)),
                ([start, end], []) => Some((*start, Some(*end), None)),
                _ => None,
            },
        }
    }

    /// The outward normal of a plane, a cylinder, or a cone in the half plane of
    /// `axis`. The one of a cylinder or a cone has its part off the axis alone.
    fn outward(&self, face: i64, axis: &Axis) -> Option<[f64; 2]> {
        let sample = self.samples.sole(face)?;
        let side = if sample.reversed { -1.0 } else { 1.0 };
        match &sample.surface {
            HistoricalFaceSurface::Plane(plane) => {
                let normal = *plane.frame().axis().as_raw();
                Some([side * normal.dot(axis.direction), 0.0])
            }
            HistoricalFaceSurface::Cylinder(_) | HistoricalFaceSurface::Cone(_) => {
                Some([0.0, side])
            }
            _ => None,
        }
    }

    /// The circle that sweeps a torus or a sphere, and `None` for a face without
    /// an analytic surface.
    fn tube(&self, face: i64, axis: &Axis, tolerance: f64) -> Result<Option<Tube>, NotSwept> {
        let Some(sample) = self.samples.at_most_one(face).map_err(|_| NotSwept)? else {
            return Ok(None);
        };
        let tube = match &sample.surface {
            HistoricalFaceSurface::Nurbs(_) => return Ok(None),
            HistoricalFaceSurface::Torus(torus) => {
                let center = torus.center().get();
                if !axis.is_line(center, *torus.frame().axis().as_raw(), tolerance) {
                    return Err(NotSwept);
                }
                Tube {
                    place: axis.place(center).u,
                    major: torus.major_radius().get(),
                    radius: torus.minor_radius().get().abs(),
                    away: !sample.reversed,
                }
            }
            HistoricalFaceSurface::Sphere(sphere) => {
                let center = axis.place(sphere.center().get());
                if center.v > tolerance {
                    return Err(NotSwept);
                }
                let radius = sphere.radius().get();
                Tube {
                    place: center.u,
                    major: 0.0,
                    radius: radius.abs(),
                    away: (radius > 0.0) != sample.reversed,
                }
            }
            _ => return Err(NotSwept),
        };
        Ok(Some(tube))
    }

    /// `None` when the face is not one that a full turn about `axis` sweeps, or
    /// when its trace is not read.
    fn trace(&self, face: i64, axis: &Axis, tolerance: f64) -> Option<Trace> {
        let (start, end, seam) = self.swept_ends(face, axis, tolerance)?;
        let surface = self.index.face_surface(face).ok()??;
        let line = |end: Point2| Trace::Line {
            ends: [start, end],
            outward: self.outward(face, axis),
        };
        if let Some(plane) = self.index.surface_plane(surface).ok()? {
            let end = end.unwrap_or(Point2::new(start.u, 0.0));
            return (axis.is_parallel(plane.normal) && (end.u - start.u).abs() <= tolerance)
                .then(|| line(end));
        }
        if let Some(cylinder) = self.index.surface_cylinders.at_most_one(surface).ok()? {
            let end = end?;
            return (axis.is_line(cylinder.origin, cylinder.axis, tolerance)
                && (end.v - start.v).abs() <= tolerance)
                .then(|| line(end));
        }
        if let Some(cone) = self.cones.at_most_one(surface).ok()? {
            let end = end.unwrap_or(Point2::new(axis.place(cone.apex).u, 0.0));
            return axis
                .is_line(cone.apex, cone.axis, tolerance)
                .then(|| line(end));
        }
        let tube = self.tube(face, axis, tolerance).ok()?;
        let middle = seam
            .and_then(|seam| self.middle(seam))
            .map(|point| axis.place(point));
        (tube.is_some() || middle.is_some()).then_some(Trace::Curve(CurveTrace {
            start,
            end,
            tube,
            middle,
        }))
    }
}

/// The axis in the plane of the Sketch.
struct FlatAxis {
    origin: Point2,
    along: [f64; 2],
}

impl FlatAxis {
    fn of(frame: &PlaneFrame, axis: &Axis, tolerance: f64) -> Option<Self> {
        let along = [axis.direction.dot(frame.u), axis.direction.dot(frame.v)];
        (frame.height(axis.origin).abs() <= tolerance
            && (along[0].hypot(along[1]) - 1.0).abs() <= PARALLEL_CAP)
            .then(|| Self {
                origin: frame.project(axis.origin),
                along,
            })
    }

    /// The place of a point along the axis, and its signed distance from it.
    fn place(&self, point: Point2) -> Point2 {
        let [u, v] = [point.u - self.origin.u, point.v - self.origin.v];
        let [du, dv] = self.along;
        Point2::new(u * du + v * dv, du * v - dv * u)
    }
}

/// One piece of the Sketch curves between two nodes.
struct Piece<'a> {
    curve: &'a SketchEntityId,
    /// The regions with this piece on an odd number of their boundaries, and
    /// whether each lies to the left of `points`.
    regions: Vec<(usize, bool)>,
    points: Vec<Point2>,
    form: Form,
}

#[derive(Clone, Copy)]
enum Form {
    Line,
    Arc { center: Point2, radius: f64 },
    Other,
}

impl Piece<'_> {
    fn ends(&self) -> Option<[Point2; 2]> {
        Some([*self.points.first()?, *self.points.last()?])
    }

    /// Whether `center` lies to the left of an arc about it.
    fn runs_around(&self, center: Point2) -> Option<bool> {
        let [a, b, ..] = self.points.as_slice() else {
            return None;
        };
        let across = (b.u - a.u) * (center.v - a.v) - (b.v - a.v) * (center.u - a.u);
        Some(across > 0.0)
    }

    /// Whether the curve runs through `point`. Between two samples, it leaves
    /// their chord by less than it does over the chord of the next ones.
    fn passes(&self, point: Point2, tolerance: f64) -> bool {
        let points = &self.points;
        let bend = |at: usize| {
            let (Some(prev), Some(next)) = (
                at.checked_sub(1_usize).and_then(|i| points.get(i)),
                at.checked_add(1_usize).and_then(|i| points.get(i)),
            ) else {
                return 0.0;
            };
            point_chord_distance(points[at], (*prev, *next))
        };
        points.windows(2).enumerate().any(|(at, pair)| {
            let next_bend = at.checked_add(1_usize).map_or(0.0, bend);
            point_chord_distance(point, (pair[0], pair[1])) <= bend(at).max(next_bend) + tolerance
        })
    }

    /// The piece seen from the side of the axis that `mirrored` names.
    fn seen(&self, mirrored: bool) -> Self {
        let turn = |point: Point2| {
            let v = if mirrored { -point.v } else { point.v };
            Point2::new(point.u, v)
        };
        Self {
            curve: self.curve,
            regions: self
                .regions
                .iter()
                .map(|(region, left)| (*region, *left != mirrored))
                .collect(),
            points: self.points.iter().copied().map(turn).collect(),
            form: match self.form {
                Form::Arc { center, radius } => Form::Arc {
                    center: turn(center),
                    radius,
                },
                form => form,
            },
        }
    }
}

fn pieces<'a>(
    sampled: &'a [Sampled<'a>],
    flat: &FlatAxis,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<Vec<Piece<'a>>>, CodecError> {
    let mut places: HashMap<_, usize> = HashMap::new();
    let mut pieces: Vec<Piece<'a>> = Vec::new();
    for (region, held) in sampled.iter().enumerate() {
        for ring in std::iter::once(region).chain(held.nested.iter().copied()) {
            for use_ in &sampled[ring].region.boundary {
                let [a, b] = use_.parameter_range.endpoints();
                // A ring has its area to the left, and a region has a nested ring
                // to its right.
                let left = use_.reversed != (ring == region);
                let key = (&use_.entity, a.min(b).to_bits(), a.max(b).to_bits());
                if let Some(piece) = places.get(&key) {
                    let regions = &mut pieces[*piece].regions;
                    match regions.iter().position(|(other, _)| *other == region) {
                        Some(place) => {
                            regions.swap_remove(place);
                        }
                        None => regions.push((region, left)),
                    }
                    continue;
                }
                let work = Some(resolution.profile_work);
                let carrier = boundary_use_carrier(use_, resolution.entities, work);
                let (form, count) = match carrier {
                    Some(PlanarSegment::Line { .. }) => (Form::Line, 1),
                    Some(PlanarSegment::Arc { center, radius, .. }) => {
                        let form = Form::Arc {
                            center: flat.place(center),
                            radius: radius.get(),
                        };
                        (form, CURVE_SAMPLES)
                    }
                    None => (Form::Other, CURVE_SAMPLES),
                };
                let Some(points) =
                    boundary_use_samples(use_, resolution.entities, work, count, resolution.ctx)?
                else {
                    return Ok(None);
                };
                places.insert(key, pieces.len());
                pieces.push(Piece {
                    curve: &use_.entity,
                    regions: vec![(region, left)],
                    points: points.into_iter().map(|point| flat.place(point)).collect(),
                    form,
                });
            }
        }
    }
    Ok(Some(pieces))
}

/// What the traces say about one piece.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reading {
    /// The piece lies on the axis and sweeps nothing.
    OnAxis,
    /// The piece is on the outline. The sense of the face can tell whether the
    /// material lies to the left of the piece.
    In(Option<bool>),
    Out,
    Open,
}

/// Whether the side of a straight piece against `outward` is its left side.
fn material_left([start, end]: [Point2; 2], outward: [f64; 2], tolerance: f64) -> Option<bool> {
    let [along, off] = [end.u - start.u, end.v - start.v];
    let across = outward[1] * along - outward[0] * off;
    (across.abs() > tolerance).then_some(across < 0.0)
}

/// The reading of each piece. `None` when the traces do not divide at the nodes
/// of the pieces, or when the pieces do not cover each straight trace once.
fn readings(pieces: &[Piece<'_>], traces: &[Trace], tolerance: f64) -> Option<Vec<Reading>> {
    let mut covered = traces.iter().map(|_| (0.0, 0_u32)).collect::<Vec<_>>();
    let mut readings = Vec::with_capacity(pieces.len());
    for piece in pieces {
        if piece.points.iter().all(|point| point.v.abs() <= tolerance) {
            readings.push(Reading::OnAxis);
            continue;
        }
        if piece.points.iter().any(|point| point.v < -tolerance) {
            readings.push(Reading::Out);
            continue;
        }
        if !matches!(piece.form, Form::Line) {
            let possible = traces.iter().any(|trace| match trace {
                Trace::Curve(trace) => trace.takes_form(piece, tolerance),
                Trace::Line { .. } => false,
            });
            readings.push(if possible {
                Reading::Open
            } else {
                Reading::Out
            });
            continue;
        }
        let [start, end] = piece.ends()?;
        let middle = Point2::new(start.u.midpoint(end.u), start.v.midpoint(end.v));
        let mut reading = Reading::Out;
        for (trace, (length, count)) in traces.iter().zip(&mut covered) {
            let Trace::Line {
                ends: [from, to],
                outward,
            } = trace
            else {
                continue;
            };
            let on = |point| point_chord_distance(point, (*from, *to)) <= tolerance;
            match ([start, end].map(on), on(middle)) {
                ([true, true], _) if reading == Reading::Out => {
                    let left =
                        outward.and_then(|outward| material_left([start, end], outward, tolerance));
                    reading = Reading::In(left);
                    *length += distance(start, end);
                    *count = count.checked_add(1_u32)?;
                }
                (_, false) => {}
                _ => return None,
            }
        }
        readings.push(reading);
    }
    let whole = traces
        .iter()
        .zip(&covered)
        .all(|(trace, (length, count))| match trace {
            Trace::Line {
                ends: [from, to], ..
            } => {
                let slack = tolerance * (f64::from(*count) + 1.0);
                *count > 0 && (distance(*from, *to) - length).abs() <= 2.0 * slack
            }
            Trace::Curve(_) => true,
        });
    whole.then_some(readings)
}

/// A piece of the outline, and whether the material lies to its left.
type Bound<'a, 'p> = (&'p Piece<'a>, bool);

/// Curve pieces of the outline that one curve holds without a gap.
struct Run<'a, 'p> {
    pieces: Vec<Bound<'a, 'p>>,
    ends: [Point2; 2],
}

/// `None` when more than one piece continues a run.
fn runs<'a, 'p>(outline: Vec<Bound<'a, 'p>>, tolerance: f64) -> Option<Vec<Run<'a, 'p>>> {
    let mut left = outline;
    let mut runs = Vec::new();
    while let Some(first) = left.pop() {
        let mut run = Run {
            pieces: vec![first],
            ends: first.0.ends()?,
        };
        for side in 0..2 {
            loop {
                let end = run.ends[side];
                let next = |(piece, _): &Bound<'_, '_>| -> Option<Point2> {
                    let [start, last] = piece.ends()?;
                    if piece.curve != first.0.curve {
                        None
                    } else if distance(start, end) <= tolerance {
                        Some(last)
                    } else if distance(last, end) <= tolerance {
                        Some(start)
                    } else {
                        None
                    }
                };
                let mut found = left
                    .iter()
                    .enumerate()
                    .filter_map(|(place, piece)| Some((place, next(piece)?)));
                let Some((place, other)) = found.next() else {
                    break;
                };
                if found.next().is_some() {
                    return None;
                }
                run.ends[side] = other;
                run.pieces.push(left.swap_remove(place));
            }
        }
        runs.push(run);
    }
    Some(runs)
}

impl CurveTrace {
    /// Whether the curve of `piece` can sweep the face. The middle of the seam
    /// decides it for a face that is no torus and no sphere.
    fn takes_form(&self, piece: &Piece<'_>, tolerance: f64) -> bool {
        match (piece.form, &self.tube) {
            (Form::Line, _) | (Form::Other, Some(_)) => false,
            (Form::Arc { center, radius }, Some(tube)) => tube.holds(center, radius, tolerance),
            (_, None) => true,
        }
    }

    /// Whether the material lies on the side of `piece` that the face shows.
    fn takes_side(&self, (piece, left): Bound<'_, '_>) -> bool {
        match (piece.form, &self.tube) {
            (Form::Arc { center, .. }, Some(tube)) => {
                piece.runs_around(center) == Some(left == tube.has_material_at(center))
            }
            _ => true,
        }
    }

    fn is_swept_by(&self, run: &Run<'_, '_>, tolerance: f64) -> bool {
        let near = |a, b| distance(a, b) <= tolerance;
        let ends = |[start, end]: [Point2; 2]| {
            near(self.start, start) && self.end.map_or(end.v <= tolerance, |held| near(held, end))
        };
        let [start, end] = run.ends;
        run.pieces
            .iter()
            .all(|bound| self.takes_form(bound.0, tolerance) && self.takes_side(*bound))
            && (ends([start, end]) || ends([end, start]))
            && self.middle.is_none_or(|middle| {
                run.pieces
                    .iter()
                    .any(|(piece, _)| piece.passes(middle, tolerance))
            })
    }
}

enum Fit {
    No,
    Yes,
    /// A run fits several faces, or a face several runs.
    Unclear,
}

fn fit(outline: Vec<Bound<'_, '_>>, traces: &[Trace], tolerance: f64) -> Fit {
    let Some(runs) = runs(outline, tolerance) else {
        return Fit::Unclear;
    };
    let mut unclear = false;
    let mut swept = vec![false; runs.len()];
    for trace in traces {
        let Trace::Curve(trace) = trace else {
            continue;
        };
        let mut fits = runs
            .iter()
            .enumerate()
            .filter(|(_, run)| trace.is_swept_by(run, tolerance));
        let Some((run, _)) = fits.next() else {
            return Fit::No;
        };
        unclear |= fits.next().is_some() || swept[run];
        swept[run] = true;
    }
    if unclear {
        Fit::Unclear
    } else if swept.iter().all(|swept| *swept) {
        Fit::Yes
    } else {
        Fit::No
    }
}

/// The only set of regions on the positive side whose outline equals the
/// traces. An error when several sets can have it, or when the sets are too many
/// to compare.
fn selected(
    pieces: &[Piece<'_>],
    regions: usize,
    traces: &[Trace],
    tolerance: f64,
    work: &ProfileGeometryWork,
) -> Result<Option<Vec<usize>>, Undecided> {
    let Some(readings) = readings(pieces, traces, tolerance) else {
        return Ok(None);
    };
    // The item after the regions stands for the outside, which is not selected.
    let outside = regions;
    let mut pairs = Vec::new();
    for (piece, reading) in pieces.iter().zip(&readings) {
        let (differ, material) = match reading {
            Reading::In(material) => (true, *material),
            Reading::Out => (false, None),
            Reading::OnAxis | Reading::Open => continue,
        };
        match *piece.regions.as_slice() {
            [] if !differ => {}
            [(region, _)] => pairs.push((region, outside, differ)),
            [(a, _), (b, _)] => pairs.push((a, b, differ)),
            _ => return Ok(None),
        }
        if let Some(material) = material {
            let sided = piece.regions.iter();
            pairs.extend(sided.map(|(region, left)| (*region, outside, *left == material)));
        }
    }
    let unseeded = (0..=outside).map(|_| None).collect::<Vec<_>>();
    let flips = disjoint_set::flips(&unseeded, pairs);
    if !flips.conflicts.is_empty() {
        return Ok(None);
    }
    let roots = flips
        .groups
        .into_iter()
        .zip(flips.flipped)
        .collect::<Vec<_>>();
    let known = roots[outside];
    let mut open = roots
        .iter()
        .map(|(root, _)| *root)
        .filter(|root| *root != known.0)
        .collect::<Vec<_>>();
    open.sort_unstable();
    open.dedup();
    if open.len() > MAX_OPEN_REGIONS {
        return Err(Undecided);
    }
    let Some(limit) = u32::try_from(open.len())
        .ok()
        .and_then(|len| 1_usize.checked_shl(len))
    else {
        return Err(Undecided);
    };
    let mut found = None;
    for choice in 0_usize..limit {
        let takes = |region: usize| {
            let (root, differs) = roots[region];
            match open.binary_search(&root) {
                Ok(place) => {
                    differs
                        ^ u32::try_from(place)
                            .ok()
                            .and_then(|shift| choice.checked_shr(shift))
                            .is_some_and(|shifted| shifted & 1_usize == 1_usize)
                }
                Err(_) => differs ^ known.1,
            }
        };
        let outline = pieces
            .iter()
            .zip(&readings)
            .filter(|(_, reading)| **reading == Reading::Open)
            .filter_map(|(piece, _)| {
                let mut taken = piece.regions.iter().filter(|(region, _)| takes(*region));
                match (taken.next(), taken.next()) {
                    (Some((_, left)), None) => Some((piece, *left)),
                    _ => None,
                }
            })
            .collect::<Vec<_>>();
        let compared = outline.len().checked_mul(outline.len());
        if !work.charge_walks(compared.and_then(|pairs| pairs.checked_add(pieces.len()))) {
            return Err(Undecided);
        }
        match fit(outline, traces, tolerance) {
            Fit::No => {}
            Fit::Yes if found.is_none() => {
                found = Some((0..regions).filter(|region| takes(*region)).collect());
            }
            Fit::Yes | Fit::Unclear => return Err(Undecided),
        }
    }
    Ok(found)
}

struct Undecided;

/// Whether the faces of a Join decide each region that is not in `shown`. Such a
/// region lies across the axis, or a new face divides it from the material of
/// the step. A region beside one of the `contacts` alone can lie inside the older
/// material, where a sweep changes nothing.
fn others_are_out(
    pieces: &[Piece<'_>],
    regions: usize,
    shown: &[usize],
    contacts: &[Trace],
    tolerance: f64,
) -> bool {
    let picked = shown.iter().copied().collect::<HashSet<_>>();
    let mut decided = picked.clone();
    let is_contact = |piece: &Piece<'_>| {
        contacts.iter().any(|contact| match contact {
            Trace::Line {
                ends: [from, to], ..
            } => piece
                .points
                .iter()
                .all(|point| point_chord_distance(*point, (*from, *to)) <= tolerance),
            Trace::Curve(_) => false,
        })
    };
    for piece in pieces {
        let across = piece.points.iter().any(|point| point.v < -tolerance);
        let on_axis = piece.points.iter().all(|point| point.v.abs() <= tolerance);
        let mut inside = piece
            .regions
            .iter()
            .filter(|(region, _)| picked.contains(region));
        let on_outline = inside.next().is_some() && inside.next().is_none();
        if across || (on_outline && !on_axis && !is_contact(piece)) {
            decided.extend(piece.regions.iter().map(|(region, _)| *region));
        }
    }
    (0..regions).all(|region| decided.contains(&region))
}

/// The axis about which each face of the new bodies of a full turn turns.
pub(in crate::design::profile_select) fn axis_of_new_bodies(
    resolution: ScopedExtrudeProfileResolution<'_>,
    state_ids: (i64, i64),
) -> Option<AxisValue> {
    let step = Step::of(resolution.histories, state_ids)?;
    let tolerance = resolution.linear_tolerance;
    let bodies = StateFaces::of_new_bodies(&step)?;
    let axis = bodies.axis(tolerance)?;
    bodies.traces(&axis, tolerance)?;
    Some(AxisValue {
        origin: cadmpeg_ir::scalar::FinitePoint3::new(axis.origin)?,
        direction: cadmpeg_ir::scalar::UnitVector3::normalized(axis.direction)?,
    })
}

/// The traces of the faces that a step makes. After those of a Join come the
/// traces of its contacts with older faces.
struct StepTraces {
    traces: Vec<Trace>,
    /// The place of the first contact of a Join.
    contacts: Option<usize>,
}

impl StepTraces {
    fn of_new_bodies(step: &Step<'_>, axis: &Axis, tolerance: f64) -> Option<Self> {
        Some(Self {
            traces: StateFaces::of_new_bodies(step)?.traces(axis, tolerance)?,
            contacts: None,
        })
    }

    fn of_join(step: &Step<'_>, axis: &Axis, tolerance: f64) -> Option<Self> {
        let before = step.before()?;
        let added = StateFaces::added_to(&before, step)?;
        let updated = &step.transition.topology.faces.updated;
        let contacts = added.contacts(&before, updated, axis, tolerance)?;
        let mut traces = added.traces(axis, tolerance)?;
        let first = traces.len();
        traces.extend(contacts);
        Some(Self {
            traces,
            contacts: Some(first),
        })
    }

    fn contacts(&self) -> Option<&[Trace]> {
        self.traces.get(self.contacts?..)
    }
}

/// How a full turn changes the bodies.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::design::profile_select) enum Turn {
    NewBody,
    Join,
}

/// The regions of `sketch` that a full turn about `axis` sweeps into the new
/// bodies of the step, or into the material that a Join adds. When the regions
/// with the elliptical arcs of the Sketch as edges show nothing, the regions
/// without them are read.
pub(in crate::design::profile_select) fn turned_regions(
    sketch: &Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
    state_ids: (i64, i64),
    axis: &AxisValue,
    turn: Turn,
) -> Result<Option<PlanarProfileRef>, CodecError> {
    let tolerance = resolution.linear_tolerance;
    let axis = Axis {
        origin: axis.origin.get(),
        direction: *axis.direction.as_raw(),
    };
    let Some(flat) = FlatAxis::of(&PlaneFrame::of_sketch(sketch), &axis, tolerance) else {
        return Ok(None);
    };
    let Some(step) = Step::of(resolution.histories, state_ids) else {
        return Ok(None);
    };
    let traces = match turn {
        Turn::NewBody => StepTraces::of_new_bodies(&step, &axis, tolerance),
        Turn::Join => StepTraces::of_join(&step, &axis, tolerance),
    };
    let Some(traces) = traces else {
        return Ok(None);
    };
    let show = |arcs| shown_with(arcs, sketch, resolution, &flat, &traces);
    let outside =
        EllipticalArcs::Outside.within(sketch, resolution.entities, resolution.profile_work);
    Ok(match show(EllipticalArcs::Edges)? {
        Ok(None) if outside == EllipticalArcs::Outside => show(outside)?.unwrap_or(None),
        shown => shown.unwrap_or(None),
    })
}

/// The regions that sweep `traces`, of the arrangement that `arcs` states.
fn shown_with(
    arcs: EllipticalArcs,
    sketch: &Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
    flat: &FlatAxis,
    step: &StepTraces,
) -> Result<Result<Option<PlanarProfileRef>, Undecided>, CodecError> {
    let tolerance = resolution.linear_tolerance;
    let work = resolution.profile_work.with_isolated_flags();
    let isolated = ScopedExtrudeProfileResolution {
        profile_work: &work,
        ..resolution
    };
    let regions = atomic_regions_with(
        sketch,
        resolution.entities,
        arcs,
        tolerance,
        &work,
        resolution.ctx,
    )?;
    resolution.profile_work.note_skips_of(&work);
    let Some(regions) = regions else {
        return Ok(Ok(None));
    };
    let sampled = refined_samples(sketch, isolated, (&regions[..], arcs));
    let Some(pieces) = pieces(&sampled, flat, isolated)? else {
        return Ok(Ok(None));
    };
    let mut shown = None;
    for mirrored in [false, true] {
        let seen = pieces
            .iter()
            .map(|piece| piece.seen(mirrored))
            .collect::<Vec<_>>();
        let selected = selected(&seen, sampled.len(), &step.traces, tolerance, &work);
        resolution.profile_work.note_skips_of(&work);
        match selected {
            Ok(None) => {}
            Ok(Some(regions)) if shown.is_none() => {
                let certain = step.contacts().is_none_or(|contacts| {
                    others_are_out(&seen, sampled.len(), &regions, contacts, tolerance)
                });
                if !certain {
                    return Ok(Err(Undecided));
                }
                shown = Some(regions);
            }
            Ok(Some(_)) | Err(Undecided) => return Ok(Err(Undecided)),
        }
    }
    let Some(shown) = shown.filter(|shown: &Vec<usize>| {
        !shown.is_empty()
            && !shown
                .iter()
                .any(|region| sampled[*region].region.encloses_island())
    }) else {
        return Ok(Ok(None));
    };
    let Some(ResolvedProfileSelection::Regions(regions)) =
        chosen_regions(&sampled, &shown, tolerance, &work)
    else {
        return Ok(Ok(None));
    };
    if !regions
        .iter()
        .all(|region: &SketchProfileRegion| states_whole_pieces(region, sketch, isolated))
    {
        return Ok(Ok(None));
    }
    resolution.profile_work.note(work.assumed());
    Ok(Ok(PlanarProfileRef::sketch_regions(
        sketch.id.clone(),
        regions,
    )
    .ok()))
}

#[cfg(test)]
pub(in crate::design::profile_select) mod tests;
