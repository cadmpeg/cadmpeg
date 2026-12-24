// SPDX-License-Identifier: Apache-2.0
//! Prove an Extrude's sketch regions from the faces its own transition
//! inserts or cuts.
//!
//! A planar face that an Extrude transition inserts parallel to its Sketch,
//! at one offset from the Sketch plane, repeats the swept region there. The
//! regions are the bounded faces of the arrangement of every
//! non-construction Sketch curve. A region whose interior lies inside the cap
//! is selected; the selection is admitted only when the outline of the
//! selected regions and the cap's boundary cover each other exactly: every
//! outline line or arc lies on a cap line or arc of the same carrier over
//! its whole interval, and the reverse.
//!
//! A cut through the part inserts no such cap. When the stored profiles name
//! curves that bound several regions, a region bounded only by those curves
//! is selected when a plane parallel to the Sketch that the transition
//! changed held the region's interior point before the transition and does
//! not after it. Such a selection reports `feature.profile-cut-regions-assumed`.
//!
//! Each cap edge is drawn from a proven carrier where one exists: a straight
//! edge whose curve axis runs along its chord, or a circle where the cap meets
//! a cylinder whose axis is parallel to the cap normal. Any other edge is read
//! from its ends and interior sample, and the selection reports
//! `feature.profile-cap-carrier-assumed`. A sketch curve that is not a line or
//! circular arc is compared with the cap at sample points, and the selection
//! reports `feature.profile-cap-outline-assumed`.

pub(super) mod compact;
pub(super) mod joined;
pub(super) mod overlap;
pub(super) mod spatial;

use crate::history_records::sole_relation_members;
use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use std::f64::consts::TAU;

use cadmpeg_ir::math::planar::segment::point_chord_distance;
use cadmpeg_ir::math::{Point2, Point3, Vector3};

use super::ResolvedProfileSelection;
use crate::design::geometry::{
    atomic_sketch_regions, atomic_sketch_regions_cached, boundary_use_carrier,
    boundary_use_carrier_indexed, boundary_use_samples, boundary_use_samples_indexed,
    point_in_polygon, profile_loop_contains_points, AtomicSketchRegion, BoundaryCarrier,
    ProfileGeometryWork,
};
use crate::history_records::{
    AsmDeltaState, AsmHistoricalCoedge, AsmHistoricalEdge, AsmHistoricalPlane,
    AsmHistoricalTopology, AsmHistoricalTransition, AsmHistory,
};

/// Line segments one full circle or arc of a cap boundary is drawn with.
const ARC_SEGMENTS: u32 = 64;
/// Grid lines per axis searched for a point well inside a region.
const SAMPLE_GRID: u32 = 24;
const SAMPLE_SEARCH_CLEARANCE_FACTOR: f64 = 10.0;
const DIST_SQ_BOUNDARY_SLACK_FACTOR: f64 = 1.0e-11;
const AABB_MARGIN_FLOOR: f64 = 1.0e-15;
/// Relative difference allowed between the cap area and the selected area.
/// Both sides are polylines of the same circles and arcs.
pub(super) const AREA_AGREEMENT: f64 = 1e-3;
/// How far from parallel, as a cosine, a cap's plane normal may be to the frame normal.
pub(super) const PARALLEL_CAP: f64 = 1e-9;
/// Largest sine of the angle between a straight edge's carrier axis and its chord.
const STRAIGHT_CARRIER: f64 = 1e-9;
/// How many linear tolerances either side of a boundary segment its two sides
/// are sampled at.
pub(super) const SIDE_OFFSET: f64 = 4.0;

/// Sample intervals along one boundary use on a curve other than a line or
/// circular arc.
const CURVE_SAMPLES: u32 = 64;

/// Most loops and loop edges one cap may have.
pub(super) const CAP_EDGES: usize = 4096;

/// An orthonormal frame on one plane.
#[derive(Clone, Copy)]
pub(super) struct PlaneFrame {
    origin: Point3,
    u: Vector3,
    v: Vector3,
    normal: Vector3,
}

impl PlaneFrame {
    fn of_sketch(sketch: &crate::design::sketches::Sketch) -> Self {
        let crate::design::sketches::SketchFrame {
            origin,
            normal,
            u_axis: u,
        } = sketch.frame;
        let (normal, u) = (normal.get(), u.get());
        Self {
            origin: origin.get(),
            u,
            v: normal.cross(u),
            normal,
        }
    }

    /// The frame through `origin` with unit normal along `normal` and its
    /// first axis across the world axis least aligned with it.
    pub(super) fn of_plane(origin: Point3, normal: Vector3) -> Option<Self> {
        let normal = normal.unit()?;
        let across = [
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
        ]
        .into_iter()
        .min_by(|a, b| a.dot(normal).abs().total_cmp(&b.dot(normal).abs()))?;
        let u = across.cross(normal).unit()?;
        Some(Self {
            origin,
            u,
            v: normal.cross(u),
            normal,
        })
    }

    pub(super) fn normal(&self) -> Vector3 {
        self.normal
    }

    pub(super) fn project(&self, point: Point3) -> Point2 {
        let offset = point.vector_from(self.origin);
        Point2::new(offset.dot(self.u), offset.dot(self.v))
    }

    pub(super) fn height(&self, point: Point3) -> f64 {
        point.vector_from(self.origin).dot(self.normal)
    }
}

/// One proven piece of a cap loop, in frame coordinates.
#[derive(Clone)]
enum Piece {
    Line(Point2, Point2),
    /// From `start` radians through `sweep` radians; a negative sweep turns
    /// clockwise.
    Arc {
        center: Point2,
        radius: f64,
        start: f64,
        sweep: f64,
    },
}

impl Piece {
    /// The piece's start, middle and end points.
    fn points(&self) -> [Point2; 3] {
        match *self {
            Piece::Line(start, end) => [
                start,
                Point2::new(f64::midpoint(start.u, end.u), f64::midpoint(start.v, end.v)),
                end,
            ],
            Piece::Arc {
                center,
                radius,
                start,
                sweep,
            } => [start, start + sweep / 2.0, start + sweep].map(|angle| {
                Point2::new(
                    center.u + radius * angle.cos(),
                    center.v + radius * angle.sin(),
                )
            }),
        }
    }

    /// Whether `other` traces the same points as this piece, in either
    /// direction.
    fn same(&self, other: &Piece, tolerance: f64) -> bool {
        let near = |a: Point2, b: Point2| distance(a, b) <= tolerance;
        let ([start, middle, end], [other_start, other_middle, other_end]) =
            (self.points(), other.points());
        matches!(
            (self, other),
            (Piece::Line(..), Piece::Line(..)) | (Piece::Arc { .. }, Piece::Arc { .. })
        ) && near(middle, other_middle)
            && (near(start, other_start) && near(end, other_end)
                || near(start, other_end) && near(end, other_start))
    }

    /// The points `offset` either side of the piece's middle.
    fn sides_of_middle(&self, offset: f64) -> Option<(Point2, Point2)> {
        let (du, dv) = match *self {
            Piece::Line(start, end) => {
                let length = distance(start, end);
                (length > 0.0).then_some(())?;
                (-(end.v - start.v) / length, (end.u - start.u) / length)
            }
            Piece::Arc { center, radius, .. } => {
                (radius > 0.0).then_some(())?;
                let [_, middle, _] = self.points();
                (
                    (middle.u - center.u) / radius,
                    (middle.v - center.v) / radius,
                )
            }
        };
        let [_, middle, _] = self.points();
        Some((
            Point2::new(middle.u + du * offset, middle.v + dv * offset),
            Point2::new(middle.u - du * offset, middle.v - dv * offset),
        ))
    }

    /// Whether pieces of `by` on this piece's own carrier cover its whole
    /// interval: collinear lines for a line, arcs of the same circle for an
    /// arc.
    fn covered_by(&self, by: &[&Piece], tolerance: f64) -> bool {
        match *self {
            Piece::Line(start, end) => {
                let length = distance(start, end);
                if length <= tolerance {
                    return false;
                }
                let (du, dv) = ((end.u - start.u) / length, (end.v - start.v) / length);
                let along = |point: Point2| (point.u - start.u) * du + (point.v - start.v) * dv;
                let across =
                    |point: Point2| ((point.u - start.u) * dv - (point.v - start.v) * du).abs();
                let intervals = by
                    .iter()
                    .filter_map(|other| match **other {
                        Piece::Line(a, b) if across(a) <= tolerance && across(b) <= tolerance => {
                            let (a, b) = (along(a), along(b));
                            Some((a.min(b), a.max(b)))
                        }
                        _ => None,
                    })
                    .collect();
                intervals_cover(intervals, 0.0, length, tolerance)
            }
            Piece::Arc {
                center,
                radius,
                start,
                sweep,
            } => {
                let counterclockwise = |start: f64, sweep: f64| {
                    if sweep >= 0.0 {
                        (start, sweep)
                    } else {
                        (start + sweep, -sweep)
                    }
                };
                let (first, length) = counterclockwise(start, sweep);
                let mut intervals = Vec::new();
                for other in by {
                    let Piece::Arc {
                        center: other_center,
                        radius: other_radius,
                        start: other_start,
                        sweep: other_sweep,
                    } = **other
                    else {
                        continue;
                    };
                    if distance(center, other_center) > tolerance
                        || (radius - other_radius).abs() > tolerance
                    {
                        continue;
                    }
                    let (other_first, other_length) = counterclockwise(other_start, other_sweep);
                    let offset = (other_first - first).rem_euclid(TAU);
                    intervals.push((offset, offset + other_length));
                    intervals.push((offset - TAU, offset - TAU + other_length));
                }
                intervals_cover(intervals, 0.0, length, tolerance / radius)
            }
        }
    }

    /// The distance from `point` to the piece.
    fn distance(&self, point: Point2) -> f64 {
        match *self {
            Piece::Line(start, end) => point_chord_distance(point, (start, end)),
            Piece::Arc {
                center,
                radius,
                start,
                sweep,
            } => {
                let turned =
                    ((point.v - center.v).atan2(point.u - center.u) - start).rem_euclid(TAU);
                let within = if sweep >= 0.0 {
                    turned <= sweep
                } else {
                    turned == 0.0 || turned >= TAU + sweep
                };
                if within {
                    (distance(point, center) - radius).abs()
                } else {
                    let [first, _, last] = self.points();
                    distance(point, first).min(distance(point, last))
                }
            }
        }
    }

    /// Appends the piece's polyline, without its end, to `ring`.
    fn push(&self, ring: &mut Vec<Point2>) {
        match *self {
            Piece::Line(start, _) => ring.push(start),
            Piece::Arc {
                center,
                radius,
                start,
                sweep,
            } => {
                for k in 0..ARC_SEGMENTS {
                    let angle = start + sweep * f64::from(k) / f64::from(ARC_SEGMENTS);
                    ring.push(Point2::new(
                        center.u + radius * angle.cos(),
                        center.v + radius * angle.sin(),
                    ));
                }
            }
        }
    }
}

pub(super) fn distance(a: Point2, b: Point2) -> f64 {
    (a.u - b.u).hypot(a.v - b.v)
}

/// Axis-aligned bounding box in 2D sketch/frame coordinates.
#[derive(Clone, Copy)]
pub(super) struct Aabb2 {
    pub(super) min_u: f64,
    pub(super) min_v: f64,
    pub(super) max_u: f64,
    pub(super) max_v: f64,
}

impl Aabb2 {
    pub(super) const EMPTY: Self = Self {
        min_u: f64::INFINITY,
        min_v: f64::INFINITY,
        max_u: f64::NEG_INFINITY,
        max_v: f64::NEG_INFINITY,
    };

    #[inline]
    pub(super) fn contains(self, point: Point2) -> bool {
        point.u >= self.min_u
            && point.u <= self.max_u
            && point.v >= self.min_v
            && point.v <= self.max_v
    }

    #[inline]
    pub(super) fn expanded(self, margin: f64) -> Self {
        Self {
            min_u: self.min_u - margin,
            min_v: self.min_v - margin,
            max_u: self.max_u + margin,
            max_v: self.max_v + margin,
        }
    }

    #[inline]
    pub(super) fn contains_box(self, inner: Self) -> bool {
        inner.min_u >= self.min_u
            && inner.max_u <= self.max_u
            && inner.min_v >= self.min_v
            && inner.max_v <= self.max_v
    }

    #[inline]
    pub(super) fn interior_overlap(self, other: Self) -> Option<Self> {
        let min_u = self.min_u.max(other.min_u);
        let max_u = self.max_u.min(other.max_u);
        let min_v = self.min_v.max(other.min_v);
        let max_v = self.max_v.min(other.max_v);
        (min_u < max_u && min_v < max_v).then_some(Self {
            min_u,
            min_v,
            max_u,
            max_v,
        })
    }

    #[inline]
    fn union(self, other: Self) -> Self {
        Self {
            min_u: self.min_u.min(other.min_u),
            min_v: self.min_v.min(other.min_v),
            max_u: self.max_u.max(other.max_u),
            max_v: self.max_v.max(other.max_v),
        }
    }

    #[inline]
    fn is_finite(self) -> bool {
        self.min_u.is_finite()
            && self.min_v.is_finite()
            && self.max_u.is_finite()
            && self.max_v.is_finite()
    }

    #[inline]
    fn overlaps(self, other: Self) -> bool {
        !(self.max_u < other.min_u
            || other.max_u < self.min_u
            || self.max_v < other.min_v
            || other.max_v < self.min_v)
    }

    #[inline]
    fn distance_to_point(self, point: Point2) -> f64 {
        let du = if point.u < self.min_u {
            self.min_u - point.u
        } else if point.u > self.max_u {
            point.u - self.max_u
        } else {
            0.0
        };
        let dv = if point.v < self.min_v {
            self.min_v - point.v
        } else if point.v > self.max_v {
            point.v - self.max_v
        } else {
            0.0
        };
        du.hypot(dv)
    }
}

pub(super) fn ring_bounds(ring: &[Point2]) -> Option<Aabb2> {
    let first = *ring.first()?;
    let mut bounds = Aabb2 {
        min_u: first.u,
        min_v: first.v,
        max_u: first.u,
        max_v: first.v,
    };
    for p in &ring[1..] {
        bounds.min_u = bounds.min_u.min(p.u);
        bounds.min_v = bounds.min_v.min(p.v);
        bounds.max_u = bounds.max_u.max(p.u);
        bounds.max_v = bounds.max_v.max(p.v);
    }
    Some(bounds)
}

/// Consecutive edges grouped by their vertical extent. The first edge of
/// each group starts at the previous group's last vertex, including at the seam.
struct ScanRing<'a> {
    vertices: &'a [Point2],
    bounds: Aabb2,
    bands: Vec<(f64, f64)>,
}

impl<'a> ScanRing<'a> {
    const EDGES_PER_BAND: usize = 16;

    fn new(vertices: &'a [Point2]) -> Self {
        let mut previous = vertices.last().map_or(0.0, |point| point.v);
        let bands = vertices
            .chunks(Self::EDGES_PER_BAND)
            .map(|chunk| {
                let mut low = previous;
                let mut high = previous;
                for point in chunk {
                    low = low.min(point.v);
                    high = high.max(point.v);
                    previous = point.v;
                }
                (low, high)
            })
            .collect();
        Self {
            vertices,
            bounds: ring_bounds(vertices).unwrap_or(Aabb2::EMPTY),
            bands,
        }
    }

    fn visit_row(&self, row: f64, mut visit: impl FnMut(Point2, Point2)) {
        let Some(&last) = self.vertices.last() else {
            return;
        };
        let mut start = last;
        for (chunk, &(low, high)) in self.vertices.chunks(Self::EDGES_PER_BAND).zip(&self.bands) {
            if row < low || row > high {
                start = chunk[chunk.len() - 1];
                continue;
            }
            for &end in chunk {
                visit(start, end);
                start = end;
            }
        }
    }

    fn contains(&self, point: Point2) -> bool {
        let mut inside = false;
        self.visit_row(point.v, |start, end| {
            inside ^= crate::design::geometry::ray_crosses(point, start, end);
        });
        inside
    }
}

/// One planar cap: its loops as closed frame polylines, the proven
/// pieces they are drawn from, and the loop vertices.
pub(super) struct Cap {
    pub(super) loops: Vec<Vec<Point2>>,
    loop_bounds: Vec<Aabb2>,
    bounds: Aabb2,
    pieces: Vec<Piece>,
    pub(super) corners: Vec<Point2>,
    pub(super) area: f64,
    pub(super) measured: Vec<Option<Vec<Point2>>>,
}

impl Cap {
    fn new(
        loops: Vec<Vec<Point2>>,
        pieces: Vec<Piece>,
        corners: Vec<Point2>,
        area: f64,
        measured: Vec<Option<Vec<Point2>>>,
    ) -> Self {
        let mut loop_bounds = Vec::with_capacity(loops.len());
        let mut bounds = Aabb2::EMPTY;
        for ring in &loops {
            let b = ring_bounds(ring).unwrap_or(Aabb2::EMPTY);
            bounds = bounds.union(b);
            loop_bounds.push(b);
        }
        Self {
            loops,
            loop_bounds,
            bounds,
            pieces,
            corners,
            area,
            measured,
        }
    }

    /// Whether any piece was read from samples alone.
    fn assumed(&self) -> bool {
        self.measured.iter().any(Option::is_some)
    }
}

impl Cap {
    pub(super) fn contains(&self, point: Point2) -> bool {
        if !self.bounds.contains(point) {
            return false;
        }
        self.loops
            .iter()
            .zip(&self.loop_bounds)
            .filter(|(ring, ring_box)| ring_box.contains(point) && point_in_polygon(point, ring))
            .count()
            % 2
            == 1
    }

    fn contains_carriers(&self, point: Point2, tolerance: f64) -> bool {
        if !self.bounds.expanded(tolerance).contains(point) {
            return false;
        }
        carrier_pieces_contain(&self.pieces, point, tolerance)
    }

    pub(super) fn boundary_distance(&self, point: Point2) -> f64 {
        self.pieces
            .iter()
            .map(|piece| piece.distance(point))
            .fold(f64::INFINITY, f64::min)
    }
}

fn carrier_pieces_contain(pieces: &[Piece], point: Point2, tolerance: f64) -> bool {
    let above = |y: f64| y - point.v > tolerance;
    let mut crossings = 0usize;
    for piece in pieces {
        match *piece {
            Piece::Line(a, b) => {
                if above(a.v) != above(b.v) {
                    let parameter = (point.v - a.v) / (b.v - a.v);
                    if a.u + parameter * (b.u - a.u) > point.u {
                        crossings += 1;
                    }
                }
            }
            Piece::Arc {
                center,
                radius,
                start,
                sweep,
            } => {
                let start = start.rem_euclid(TAU);
                let low = start.min(start + sweep);
                let high = start.max(start + sweep);
                let mut cuts = [0.0_f64; 9];
                cuts[0] = low;
                cuts[1] = high;
                let mut len = 2usize;
                for index in -2..=4 {
                    let angle = (f64::from(index) + 0.5) * std::f64::consts::PI;
                    if angle > low && angle < high {
                        cuts[len] = angle;
                        len += 1;
                    }
                }
                for i in 1..len {
                    let value = cuts[i];
                    let mut j = i;
                    while j > 0 && cuts[j - 1].total_cmp(&value).is_gt() {
                        cuts[j] = cuts[j - 1];
                        j -= 1;
                    }
                    cuts[j] = value;
                }
                for interval in cuts[..len].windows(2) {
                    let a = center.v + radius * interval[0].sin();
                    let b = center.v + radius * interval[1].sin();
                    if above(a) != above(b) {
                        let y = (point.v - center.v) / radius;
                        let x = radius * (1.0 - y * y).max(0.0).sqrt();
                        let sign = f64::midpoint(interval[0], interval[1]).cos().signum();
                        if center.u + sign * x > point.u {
                            crossings += 1;
                        }
                    }
                }
            }
        }
    }
    crossings % 2 == 1
}

#[cfg(test)]
fn refine_carrier_samples(
    sampled: &mut [Sampled<'_>],
    entities: &[crate::design::sketches::SketchEntity],
    tolerance: f64,
) -> Option<()> {
    refine_carrier_samples_indexed(sampled, entities, None, tolerance)
}

fn refine_carrier_samples_indexed(
    sampled: &mut [Sampled<'_>],
    entities: &[crate::design::sketches::SketchEntity],
    work: Option<&ProfileGeometryWork>,
    tolerance: f64,
) -> Option<()> {
    for index in 0..sampled.len() {
        let mut pieces = Vec::new();
        for ring in std::iter::once(index).chain(sampled[index].nested.iter().copied()) {
            for usage in &sampled[ring].region.boundary {
                let carrier = match work {
                    Some(work) => boundary_use_carrier_indexed(usage, entities, work)?,
                    None => boundary_use_carrier(usage, entities)?,
                };
                pieces.push(match carrier {
                    BoundaryCarrier::Line { start, end } => Piece::Line(start, end),
                    BoundaryCarrier::Arc {
                        center,
                        radius,
                        start,
                        sweep,
                    } => Piece::Arc {
                        center,
                        radius,
                        start,
                        sweep,
                    },
                });
            }
        }
        let interior = |point| {
            carrier_pieces_contain(&pieces, point, tolerance)
                && pieces.iter().all(|piece| piece.distance(point) > tolerance)
        };
        if interior(sampled[index].point) {
            continue;
        }
        let mut found = None;
        for piece in &pieces {
            let middle = piece.points()[1];
            let (u, v) = match *piece {
                Piece::Line(a, b) => {
                    let length = distance(a, b);
                    if length <= tolerance {
                        continue;
                    }
                    (-(b.v - a.v) / length, (b.u - a.u) / length)
                }
                Piece::Arc { start, sweep, .. } => {
                    let angle = start + sweep / 2.0;
                    (angle.cos(), angle.sin())
                }
            };
            for factor in [SIDE_OFFSET, 2.0 * SIDE_OFFSET, 10.0 * SIDE_OFFSET] {
                for sign in [-1.0, 1.0] {
                    let point = Point2::new(
                        middle.u + sign * factor * tolerance * u,
                        middle.v + sign * factor * tolerance * v,
                    );
                    if interior(point) {
                        found = Some(point);
                        break;
                    }
                }
                if found.is_some() {
                    break;
                }
            }
            if found.is_some() {
                break;
            }
        }
        sampled[index].point = found?;
    }
    Some(())
}

/// One arrangement region with a point well inside it and the regions
/// nested directly in it.
struct Sampled<'a> {
    region: &'a AtomicSketchRegion,
    point: Point2,
    nested: Vec<usize>,
}

/// The plane parallel to the sketch that holds the far caps of a transition.
#[derive(Clone, Copy)]
pub(super) enum CapPlane {
    /// The plane at this height.
    At(f64),
    /// The plane of the inserted faces that lie farthest from the sketch and no
    /// farther than `reach`. Where every face lies beyond `reach`, the heights
    /// are not those of the travel, and the plane is that of the farthest.
    Farthest { reach: Option<f64> },
}

/// The regions the cap of the step to the first of `state_ids` from the second
/// proves, when `current` covers other regions or is unknown.
/// `None` when the cap proves nothing, or proves `current`.
pub(super) fn cap_profile_selection(
    sketch: &crate::design::sketches::Sketch,
    resolution: super::ScopedExtrudeProfileResolution<'_>,
    state_ids: (i64, i64),
    current: Option<&ResolvedProfileSelection>,
    plane: CapPlane,
) -> Result<Option<ResolvedProfileSelection>, CodecError> {
    let entities = resolution.entities;
    let tolerance = resolution.linear_tolerance;
    let work = resolution.profile_work;
    let ctx = resolution.ctx;
    let Some(step) = Step::of(resolution.histories, state_ids) else {
        return Ok(None);
    };
    let frame = PlaneFrame::of_sketch(sketch);
    let inserted = &step.transition.topology.faces.inserted;
    let Some((far, caps)) = far_caps(&frame, &step.after, inserted, plane, tolerance) else {
        return Ok(None);
    };
    let Some(regions) = atomic_sketch_regions(sketch, entities, tolerance, work, ctx)? else {
        return Ok(None);
    };
    let Some(sampled) = sample_regions(&regions, tolerance, work) else {
        return Ok(None);
    };
    let mut selected = Vec::new();
    let mut outline_assumed = false;
    for cap in &caps {
        let mut inside = Vec::new();
        for (index, region) in sampled.iter().enumerate() {
            if cap.contains(region.point) {
                inside.push(index);
                if !selected.contains(&index) {
                    selected.push(index);
                }
            }
        }
        match outlines_agree(cap, &sampled, &inside, entities, tolerance, ctx)? {
            Agreement::Exact => {}
            Agreement::Sampled => outline_assumed = true,
            Agreement::No => return Ok(None),
        }
    }
    if selected.is_empty() {
        return Ok(None);
    }
    selected.sort_unstable();
    // A far face over material the plane already held is what a cut left, not
    // what the transition selected.
    let Some(before) = step.before() else {
        return Ok(None);
    };
    let Some(planes) = step.changed_planes(&before, sketch, tolerance) else {
        return Ok(None);
    };
    if planes
        .iter()
        .filter(|plane| (plane.offset - far).abs() <= tolerance)
        .flat_map(|plane| &plane.before)
        .any(|cap| {
            selected
                .iter()
                .any(|index| cap.contains(sampled[*index].point))
        })
    {
        return Ok(None);
    }
    if let Some(current) = current {
        let points: Vec<Point2> = sampled.iter().map(|region| region.point).collect();
        if let Some(covered) =
            covered_regions(sketch, entities, current, &points, tolerance, work, ctx)?
        {
            if covered == selected {
                return Ok(None);
            }
        }
    }
    let selection = trimmed_selection(&sampled, &selected, tolerance);
    if selection.is_some() {
        if outline_assumed {
            work.note_cap_outline_assumed();
        }
        if caps.iter().any(Cap::assumed) {
            work.note_cap_carrier_assumed();
        }
    }
    Ok(selection)
}

/// Planes where an undrafted extrusion can retain its profile outline.
pub(super) fn after_state_cap_offsets(
    travel: &crate::design::extrude_travel::ExtrudeTravel,
) -> Option<Vec<f64>> {
    use crate::design::extrude_travel::{TravelSides, TravelStart};
    if matches!(travel.start, TravelStart::Faces { .. }) {
        return Some(Vec::new());
    }
    let start = travel.start_height()?;
    match (travel.heights(), &travel.sides) {
        (Some(heights), _) => Some(heights.to_vec()),
        (None, TravelSides::One(_)) => Some(vec![start]),
        (None, _) => None,
    }
}

#[cfg(test)]
fn sampled_cap_outline_agrees(
    cap: &Cap,
    sampled: &[Sampled<'_>],
    selected: &[usize],
    entities: &[crate::design::sketches::SketchEntity],
    tolerance: f64,
    ctx: &DecodeContext<'_>,
) -> Result<bool, CodecError> {
    sampled_cap_outline_agrees_indexed(cap, sampled, selected, entities, None, tolerance, ctx)
}

fn sampled_cap_outline_agrees_indexed(
    cap: &Cap,
    sampled: &[Sampled<'_>],
    selected: &[usize],
    entities: &[crate::design::sketches::SketchEntity],
    work: Option<&ProfileGeometryWork>,
    tolerance: f64,
    ctx: &DecodeContext<'_>,
) -> Result<bool, CodecError> {
    if !cap.assumed() {
        return Ok(false);
    }
    let mut uses = HashMap::new();
    for ring in selected
        .iter()
        .flat_map(|index| std::iter::once(*index).chain(sampled[*index].nested.iter().copied()))
    {
        for usage in &sampled[ring].region.boundary {
            let [a, b] = usage.parameter_range.endpoints();
            let entry = uses
                .entry((&usage.entity, a.min(b).to_bits(), a.max(b).to_bits()))
                .or_insert((usage, 0usize));
            entry.1 += 1;
        }
    }
    let mut outline = Vec::new();
    for (usage, count) in uses.values() {
        if count % 2 == 0 {
            continue;
        }
        let carrier = match work {
            Some(work) => boundary_use_carrier_indexed(usage, entities, work),
            None => boundary_use_carrier(usage, entities),
        };
        let Some(carrier) = carrier else {
            return Ok(false);
        };
        outline.push(match carrier {
            BoundaryCarrier::Line { start, end } => Piece::Line(start, end),
            BoundaryCarrier::Arc {
                center,
                radius,
                start,
                sweep,
            } => Piece::Arc {
                center,
                radius,
                start,
                sweep,
            },
        });
        let points = match work {
            Some(work) => boundary_use_samples_indexed(usage, entities, work, CURVE_SAMPLES, ctx)?,
            None => boundary_use_samples(usage, entities, CURVE_SAMPLES, ctx)?,
        };
        let Some(points) = points else {
            return Ok(false);
        };
        if points.iter().any(|point| {
            !cap.pieces
                .iter()
                .any(|piece| piece.distance(*point) <= tolerance)
        }) {
            return Ok(false);
        }
    }
    let outline: Vec<_> = outline.iter().collect();
    Ok(!outline.is_empty()
        && cap
            .pieces
            .iter()
            .zip(&cap.measured)
            .all(|(piece, measured)| match measured {
                Some(points) => points.iter().all(|point| {
                    outline
                        .iter()
                        .any(|piece| piece.distance(*point) <= tolerance)
                }),
                None => piece.covered_by(&outline, tolerance),
            }))
}

fn has_required_entities(
    sampled: &[Sampled<'_>],
    selected: &[usize],
    required: &HashSet<cadmpeg_ir::design::ids::SketchEntityId>,
) -> bool {
    if required.is_empty() {
        return true;
    }
    let mut uses = HashMap::new();
    for ring in selected
        .iter()
        .flat_map(|index| std::iter::once(*index).chain(sampled[*index].nested.iter().copied()))
    {
        for usage in &sampled[ring].region.boundary {
            let [a, b] = usage.parameter_range.endpoints();
            *uses
                .entry((&usage.entity, a.min(b).to_bits(), a.max(b).to_bits()))
                .or_insert(0usize) += 1;
        }
    }
    !required.iter().any(|entity| {
        !uses
            .iter()
            .any(|((used, _, _), count)| *used == entity && count % 2 == 1)
    })
}

/// Resolve an unreadable stored pick from unambiguous caps on undrafted travel boundaries.
#[cfg(test)]
pub(super) fn after_state_selection(
    sketch: &crate::design::sketches::Sketch,
    resolution: super::ScopedExtrudeProfileResolution<'_>,
    state_id: i64,
    offsets: &[f64],
    required: &HashSet<cadmpeg_ir::design::ids::SketchEntityId>,
) -> Result<Option<ResolvedProfileSelection>, CodecError> {
    after_state_selection_with_fallback(sketch, resolution, state_id, offsets, required, false)
}

struct CapEval {
    chosen: Option<Vec<usize>>,
    carrier_assumed: bool,
    outline_assumed: bool,
    ambiguous: bool,
}

/// Resolve an unreadable stored pick from unambiguous caps on undrafted
/// travel boundaries, optionally falling back to any parallel planar face when
/// no offset-matched cap resolves.
pub(super) fn after_state_selection_with_fallback(
    sketch: &crate::design::sketches::Sketch,
    resolution: super::ScopedExtrudeProfileResolution<'_>,
    state_id: i64,
    offsets: &[f64],
    required: &HashSet<cadmpeg_ir::design::ids::SketchEntityId>,
    fallback_other_parallel: bool,
) -> Result<Option<ResolvedProfileSelection>, CodecError> {
    let Some((topology, _)) = unique_state(resolution.histories, state_id) else {
        return Ok(None);
    };
    let frame = PlaneFrame::of_sketch(sketch);
    let tolerance = resolution.linear_tolerance;
    let index = HistoricalTopologyIndex::planes_only(&topology);
    let mut at_offsets = Vec::new();
    let mut other_parallel = Vec::new();
    for face in &topology.face_surfaces {
        let ParallelPlane::At(origin) = parallel_plane_indexed(&index, face.entity, frame.normal)
        else {
            continue;
        };
        if offsets.is_empty()
            || offsets
                .iter()
                .any(|offset| (frame.height(origin) - offset).abs() <= tolerance)
        {
            at_offsets.push(face.entity);
        } else if fallback_other_parallel {
            other_parallel.push(face.entity);
        }
    }
    if at_offsets.is_empty() && other_parallel.is_empty() {
        return Ok(None);
    }
    let Some(regions) = atomic_sketch_regions_cached(
        sketch,
        resolution.entities,
        tolerance,
        resolution.profile_work,
        resolution.ctx,
    )?
    else {
        return Ok(None);
    };
    let Some(refined) = resolution.profile_work.refined_region_samples(
        sketch,
        resolution.entities,
        tolerance,
        || {
            let mut sampled = sample_regions(&regions, tolerance, resolution.profile_work)?;
            refine_carrier_samples_indexed(
                &mut sampled,
                resolution.entities,
                Some(resolution.profile_work),
                tolerance,
            )?;
            Some(
                sampled
                    .into_iter()
                    .map(|entry| (entry.point, entry.nested))
                    .collect(),
            )
        },
    ) else {
        return Ok(None);
    };
    let sampled: Vec<Sampled<'_>> = regions
        .iter()
        .zip(refined.iter())
        .map(|(region, (point, nested))| Sampled {
            region,
            point: *point,
            nested: nested.clone(),
        })
        .collect();
    let mut sketch_bounds = Aabb2::EMPTY;
    let mut bounds_valid = !sampled.is_empty();
    for entry in &sampled {
        if let Some(poly_bounds) = ring_bounds(&entry.region.polyline) {
            if poly_bounds.is_finite() {
                sketch_bounds = sketch_bounds.union(poly_bounds);
            } else {
                bounds_valid = false;
            }
        }
        if entry.point.u.is_finite() && entry.point.v.is_finite() {
            sketch_bounds = sketch_bounds.union(Aabb2 {
                min_u: entry.point.u,
                min_v: entry.point.v,
                max_u: entry.point.u,
                max_v: entry.point.v,
            });
        } else {
            bounds_valid = false;
        }
    }
    let sketch_bounds =
        (bounds_valid && sketch_bounds.is_finite()).then(|| sketch_bounds.expanded(tolerance));
    let index = HistoricalTopologyIndex::with_planes(&topology, index);

    let evaluate_faces = |faces: &[i64]| -> Result<CapEval, CodecError> {
        let mut chosen = None;
        let mut carrier_assumed = false;
        let mut outline_assumed = false;
        for &face_entity in faces {
            let Some(cap) = face_cap_reading_indexed(&frame, &index, face_entity, tolerance) else {
                continue;
            };
            if let Some(bounds) = sketch_bounds {
                if !cap.bounds.expanded(tolerance).overlaps(bounds) {
                    continue;
                }
            }
            let selected: Vec<_> = sampled
                .iter()
                .enumerate()
                .filter_map(|(i, region)| {
                    cap.contains_carriers(region.point, tolerance).then_some(i)
                })
                .collect();
            if selected.is_empty()
                || selected
                    .iter()
                    .any(|index| sampled[*index].region.encloses_island)
            {
                continue;
            }
            if !has_required_entities(&sampled, &selected, required) {
                continue;
            }
            let agreement = outlines_agree_indexed(
                &cap,
                &sampled,
                &selected,
                resolution.entities,
                Some(resolution.profile_work),
                tolerance,
                resolution.ctx,
            )?;
            let sampled_agreement = agreement != Agreement::Exact
                && sampled_cap_outline_agrees_indexed(
                    &cap,
                    &sampled,
                    &selected,
                    resolution.entities,
                    Some(resolution.profile_work),
                    tolerance,
                    resolution.ctx,
                )?;
            if agreement != Agreement::Exact && !sampled_agreement {
                continue;
            }
            if chosen
                .as_ref()
                .is_some_and(|previous| *previous != selected)
            {
                return Ok(CapEval {
                    chosen: None,
                    carrier_assumed: false,
                    outline_assumed: false,
                    ambiguous: true,
                });
            }
            carrier_assumed |= cap.assumed();
            outline_assumed |= sampled_agreement;
            chosen = Some(selected);
        }
        Ok(CapEval {
            chosen,
            carrier_assumed,
            outline_assumed,
            ambiguous: false,
        })
    };

    let mut eval = evaluate_faces(&at_offsets)?;
    if eval.chosen.is_none() && !eval.ambiguous && fallback_other_parallel && !offsets.is_empty() {
        eval = evaluate_faces(&other_parallel)?;
    }
    let CapEval {
        chosen,
        carrier_assumed,
        outline_assumed,
        ..
    } = eval;
    let work = resolution.profile_work;
    let result = chosen.and_then(|selected| chosen_regions(&sampled, &selected, tolerance, work));
    if result.is_some() && carrier_assumed {
        resolution.profile_work.note_cap_carrier_assumed();
    }
    if result.is_some() && outline_assumed {
        resolution.profile_work.note_cap_outline_assumed();
    }
    Ok(result)
}

/// The material a transition leaves on one plane parallel to the sketch:
/// the faces on it before the transition that it deleted or changed, and
/// the faces on it after the transition that it inserted or changed.
struct PlaneSides {
    offset: f64,
    before: Vec<Cap>,
    after: Vec<Cap>,
}

impl PlaneSides {
    /// Whether the plane held material over `point` before the transition.
    fn held(&self, point: Point2) -> bool {
        self.before.iter().any(|cap| cap.contains(point))
    }

    /// Whether the plane holds material over `point` after the transition.
    fn holds(&self, point: Point2) -> bool {
        self.after.iter().any(|cap| cap.contains(point))
    }

    fn changed(&self, point: Point2) -> bool {
        self.held(point) != self.holds(point)
    }

    /// The regions over which the transition changed the material.
    fn changed_regions(&self, sampled: &[Sampled<'_>]) -> Vec<usize> {
        sampled
            .iter()
            .enumerate()
            .filter(|(_, region)| self.changed(region.point))
            .map(|(index, _)| index)
            .collect()
    }
}

/// The planes parallel to the sketch that the transition from `before` to
/// `after` changed. A plane on which any changed face has no proven cap is
/// left out. `None` when a changed face has no surface binding or several,
/// or its surface several plane rows.
fn changed_planes(
    sketch: &crate::design::sketches::Sketch,
    topologies: (&AsmHistoricalTopology, &AsmHistoricalTopology),
    faces: &crate::history_records::AsmHistoricalEntityDelta,
    tolerance: f64,
) -> Option<Vec<PlaneSides>> {
    changed_planes_with_gaps(sketch, topologies, faces, tolerance).map(|(planes, _)| planes)
}

/// `changed_planes` and the heights of the planes it left out because a
/// changed face on them has no proven cap.
fn changed_planes_with_gaps(
    sketch: &crate::design::sketches::Sketch,
    (before, after): (&AsmHistoricalTopology, &AsmHistoricalTopology),
    faces: &crate::history_records::AsmHistoricalEntityDelta,
    tolerance: f64,
) -> Option<(Vec<PlaneSides>, Vec<f64>)> {
    let frame = PlaneFrame::of_sketch(sketch);
    let mut planes: Vec<PlaneSides> = Vec::new();
    let mut incomplete: Vec<f64> = Vec::new();
    let sides = [
        (before, faces.deleted.iter().chain(&faces.updated), true),
        (after, faces.inserted.iter().chain(&faces.updated), false),
    ];
    for (topology, changed, is_before) in sides {
        let index = HistoricalTopologyIndex::new(topology);
        for face in changed {
            let point = match parallel_plane_indexed(&index, *face, frame.normal) {
                ParallelPlane::At(point) => point,
                ParallelPlane::Elsewhere => continue,
                ParallelPlane::Unreadable => return None,
            };
            let offset = frame.height(point);
            let Some(cap) = face_cap_indexed(&frame, &index, *face, tolerance) else {
                incomplete.push(offset);
                continue;
            };
            let index = match planes
                .iter()
                .position(|plane| (plane.offset - offset).abs() <= tolerance)
            {
                Some(index) => index,
                None => {
                    planes.push(PlaneSides {
                        offset,
                        before: Vec::new(),
                        after: Vec::new(),
                    });
                    planes.len() - 1
                }
            };
            if is_before {
                planes[index].before.push(cap);
            } else {
                planes[index].after.push(cap);
            }
        }
    }
    planes.retain(|plane| {
        !incomplete
            .iter()
            .any(|offset| (plane.offset - offset).abs() <= tolerance)
    });
    Some((planes, incomplete))
}

/// The regions bounded only by the curves of the stored profiles `current`
/// names that the transition from `previous_state_id` to `state_id` cut out
/// of the planes parallel to the sketch it changed.
///
/// A region is cut when a changed plane held its interior before the
/// transition and does not after it, and kept when a changed plane holds it
/// on both sides. `None` when a candidate region has no such evidence or
/// conflicting evidence, when the cut regions do not use every profile
/// curve, or when they are the regions `current` already covers.
pub(super) fn removed_profile_selection(
    sketch: &crate::design::sketches::Sketch,
    resolution: super::ScopedExtrudeProfileResolution<'_>,
    state_ids: (i64, i64),
    current: Option<&ResolvedProfileSelection>,
) -> Result<Option<ResolvedProfileSelection>, CodecError> {
    removed_regions(sketch, resolution, state_ids, current, false)
}

/// The regions a Cut removed from the changed planes, whatever curves bound
/// them, in place of a stored profile `current` read as whole profile loops,
/// with or without holes. At least one
/// taken region must use a curve outside those loops, and the taken regions
/// must not be the regions `current` covers. Regions no changed plane holds on
/// either side are not evidence and stay unselected. `None` when a region
/// gains material, when one is both removed and kept, or when no region is
/// removed. The caller runs it only for a Cut.
pub(super) fn removed_regions_beyond_profile(
    sketch: &crate::design::sketches::Sketch,
    resolution: super::ScopedExtrudeProfileResolution<'_>,
    state_ids: (i64, i64),
    current: Option<&ResolvedProfileSelection>,
) -> Result<Option<ResolvedProfileSelection>, CodecError> {
    removed_regions(sketch, resolution, state_ids, current, true)
}

/// The profile loops a stored profile reading names: its loops, or the outer
/// and hole loops of regions made of whole profile loops. `None` for a
/// reading with any other region.
fn stored_profile_loops(current: &ResolvedProfileSelection) -> Option<Vec<u32>> {
    match current {
        ResolvedProfileSelection::Loops(indices) => Some(indices.clone()),
        ResolvedProfileSelection::Regions(regions) => {
            let mut indices = Vec::new();
            for region in regions {
                let crate::design::profiles::SketchProfileRegion::Loops { loops } = region else {
                    return None;
                };
                indices.push(loops.outer());
                indices.extend(loops.holes().iter().copied());
            }
            Some(indices)
        }
    }
}

fn removed_regions(
    sketch: &crate::design::sketches::Sketch,
    resolution: super::ScopedExtrudeProfileResolution<'_>,
    state_ids: (i64, i64),
    current: Option<&ResolvedProfileSelection>,
    beyond_profile: bool,
) -> Result<Option<ResolvedProfileSelection>, CodecError> {
    let Some(current) = current else {
        return Ok(None);
    };
    let Some(indices) = stored_profile_loops(current) else {
        return Ok(None);
    };
    let mut curves = HashSet::new();
    for index in &indices {
        let Some(profile) = usize::try_from(*index)
            .ok()
            .and_then(|index| sketch.profiles.as_slice().get(index))
        else {
            return Ok(None);
        };
        curves.extend(profile.iter().map(|use_| &use_.entity));
    }
    let entities = resolution.entities;
    let tolerance = resolution.linear_tolerance;
    let work = resolution.profile_work;
    let ctx = resolution.ctx;
    let Some(step) = Step::of(resolution.histories, state_ids) else {
        return Ok(None);
    };
    let Some(before) = step.before() else {
        return Ok(None);
    };
    let Some(planes) = step.changed_planes(&before, sketch, tolerance) else {
        return Ok(None);
    };
    if planes.is_empty() {
        return Ok(None);
    }
    let Some(regions) = atomic_sketch_regions(sketch, entities, tolerance, work, ctx)? else {
        return Ok(None);
    };
    let Some(sampled) = sample_regions(&regions, tolerance, work) else {
        return Ok(None);
    };
    let mut selected = Vec::new();
    let mut used = HashSet::new();
    for (index, region) in sampled.iter().enumerate() {
        if !beyond_profile
            && !region
                .region
                .boundary
                .iter()
                .all(|use_| curves.contains(&use_.entity))
        {
            continue;
        }
        let mut removed = false;
        let mut kept = false;
        for plane in &planes {
            match (plane.held(region.point), plane.holds(region.point)) {
                (true, true) => kept = true,
                (true, false) => removed = true,
                (false, true) => return Ok(None),
                (false, false) => {}
            }
        }
        if removed == kept {
            // A region over no material on any changed plane is no evidence
            // either way; the beyond-profile reading leaves it unselected.
            if beyond_profile && !removed {
                continue;
            }
            return Ok(None);
        }
        if removed {
            selected.push(index);
            used.extend(region.region.boundary.iter().map(|use_| &use_.entity));
        }
    }
    if selected.is_empty()
        || if beyond_profile {
            used.iter().all(|entity| curves.contains(entity))
        } else {
            used != curves
        }
    {
        return Ok(None);
    }
    let points: Vec<Point2> = sampled.iter().map(|region| region.point).collect();
    if covered_regions(sketch, entities, current, &points, tolerance, work, ctx)?
        .is_some_and(|covered| covered == selected)
    {
        return Ok(None);
    }
    let selection = chosen_regions(&sampled, &selected, tolerance, work);
    if selection.is_some() {
        if beyond_profile {
            work.note_cut_regions_beyond_profile();
        } else {
            work.note_cut_regions_assumed();
        }
    }
    Ok(selection)
}

/// The `selected` regions as `trimmed_selection` states them, with a note for
/// `work` where a curve outside the arrangement can make an island in one.
fn chosen_regions(
    sampled: &[Sampled<'_>],
    selected: &[usize],
    tolerance: f64,
    work: &ProfileGeometryWork,
) -> Option<ResolvedProfileSelection> {
    let regions = trimmed_selection(sampled, selected, tolerance)?;
    if selected
        .iter()
        .any(|index| sampled[*index].region.island_absence_assumed)
    {
        work.note_island_absence_assumed();
    }
    Some(regions)
}

/// The `selected` regions as trimmed regions, each with every region nested
/// directly in it as a hole. A nested region that is also selected is its own
/// trimmed region, so the regions do not overlap.
fn trimmed_selection(
    sampled: &[Sampled<'_>],
    selected: &[usize],
    tolerance: f64,
) -> Option<ResolvedProfileSelection> {
    let rings: Vec<Vec<&[Point2]>> = selected
        .iter()
        .map(|index| {
            std::iter::once(sampled[*index].region.polyline.as_slice())
                .chain(
                    sampled[*index]
                        .nested
                        .iter()
                        .map(|nested| sampled[*nested].region.polyline.as_slice()),
                )
                .collect()
        })
        .collect();
    let points: Vec<_> = selected.iter().map(|index| sampled[*index].point).collect();
    if !overlap::interiors_are_disjoint(&rings, &points, tolerance) {
        return None;
    }
    let mut out = Vec::new();
    for &index in selected {
        let region = &sampled[index];
        let holes = region
            .nested
            .iter()
            .map(|nested| {
                sampled[*nested]
                    .region
                    .boundary
                    .iter()
                    .rev()
                    .map(|use_| {
                        let mut use_ = use_.clone();
                        use_.reversed = !use_.reversed;
                        use_
                    })
                    .collect()
            })
            .collect();
        let Ok(region) = crate::design::profiles::SketchProfileRegion::trimmed(
            region.region.boundary.clone(),
            holes,
        ) else {
            return None;
        };
        out.push(region);
    }
    Some(ResolvedProfileSelection::Regions(out))
}

/// How the outline of chosen regions agrees with a cap boundary.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Agreement {
    /// Every outline piece and cap piece covers the other on its carrier.
    Exact,
    /// The lines and arcs agree exactly; a curve of another kind agrees with
    /// the cap at sample points only.
    Sampled,
    /// The outline and the cap differ.
    No,
}

/// Whether the outline of the union of the `chosen` regions and the cap's
/// boundary cover each other.
///
/// Each boundary use of a chosen region counts once, and once more as a
/// hole of that region for each region nested directly in it. A use counted
/// an even number of times separates two chosen regions; the rest form the
/// outline. Every outline line or arc must lie on cap pieces of the same
/// carrier over its whole interval. When the outline holds only lines and
/// arcs, every cap piece must lie on outline pieces, and the agreement is
/// exact. A use on any other curve is sampled: its ends must lie on the cap
/// boundary, and each cap edge the lines and arcs leave uncovered must run
/// along the samples at the points it was measured or proven at.
fn outlines_agree(
    cap: &Cap,
    sampled: &[Sampled<'_>],
    chosen: &[usize],
    entities: &[crate::design::sketches::SketchEntity],
    tolerance: f64,
    ctx: &DecodeContext<'_>,
) -> Result<Agreement, CodecError> {
    outlines_agree_indexed(cap, sampled, chosen, entities, None, tolerance, ctx)
}

fn outlines_agree_indexed(
    cap: &Cap,
    sampled: &[Sampled<'_>],
    chosen: &[usize],
    entities: &[crate::design::sketches::SketchEntity],
    work: Option<&ProfileGeometryWork>,
    tolerance: f64,
    ctx: &DecodeContext<'_>,
) -> Result<Agreement, CodecError> {
    type Curve<'a> = (
        &'a cadmpeg_ir::design::ids::SketchEntityId,
        [f64; 2],
        Vec<Point2>,
        usize,
    );
    let rings = chosen
        .iter()
        .flat_map(|index| std::iter::once(*index).chain(sampled[*index].nested.iter().copied()));
    let mut counted: Vec<(&cadmpeg_ir::design::ids::SketchEntityId, Piece, usize)> = Vec::new();
    let mut curves: Vec<Curve<'_>> = Vec::new();
    for ring in rings {
        for use_ in &sampled[ring].region.boundary {
            let carrier = match work {
                Some(work) => boundary_use_carrier_indexed(use_, entities, work),
                None => boundary_use_carrier(use_, entities),
            };
            let Some(carrier) = carrier else {
                let [from, to] = use_.parameter_range.endpoints();
                let range = [from.min(to), from.max(to)];
                if let Some((_, _, _, count)) = curves
                    .iter_mut()
                    .find(|(entity, other, _, _)| *entity == &use_.entity && *other == range)
                {
                    *count += 1;
                    continue;
                }
                let points = match work {
                    Some(work) => {
                        boundary_use_samples_indexed(use_, entities, work, CURVE_SAMPLES, ctx)?
                    }
                    None => boundary_use_samples(use_, entities, CURVE_SAMPLES, ctx)?,
                };
                let Some(points) = points else {
                    return Ok(Agreement::No);
                };
                curves.push((&use_.entity, range, points, 1));
                continue;
            };
            let piece = match carrier {
                BoundaryCarrier::Line { start, end } => Piece::Line(start, end),
                BoundaryCarrier::Arc {
                    center,
                    radius,
                    start,
                    sweep,
                } => Piece::Arc {
                    center,
                    radius,
                    start,
                    sweep,
                },
            };
            match counted
                .iter_mut()
                .find(|(entity, other, _)| *entity == &use_.entity && piece.same(other, tolerance))
            {
                Some((_, _, count)) => *count += 1,
                None => counted.push((&use_.entity, piece, 1)),
            }
        }
    }
    let outline: Vec<&Piece> = counted
        .iter()
        .filter(|(_, _, count)| count % 2 == 1)
        .map(|(_, piece, _)| piece)
        .collect();
    let curves: Vec<&[Point2]> = curves
        .iter()
        .filter(|(_, _, _, count)| count % 2 == 1)
        .map(|(_, _, points, _)| points.as_slice())
        .collect();
    let cap_pieces: Vec<&Piece> = cap.pieces.iter().collect();
    if outline.is_empty() && curves.is_empty()
        || !outline
            .iter()
            .all(|piece| piece.covered_by(&cap_pieces, tolerance))
    {
        return Ok(Agreement::No);
    }
    if curves.is_empty() {
        let covered = cap
            .pieces
            .iter()
            .all(|piece| piece.covered_by(&outline, tolerance));
        return Ok(if covered {
            Agreement::Exact
        } else {
            Agreement::No
        });
    }
    // The curve meets the rest of the outline where the cap does.
    let on_cap = |point: Option<&Point2>| {
        point.is_some_and(|point| {
            cap.pieces
                .iter()
                .any(|piece| piece.distance(*point) <= tolerance)
        })
    };
    if !curves
        .iter()
        .all(|points| on_cap(points.first()) && on_cap(points.last()))
    {
        return Ok(Agreement::No);
    }
    // A cap edge the lines and arcs leave uncovered runs along a curve: its
    // measured points, or its proven piece's points, lie on the samples.
    let along_curve = |point: &Point2| {
        curves
            .iter()
            .any(|points| polyline_distance(*point, points) <= tolerance + polyline_slack(points))
    };
    for (piece, measured) in cap.pieces.iter().zip(&cap.measured) {
        if piece.covered_by(&outline, tolerance) {
            continue;
        }
        let along = match measured {
            Some(points) => points.iter().all(along_curve),
            None => piece.points().iter().all(along_curve),
        };
        if !along {
            return Ok(Agreement::No);
        }
    }
    Ok(Agreement::Sampled)
}

/// The distance from `point` to the open polyline `points`.
fn polyline_distance(point: Point2, points: &[Point2]) -> f64 {
    points
        .windows(2)
        .map(|pair| point_chord_distance(point, (pair[0], pair[1])))
        .fold(f64::INFINITY, f64::min)
}

/// How far a curve may bow away from its sample polyline: one eighth of the
/// longest sample spacing, the sagitta of a chord of that length on a circle
/// of the same diameter.
fn polyline_slack(points: &[Point2]) -> f64 {
    points
        .windows(2)
        .map(|pair| distance(pair[0], pair[1]))
        .fold(0.0, f64::max)
        / 8.0
}

/// Whether ordered intervals reach from `from` to `to` without a gap wider
/// than `slack`.
fn intervals_cover(mut intervals: Vec<(f64, f64)>, from: f64, to: f64, slack: f64) -> bool {
    intervals.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut reach = from;
    for (low, high) in intervals {
        if reach >= to - slack {
            break;
        }
        if low > reach + slack {
            return false;
        }
        reach = reach.max(high);
    }
    reach >= to - slack
}

fn unique_state(
    histories: &[AsmHistory],
    state_id: i64,
) -> Option<(std::sync::Arc<AsmHistoricalTopology>, &AsmDeltaState)> {
    let mut states = histories
        .iter()
        .flat_map(|history| history.states().iter().map(move |state| (history, state)))
        .filter(|(_, state)| state.state_id == state_id);
    let (history, state) = states.next()?;
    if states.next().is_some() {
        return None;
    }
    Some((history.topology(state)?, state))
}

/// One transition between two states, and the topology after it.
struct Step<'a> {
    histories: &'a [AsmHistory],
    after: std::sync::Arc<AsmHistoricalTopology>,
    transition: &'a AsmHistoricalTransition,
}

impl<'a> Step<'a> {
    /// The step to the first state from the second. `None` when several states
    /// have the first id, or when its transition starts at another state.
    fn of(histories: &'a [AsmHistory], (state_id, previous): (i64, i64)) -> Option<Self> {
        let (after, state) = unique_state(histories, state_id)?;
        let transition = state.transition.as_ref()?;
        (transition.previous_state_id == Some(previous)).then_some(Self {
            histories,
            after,
            transition,
        })
    }

    /// The topology before the step.
    fn before(&self) -> Option<std::sync::Arc<AsmHistoricalTopology>> {
        let (before, _) = unique_state(self.histories, self.transition.previous_state_id?)?;
        Some(before)
    }

    fn changed_planes(
        &self,
        before: &AsmHistoricalTopology,
        sketch: &crate::design::sketches::Sketch,
        tolerance: f64,
    ) -> Option<Vec<PlaneSides>> {
        let faces = &self.transition.topology.faces;
        changed_planes(sketch, (before, &self.after), faces, tolerance)
    }
}

fn unique_state_pair_with_envelopes(
    histories: &[AsmHistory],
    before_state_id: i64,
    after_state_id: i64,
) -> Option<(
    std::sync::Arc<AsmHistoricalTopology>,
    std::sync::Arc<AsmHistoricalTopology>,
)> {
    let mut before_iter = histories
        .iter()
        .flat_map(|history| history.states().iter().map(move |state| (history, state)))
        .filter(|(_, state)| state.state_id == before_state_id);
    let (before_history, before_state) = before_iter.next()?;
    if before_iter.next().is_some() {
        return None;
    }
    let mut after_iter = histories
        .iter()
        .flat_map(|history| history.states().iter().map(move |state| (history, state)))
        .filter(|(_, state)| state.state_id == after_state_id);
    let (after_history, after_state) = after_iter.next()?;
    if after_iter.next().is_some() || !std::ptr::eq(before_history, after_history) {
        return None;
    }
    after_history.topology_pair_with_envelopes(before_state, after_state)
}

#[derive(Clone, Copy)]
enum OneOrMany<T> {
    One(T),
    Many,
}

fn insert_one_or_many<T>(map: &mut FastSlotMap<i64, OneOrMany<T>>, key: i64, value: T) {
    map.entry(key)
        .and_modify(|slot| *slot = OneOrMany::Many)
        .or_insert(OneOrMany::One(value));
}

fn sole_indexed<T: Copy>(
    map: &FastSlotMap<i64, OneOrMany<T>>,
    key: i64,
) -> Result<Option<T>, Several> {
    match map.get(&key) {
        None => Ok(None),
        Some(OneOrMany::One(value)) => Ok(Some(*value)),
        Some(OneOrMany::Many) => Err(Several),
    }
}

#[inline]
fn sole_by_key<T>(
    slice: &[T],
    sorted: bool,
    key: i64,
    key_of: impl Fn(&T) -> i64,
) -> Result<Option<&T>, Several> {
    if sorted {
        let i = slice.partition_point(|row| key_of(row) < key);
        if i >= slice.len() || key_of(&slice[i]) != key {
            return Ok(None);
        }
        if i + 1 < slice.len() && key_of(&slice[i + 1]) == key {
            return Err(Several);
        }
        return Ok(Some(&slice[i]));
    }
    sole(slice.iter().filter(|row| key_of(row) == key))
}

#[inline]
fn rows_by_key<T>(slice: &[T], sorted: bool, key: i64, key_of: impl Fn(&T) -> i64) -> Vec<&T> {
    if sorted {
        let start = slice.partition_point(|row| key_of(row) < key);
        let mut end = start;
        while end < slice.len() && key_of(&slice[end]) == key {
            end += 1;
        }
        return slice[start..end].iter().collect();
    }
    slice.iter().filter(|row| key_of(row) == key).collect()
}

/// Fast non-cryptographic hasher for internal bounded slot-index tables.
#[derive(Default)]
struct CapSlotHasher(u64);

impl std::hash::Hasher for CapSlotHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }

    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            let mixed = self.0.rotate_left(5) ^ u64::from(byte);
            // wrapping-exception: 64-bit multiplicative hash mixing operates modulo 2^64
            self.0 = mixed.wrapping_mul(0x517c_c1b7_2722_0a95);
        }
    }

    #[inline]
    fn write_i64(&mut self, value: i64) {
        let mixed = self.0.rotate_left(5) ^ u64::from_ne_bytes(value.to_ne_bytes());
        // wrapping-exception: 64-bit multiplicative hash mixing operates modulo 2^64
        self.0 = mixed.wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

type FastSlotMap<K, V> = HashMap<K, V, std::hash::BuildHasherDefault<CapSlotHasher>>;

const SORTED_FACE_SURFACES: u16 = 1 << 0;
const SORTED_SURFACE_PLANES: u16 = 1 << 1;
const SORTED_VERTEX_POINTS: u16 = 1 << 2;
const SORTED_POINT_POSITIONS: u16 = 1 << 3;
const SORTED_FACE_LOOPS: u16 = 1 << 4;
const SORTED_LOOP_COEDGES: u16 = 1 << 5;
const SORTED_COEDGE_BY_ID: u16 = 1 << 6;
const SORTED_EDGE_VERTICES: u16 = 1 << 7;
const SORTED_EDGE_SAMPLES: u16 = 1 << 8;
const SORTED_EDGE_CURVES: u16 = 1 << 9;
const SORTED_CURVE_AXES: u16 = 1 << 10;
const SORTED_SURFACE_CYLINDERS: u16 = 1 << 11;

struct CoedgesByEdge<'a> {
    coedges: Vec<&'a AsmHistoricalCoedge>,
    ranges: FastSlotMap<i64, std::ops::Range<usize>>,
}

impl<'a> CoedgesByEdge<'a> {
    fn get(&self, edge: i64) -> Option<&[&'a AsmHistoricalCoedge]> {
        let range = self.ranges.get(&edge)?;
        self.coedges.get(range.clone())
    }
}

/// Zero-allocation sorted-slice view over one [`AsmHistoricalTopology`],
/// building reverse indexes only lazily when a non-straight edge queries
/// adjacent cylindrical faces.
pub(super) struct HistoricalTopologyIndex<'a> {
    topology: &'a AsmHistoricalTopology,
    sorted_mask: u16,
    loop_owner_face: std::cell::OnceCell<FastSlotMap<i64, OneOrMany<i64>>>,
    coedges_by_edge: std::cell::OnceCell<CoedgesByEdge<'a>>,
}

impl<'a> HistoricalTopologyIndex<'a> {
    pub(super) fn new(topology: &'a AsmHistoricalTopology) -> Self {
        let mut sorted_mask = 0_u16;
        if topology.face_surfaces.is_sorted_by_primary_key() {
            sorted_mask |= SORTED_FACE_SURFACES;
        }
        if topology.surface_planes.is_sorted_by_primary_key() {
            sorted_mask |= SORTED_SURFACE_PLANES;
        }
        if topology.vertex_points.is_sorted_by_primary_key() {
            sorted_mask |= SORTED_VERTEX_POINTS;
        }
        if topology.point_positions.is_sorted_by_primary_key() {
            sorted_mask |= SORTED_POINT_POSITIONS;
        }
        if topology.face_loops.is_sorted_by_primary_key() {
            sorted_mask |= SORTED_FACE_LOOPS;
        }
        if topology.loop_coedges.is_sorted_by_primary_key() {
            sorted_mask |= SORTED_LOOP_COEDGES;
        }
        if topology.coedge_topology.is_sorted_by_primary_key() {
            sorted_mask |= SORTED_COEDGE_BY_ID;
        }
        if topology.edge_vertices.is_sorted_by_primary_key() {
            sorted_mask |= SORTED_EDGE_VERTICES;
        }
        if topology.edge_samples.is_sorted_by_primary_key() {
            sorted_mask |= SORTED_EDGE_SAMPLES;
        }
        if topology.edge_curves.is_sorted_by_primary_key() {
            sorted_mask |= SORTED_EDGE_CURVES;
        }
        if topology.curve_axes.is_sorted_by_primary_key() {
            sorted_mask |= SORTED_CURVE_AXES;
        }
        if topology.surface_cylinders.is_sorted_by_primary_key() {
            sorted_mask |= SORTED_SURFACE_CYLINDERS;
        }
        Self {
            topology,
            sorted_mask,
            loop_owner_face: std::cell::OnceCell::new(),
            coedges_by_edge: std::cell::OnceCell::new(),
        }
    }

    #[inline]
    fn is_sorted(&self, flag: u16) -> bool {
        self.sorted_mask & flag != 0
    }

    fn face_surface(&self, face: i64) -> Result<Option<i64>, Several> {
        sole_by_key(
            &self.topology.face_surfaces,
            self.is_sorted(SORTED_FACE_SURFACES),
            face,
            |row| row.entity,
        )
        .map(|row| row.map(|binding| binding.carrier))
    }

    fn surface_plane(
        &self,
        surface: i64,
    ) -> Result<Option<&'a crate::history_records::AsmHistoricalPlane>, Several> {
        sole_by_key(
            &self.topology.surface_planes,
            self.is_sorted(SORTED_SURFACE_PLANES),
            surface,
            |row| row.surface,
        )
    }

    fn surface_cylinders(
        &self,
        surface: i64,
    ) -> Option<Vec<&'a crate::history_records::AsmHistoricalCylinder>> {
        let rows = rows_by_key(
            &self.topology.surface_cylinders,
            self.is_sorted(SORTED_SURFACE_CYLINDERS),
            surface,
            |row| row.surface,
        );
        (!rows.is_empty()).then_some(rows)
    }

    fn face_loops(&self, face: i64) -> Result<Option<&'a [i64]>, Several> {
        sole_by_key(
            &self.topology.face_loops,
            self.is_sorted(SORTED_FACE_LOOPS),
            face,
            |row| row.owner_ref,
        )
        .map(|row| row.map(|rel| rel.member_refs.as_slice()))
    }

    fn loop_coedges(&self, loop_id: i64) -> Result<Option<&'a [i64]>, Several> {
        sole_by_key(
            &self.topology.loop_coedges,
            self.is_sorted(SORTED_LOOP_COEDGES),
            loop_id,
            |row| row.owner_ref,
        )
        .map(|row| row.map(|rel| rel.member_refs.as_slice()))
    }

    fn coedge_by_id(&self, coedge: i64) -> Result<Option<&'a AsmHistoricalCoedge>, Several> {
        sole_by_key(
            &self.topology.coedge_topology,
            self.is_sorted(SORTED_COEDGE_BY_ID),
            coedge,
            |row| row.coedge,
        )
    }

    fn edge_curve(
        &self,
        edge: i64,
    ) -> Result<Option<&'a crate::history_records::AsmHistoricalOptionalCarrierBinding>, Several>
    {
        sole_by_key(
            &self.topology.edge_curves,
            self.is_sorted(SORTED_EDGE_CURVES),
            edge,
            |row| row.entity,
        )
    }

    fn edge_vertices(
        &self,
        edge: i64,
    ) -> Result<Option<&'a crate::history_records::AsmHistoricalEdge>, Several> {
        sole_by_key(
            &self.topology.edge_vertices,
            self.is_sorted(SORTED_EDGE_VERTICES),
            edge,
            |row| row.edge,
        )
    }

    fn curve_axis(
        &self,
        curve: i64,
    ) -> Result<Option<&'a crate::history_records::AsmHistoricalCurveAxis>, Several> {
        sole_by_key(
            &self.topology.curve_axes,
            self.is_sorted(SORTED_CURVE_AXES),
            curve,
            |row| row.curve,
        )
    }

    fn planes_only(topology: &'a AsmHistoricalTopology) -> Self {
        Self::new(topology)
    }

    fn with_planes(_topology: &'a AsmHistoricalTopology, planes: Self) -> Self {
        planes
    }

    fn loop_owner_face(&self) -> &FastSlotMap<i64, OneOrMany<i64>> {
        self.loop_owner_face.get_or_init(|| {
            use std::hash::BuildHasherDefault;
            let mut map = FastSlotMap::with_capacity_and_hasher(
                self.topology.face_loops.len(),
                BuildHasherDefault::default(),
            );
            for rel in &self.topology.face_loops {
                for &loop_id in &rel.member_refs {
                    insert_one_or_many(&mut map, loop_id, rel.owner_ref);
                }
            }
            map
        })
    }

    fn coedges_by_edge(&self) -> &CoedgesByEdge<'a> {
        self.coedges_by_edge.get_or_init(|| {
            use std::hash::BuildHasherDefault;
            let mut counts: FastSlotMap<i64, usize> = FastSlotMap::with_capacity_and_hasher(
                self.topology.edge_vertices.len(),
                BuildHasherDefault::default(),
            );
            for row in &self.topology.coedge_topology {
                *counts.entry(row.edge).or_insert(0) += 1;
            }
            let mut ranges: FastSlotMap<i64, std::ops::Range<usize>> =
                FastSlotMap::with_capacity_and_hasher(counts.len(), BuildHasherDefault::default());
            let mut cursors: FastSlotMap<i64, usize> =
                FastSlotMap::with_capacity_and_hasher(counts.len(), BuildHasherDefault::default());
            let mut offset = 0_usize;
            for (edge, count) in counts {
                ranges.insert(edge, offset..offset + count);
                cursors.insert(edge, offset);
                offset += count;
            }
            let mut coedges = Vec::with_capacity(offset);
            if let Some(first) = self.topology.coedge_topology.first() {
                coedges.resize(offset, first);
                for row in &self.topology.coedge_topology {
                    if let Some(slot) = cursors.get_mut(&row.edge) {
                        coedges[*slot] = row;
                        *slot += 1;
                    }
                }
            }
            CoedgesByEdge { coedges, ranges }
        })
    }
}

/// The inserted planar faces parallel to the frame on `plane`, each with every
/// loop resolved, and their height. `None` when an inserted face has no surface
/// binding or several, or its surface several plane rows.
fn far_caps(
    frame: &PlaneFrame,
    topology: &AsmHistoricalTopology,
    inserted: &[i64],
    plane: CapPlane,
    tolerance: f64,
) -> Option<(f64, Vec<Cap>)> {
    let index = HistoricalTopologyIndex::new(topology);
    let mut caps: Vec<(f64, Cap)> = Vec::new();
    for face in inserted {
        let origin = match parallel_plane_indexed(&index, *face, frame.normal) {
            ParallelPlane::At(origin) => origin,
            ParallelPlane::Elsewhere => continue,
            ParallelPlane::Unreadable => return None,
        };
        let height = frame.height(origin);
        let cap = face_cap_reading_indexed(frame, &index, *face, tolerance)?;
        caps.push((height, cap));
    }
    let far = match plane {
        CapPlane::At(height) => height,
        CapPlane::Farthest { reach } => {
            let farthest = |reach: f64| {
                caps.iter()
                    .map(|(height, _)| *height)
                    .filter(|height| height.abs() <= reach + tolerance)
                    .max_by(|a, b| a.abs().total_cmp(&b.abs()).then(a.total_cmp(b)))
            };
            reach
                .and_then(farthest)
                .or_else(|| farthest(f64::INFINITY))?
        }
    };
    let caps: Vec<Cap> = caps
        .into_iter()
        .filter(|(height, _)| (height - far).abs() <= tolerance)
        .map(|(_, cap)| cap)
        .collect();
    (!caps.is_empty()).then_some((far, caps))
}

/// What the surface binding of a face states about a plane parallel to a
/// normal.
enum ParallelPlane {
    /// A point of the face's plane, which is parallel to the normal's plane.
    At(Point3),
    /// The face's surface has no plane row, or its plane is not parallel.
    Elsewhere,
    /// The face has no surface binding or several, or its surface several
    /// plane rows.
    Unreadable,
}

fn parallel_plane_indexed(
    index: &HistoricalTopologyIndex<'_>,
    face: i64,
    normal: cadmpeg_ir::math::Vector3,
) -> ParallelPlane {
    let Ok(Some(binding)) = sole_by_key(
        &index.topology.face_surfaces,
        index.is_sorted(SORTED_FACE_SURFACES),
        face,
        |row| row.entity,
    ) else {
        return ParallelPlane::Unreadable;
    };
    parallel_plane_of(
        sole_by_key(
            &index.topology.surface_planes,
            index.is_sorted(SORTED_SURFACE_PLANES),
            binding.carrier,
            |row| row.surface,
        ),
        normal,
    )
}

fn parallel_plane(
    topology: &AsmHistoricalTopology,
    face: i64,
    normal: cadmpeg_ir::math::Vector3,
) -> ParallelPlane {
    let Ok(Some(binding)) = sole(
        topology
            .face_surfaces
            .iter()
            .filter(|binding| binding.entity == face),
    ) else {
        return ParallelPlane::Unreadable;
    };
    parallel_plane_of(
        sole(
            topology
                .surface_planes
                .iter()
                .filter(|plane| plane.surface == binding.carrier),
        ),
        normal,
    )
}

/// How the plane rows of a face's surface lie against `normal`.
fn parallel_plane_of(
    plane: Result<Option<&AsmHistoricalPlane>, Several>,
    normal: cadmpeg_ir::math::Vector3,
) -> ParallelPlane {
    match plane {
        Err(Several) => ParallelPlane::Unreadable,
        Ok(Some(plane)) if (plane.normal.dot(normal).abs() - 1.0).abs() <= PARALLEL_CAP => {
            ParallelPlane::At(plane.origin)
        }
        Ok(_) => ParallelPlane::Elsewhere,
    }
}

/// The pieces of `caps` on the outline of their union: the union holds one
/// side of the piece's middle and not the other. `None` when a piece has no
/// sides.
fn union_outline(caps: &[Cap], tolerance: f64) -> Option<Vec<&Piece>> {
    let in_union = |point: Point2| caps.iter().any(|cap| cap.contains(point));
    let offset = SIDE_OFFSET * tolerance;
    let mut outline = Vec::new();
    for piece in caps.iter().flat_map(|cap| cap.pieces.iter()) {
        let (left, right) = piece.sides_of_middle(offset)?;
        if in_union(left) != in_union(right) {
            outline.push(piece);
        }
    }
    Some(outline)
}

/// Whether the outlines of the unions of `faces` and of `caps` cover each
/// other, carrier by carrier over their whole intervals.
pub(super) fn face_outlines_cover_caps(caps: &[Cap], faces: &[Cap], tolerance: f64) -> bool {
    let (Some(boundary), Some(outline)) = (
        union_outline(caps, tolerance),
        union_outline(faces, tolerance),
    ) else {
        return false;
    };
    !outline.is_empty()
        && outline
            .iter()
            .all(|piece| piece.covered_by(&boundary, tolerance))
        && boundary
            .iter()
            .all(|piece| piece.covered_by(&outline, tolerance))
}

pub(super) fn face_cap_indexed(
    frame: &PlaneFrame,
    index: &HistoricalTopologyIndex<'_>,
    face: i64,
    tolerance: f64,
) -> Option<Cap> {
    face_cap_reading_indexed(frame, index, face, tolerance).filter(|cap| !cap.assumed())
}

fn face_cap_reading_indexed(
    frame: &PlaneFrame,
    index: &HistoricalTopologyIndex<'_>,
    face: i64,
    tolerance: f64,
) -> Option<Cap> {
    let mut loops = Vec::new();
    let mut pieces = Vec::new();
    let mut corners = Vec::new();
    let mut measured = Vec::new();
    for steps in oriented_loops_indexed(index, face)? {
        let mut ring: Vec<Point2> = Vec::new();
        for (edge, from, to) in steps {
            let (piece, points) =
                edge_piece_indexed(frame, index, face, edge, (from, to), tolerance)?;
            measured.push(points);
            corners.push(frame.project(from));
            piece.push(&mut ring);
            pieces.push(piece);
        }
        if ring.len() < 3 {
            return None;
        }
        loops.push(ring);
    }
    let mut areas: Vec<f64> = loops.iter().map(|ring| polygon_area(ring).abs()).collect();
    let outer = areas
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .map(|(index, _)| index)?;
    let outer_area = areas.swap_remove(outer);
    let area = outer_area - areas.iter().sum::<f64>();
    (area > tolerance * tolerance).then(|| Cap::new(loops, pieces, corners, area, measured))
}

pub(super) fn oriented_loops_indexed(
    index: &HistoricalTopologyIndex<'_>,
    face: i64,
) -> Option<Vec<Vec<(i64, Point3, Point3)>>> {
    let position = |vertex: i64| -> Option<Point3> {
        let point = sole_by_key(
            &index.topology.vertex_points,
            index.is_sorted(SORTED_VERTEX_POINTS),
            vertex,
            |row| row.entity,
        )
        .ok()??
        .carrier;
        sole_by_key(
            &index.topology.point_positions,
            index.is_sorted(SORTED_POINT_POSITIONS),
            point,
            |row| row.point,
        )
        .ok()?
        .map(|row| row.position)
    };
    let mut loops = Vec::new();
    let mut edges_seen = 0usize;
    for loop_ in &sole_by_key(
        &index.topology.face_loops,
        index.is_sorted(SORTED_FACE_LOOPS),
        face,
        |row| row.owner_ref,
    )
    .ok()??
    .member_refs
    {
        let coedges = &sole_by_key(
            &index.topology.loop_coedges,
            index.is_sorted(SORTED_LOOP_COEDGES),
            *loop_,
            |row| row.owner_ref,
        )
        .ok()??
        .member_refs;
        edges_seen = edges_seen.checked_add(coedges.len())?;
        if coedges.is_empty() || edges_seen > CAP_EDGES {
            return None;
        }
        let mut ends = Vec::with_capacity(coedges.len());
        for coedge in coedges {
            let edge = sole_by_key(
                &index.topology.coedge_topology,
                index.is_sorted(SORTED_COEDGE_BY_ID),
                *coedge,
                |row| row.coedge,
            )
            .ok()??
            .edge;
            ends.push(
                sole_by_key(
                    &index.topology.edge_vertices,
                    index.is_sorted(SORTED_EDGE_VERTICES),
                    edge,
                    |row| row.edge,
                )
                .ok()??,
            );
        }
        loops.push(oriented_steps(&ends, position)?);
    }
    Some(loops)
}

/// The edges of one loop, each with the positions it runs from and to.
/// `None` when the edges do not close or a position is missing.
fn oriented_steps(
    ends: &[&AsmHistoricalEdge],
    position: impl Fn(i64) -> Option<Point3>,
) -> Option<Vec<(i64, Point3, Point3)>> {
    // Orient every edge, the first one by the edge after it, before drawing
    // any of them.
    let mut steps: Vec<(i64, i64, i64)> = Vec::with_capacity(ends.len());
    for (index, edge) in ends.iter().enumerate() {
        let (from, to) = (edge.start_vertex, edge.end_vertex);
        let step = match steps.last() {
            Some(&(_, _, previous)) if previous == from => (from, to),
            Some(&(_, _, previous)) if previous == to => (to, from),
            Some(_) => return None,
            None if ends.len() == 1 => (from, to),
            None => {
                let next = ends.get(index + 1)?;
                let next = [next.start_vertex, next.end_vertex];
                if next.contains(&to) {
                    (from, to)
                } else if next.contains(&from) {
                    (to, from)
                } else {
                    return None;
                }
            }
        };
        steps.push((edge.edge, step.0, step.1));
    }
    if steps.first()?.1 != steps.last()?.2 {
        return None;
    }
    steps
        .into_iter()
        .map(|(edge, from, to)| Some((edge, position(from)?, position(to)?)))
        .collect()
}

fn edge_piece_indexed(
    frame: &PlaneFrame,
    index: &HistoricalTopologyIndex<'_>,
    face: i64,
    edge: i64,
    (from, to): (Point3, Point3),
    tolerance: f64,
) -> Option<(Piece, Option<Vec<Point2>>)> {
    let normal = frame.normal;
    let start = frame.project(from);
    let end = frame.project(to);
    let interior = sole_by_key(
        &index.topology.edge_samples,
        index.is_sorted(SORTED_EDGE_SAMPLES),
        edge,
        |row| row.edge,
    )
    .ok()?
    .map(|row| frame.project(row.interior));
    let closed = distance(start, end) <= tolerance;
    let curve = sole_by_key(
        &index.topology.edge_curves,
        index.is_sorted(SORTED_EDGE_CURVES),
        edge,
        |row| row.entity,
    )
    .ok()?
    .and_then(|row| row.carrier);
    let axis = match curve {
        Some(curve) => sole_by_key(
            &index.topology.curve_axes,
            index.is_sorted(SORTED_CURVE_AXES),
            curve,
            |row| row.curve,
        )
        .ok()?,
        None => None,
    };
    if !closed {
        if let Some(axis) = axis {
            let chord = to.vector_from(from);
            let direction = axis.direction;
            let off_line = |point: Point3| {
                point.vector_from(axis.origin).cross(direction).norm() / direction.norm()
            };
            if direction.cross(chord).norm() <= STRAIGHT_CARRIER * direction.norm() * chord.norm()
                && off_line(from) <= tolerance
                && off_line(to) <= tolerance
            {
                return match interior {
                    Some(point) if point_chord_distance(point, (start, end)) > tolerance => None,
                    _ => Some((Piece::Line(start, end), None)),
                };
            }
        }
    }
    let mut surfaces = Vec::new();
    if let Some(coedges) = index.coedges_by_edge().get(edge) {
        let loop_owners = index.loop_owner_face();
        for row in coedges {
            let owner = sole_indexed(loop_owners, row.owner_loop).ok()??;
            if owner == face {
                continue;
            }
            let surface = sole_by_key(
                &index.topology.face_surfaces,
                index.is_sorted(SORTED_FACE_SURFACES),
                owner,
                |r| r.entity,
            )
            .ok()??
            .carrier;
            if !surfaces.contains(&surface) {
                surfaces.push(surface);
            }
        }
    }
    let mut cylinders = surfaces
        .iter()
        .flat_map(|surface| {
            rows_by_key(
                &index.topology.surface_cylinders,
                index.is_sorted(SORTED_SURFACE_CYLINDERS),
                *surface,
                |row| row.surface,
            )
        })
        .filter(|cylinder| {
            (cylinder.axis.dot(normal).abs() / cylinder.axis.norm() - 1.0).abs() <= PARALLEL_CAP
        });
    let Some(cylinder) = cylinders.next() else {
        let piece = sampled_piece(start, end, interior, closed, axis, normal, tolerance)?;
        let points = std::iter::once(start)
            .chain(interior)
            .chain([end])
            .collect();
        return Some((piece, Some(points)));
    };
    let center = frame.project(cylinder.origin);
    let radius = cylinder.radius;
    if cylinders.any(|other| {
        distance(frame.project(other.origin), center) > tolerance
            || (other.radius - radius).abs() > tolerance
    }) {
        return None;
    }
    let on_circle = |point: Point2| (distance(point, center) - radius).abs() <= tolerance;
    if radius <= tolerance || !on_circle(start) || !on_circle(end) {
        return None;
    }
    if closed {
        return Some((full_circle(center, radius, start), None));
    }
    let middle = interior?;
    if !on_circle(middle) {
        return None;
    }
    Some((arc_through(center, radius, start, middle, end), None))
}

/// Every loop of `face` as a frame polyline drawn from its proven pieces.
/// `None` when a loop does not close or an edge has no proven carrier.
#[cfg(test)]
pub(super) fn face_cap(
    frame: &PlaneFrame,
    topology: &AsmHistoricalTopology,
    face: i64,
    tolerance: f64,
) -> Option<Cap> {
    face_cap_reading(frame, topology, face, tolerance).filter(|cap| !cap.assumed())
}

/// Every loop of `face` as a frame polyline drawn from its pieces, an edge
/// without a proven carrier read from its ends and interior sample.
/// `None` when a loop does not close or an edge has no readable carrier.
#[cfg(test)]
pub(super) fn face_cap_reading(
    frame: &PlaneFrame,
    topology: &AsmHistoricalTopology,
    face: i64,
    tolerance: f64,
) -> Option<Cap> {
    let mut loops = Vec::new();
    let mut pieces = Vec::new();
    let mut corners = Vec::new();
    let mut measured = Vec::new();
    for steps in oriented_loops(topology, face)? {
        let mut ring: Vec<Point2> = Vec::new();
        for (edge, from, to) in steps {
            let (piece, points) = edge_piece(frame, topology, face, edge, (from, to), tolerance)?;
            measured.push(points);
            corners.push(frame.project(from));
            piece.push(&mut ring);
            pieces.push(piece);
        }
        if ring.len() < 3 {
            return None;
        }
        loops.push(ring);
    }
    let mut areas: Vec<f64> = loops.iter().map(|ring| polygon_area(ring).abs()).collect();
    let outer = areas
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .map(|(index, _)| index)?;
    let outer_area = areas.swap_remove(outer);
    let area = outer_area - areas.iter().sum::<f64>();
    (area > tolerance * tolerance).then(|| Cap::new(loops, pieces, corners, area, measured))
}

/// Each loop of `face` as its edges in loop order, each with the positions
/// it runs from and to. `None` when a loop does not close or a row is
/// missing.
pub(super) fn oriented_loops(
    topology: &AsmHistoricalTopology,
    face: i64,
) -> Option<Vec<Vec<(i64, Point3, Point3)>>> {
    let position = |vertex: i64| -> Option<Point3> {
        let point = sole(
            topology
                .vertex_points
                .iter()
                .filter(|binding| binding.entity == vertex),
        )
        .ok()??
        .carrier;
        Some(
            sole(
                topology
                    .point_positions
                    .iter()
                    .filter(|row| row.point == point),
            )
            .ok()??
            .position,
        )
    };
    let mut loops = Vec::new();
    let mut edges_seen = 0usize;
    for loop_ in sole_relation_members(&topology.face_loops, face)? {
        let coedges = sole_relation_members(&topology.loop_coedges, *loop_)?;
        edges_seen = edges_seen.checked_add(coedges.len())?;
        if coedges.is_empty() || edges_seen > CAP_EDGES {
            return None;
        }
        let mut ends = Vec::new();
        for coedge in coedges {
            let edge = sole(
                topology
                    .coedge_topology
                    .iter()
                    .filter(|row| row.coedge == *coedge),
            )
            .ok()??
            .edge;
            ends.push(sole(topology.edge_vertices.iter().filter(|row| row.edge == edge)).ok()??);
        }
        loops.push(oriented_steps(&ends, position)?);
    }
    Some(loops)
}

/// The piece of the cap `face`'s `edge` between its two ends, with the
/// measured points it was read from when no carrier proves it.
///
/// A proven piece is a line when the edge's curve axis runs along its chord
/// through both ends, or a circle where the cap meets a cylinder about an
/// axis parallel to the cap normal. Without either proof, the edge is read
/// from its ends and interior sample: the chord when the sample lies on it,
/// otherwise the arc through the ends and the sample. `None` when the rows
/// contradict the reading, or a closed edge has no cylinder.
#[cfg(test)]
fn edge_piece(
    frame: &PlaneFrame,
    topology: &AsmHistoricalTopology,
    face: i64,
    edge: i64,
    (from, to): (Point3, Point3),
    tolerance: f64,
) -> Option<(Piece, Option<Vec<Point2>>)> {
    let normal = frame.normal;
    let start = frame.project(from);
    let end = frame.project(to);
    let interior = sole(topology.edge_samples.iter().filter(|row| row.edge == edge))
        .ok()?
        .map(|row| frame.project(row.interior));
    let closed = distance(start, end) <= tolerance;
    let curve = sole(
        topology
            .edge_curves
            .iter()
            .filter(|binding| binding.entity == edge),
    )
    .ok()?
    .and_then(|binding| binding.carrier);
    let axis = match curve {
        Some(curve) => sole(topology.curve_axes.iter().filter(|row| row.curve == curve)).ok()?,
        None => None,
    };
    if !closed {
        if let Some(axis) = axis {
            let chord = to.vector_from(from);
            let direction = axis.direction;
            let off_line = |point: Point3| {
                point.vector_from(axis.origin).cross(direction).norm() / direction.norm()
            };
            if direction.cross(chord).norm() <= STRAIGHT_CARRIER * direction.norm() * chord.norm()
                && off_line(from) <= tolerance
                && off_line(to) <= tolerance
            {
                return match interior {
                    Some(point) if point_chord_distance(point, (start, end)) > tolerance => None,
                    _ => Some((Piece::Line(start, end), None)),
                };
            }
        }
    }
    let mut surfaces = Vec::new();
    for row in topology
        .coedge_topology
        .iter()
        .filter(|row| row.edge == edge)
    {
        let owner = sole(
            topology
                .face_loops
                .iter()
                .filter(|relation| relation.member_refs.contains(&row.owner_loop)),
        )
        .ok()??
        .owner_ref;
        if owner == face {
            continue;
        }
        let binding = sole(
            topology
                .face_surfaces
                .iter()
                .filter(|binding| binding.entity == owner),
        )
        .ok()??;
        surfaces.push(binding.carrier);
    }
    let mut cylinders = topology.surface_cylinders.iter().filter(|cylinder| {
        surfaces.contains(&cylinder.surface)
            && (cylinder.axis.dot(normal).abs() / cylinder.axis.norm() - 1.0).abs() <= PARALLEL_CAP
    });
    let Some(cylinder) = cylinders.next() else {
        let piece = sampled_piece(start, end, interior, closed, axis, normal, tolerance)?;
        let points = std::iter::once(start)
            .chain(interior)
            .chain([end])
            .collect();
        return Some((piece, Some(points)));
    };
    let center = frame.project(cylinder.origin);
    let radius = cylinder.radius;
    if cylinders.any(|other| {
        distance(frame.project(other.origin), center) > tolerance
            || (other.radius - radius).abs() > tolerance
    }) {
        return None;
    }
    let on_circle = |point: Point2| (distance(point, center) - radius).abs() <= tolerance;
    if radius <= tolerance || !on_circle(start) || !on_circle(end) {
        return None;
    }
    if closed {
        return Some((full_circle(center, radius, start), None));
    }
    let middle = interior?;
    if !on_circle(middle) {
        return None;
    }
    Some((arc_through(center, radius, start, middle, end), None))
}

/// The best reading of an edge with no proven carrier: the chord when the
/// interior sample lies on it or is missing, otherwise the circular arc
/// through the ends and the sample. `None` for a closed edge, three points
/// on no circle, or a curve axis that contradicts the reading: a line's axis
/// runs along it, and a circular arc's is normal to the cap.
fn sampled_piece(
    start: Point2,
    end: Point2,
    interior: Option<Point2>,
    closed: bool,
    axis: Option<&crate::history_records::AsmHistoricalCurveAxis>,
    normal: cadmpeg_ir::math::Vector3,
    tolerance: f64,
) -> Option<Piece> {
    if closed {
        return None;
    }
    let Some(middle) =
        interior.filter(|point| point_chord_distance(*point, (start, end)) > tolerance)
    else {
        // An axis that ran along the chord would have proven the line.
        return axis.is_none().then_some(Piece::Line(start, end));
    };
    if axis.is_some_and(|axis| {
        (axis.direction.dot(normal).abs() / axis.direction.norm() - 1.0).abs() > PARALLEL_CAP
    }) {
        return None;
    }
    let center = circumcenter(start, middle, end)?;
    let radius = distance(center, start);
    (radius > tolerance).then(|| arc_through(center, radius, start, middle, end))
}

/// The center of the circle through three points; `None` when they are
/// collinear.
fn circumcenter(a: Point2, b: Point2, c: Point2) -> Option<Point2> {
    let (bu, bv, cu, cv) = (b.u - a.u, b.v - a.v, c.u - a.u, c.v - a.v);
    let d = 2.0 * (bu * cv - bv * cu);
    if d.abs() <= f64::EPSILON * (bu.hypot(bv) * cu.hypot(cv)).max(f64::MIN_POSITIVE) {
        return None;
    }
    let (b2, c2) = (bu * bu + bv * bv, cu * cu + cv * cv);
    let center = Point2::new(a.u + (cv * b2 - bv * c2) / d, a.v + (bu * c2 - cu * b2) / d);
    (center.u.is_finite() && center.v.is_finite()).then_some(center)
}

/// The whole circle about `center` from the angle of `start`.
fn full_circle(center: Point2, radius: f64, start: Point2) -> Piece {
    Piece::Arc {
        center,
        radius,
        start: (start.v - center.v).atan2(start.u - center.u),
        sweep: TAU,
    }
}

/// The arc about `center` from `start` to `end` that passes `middle`.
fn arc_through(center: Point2, radius: f64, start: Point2, middle: Point2, end: Point2) -> Piece {
    let angle = |point: Point2| (point.v - center.v).atan2(point.u - center.u);
    let first = angle(start);
    let counterclockwise = (angle(end) - first).rem_euclid(TAU);
    let sweep = if (angle(middle) - first).rem_euclid(TAU) < counterclockwise {
        counterclockwise
    } else {
        counterclockwise - TAU
    };
    Piece::Arc {
        center,
        radius,
        start: first,
        sweep,
    }
}

/// Several rows where at most one may occur.
#[derive(Clone, Copy)]
struct Several;

/// The item of `items` when it holds at most one.
fn sole<T>(mut items: impl Iterator<Item = T>) -> Result<Option<T>, Several> {
    let first = items.next();
    if first.is_some() && items.next().is_some() {
        Err(Several)
    } else {
        Ok(first)
    }
}

fn polygon_area(ring: &[Point2]) -> f64 {
    cadmpeg_ir::math::planar::polygon_area_twice(ring)
        .map_or(f64::NAN, cadmpeg_ir::scalar::FiniteReal::get)
        * 0.5
}

fn clearance(point: Point2, ring: &[Point2]) -> f64 {
    (0..ring.len())
        .map(|i| point_chord_distance(point, (ring[i], ring[(i + 1) % ring.len()])))
        .fold(f64::INFINITY, f64::min)
}

/// Each region with a point well inside it, outside the regions nested in it.
/// `None` when a region has no such point.
fn sample_regions<'a>(
    regions: &'a [AtomicSketchRegion],
    tolerance: f64,
    work: &ProfileGeometryWork,
) -> Option<Vec<Sampled<'a>>> {
    let samples = work.region_samples(regions, tolerance, || sample_points(regions, tolerance))?;
    Some(
        regions
            .iter()
            .zip(samples)
            .map(|(region, (point, nested))| Sampled {
                region,
                point,
                nested,
            })
            .collect(),
    )
}

/// The point of [`sample_regions`] for each region and the outermost regions
/// nested in it.
fn sample_points(
    regions: &[AtomicSketchRegion],
    tolerance: f64,
) -> Option<Vec<(Point2, Vec<usize>)>> {
    struct SegAabb {
        a: Point2,
        b: Point2,
        min_u: f64,
        max_u: f64,
        min_v: f64,
        max_v: f64,
    }
    #[inline]
    fn point_segment_distance_sq_fast(point: Point2, seg: &SegAabb) -> Option<f64> {
        const SAFE_BOUND: f64 = 1.0e100;
        const SAFE_MIN_LEN_SQ: f64 = 1.0e-100;
        let dx = seg.b.u - seg.a.u;
        let dy = seg.b.v - seg.a.v;
        let px = point.u - seg.a.u;
        let py = point.v - seg.a.v;
        if dx.abs() < SAFE_BOUND
            && dy.abs() < SAFE_BOUND
            && px.abs() < SAFE_BOUND
            && py.abs() < SAFE_BOUND
        {
            let len_sq = dx * dx + dy * dy;
            if len_sq > SAFE_MIN_LEN_SQ {
                let t = ((px * dx + py * dy) / len_sq).clamp(0.0, 1.0);
                let rx = px - t * dx;
                let ry = py - t * dy;
                let dist_sq = rx * rx + ry * ry;
                if dist_sq == 0.0 || (dist_sq > SAFE_MIN_LEN_SQ && dist_sq.is_finite()) {
                    return Some(dist_sq);
                }
            }
        }
        None
    }
    let areas: Vec<f64> = regions
        .iter()
        .map(|region| polygon_area(&region.polyline).abs())
        .collect();
    let boxes: Vec<Aabb2> = regions
        .iter()
        .map(|region| ring_bounds(&region.polyline).unwrap_or(Aabb2::EMPTY))
        .collect();
    let build_segs = |ring: &[Point2]| -> Vec<SegAabb> {
        let len = ring.len();
        (0..len)
            .map(|segment| {
                let a = ring[segment];
                let b = ring[(segment + 1) % len];
                SegAabb {
                    a,
                    b,
                    min_u: a.u.min(b.u),
                    max_u: a.u.max(b.u),
                    min_v: a.v.min(b.v),
                    max_v: a.v.max(b.v),
                }
            })
            .collect()
    };
    let clearance_le = |point: Point2, segs: &[SegAabb]| {
        if !tolerance.is_finite() || tolerance < 0.0 {
            return clearance(point, &segs.iter().map(|seg| seg.a).collect::<Vec<_>>())
                <= tolerance;
        }
        let tol_sq = tolerance * tolerance;
        let tol_sq_ok = tol_sq.is_finite();
        let slack = DIST_SQ_BOUNDARY_SLACK_FACTOR * (1.0 + tol_sq);
        let aabb_margin = tolerance * (1.0 + 8.0 * f64::EPSILON) + AABB_MARGIN_FLOOR;
        for seg in segs {
            if point.u + aabb_margin < seg.min_u
                || point.u - aabb_margin > seg.max_u
                || point.v + aabb_margin < seg.min_v
                || point.v - aabb_margin > seg.max_v
            {
                continue;
            }
            if tol_sq_ok {
                if let Some(dist_sq) = point_segment_distance_sq_fast(point, seg) {
                    if dist_sq > tol_sq + slack {
                        continue;
                    }
                    if dist_sq < tol_sq - slack {
                        return true;
                    }
                }
            }
            if point_chord_distance(point, (seg.a, seg.b)) <= tolerance {
                return true;
            }
        }
        false
    };
    let clearance_gt = |point: Point2, segs: &[SegAabb]| {
        if !tolerance.is_finite() || tolerance < 0.0 {
            return clearance(point, &segs.iter().map(|seg| seg.a).collect::<Vec<_>>()) > tolerance;
        }
        let tol_sq = tolerance * tolerance;
        let tol_sq_ok = tol_sq.is_finite();
        let slack = DIST_SQ_BOUNDARY_SLACK_FACTOR * (1.0 + tol_sq);
        let aabb_margin = tolerance * (1.0 + 8.0 * f64::EPSILON) + AABB_MARGIN_FLOOR;
        let mut saw_finite = false;
        for seg in segs {
            if point.u + aabb_margin < seg.min_u
                || point.u - aabb_margin > seg.max_u
                || point.v + aabb_margin < seg.min_v
                || point.v - aabb_margin > seg.max_v
            {
                saw_finite = true;
                continue;
            }
            if tol_sq_ok {
                if let Some(dist_sq) = point_segment_distance_sq_fast(point, seg) {
                    if dist_sq > tol_sq + slack {
                        saw_finite = true;
                        continue;
                    }
                    if dist_sq < tol_sq - slack {
                        return false;
                    }
                }
            }
            let d = point_chord_distance(point, (seg.a, seg.b));
            if d <= tolerance {
                return false;
            }
            if !d.is_nan() {
                saw_finite = true;
            }
        }
        saw_finite
    };
    let inside = |inner: &[Point2], outer: &ScanRing<'_>, outer_segs: &[SegAabb]| {
        let mut strictly_inside = false;
        for &p in inner {
            if outer.contains(p) {
                if !strictly_inside && clearance_gt(p, outer_segs) {
                    strictly_inside = true;
                }
            } else if !clearance_le(p, outer_segs) {
                return false;
            }
        }
        strictly_inside
    };
    let mut contained: Vec<Vec<usize>> = vec![Vec::new(); regions.len()];
    for (outer, region) in regions.iter().enumerate() {
        let outer_expanded = boxes[outer].expanded(tolerance);
        let mut ring = None;
        let mut outer_segs = None;
        for (inner, other) in regions.iter().enumerate() {
            if inner != outer
                && areas[inner] < areas[outer]
                && outer_expanded.contains_box(boxes[inner])
            {
                let outer_ring = ring.get_or_insert_with(|| ScanRing::new(&region.polyline));
                let segs = outer_segs.get_or_insert_with(|| build_segs(&region.polyline));
                if inside(&other.polyline, outer_ring, segs) {
                    contained[outer].push(inner);
                }
            }
        }
    }
    let mut out = Vec::new();
    for (index, region) in regions.iter().enumerate() {
        // Only the outermost nested regions take area away from this one.
        let nested: Vec<usize> = contained[index]
            .iter()
            .copied()
            .filter(|inner| {
                !contained[index]
                    .iter()
                    .any(|middle| middle != inner && contained[*middle].contains(inner))
            })
            .collect();
        let area = areas[index] - nested.iter().map(|inner| areas[*inner]).sum::<f64>();
        let outer_box = boxes[index];
        let low = Point2::new(outer_box.min_u, outer_box.min_v);
        let high = Point2::new(outer_box.max_u, outer_box.max_v);
        let rings: Vec<&[Point2]> = std::iter::once(region.polyline.as_slice())
            .chain(
                nested
                    .iter()
                    .map(|inner| regions[*inner].polyline.as_slice()),
            )
            .collect();
        let ring_boxes: Vec<Aabb2> = std::iter::once(outer_box)
            .chain(nested.iter().map(|inner| boxes[*inner]))
            .collect();
        let ring_segs: Vec<Vec<SegAabb>> = rings
            .iter()
            .map(|ring| {
                let len = ring.len();
                (0..len)
                    .map(|segment| {
                        let a = ring[segment];
                        let b = ring[(segment + 1) % len];
                        SegAabb {
                            a,
                            b,
                            min_u: a.u.min(b.u),
                            max_u: a.u.max(b.u),
                            min_v: a.v.min(b.v),
                            max_v: a.v.max(b.v),
                        }
                    })
                    .collect()
            })
            .collect();
        let mut best: Option<(Point2, f64)> = None;
        let mut nearest = 0;
        let consider_interior =
            |best: &mut Option<(Point2, f64)>, nearest: &mut usize, point: Point2| {
                let floor = best.map(|(_, most)| most);
                let mut room = f64::INFINITY;
                let mut room_sq = f64::INFINITY;
                for (order, (segs, ring_box)) in ring_segs.iter().zip(&ring_boxes).enumerate() {
                    if order > 0 && ring_box.distance_to_point(point) >= room {
                        continue;
                    }
                    let start = if order == 0 { *nearest } else { 0 };
                    let ring_len = segs.len();
                    for step in 0..ring_len {
                        let segment = (start + step) % ring_len;
                        let seg = &segs[segment];
                        if point.u + room <= seg.min_u
                            || point.u - room >= seg.max_u
                            || point.v + room <= seg.min_v
                            || point.v - room >= seg.max_v
                        {
                            continue;
                        }
                        if room_sq.is_finite() {
                            if let Some(dist_sq) = point_segment_distance_sq_fast(point, seg) {
                                if dist_sq > room_sq * (1.0 + 8.0 * f64::EPSILON) {
                                    continue;
                                }
                            }
                        }
                        let dist = point_chord_distance(point, (seg.a, seg.b));
                        if dist < room {
                            room = dist;
                            room_sq = dist * dist;
                        }
                        if floor.is_some_and(|most| room <= most) {
                            if order == 0 {
                                *nearest = segment;
                            }
                            return;
                        }
                    }
                }
                *best = Some((point, room));
            };
        let mut row_crossings = Vec::new();
        for j in 1..SAMPLE_GRID {
            let row_v = low.v + (high.v - low.v) * f64::from(j) / f64::from(SAMPLE_GRID);
            row_crossings.clear();
            let outer = rings[0];
            if let Some(&last) = outer.last() {
                let mut prev = last;
                for &curr in outer {
                    if (prev.v > row_v) != (curr.v > row_v) {
                        row_crossings.push(
                            prev.u + (row_v - prev.v) * (curr.u - prev.u) / (curr.v - prev.v),
                        );
                    }
                    prev = curr;
                }
            }
            if row_crossings.is_empty() {
                continue;
            }
            row_crossings.sort_by(f64::total_cmp);
            for i in 1..SAMPLE_GRID {
                let col_u = low.u + (high.u - low.u) * f64::from(i) / f64::from(SAMPLE_GRID);
                let greater = row_crossings.len() - row_crossings.partition_point(|&u| u <= col_u);
                if greater % 2 != 1 {
                    continue;
                }
                let point = Point2::new(col_u, row_v);
                if rings[1..]
                    .iter()
                    .zip(&ring_boxes[1..])
                    .any(|(ring, hole_box)| {
                        hole_box.contains(point) && point_in_polygon(point, ring)
                    })
                {
                    continue;
                }
                consider_interior(&mut best, &mut nearest, point);
            }
        }
        if best.is_none_or(|(_, room)| room <= SAMPLE_SEARCH_CLEARANCE_FACTOR * tolerance) {
            for point in scanline_midpoints(&rings) {
                if !outer_box.contains(point)
                    || !point_in_polygon(point, rings[0])
                    || rings[1..]
                        .iter()
                        .zip(&ring_boxes[1..])
                        .any(|(ring, hole_box)| {
                            hole_box.contains(point) && point_in_polygon(point, ring)
                        })
                {
                    continue;
                }
                consider_interior(&mut best, &mut nearest, point);
            }
        }
        let (point, room) = best?;
        if room <= tolerance || area <= tolerance * tolerance {
            return None;
        }
        out.push((point, nested));
    }
    Some(out)
}

/// The most rows a region scan reads.
// resource-cap: MAX_SCANLINES = 4
const MAX_SCANLINES: usize = 512;

/// The midpoints of the intervals that horizontal rows cut from `rings`. A row
/// runs halfway between each two adjacent vertex heights, so it crosses every
/// band of the region that the grid misses.
fn scanline_midpoints(rings: &[&[Point2]]) -> Vec<Point2> {
    let mut heights: Vec<f64> = rings
        .iter()
        .flat_map(|ring| ring.iter().map(|point| point.v))
        .collect();
    heights.sort_by(f64::total_cmp);
    heights.dedup();
    let rows: Vec<f64> = heights
        .windows(2)
        .map(|pair| 0.5 * (pair[0] + pair[1]))
        .collect();
    let step = rows.len().div_ceil(MAX_SCANLINES).max(1);
    let mut out = Vec::new();
    for row in rows.into_iter().step_by(step) {
        let mut crossings: Vec<f64> = rings
            .iter()
            .flat_map(|ring| {
                (0..ring.len()).filter_map(move |index| {
                    let start = ring[index];
                    let end = ring[(index + 1) % ring.len()];
                    ((start.v - row) * (end.v - row) < 0.0)
                        .then(|| start.u + (end.u - start.u) * (row - start.v) / (end.v - start.v))
                })
            })
            .collect();
        crossings.sort_by(f64::total_cmp);
        out.extend(
            crossings
                .windows(2)
                .map(|pair| Point2::new(0.5 * (pair[0] + pair[1]), row)),
        );
    }
    out
}

/// The indices of the regions whose points `current` covers, in order;
/// `None` when that cannot be decided.
fn covered_regions(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    current: &ResolvedProfileSelection,
    points: &[Point2],
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<usize>>, CodecError> {
    let contains = |index: u32| -> Result<Option<Vec<bool>>, CodecError> {
        let Some(profile) = usize::try_from(index)
            .ok()
            .and_then(|index| sketch.profiles.get(index))
        else {
            return Ok(None);
        };
        profile_loop_contains_points(profile, entities, points, tolerance, work, ctx)
    };
    let mut inside = vec![false; points.len()];
    match current {
        ResolvedProfileSelection::Loops(loops) => {
            for index in loops {
                let Some(hits) = contains(*index)? else {
                    return Ok(None);
                };
                for (slot, hit) in inside.iter_mut().zip(hits) {
                    *slot ^= hit;
                }
            }
        }
        ResolvedProfileSelection::Regions(regions) => {
            for region in regions {
                let crate::design::profiles::SketchProfileRegion::Loops { loops } = region else {
                    return Ok(None);
                };
                let Some(outer) = contains(loops.outer())? else {
                    return Ok(None);
                };
                let mut hits = outer;
                for hole in loops.holes() {
                    let Some(hole) = contains(*hole)? else {
                        return Ok(None);
                    };
                    for (slot, hit) in hits.iter_mut().zip(hole) {
                        *slot &= !hit;
                    }
                }
                for (slot, hit) in inside.iter_mut().zip(hits) {
                    *slot |= hit;
                }
            }
        }
    }
    Ok(Some(
        inside
            .iter()
            .enumerate()
            .filter(|(_, hit)| **hit)
            .map(|(index, _)| index)
            .collect(),
    ))
}

#[cfg(test)]
mod tests;
