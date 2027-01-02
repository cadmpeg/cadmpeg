// SPDX-License-Identifier: Apache-2.0
//! Read the regions of a profile from the material that the stored step of an
//! Extrude adds or removes.
//!
//! The faces of a body that are not side walls divide the line through a
//! point of the Sketch along its normal into material and air. A Cut removes
//! material over a picked region, and a Join or a new body adds it. Over a
//! region that is not picked, the heights that the step reaches hold material
//! that a Cut leaves, or air that a Join leaves. The reading states regions
//! only when each region of the Sketch shows one of the two, when each corner
//! of a new side wall lies on the outline of the picked regions, and when the
//! changed heights fit between the ends of the Extrude.
//!
//! A face that the step leaves as it was divides each line at the same heights
//! in both states. The heights of the other faces alone then bound the change,
//! also under a face whose heights are not read.
//!
//! A region over which the step has nothing to do is no part of the profile
//! when the stored rings omit a curve that bounds it. Picked, the region would
//! have that curve on its outline, and the rings would name it. When this rule
//! does not decide each such region, the rings pick the ones around which they
//! run.
//!
//! A region over which nothing changes can hold a point where no face shows
//! whether the step had work there. Such a region is open: the rings can rule it
//! out as above, and the reading states no regions when they pick it.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_f3d_native::history_records::{
    AsmHistoricalCone, AsmHistoricalCylinder, AsmHistoricalEdgeSample, AsmHistoricalEnvelope,
    AsmHistoricalOptionalCarrierBinding, AsmHistoricalTopology, AsmHistoricalTopologyDelta,
    HistoricalFaceSurface,
};
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::numeric::planar::same_circle;
use cadmpeg_ir::numeric::planar::segment::PlanarSegment;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::topology::parallel;

use super::{
    boundary_use_carrier, carrier_pieces_contain, chosen_regions, distance, edge_piece,
    full_circle, oriented_loops, parallel_vectors, refined_samples, ring_bounds, sides_of_middle,
    Aabb2, HistoricalTopologyIndex, NetOutline, PlaneFrame, Sampled, Step, SIDE_OFFSET,
};
use crate::design::extrude_travel::{ExtrudeTravel, TravelEnd, TravelSides};
use crate::design::geometry::elliptical_arcs::EllipticalArcs;
use crate::design::geometry::{atomic_regions_with, boundary_use_chords, ProfileGeometryWork};
use crate::design::profile_select::ring_names::{Claim, Named, NamedSides, RingNames};
use crate::design::profile_select::transition_check::OutlineEdits;
use crate::design::profile_select::{ResolvedProfileSelection, ScopedExtrudeProfileResolution};
use crate::design::profiles::{PlanarProfileRef, SketchProfileBoundaryUse};
use crate::design::sketches::{Sketch, SketchEntity};
use cadmpeg_f3d_native::history_records::body_index::CompleteBodyIndex;

mod curved_wall;
pub(in crate::design::profile_select) mod divided;
mod half_cylinder;
pub(in crate::design::profile_select) mod ring_areas;

use curved_wall::{arc_chords, box_corners, surface_hull, Section};
use half_cylinder::{Cylinder, Edge, HalfCylinder};

const PERPENDICULAR_WALL: f64 = 1.0e-9;
// resource-cap: MAX_COLUMN_FACES = 4
const MAX_COLUMN_FACES: usize = 20_000_000;
// resource-cap: MAX_WALL_CHORDS = 4
const MAX_WALL_CHORDS: usize = 400_000;
// resource-cap: MAX_CHORD_TESTS = 4
const MAX_CHORD_TESTS: usize = 200_000_000;
const EVERYWHERE: Aabb2 = Aabb2 {
    min_u: f64::NEG_INFINITY,
    min_v: f64::NEG_INFINITY,
    max_u: f64::INFINITY,
    max_v: f64::INFINITY,
};

/// Heights over the Sketch plane, the lower one first.
type Span = [f64; 2];

const ANY_HEIGHT: Span = [f64::NEG_INFINITY, f64::INFINITY];

#[derive(Clone, Copy)]
enum Height {
    Plane {
        at: Point2,
        height: f64,
        slope: [f64; 2],
    },
    Cone {
        center: Point2,
        apex: f64,
        rise: f64,
    },
}

impl Height {
    fn at(&self, point: Point2) -> f64 {
        match self {
            Self::Plane { at, height, slope } => {
                height + slope[0] * (point.u - at.u) + slope[1] * (point.v - at.v)
            }
            Self::Cone { center, apex, rise } => apex + rise * distance(point, *center),
        }
    }
}

struct Sheet {
    height: Height,
    pieces: Vec<PlanarSegment>,
    /// One piece of each edge: the middle one of the chords along a curved wall.
    middles: Vec<PlanarSegment>,
    bounds: Aabb2,
    /// The boxes of the edges that are read from samples alone.
    sampled: Vec<Aabb2>,
    /// The boxes that hold both these edges and the pieces in their place. An
    /// edge without a stored box can lie anywhere.
    loose: Vec<Aabb2>,
    /// Whether a chord stands for an edge that is known to lie in its box alone.
    has_chords: bool,
}

enum Cover {
    Sheet(Sheet),
    Half(HalfCylinder),
    /// A face that is not known to be over a point of its box.
    Unread {
        bounds: Aabb2,
        heights: Heights,
    },
}

/// The heights at which an unread face can meet the line through a point.
enum Heights {
    /// Its surface has one height over each point.
    Surface(Height),
    Within(Span),
}

impl Heights {
    fn over(&self, point: Point2) -> Span {
        match self {
            Self::Surface(height) => [height.at(point); 2],
            Self::Within(span) => *span,
        }
    }
}

/// What a face does to the line through one point.
enum Meets {
    Beside,
    At(f64),
    /// It can meet the line, at no height outside the span.
    Unread(Span),
}

impl Cover {
    fn meets(&self, point: Point2, tolerance: f64) -> Meets {
        match self {
            Self::Unread { bounds, heights } if bounds.contains(point) => {
                Meets::Unread(heights.over(point))
            }
            Self::Half(half) => half.meets(point, tolerance),
            Self::Sheet(sheet) if sheet.bounds.expanded(tolerance).contains(point) => {
                if sheet.sampled.iter().any(|bounds| bounds.contains(point)) {
                    Meets::Unread([sheet.height.at(point); 2])
                } else if carrier_pieces_contain(&sheet.pieces, point, tolerance) {
                    Meets::At(sheet.height.at(point))
                } else {
                    Meets::Beside
                }
            }
            _ => Meets::Beside,
        }
    }

    /// As [`Self::meets`], where a sheet is read only at a point that no edge
    /// read from samples can reach.
    fn surely_meets(&self, point: Point2, tolerance: f64) -> Meets {
        match self {
            Self::Sheet(sheet) if sheet.loose.iter().any(|bounds| bounds.contains(point)) => {
                Meets::Unread([sheet.height.at(point); 2])
            }
            _ => self.meets(point, tolerance),
        }
    }

    /// Whether the face can be the wall of a step with a draft: a slanted plane
    /// or a cone.
    fn is_slanted(&self) -> bool {
        match self {
            Self::Sheet(Sheet {
                height: Height::Plane { slope, .. },
                ..
            }) => slope.iter().any(|rise| rise.abs() > PERPENDICULAR_WALL),
            Self::Sheet(_) => true,
            Self::Half(_) | Self::Unread { .. } => false,
        }
    }

    fn hides(&self) -> bool {
        match self {
            Self::Unread { .. } | Self::Half(_) => true,
            Self::Sheet(sheet) => !sheet.sampled.is_empty(),
        }
    }
}

struct CoverFace {
    face: i64,
    cover: Cover,
    /// Whether a plane face points along the Sketch normal, out of its body.
    up: Option<bool>,
}

enum Wall {
    Plane {
        at: Point2,
        normal: Vector3,
    },
    Cylinder {
        center: Point2,
        radius: f64,
    },
    /// A spline surface or an elliptical cylinder.
    Curved(Rc<Section>),
}

impl Wall {
    /// Whether this and `new` are curved walls and the section of this one runs
    /// through all `corners` of `new`.
    fn holds_curved(&self, new: &Self, corners: &[Point2], tolerance: f64) -> bool {
        match (self, new) {
            (Self::Curved(section), Self::Curved(_)) => corners
                .iter()
                .all(|corner| section.passes(*corner, tolerance)),
            _ => false,
        }
    }

    fn same_carrier(&self, other: &Self, frame: &PlaneFrame, tolerance: f64) -> bool {
        match (self, other) {
            (
                Self::Plane { at, normal },
                Self::Plane {
                    at: other_at,
                    normal: other_normal,
                },
            ) => {
                let plane = |at: &Point2, normal: Vector3| {
                    let point = Point3::new(0.0, 0.0, 0.0)
                        .translated(frame.u, at.u)
                        .translated(frame.v, at.v);
                    Some((point, UnitVector3::normalized(normal)?))
                };
                plane(at, *normal)
                    .zip(plane(other_at, *other_normal))
                    .and_then(|(plane, other)| parallel::planes(plane, other, PERPENDICULAR_WALL))
                    .is_some_and(|(_, across)| across.abs() <= tolerance)
            }
            (
                Self::Cylinder { center, radius },
                Self::Cylinder {
                    center: other_center,
                    radius: other_radius,
                },
            ) => same_circle(
                (*center, *radius),
                (*other_center, *other_radius),
                tolerance,
            ),
            _ => false,
        }
    }
}

enum Reading {
    Wall(Wall),
    /// One cover, or the two halves of a cylinder.
    Covers(Vec<Cover>),
}

struct State<'a> {
    frame: &'a PlaneFrame,
    topology: &'a AsmHistoricalTopology,
    index: HistoricalTopologyIndex<'a>,
    bodies: CompleteBodyIndex<'a>,
    cones: FastMap<i64, Option<&'a AsmHistoricalCone>>,
    envelopes: FastMap<i64, Option<&'a AsmHistoricalEnvelope>>,
    edge_envelopes: FastMap<i64, Option<&'a AsmHistoricalEnvelope>>,
    senses: FastMap<i64, Option<bool>>,
    surfaces: FastMap<i64, Option<&'a HistoricalFaceSurface>>,
    sections: RefCell<FastMap<i64, Option<Rc<Section>>>>,
    chords_left: Cell<usize>,
    tolerance: f64,
}

impl<'a> State<'a> {
    fn new(frame: &'a PlaneFrame, topology: &'a AsmHistoricalTopology, tolerance: f64) -> Self {
        let mut cones = FastMap::default();
        cadmpeg_core::decode::extend_unique(
            &mut cones,
            topology.surface_cones.iter().map(|row| (row.surface, row)),
        );
        let mut envelopes = FastMap::default();
        cadmpeg_core::decode::extend_unique(
            &mut envelopes,
            topology.face_envelopes.iter().map(|row| (row.entity, row)),
        );
        let mut edge_envelopes = FastMap::default();
        cadmpeg_core::decode::extend_unique(
            &mut edge_envelopes,
            topology.edge_envelopes.iter().map(|row| (row.entity, row)),
        );
        let mut senses = FastMap::default();
        cadmpeg_core::decode::extend_unique(
            &mut senses,
            topology
                .face_senses
                .iter()
                .map(|row| (row.face, row.forward)),
        );
        let mut surfaces = FastMap::default();
        cadmpeg_core::decode::extend_unique(
            &mut surfaces,
            topology
                .face_samples
                .iter()
                .map(|row| (row.face, &row.surface)),
        );
        Self {
            frame,
            topology,
            index: HistoricalTopologyIndex::new(topology),
            bodies: CompleteBodyIndex::new(topology),
            cones,
            envelopes,
            edge_envelopes,
            senses,
            surfaces,
            sections: RefCell::default(),
            chords_left: Cell::new(MAX_WALL_CHORDS),
            tolerance,
        }
    }

    /// The section of a face that is a side wall on a spline surface or on an
    /// elliptical cylinder.
    fn section(&self, face: i64) -> Option<Rc<Section>> {
        if let Some(section) = self.sections.borrow().get(&face) {
            return section.clone();
        }
        let surface = self.surfaces.get(&face).copied().flatten();
        let section = surface
            .and_then(|surface| Section::of(surface, self.frame, self.tolerance))
            .map(Rc::new);
        self.sections.borrow_mut().insert(face, section.clone());
        section
    }

    /// The chords along the projection of an edge of `face` that lies on a
    /// curved side wall beside it.
    fn chords_on_wall(
        &self,
        face: i64,
        edge: i64,
        (from, to): (Point3, Point3),
    ) -> Option<Vec<PlanarSegment>> {
        let ends = [from, to].map(|end| self.frame.project(end));
        let sample = self.index.edge_samples.at_most_one(edge).ok()?;
        let interior = sample.map(|sample| self.frame.project(sample.interior));
        let limit = self.chords_left.get();
        let chords = self
            .index
            .edge_faces(edge)
            .flatten()
            .filter(|owner| *owner != face)
            .filter_map(|owner| self.section(owner))
            .find_map(|section| section.chords_between(ends, interior, self.tolerance, limit))?;
        self.chords_left.set(limit.checked_sub(chords.len())?);
        Some(chords)
    }

    /// The chords along the projection of an edge of `face` that lies on a
    /// curved side wall or on a cylinder along the normal beside it.
    fn chords_beside(
        &self,
        face: i64,
        edge: i64,
        (from, to): (Point3, Point3),
    ) -> Option<Vec<PlanarSegment>> {
        if let Some(chords) = self.chords_on_wall(face, edge, (from, to)) {
            return Some(chords);
        }
        let is_wall = |owner: i64| {
            let surface = self.index.face_surface(owner).ok().flatten();
            let cylinder = surface
                .and_then(|surface| self.index.surface_cylinders.at_most_one(surface).ok()?);
            cylinder.is_some_and(|cylinder| parallel_vectors(cylinder.axis, self.frame.normal))
        };
        let mut owners = self.index.edge_faces(edge).flatten();
        if !owners.any(|owner| owner != face && is_wall(owner)) {
            return None;
        }
        let (piece, points) = edge_piece(
            self.frame,
            &self.index,
            face,
            edge,
            (from, to),
            self.tolerance,
        )?;
        if points.is_some() {
            return None;
        }
        let limit = self.chords_left.get();
        let chords = arc_chords(&piece, self.tolerance, limit)?;
        self.chords_left.set(limit.checked_sub(chords.len())?);
        Some(chords)
    }

    fn points_up(&self, face: i64) -> Option<bool> {
        let surface = self.index.face_surface(face).ok()??;
        let plane = self.index.surface_plane(surface).ok()??;
        let forward = self.senses.get(&face).copied().flatten()?;
        Some((plane.normal.dot(self.frame.normal) > 0.0) == forward)
    }

    fn edge(
        &self,
        edge: i64,
    ) -> Option<(
        &'a AsmHistoricalOptionalCarrierBinding,
        Option<&'a AsmHistoricalEdgeSample>,
    )> {
        Some((
            self.index.edge_curve(edge).ok()??,
            self.index.edge_samples.at_most_one(edge).ok()?,
        ))
    }

    fn face(&self, face: i64) -> Option<Reading> {
        let normal = self.frame.normal;
        let surface = self.index.face_surface(face).ok()??;
        if let Some(plane) = self.index.surface_plane(surface).ok()? {
            let unit = plane.normal.unit()?;
            let at = self.frame.project(plane.origin);
            let along = unit.dot(normal);
            if along.abs() <= PERPENDICULAR_WALL {
                return Some(Reading::Wall(Wall::Plane { at, normal: unit }));
            }
            let height = Height::Plane {
                at,
                height: self.frame.height(plane.origin),
                slope: [
                    -unit.dot(self.frame.u) / along,
                    -unit.dot(self.frame.v) / along,
                ],
            };
            return Some(Reading::Covers(vec![self.sheet(face, height)]));
        }
        let parallel = |axis: Vector3| parallel_vectors(axis, normal);
        if let Some(cylinder) = self.index.surface_cylinders.at_most_one(surface).ok()? {
            if parallel(cylinder.axis) {
                return Some(Reading::Wall(Wall::Cylinder {
                    center: self.frame.project(cylinder.origin),
                    radius: cylinder.radius,
                }));
            }
            if let Some(halves) = self.halves(face, cylinder) {
                return Some(Reading::Covers(halves.map(Cover::Half).into()));
            }
        }
        let cone = self.cones.get(&surface).copied().flatten();
        if let Some(cone) = cone.filter(|cone| parallel(cone.axis)) {
            let height = Height::Cone {
                center: self.frame.project(cone.apex),
                apex: self.frame.height(cone.apex),
                rise: cone.axis.dot(normal).signum() / cone.half_angle.tan(),
            };
            return Some(Reading::Covers(vec![self.sheet(face, height)]));
        }
        if let Some(section) = self.section(face) {
            return Some(Reading::Wall(Wall::Curved(section)));
        }
        Some(Reading::Covers(vec![self.unread(face, None)]))
    }

    /// The faces of a body that are no side walls. `None` when one has no
    /// surface.
    fn covers(&self, body: i64) -> Option<Vec<CoverFace>> {
        let mut covers = Vec::new();
        for face in self.bodies.sole_owner_body_faces(body)? {
            if let Reading::Covers(read) = self.face(face)? {
                covers.extend(read.into_iter().map(|cover| CoverFace {
                    face,
                    cover,
                    up: None,
                }));
            }
        }
        Some(covers)
    }

    /// A face that is not read, whose surface has the heights of `height`.
    fn unread(&self, face: i64, height: Option<Height>) -> Cover {
        let (bounds, span) = self.face_box(face).unwrap_or((EVERYWHERE, ANY_HEIGHT));
        Cover::Unread {
            bounds,
            heights: height.map_or(Heights::Within(span), Heights::Surface),
        }
    }

    /// The box of a face on the Sketch plane, and the heights of the face. A
    /// face without a stored box lies in the box of its surface.
    fn face_box(&self, face: i64) -> Option<(Aabb2, Span)> {
        if let Some(envelope) = self.envelopes.get(&face).copied().flatten() {
            return self.envelope_box(envelope);
        }
        let surface = self.surfaces.get(&face).copied().flatten()?;
        self.box_of(surface_hull(surface)?)
    }

    fn envelope_box(&self, envelope: &AsmHistoricalEnvelope) -> Option<(Aabb2, Span)> {
        self.box_of(box_corners(envelope.low, envelope.high))
    }

    fn box_of(&self, points: impl IntoIterator<Item = Point3>) -> Option<(Aabb2, Span)> {
        let mut places = Vec::new();
        let [mut low, mut high] = [f64::INFINITY, f64::NEG_INFINITY];
        for point in points {
            places.push(self.frame.project(point));
            let height = self.frame.height(point);
            low = low.min(height);
            high = high.max(height);
        }
        let bounds = ring_bounds(&places)?.expanded(self.tolerance);
        Some((bounds, [low, high]))
    }

    /// A point in the frame of the Sketch: its place on the plane, then its
    /// height.
    fn local(&self, point: Point3) -> Vector3 {
        let place = self.frame.project(point);
        Vector3::new(place.u, place.v, self.frame.height(point))
    }

    fn local_direction(&self, direction: Vector3) -> Vector3 {
        let PlaneFrame { u, v, normal, .. } = *self.frame;
        Vector3::new(direction.dot(u), direction.dot(v), direction.dot(normal))
    }

    /// The halves of a face on a cylinder that does not run along the Sketch
    /// normal. `None` when an edge is not read and has no box.
    fn halves(&self, face: i64, cylinder: &AsmHistoricalCylinder) -> Option<[HalfCylinder; 2]> {
        let carrier = Cylinder::new(
            self.local(cylinder.origin),
            self.local_direction(cylinder.axis),
            cylinder.radius,
        )?;
        let edges = oriented_loops(&self.index, face)?
            .into_iter()
            .flatten()
            .map(|(edge, from, to)| self.edge_on_cylinder(face, edge, [from, to]))
            .collect::<Option<Vec<_>>>()?;
        let (bounds, _) = self.face_box(face).unwrap_or((EVERYWHERE, ANY_HEIGHT));
        HalfCylinder::both(&carrier, &edges, bounds, self.tolerance)
    }

    fn edge_on_cylinder(&self, face: i64, edge: i64, ends: [Point3; 2]) -> Option<Edge> {
        let (curve, sample) = self.edge(edge)?;
        let axis = match curve.carrier {
            Some(curve) => self.index.curve_axis(curve).ok()?,
            None => None,
        };
        let chords = if axis.is_none() {
            self.chords_beside(face, edge, ends.into())
        } else {
            None
        };
        let bounds = self.edge_envelopes.get(&edge).copied().flatten();
        Some(Edge {
            ends: ends.map(|end| self.local(end)),
            interior: sample.map(|sample| self.local(sample.interior)),
            axis: axis.map(|axis| {
                [
                    self.local(axis.origin),
                    self.local_direction(axis.direction),
                ]
            }),
            bounds: bounds.and_then(|envelope| self.envelope_box(envelope)).map(
                |(place, [low, high])| {
                    [
                        Vector3::new(place.min_u, place.min_v, low),
                        Vector3::new(place.max_u, place.max_v, high),
                    ]
                },
            ),
            chords,
        })
    }

    fn sheet(&self, face: i64, height: Height) -> Cover {
        let read = |height: Height| {
            let mut pieces = Vec::new();
            let mut middles = Vec::new();
            let mut sampled = Vec::new();
            let mut loose = Vec::new();
            let mut has_chords = false;
            let mut boxes = Aabb2::EMPTY;
            for (edge, from, to) in oriented_loops(&self.index, face)?.into_iter().flatten() {
                if let Some(chords) = self.chords_on_wall(face, edge, (from, to)) {
                    middles.extend(chords.get(chords.len() / 2));
                    pieces.extend(chords);
                    continue;
                }
                let read = self
                    .circle_piece(edge, (from, to))
                    .map(|piece| (piece, None))
                    .or_else(|| {
                        edge_piece(
                            self.frame,
                            &self.index,
                            face,
                            edge,
                            (from, to),
                            self.tolerance,
                        )
                    });
                let Some((piece, points)) = read else {
                    // The chord in place of the edge moves the outline of the
                    // face within the box of the edge alone.
                    let envelope = self.edge_envelopes.get(&edge).copied().flatten()?;
                    if envelope.low == envelope.high {
                        // An edge at one point, as at the apex of a cone.
                        continue;
                    }
                    let (bounds, _) = self.envelope_box(envelope)?;
                    boxes = boxes.union(bounds);
                    has_chords = true;
                    sampled.push(bounds);
                    loose.push(bounds);
                    let [start, end] = [from, to].map(|point| self.frame.project(point));
                    if distance(start, end) > self.tolerance {
                        pieces.push(PlanarSegment::Line { start, end });
                        middles.push(PlanarSegment::Line { start, end });
                    }
                    continue;
                };
                if let Some(points) = points {
                    let chord = distance(*points.first()?, *points.last()?);
                    sampled.push(ring_bounds(&points)?.expanded(chord / 2.0));
                    let envelope = self.edge_envelopes.get(&edge).copied().flatten();
                    loose.push(
                        envelope
                            .and_then(|envelope| self.envelope_box(envelope))
                            .map_or(EVERYWHERE, |(bounds, _)| {
                                bounds.union(Aabb2::from(piece.bounds()).expanded(self.tolerance))
                            }),
                    );
                }
                pieces.push(piece);
                middles.push(piece);
            }
            let bounds = pieces
                .iter()
                .map(|piece| Aabb2::from(piece.bounds()))
                .fold(boxes, Aabb2::union);
            (!pieces.is_empty()).then_some(Sheet {
                height,
                pieces,
                middles,
                bounds,
                sampled,
                loose,
                has_chords,
            })
        };
        match read(height) {
            Some(sheet) => Cover::Sheet(sheet),
            None => self.unread(face, Some(height)),
        }
    }

    /// The projection of an edge on a circle about the Sketch normal.
    fn circle_piece(&self, edge: i64, (from, to): (Point3, Point3)) -> Option<PlanarSegment> {
        let curve = self.index.edge_curve(edge).ok()??.carrier?;
        let axis = self.index.curve_axis(curve).ok()??;
        if !parallel_vectors(axis.direction, self.frame.normal) {
            return None;
        }
        let center = self.frame.project(axis.origin);
        let [start, end] = [from, to].map(|point| self.frame.project(point));
        let sample = self.index.edge_samples.at_most_one(edge).ok()??;
        let middle = self.frame.project(sample.interior);
        let radius = distance(center, start);
        if radius <= self.tolerance
            || [end, middle]
                .iter()
                .any(|point| (distance(center, *point) - radius).abs() > self.tolerance)
        {
            return None;
        }
        if !super::edge_is_closed(&self.index, edge)? {
            return super::arc_through(center, radius, start, middle, end);
        }
        // An ellipse can hold its two sampled points at one distance from its
        // center, and its box then differs from the box of the circle.
        let bounds = self.edge_envelopes.get(&edge).copied().flatten()?;
        let normal = self.frame.normal;
        let agrees = |low: f64, high: f64, along: f64| {
            let extent = 2.0 * radius * (1.0 - along * along).max(0.0).sqrt();
            (high - low - extent).abs() <= self.tolerance
        };
        (agrees(bounds.low.x, bounds.high.x, normal.x)
            && agrees(bounds.low.y, bounds.high.y, normal.y)
            && agrees(bounds.low.z, bounds.high.z, normal.z))
        .then(|| full_circle(center, radius, start))
        .flatten()
    }
}

/// The spans in rising order, with spans that meet joined.
fn joined_spans(mut spans: Vec<Span>, tolerance: f64) -> Vec<Span> {
    spans.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut joined: Vec<Span> = Vec::new();
    for span in spans {
        match joined.last_mut() {
            Some(last) if span[0] <= last[1] + tolerance => last[1] = last[1].max(span[1]),
            _ => joined.push(span),
        }
    }
    joined
}

/// The parts of `spans` that `other`, in rising order, does not cover.
fn without(spans: &[Span], other: &[Span], tolerance: f64) -> Vec<Span> {
    let mut left = Vec::new();
    for &[mut low, high] in spans {
        for &[from, to] in other {
            if from.min(high) - low > tolerance {
                left.push([low, from.min(high)]);
            }
            low = low.max(to);
        }
        if high - low > tolerance {
            left.push([low, high]);
        }
    }
    left
}

/// The faces of the changed bodies in one state.
struct Solids {
    bodies: Vec<Vec<CoverFace>>,
    faces: usize,
}

impl Solids {
    fn faces(&self) -> impl Iterator<Item = &CoverFace> {
        self.bodies.iter().flatten()
    }

    /// The material over a point. `None` when a face over it is not read.
    fn over(&self, point: Point2, tolerance: f64) -> Option<Vec<Span>> {
        let mut spans = Vec::new();
        for covers in &self.bodies {
            let mut heights = Vec::new();
            for face in covers {
                match face.cover.meets(point, tolerance) {
                    Meets::Unread(_) => return None,
                    Meets::At(height) => heights.push(height),
                    Meets::Beside => {}
                }
            }
            if heights.len() & 1_usize != 0_usize
                || heights.iter().any(|height| !height.is_finite())
            {
                return None;
            }
            heights.sort_by(f64::total_cmp);
            spans.extend(heights.chunks_exact(2).map(|pair| [pair[0], pair[1]]));
        }
        Some(joined_spans(spans, tolerance))
    }
}

fn changed_bodies(
    topology: &AsmHistoricalTopology,
    changed: &FastSet<i64>,
) -> Option<FastSet<i64>> {
    let index = CompleteBodyIndex::new(topology);
    let mut bodies = FastSet::default();
    let mut owned = 0_usize;
    for body in &topology.bodies {
        let faces = index.sole_owner_body_faces(*body)?;
        let count = faces.iter().filter(|face| changed.contains(*face)).count();
        if count > 0_usize {
            bodies.insert(*body);
            owned = owned.checked_add(count)?;
        }
    }
    (owned == changed.len()).then_some(bodies)
}

/// The slots of the surfaces and curves that the step makes, takes or revises.
struct Revised {
    surfaces: FastSet<i64>,
    curves: FastSet<i64>,
}

impl Revised {
    fn by(delta: &AsmHistoricalTopologyDelta) -> Self {
        let [surfaces, curves] = [&delta.surfaces, &delta.curves].map(|family| {
            family
                .inserted
                .iter()
                .chain(&family.deleted)
                .chain(&family.updated)
                .copied()
                .collect()
        });
        Self { surfaces, curves }
    }

    /// Whether `face` has the same surface within the same edges in both states.
    fn leaves(&self, [before, after]: &[State<'_>; 2], face: i64) -> bool {
        let (Ok(Some(surface)), Ok(Some(other))) = (
            before.index.face_surface(face),
            after.index.face_surface(face),
        ) else {
            return false;
        };
        let (Some(loops), Some(other_loops)) = (
            oriented_loops(&before.index, face),
            oriented_loops(&after.index, face),
        ) else {
            return false;
        };
        surface == other
            && !self.surfaces.contains(&surface)
            && loops == other_loops
            && loops.iter().flatten().all(|(edge, _, _)| {
                before.edge(*edge).is_some_and(|row| {
                    after.edge(*edge) == Some(row)
                        && row
                            .0
                            .carrier
                            .is_none_or(|curve| !self.curves.contains(&curve))
                })
            })
    }
}

/// What the step does over one point.
enum Over {
    Changed(Vec<Span>),
    /// The material that the step leaves as it was.
    Same(Vec<Span>),
    /// A point where nothing changes under an unread face.
    Beside(Beside),
}

/// The faces of the state after the step over a point.
struct Beside {
    read: Vec<Held>,
    /// The heights at which the faces that are not surely read can meet the
    /// line.
    unread: Vec<Span>,
}

/// A face that is read over a point.
struct Held {
    height: f64,
    /// Whether it points along the Sketch normal.
    up: Option<bool>,
    /// Whether no edge read from samples can reach the point.
    is_sure: bool,
    is_slanted: bool,
    /// Whether it is a half of a cylinder across the normal, whose material
    /// side is not known.
    is_half: bool,
}

/// Whether a face that meets the line within `heights` alone cannot meet it
/// inside `span`.
fn is_clear([from, to]: Span, [low, high]: Span, tolerance: f64) -> bool {
    to <= low + tolerance || from >= high - tolerance
}

/// One end of a changed span.
struct End {
    height: f64,
    up: Option<bool>,
    is_after: bool,
    is_half: bool,
}

impl End {
    /// Whether material goes from the span that ends here, or comes to it.
    fn takes(&self, above_span: bool) -> Option<bool> {
        self.up.map(|up| (up == above_span) != self.is_after)
    }
}

struct Change {
    before: Solids,
    after: Solids,
    adds: bool,
    /// The faces that the step leaves as they were, when one body has a face
    /// that is not read.
    held: Option<FastSet<i64>>,
    /// The corners of the side walls that the step makes on new carriers.
    corners: Vec<Point2>,
}

impl Change {
    /// The change between the states of an Extrude, the later one first, and
    /// the topology before it.
    fn of_step(
        frame: &PlaneFrame,
        resolution: ScopedExtrudeProfileResolution<'_>,
        states: (i64, i64),
        travel: &ExtrudeTravel,
    ) -> Option<(Self, Arc<AsmHistoricalTopology>)> {
        let adds = match travel.operation {
            DesignExtrudeOperation::Cut => false,
            DesignExtrudeOperation::Join | DesignExtrudeOperation::NewBody => true,
            DesignExtrudeOperation::Intersect => return None,
        };
        let step = Step::of(resolution.histories, states)?;
        let (before, after) = step.pair_with_envelopes()?;
        let delta = &step.transition.topology;
        let tolerance = resolution.linear_tolerance;
        let change = Self::of(frame, [&before, &after], delta, adds, tolerance)?;
        Some((change, before))
    }

    fn of(
        frame: &PlaneFrame,
        [before, after]: [&AsmHistoricalTopology; 2],
        delta: &AsmHistoricalTopologyDelta,
        adds: bool,
        tolerance: f64,
    ) -> Option<Self> {
        let faces = &delta.faces;
        let slots = |changed: &[i64]| -> FastSet<i64> {
            changed.iter().chain(&faces.updated).copied().collect()
        };
        let mut bodies = changed_bodies(before, &slots(&faces.deleted))?;
        bodies.extend(changed_bodies(after, &slots(&faces.inserted))?);
        let inserted = faces.inserted.iter().copied().collect::<FastSet<_>>();
        let mut old_walls = Vec::new();
        let mut new_walls = Vec::new();
        let states = [before, after].map(|topology| State::new(frame, topology, tolerance));
        let mut read = |state: &State<'_>, is_after: bool| -> Option<Solids> {
            let mut solids = Solids {
                bodies: Vec::new(),
                faces: 0,
            };
            for body in state
                .topology
                .bodies
                .iter()
                .filter(|body| bodies.contains(*body))
            {
                let mut covers = Vec::new();
                for face in state.bodies.sole_owner_body_faces(*body)? {
                    match state.face(face)? {
                        Reading::Covers(read) => {
                            let up = state.points_up(face);
                            covers.extend(read.into_iter().map(|cover| CoverFace {
                                face,
                                cover,
                                up,
                            }));
                        }
                        Reading::Wall(wall) if !is_after => old_walls.push(wall),
                        Reading::Wall(wall) if inserted.contains(&face) => {
                            let corners = oriented_loops(&state.index, face)?
                                .into_iter()
                                .flatten()
                                .map(|(_, from, _)| frame.project(from))
                                .collect::<Vec<_>>();
                            new_walls.push((wall, corners));
                        }
                        Reading::Wall(_) => {}
                    }
                }
                solids.faces = solids.faces.checked_add(covers.len())?;
                solids.bodies.push(covers);
            }
            Some(solids)
        };
        let before = read(&states[0], false)?;
        let after = read(&states[1], true)?;
        let held = Self::held_faces([&before, &after], &states, &Revised::by(delta));
        let corners = new_walls
            .into_iter()
            .filter(|(wall, corners)| {
                !old_walls.iter().any(|old| {
                    wall.same_carrier(old, frame, tolerance)
                        || old.holds_curved(wall, corners, tolerance)
                })
            })
            .flat_map(|(_, corners)| corners)
            .collect();
        Some(Self {
            before,
            after,
            adds,
            held,
            corners,
        })
    }

    fn held_faces(
        solids: [&Solids; 2],
        states: &[State<'_>; 2],
        revised: &Revised,
    ) -> Option<FastSet<i64>> {
        let one_body = solids.iter().all(|solids| solids.bodies.len() <= 1);
        let hides = |solids: &&Solids| solids.faces().any(|face| face.cover.hides());
        if !one_body || !solids.iter().any(hides) {
            return None;
        }
        let after = solids[1]
            .faces()
            .map(|face| face.face)
            .collect::<FastSet<_>>();
        Some(
            solids[0]
                .faces()
                .map(|face| face.face)
                .filter(|face| after.contains(face) && revised.leaves(states, *face))
                .collect(),
        )
    }

    /// `Ok(None)` when a face over the point is not read. An error when the
    /// change there has the other direction or shows none.
    fn over(&self, point: Point2, tolerance: f64) -> Result<Option<Over>, OtherDirection> {
        let (Some(before), Some(after)) = (
            self.before.over(point, tolerance),
            self.after.over(point, tolerance),
        ) else {
            return self.over_unread(point, tolerance);
        };
        let (less, more) = if self.adds {
            (&before, &after)
        } else {
            (&after, &before)
        };
        if !without(less, more, tolerance).is_empty() {
            return Err(OtherDirection);
        }
        let changed = without(more, less, tolerance);
        Ok(Some(if changed.is_empty() {
            Over::Same(after)
        } else {
            Over::Changed(changed)
        }))
    }

    /// The change over a point by the faces that the step does not leave as
    /// they were. The other faces change nothing over the point, read or not.
    fn over_unread(&self, point: Point2, tolerance: f64) -> Result<Option<Over>, OtherDirection> {
        let Some(held) = &self.held else {
            return Ok(None);
        };
        let mut ends = Vec::new();
        for (solids, is_after) in [(&self.before, false), (&self.after, true)] {
            for face in solids.faces().filter(|face| !held.contains(&face.face)) {
                match face.cover.meets(point, tolerance) {
                    Meets::Unread(_) => return Ok(None),
                    Meets::At(height) => ends.push(End {
                        height,
                        up: face.up,
                        is_after,
                        is_half: matches!(face.cover, Cover::Half(_)),
                    }),
                    Meets::Beside => {}
                }
            }
        }
        if ends.len() & 1_usize != 0_usize || ends.iter().any(|end| !end.height.is_finite()) {
            return Ok(None);
        }
        ends.sort_by(|a, b| a.height.total_cmp(&b.height));
        let mut spans = Vec::new();
        for pair in ends.chunks_exact(2) {
            let [low, high] = [&pair[0], &pair[1]];
            if high.height - low.height <= tolerance {
                continue;
            }
            let takes = match (low.takes(false), high.takes(true)) {
                (Some(low), Some(high)) if low != high => return Err(OtherDirection),
                (Some(takes), _) | (None, Some(takes)) => takes,
                (None, None) if low.is_half || high.is_half => return Ok(None),
                (None, None) => return Err(OtherDirection),
            };
            if takes == self.adds {
                return Err(OtherDirection);
            }
            spans.push([low.height, high.height]);
        }
        if !spans.is_empty() {
            return Ok(Some(Over::Changed(joined_spans(spans, tolerance))));
        }
        Ok(Some(Over::Beside(self.beside(point, tolerance))))
    }

    fn beside(&self, point: Point2, tolerance: f64) -> Beside {
        let mut beside = Beside {
            read: Vec::new(),
            unread: Vec::new(),
        };
        for face in self.after.faces() {
            let is_sure = match face.cover.surely_meets(point, tolerance) {
                Meets::Unread(span) => {
                    beside.unread.push(span);
                    false
                }
                Meets::At(_) | Meets::Beside => true,
            };
            if let Meets::At(height) = face.cover.meets(point, tolerance) {
                beside.read.push(Held {
                    height,
                    up: face.up,
                    is_sure,
                    is_slanted: face.cover.is_slanted(),
                    is_half: matches!(face.cover, Cover::Half(_)),
                });
            }
        }
        beside
    }

    /// Whether a face bounds, inside `span`, material that a Cut takes or air
    /// that a Join takes.
    fn bounds_left(&self, face: &Held, [low, high]: Span, tolerance: f64) -> bool {
        let height = face.height;
        face.up.is_some_and(|up| {
            let below = up != self.adds;
            if below {
                height - low > tolerance && height <= high + tolerance
            } else {
                high - height > tolerance && height >= low - tolerance
            }
        })
    }

    /// The number of pieces around the faces that have chords along a wall.
    fn chords(&self) -> usize {
        let faces = self.before.faces().chain(self.after.faces());
        faces
            .filter_map(|face| match &face.cover {
                Cover::Sheet(sheet) => Some(sheet),
                Cover::Half(_) | Cover::Unread { .. } => None,
            })
            .filter(|sheet| sheet.pieces.len() > sheet.middles.len())
            .map(|sheet| sheet.pieces.len())
            .sum()
    }

    /// Whether either state has a face on a cylinder across the normal.
    fn has_half(&self) -> bool {
        let mut faces = self.before.faces().chain(self.after.faces());
        faces.any(|face| matches!(face.cover, Cover::Half(_)))
    }

    /// Whether the heights of `reach` hold material that a Cut takes, or air
    /// that a Join takes, where the step changes nothing.
    fn leaves(&self, over: &Over, reach: Span, tolerance: f64) -> bool {
        match over {
            Over::Changed(_) => false,
            Over::Same(same) => {
                let air = without(&[reach], same, tolerance);
                if self.adds {
                    !air.is_empty()
                } else {
                    !without(&[reach], &air, tolerance).is_empty()
                }
            }
            Over::Beside(beside) => beside
                .read
                .iter()
                .any(|face| face.is_sure && self.bounds_left(face, reach, tolerance)),
        }
    }

    /// Whether the step can leave material, for a Join air, beside the heights
    /// `spans` that it changes over a point under an unread face or a cylinder
    /// across the normal: between them, or, for a step with level ends,
    /// elsewhere in its reach. A slanted face at an end of the change can be
    /// the wall of a step with a draft. A face of the result between these and
    /// the changed heights bounds what is left: the changed heights hold no
    /// material after a Cut, and no air after a Join.
    fn leaves_beside(
        &self,
        point: Point2,
        spans: &[Span],
        (reach, has_level_ends): (Span, bool),
        tolerance: f64,
    ) -> bool {
        let (Some(first), Some(last)) = (spans.first(), spans.last()) else {
            return false;
        };
        let is_read = |solids: &Solids| solids.over(point, tolerance).is_some();
        let has_half = self.after.faces().any(|face| {
            matches!(face.cover, Cover::Half(_))
                && matches!(face.cover.meets(point, tolerance), Meets::At(_))
        });
        if !has_half && is_read(&self.before) && is_read(&self.after) {
            return false;
        }
        let Beside { read, unread } = self.beside(point, tolerance);
        let ends = [first[0], last[1]];
        let mut open = without(&[ends], spans, tolerance);
        if has_level_ends {
            let is_slanted = |end: f64| {
                read.iter()
                    .any(|face| face.is_slanted && (face.height - end).abs() <= tolerance)
            };
            let [below, above] = [[reach[0], ends[0]], [ends[1], reach[1]]];
            open.extend((!is_slanted(ends[0])).then_some(below));
            open.extend((!is_slanted(ends[1])).then_some(above));
        }
        open.into_iter()
            .filter(|[low, high]| high - low > tolerance)
            .any(|span| {
                read.iter().any(|face| {
                    let is_inside = !is_clear([face.height; 2], span, tolerance);
                    let is_end_of = |span: &Span| {
                        span.iter()
                            .any(|end| (face.height - end).abs() <= tolerance)
                    };
                    let divides = face.is_half && is_end_of(&span) && spans.iter().any(is_end_of);
                    is_inside || divides || self.bounds_left(face, span, tolerance)
                }) || unread
                    .iter()
                    .any(|heights| !is_clear(*heights, span, tolerance))
            })
    }

    /// Points inside `region` where a face can bound a part that the step
    /// leaves: beside the edges of the faces whose material lies under them,
    /// along the cylinders across the normal, and in the boxes of the unread
    /// faces in the reach.
    fn parts_inside(&self, region: &[PlanarSegment], reach: Span, tolerance: f64) -> Vec<Point2> {
        let bounds = region
            .iter()
            .map(|piece| Aabb2::from(piece.bounds()))
            .fold(Aabb2::EMPTY, Aabb2::union);
        let is_inside = |point: Point2| is_clear_inside(region, point, tolerance);
        let mut points = Vec::new();
        let is_over_low = |height: f64| height - reach[0] > tolerance;
        for face in self.after.faces() {
            match &face.cover {
                Cover::Unread {
                    bounds: own,
                    heights,
                } => {
                    let middle = own.interior_overlap(bounds).map(middle_of);
                    points.extend(middle.filter(|point| {
                        !is_clear(heights.over(*point), reach, tolerance) && is_inside(*point)
                    }));
                }
                Cover::Half(half) => {
                    let Some(common) = half.bounds.interior_overlap(bounds) else {
                        continue;
                    };
                    let asked = half.probes(common, SIDE_OFFSET * tolerance);
                    points.extend(asked.into_iter().filter(|point| {
                        let span = half.span(*point, tolerance);
                        span.is_some_and(|[_, high]| is_over_low(high)) && is_inside(*point)
                    }));
                }
                Cover::Sheet(sheet) if face.up != Some(false) => {
                    let Some(common) = sheet.bounds.interior_overlap(bounds) else {
                        continue;
                    };
                    let is_asked =
                        |point: Point2| is_over_low(sheet.height.at(point)) && is_inside(point);
                    // The chords of a face can enclose no area.
                    let middle = sheet.has_chords.then(|| middle_of(common));
                    points.extend(middle.filter(|point| is_asked(*point)));
                    let sides = sheet
                        .middles
                        .iter()
                        .filter_map(|piece| part_within(piece, bounds))
                        .filter_map(|part| sides_of_middle(&part, SIDE_OFFSET * tolerance));
                    points.extend(
                        sides
                            .flat_map(|(left, right)| [left, right])
                            .filter(|point| {
                                (self.adds
                                    || carrier_pieces_contain(&sheet.pieces, *point, tolerance))
                                    && is_asked(*point)
                            }),
                    );
                }
                Cover::Sheet(_) => {}
            }
        }
        points
    }

    /// Whether the step leaves a part of a region that it changes. `None` when
    /// the faces are too many to tell.
    fn leaves_part(
        &self,
        picked: &Picked,
        region: &[PlanarSegment],
        (reach, has_level_ends): (Span, bool),
        tolerance: f64,
    ) -> Option<bool> {
        let has_held = self.held.is_some();
        if !has_held && !self.has_half() {
            return Some(false);
        }
        let left_beside = |point: Point2, spans: &[Span]| {
            self.leaves_beside(point, spans, (reach, has_level_ends), tolerance)
        };
        if picked
            .columns
            .iter()
            .any(|(point, spans)| left_beside(*point, spans))
        {
            return Some(true);
        }
        let points = self.parts_inside(region, reach, tolerance);
        let faces = self.before.faces.checked_add(self.after.faces)?;
        if points.len().checked_mul(faces)? > MAX_COLUMN_FACES {
            return None;
        }
        Some(
            points
                .into_iter()
                .any(|point| match self.over(point, tolerance) {
                    Err(OtherDirection) => true,
                    Ok(None) => false,
                    Ok(Some(Over::Changed(spans))) => left_beside(point, &spans),
                    Ok(Some(_)) if !has_held => false,
                    Ok(Some(over)) => {
                        self.leaves(&over, reach, tolerance)
                            || !self.fits_picked(&over, reach, tolerance)
                    }
                }),
        )
    }

    /// The points beside the middles of the edges of the plane and conical faces
    /// that the step makes, takes or changes, inside these faces.
    fn points_at_edges(&self, tolerance: f64) -> Vec<Point2> {
        let is_held = |face: i64| self.held.as_ref().is_some_and(|held| held.contains(&face));
        let mut points = Vec::new();
        for face in self.before.faces().chain(self.after.faces()) {
            let Cover::Sheet(sheet) = &face.cover else {
                continue;
            };
            if is_held(face.face) || !sheet.loose.is_empty() {
                continue;
            }
            let sides = sheet
                .middles
                .iter()
                .filter_map(|piece| sides_of_middle(piece, SIDE_OFFSET * tolerance));
            points.extend(
                sides
                    .flat_map(|(left, right)| [left, right])
                    .filter(|point| carrier_pieces_contain(&sheet.pieces, *point, tolerance)),
            );
        }
        points
    }

    /// Whether material changes off all `regions`, beside an edge of a face that
    /// the step makes, takes or changes, or along such a face on a cylinder.
    /// `None` when the faces are too many to tell.
    fn changes_beside(&self, regions: &[Vec<PlanarSegment>], tolerance: f64) -> Option<bool> {
        let is_held = |face: i64| self.held.as_ref().is_some_and(|held| held.contains(&face));
        let mut points = self.points_at_edges(tolerance);
        for face in self.before.faces().chain(self.after.faces()) {
            let Cover::Half(half) = &face.cover else {
                continue;
            };
            if is_held(face.face) || !half.bounds.is_finite() {
                continue;
            }
            let asked = half.probes(half.bounds, SIDE_OFFSET * tolerance);
            points.extend(asked.into_iter().filter(|point| {
                matches!(half.meets(*point, tolerance), Meets::At(_))
                    && regions
                        .iter()
                        .flatten()
                        .all(|piece| piece.distance(*point) > tolerance)
            }));
        }
        let faces = self.before.faces.checked_add(self.after.faces)?;
        if points.len().checked_mul(faces)? > MAX_COLUMN_FACES {
            return None;
        }
        Some(points.into_iter().any(|point| {
            let is_picked = regions
                .iter()
                .any(|region| carrier_pieces_contain(region, point, tolerance));
            !is_picked
                && !matches!(
                    self.over(point, tolerance),
                    Ok(None | Some(Over::Same(_) | Over::Beside(_)))
                )
        }))
    }

    /// Whether a picked region can hold the point of `over`. Where nothing
    /// changes under an unread face, `reach` must hold air for a Cut, or
    /// material for a Join. The nearest read face on one side shows this when
    /// no unread face can meet the line from it to the far end of `reach`, and
    /// the two sides must not disagree. Beyond the last face is air.
    fn fits_picked(&self, over: &Over, reach: Span, tolerance: f64) -> bool {
        let Over::Beside(Beside { read, unread }) = over else {
            return true;
        };
        let [low, high] = reach;
        let is_under = |height: f64| height <= low + tolerance;
        let is_above = |height: f64| height >= high - tolerance;
        let sure = || read.iter().filter(|face| face.is_sure);
        if !sure().all(|face| is_under(face.height) || is_above(face.height)) {
            return false;
        }
        let under = sure()
            .filter(|face| is_under(face.height))
            .max_by(|a, b| a.height.total_cmp(&b.height));
        let above = sure()
            .filter(|face| is_above(face.height))
            .min_by(|a, b| a.height.total_cmp(&b.height));
        let shows = |face: Option<&Held>, span: Span, up: bool| {
            let is_seen = unread
                .iter()
                .all(|heights| is_clear(*heights, span, tolerance));
            let fits = face.map_or(Some(!self.adds), |face| {
                face.up.map(|points_up| points_up == up)
            });
            fits.filter(|_| is_seen)
        };
        let from = under.map_or(f64::NEG_INFINITY, |face| face.height);
        let to = above.map_or(f64::INFINITY, |face| face.height);
        let sides = [
            shows(under, [from, high], !self.adds),
            shows(above, [low, to], self.adds),
        ];
        sides.contains(&Some(true)) && !sides.contains(&Some(false))
    }
}

/// The change over a point has the other direction, or the faces at its ends
/// do not show its direction.
struct OtherDirection;

type UseKey<'a> = (&'a SketchEntityId, [u64; 2]);

/// One use of a curve on the boundary of a region.
struct Side<'a> {
    key: UseKey<'a>,
    /// The line or arc of the use, or the chords along its spline or ellipse.
    along: Vec<PlanarSegment>,
    /// The middle one of these pieces.
    piece: PlanarSegment,
    /// Whether the pieces run in the direction of the curve.
    is_forward: bool,
}

impl<'a> Side<'a> {
    fn of(
        use_: &'a SketchProfileBoundaryUse,
        entities: &[SketchEntity],
        work: &ProfileGeometryWork,
        tolerance: f64,
    ) -> Option<Self> {
        let (along, is_forward) = match boundary_use_carrier(use_, entities, Some(work)) {
            Some(piece) => (vec![piece], !use_.descends()),
            None => (boundary_use_chords(use_, entities, work, tolerance)?, true),
        };
        let piece = *along.get(along.len() / 2)?;
        Some(Self {
            key: use_.sorted_interval_key(),
            along,
            piece,
            is_forward,
        })
    }

    fn length(&self) -> f64 {
        self.along.iter().map(PlanarSegment::length).sum()
    }

    /// The parameter of the curve at the middle of the piece.
    fn middle_parameter(&self) -> f64 {
        let (_, [low, high]) = self.key;
        f64::midpoint(f64::from_bits(low), f64::from_bits(high))
    }

    /// Whether the area within `outline` lies on the left of the curve in its own
    /// direction.
    fn has_on_left(&self, outline: &[PlanarSegment], tolerance: f64) -> Option<bool> {
        let (first, second) = sides_of_middle(&self.piece, SIDE_OFFSET * tolerance)?;
        // The first point lies on the left of a line and outside an arc.
        let is_first_left = match self.piece {
            PlanarSegment::Line { .. } => true,
            PlanarSegment::Arc {
                start_angle,
                end_angle,
                ..
            } => end_angle < start_angle,
        };
        let held = [first, second].map(|point| carrier_pieces_contain(outline, point, tolerance));
        (held[0] != held[1]).then_some((held[0] == is_first_left) == self.is_forward)
    }
}

/// The boundary of one region with its holes.
struct Outline<'a> {
    sides: Vec<Side<'a>>,
}

impl Outline<'_> {
    fn segments(&self) -> Vec<PlanarSegment> {
        self.sides
            .iter()
            .flat_map(|side| &side.along)
            .copied()
            .collect()
    }

    fn has_chords(&self) -> bool {
        self.sides.iter().any(|side| side.along.len() > 1)
    }
}

/// Whether `point` lies inside `outline` and off each of its pieces.
fn is_clear_inside(outline: &[PlanarSegment], point: Point2, tolerance: f64) -> bool {
    carrier_pieces_contain(outline, point, tolerance)
        && outline
            .iter()
            .all(|piece| piece.distance(point) > tolerance)
}

/// The sample point of a region. A region beside a spline or an ellipse has one
/// inside its chords.
fn sample_point(
    sampled: &[Sampled<'_>],
    region: usize,
    outline: &Outline<'_>,
    tolerance: f64,
) -> Option<Point2> {
    let sample = sampled[region].point;
    if sample.is_some() || !outline.has_chords() {
        return sample;
    }
    ring_areas::point_inside(sampled, region, tolerance)
        .filter(|point| is_clear_inside(&outline.segments(), *point, tolerance))
}

/// Whether the chords along the splines and the ellipses of each region are few
/// enough to compare them with the points beside its sides and beside the edges
/// of `faces`.
fn has_few_chords(outlines: &[Outline<'_>], faces: usize) -> bool {
    let compared = outlines.iter().try_fold(0_usize, |sum, outline| {
        let chords = outline
            .sides
            .iter()
            .filter(|side| side.along.len() > 1)
            .map(|side| side.along.len())
            .sum::<usize>();
        let points = outline.sides.len().checked_add(faces)?.checked_mul(4)?;
        sum.checked_add(points.checked_mul(chords)?)
    });
    compared.is_some_and(|compared| compared <= MAX_CHORD_TESTS)
}

fn outlines<'a>(
    sampled: &'a [Sampled<'a>],
    entities: &[SketchEntity],
    work: &ProfileGeometryWork,
    tolerance: f64,
) -> Option<Vec<Outline<'a>>> {
    let mut out = Vec::with_capacity(sampled.len());
    for (index, region) in sampled.iter().enumerate() {
        let mut sides = Vec::new();
        for ring in std::iter::once(index).chain(region.nested.iter().copied()) {
            for use_ in &sampled[ring].region.boundary {
                sides.push(Side::of(use_, entities, work, tolerance)?);
            }
        }
        out.push(Outline { sides });
    }
    Some(out)
}

/// The points of a region that are read, with its sample `point`, and the points
/// beside it that lie in no region.
fn probes<'a>(
    point: Option<Point2>,
    outline: &Outline<'a>,
    uses: &HashMap<UseKey<'a>, Option<()>>,
    tolerance: f64,
) -> (Vec<Point2>, Vec<Point2>) {
    let pieces = outline.segments();
    let mut inside = Vec::from_iter(point);
    let mut outside = Vec::new();
    for side in &outline.sides {
        let Some((left, right)) = sides_of_middle(&side.piece, SIDE_OFFSET * tolerance) else {
            continue;
        };
        let [is_left, is_right] =
            [left, right].map(|point| carrier_pieces_contain(&pieces, point, tolerance));
        let (inner, outer) = match (is_left, is_right) {
            (true, false) => (left, right),
            (false, true) => (right, left),
            _ => continue,
        };
        inside.push(inner);
        if uses.get(&side.key) == Some(&Some(())) {
            outside.push(outer);
        }
    }
    (inside, outside)
}

fn middle_of(bounds: Aabb2) -> Point2 {
    Point2::new(
        f64::midpoint(bounds.min_u, bounds.max_u),
        f64::midpoint(bounds.min_v, bounds.max_v),
    )
}

/// The part of a line that crosses `bounds`; an arc as it is.
fn part_within(piece: &PlanarSegment, bounds: Aabb2) -> Option<PlanarSegment> {
    let PlanarSegment::Line { start, end } = *piece else {
        return Some(*piece);
    };
    let along = [end.u - start.u, end.v - start.v];
    let [mut from, mut to] = [0.0_f64, 1.0_f64];
    for (at, step, low, high) in [
        (start.u, along[0], bounds.min_u, bounds.max_u),
        (start.v, along[1], bounds.min_v, bounds.max_v),
    ] {
        if step == 0.0 {
            (low..=high).contains(&at).then_some(())?;
            continue;
        }
        let [a, b] = [(low - at) / step, (high - at) / step];
        from = from.max(a.min(b));
        to = to.min(a.max(b));
    }
    let point = |share: f64| Point2::new(start.u + share * along[0], start.v + share * along[1]);
    (from < to).then(|| PlanarSegment::Line {
        start: point(from),
        end: point(to),
    })
}

/// Whether the two ends of the step are known to be planes along the Sketch.
fn has_level_ends(travel: &ExtrudeTravel) -> bool {
    let is_level = |end: &TravelEnd| {
        matches!(
            end,
            TravelEnd::ThroughAll | TravelEnd::Distance { drafted: false, .. }
        )
    };
    travel.start_height().is_some()
        && match &travel.sides {
            TravelSides::One(end) | TravelSides::Symmetric(end) => is_level(end),
            TravelSides::Two(first, second) => is_level(first) && is_level(second),
            TravelSides::Unread => false,
        }
}

/// Whether the changed heights over each point are at most as far apart as the
/// two ends of `travel`, and, from one start height, those over all points.
fn fits_travel(travel: &ExtrudeTravel, columns: &[Span], reach: Span, tolerance: f64) -> bool {
    let Some(apart) = travel.distance() else {
        return true;
    };
    let fits = |[low, high]: Span| high - low <= apart + 2.0 * tolerance;
    if travel.start_height().is_some() {
        fits(reach)
    } else {
        columns.iter().copied().all(fits)
    }
}

/// A region over which the step changes material, with the changed heights over
/// its points.
struct Picked {
    region: usize,
    columns: Vec<(Point2, Vec<Span>)>,
}

/// Whether all heights that the step changes over one of the regions are
/// material of other bodies before it. A Join copies the faces of each target
/// body into its result, and the state after it can keep the target body. A
/// body with material outside the result is no target.
fn copies_another_body(
    (before, change): (&State<'_>, &Change),
    sampled: &[Sampled<'_>],
    regions: &[Picked],
    tolerance: f64,
) -> bool {
    let mut bodies = before
        .topology
        .bodies
        .iter()
        .filter_map(|body| before.covers(*body))
        .map(|covers| Solids {
            faces: covers.len(),
            bodies: vec![covers],
        })
        .collect::<Vec<_>>();
    let is_copied = |bodies: &[Solids]| {
        regions.iter().any(|region| {
            region.columns.iter().all(|(point, spans)| {
                // The copy of a face that is not read hides the point in the result.
                let held = bodies
                    .iter()
                    .filter_map(|body| body.over(*point, tolerance))
                    .flatten()
                    .collect();
                without(spans, &joined_spans(held, tolerance), tolerance).is_empty()
            })
        })
    };
    if !is_copied(&bodies) {
        return false;
    }
    bodies.retain(|body| {
        let compared = body
            .faces
            .checked_add(change.after.faces)
            .and_then(|faces| faces.checked_mul(sampled.len()));
        if compared.is_none_or(|compared| compared > MAX_COLUMN_FACES) {
            return true;
        }
        let mut points = sampled.iter().filter_map(|region| region.point);
        points.all(|point| {
            let own = body.over(point, tolerance);
            let result = change.after.over(point, tolerance);
            own.zip(result)
                .is_none_or(|(own, result)| without(&own, &result, tolerance).is_empty())
        })
    });
    is_copied(&bodies)
}

/// The regions that each side bounds.
fn holders_of_sides<'a>(outlines: &[Outline<'a>]) -> HashMap<UseKey<'a>, Vec<usize>> {
    let mut holders = HashMap::<_, Vec<_>>::new();
    for (region, outline) in outlines.iter().enumerate() {
        for side in &outline.sides {
            holders.entry(side.key).or_default().push(region);
        }
    }
    holders
}

/// Whether the rings omit a curve that bounds `region`, at a piece with no
/// region of `possible` across. Picked, the region would have the piece on its
/// outline.
fn lacks_a_side<'k>(
    names: &RingNames,
    outlines: &[Outline<'k>],
    holders: &HashMap<UseKey<'k>, Vec<usize>>,
    region: usize,
    possible: &FastSet<usize>,
    tolerance: f64,
) -> bool {
    outlines[region].sides.iter().any(|side| {
        let around = &holders[&side.key];
        names.omit(side.key.0, side.piece.middle(), tolerance)
            && around.iter().filter(|holder| **holder == region).count() == 1
            && around
                .iter()
                .all(|holder| *holder == region || !possible.contains(holder))
    })
}

/// Take the regions that `is_out` holds for out of `left` and `possible`, until
/// it holds for none.
fn take_out(
    left: &mut Vec<usize>,
    possible: &mut FastSet<usize>,
    is_out: impl Fn(usize, &FastSet<usize>) -> bool,
) {
    loop {
        let (kept, out): (Vec<_>, Vec<_>) = left
            .iter()
            .copied()
            .partition(|region| !is_out(*region, possible));
        if out.is_empty() {
            return;
        }
        for region in out {
            possible.remove(&region);
        }
        *left = kept;
    }
}

/// Whether `names` show that no region of `idle` is picked. A region is ruled
/// out by a piece of a curve that the rings omit, when no picked region and no
/// other region of `idle` lies across the piece.
fn rules_out(
    names: &RingNames,
    outlines: &[Outline<'_>],
    idle: &[usize],
    selected: &[Picked],
    tolerance: f64,
) -> bool {
    let holders = holders_of_sides(outlines);
    let mut possible = selected
        .iter()
        .map(|picked| picked.region)
        .chain(idle.iter().copied())
        .collect::<FastSet<_>>();
    let mut left = idle.to_vec();
    take_out(&mut left, &mut possible, |region, possible| {
        lacks_a_side(names, outlines, &holders, region, possible, tolerance)
    });
    left.is_empty()
}

/// The curves around `regions` and around the parts inside them.
fn curves_around<'a>(
    sampled: &'a [Sampled<'_>],
    regions: impl IntoIterator<Item = usize>,
) -> FastSet<&'a SketchEntityId> {
    regions
        .into_iter()
        .flat_map(|region| std::iter::once(region).chain(sampled[region].nested.iter().copied()))
        .flat_map(|ring| &sampled[ring].region.boundary)
        .map(|use_| &use_.entity)
        .collect()
}

/// What the step does over the points of a region that are read.
struct RegionReading {
    /// Whether each point beside the sides of the region and its sample point
    /// are read.
    is_whole: bool,
    read: Vec<(Point2, Over)>,
}

impl RegionReading {
    fn changes(&self) -> bool {
        self.read
            .iter()
            .any(|(_, over)| matches!(over, Over::Changed(_)))
    }

    fn leaves(&self, change: &Change, reach: Span, tolerance: f64) -> bool {
        self.read
            .iter()
            .any(|(_, over)| change.leaves(over, reach, tolerance))
    }
}

/// The lowest and the highest height that changes over each point.
fn changed_columns(readings: &[RegionReading]) -> Option<Vec<Span>> {
    readings
        .iter()
        .flat_map(|reading| &reading.read)
        .filter_map(|(_, over)| match over {
            Over::Changed(spans) => Some(spans),
            Over::Same(_) | Over::Beside(_) => None,
        })
        .map(|spans| Some([spans.first()?[0], spans.last()?[1]]))
        .collect()
}

fn reach_of(columns: &[Span]) -> Option<Span> {
    columns
        .iter()
        .copied()
        .reduce(|a, b| [a[0].min(b[0]), a[1].max(b[1])])
}

/// Read the regions whose points show neither a change nor a part that the step
/// leaves at the points beside the edges of the faces that the step makes, takes
/// or changes. A change over a narrow part of a region can miss all other
/// points. `None` when a change there has the other direction.
fn read_at_edges(
    change: &Change,
    outlines: &[Outline<'_>],
    readings: &mut [RegionReading],
    tolerance: f64,
) -> Option<()> {
    let reach = reach_of(&changed_columns(readings)?);
    let unseen = readings
        .iter()
        .enumerate()
        .filter(|(_, reading)| {
            !reading.changes()
                && !reach.is_some_and(|reach| reading.leaves(change, reach, tolerance))
        })
        .map(|(region, _)| (region, outlines[region].segments()))
        .collect::<Vec<_>>();
    if unseen.is_empty() {
        return Some(());
    }
    let points = change.points_at_edges(tolerance);
    let pieces = unseen.iter().map(|(_, pieces)| pieces.len()).sum::<usize>();
    let compared = change
        .before
        .faces
        .checked_add(change.after.faces)
        .and_then(|faces| faces.checked_add(pieces))
        .and_then(|compared| compared.checked_mul(points.len()));
    if compared.is_none_or(|compared| compared > MAX_COLUMN_FACES) {
        return Some(());
    }
    for point in points {
        let region = unseen
            .iter()
            .find(|(_, pieces)| is_clear_inside(pieces, point, tolerance));
        let Some((region, _)) = region else {
            continue;
        };
        match change.over(point, tolerance).ok()? {
            Some(over @ (Over::Changed(_) | Over::Same(_))) => {
                readings[*region].read.push((point, over));
            }
            Some(Over::Beside(_)) | None => {}
        }
    }
    Some(())
}

/// What the step does over the regions of a Sketch, without the regions over
/// which it leaves material, or air for a Join.
struct Shown {
    /// The regions that it changes.
    changed: Vec<Picked>,
    /// The regions over which nothing changes.
    idle: Vec<usize>,
    /// The regions of `idle` with a point where no face shows whether the step
    /// had work there.
    open: FastSet<usize>,
}

fn shown_by(
    change: &Change,
    travel: &ExtrudeTravel,
    (sampled, outlines): (&[Sampled<'_>], &[Outline<'_>]),
    tolerance: f64,
) -> Option<Shown> {
    let sides = outlines.iter().flat_map(|outline| &outline.sides);
    let uses = cadmpeg_core::decode::unique_index(sides.map(|side| (side.key, ())));
    let points = uses
        .len()
        .checked_mul(3_usize)?
        .checked_add(sampled.len())?;
    let faces = change.before.faces.checked_add(change.after.faces)?;
    if points.checked_mul(faces)? > MAX_COLUMN_FACES {
        return None;
    }
    if points.checked_mul(change.chords())? > MAX_CHORD_TESTS || !has_few_chords(outlines, faces) {
        return None;
    }
    let mut readings = Vec::with_capacity(sampled.len());
    for (region, outline) in outlines.iter().enumerate() {
        let point = sample_point(sampled, region, outline, tolerance);
        let (inside, outside) = probes(point, outline, &uses, tolerance);
        for point in outside {
            let is_changed = matches!(change.over(point, tolerance).ok()?, Some(Over::Changed(_)));
            // A sliver between two regions gives each of them a side of its own.
            if is_changed
                && !outlines
                    .iter()
                    .any(|outline| carrier_pieces_contain(&outline.segments(), point, tolerance))
            {
                return None;
            }
        }
        let asked = inside.len();
        let mut read = Vec::with_capacity(asked);
        for point in inside {
            read.extend(
                change
                    .over(point, tolerance)
                    .ok()?
                    .map(|over| (point, over)),
            );
        }
        readings.push(RegionReading {
            is_whole: read.len() == asked,
            read,
        });
    }
    read_at_edges(change, outlines, &mut readings, tolerance)?;
    let columns = changed_columns(&readings)?;
    let reach = reach_of(&columns)?;
    if !fits_travel(travel, &columns, reach, tolerance) {
        return None;
    }
    let mut selected = Vec::new();
    let mut idle = Vec::new();
    let mut open = FastSet::default();
    for (region, reading) in readings.into_iter().enumerate() {
        let left = reading.leaves(change, reach, tolerance);
        let RegionReading { is_whole, read } = reading;
        let fits = read
            .iter()
            .all(|(_, over)| change.fits_picked(over, reach, tolerance));
        let columns = read
            .into_iter()
            .filter_map(|(point, over)| match over {
                Over::Changed(spans) => Some((point, spans)),
                Over::Same(_) | Over::Beside(_) => None,
            })
            .collect::<Vec<_>>();
        match (!columns.is_empty(), left) {
            (true, false) if fits => selected.push(Picked { region, columns }),
            (false, true) => {}
            (false, false) if is_whole => {
                idle.push(region);
                if !fits {
                    open.insert(region);
                }
            }
            _ => return None,
        }
    }
    let ends = (reach, has_level_ends(travel));
    let regions = selected
        .iter()
        .map(|picked| outlines[picked.region].segments())
        .collect::<Vec<_>>();
    for (region, segments) in selected.iter().zip(&regions) {
        if change.leaves_part(region, segments, ends, tolerance)? {
            return None;
        }
    }
    let asks_edges = change.held.is_some() || change.has_half() || !idle.is_empty();
    if asks_edges && change.changes_beside(&regions, tolerance)? {
        return None;
    }
    Some(Shown {
        changed: selected,
        idle,
        open,
    })
}

/// Whether each corner of a new side wall lies on the outline of `regions`.
fn holds_corners(
    change: &Change,
    sampled: &[Sampled<'_>],
    regions: &[usize],
    (entities, work): (&[SketchEntity], &ProfileGeometryWork),
    tolerance: f64,
) -> bool {
    let net = NetOutline::of(sampled, regions, entities, work, tolerance);
    let mut outline = Vec::new();
    for (use_, carrier) in net.uses.iter().zip(&net.carriers) {
        match carrier {
            Some(piece) => outline.push(*piece),
            None => outline.extend(
                boundary_use_chords(use_, entities, work, tolerance)
                    .into_iter()
                    .flatten(),
            ),
        }
    }
    change.corners.iter().all(|corner| {
        let mut pieces = outline.iter();
        pieces.any(|piece| piece.distance(*corner) <= tolerance)
    })
}

/// What the stored rings say about the regions without work for the step.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Idle {
    /// They pick none of them.
    RuledOut,
    /// They pick none of them, when an edit took each curve that they name on
    /// these regions alone off its ring.
    Claimed,
    /// They pick the regions around which they run.
    BySides {
        /// Whether exterior rings name each curve that is on these regions alone,
        /// so that an edit can have taken it off its ring.
        is_claimed: bool,
    },
}

impl Idle {
    fn of(
        names: &RingNames,
        (sampled, outlines): (&[Sampled<'_>], &[Outline<'_>]),
        idle: &[usize],
        selected: &[Picked],
        resolution: ScopedExtrudeProfileResolution<'_>,
    ) -> Self {
        let is_ruled_out = rules_out(names, outlines, idle, selected, resolution.linear_tolerance);
        let picked = selected.iter().map(|picked| picked.region);
        let claim = names.claim(
            &curves_around(sampled, idle.iter().copied()),
            &curves_around(sampled, picked),
            resolution,
        );
        match claim {
            Claim::None if is_ruled_out => Self::RuledOut,
            Claim::Outline if is_ruled_out => Self::Claimed,
            _ => Self::BySides {
                is_claimed: claim == Claim::Outline,
            },
        }
    }
}

/// What the stored rings say about one side of a region.
struct Asked<'h> {
    length: f64,
    /// The regions that the side bounds.
    around: &'h [usize],
    /// `None` when a ring names the curve at a part that is not known.
    named: Option<Named>,
    /// Whether the rings give the area to this region and not across.
    is_one_sided: bool,
}

impl Asked<'_> {
    fn is_across(&self, region: usize, regions: &FastSet<usize>) -> bool {
        self.around
            .iter()
            .any(|other| *other != region && regions.contains(other))
    }
}

fn asked_sides<'h, 'k>(
    names: &NamedSides<'_>,
    outline: &Outline<'k>,
    holders: &'h HashMap<UseKey<'k>, Vec<usize>>,
    tolerance: f64,
) -> Vec<Asked<'h>> {
    let segments = outline.segments();
    let sides = outline.sides.iter().map(|side| {
        let on_left = side.has_on_left(&segments, tolerance);
        let beside = |left| names.beside(side.key.0, side.middle_parameter(), left);
        let named = on_left.and_then(beside);
        let across = on_left.and_then(|left| beside(!left));
        Asked {
            length: side.length(),
            around: &holders[&side.key],
            named,
            is_one_sided: (named, across) == (Some(Named::Here), Some(Named::Across)),
        }
    });
    sides.collect()
}

/// Whether the sides that `counts` holds for are more than half of `sides`.
fn is_half(sides: &[Asked<'_>], counts: impl Fn(&Asked<'_>) -> bool) -> bool {
    let counted = sides.iter().filter(|side| counts(side));
    let whole = sides.iter().map(|side| side.length).sum::<f64>();
    counted.map(|side| side.length).sum::<f64>() > 0.5 * whole
}

/// Whether the rings show at `side` that `region` is not picked: they name it
/// with the area across, where a region of `taken` lies, or they do not name it
/// and no region of `possible` lies across.
fn is_against(
    region: usize,
    side: &Asked<'_>,
    taken: &FastSet<usize>,
    possible: &FastSet<usize>,
) -> bool {
    match side.named {
        Some(Named::Across) => side.is_across(region, taken),
        Some(Named::Nowhere) => !side.is_across(region, possible),
        Some(Named::Here | Named::Later) | None => false,
    }
}

/// The regions of `idle` that the stored rings pick. `None` when they decide one
/// of these regions neither way.
///
/// First the regions go out that lack a side in the rings. A side of another
/// region counts for its pick when the rings name it with the area on the side of
/// the region. It counts against the pick when they name it with the area across
/// and a picked region lies there, or when they do not name it and no region that
/// can be picked lies across: rings around both regions omit it too. A region is
/// picked when more than half of its outline counts for the pick and no side
/// against it.
///
/// A region that no side counts for goes out when more than half of its outline
/// counts against the pick, where a side with the area across counts too when no
/// region that can be picked lies there. It also goes out when a curve that can
/// be later than the rings divides it from a region that is not picked: at the
/// pick the two were one area, or the rings would name the curve.
///
/// Rings that give the area to one side of a curve alone, with a picked region
/// on each side, contradict the pick.
fn picked_by_sides(
    (names, sides): (&RingNames, &NamedSides<'_>),
    outlines: &[Outline<'_>],
    idle: &[usize],
    shown: &[usize],
    tolerance: f64,
) -> Option<Vec<usize>> {
    let holders = holders_of_sides(outlines);
    let asked = idle
        .iter()
        .map(|region| {
            let sides = asked_sides(sides, &outlines[*region], &holders, tolerance);
            (*region, sides)
        })
        .collect::<FastMap<_, _>>();
    let lacks_side = |region: usize, possible: &FastSet<usize>| {
        lacks_a_side(names, outlines, &holders, region, possible, tolerance)
    };
    let is_for = |side: &Asked<'_>| side.named == Some(Named::Here);
    let mut taken = shown.iter().copied().collect::<FastSet<_>>();
    let mut possible = shown.iter().chain(idle).copied().collect::<FastSet<_>>();
    let mut left = idle.to_vec();
    take_out(&mut left, &mut possible, lacks_side);
    let is_named = |region: &usize| is_half(&asked[region], is_for);
    if idle
        .iter()
        .any(|region| !possible.contains(region) && is_named(region))
    {
        return None;
    }
    let mut picked = Vec::new();
    for region in &left {
        let sides = &asked[region];
        if sides.iter().any(is_for) {
            let mut sides = sides.iter();
            if !is_named(region) || sides.any(|side| is_against(*region, side, &taken, &possible)) {
                return None;
            }
            picked.push(*region);
        }
    }
    taken.extend(&picked);
    left.retain(|region| !taken.contains(region));
    take_out(&mut left, &mut possible, |region, possible| {
        let sides = &asked[&region];
        let is_divided_later = |side: &Asked<'_>| {
            side.named == Some(Named::Later)
                && side.around.iter().any(|other| *other != region)
                && !side.is_across(region, possible)
        };
        let counts_against = |side: &Asked<'_>| {
            is_against(region, side, &taken, possible)
                || (side.named == Some(Named::Across) && !side.is_across(region, possible))
        };
        lacks_side(region, possible)
            || is_half(sides, counts_against)
            || (sides.iter().all(|side| side.named.is_some()) && sides.iter().any(is_divided_later))
    });
    let contradicts = |region: &usize| {
        let mut sides = asked[region].iter();
        sides.any(|side| side.is_one_sided && side.is_across(*region, &taken))
    };
    (left.is_empty() && !picked.iter().any(contradicts)).then_some(picked)
}

/// The regions of `idle` that the stored rings most likely pick. A region that
/// lacks a side in the rings goes out. Of the others, a region is picked when a
/// side counts for its pick as in [`picked_by_sides`], and goes out when none
/// does. `None` when sides count for and against a region, and when the rings
/// contradict the pick as they do there.
fn likely_by_sides(
    (names, sides): (&RingNames, &NamedSides<'_>),
    outlines: &[Outline<'_>],
    idle: &[usize],
    shown: &[usize],
    tolerance: f64,
) -> Option<Vec<usize>> {
    let holders = holders_of_sides(outlines);
    let taken = shown.iter().copied().collect::<FastSet<_>>();
    let mut possible = shown.iter().chain(idle).copied().collect::<FastSet<_>>();
    let mut left = idle.to_vec();
    take_out(&mut left, &mut possible, |region, possible| {
        lacks_a_side(names, outlines, &holders, region, possible, tolerance)
    });
    let mut picked = Vec::new();
    for region in left {
        let asked = asked_sides(sides, &outlines[region], &holders, tolerance);
        if !asked.iter().any(|side| side.named == Some(Named::Here)) {
            continue;
        }
        let is_against = |side: &Asked<'_>| {
            is_against(region, side, &taken, &possible)
                || (side.is_one_sided && side.is_across(region, &taken))
        };
        if asked.iter().any(is_against) {
            return None;
        }
        picked.push(region);
    }
    Some(picked)
}

/// What the reading does with a region without work for the step that the
/// stored rings decide neither way.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::design::profile_select) enum Undecided {
    /// It states no profile.
    Refused,
    /// It takes the more likely case.
    Assumed,
}

/// The regions over which the step of an Extrude changes material.
pub(in crate::design::profile_select) struct ChangedRegions {
    pub(in crate::design::profile_select) profile: PlanarProfileRef,
    /// How many regions without work for the step the stored rings rule out.
    pub(in crate::design::profile_select) ruled_out: usize,
    /// How many regions without work for the step the stored rings run around.
    pub(in crate::design::profile_select) taken: usize,
    /// Whether a curve of a stored outline lies on a region that is ruled out and
    /// on no picked one. The profile holds only if an edit took it off its ring.
    pub(in crate::design::profile_select) is_claimed: bool,
    /// How the outline differs from the stored rings.
    pub(in crate::design::profile_select) edits: OutlineEdits,
}

impl ChangedRegions {
    /// Whether the names of the stored rings decide a region that shows nothing.
    pub(in crate::design::profile_select) fn uses_names(&self) -> bool {
        self.ruled_out > 0 || self.taken > 0
    }
}

pub(in crate::design::profile_select) fn changed_regions(
    sketch: &Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
    states: (i64, i64),
    travel: &ExtrudeTravel,
    rings: (Option<&RingNames>, Undecided),
) -> Result<Option<ChangedRegions>, CodecError> {
    let frame = PlaneFrame::of_sketch(sketch);
    let Some((change, before)) = Change::of_step(&frame, resolution, states, travel) else {
        return Ok(None);
    };
    let step = (&frame, &change, &*before);
    let without_arcs =
        EllipticalArcs::Outside.within(sketch, resolution.entities, resolution.profile_work);
    for arcs in [EllipticalArcs::Edges, without_arcs] {
        let shown = changed_regions_with(sketch, resolution, step, travel, rings, arcs)?;
        if shown.is_some() || arcs == without_arcs {
            return Ok(shown);
        }
    }
    Ok(None)
}

/// The changed regions of the arrangement that takes the elliptical arcs of the
/// Sketch as `arcs` states.
fn changed_regions_with(
    sketch: &Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
    (frame, change, before): (&PlaneFrame, &Change, &AsmHistoricalTopology),
    travel: &ExtrudeTravel,
    (names, undecided): (Option<&RingNames>, Undecided),
    arcs: EllipticalArcs,
) -> Result<Option<ChangedRegions>, CodecError> {
    let tolerance = resolution.linear_tolerance;
    let work = resolution.profile_work;
    let Some(regions) = atomic_regions_with(
        sketch,
        resolution.entities,
        arcs,
        tolerance,
        work,
        resolution.ctx,
    )?
    else {
        return Ok(None);
    };
    let sampled = refined_samples(sketch, resolution, (&regions[..], arcs));
    let curves = (resolution.entities, work);
    let Some(outlines) = outlines(&sampled, resolution.entities, work, tolerance) else {
        return Ok(None);
    };
    let read = (sampled.as_slice(), outlines.as_slice());
    let Some(Shown {
        changed: shown,
        idle,
        open,
    }) = shown_by(change, travel, read, tolerance)
    else {
        return Ok(None);
    };
    let mut selected = shown.iter().map(|picked| picked.region).collect::<Vec<_>>();
    let mut taken = 0;
    let mut is_claimed = false;
    if !idle.is_empty() {
        let Some(names) = names else {
            return Ok(None);
        };
        if undecided == Undecided::Assumed {
            let around = names.sides(resolution).and_then(|sides| {
                likely_by_sides((names, &sides), &outlines, &idle, &selected, tolerance)
            });
            let Some(around) = around else {
                return Ok(None);
            };
            taken = around.len();
            selected.extend(around);
            selected.sort_unstable();
            let out = idle.iter().filter(|region| !selected.contains(region));
            let claim = names.claim(
                &curves_around(&sampled, out.copied()),
                &curves_around(&sampled, selected.iter().copied()),
                resolution,
            );
            if claim != Claim::None {
                return Ok(None);
            }
        } else {
            let decided = Idle::of(names, read, &idle, &shown, resolution);
            if decided != Idle::RuledOut {
                let around = names.sides(resolution).and_then(|sides| {
                    picked_by_sides((names, &sides), &outlines, &idle, &selected, tolerance)
                });
                let Some(around) = around else {
                    return Ok(None);
                };
                is_claimed = around.is_empty();
                if is_claimed && decided == (Idle::BySides { is_claimed: false }) {
                    return Ok(None);
                }
                taken = around.len();
                selected.extend(around);
                selected.sort_unstable();
            }
        }
    }
    if selected.iter().any(|region| open.contains(region)) {
        return Ok(None);
    }
    let has_whole_holes = selected.iter().all(|region| {
        let sample = &sampled[*region];
        let holes = sample.region.holes.as_ref();
        holes.is_some_and(|holes| holes.is_empty() == sample.nested.is_empty())
    });
    if !has_whole_holes || !holds_corners(change, &sampled, &selected, curves, tolerance) {
        return Ok(None);
    }
    if travel.operation == DesignExtrudeOperation::Join
        && copies_another_body(
            (&State::new(frame, before, tolerance), change),
            &sampled,
            &shown,
            tolerance,
        )
    {
        return Ok(None);
    }
    let Some(ResolvedProfileSelection::Regions(regions)) =
        chosen_regions(&sampled, &selected, tolerance, work)
    else {
        return Ok(None);
    };
    let Some(ruled_out) = idle.len().checked_sub(taken) else {
        return Ok(None);
    };
    Ok(PlanarProfileRef::sketch_regions(sketch.id.clone(), regions)
        .ok()
        .map(|profile| ChangedRegions {
            profile,
            ruled_out,
            taken,
            is_claimed,
            edits: OutlineEdits::default(),
        }))
}

#[cfg(test)]
pub(in crate::design::profile_select) mod tests;
