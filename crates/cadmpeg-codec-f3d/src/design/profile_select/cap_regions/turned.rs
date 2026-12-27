// SPDX-License-Identifier: Apache-2.0
//! Read the profile of a Revolve from the new body that its full turn makes.
//!
//! Each boundary piece of the profile that lies off the axis sweeps one face,
//! and each face of the body is swept by one curve. In the half plane of the
//! axis, a plane, a cylinder, or a cone gives a straight trace. Another face
//! gives the ends of its trace, and the middle of its seam when it has one. The
//! profile is the set of regions on one side of the axis whose outline equals
//! the traces, when exactly one set does.

use std::collections::HashMap;

use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::history_records::body_index::{inserted_bodies_kind, CompleteBodyIndex};
use cadmpeg_f3d_native::history_records::fast_map::FastSet;
use cadmpeg_f3d_native::history_records::keyed_rows::KeyedRows;
use cadmpeg_f3d_native::history_records::{AsmHistoricalCone, AsmHistoricalSurfaceAxis};
use cadmpeg_ir::design::construction::AxisValue;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::math::planar::segment::{point_chord_distance, PlanarSegment};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::topology::BodyKind;

use super::new_body::states_whole_pieces;
use super::{
    atomic_sketch_regions, boundary_use_carrier, boundary_use_samples, chosen_regions, distance,
    polyline_distance, polyline_slack, refined_samples, HistoricalTopologyIndex, PlaneFrame,
    Sampled, Step, CURVE_SAMPLES, PARALLEL_CAP,
};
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
        (direction.dot(self.direction).abs() / direction.norm() - 1.0).abs() <= PARALLEL_CAP
    }

    fn is_line(&self, origin: Point3, direction: Vector3, tolerance: f64) -> bool {
        self.is_parallel(direction) && self.place(origin).v <= tolerance
    }
}

/// The curve in the half plane of the axis that sweeps one face.
enum Trace {
    Line([Point2; 2]),
    Curve(CurveTrace),
}

struct CurveTrace {
    start: Point2,
    /// The other end. A trace without it ends on the axis.
    end: Option<Point2>,
    /// The place of the center of the arc that sweeps a torus.
    torus: Option<f64>,
    /// A point between the ends.
    middle: Option<Point2>,
}

/// The faces of the bodies that a step makes, when it changes nothing else.
struct NewBodies<'a> {
    index: HistoricalTopologyIndex<'a>,
    cones: KeyedRows<'a, AsmHistoricalCone>,
    axes: KeyedRows<'a, AsmHistoricalSurfaceAxis>,
    faces: &'a [i64],
}

impl<'a> NewBodies<'a> {
    fn of(step: &'a Step<'_>) -> Option<Self> {
        let faces = &step.transition.topology.faces;
        if faces.inserted.is_empty() || !faces.deleted.is_empty() || !faces.updated.is_empty() {
            return None;
        }
        let before = step.before()?;
        let topology = &*step.after;
        if inserted_bodies_kind(&before, topology) != Some(BodyKind::Solid) {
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
        .then(|| Self {
            index: HistoricalTopologyIndex::new(topology),
            cones: KeyedRows::new(&topology.surface_cones),
            axes: KeyedRows::new(&topology.surface_axes),
            faces: &faces.inserted,
        })
    }

    /// The edges of a face, one for each use.
    fn edges(&self, face: i64) -> Option<Vec<i64>> {
        let mut edges = Vec::new();
        for loop_ in self.index.face_loops(face).ok()?? {
            for coedge in self.index.loop_coedges(*loop_).ok()?? {
                edges.push(self.index.coedge_by_id(*coedge).ok()??.edge);
            }
        }
        Some(edges)
    }

    /// The start and the end of an edge. A closed edge has one vertex.
    fn ends(&self, edge: i64) -> Option<(Point3, Option<Point3>)> {
        let row = self.index.edge_vertices(edge).ok()??;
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
            let (origin, direction) = self.curve_axis(edge)?;
            let middle = axis.place(self.middle(edge)?);
            if !axis.is_line(origin, direction, tolerance)
                || distance(place, middle) > tolerance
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

    /// `None` when the face is not one that a full turn about `axis` sweeps, or
    /// when its trace is not read.
    fn trace(&self, face: i64, axis: &Axis, tolerance: f64) -> Option<Trace> {
        let (start, end, seam) = self.swept_ends(face, axis, tolerance)?;
        let surface = self.index.face_surface(face).ok()??;
        if let Some(plane) = self.index.surface_plane(surface).ok()? {
            let end = end.unwrap_or(Point2::new(start.u, 0.0));
            return (axis.is_parallel(plane.normal) && (end.u - start.u).abs() <= tolerance)
                .then_some(Trace::Line([start, end]));
        }
        if let Some(cylinder) = self.index.surface_cylinders.at_most_one(surface).ok()? {
            let end = end?;
            return (axis.is_line(cylinder.origin, cylinder.axis, tolerance)
                && (end.v - start.v).abs() <= tolerance)
                .then_some(Trace::Line([start, end]));
        }
        if let Some(cone) = self.cones.at_most_one(surface).ok()? {
            let end = end.unwrap_or(Point2::new(axis.place(cone.apex).u, 0.0));
            return axis
                .is_line(cone.apex, cone.axis, tolerance)
                .then_some(Trace::Line([start, end]));
        }
        let torus = match self.axes.at_most_one(surface).ok()? {
            Some(row) => {
                if !axis.is_line(row.origin, row.direction, tolerance) {
                    return None;
                }
                Some(axis.place(row.origin).u)
            }
            None => None,
        };
        let middle = seam
            .and_then(|seam| self.middle(seam))
            .map(|point| axis.place(point));
        Some(Trace::Curve(CurveTrace {
            start,
            end,
            torus,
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
    /// The regions with this piece on an odd number of their boundaries.
    regions: Vec<usize>,
    points: Vec<Point2>,
    form: Form,
}

#[derive(Clone, Copy)]
enum Form {
    Line,
    /// With the center.
    Arc(Point2),
    Other,
}

impl Piece<'_> {
    fn ends(&self) -> Option<[Point2; 2]> {
        Some([*self.points.first()?, *self.points.last()?])
    }

    /// The piece seen from the side of the axis that `mirrored` names.
    fn seen(&self, mirrored: bool) -> Self {
        let turn = |point: Point2| {
            let v = if mirrored { -point.v } else { point.v };
            Point2::new(point.u, v)
        };
        Self {
            curve: self.curve,
            regions: self.regions.clone(),
            points: self.points.iter().copied().map(turn).collect(),
            form: match self.form {
                Form::Arc(center) => Form::Arc(turn(center)),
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
    let mut places = HashMap::new();
    let mut pieces: Vec<Piece<'a>> = Vec::new();
    for (region, held) in sampled.iter().enumerate() {
        for ring in std::iter::once(region).chain(held.nested.iter().copied()) {
            for use_ in &sampled[ring].region.boundary {
                let [a, b] = use_.parameter_range.endpoints();
                let key = (&use_.entity, a.min(b).to_bits(), a.max(b).to_bits());
                if let Some(piece) = places.get(&key) {
                    let regions = &mut pieces[*piece].regions;
                    match regions.iter().position(|other| *other == region) {
                        Some(place) => {
                            regions.swap_remove(place);
                        }
                        None => regions.push(region),
                    }
                    continue;
                }
                let work = Some(resolution.profile_work);
                let carrier = boundary_use_carrier(use_, resolution.entities, work);
                let (form, count) = match carrier {
                    Some(PlanarSegment::Line { .. }) => (Form::Line, 1),
                    Some(PlanarSegment::Arc { center, .. }) => {
                        (Form::Arc(flat.place(center)), CURVE_SAMPLES)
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
                    regions: vec![region],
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
    In,
    Out,
    Open,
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
                Trace::Line(_) => false,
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
            let Trace::Line([from, to]) = trace else {
                continue;
            };
            let on = |point| point_chord_distance(point, (*from, *to)) <= tolerance;
            match ([start, end].map(on), on(middle)) {
                ([true, true], _) if reading == Reading::Out => {
                    reading = Reading::In;
                    *length += distance(start, end);
                    *count += 1;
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
            Trace::Line([from, to]) => {
                let slack = tolerance * (f64::from(*count) + 1.0);
                *count > 0 && (distance(*from, *to) - length).abs() <= 2.0 * slack
            }
            Trace::Curve(_) => true,
        });
    whole.then_some(readings)
}

/// The regions in groups in which the known pieces decide each region by one
/// other. The last member stands for the outside, which is not selected.
struct Groups {
    /// The member that decides this one, and whether the two differ.
    links: Vec<(usize, bool)>,
}

impl Groups {
    fn new(regions: usize) -> Self {
        Self {
            links: (0..=regions).map(|member| (member, false)).collect(),
        }
    }

    fn outside(&self) -> usize {
        self.links.len() - 1
    }

    fn root(&self, mut member: usize) -> (usize, bool) {
        let mut differs = false;
        loop {
            let (next, step) = self.links[member];
            if next == member {
                return (member, differs);
            }
            differs ^= step;
            member = next;
        }
    }

    /// `None` when the members are known to be the other way round.
    fn join(&mut self, a: usize, b: usize, differ: bool) -> Option<()> {
        let ((root_a, from_a), (root_b, from_b)) = (self.root(a), self.root(b));
        let across = from_a ^ from_b ^ differ;
        if root_a == root_b {
            return (!across).then_some(());
        }
        self.links[root_a] = (root_b, across);
        Some(())
    }
}

/// Curve pieces of the outline that one curve holds without a gap.
struct Run<'a, 'p> {
    pieces: Vec<&'p Piece<'a>>,
    ends: [Point2; 2],
}

/// `None` when more than one piece continues a run.
fn runs<'a, 'p>(outline: Vec<&'p Piece<'a>>, tolerance: f64) -> Option<Vec<Run<'a, 'p>>> {
    let mut left = outline;
    let mut runs = Vec::new();
    while let Some(first) = left.pop() {
        let mut run = Run {
            pieces: vec![first],
            ends: first.ends()?,
        };
        for side in 0..2 {
            loop {
                let end = run.ends[side];
                let next = |piece: &&Piece<'_>| -> Option<Point2> {
                    let [start, last] = piece.ends()?;
                    if piece.curve != first.curve {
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
    /// Whether the curve of `piece` can sweep the face: an arc sweeps a torus
    /// about its center, or a sphere when the center is on the axis.
    fn takes_form(&self, piece: &Piece<'_>, tolerance: f64) -> bool {
        match (piece.form, self.torus) {
            (Form::Arc(center), Some(place)) => (center.u - place).abs() <= tolerance,
            (Form::Arc(center), None) => self.middle.is_some() || center.v.abs() <= tolerance,
            (Form::Other, torus) => torus.is_none(),
            (Form::Line, _) => false,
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
            .all(|piece| self.takes_form(piece, tolerance))
            && (ends([start, end]) || ends([end, start]))
            && self.middle.is_none_or(|middle| {
                run.pieces.iter().any(|piece| {
                    polyline_distance(middle, &piece.points)
                        <= polyline_slack(&piece.points) + tolerance
                })
            })
    }
}

enum Fit {
    No,
    Yes,
    /// A run fits several faces, or a face several runs.
    Unclear,
}

fn fit(outline: Vec<&Piece<'_>>, traces: &[Trace], tolerance: f64) -> Fit {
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
/// traces. An error when several sets can have it.
fn selected(
    pieces: &[Piece<'_>],
    regions: usize,
    traces: &[Trace],
    tolerance: f64,
) -> Result<Option<Vec<usize>>, SeveralSets> {
    let Some(readings) = readings(pieces, traces, tolerance) else {
        return Ok(None);
    };
    let mut groups = Groups::new(regions);
    let outside = groups.outside();
    for (piece, reading) in pieces.iter().zip(&readings) {
        let differ = match reading {
            Reading::In => true,
            Reading::Out => false,
            Reading::OnAxis | Reading::Open => continue,
        };
        let joined = match *piece.regions.as_slice() {
            [] => (!differ).then_some(()),
            [region] => groups.join(region, outside, differ),
            [a, b] => groups.join(a, b, differ),
            _ => None,
        };
        if joined.is_none() {
            return Ok(None);
        }
    }
    let roots = (0..=regions)
        .map(|region| groups.root(region))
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
        return Err(SeveralSets);
    }
    let mut found = None;
    for choice in 0_u32..(1 << open.len()) {
        let takes = |region: usize| {
            let (root, differs) = roots[region];
            match open.binary_search(&root) {
                Ok(place) => differs ^ ((choice >> place) & 1 == 1),
                Err(_) => differs ^ known.1,
            }
        };
        let outline = pieces
            .iter()
            .zip(&readings)
            .filter(|(piece, reading)| {
                **reading == Reading::Open
                    && piece
                        .regions
                        .iter()
                        .filter(|region| takes(**region))
                        .count()
                        % 2
                        == 1
            })
            .map(|(piece, _)| piece)
            .collect();
        match fit(outline, traces, tolerance) {
            Fit::No => {}
            Fit::Yes if found.is_none() => {
                found = Some((0..regions).filter(|region| takes(*region)).collect());
            }
            Fit::Yes | Fit::Unclear => return Err(SeveralSets),
        }
    }
    Ok(found)
}

struct SeveralSets;

/// The axis about which each face of the new bodies of a full turn turns.
pub(in crate::design::profile_select) fn axis_of_new_bodies(
    resolution: ScopedExtrudeProfileResolution<'_>,
    state_ids: (i64, i64),
) -> Option<AxisValue> {
    let step = Step::of(resolution.histories, state_ids)?;
    let tolerance = resolution.linear_tolerance;
    let bodies = NewBodies::of(&step)?;
    let axis = bodies.axis(tolerance)?;
    bodies.traces(&axis, tolerance)?;
    Some(AxisValue {
        origin: cadmpeg_ir::units::FinitePoint3::new(axis.origin)?,
        direction: cadmpeg_ir::units::UnitVector3::normalized(axis.direction)?,
    })
}

/// The regions of `sketch` that a full turn about `axis` sweeps into the new
/// bodies of the step.
pub(in crate::design::profile_select) fn turned_regions(
    sketch: &Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
    state_ids: (i64, i64),
    axis: &AxisValue,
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
    let Some(traces) = NewBodies::of(&step).and_then(|bodies| bodies.traces(&axis, tolerance))
    else {
        return Ok(None);
    };
    let work = resolution.profile_work.with_isolated_flags();
    let isolated = ScopedExtrudeProfileResolution {
        profile_work: &work,
        ..resolution
    };
    let regions = atomic_sketch_regions(
        sketch,
        resolution.entities,
        tolerance,
        &work,
        resolution.ctx,
    )?;
    resolution.profile_work.note_skips_of(&work);
    let Some(regions) = regions else {
        return Ok(None);
    };
    let Some(sampled) = refined_samples(sketch, isolated, &regions) else {
        return Ok(None);
    };
    let Some(pieces) = pieces(&sampled, &flat, isolated)? else {
        return Ok(None);
    };
    let mut shown = None;
    for mirrored in [false, true] {
        let seen = pieces
            .iter()
            .map(|piece| piece.seen(mirrored))
            .collect::<Vec<_>>();
        match selected(&seen, sampled.len(), &traces, tolerance) {
            Ok(None) => {}
            Ok(Some(regions)) if shown.is_none() => shown = Some(regions),
            Ok(Some(_)) | Err(SeveralSets) => return Ok(None),
        }
    }
    let Some(shown) = shown.filter(|shown: &Vec<usize>| {
        !shown.is_empty()
            && !shown
                .iter()
                .any(|region| sampled[*region].region.encloses_island)
    }) else {
        return Ok(None);
    };
    let Some(ResolvedProfileSelection::Regions(regions)) =
        chosen_regions(&sampled, &shown, tolerance, &work)
    else {
        return Ok(None);
    };
    if !regions
        .iter()
        .all(|region: &SketchProfileRegion| states_whole_pieces(region, sketch, isolated))
    {
        return Ok(None);
    }
    resolution.profile_work.note(work.assumed());
    Ok(PlanarProfileRef::sketch_regions(sketch.id.clone(), regions).ok())
}

#[cfg(test)]
pub(in crate::design::profile_select) mod tests;
