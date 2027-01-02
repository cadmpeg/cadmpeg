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
//! It also reports `feature.profile-cut-face-unread` when a changed face on
//! another plane is not read.
//!
//! Each cap edge is drawn from a proven carrier where one exists: a straight
//! edge whose curve axis runs along its chord, or a circle where the cap meets
//! a cylinder whose axis is parallel to the cap normal. Any other edge is read
//! from its ends and interior sample, and the selection reports
//! `feature.profile-cap-carrier-assumed`. A sketch curve that is not a line or
//! circular arc is compared with the cap at sample points, and the selection
//! reports `feature.profile-cap-outline-assumed`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

pub(super) mod compact;
pub(crate) mod end_face;
pub(super) mod joined;
pub(super) mod material;
pub(super) mod new_body;
pub(crate) mod outline;
pub(super) mod overlap;
pub(super) mod placed;
pub(super) mod section_face;
pub(super) mod spatial;
pub(super) mod turned;
mod unread_cut;

use crate::design::geometry::profile_notes::ProfileNotes;
use cadmpeg_ir::design::regions::TrimmedBoundaryUse;
use cadmpeg_ir::math::portable::Portable;
use std::collections::{BTreeSet, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use std::f64::consts::TAU;

use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::numeric::planar::circle;
use cadmpeg_ir::numeric::planar::segment::{on_circle, point_chord_distance, PlanarSegment};
use cadmpeg_ir::numeric::planar::{
    encloses, joined_bounds, points_bounds, ray_crosses, same_circle,
};
use cadmpeg_ir::scalar::PositiveLength;

use super::region_outline::without_shared;
use super::{linked_transition_state, ResolvedProfileSelection};
use crate::design::geometry::elliptical_arcs::EllipticalArcs;
use crate::design::geometry::{
    atomic_regions_with, atomic_sketch_regions, boundary_use_carrier, boundary_use_samples,
    profile_loop_contains_points, signed_polygon_area, AtomicSketchRegion, ProfileGeometryWork,
    RegionSample,
};
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_f3d_native::history_records::keyed_rows::{sole_owners, KeyedRows, Several};
use cadmpeg_f3d_native::history_records::states::unique_history_state;
use cadmpeg_f3d_native::history_records::{
    AsmDeltaState, AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalCone,
    AsmHistoricalCurveAxis, AsmHistoricalCylinder, AsmHistoricalEdge, AsmHistoricalEdgeSample,
    AsmHistoricalOptionalCarrierBinding, AsmHistoricalPlane, AsmHistoricalTopology,
    AsmHistoricalTransition, AsmHistory,
};
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;

const ARC_SEGMENTS: u32 = 64;
const SAMPLE_GRID: u32 = 24;
const SAMPLE_SEARCH_CLEARANCE_FACTOR: f64 = 10.0;
const DIST_SQ_BOUNDARY_SLACK_FACTOR: f64 = 1.0e-11;
const AABB_MARGIN_FLOOR: f64 = 1.0e-15;
pub(super) const AREA_AGREEMENT: f64 = 1e-3;
pub(super) const PARALLEL_CAP: f64 = 1e-9;
/// Sine bound matching cosine tolerance `PARALLEL_CAP`: `sqrt(eps * (2 - eps))`.
pub(super) const PARALLEL_CAP_SINE: f64 = 4.472_135_953_881_545_5e-5;

pub(super) fn parallel_sense(left: Vector3, right: Vector3) -> Option<cadmpeg_ir::topology::Sense> {
    let (left, right) = (
        cadmpeg_ir::scalar::UnitVector3::normalized(left)?,
        cadmpeg_ir::scalar::UnitVector3::normalized(right)?,
    );
    cadmpeg_ir::topology::parallel::directions(left, right, PARALLEL_CAP_SINE)
}

pub(super) fn parallel_vectors(left: Vector3, right: Vector3) -> bool {
    parallel_sense(left, right).is_some()
}
pub(super) const SIDE_OFFSET: f64 = 4.0;

const CURVE_SAMPLES: u32 = 64;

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
        Self::of_frame(sketch.frame)
    }

    fn of_frame(frame: crate::design::sketches::SketchFrame) -> Self {
        let crate::design::sketches::SketchFrame {
            origin,
            normal,
            u_axis: u,
        } = frame;
        let (normal, u) = (normal.get(), u.get());
        Self {
            origin: origin.get(),
            u,
            v: normal.cross(u),
            normal,
        }
    }

    pub(super) fn of_plane(origin: Point3, normal: Vector3) -> Option<Self> {
        let normal = cadmpeg_ir::scalar::UnitVector3::normalized(normal)?;
        let [u, v] = normal.derived_basis().map(Vector3::from);
        Some(Self {
            origin,
            u,
            v,
            normal: Vector3::from(normal),
        })
    }

    /// The frame on the parallel plane at `height`.
    fn lifted(self, height: f64) -> Self {
        Self {
            origin: self.origin.translated(self.normal, height),
            ..self
        }
    }

    pub(super) fn normal(&self) -> Vector3 {
        self.normal
    }

    pub(super) fn project(&self, point: Point3) -> Point2 {
        let offset = point.vector_from(self.origin);
        Point2::new(offset.dot(self.u), offset.dot(self.v))
    }

    pub(super) fn height(&self, point: Point3) -> f64 {
        cadmpeg_ir::design::sketch_measure::Straight::new(
            Vector3::new(self.origin.x, self.origin.y, self.origin.z),
            self.normal,
        )
        .along(Vector3::new(point.x, point.y, point.z))
    }
}

/// The points `offset` either side of the middle of `piece`.
fn sides_of_middle(piece: &PlanarSegment, offset: f64) -> Option<(Point2, Point2)> {
    let middle = piece.middle();
    let (du, dv) = match *piece {
        PlanarSegment::Line { start, end } => {
            let length = distance(start, end);
            (length > 0.0).then_some(())?;
            (-(end.v - start.v) / length, (end.u - start.u) / length)
        }
        PlanarSegment::Arc { center, radius, .. } => (
            (middle.u - center.u) / radius.get(),
            (middle.v - center.v) / radius.get(),
        ),
    };
    Some((
        Point2::new(middle.u + du * offset, middle.v + dv * offset),
        Point2::new(middle.u - du * offset, middle.v - dv * offset),
    ))
}

/// Appends the polyline of `piece`, without its end, to `ring`.
fn push_polyline(piece: &PlanarSegment, ring: &mut Vec<Point2>) {
    match *piece {
        PlanarSegment::Line { start, .. } => ring.push(start),
        PlanarSegment::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } => {
            for k in 0..ARC_SEGMENTS {
                let angle = start_angle
                    + (end_angle - start_angle) * f64::from(k) / f64::from(ARC_SEGMENTS);
                ring.push(on_circle(center, radius.get(), angle));
            }
        }
    }
}

pub(super) fn distance(a: Point2, b: Point2) -> f64 {
    (a.u - b.u).hypot(a.v - b.v)
}

#[derive(Clone, Copy)]
pub(super) struct Aabb2 {
    pub(super) min_u: f64,
    pub(super) min_v: f64,
    pub(super) max_u: f64,
    pub(super) max_v: f64,
}

impl From<[Point2; 2]> for Aabb2 {
    #[inline]
    fn from([low, high]: [Point2; 2]) -> Self {
        Self {
            min_u: low.u,
            min_v: low.v,
            max_u: high.u,
            max_v: high.v,
        }
    }
}

impl Aabb2 {
    #[inline]
    fn corners(self) -> [Point2; 2] {
        [
            Point2::new(self.min_u, self.min_v),
            Point2::new(self.max_u, self.max_v),
        ]
    }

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
        joined_bounds(self.corners(), other.corners()).into()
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
    points_bounds(ring.iter().copied()).map(Aabb2::from)
}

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
                if let Some(&chunk_last) = chunk.last() {
                    start = chunk_last;
                }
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
            inside ^= ray_crosses(point, start, end);
        });
        inside
    }
}

pub(super) struct Cap {
    pub(super) loops: Vec<Vec<Point2>>,
    loop_bounds: Vec<Aabb2>,
    bounds: Aabb2,
    pieces: Vec<PlanarSegment>,
    pub(super) corners: Vec<Point2>,
    pub(super) area: f64,
    pub(super) measured: Vec<Option<Vec<Point2>>>,
}

impl Cap {
    fn new(
        loops: Vec<Vec<Point2>>,
        pieces: Vec<PlanarSegment>,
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
            .filter(|(ring, ring_box)| {
                ring_box.contains(point) && encloses(ring.iter().copied(), point)
            })
            .fold(false, |inside, _| !inside)
    }

    pub(super) fn perimeter(&self) -> f64 {
        self.pieces.iter().map(PlanarSegment::length).sum()
    }

    fn contains_carriers(&self, point: Point2, tolerance: f64) -> bool {
        if !self.bounds.expanded(tolerance).contains(point) {
            return false;
        }
        carrier_pieces_contain(&self.pieces, point, tolerance)
    }

    /// The point inside the cap that is farthest from its boundary, with that
    /// distance.
    pub(super) fn deepest_point(&self, tolerance: f64) -> Option<(Point2, f64)> {
        let rings = self.loops.iter().map(Vec::as_slice);
        deepest_point(rings.zip(self.loop_bounds.iter().copied()), tolerance)
    }

    pub(super) fn boundary_distance(&self, point: Point2) -> f64 {
        self.pieces
            .iter()
            .map(|piece| piece.distance(point))
            .fold(f64::INFINITY, f64::min)
    }
}

pub(super) fn carrier_pieces_contain(
    pieces: &[PlanarSegment],
    point: Point2,
    tolerance: f64,
) -> bool {
    let ray = point.v + tolerance;
    let above = |y: f64| y > ray;
    let mut inside = false;
    for piece in pieces {
        match *piece {
            PlanarSegment::Line { start: a, end: b } => {
                if above(a.v) != above(b.v) {
                    let parameter = (ray - a.v) / (b.v - a.v);
                    if a.u + parameter * (b.u - a.u) > point.u {
                        inside = !inside;
                    }
                }
            }
            PlanarSegment::Arc {
                center,
                radius,
                start_angle,
                end_angle,
            } => {
                let radius = radius.get();
                let sweep = end_angle - start_angle;
                let start = f64::rem_euclid(start_angle, TAU);
                let low = start.min(start + sweep);
                let high = start.max(start + sweep);
                let mut cuts = [0.0_f64; 9];
                cuts[0] = low;
                cuts[1] = high;
                let mut len = 2_usize;
                for index in -2_i32..=4_i32 {
                    let angle = (f64::from(index) + 0.5) * std::f64::consts::PI;
                    if angle > low && angle < high {
                        let Some(slot) = cuts.get_mut(len) else {
                            break;
                        };
                        *slot = angle;
                        let Some(next_len) = len.checked_add(1_usize) else {
                            break;
                        };
                        len = next_len;
                    }
                }
                if let Some(slice) = cuts.get_mut(..len) {
                    slice.sort_by(f64::total_cmp);
                }
                for interval in cuts[..len].windows(2) {
                    let a = center.v + radius * interval[0].portable_sin();
                    let b = center.v + radius * interval[1].portable_sin();
                    if above(a) != above(b) {
                        let y = (ray - center.v) / radius;
                        let x = radius * (1.0 - y * y).max(0.0).sqrt();
                        let sign = f64::midpoint(interval[0], interval[1])
                            .portable_cos()
                            .signum();
                        if center.u + sign * x > point.u {
                            inside = !inside;
                        }
                    }
                }
            }
        }
    }
    inside
}

/// Moves each inner point that is not clear of the carriers of its region.
fn refine_carrier_samples(
    sampled: &mut [Sampled<'_>],
    entities: &[crate::design::sketches::SketchEntity],
    work: &ProfileGeometryWork,
    tolerance: f64,
) {
    for index in 0..sampled.len() {
        let Some(point) = sampled[index].point else {
            continue;
        };
        let pieces: Option<Vec<_>> = ring_uses(sampled, index)
            .map(|(usage, _)| boundary_use_carrier(usage, entities, Some(work)))
            .collect();
        sampled[index].point =
            pieces.and_then(|pieces| carrier_interior_point(&pieces, point, tolerance));
    }
}

/// `point` where it is clear of `pieces` and inside them, or a point beside
/// the middle of a piece that is.
fn carrier_interior_point(
    pieces: &[PlanarSegment],
    point: Point2,
    tolerance: f64,
) -> Option<Point2> {
    let interior = |point: &Point2| {
        carrier_pieces_contain(pieces, *point, tolerance)
            && pieces
                .iter()
                .all(|piece| piece.distance(*point) > tolerance)
    };
    let beside = pieces.iter().flat_map(|piece| {
        [SIDE_OFFSET, 2.0 * SIDE_OFFSET, 10.0 * SIDE_OFFSET]
            .into_iter()
            .filter_map(|factor| sides_of_middle(piece, factor * tolerance))
            .flat_map(|(left, right)| [right, left])
    });
    std::iter::once(point).chain(beside).find(interior)
}

/// The uses that bound region `index`, with whether each one bounds a hole.
fn ring_uses<'s>(
    sampled: &'s [Sampled<'_>],
    index: usize,
) -> impl Iterator<Item = (&'s TrimmedBoundaryUse, bool)> {
    let of = |ring: usize| sampled[ring].region.boundary.iter();
    let holes = sampled[index].nested.iter().flat_map(move |ring| of(*ring));
    of(index)
        .map(|usage| (usage, false))
        .chain(holes.map(|usage| (usage, true)))
}

struct Sampled<'a> {
    region: &'a AtomicSketchRegion,
    /// `None` for a region with no point clear of its boundary.
    point: Option<Point2>,
    nested: Vec<usize>,
}

impl Sampled<'_> {
    fn lies_where(&self, holds: impl Fn(Point2) -> bool) -> bool {
        self.point.is_some_and(holds)
    }
}

fn regions_where(sampled: &[Sampled<'_>], holds: impl Fn(Point2) -> bool) -> Vec<usize> {
    (0..sampled.len())
        .filter(|index| sampled[*index].lies_where(&holds))
        .collect()
}

#[derive(Clone, Copy)]
pub(super) enum CapPlane {
    At(f64),
    Farthest { reach: Option<f64> },
}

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
    let sampled = sample_regions(&regions, tolerance, work);
    let mut selected = Vec::new();
    let mut outline_assumed = false;
    for cap in &caps {
        let inside = regions_where(&sampled, |point| cap.contains(point));
        let net = NetOutline::of(&sampled, &inside, entities, work, tolerance);
        match outlines_agree(cap, &net, entities, work, tolerance, ctx)? {
            Agreement::Exact => {}
            Agreement::Sampled => outline_assumed = true,
            Agreement::No => return Ok(None),
        }
        for index in inside {
            if !selected.contains(&index) {
                selected.push(index);
            }
        }
    }
    if selected.is_empty() {
        return Ok(None);
    }
    selected.sort_unstable();
    let Some(before) = step.before() else {
        return Ok(None);
    };
    let Some((planes, gaps)) = step.changed_planes_with_gaps(&before, sketch, tolerance) else {
        return Ok(None);
    };
    if gaps
        .iter()
        .any(|&(offset, is_before)| is_before && (offset - far).abs() <= tolerance)
    {
        return Ok(None);
    }
    if planes
        .iter()
        .filter(|plane| (plane.offset - far).abs() <= tolerance)
        .flat_map(|plane| &plane.before)
        .any(|cap| {
            selected
                .iter()
                .any(|index| sampled[*index].lies_where(|point| cap.contains(point)))
        })
    {
        return Ok(None);
    }
    if let Some(current) = current {
        if let Some(covered) = covered_regions(sketch, entities, current, &sampled, tolerance, work)
        {
            if covered == selected {
                return Ok(None);
            }
        }
    }
    let selection = trimmed_selection(&sampled, &selected, tolerance);
    if selection.is_some() {
        if outline_assumed {
            work.note(ProfileNotes::CAP_OUTLINE);
        }
        if caps.iter().any(Cap::assumed) {
            work.note(ProfileNotes::CAP_CARRIER);
        }
    }
    Ok(selection)
}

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

/// Whether `face` lies on an end plane of the travel and looks to the side
/// that no cap of `operation` looks to. A Cut leaves caps that look into the
/// swept volume. Every other operation leaves caps that look out of it.
/// `false` when the travel does not have two end planes, or when the state
/// does not store the outward normal of the face.
fn bounds_other_material(
    frame: &PlaneFrame,
    (topology, index): (&AsmHistoricalTopology, &HistoricalTopologyIndex<'_>),
    face: i64,
    offsets: &[f64],
    operation: DesignExtrudeOperation,
    tolerance: f64,
) -> bool {
    let &[first, second] = offsets else {
        return false;
    };
    let (low, high) = (first.min(second), first.max(second));
    if high - low <= tolerance {
        return false;
    }
    let ParallelPlane::At(origin) = parallel_plane(index, face, frame.normal) else {
        return false;
    };
    let height = frame.height(origin);
    let out_of_volume = if (height - low).abs() <= tolerance {
        -1.0
    } else if (height - high).abs() <= tolerance {
        1.0
    } else {
        return false;
    };
    let cap_side = if operation == DesignExtrudeOperation::Cut {
        -out_of_volume
    } else {
        out_of_volume
    };
    topology
        .outward_normal(face)
        .is_some_and(|outward| outward.dot(frame.normal) * cap_side < 0.0)
}

/// The boundary that the union of some regions leaves.
struct NetOutline<'a> {
    uses: Vec<&'a TrimmedBoundaryUse>,
    /// The line or arc of each use, where it has one.
    carriers: Vec<Option<PlanarSegment>>,
}

impl<'a> NetOutline<'a> {
    fn of(
        sampled: &'a [Sampled<'_>],
        chosen: &[usize],
        entities: &[crate::design::sketches::SketchEntity],
        work: &ProfileGeometryWork,
        tolerance: f64,
    ) -> Self {
        let mut places: FastMap<&SketchEntityId, Vec<(usize, PlanarSegment)>> = FastMap::default();
        let uses = chosen
            .iter()
            .flat_map(|index| ring_uses(sampled, *index))
            .map(|(usage, hole)| {
                let carrier = boundary_use_carrier(usage, entities, Some(work));
                let place = carrier.map(|carrier| {
                    let places = places.entry(&usage.entity).or_default();
                    let same = |(_, other): &&(usize, PlanarSegment)| {
                        carrier.same_points(other, |a, b| distance(a, b) <= tolerance)
                    };
                    if let Some((place, _)) = places.iter().find(same) {
                        return *place;
                    }
                    let place = places.len();
                    places.push((place, carrier));
                    place
                });
                // The interval tells pieces apart only where no carrier does.
                let interval = place.is_none().then(|| usage.sorted_interval_key());
                (
                    (&usage.entity, place, interval),
                    usage.runs_backward() != hole,
                    (usage, carrier),
                )
            });
        let (uses, carriers) = without_shared(uses).unzip();
        Self { uses, carriers }
    }

    fn names(&self, required: &HashSet<SketchEntityId>) -> bool {
        required
            .iter()
            .all(|entity| self.uses.iter().any(|usage| usage.entity == *entity))
    }
}

/// Whether sample points of the outline lie on a cap whose edges are assumed,
/// and the edges of the cap on the outline.
fn sampled_cap_outline_agrees(
    cap: &Cap,
    net: &NetOutline<'_>,
    entities: &[crate::design::sketches::SketchEntity],
    work: &ProfileGeometryWork,
    tolerance: f64,
    ctx: &DecodeContext<'_>,
) -> Result<bool, CodecError> {
    let Some(outline) = net.carriers.iter().copied().collect::<Option<Vec<_>>>() else {
        return Ok(false);
    };
    if !cap.assumed() || outline.is_empty() {
        return Ok(false);
    }
    let near = |pieces: &[PlanarSegment], point: &Point2| {
        pieces
            .iter()
            .any(|piece| piece.distance(*point) <= tolerance)
    };
    for usage in &net.uses {
        let Some(points) = boundary_use_samples(usage, entities, Some(work), CURVE_SAMPLES, ctx)?
        else {
            return Ok(false);
        };
        if !points.iter().all(|point| near(&cap.pieces, point)) {
            return Ok(false);
        }
    }
    Ok(cap
        .pieces
        .iter()
        .zip(&cap.measured)
        .all(|(piece, measured)| match measured {
            Some(points) => points.iter().all(|point| near(&outline, point)),
            None => piece.covered_by(&outline, tolerance),
        }))
}

#[cfg(test)]
pub(super) fn after_state_selection(
    sketch: &crate::design::sketches::Sketch,
    resolution: super::ScopedExtrudeProfileResolution<'_>,
    state_id: i64,
    offsets: &[f64],
    required: &HashSet<SketchEntityId>,
) -> Result<Option<ResolvedProfileSelection>, CodecError> {
    after_state_selection_with_fallback(
        sketch, resolution, state_id, offsets, None, required, false,
    )
}

fn refined_samples<'a>(
    sketch: &crate::design::sketches::Sketch,
    resolution: super::ScopedExtrudeProfileResolution<'_>,
    (regions, arcs): (&'a [AtomicSketchRegion], EllipticalArcs),
) -> Vec<Sampled<'a>> {
    let tolerance = resolution.linear_tolerance;
    let refined = resolution.profile_work.refined_region_samples(
        sketch,
        resolution.entities,
        arcs,
        tolerance,
        || {
            let mut sampled = sample_regions(regions, tolerance, resolution.profile_work);
            refine_carrier_samples(
                &mut sampled,
                resolution.entities,
                resolution.profile_work,
                tolerance,
            );
            sampled
                .into_iter()
                .map(|entry| (entry.point, entry.nested))
                .collect()
        },
    );
    with_samples(regions, &refined)
}

fn with_samples<'a>(
    regions: &'a [AtomicSketchRegion],
    samples: &[RegionSample],
) -> Vec<Sampled<'a>> {
    regions
        .iter()
        .zip(samples)
        .map(|(region, (point, nested))| Sampled {
            region,
            point: *point,
            nested: nested.clone(),
        })
        .collect()
}

struct CapEval {
    chosen: Option<Vec<usize>>,
    carrier_assumed: bool,
    outline_assumed: bool,
    ambiguous: bool,
}

/// What the caps of a state show in one arrangement of a Sketch.
enum CapSelection {
    Shown(ResolvedProfileSelection),
    Nothing,
    /// Two caps show different regions.
    Ambiguous,
}

/// The regions whose outline the planar faces at `offsets` repeat, or else the
/// other faces parallel to the Sketch when `fallback_other_parallel` is set.
/// With an `operation`, a face that [`bounds_other_material`] is no cap.
///
/// A region beside an elliptical arc has no line or circle carrier for each
/// edge, so no cap selects it. When no cap shows a region with the arcs as
/// edges, the arrangement without them is read.
pub(super) fn after_state_selection_with_fallback(
    sketch: &crate::design::sketches::Sketch,
    resolution: super::ScopedExtrudeProfileResolution<'_>,
    state_id: i64,
    offsets: &[f64],
    operation: Option<DesignExtrudeOperation>,
    required: &HashSet<SketchEntityId>,
    fallback_other_parallel: bool,
) -> Result<Option<ResolvedProfileSelection>, CodecError> {
    let select = |arcs| {
        after_state_caps(
            sketch,
            resolution,
            arcs,
            (state_id, offsets),
            operation,
            required,
            fallback_other_parallel,
        )
    };
    let outside =
        EllipticalArcs::Outside.within(sketch, resolution.entities, resolution.profile_work);
    let selection = match select(EllipticalArcs::Edges)? {
        CapSelection::Nothing if outside == EllipticalArcs::Outside => select(outside)?,
        selection => selection,
    };
    Ok(match selection {
        CapSelection::Shown(selection) => Some(selection),
        CapSelection::Nothing | CapSelection::Ambiguous => None,
    })
}

/// As [`after_state_selection_with_fallback`], in the arrangement that `arcs`
/// states.
fn after_state_caps(
    sketch: &crate::design::sketches::Sketch,
    resolution: super::ScopedExtrudeProfileResolution<'_>,
    arcs: EllipticalArcs,
    (state_id, offsets): (i64, &[f64]),
    operation: Option<DesignExtrudeOperation>,
    required: &HashSet<SketchEntityId>,
    fallback_other_parallel: bool,
) -> Result<CapSelection, CodecError> {
    let Some(topology) = unique_history_state(resolution.histories, state_id)
        .and_then(|(history, state)| history.topology(state))
    else {
        return Ok(CapSelection::Nothing);
    };
    let frame = PlaneFrame::of_sketch(sketch);
    let tolerance = resolution.linear_tolerance;
    let index = HistoricalTopologyIndex::new(&topology);
    let mut at_offsets = Vec::new();
    let mut other_parallel = Vec::new();
    for face in &topology.face_surfaces {
        let ParallelPlane::At(origin) = parallel_plane(&index, face.entity, frame.normal) else {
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
        return Ok(CapSelection::Nothing);
    }
    let Some(regions) = atomic_regions_with(
        sketch,
        resolution.entities,
        arcs,
        tolerance,
        resolution.profile_work,
        resolution.ctx,
    )?
    else {
        return Ok(CapSelection::Nothing);
    };
    let sampled = refined_samples(sketch, resolution, (&regions[..], arcs));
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
        if let Some(point) = entry.point {
            if point.u.is_finite() && point.v.is_finite() {
                sketch_bounds = sketch_bounds.union([point; 2].into());
            } else {
                bounds_valid = false;
            }
        }
    }
    let sketch_bounds =
        (bounds_valid && sketch_bounds.is_finite()).then(|| sketch_bounds.expanded(tolerance));

    let evaluate_faces = |faces: &[i64]| -> Result<CapEval, CodecError> {
        let mut chosen = None;
        let mut carrier_assumed = false;
        let mut outline_assumed = false;
        for &face_entity in faces {
            let Some(cap) = face_cap_reading(&frame, &index, face_entity, tolerance) else {
                continue;
            };
            if let Some(bounds) = sketch_bounds {
                if !cap.bounds.expanded(tolerance).overlaps(bounds) {
                    continue;
                }
            }
            let selected = regions_where(&sampled, |point| cap.contains_carriers(point, tolerance));
            if selected.is_empty()
                || selected
                    .iter()
                    .any(|index| sampled[*index].region.encloses_island())
            {
                continue;
            }
            let entities = resolution.entities;
            let work = resolution.profile_work;
            let ctx = resolution.ctx;
            let net = NetOutline::of(&sampled, &selected, entities, work, tolerance);
            if !net.names(required) {
                continue;
            }
            let exact =
                outlines_agree(&cap, &net, entities, work, tolerance, ctx)? == Agreement::Exact;
            if !exact && !sampled_cap_outline_agrees(&cap, &net, entities, work, tolerance, ctx)? {
                continue;
            }
            let state = (&*topology, &index);
            if operation.is_some_and(|operation| {
                bounds_other_material(&frame, state, face_entity, offsets, operation, tolerance)
            }) {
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
            outline_assumed |= !exact;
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
    if eval.ambiguous {
        return Ok(CapSelection::Ambiguous);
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
        resolution.profile_work.note(ProfileNotes::CAP_CARRIER);
    }
    if result.is_some() && outline_assumed {
        resolution.profile_work.note(ProfileNotes::CAP_OUTLINE);
    }
    Ok(result.map_or(CapSelection::Nothing, CapSelection::Shown))
}

/// The curves that the stored boundary loops of a region selection name.
pub(super) struct StoredLoops {
    /// The curves of each loop that the Sketch still holds.
    pub(super) named: Vec<HashSet<SketchEntityId>>,
    /// The curves that the Sketch gained after the selection was stored.
    pub(super) later: HashSet<SketchEntityId>,
}

impl StoredLoops {
    fn names(&self, entity: &SketchEntityId) -> bool {
        self.named.iter().any(|ring| ring.contains(entity))
    }
}

/// The regions that the caps on one travel plane together cover, when the
/// loops of `stored` no longer bound a region of the Sketch.
///
/// A cap counts when its carriers are proven, the outline of the regions
/// inside it equals its boundary, and that outline holds only named and later
/// curves. The caps of one plane show the selection when every named curve is
/// on their outlines: a named curve that the Sketch still holds and no cap
/// shows tells that the caps are not the picked area. Planes that show
/// different selections, or no plane that shows every named curve, give `None`. A Join or a Cut also leaves the
/// face beside the picked area, which the curves of the profile bound too. For
/// these, each cap needs a stored outward normal and the travel needs two end
/// planes, since [`bounds_other_material`] tells the two apart only then.
pub(super) fn stored_loop_selection(
    sketch: &crate::design::sketches::Sketch,
    resolution: super::ScopedExtrudeProfileResolution<'_>,
    state_id: i64,
    (offsets, operation): (&[f64], DesignExtrudeOperation),
    stored: &StoredLoops,
) -> Result<Option<ResolvedProfileSelection>, CodecError> {
    let leaves_face_beside = matches!(
        operation,
        DesignExtrudeOperation::Join | DesignExtrudeOperation::Cut
    );
    if stored.named.is_empty()
        || stored.named.iter().any(HashSet::is_empty)
        || (leaves_face_beside && offsets.len() < 2)
    {
        return Ok(None);
    }
    let Some(topology) = unique_history_state(resolution.histories, state_id)
        .and_then(|(history, state)| history.topology(state))
    else {
        return Ok(None);
    };
    let entities = resolution.entities;
    let tolerance = resolution.linear_tolerance;
    let work = resolution.profile_work;
    let ctx = resolution.ctx;
    let Some(regions) = atomic_sketch_regions(sketch, entities, tolerance, work, ctx)? else {
        return Ok(None);
    };
    let sampled = refined_samples(sketch, resolution, (&regions[..], EllipticalArcs::Edges));
    let frame = PlaneFrame::of_sketch(sketch);
    let index = HistoricalTopologyIndex::new(&topology);
    let mut chosen: Option<Vec<usize>> = None;
    for offset in offsets {
        let mut plane = BTreeSet::new();
        let mut on_outline = HashSet::new();
        for face in &topology.face_surfaces {
            let face = face.entity;
            let ParallelPlane::At(origin) = parallel_plane(&index, face, frame.normal) else {
                continue;
            };
            let state = (&*topology, &index);
            if (frame.height(origin) - offset).abs() > tolerance
                || bounds_other_material(&frame, state, face, offsets, operation, tolerance)
                || (leaves_face_beside && topology.outward_normal(face).is_none())
            {
                continue;
            }
            let Some(cap) =
                face_cap_reading(&frame, &index, face, tolerance).filter(|cap| !cap.assumed())
            else {
                continue;
            };
            if let Some((inside, outline)) = stored_loop_cap(&cap, &sampled, stored, resolution)? {
                plane.extend(inside);
                on_outline.extend(outline);
            }
        }
        let shows_every_curve = stored
            .named
            .iter()
            .flatten()
            .all(|entity| on_outline.contains(entity));
        if !shows_every_curve {
            continue;
        }
        let plane = plane.into_iter().collect::<Vec<_>>();
        if chosen.as_ref().is_some_and(|previous| *previous != plane) {
            return Ok(None);
        }
        chosen = Some(plane);
    }
    Ok(chosen.and_then(|selected| chosen_regions(&sampled, &selected, tolerance, work)))
}

/// The indices of regions and the curves on their common outline.
type OutlinedRegions<'a> = (Vec<usize>, Vec<&'a SketchEntityId>);

/// The regions inside `cap` and the curves on their outline, when this outline
/// equals the boundary of the cap and holds only curves of `stored`.
fn stored_loop_cap<'a>(
    cap: &Cap,
    sampled: &'a [Sampled<'_>],
    stored: &StoredLoops,
    resolution: super::ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<OutlinedRegions<'a>>, CodecError> {
    let tolerance = resolution.linear_tolerance;
    let work = resolution.profile_work;
    let entities = resolution.entities;
    let ctx = resolution.ctx;
    let selected = regions_where(sampled, |point| cap.contains_carriers(point, tolerance));
    if selected
        .iter()
        .any(|index| nested_regions_share_an_edge(sampled, *index))
    {
        return Ok(None);
    }
    let net = NetOutline::of(sampled, &selected, entities, work, tolerance);
    let outline = net
        .uses
        .iter()
        .map(|usage| &usage.entity)
        .collect::<Vec<_>>();
    let is_stored = outline.iter().any(|entity| stored.names(entity))
        && outline
            .iter()
            .all(|entity| stored.names(entity) || stored.later.contains(*entity));
    if !is_stored || outlines_agree(cap, &net, entities, work, tolerance, ctx)? != Agreement::Exact
    {
        return Ok(None);
    }
    Ok(Some((selected, outline)))
}

/// Whether two regions nested in `outer` have a common edge, so that their
/// boundaries are not the holes of `outer`.
fn nested_regions_share_an_edge(sampled: &[Sampled<'_>], outer: usize) -> bool {
    let mut edges = HashSet::new();
    sampled[outer]
        .nested
        .iter()
        .flat_map(|nested| &sampled[*nested].region.boundary)
        .any(|usage| !edges.insert(usage.sorted_interval_key()))
}

struct PlaneSides {
    offset: f64,
    before: Vec<Cap>,
    after: Vec<Cap>,
}

impl PlaneSides {
    fn held(&self, point: Point2) -> bool {
        self.before.iter().any(|cap| cap.contains(point))
    }

    fn holds(&self, point: Point2) -> bool {
        self.after.iter().any(|cap| cap.contains(point))
    }

    fn changed(&self, point: Point2) -> bool {
        self.held(point) != self.holds(point)
    }

    fn changed_regions(&self, sampled: &[Sampled<'_>]) -> Vec<usize> {
        regions_where(sampled, |point| self.changed(point))
    }
}

/// What a step does to the material over one point, on any of its planes.
#[derive(Default)]
struct MaterialChange {
    lost: bool,
    kept: bool,
    gained: bool,
}

impl MaterialChange {
    fn over(planes: &[PlaneSides], point: Point2) -> Self {
        let mut change = Self::default();
        for plane in planes {
            match (plane.held(point), plane.holds(point)) {
                (true, false) => change.lost = true,
                (true, true) => change.kept = true,
                (false, true) => change.gained = true,
                (false, false) => {}
            }
        }
        change
    }
}

#[cfg(test)]
fn changed_planes(
    sketch: &crate::design::sketches::Sketch,
    topologies: (&AsmHistoricalTopology, &AsmHistoricalTopology),
    faces: &cadmpeg_f3d_native::history_records::AsmHistoricalEntityDelta,
    tolerance: f64,
) -> Option<Vec<PlaneSides>> {
    changed_planes_with_gaps(sketch, topologies, faces, tolerance)
        .map(|(planes, gaps)| complete_planes(planes, &gaps, tolerance))
}

/// The planes on which every changed face has a proven cap. A plane with a gap
/// does not show what a transition made of a point on it.
fn complete_planes(
    mut planes: Vec<PlaneSides>,
    gaps: &[(f64, bool)],
    tolerance: f64,
) -> Vec<PlaneSides> {
    planes.retain(|plane| {
        !gaps
            .iter()
            .any(|&(offset, _)| (plane.offset - offset).abs() <= tolerance)
    });
    planes
}

type ChangedPlanes = (Vec<PlaneSides>, Vec<(f64, bool)>);

fn changed_planes_with_gaps(
    sketch: &crate::design::sketches::Sketch,
    (before, after): (&AsmHistoricalTopology, &AsmHistoricalTopology),
    faces: &cadmpeg_f3d_native::history_records::AsmHistoricalEntityDelta,
    tolerance: f64,
) -> Option<ChangedPlanes> {
    let frame = PlaneFrame::of_sketch(sketch);
    let mut planes: Vec<PlaneSides> = Vec::new();
    let mut incomplete: Vec<(f64, bool)> = Vec::new();
    let sides = [
        (before, faces.deleted.iter().chain(&faces.updated), true),
        (after, faces.inserted.iter().chain(&faces.updated), false),
    ];
    for (topology, changed, is_before) in sides {
        let index = HistoricalTopologyIndex::new(topology);
        for face in changed {
            let point = match parallel_plane(&index, *face, frame.normal) {
                ParallelPlane::At(point) => point,
                ParallelPlane::Elsewhere => continue,
                ParallelPlane::Unreadable => return None,
            };
            let offset = frame.height(point);
            let Some(cap) = face_cap(&frame, &index, *face, tolerance) else {
                incomplete.push((offset, is_before));
                continue;
            };
            let index = match planes
                .iter()
                .position(|plane| (plane.offset - offset).abs() <= tolerance)
            {
                Some(index) => index,
                None => {
                    let index = planes.len();
                    planes.push(PlaneSides {
                        offset,
                        before: Vec::new(),
                        after: Vec::new(),
                    });
                    index
                }
            };
            if is_before {
                planes[index].before.push(cap);
            } else {
                planes[index].after.push(cap);
            }
        }
    }
    Some((planes, incomplete))
}

/// Which regions a cut may add to the stored profile.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RemovedScope {
    /// The regions that only the curves of the profile bound.
    StoredProfile,
    /// Also regions that other curves bound.
    BeyondProfile,
}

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

pub(super) fn removed_regions(
    sketch: &crate::design::sketches::Sketch,
    resolution: super::ScopedExtrudeProfileResolution<'_>,
    state_ids: (i64, i64),
    current: Option<&ResolvedProfileSelection>,
    scope: RemovedScope,
) -> Result<Option<ResolvedProfileSelection>, CodecError> {
    let beyond_profile = scope == RemovedScope::BeyondProfile;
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
    let Some((planes, gaps)) = step.changed_planes_with_gaps(&before, sketch, tolerance) else {
        return Ok(None);
    };
    let planes = complete_planes(planes, &gaps, tolerance);
    if planes.is_empty() {
        return Ok(None);
    }
    let Some(regions) = atomic_sketch_regions(sketch, entities, tolerance, work, ctx)? else {
        return Ok(None);
    };
    let sampled = sample_regions(&regions, tolerance, work);
    let mut selected = Vec::new();
    let mut unread = Vec::new();
    let mut undecided = Vec::new();
    let mut used = HashSet::new();
    for (index, region) in sampled.iter().enumerate() {
        if !beyond_profile
            && !region
                .region
                .boundary
                .iter()
                .all(|use_| curves.contains(&use_.entity))
        {
            let change = region
                .point
                .map(|point| MaterialChange::over(&planes, point))
                .unwrap_or_default();
            if change.lost && !gaps.is_empty() {
                return Ok(None);
            }
            if !change.kept {
                undecided.push(index);
            }
            continue;
        }
        let Some(point) = region.point else {
            unread.push(index);
            undecided.push(index);
            continue;
        };
        let MaterialChange { lost, kept, gained } = MaterialChange::over(&planes, point);
        if gained || (lost == kept && (lost || !beyond_profile)) {
            return Ok(None);
        }
        if lost {
            selected.push(index);
            used.extend(region.region.boundary.iter().map(|use_| &use_.entity));
        } else if !kept {
            undecided.push(index);
        }
    }
    if selected.is_empty()
        || share_a_piece(&sampled, &selected, &unread, entities, work, tolerance)
        || if beyond_profile {
            used.iter().all(|entity| curves.contains(entity))
        } else {
            used != curves
        }
    {
        return Ok(None);
    }
    if covered_regions(sketch, entities, current, &sampled, tolerance, work)
        .is_some_and(|covered| covered == selected)
    {
        return Ok(None);
    }
    if !gaps.is_empty()
        && !unread_cut::confirms(
            (&step, &before),
            (&planes, &gaps),
            sketch,
            entities,
            (&sampled, &selected, &undecided),
            tolerance,
            work,
        )
    {
        return Ok(None);
    }
    let selection = chosen_regions(&sampled, &selected, tolerance, work);
    if selection.is_some() {
        if !gaps.is_empty() {
            work.note(ProfileNotes::CUT_FACE_UNREAD);
        }
        if beyond_profile {
            work.note(ProfileNotes::CUT_REGIONS_BEYOND_PROFILE);
        } else {
            work.note(ProfileNotes::CUT_REGIONS);
        }
    }
    Ok(selection)
}

/// Whether a piece of a curve bounds a region of `some` and one of `others`.
fn share_a_piece(
    sampled: &[Sampled<'_>],
    some: &[usize],
    others: &[usize],
    entities: &[crate::design::sketches::SketchEntity],
    work: &ProfileGeometryWork,
    tolerance: f64,
) -> bool {
    let mut by_entity: FastMap<_, Vec<(&TrimmedBoundaryUse, Option<PlanarSegment>)>> =
        FastMap::default();
    for &index in some {
        for (usage, _) in ring_uses(sampled, index) {
            by_entity
                .entry(&usage.entity)
                .or_default()
                .push((usage, boundary_use_carrier(usage, entities, Some(work))));
        }
    }
    others
        .iter()
        .flat_map(|&index| ring_uses(sampled, index))
        .any(|(right, _)| {
            let Some(candidates) = by_entity.get(&right.entity) else {
                return false;
            };
            let right_carrier = boundary_use_carrier(right, entities, Some(work));
            candidates.iter().any(
                |(left, left_carrier)| match (left_carrier, &right_carrier) {
                    (Some(a), Some(b)) => a.same_points(b, |p, q| distance(p, q) <= tolerance),
                    _ => left.sorted_interval_key() == right.sorted_interval_key(),
                },
            )
        })
}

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
        work.note(ProfileNotes::ISLAND_ABSENCE);
    }
    Some(regions)
}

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
    let points: Vec<_> = selected
        .iter()
        .filter_map(|index| sampled[*index].point)
        .collect();
    if !overlap::interiors_are_disjoint(&rings, &points, tolerance) {
        return None;
    }
    let mut out = Vec::new();
    for &index in selected {
        let region = &sampled[index];
        let divided = region
            .region
            .holes
            .as_ref()
            .filter(|holes| !holes.is_empty() && holes.len() < region.nested.len());
        let holes = divided.cloned().unwrap_or_else(|| {
            region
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
                .collect()
        });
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

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Agreement {
    Exact,
    Sampled,
    No,
}

fn outlines_agree(
    cap: &Cap,
    net: &NetOutline<'_>,
    entities: &[crate::design::sketches::SketchEntity],
    work: &ProfileGeometryWork,
    tolerance: f64,
    ctx: &DecodeContext<'_>,
) -> Result<Agreement, CodecError> {
    let outline: Vec<PlanarSegment> = net.carriers.iter().flatten().copied().collect();
    if net.uses.is_empty()
        || !outline
            .iter()
            .all(|piece| piece.covered_by(&cap.pieces, tolerance))
    {
        return Ok(Agreement::No);
    }
    let mut curves = Vec::new();
    for (usage, carrier) in net.uses.iter().zip(&net.carriers) {
        if carrier.is_none() {
            let Some(points) =
                boundary_use_samples(usage, entities, Some(work), CURVE_SAMPLES, ctx)?
            else {
                return Ok(Agreement::No);
            };
            curves.push(points);
        }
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
            None => {
                let (start, end) = piece.ends();
                [start, piece.middle(), end].iter().all(along_curve)
            }
        };
        if !along {
            return Ok(Agreement::No);
        }
    }
    Ok(Agreement::Sampled)
}

fn polyline_distance(point: Point2, points: &[Point2]) -> f64 {
    points
        .windows(2)
        .map(|pair| point_chord_distance(point, (pair[0], pair[1])))
        .fold(f64::INFINITY, f64::min)
}

fn polyline_slack(points: &[Point2]) -> f64 {
    points
        .windows(2)
        .map(|pair| distance(pair[0], pair[1]))
        .fold(0.0, f64::max)
        / 8.0
}

struct Step<'a> {
    histories: &'a [AsmHistory],
    history: &'a AsmHistory,
    state: &'a AsmDeltaState,
    after: std::sync::Arc<AsmHistoricalTopology>,
    transition: &'a AsmHistoricalTransition,
}

impl<'a> Step<'a> {
    /// The transition into the state `state_id`, which starts at the state
    /// `previous` or after states that change nothing since.
    fn of(histories: &'a [AsmHistory], (state_id, previous): (i64, i64)) -> Option<Self> {
        let (history, state) = linked_transition_state(histories, state_id, previous)?;
        let after = history.topology(state)?;
        let transition = state.transition.as_ref()?;
        Some(Self {
            histories,
            history,
            state,
            after,
            transition,
        })
    }

    fn before(&self) -> Option<std::sync::Arc<AsmHistoricalTopology>> {
        let (history, state) =
            unique_history_state(self.histories, self.transition.previous_state_id?)?;
        history.topology(state)
    }

    /// The topologies before and after the transition, with the boxes of their
    /// faces and edges.
    fn pair_with_envelopes(
        &self,
    ) -> Option<(
        std::sync::Arc<AsmHistoricalTopology>,
        std::sync::Arc<AsmHistoricalTopology>,
    )> {
        let previous = self.transition.previous_state_id?;
        let (history, before) = unique_history_state(self.histories, previous)?;
        if !std::ptr::eq(history, self.history) {
            return None;
        }
        history.topology_pair_with_envelopes(before, self.state)
    }

    fn changed_planes_with_gaps(
        &self,
        before: &AsmHistoricalTopology,
        sketch: &crate::design::sketches::Sketch,
        tolerance: f64,
    ) -> Option<ChangedPlanes> {
        let faces = &self.transition.topology.faces;
        changed_planes_with_gaps(sketch, (before, &self.after), faces, tolerance)
    }
}

struct CoedgesByEdge<'a> {
    by_edge: FastMap<i64, crate::small_list::SmallList<&'a AsmHistoricalCoedge>>,
}

impl<'a> CoedgesByEdge<'a> {
    fn get(&self, edge: i64) -> Option<&[&'a AsmHistoricalCoedge]> {
        self.by_edge
            .get(&edge)
            .map(crate::small_list::SmallList::as_slice)
    }
}

pub(crate) struct HistoricalTopologyIndex<'a> {
    surface_planes: KeyedRows<'a, AsmHistoricalPlane>,
    face_surfaces: KeyedRows<'a, AsmHistoricalCarrierBinding>,
    surface_cylinders: KeyedRows<'a, AsmHistoricalCylinder>,
    surface_cones: KeyedRows<'a, AsmHistoricalCone>,
    points: cadmpeg_f3d_native::history_records::face_points::FacePoints<'a>,
    edge_curves: KeyedRows<'a, AsmHistoricalOptionalCarrierBinding>,
    edge_samples: KeyedRows<'a, AsmHistoricalEdgeSample>,
    curve_axes: KeyedRows<'a, AsmHistoricalCurveAxis>,
    loop_owner_face: std::cell::OnceCell<FastMap<i64, Option<i64>>>,
    coedges_by_edge: std::cell::OnceCell<CoedgesByEdge<'a>>,
    topology: &'a AsmHistoricalTopology,
}

impl<'a> HistoricalTopologyIndex<'a> {
    pub(crate) fn new(topology: &'a AsmHistoricalTopology) -> Self {
        Self {
            topology,
            face_surfaces: KeyedRows::new(&topology.face_surfaces),
            surface_planes: KeyedRows::new(&topology.surface_planes),
            surface_cylinders: KeyedRows::new(&topology.surface_cylinders),
            surface_cones: KeyedRows::new(&topology.surface_cones),
            points: cadmpeg_f3d_native::history_records::face_points::FacePoints::new(topology),
            edge_curves: KeyedRows::new(&topology.edge_curves),
            edge_samples: KeyedRows::new(&topology.edge_samples),
            curve_axes: KeyedRows::new(&topology.curve_axes),
            loop_owner_face: std::cell::OnceCell::new(),
            coedges_by_edge: std::cell::OnceCell::new(),
        }
    }

    pub(super) fn face_surface(&self, face: i64) -> Result<Option<i64>, Several> {
        let binding = self.face_surfaces.at_most_one(face)?;
        Ok(binding.map(|binding| binding.carrier))
    }

    pub(super) fn surface_plane(
        &self,
        surface: i64,
    ) -> Result<Option<&'a AsmHistoricalPlane>, Several> {
        self.surface_planes.at_most_one(surface)
    }

    pub(super) fn face_loops(&self, face: i64) -> Result<Option<&'a [i64]>, Several> {
        self.points.boundaries().face_loops(face)
    }

    pub(super) fn loop_coedges(&self, loop_id: i64) -> Result<Option<&'a [i64]>, Several> {
        self.points.boundaries().loop_coedges(loop_id)
    }

    fn edge_curve(
        &self,
        edge: i64,
    ) -> Result<Option<&'a AsmHistoricalOptionalCarrierBinding>, Several> {
        self.edge_curves.at_most_one(edge)
    }

    fn curve_axis(&self, curve: i64) -> Result<Option<&'a AsmHistoricalCurveAxis>, Several> {
        self.curve_axes.at_most_one(curve)
    }

    fn loop_owner_face(&self) -> &FastMap<i64, Option<i64>> {
        self.loop_owner_face
            .get_or_init(|| sole_owners(&self.topology.face_loops))
    }

    /// The faces that use `edge`, one for each coedge. `None` for a coedge
    /// whose loop has no sole face.
    fn edge_faces(&self, edge: i64) -> impl Iterator<Item = Option<i64>> + '_ {
        let owners = self.loop_owner_face();
        let coedges = self.coedges_by_edge().get(edge).unwrap_or_default();
        coedges
            .iter()
            .map(|row| owners.get(&row.owner_loop).copied().flatten())
    }

    fn coedges_by_edge(&self) -> &CoedgesByEdge<'a> {
        self.coedges_by_edge.get_or_init(|| {
            use std::hash::BuildHasherDefault;
            let mut by_edge: FastMap<i64, crate::small_list::SmallList<&'a AsmHistoricalCoedge>> =
                FastMap::with_capacity_and_hasher(
                    self.topology.edge_vertices.len(),
                    BuildHasherDefault::default(),
                );
            for row in &self.topology.coedge_topology {
                by_edge.entry(row.edge).or_default().push(row);
            }
            CoedgesByEdge { by_edge }
        })
    }
}

/// Whether a face has the same boundary on the same plane or cylinder in both
/// states of a step that changes the records `changed`.
fn face_is_unchanged(
    [left, right]: &[HistoricalTopologyIndex<'_>; 2],
    changed: &FastSet<i64>,
    face: i64,
) -> bool {
    let carrier = |index: &HistoricalTopologyIndex<'_>| {
        let surface = index.face_surface(face).ok()??;
        let plane = index.surface_plane(surface).ok()?.cloned();
        let cylinder = index.surface_cylinders.at_most_one(surface).ok()?.cloned();
        (plane.is_some() != cylinder.is_some()).then_some((surface, plane, cylinder))
    };
    let curves = |index: &HistoricalTopologyIndex<'_>| -> Option<Vec<_>> {
        oriented_loops(index, face)?
            .into_iter()
            .flatten()
            .map(|step| {
                let curve = index.edge_curve(step.0).ok()??.carrier?;
                Some((step, curve, index.curve_axis(curve).ok()?.cloned()))
            })
            .collect()
    };
    let (Some(surface), Some(steps), Ok(Some(loops))) =
        (carrier(left), curves(left), left.face_loops(face))
    else {
        return false;
    };
    let kept = std::iter::once(surface.0)
        .chain(loops.iter().copied())
        .chain(steps.iter().flat_map(|(step, curve, _)| [step.0, *curve]));
    kept.into_iter().all(|record| !changed.contains(&record))
        && right.face_loops(face) == Ok(Some(loops))
        && carrier(right) == Some(surface)
        && curves(right) == Some(steps)
}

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
        let origin = match parallel_plane(&index, *face, frame.normal) {
            ParallelPlane::At(origin) => origin,
            ParallelPlane::Elsewhere => continue,
            ParallelPlane::Unreadable => return None,
        };
        let height = frame.height(origin);
        let cap = face_cap_reading(frame, &index, *face, tolerance)?;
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

enum ParallelPlane {
    At(Point3),
    Elsewhere,
    Unreadable,
}

fn parallel_plane(
    index: &HistoricalTopologyIndex<'_>,
    face: i64,
    normal: cadmpeg_ir::math::Vector3,
) -> ParallelPlane {
    let Ok(Some(surface)) = index.face_surface(face) else {
        return ParallelPlane::Unreadable;
    };
    match index.surface_plane(surface) {
        Err(Several) => ParallelPlane::Unreadable,
        Ok(Some(plane)) if parallel_vectors(plane.normal, normal) => {
            ParallelPlane::At(plane.origin)
        }
        Ok(_) => ParallelPlane::Elsewhere,
    }
}

fn union_outline(caps: &[Cap], tolerance: f64) -> Option<Vec<PlanarSegment>> {
    let in_union = |point: Point2| caps.iter().any(|cap| cap.contains(point));
    let offset = SIDE_OFFSET * tolerance;
    let mut outline = Vec::new();
    for piece in caps.iter().flat_map(|cap| &cap.pieces) {
        let (left, right) = sides_of_middle(piece, offset)?;
        if in_union(left) != in_union(right) {
            outline.push(*piece);
        }
    }
    Some(outline)
}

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

pub(super) fn face_cap(
    frame: &PlaneFrame,
    index: &HistoricalTopologyIndex<'_>,
    face: i64,
    tolerance: f64,
) -> Option<Cap> {
    face_cap_reading(frame, index, face, tolerance).filter(|cap| !cap.assumed())
}

fn face_cap_reading(
    frame: &PlaneFrame,
    index: &HistoricalTopologyIndex<'_>,
    face: i64,
    tolerance: f64,
) -> Option<Cap> {
    let mut loops = Vec::new();
    let mut pieces = Vec::new();
    let mut corners = Vec::new();
    let mut measured = Vec::new();
    for steps in oriented_loops(index, face)? {
        let mut ring: Vec<Point2> = Vec::new();
        for (edge, from, to) in steps {
            let start = frame.project(from);
            let end = frame.project(to);
            let interior = index
                .edge_samples
                .at_most_one(edge)
                .ok()?
                .map(|row| frame.project(row.interior));
            let closed = edge_is_closed(index, edge)?;
            if !closed
                && distance(start, end) <= tolerance
                && interior
                    .is_none_or(|point| point_chord_distance(point, (start, end)) <= tolerance)
            {
                corners.push(start);
                continue;
            }
            let (piece, points) = edge_piece_with_endpoints(
                frame,
                index,
                face,
                edge,
                (from, to),
                (start, end, interior, closed),
                tolerance,
            )?;
            measured.push(points);
            corners.push(start);
            push_polyline(&piece, &mut ring);
            pieces.push(piece);
        }
        if ring.len() < 3 {
            return None;
        }
        loops.push(ring);
    }
    let mut areas: Vec<f64> = loops
        .iter()
        .map(|ring| signed_polygon_area(ring).abs())
        .collect();
    let outer = areas
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .map(|(index, _)| index)?;
    let outer_area = areas.swap_remove(outer);
    loops.swap(0, outer);
    let area = outer_area - areas.iter().sum::<f64>();
    (area > tolerance * tolerance).then(|| Cap::new(loops, pieces, corners, area, measured))
}

pub(super) fn oriented_loops(
    index: &HistoricalTopologyIndex<'_>,
    face: i64,
) -> Option<Vec<Vec<(i64, Point3, Point3)>>> {
    let position = |vertex: i64| -> Option<Point3> { index.points.sole_vertex_position(vertex) };
    let mut loops = Vec::new();
    let mut edges_seen = 0_usize;
    for loop_ in index.face_loops(face).ok()?? {
        let coedges = index.loop_coedges(*loop_).ok()??;
        edges_seen = edges_seen.checked_add(coedges.len())?;
        if coedges.is_empty() || edges_seen > CAP_EDGES {
            return None;
        }
        let mut ends = Vec::with_capacity(coedges.len());
        for coedge in coedges {
            let edge = index.points.boundaries().coedges.sole(*coedge)?.edge;
            ends.push(index.points.edge_vertices(edge).ok()??);
        }
        loops.push(oriented_steps(&ends, position)?);
    }
    Some(loops)
}

fn oriented_steps(
    ends: &[&AsmHistoricalEdge],
    position: impl Fn(i64) -> Option<Point3>,
) -> Option<Vec<(i64, Point3, Point3)>> {
    let mut steps: Vec<(i64, i64, i64)> = Vec::with_capacity(ends.len());
    for (index, edge) in ends.iter().enumerate() {
        let (from, to) = (edge.start_vertex, edge.end_vertex);
        let step = match steps.last() {
            Some(&(_, _, previous)) if previous == from => (from, to),
            Some(&(_, _, previous)) if previous == to => (to, from),
            Some(_) => return None,
            None if ends.len() == 1 => (from, to),
            None => {
                let next = ends.get(index.checked_add(1_usize)?)?;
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

const STRAIGHT_EDGE: f64 = 1.0e-9;

pub(super) fn edge_is_closed(index: &HistoricalTopologyIndex<'_>, edge: i64) -> Option<bool> {
    let row = index.points.edge_vertices(edge).ok()??;
    Some(row.start_vertex == row.end_vertex)
}

fn edge_on_line(axis: &AsmHistoricalCurveAxis, from: Point3, to: Point3, tolerance: f64) -> bool {
    let direction = axis.direction;
    let dir_norm = direction.norm();
    let chord = to.vector_from(from);
    dir_norm > 0.0
        && chord.dot(direction).abs() > tolerance * dir_norm
        && [from, to].into_iter().all(|point| {
            point.vector_from(axis.origin).cross(direction).norm() <= tolerance * dir_norm
        })
}

pub(super) fn edge_is_straight(
    index: &HistoricalTopologyIndex<'_>,
    edge: i64,
    from: Point3,
    to: Point3,
    tolerance: f64,
) -> bool {
    let Ok(axis) = index.edge_curve(edge).and_then(|row| {
        row.and_then(|row| row.carrier)
            .map_or(Ok(None), |curve| index.curve_axis(curve))
    }) else {
        return false;
    };
    let Some(axis) = axis else {
        return false;
    };
    let direction = axis.direction;
    let chord = to.vector_from(from);
    edge_on_line(axis, from, to, tolerance)
        && direction.cross(chord).norm() <= STRAIGHT_EDGE * direction.norm() * chord.norm()
}

fn edge_piece(
    frame: &PlaneFrame,
    index: &HistoricalTopologyIndex<'_>,
    face: i64,
    edge: i64,
    (from, to): (Point3, Point3),
    tolerance: f64,
) -> Option<(PlanarSegment, Option<Vec<Point2>>)> {
    let start = frame.project(from);
    let end = frame.project(to);
    let interior = index
        .edge_samples
        .at_most_one(edge)
        .ok()?
        .map(|row| frame.project(row.interior));
    let closed = edge_is_closed(index, edge)?;
    edge_piece_with_endpoints(
        frame,
        index,
        face,
        edge,
        (from, to),
        (start, end, interior, closed),
        tolerance,
    )
}

fn edge_piece_with_endpoints(
    frame: &PlaneFrame,
    index: &HistoricalTopologyIndex<'_>,
    face: i64,
    edge: i64,
    (from, to): (Point3, Point3),
    (start, end, interior, closed): (Point2, Point2, Option<Point2>, bool),
    tolerance: f64,
) -> Option<(PlanarSegment, Option<Vec<Point2>>)> {
    let normal = frame.normal;
    let curve = index.edge_curve(edge).ok()?.and_then(|row| row.carrier);
    let axis = match curve {
        Some(curve) => index.curve_axis(curve).ok()?,
        None => None,
    };
    if !closed && axis.is_some_and(|axis| edge_on_line(axis, from, to, tolerance)) {
        return match interior {
            Some(point) if point_chord_distance(point, (start, end)) > tolerance => None,
            _ => Some((PlanarSegment::Line { start, end }, None)),
        };
    }
    let mut surfaces = Vec::new();
    for owner in index.edge_faces(edge) {
        let owner = owner?;
        if owner == face {
            continue;
        }
        let surface = index.face_surface(owner).ok()??;
        if !surfaces.contains(&surface) {
            surfaces.push(surface);
        }
    }
    let mut circles = surfaces
        .iter()
        .flat_map(|surface| index.surface_cylinders.each(*surface))
        .filter(|cylinder| parallel_vectors(cylinder.axis, normal))
        .map(|cylinder| (frame.project(cylinder.origin), cylinder.radius))
        .chain(
            surfaces
                .iter()
                .flat_map(|&surface| index.surface_cones.each(surface))
                .filter(|cone| cone.half_angle.is_finite())
                .filter_map(|cone| {
                    let cone_axis = cone.axis.unit()?;
                    if !parallel_vectors(cone_axis, normal) {
                        return None;
                    }
                    let center = frame.project(cone.apex);
                    if let Some(axis) = axis {
                        if !parallel_vectors(axis.direction, normal)
                            || distance(frame.project(axis.origin), center) > tolerance
                        {
                            return None;
                        }
                    }
                    let height = from.vector_from(cone.apex).dot(cone_axis);
                    let radius = (height * cone.half_angle.portable_tan()).abs();
                    Some((center, radius))
                }),
        );
    let Some((center, radius)) = circles.next() else {
        let piece = sampled_piece(start, end, interior, closed, axis, normal, tolerance)?;
        let points = std::iter::once(start)
            .chain(interior)
            .chain([end])
            .collect();
        return Some((piece, Some(points)));
    };
    if circles.any(|other| !same_circle((center, radius), other, tolerance)) {
        return None;
    }
    let on_circle = |point: Point2| (distance(point, center) - radius).abs() <= tolerance;
    if radius <= tolerance || !on_circle(start) || !on_circle(end) {
        return None;
    }
    if closed {
        return full_circle(center, radius, start).map(|piece| (piece, None));
    }
    if distance(start, end) <= tolerance && interior.is_none() {
        return Some((PlanarSegment::Line { start, end }, None));
    }
    let middle = interior?;
    if !on_circle(middle) {
        return None;
    }
    arc_through(center, radius, start, middle, end).map(|piece| (piece, None))
}

fn sampled_piece(
    start: Point2,
    end: Point2,
    interior: Option<Point2>,
    closed: bool,
    axis: Option<&cadmpeg_f3d_native::history_records::AsmHistoricalCurveAxis>,
    normal: cadmpeg_ir::math::Vector3,
    tolerance: f64,
) -> Option<PlanarSegment> {
    if closed {
        return None;
    }
    let Some(middle) =
        interior.filter(|point| point_chord_distance(*point, (start, end)) > tolerance)
    else {
        return axis.is_none().then_some(PlanarSegment::Line { start, end });
    };
    if axis.is_some_and(|axis| !parallel_vectors(axis.direction, normal)) {
        return None;
    }
    let (center, radius) = circle::through(start, middle, end)?;
    if radius <= tolerance {
        return None;
    }
    arc_through(center.get(), radius, start, middle, end)
}

fn full_circle(center: Point2, radius: f64, start: Point2) -> Option<PlanarSegment> {
    let start_angle = (start.v - center.v).atan2(start.u - center.u);
    let turned = start_angle + TAU;
    let end_angle = if turned - start_angle > TAU {
        turned.next_down()
    } else {
        turned
    };
    Some(PlanarSegment::Arc {
        center,
        radius: PositiveLength::try_from(radius).ok()?,
        start_angle,
        end_angle,
    })
}

fn arc_through(
    center: Point2,
    radius: f64,
    start: Point2,
    middle: Point2,
    end: Point2,
) -> Option<PlanarSegment> {
    let angle = |point: Point2| (point.v - center.v).atan2(point.u - center.u);
    let first = angle(start);
    let counterclockwise = f64::rem_euclid(angle(end) - first, TAU);
    let sweep = if f64::rem_euclid(angle(middle) - first, TAU) < counterclockwise {
        counterclockwise
    } else {
        counterclockwise - TAU
    };
    Some(PlanarSegment::Arc {
        center,
        radius: PositiveLength::try_from(radius).ok()?,
        start_angle: first,
        end_angle: first + sweep,
    })
}

fn clearance(point: Point2, ring: &[Point2]) -> f64 {
    ring.iter()
        .zip(ring.iter().skip(1).chain(ring.first()))
        .map(|(&start, &end)| point_chord_distance(point, (start, end)))
        .fold(f64::INFINITY, f64::min)
}

fn sample_regions<'a>(
    regions: &'a [AtomicSketchRegion],
    tolerance: f64,
    work: &ProfileGeometryWork,
) -> Vec<Sampled<'a>> {
    let samples = work.region_samples(regions, tolerance, || sample_points(regions, tolerance));
    with_samples(regions, &samples)
}

const SAFE_BOUND: f64 = 1.0e100;
const SAFE_MIN_LEN_SQ: f64 = 1.0e-100;
const FAST_DIST_SQ_SLACK: f64 = 1.0e-11;

struct SegAabb {
    a: Point2,
    b: Point2,
    dx: f64,
    dy: f64,
    len_sq: f64,
    inv_len_sq: f64,
    min_u: f64,
    max_u: f64,
    min_v: f64,
    max_v: f64,
}

impl SegAabb {
    #[inline]
    fn new(a: Point2, b: Point2) -> Self {
        let dx = b.u - a.u;
        let dy = b.v - a.v;
        let len_sq = dx * dx + dy * dy;
        let inv_len_sq =
            if dx.abs() < SAFE_BOUND && dy.abs() < SAFE_BOUND && len_sq > SAFE_MIN_LEN_SQ {
                1.0 / len_sq
            } else {
                0.0
            };
        Self {
            a,
            b,
            dx,
            dy,
            len_sq,
            inv_len_sq,
            min_u: a.u.min(b.u),
            max_u: a.u.max(b.u),
            min_v: a.v.min(b.v),
            max_v: a.v.max(b.v),
        }
    }
}

#[inline]
fn point_segment_distance_sq_fast(point: Point2, seg: &SegAabb) -> Option<f64> {
    if seg.inv_len_sq == 0.0 {
        return None;
    }
    let px = point.u - seg.a.u;
    let py = point.v - seg.a.v;
    if px.abs() < SAFE_BOUND && py.abs() < SAFE_BOUND {
        let t = ((px * seg.dx + py * seg.dy) * seg.inv_len_sq).clamp(0.0, 1.0);
        let rx = px - t * seg.dx;
        let ry = py - t * seg.dy;
        let dist_sq = rx * rx + ry * ry;
        if dist_sq == 0.0 || (dist_sq > SAFE_MIN_LEN_SQ && dist_sq.is_finite()) {
            return Some(dist_sq);
        }
    }
    None
}

struct IndexedRingSegs {
    /// Hot 32-byte AABBs (`[min_u, max_u, min_v, max_v]`), stored in `min_v`-sorted
    /// order when `prefix_max_v` is non-empty (`len > 32`).
    aabbs: Vec<[f64; 4]>,
    /// Cold segment geometry, permuted identically to `aabbs`.
    geoms: Vec<SegAabb>,
    prefix_max_v: Vec<f64>,
}

fn build_segs(ring: &[Point2]) -> Vec<SegAabb> {
    ring.iter()
        .zip(ring.iter().skip(1).chain(ring.first()))
        .map(|(&start, &end)| SegAabb::new(start, end))
        .collect()
}

fn build_indexed_segs(ring: &[Point2]) -> IndexedRingSegs {
    let mut geoms = build_segs(ring);
    let mut prefix_max_v = Vec::new();
    if geoms.len() > 32 {
        geoms.sort_by(|a, b| a.min_v.total_cmp(&b.min_v));
        prefix_max_v = geoms
            .iter()
            .scan(f64::NEG_INFINITY, |highest, seg| {
                *highest = highest.max(seg.max_v);
                Some(*highest)
            })
            .collect();
    }
    IndexedRingSegs {
        aabbs: geoms
            .iter()
            .map(|seg| [seg.min_u, seg.max_u, seg.min_v, seg.max_v])
            .collect(),
        geoms,
        prefix_max_v,
    }
}

fn sample_points(regions: &[AtomicSketchRegion], tolerance: f64) -> Vec<RegionSample> {
    let areas: Vec<f64> = regions
        .iter()
        .map(|region| signed_polygon_area(&region.polyline).abs())
        .collect();
    let boxes: Vec<Aabb2> = regions
        .iter()
        .map(|region| ring_bounds(&region.polyline).unwrap_or(Aabb2::EMPTY))
        .collect();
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
                    let seg_slack = slack + FAST_DIST_SQ_SLACK * seg.len_sq;
                    if dist_sq > tol_sq + seg_slack {
                        continue;
                    }
                    if dist_sq < tol_sq - seg_slack {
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
                    let seg_slack = slack + FAST_DIST_SQ_SLACK * seg.len_sq;
                    if dist_sq > tol_sq + seg_slack {
                        saw_finite = true;
                        continue;
                    }
                    if dist_sq < tol_sq - seg_slack {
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
    for (index, held) in contained.iter().enumerate() {
        let nested: Vec<usize> = held
            .iter()
            .copied()
            .filter(|inner| {
                !held
                    .iter()
                    .any(|middle| middle != inner && contained[*middle].contains(inner))
            })
            .collect();
        let area = areas[index] - nested.iter().map(|inner| areas[*inner]).sum::<f64>();
        let rings = std::iter::once(index)
            .chain(nested.iter().copied())
            .map(|ring| (regions[ring].polyline.as_slice(), boxes[ring]));
        let point = deepest_point(rings, tolerance)
            .filter(|&(_, room)| room > tolerance && area > tolerance * tolerance)
            .map(|(point, _)| point);
        out.push((point, nested));
    }
    out
}

/// The point of the largest clearance from `rings` among the points of a grid
/// and, where the grid has no clear point, of the scan lines between the
/// corners, with that clearance. The first ring is the outer one, and the
/// others are holes in it.
pub(super) fn deepest_point<'a>(
    rings: impl Iterator<Item = (&'a [Point2], Aabb2)>,
    tolerance: f64,
) -> Option<(Point2, f64)> {
    let (rings, ring_boxes): (Vec<_>, Vec<_>) = rings.unzip();
    let outer_box = *ring_boxes.first()?;
    let low = Point2::new(outer_box.min_u, outer_box.min_v);
    let high = Point2::new(outer_box.max_u, outer_box.max_v);
    let ring_segs: Vec<IndexedRingSegs> =
        rings.iter().map(|ring| build_indexed_segs(ring)).collect();
    let mut best: Option<(Point2, f64)> = None;
    let mut ring_nearest: Vec<usize> = vec![0; ring_segs.len()];
    let consider_interior = |best: &mut Option<(Point2, f64)>,
                             ring_nearest: &mut [usize],
                             point: Point2| {
        let floor = best.map(|(_, most)| most);
        let floor_sq = floor.map(|most| most * most).filter(|sq| sq.is_finite());
        let mut room = f64::INFINITY;
        let mut room_sq = f64::INFINITY;
        // Returns `(rejected_by_floor, tightened_room)`.
        let check_seg =
            |aabb: [f64; 4], geom: &SegAabb, room: &mut f64, room_sq: &mut f64| -> (bool, bool) {
                if point.u + *room <= aabb[0]
                    || point.u - *room >= aabb[1]
                    || point.v + *room <= aabb[2]
                    || point.v - *room >= aabb[3]
                {
                    return (false, false);
                }
                if let Some(dist_sq) = point_segment_distance_sq_fast(point, geom) {
                    if let Some(fsq) = floor_sq {
                        if dist_sq + FAST_DIST_SQ_SLACK * (fsq + geom.len_sq) < fsq {
                            return (true, true);
                        }
                    }
                    if room_sq.is_finite()
                        && dist_sq > *room_sq + FAST_DIST_SQ_SLACK * (*room_sq + geom.len_sq)
                    {
                        return (false, false);
                    }
                }
                let dist = point_chord_distance(point, (geom.a, geom.b));
                let mut improved = false;
                if dist < *room {
                    *room = dist;
                    *room_sq = dist * dist;
                    improved = true;
                }
                (floor.is_some_and(|most| *room <= most), improved)
            };
        for (order, (indexed, ring_box)) in ring_segs.iter().zip(&ring_boxes).enumerate() {
            if order > 0 && ring_box.distance_to_point(point) >= room {
                continue;
            }
            let aabbs = &indexed.aabbs;
            let geoms = &indexed.geoms;
            let ring_len = aabbs.len();
            if ring_len == 0 {
                continue;
            }
            if indexed.prefix_max_v.is_empty() {
                let start = if ring_nearest[order] < ring_len {
                    ring_nearest[order]
                } else {
                    0_usize
                };
                for segment in (start..ring_len).chain(0_usize..start) {
                    let (rejected, improved) =
                        check_seg(aabbs[segment], &geoms[segment], &mut room, &mut room_sq);
                    if improved {
                        ring_nearest[order] = segment;
                    }
                    if rejected {
                        return;
                    }
                }
            } else {
                let Some(hint) = ring_nearest[order].checked_rem(ring_len) else {
                    continue;
                };
                let (rejected, improved) =
                    check_seg(aabbs[hint], &geoms[hint], &mut room, &mut room_sq);
                if improved {
                    ring_nearest[order] = hint;
                }
                if rejected {
                    return;
                }
                let start_idx = if room.is_finite() {
                    let min_needed_max_v = point.v - room;
                    indexed
                        .prefix_max_v
                        .partition_point(|&mv| mv <= min_needed_max_v)
                } else {
                    0
                };
                for seg_idx in start_idx..ring_len {
                    let aabb = aabbs[seg_idx];
                    if room.is_finite() && aabb[2] >= point.v + room {
                        break;
                    }
                    if seg_idx == hint {
                        continue;
                    }
                    let (rejected, improved) =
                        check_seg(aabb, &geoms[seg_idx], &mut room, &mut room_sq);
                    if improved {
                        ring_nearest[order] = seg_idx;
                    }
                    if rejected {
                        return;
                    }
                }
            }
        }
        *best = Some((point, room));
    };
    let mut row_crossings = Vec::new();
    let mut hole_crossings: Vec<Vec<f64>> = rings[1..].iter().map(|_| Vec::new()).collect();
    let mut hole_cursors: Vec<usize> = rings[1..].iter().map(|_| 0).collect();
    let mut hole_nonfinite: Vec<bool> = rings[1..].iter().map(|_| false).collect();
    for j in 1..SAMPLE_GRID {
        let row_v = low.v + (high.v - low.v) * f64::from(j) / f64::from(SAMPLE_GRID);
        row_crossings.clear();
        let outer = rings[0];
        if let Some(&last) = outer.last() {
            let mut prev = last;
            for &curr in outer {
                if (prev.v > row_v) != (curr.v > row_v) {
                    row_crossings
                        .push(prev.u + (row_v - prev.v) * (curr.u - prev.u) / (curr.v - prev.v));
                }
                prev = curr;
            }
        }
        if row_crossings.is_empty() {
            continue;
        }
        row_crossings.sort_by(f64::total_cmp);
        for (h, (hole_ring, hole_box)) in rings[1..].iter().zip(&ring_boxes[1..]).enumerate() {
            let crossings = &mut hole_crossings[h];
            crossings.clear();
            hole_cursors[h] = 0;
            hole_nonfinite[h] = false;
            if row_v < hole_box.min_v || row_v > hole_box.max_v {
                continue;
            }
            if let Some(&last) = hole_ring.last() {
                let mut prev = last;
                for &curr in *hole_ring {
                    if (prev.v > row_v) != (curr.v > row_v) {
                        let crossing =
                            prev.u + (row_v - prev.v) * (curr.u - prev.u) / (curr.v - prev.v);
                        if !crossing.is_finite() {
                            hole_nonfinite[h] = true;
                        }
                        crossings.push(crossing);
                    }
                    prev = curr;
                }
            }
            if crossings.len() > 1 {
                crossings.sort_by(f64::total_cmp);
            }
        }
        let mut outer_cursor = 0_usize;
        for i in 1..SAMPLE_GRID {
            let col_u = low.u + (high.u - low.u) * f64::from(i) / f64::from(SAMPLE_GRID);
            while row_crossings
                .get(outer_cursor)
                .is_some_and(|&crossing| crossing <= col_u)
            {
                let Some(next_cursor) = outer_cursor.checked_add(1_usize) else {
                    break;
                };
                outer_cursor = next_cursor;
            }
            let Some(greater) = row_crossings.len().checked_sub(outer_cursor) else {
                break;
            };
            if greater & 1_usize != 1_usize {
                continue;
            }
            let point = Point2::new(col_u, row_v);
            let mut in_hole = false;
            for (h, (hole_ring, hole_box)) in rings[1..].iter().zip(&ring_boxes[1..]).enumerate() {
                const HOLE_CROSSING_BORDER_EPS: f64 = 1.0e-9;
                if hole_nonfinite[h] {
                    if encloses(hole_ring.iter().copied(), point) {
                        in_hole = true;
                        break;
                    }
                    continue;
                }
                let crossings = &hole_crossings[h];
                if crossings.is_empty() || col_u < hole_box.min_u || col_u > hole_box.max_u {
                    continue;
                }
                let cursor = &mut hole_cursors[h];
                while crossings
                    .get(*cursor)
                    .is_some_and(|&crossing| crossing <= col_u)
                {
                    let Some(next_cursor) = cursor.checked_add(1_usize) else {
                        break;
                    };
                    *cursor = next_cursor;
                }
                let scale = 1.0 + col_u.abs() + (hole_box.max_u - hole_box.min_u).abs();
                let border_eps = HOLE_CROSSING_BORDER_EPS * scale;
                let near_crossing = !border_eps.is_finite()
                    || cursor
                        .checked_sub(1_usize)
                        .and_then(|prev| crossings.get(prev))
                        .is_some_and(|&prev| (col_u - prev).abs() <= border_eps)
                    || crossings
                        .get(*cursor)
                        .is_some_and(|&curr| (curr - col_u).abs() <= border_eps);
                let inside_hole = if near_crossing {
                    encloses(hole_ring.iter().copied(), point)
                } else {
                    crossings
                        .len()
                        .checked_sub(*cursor)
                        .is_some_and(|rest| rest & 1_usize == 1_usize)
                };
                if inside_hole {
                    in_hole = true;
                    break;
                }
            }
            if in_hole {
                continue;
            }
            consider_interior(&mut best, &mut ring_nearest, point);
        }
    }
    if best.is_none_or(|(_, room)| room <= SAMPLE_SEARCH_CLEARANCE_FACTOR * tolerance) {
        let mut heights = Vec::new();
        let mut crossings = Vec::new();
        visit_scanline_midpoints(
            &rings,
            None,
            None,
            Some(MAX_SCANLINES),
            &mut heights,
            &mut crossings,
            |point| {
                if outer_box.contains(point)
                    && encloses(rings[0].iter().copied(), point)
                    && !rings[1..]
                        .iter()
                        .zip(&ring_boxes[1..])
                        .any(|(ring, hole_box)| {
                            hole_box.contains(point) && encloses(ring.iter().copied(), point)
                        })
                {
                    consider_interior(&mut best, &mut ring_nearest, point);
                }
                true
            },
        );
    }
    best
}

// resource-cap: MAX_SCANLINES = 4
const MAX_SCANLINES: usize = 512;

/// Visits the horizontal midpoints between neighbouring crossings on the
/// mid-rows between distinct vertex heights of `rings`. Returns early when
/// `visit` returns `false`.
pub(super) fn visit_scanline_midpoints(
    rings: &[&[Point2]],
    ring_boxes: Option<&[Aabb2]>,
    clip: Option<Aabb2>,
    max_rows: Option<usize>,
    heights: &mut Vec<f64>,
    crossings: &mut Vec<f64>,
    mut visit: impl FnMut(Point2) -> bool,
) {
    heights.clear();
    for ring in rings {
        heights.extend(ring.iter().map(|point| point.v));
    }
    heights.sort_by(f64::total_cmp);
    heights.dedup();
    if heights.len() < 2 {
        return;
    }
    let step = match max_rows {
        None => 1_usize,
        Some(0_usize) => return,
        Some(limit) => {
            let Some(intervals) = heights.len().checked_sub(1_usize) else {
                return;
            };
            match intervals
                .checked_sub(1_usize)
                .and_then(|n| n.checked_div(limit))
                .and_then(|q| q.checked_add(1_usize))
            {
                Some(step) => step,
                None => return,
            }
        }
    };
    for pair in heights.windows(2).step_by(step) {
        let row = 0.5 * (pair[0] + pair[1]);
        if clip.is_some_and(|box_| row < box_.min_v || row > box_.max_v) {
            continue;
        }
        crossings.clear();
        for (index, ring) in rings.iter().enumerate() {
            if ring_boxes.is_some_and(|boxes| row < boxes[index].min_v || row > boxes[index].max_v)
            {
                continue;
            }
            for (&start, &end) in ring.iter().zip(ring.iter().skip(1).chain(ring.first())) {
                if (start.v - row) * (end.v - row) < 0.0 {
                    crossings
                        .push(start.u + (end.u - start.u) * (row - start.v) / (end.v - start.v));
                }
            }
        }
        crossings.sort_by(f64::total_cmp);
        for span in crossings.windows(2) {
            let mid_u = 0.5 * (span[0] + span[1]);
            if clip.is_some_and(|box_| mid_u < box_.min_u || mid_u > box_.max_u) {
                continue;
            }
            if !visit(Point2::new(mid_u, row)) {
                return;
            }
        }
    }
}

fn covered_regions(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    current: &ResolvedProfileSelection,
    sampled: &[Sampled<'_>],
    tolerance: f64,
    work: &ProfileGeometryWork,
) -> Option<Vec<usize>> {
    let (indices, points): (Vec<usize>, Vec<Point2>) = sampled
        .iter()
        .enumerate()
        .filter_map(|(index, region)| Some((index, region.point?)))
        .unzip();
    let contains = |index: u32| {
        let profile = sketch.profiles.get(usize::try_from(index).ok()?)?;
        profile_loop_contains_points(profile, entities, &points, tolerance, work)
    };
    let mut inside = vec![false; points.len()];
    match current {
        ResolvedProfileSelection::Loops(loops) => {
            for index in loops {
                let hits = contains(*index)?;
                for (slot, hit) in inside.iter_mut().zip(hits) {
                    *slot ^= hit;
                }
            }
        }
        ResolvedProfileSelection::Regions(regions) => {
            for region in regions {
                let crate::design::profiles::SketchProfileRegion::Loops { loops } = region else {
                    return None;
                };
                let outer = contains(loops.outer())?;
                let mut hits = outer;
                for hole in loops.holes() {
                    let hole = contains(*hole)?;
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
    Some(
        indices
            .into_iter()
            .zip(inside)
            .filter_map(|(index, hit)| hit.then_some(index))
            .collect(),
    )
}

#[cfg(test)]
mod tests;
