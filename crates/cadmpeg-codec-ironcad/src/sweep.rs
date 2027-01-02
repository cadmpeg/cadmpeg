// SPDX-License-Identifier: Apache-2.0
//! The boundary that a stored sweep definition implies, and its comparison
//! with a kernel body (`ironcad.md` §6.3).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use cadmpeg_ir::index::records::TopologyRecords;
use cadmpeg_ir::numeric::planar::segment::{on_circle, PlanarSegment};
use cadmpeg_ir::scalar::PositiveLength;
use std::collections::HashMap;
use std::f64::consts::TAU;

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::design::regions::linear_form::Side as AxisSide;
use cadmpeg_ir::design::regions::nesting::Nesting;
use cadmpeg_ir::eval::decode::{curve_point, outer_refusal};
use cadmpeg_ir::eval::{
    finite_or_refusal, nurbs_surface_parameter_and_partials_near_point_cached,
    nurbs_surface_partials, NurbsSurfaceNearPointCache,
};
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::{BodyId, EdgeId, FaceId, VertexId};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::numeric::planar::rings::{loop_crosses_itself, loop_lies_inside, loops_cross};
use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};
use cadmpeg_ir::topology::{BodyKind, Edge, EdgeCarrier, Sense};
use cadmpeg_ir::transform::Transform;

/// The distance up to which a stored definition and the kernel body agree.
const AGREEMENT_MM: f64 = 1.0e-4;
/// The cosine from which two unit normals agree.
const PARALLEL: f64 = 1.0 - PARALLEL_SLACK;
const PARALLEL_SLACK: f64 = 1.0e-6;
/// The bulge of a semicircle.
const SEMICIRCLE: f64 = 0.5;
const SIMILARITY_TOLERANCE: f64 = 1.0e-9;
/// The angle up to which the arcs of a circle make one turn.
const TURN_SLACK: f64 = 1.0e-6;
/// The chords that stand for an arc where loops are nested.
const ARC_CHORDS: u32 = 16;
/// Profile segments, and circles, that are compared with each other and with
/// the faces of a body.
// resource-cap: MAX_PROFILE_SEGMENTS = 4
const MAX_PROFILE_SEGMENTS: usize = 4096;

/// The turn from which a revolution is a full one.
const FULL_TURN: f64 = TAU - FULL_TURN_SLACK;
const FULL_TURN_SLACK: f64 = 1.0e-12;

/// A profile swept along the axis of its frame or turned about its y axis.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Swept {
    pub(crate) profile: Profile,
    pub(crate) extent: Extent,
    /// The angle by which the sides of an extrusion lean to its material, away
    /// from the profile plane.
    pub(crate) draft: f64,
    /// The shape removes material from its part.
    pub(crate) removes: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Profile {
    /// Maps the profile plane, `z = 0`, into the feature frame.
    pub(crate) frame: Transform,
    pub(crate) curves: Vec<Curve>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Curve {
    Circle {
        center: [f64; 2],
        radius: f64,
        /// The circle bounds no region.
        construction: bool,
    },
    /// An unbounded line through two points that bounds no region.
    Construction {
        points: [[f64; 2]; 2],
    },
    Chain(Loop),
}

/// Segments of which each starts where the one before it ends.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Loop {
    pub(crate) segments: Vec<Segment>,
}

impl Loop {
    pub(crate) fn is_closed(&self) -> bool {
        match (self.segments.first(), self.segments.last()) {
            (Some(first), Some(last)) => apart(first.start, last.end) <= AGREEMENT_MM,
            _ => false,
        }
    }

    /// The circle that the arcs of a closed chain make in one turn.
    fn circle(&self) -> Option<([f64; 2], f64)> {
        let arcs: Vec<Arc> = self
            .segments
            .iter()
            .map(Segment::arc)
            .collect::<Option<_>>()?;
        let first = arcs.first()?;
        let turn: f64 = arcs.iter().map(|arc| arc.turn).sum();
        (arcs.iter().all(|arc| first.continues(arc))
            && cadmpeg_ir::scalar::is_full_turn(turn, TURN_SLACK))
        .then_some((first.center, first.radius))
    }

    /// The segments of a closed chain, with one segment for each run of them
    /// on one line or circle, as a kernel body has one edge there.
    fn joined_segments(&self) -> Vec<Segment> {
        let mut joined: Vec<Segment> = Vec::new();
        for segment in &self.segments {
            match joined.last_mut() {
                Some(last) => match last.joined(segment) {
                    Some(both) => *last = both,
                    None => joined.push(*segment),
                },
                None => joined.push(*segment),
            }
        }
        if let [first, .., last] = &mut joined[..] {
            if let Some(both) = last.joined(first) {
                *first = both;
                joined.pop();
            }
        }
        joined
    }
}

/// A line, or an arc whose `bulge` is its height over the length of its
/// chord, positive where the arc lies to the left of the chord.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Segment {
    pub(crate) start: [f64; 2],
    pub(crate) end: [f64; 2],
    pub(crate) bulge: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Arc {
    pub(crate) center: [f64; 2],
    pub(crate) radius: f64,
    /// The angle of the start.
    start: f64,
    /// The angle from the start to the end, positive when counterclockwise.
    turn: f64,
}

impl Arc {
    /// Whether `next` lies on the same circle and turns the same way.
    fn continues(&self, next: &Self) -> bool {
        apart(self.center, next.center) <= AGREEMENT_MM
            && (self.radius - next.radius).abs() <= AGREEMENT_MM
            && self.turn.signum() == next.turn.signum()
    }

    /// The angles of the ends in counterclockwise order.
    pub(crate) fn counterclockwise(&self) -> [f64; 2] {
        if self.turn < 0.0 {
            [self.start + self.turn, self.start]
        } else {
            [self.start, self.start + self.turn]
        }
    }
}

impl Segment {
    pub(crate) fn arc(&self) -> Option<Arc> {
        if self.bulge == 0.0 {
            return None;
        }
        let [dx, dy] = [self.end[0] - self.start[0], self.end[1] - self.start[1]];
        let half = dx.portable_hypot(dy) / 2.0;
        let height = 2.0 * half * self.bulge;
        let to_center = (height * height - half * half) / (2.0 * height);
        let [ux, uy] = [-dy / (2.0 * half), dx / (2.0 * half)];
        let center = [
            f64::midpoint(self.start[0], self.end[0]) + ux * to_center,
            f64::midpoint(self.start[1], self.end[1]) + uy * to_center,
        ];
        Some(Arc {
            center,
            radius: apart(center, self.start),
            start: (self.start[1] - center[1]).portable_atan2(self.start[0] - center[0]),
            turn: -4.0 * (2.0 * self.bulge).portable_atan(),
        })
    }

    /// This line and the line `next` from its end, with an arc of `radius` that
    /// is tangent to both in place of the corner. `None` where an arc or a
    /// straight corner has no such rounding, and where a line is too short.
    pub(crate) fn rounded(self, next: Self, radius: f64) -> Option<[Self; 3]> {
        let along = |segment: Self| {
            let length = apart(segment.start, segment.end);
            let [from, to] = [segment.start, segment.end];
            (
                length,
                [(to[0] - from[0]) / length, (to[1] - from[1]) / length],
            )
        };
        let ((before, a), (after, b)) = (along(self), along(next));
        let turn = a[0]
            .mul_add(b[1], -(a[1] * b[0]))
            .portable_atan2(a[0].mul_add(b[0], a[1] * b[1]));
        let setback = radius * (turn.abs() / 2.0).portable_tan();
        let fits = self.bulge == 0.0
            && next.bulge == 0.0
            && radius > 0.0
            && setback > 0.0
            && setback < before.min(after);
        let corner = self.end;
        let start = [corner[0] - setback * a[0], corner[1] - setback * a[1]];
        let end = [corner[0] + setback * b[0], corner[1] + setback * b[1]];
        fits.then_some([
            Self { end: start, ..self },
            Self {
                start,
                end,
                bulge: -(turn / 4.0).portable_tan() / 2.0,
            },
            Self { start: end, ..next },
        ])
    }

    /// The one segment that `self` and `next` make where both lie on the same
    /// line or circle.
    fn joined(&self, next: &Self) -> Option<Self> {
        let bulge = match (self.arc(), next.arc()) {
            (None, None) => {
                let (_, a) = self.at(1.0);
                let (_, b) = next.at(0.0);
                (a[0].mul_add(b[0], a[1] * b[1]) >= PARALLEL).then_some(0.0)
            }
            (Some(a), Some(b)) => {
                let turn = a.turn + b.turn;
                (a.continues(&b) && turn.abs() < TAU).then(|| -(turn / 4.0).portable_tan() / 2.0)
            }
            _ => None,
        }?;
        Some(Self {
            start: self.start,
            end: next.end,
            bulge,
        })
    }

    /// The line or arc of the segment. `None` for an arc with no radius.
    fn planar(&self) -> Option<PlanarSegment> {
        let point = |[u, v]: [f64; 2]| Point2::new(u, v);
        Some(match self.arc() {
            None => PlanarSegment::Line {
                start: point(self.start),
                end: point(self.end),
            },
            Some(arc) => PlanarSegment::Arc {
                center: point(arc.center),
                radius: PositiveLength::new(arc.radius)?,
                start_angle: arc.start,
                end_angle: arc.start + arc.turn,
            },
        })
    }

    /// The point at the share `t` of the segment and the unit normal to the
    /// right of the direction there.
    fn at(&self, t: f64) -> ([f64; 2], [f64; 2]) {
        if let Some(arc) = self.arc() {
            let angle = arc.turn.mul_add(t, arc.start);
            let point = on_circle(Point2::new(arc.center[0], arc.center[1]), arc.radius, angle);
            let (sin, cos) = angle.portable_sin_cos();
            let side = arc.turn.signum();
            return ([point.u, point.v], [side * cos, side * sin]);
        }
        let [dx, dy] = [self.end[0] - self.start[0], self.end[1] - self.start[1]];
        let length = dx.portable_hypot(dy);
        (
            [dx.mul_add(t, self.start[0]), dy.mul_add(t, self.start[1])],
            [dy / length, -dx / length],
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Extent {
    /// Along the profile normal, from `behind` the profile plane to `ahead`
    /// of it.
    Length { behind: End, ahead: End },
    /// A right-handed turn about the y axis of the profile, from its plane.
    Turn(f64),
}

/// An end of an extrusion.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum End {
    /// At a distance from the profile plane.
    At(f64),
    /// Past the material of the part. Only the kernel body states the distance.
    ThroughAll,
}

pub(crate) fn apart(a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - b[0]).portable_hypot(a[1] - b[1])
}

/// A point of a boundary face and the outward normal there.
#[derive(Debug, Clone, Copy)]
struct Sample {
    point: Point3,
    normal: Vector3,
}

/// Points of the faces, the edges, and the vertices of a sweep.
#[derive(Debug, Default)]
pub(crate) struct Boundary {
    faces: Vec<Vec<Sample>>,
    corners: Vec<Point3>,
    /// The middle of each arc edge.
    arc_middles: Vec<Point3>,
    rings: Vec<Ring>,
    /// A point of each end that goes through the part, and its normal.
    through: Vec<Sample>,
}

/// A circle that a profile circle or a turned profile point makes.
#[derive(Debug, Clone, Copy)]
struct Ring {
    center: Point3,
    axis: Vector3,
    radius: f64,
    /// A vertex of the body lies on the circle.
    has_vertex: bool,
}

impl Ring {
    fn holds(&self, point: Point3) -> bool {
        let from = point.vector_from(self.center);
        let height = from.dot(self.axis);
        let proj = self.axis.scale(height);
        let across = Vector3::new(from.x - proj.x, from.y - proj.y, from.z - proj.z).norm();
        height.portable_hypot(across - self.radius) <= AGREEMENT_MM
    }
}

/// One closed curve of the profile, with the side of its material.
#[derive(Clone)]
struct Outline {
    /// The lines and arcs of the curve.
    ring: Vec<PlanarSegment>,
    sides: Vec<Side>,
    /// The one circle that the sides make.
    circle: Option<([f64; 2], f64)>,
}

/// A segment of an outline.
#[derive(Clone, Copy)]
struct Side {
    /// The start, the middle, and the end, with the outward normals there.
    samples: [([f64; 2], [f64; 2]); 3],
    /// The size of the bulge.
    bulge: f64,
}

impl Outline {
    fn of(curve: &Curve) -> Option<Self> {
        let (center, radius) = match curve {
            Curve::Circle {
                center,
                radius,
                construction: false,
            } => (*center, *radius),
            Curve::Chain(chain) if chain.is_closed() => match chain.circle() {
                Some(circle) => circle,
                None => return Some(Self::closed(&chain.joined_segments())),
            },
            Curve::Circle { .. } | Curve::Chain(_) | Curve::Construction { .. } => return None,
        };
        let half = |start: f64, end: f64| Segment {
            start: [center[0] + start, center[1]],
            end: [center[0] + end, center[1]],
            bulge: -SEMICIRCLE,
        };
        Some(Self {
            circle: Some((center, radius)),
            ..Self::closed(&[half(radius, -radius), half(-radius, radius)])
        })
    }

    fn closed(segments: &[Segment]) -> Self {
        let polygon: Vec<[f64; 2]> = segments
            .iter()
            .flat_map(|segment| {
                let chords = if segment.bulge == 0.0 { 1 } else { ARC_CHORDS };
                (0..chords).map(move |at| segment.at(f64::from(at) / f64::from(chords)).0)
            })
            .collect();
        let about = segments.first().map_or(Point2::new(0.0, 0.0), |segment| {
            Point2::new(segment.start[0], segment.start[1])
        });
        let side = segments
            .iter()
            .map(|segment| {
                segment
                    .planar()
                    .map_or(f64::NAN, |segment| segment.doubled_area(about))
            })
            .sum::<f64>()
            .signum();
        Self {
            sides: segments
                .iter()
                .map(|segment| Side {
                    samples: [0.0, 0.5, 1.0].map(|t| {
                        let (point, [x, y]) = segment.at(t);
                        (point, [side * x, side * y])
                    }),
                    bulge: segment.bulge.abs(),
                })
                .collect(),
            circle: None,
            ring: segments.iter().filter_map(Segment::planar).collect(),
        }
    }

    /// The points where two segments meet. A circle has none.
    fn corners(&self) -> impl Iterator<Item = [f64; 2]> + '_ {
        let sides = self.sides.iter().filter(|_| self.circle.is_none());
        sides.map(|side| side.samples[0].0)
    }

    /// The middle of each arc. A circle has none.
    fn arc_middles(&self) -> impl Iterator<Item = [f64; 2]> + '_ {
        let sides = self.sides.iter().filter(|_| self.circle.is_none());
        sides
            .filter(|side| side.bulge != 0.0)
            .map(|side| side.samples[1].0)
    }

    /// The outline at `distance` from this one on the side of its material.
    /// `None` where two segments are not tangent, since the outlines then do
    /// not have the same points on their normals.
    fn inset(&self, distance: f64) -> Option<Self> {
        if distance == 0.0 {
            return Some(self.clone());
        }
        let after = self.sides.iter().cycle().skip(1);
        let tangent = self.sides.iter().zip(after).all(|(side, next)| {
            let ([.., (_, a)], [(_, b), ..]) = (side.samples, next.samples);
            a[0].mul_add(b[0], a[1] * b[1]) >= PARALLEL
        });
        tangent.then(|| Self {
            ring: self.ring.clone(),
            sides: self
                .sides
                .iter()
                .map(|side| Side {
                    samples: side.samples.map(|(point, normal)| {
                        let moved = [0, 1].map(|axis| point[axis] - distance * normal[axis]);
                        (moved, normal)
                    }),
                    ..*side
                })
                .collect(),
            circle: self
                .circle
                .map(|(center, radius)| (center, radius - distance)),
        })
    }
}

/// Whether an outline passes through itself or two outlines cross. A touch is
/// not a crossing.
fn any_cross(outlines: &[Outline]) -> bool {
    outlines.iter().enumerate().any(|(at, outline)| {
        loop_crosses_itself(&outline.ring, AGREEMENT_MM)
            || outlines[..at]
                .iter()
                .any(|other| loops_cross(&outline.ring, &other.ring, AGREEMENT_MM))
    })
}

impl Swept {
    /// The boundary of the solid that the sweep makes, in the feature frame.
    /// An end that goes through the part lies where the body of `solid` ends.
    ///
    /// A closed curve inside an odd number of the others bounds a hole. `None`
    /// where no closed curve bounds a region, where a segment has no length,
    /// where the profile has more than [`MAX_PROFILE_SEGMENTS`],
    /// where a turned profile crosses its axis or holds an arc of a half
    /// circle or more, which its two circles do not tell from the rest of the
    /// circle, and where a drafted profile has more than one curve or a corner,
    /// or has material behind its plane.
    pub(crate) fn boundary(
        &self,
        ctx: &DecodeContext<'_>,
        solid: &Topology,
    ) -> Result<Option<Boundary>, CodecError> {
        if self.segment_count() > MAX_PROFILE_SEGMENTS {
            return Ok(None);
        }
        // Each side is compared with each other one. A circle has two.
        let sides = u64_from_index(self.side_count());
        let pairs = sides
            .checked_mul(sides)
            .and_then(|square| square.checked_sub(sides))
            .ok_or_else(|| CodecError::malformed("IronCAD profile side pair count overflow"))?
            / 2;
        ctx.charge_entities(pairs, "IronCAD profile crossings")?;
        Ok(self.swept_boundary(solid))
    }

    /// The segments of the chains, and one for each other curve.
    fn segment_count(&self) -> usize {
        let segments = self.profile.curves.iter().map(|curve| match curve {
            Curve::Chain(chain) => chain.segments.len(),
            Curve::Circle { .. } | Curve::Construction { .. } => 1,
        });
        segments.sum()
    }

    fn side_count(&self) -> usize {
        let sides = self.profile.curves.iter().map(|curve| match curve {
            Curve::Chain(chain) => chain.segments.len(),
            Curve::Circle { .. } => 2,
            Curve::Construction { .. } => 0,
        });
        sides.sum()
    }

    fn swept_boundary(&self, solid: &Topology) -> Option<Boundary> {
        let chains = self.profile.curves.iter().filter_map(|curve| match curve {
            Curve::Chain(chain) => Some(chain),
            Curve::Circle { .. } | Curve::Construction { .. } => None,
        });
        let degenerate = chains
            .flat_map(|chain| &chain.segments)
            .any(|segment| apart(segment.start, segment.end) <= AGREEMENT_MM);
        let mut outlines: Vec<Outline> =
            self.profile.curves.iter().filter_map(Outline::of).collect();
        if degenerate || outlines.is_empty() || any_cross(&outlines) {
            return None;
        }
        let nesting = Nesting::new(outlines.len(), |outer, inner| {
            loop_lies_inside(&outlines[inner].ring, &outlines[outer].ring, AGREEMENT_MM)
        });
        let holes: Vec<bool> = (0..outlines.len())
            .map(|at| !nesting.around(at).len().is_multiple_of(2))
            .collect();
        for (outline, _) in outlines.iter_mut().zip(holes).filter(|(_, hole)| *hole) {
            for (_, normal) in outline.sides.iter_mut().flat_map(|side| &mut side.samples) {
                *normal = normal.map(|component| -component);
            }
        }
        let place = Place(self.profile.frame);
        match self.extent {
            Extent::Length { behind, ahead } => {
                let through = [behind, ahead].map(|end| end == End::ThroughAll);
                let [low, high] = if through.contains(&true) {
                    self.heights(solid)?
                } else {
                    [0.0; 2]
                };
                let level = |end, side: f64, reached| match end {
                    End::At(distance) => side * distance,
                    End::ThroughAll => reached,
                };
                let levels = [level(behind, -1.0, low), level(ahead, 1.0, high)];
                let drafted = self.draft != 0.0;
                if levels[1] - levels[0] <= AGREEMENT_MM
                    || (drafted && (levels[0] != 0.0 || outlines.len() != 1))
                {
                    return None;
                }
                let mut boundary = extruded(&outlines, levels, self.draft, place)?;
                for ((level, side), _) in levels
                    .into_iter()
                    .zip([-1.0, 1.0])
                    .zip(through)
                    .filter(|(_, through)| *through)
                {
                    let end = place.sample([0.0, 0.0, level], [0.0, 0.0, side])?;
                    boundary.through.push(end);
                }
                Some(boundary)
            }
            Extent::Turn(turn) => turned(&outlines, turn, place),
        }
    }

    /// The lowest and the highest vertex of `solid` over the profile plane.
    fn heights(&self, solid: &Topology) -> Option<[f64; 2]> {
        let [body] = &solid.bodies[..] else {
            return None;
        };
        let to_profile = self.profile.frame.try_inverse_affine().ok()?;
        let (placement, ..) = body_map(body.transform)?;
        let mut heights = placed_vertices(solid, placement)?
            .into_iter()
            .map(|point| Some(to_profile.apply_point(point)?.get().z));
        let first = heights.next()??;
        heights.try_fold([first; 2], |[low, high], height| {
            let height = height?;
            Some([low.min(height), high.max(height)])
        })
    }
}

/// The position of each vertex of `topology`, in the frame of its body.
fn vertex_points(topology: &Topology) -> HashMap<&VertexId, Point3> {
    let records = TopologyRecords::new(topology);
    topology
        .vertices
        .iter()
        .filter_map(|vertex| {
            Some((
                &vertex.id,
                records
                    .points(vertex.point.as_str())
                    .map(|point| point.position().get())?,
            ))
        })
        .collect()
}

/// The vertices of `topology`, all under `placement`.
fn placed_vertices(topology: &Topology, placement: Transform) -> Option<Vec<Point3>> {
    let points = vertex_points(topology);
    let vertices = topology.vertices.iter().map(|vertex| {
        let point = points.get(&vertex.id)?;
        Some(placement.apply_point(*point)?.get())
    });
    vertices.collect()
}

/// The middle of each edge of `topology` that has a curve, under `placement`.
fn edge_middles<'a>(
    ctx: &DecodeContext<'_>,
    topology: &'a Topology,
    placement: Transform,
) -> Result<HashMap<&'a EdgeId, Point3>, CodecError> {
    let records = TopologyRecords::new(topology);
    let mut middles = HashMap::new();
    for edge in &topology.edges {
        let EdgeCarrier::Bounded(curve, interval) = &edge.carrier else {
            continue;
        };
        let Some(geometry) = records.curves(curve.as_str()).map(|curve| &curve.geometry) else {
            continue;
        };
        let [start, end] = interval.endpoints();
        let point = curve_point(ctx, geometry, f64::midpoint(start, end));
        let point = finite_or_refusal(outer_refusal(point)?)?
            .and_then(|point| placement.apply_point(point.get()));
        middles.extend(point.map(|point| (&edge.id, point.get())));
    }
    Ok(middles)
}

#[derive(Clone, Copy)]
struct Place(Transform);

impl Place {
    fn point(self, [x, y, z]: [f64; 3]) -> Option<Point3> {
        Some(self.0.apply_point(Point3::new(x, y, z))?.get())
    }

    fn vector(self, [x, y, z]: [f64; 3]) -> Option<Vector3> {
        Some(self.0.apply_vector(Vector3::new(x, y, z))?.get())
    }

    fn sample(self, point: [f64; 3], normal: [f64; 3]) -> Option<Sample> {
        Some(Sample {
            point: self.point(point)?,
            normal: self.vector(normal)?,
        })
    }
}

/// The extrusion of `outlines` between two levels over the profile plane, whose
/// sides lean by `draft` to the material.
fn extruded(outlines: &[Outline], levels: [f64; 2], draft: f64, place: Place) -> Option<Boundary> {
    let mut boundary = Boundary::default();
    let (sin, cos) = draft.portable_sin_cos();
    let section = |level: f64| {
        let inset = level * draft.portable_tan();
        let outlines = outlines.iter().map(|outline| outline.inset(inset));
        Some((level, outlines.collect::<Option<Vec<_>>>()?))
    };
    let middle = f64::midpoint(levels[0], levels[1]);
    let sections = [section(levels[0])?, section(middle)?, section(levels[1])?];
    for (at, outline) in outlines.iter().enumerate() {
        for side in 0..outline.sides.len() {
            let samples = sections.iter().flat_map(|(level, outlines)| {
                outlines[at].sides[side].samples.map(|([x, y], [nx, ny])| {
                    place.sample([x, y, *level], [nx * cos, ny * cos, sin])
                })
            });
            boundary.faces.push(samples.collect::<Option<_>>()?);
        }
    }
    let [(low, first), _, (high, last)] = &sections;
    for (&z, outlines, normal) in [(low, first, -1.0), (high, last, 1.0)] {
        let cap = outlines
            .iter()
            .flat_map(|outline| outline.sides.iter().flat_map(|side| side.samples))
            .map(|([x, y], _)| place.sample([x, y, z], [0.0, 0.0, normal]));
        boundary.faces.push(cap.collect::<Option<_>>()?);
        for outline in outlines {
            for [x, y] in outline.corners() {
                boundary.corners.push(place.point([x, y, z])?);
            }
            for [x, y] in outline.arc_middles() {
                boundary.arc_middles.push(place.point([x, y, z])?);
            }
            if let Some(([x, y], radius)) = outline.circle {
                boundary.rings.push(Ring {
                    center: place.point([x, y, z])?,
                    axis: place.vector([0.0, 0.0, 1.0])?,
                    radius,
                    has_vertex: false,
                });
            }
        }
    }
    Some(boundary)
}

/// The revolution of `outlines` by `turn` about the y axis of the profile.
fn turned(outlines: &[Outline], turn: f64, place: Place) -> Option<Boundary> {
    let samples = || {
        outlines
            .iter()
            .flat_map(|outline| outline.sides.iter().flat_map(|side| side.samples))
    };
    let axis_side = AxisSide::of_values(samples().map(|([x, _], _)| x), AGREEMENT_MM);
    let sides = || outlines.iter().flat_map(|outline| &outline.sides);
    let ambiguous = outlines
        .iter()
        .filter(|outline| outline.circle.is_none())
        .any(|outline| outline.sides.iter().any(|side| side.bulge >= SEMICIRCLE));
    if axis_side == AxisSide::Both || turn <= 0.0 || ambiguous {
        return None;
    }
    let mut boundary = Boundary::default();
    let on_axis = |x: f64| x.abs() <= AGREEMENT_MM;
    let about = |[x, y]: [f64; 2], angle: f64| {
        let (sin, cos) = angle.portable_sin_cos();
        [x * cos, y, -x * sin]
    };
    let full = turn >= FULL_TURN;
    let angles = if full {
        [0.0, TAU / 3.0, 2.0 * TAU / 3.0]
    } else {
        [0.0, turn / 2.0, turn]
    };
    for side in sides() {
        let samples: Vec<Sample> = side
            .samples
            .iter()
            .filter(|(point, _)| !on_axis(point[0]))
            .flat_map(|&(point, normal)| {
                angles.map(|angle| place.sample(about(point, angle), about(normal, angle)))
            })
            .collect::<Option<_>>()?;
        if !samples.is_empty() {
            boundary.faces.push(samples);
        }
    }
    let corners = || outlines.iter().flat_map(Outline::corners);
    if full {
        for [x, y] in corners() {
            boundary.rings.push(Ring {
                center: place.point([0.0, y, 0.0])?,
                axis: place.vector([0.0, 1.0, 0.0])?,
                radius: x.abs(),
                has_vertex: !on_axis(x),
            });
        }
        return Some(boundary);
    }
    for corner in corners().filter(|[x, _]| !on_axis(*x)) {
        let middle = place.point(about(corner, turn / 2.0))?;
        boundary.arc_middles.push(middle);
    }
    // The profile moves to -z where it lies at a positive x.
    let ahead = if axis_side == AxisSide::Positive {
        1.0
    } else {
        -1.0
    };
    for (angle, side) in [(0.0, -ahead), (turn, ahead)] {
        let (sin, cos) = angle.portable_sin_cos();
        let normal = [-side * sin, 0.0, -side * cos];
        let cap = samples().map(|(point, _)| place.sample(about(point, angle), normal));
        boundary.faces.push(cap.collect::<Option<_>>()?);
        for corner in corners() {
            boundary.corners.push(place.point(about(corner, angle))?);
        }
        for middle in outlines.iter().flat_map(Outline::arc_middles) {
            let middle = place.point(about(middle, angle))?;
            boundary.arc_middles.push(middle);
        }
        for (center, radius) in outlines.iter().filter_map(|outline| outline.circle) {
            boundary.rings.push(Ring {
                center: place.point(about(center, angle))?,
                axis: place.vector(normal)?,
                radius,
                has_vertex: false,
            });
        }
    }
    Some(boundary)
}

/// Unwraps proper-rigid [`SolvedSurfaceGeometry::Transformed`] wrappers to a
/// [`NurbsSurface`] carrier and its composed placement and inverse.
fn nurbs_target(
    mut surface: &SolvedSurfaceGeometry,
) -> Option<(&NurbsSurface, Transform, Transform)> {
    let mut placement = Transform::identity();
    while let SolvedSurfaceGeometry::Transformed(placed) = surface {
        if !placed.transform().is_proper_rigid() {
            return None;
        }
        placement = placement.compose(*placed.transform()).ok()?;
        surface = placed.basis();
    }
    match surface {
        SolvedSurfaceGeometry::Nurbs(nurbs) => {
            let inverse = placement.try_inverse_affine().ok()?;
            Some((nurbs, placement, inverse))
        }
        _ => None,
    }
}

/// Evaluates the distance from `point` to a [`NurbsSurface`] carrier and its
/// oriented unit normal there via a reusable near-point cache.
fn nurbs_at(
    ctx: &DecodeContext<'_>,
    cache: &mut NurbsSurfaceNearPointCache<'_>,
    surface: &NurbsSurface,
    point: Point3,
) -> Result<Option<(f64, UnitVector3)>, CodecError> {
    let found = nurbs_surface_parameter_and_partials_near_point_cached(ctx, cache, point, None)?;
    let Some((uv, foot, partials)) = found else {
        return Ok(None);
    };
    let distance = point.distance(foot.get());
    if !distance.is_finite() {
        return Ok(None);
    }
    let [du, dv] = match partials {
        Some(partials) => partials,
        None => match finite_or_refusal(outer_refusal(nurbs_surface_partials(
            ctx, surface, uv.u, uv.v, None,
        ))?)? {
            Some(partials) => [partials.du, partials.dv],
            None => return Ok(None),
        },
    };
    let Some(normal) = UnitVector3::normalized(du.get().cross(dv.get())) else {
        return Ok(None);
    };
    let normal = if surface.normal_reversed() {
        normal.negated()
    } else {
        normal
    };
    Ok(Some((distance, normal)))
}

/// Reusable near-point state for a [`NurbsSurface`] carrier and its composed
/// proper-rigid wrapper transforms.
struct NurbsCarrier<'a> {
    cache: NurbsSurfaceNearPointCache<'a>,
    surface: &'a NurbsSurface,
    placement: Transform,
    inverse: Transform,
}

/// A kernel face with the map from its carrier to millimetres.
#[derive(Clone, Copy)]
struct KernelFace<'a> {
    surface: &'a SolvedSurfaceGeometry,
    reversed: bool,
    placement: Transform,
    inverse: Transform,
    scale: f64,
}

impl<'a> KernelFace<'a> {
    fn nurbs_cache(&self) -> Option<NurbsCarrier<'a>> {
        let (surface, placement, inverse) = nurbs_target(self.surface)?;
        Some(NurbsCarrier {
            cache: NurbsSurfaceNearPointCache::new(surface),
            surface,
            placement,
            inverse,
        })
    }

    /// The distance of `point` from the carrier, and the outward normal there.
    fn at(
        &self,
        ctx: &DecodeContext<'_>,
        point: Point3,
        nurbs: Option<&mut NurbsCarrier<'a>>,
    ) -> Result<Option<(f64, Vector3)>, CodecError> {
        let Some(local) = self.inverse.apply_point(point).map(FinitePoint3::get) else {
            return Ok(None);
        };
        let (distance, normal) = match self
            .surface
            .signed_distance(local)
            .zip(self.surface.normal_at(local))
        {
            Some(pair) => pair,
            None => match nurbs {
                Some(carrier) => {
                    let Some(inner) = carrier.inverse.apply_point(local).map(FinitePoint3::get)
                    else {
                        return Ok(None);
                    };
                    let Some((distance, normal)) =
                        nurbs_at(ctx, &mut carrier.cache, carrier.surface, inner)?
                    else {
                        return Ok(None);
                    };
                    let Some(normal) = carrier.placement.apply_unit_normal(normal) else {
                        return Ok(None);
                    };
                    (distance, normal)
                }
                None => return Ok(None),
            },
        };
        let Some(normal) = self.placement.apply_unit_normal(normal) else {
            return Ok(None);
        };
        let side = if self.reversed { -1.0 } else { 1.0 };
        Ok(Some((distance * self.scale, normal.as_raw().scale(side))))
    }

    /// Whether the carrier holds each sample with its normal, or with the
    /// opposite normal where `opposed`.
    fn holds(
        &self,
        ctx: &DecodeContext<'_>,
        samples: &[Sample],
        opposed: bool,
    ) -> Result<bool, CodecError> {
        if samples.is_empty() {
            return Ok(false);
        }
        let side = if opposed { -1.0 } else { 1.0 };
        let mut cache = self.nurbs_cache();
        for sample in samples {
            let Some((distance, normal)) = self.at(ctx, sample.point, cache.as_mut())? else {
                return Ok(false);
            };
            if distance.abs() > AGREEMENT_MM || side * normal.dot(sample.normal) < PARALLEL {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Whether the matched face fixes position in more than one direction.
    /// For a NURBS carrier (which may be a flat loft side), require two
    /// matched samples whose normals are not parallel.
    fn is_curved(&self, samples: &[Sample]) -> bool {
        match self.surface {
            SolvedSurfaceGeometry::Plane(_) => false,
            SolvedSurfaceGeometry::Nurbs(_) | SolvedSurfaceGeometry::Transformed(_) => {
                if let Some((first, rest)) = samples.split_first() {
                    rest.iter()
                        .any(|sample| first.normal.dot(sample.normal).abs() < PARALLEL)
                } else {
                    false
                }
            }
            _ => true,
        }
    }
}

/// The faces of `topology`, each with its body and its carrier.
fn kernel_faces(topology: &Topology) -> Vec<(&FaceId, &BodyId, Option<KernelFace<'_>>)> {
    let owners = topology.body_owners();
    let records = TopologyRecords::new(topology);
    let maps: HashMap<_, _> = topology
        .bodies
        .iter()
        .map(|body| (&body.id, body_map(body.transform)))
        .collect();
    let faces = topology.faces.iter().filter_map(|face| {
        let body = owners.of_face(face)?;
        let carrier = records
            .surfaces(face.surface.as_str())
            .map(|surface| &surface.geometry)
            .and_then(|geometry| match geometry {
                SurfaceGeometry::Solved(surface) => Some(surface),
                SurfaceGeometry::Procedural { cache, .. } => cache.as_ref(),
            });
        let map = maps.get(body).copied().flatten();
        let kernel = carrier
            .zip(map)
            .map(|(surface, (placement, inverse, scale))| KernelFace {
                surface,
                reversed: face.sense == Sense::Reversed,
                placement,
                inverse,
                scale,
            });
        Some((&face.id, body, kernel))
    });
    faces.collect()
}

/// The edges of each face of `topology`.
fn face_edges(topology: &Topology) -> HashMap<&FaceId, Vec<&Edge>> {
    let records = TopologyRecords::new(topology);
    let mut of: HashMap<_, Vec<_>> = HashMap::new();
    for coedge in &topology.coedges {
        if let Some((face, edge)) = records
            .loops(coedge.owner_loop.as_str())
            .map(|ring| &ring.face)
            .zip(records.edges(coedge.edge.as_str()))
        {
            of.entry(face).or_default().push(edge);
        }
    }
    of
}

/// The faces and the vertices of each body of a topology.
pub(crate) struct BodyFaces<'a> {
    faces: HashMap<&'a BodyId, Vec<Option<KernelFace<'a>>>>,
    vertices: HashMap<&'a BodyId, Vec<Point3>>,
}

impl<'a> BodyFaces<'a> {
    pub(crate) fn new(topology: &'a Topology) -> Self {
        let edges = face_edges(topology);
        let points = vertex_points(topology);
        let mut faces: HashMap<_, Vec<_>> = HashMap::new();
        let mut vertices: HashMap<_, Vec<_>> = HashMap::new();
        for (id, body, kernel) in kernel_faces(topology) {
            faces.entry(body).or_default().push(kernel);
            let Some(kernel) = kernel else {
                continue;
            };
            let ends = edges.get(id).into_iter().flatten();
            vertices.entry(body).or_default().extend(
                ends.filter_map(|edge| edge.ends.as_ref())
                    .flat_map(|ends| [&ends.start, &ends.end])
                    .filter_map(|vertex| kernel.placement.apply_point(*points.get(vertex)?))
                    .map(FinitePoint3::get),
            );
        }
        Self { faces, vertices }
    }

    fn of(&self, bodies: &[BodyId]) -> Vec<Option<KernelFace<'a>>> {
        bodies
            .iter()
            .filter_map(|body| self.faces.get(body))
            .flatten()
            .copied()
            .collect()
    }
}

fn body_map(placement: Option<Transform>) -> Option<(Transform, Transform, f64)> {
    let placement = placement.unwrap_or_default();
    let scale = placement.similarity(SIMILARITY_TOLERANCE)?.scale.get();
    Some((placement, placement.try_inverse_affine().ok()?, scale))
}

impl Boundary {
    /// Whether the one body of `topology` is the solid that this boundary
    /// bounds: each face lies on a face of the boundary with the same outward
    /// normals and the reverse, and the vertices and the arcs are the same.
    pub(crate) fn bounds(
        &self,
        ctx: &DecodeContext<'_>,
        topology: &Topology,
    ) -> Result<bool, CodecError> {
        let [body] = &topology.bodies[..] else {
            return Ok(false);
        };
        let Some((placement, ..)) = body_map(body.transform) else {
            return Ok(false);
        };
        if body.kind != BodyKind::Solid
            || !self.covers(
                ctx,
                &BodyFaces::new(topology),
                std::slice::from_ref(&body.id),
            )?
        {
            return Ok(false);
        }
        let Some(vertices) = placed_vertices(topology, placement) else {
            return Ok(false);
        };
        let near = |a: Point3, b: Point3| a.distance(b) <= AGREEMENT_MM;
        let same_vertices = vertices.iter().all(|vertex| {
            self.corners.iter().any(|corner| near(*corner, *vertex))
                || self.rings.iter().any(|ring| ring.holds(*vertex))
        }) && self
            .corners
            .iter()
            .all(|corner| vertices.iter().any(|vertex| near(*corner, *vertex)))
            && self
                .rings
                .iter()
                .filter(|ring| ring.has_vertex)
                .all(|ring| vertices.iter().any(|vertex| ring.holds(*vertex)));
        if !same_vertices {
            return Ok(false);
        }
        if self.arc_middles.is_empty() {
            return Ok(true);
        }
        let middles = edge_middles(ctx, topology, placement)?;
        Ok(self
            .arc_middles
            .iter()
            .all(|middle| middles.values().any(|point| near(*point, *middle))))
    }

    /// The faces of the one body of `solid`, by points of their edges.
    pub(crate) fn of_solid(
        ctx: &DecodeContext<'_>,
        solid: &Topology,
    ) -> Result<Option<Self>, CodecError> {
        let [body] = &solid.bodies[..] else {
            return Ok(None);
        };
        let Some((placement, ..)) = body_map(body.transform) else {
            return Ok(None);
        };
        if body.kind != BodyKind::Solid {
            return Ok(None);
        }
        let middles = edge_middles(ctx, solid, placement)?;
        let points = vertex_points(solid);
        let edges = face_edges(solid);
        let mut faces = Vec::new();
        for (id, _, kernel) in kernel_faces(solid) {
            let Some(kernel) = kernel else {
                continue;
            };
            let ends = |edge: &Edge| {
                let ends = edge.ends.as_ref()?;
                Some(placement.apply_point(*points.get(&ends.start)?)?.get())
            };
            let mut cache = kernel.nurbs_cache();
            let mut samples = Vec::new();
            for point in edges
                .get(id)
                .into_iter()
                .flatten()
                .flat_map(|edge| [ends(edge), middles.get(&edge.id).copied()])
                .flatten()
            {
                if let Some((_, normal)) = kernel.at(ctx, point, cache.as_mut())? {
                    samples.push(Sample { point, normal });
                }
            }
            if !samples.is_empty() {
                faces.push(samples);
            }
        }
        Ok(Some(Self {
            faces,
            ..Self::default()
        }))
    }

    /// Whether each end that goes through the part lies past all vertices of
    /// `bodies`.
    pub(crate) fn goes_through(&self, faces: &BodyFaces<'_>, bodies: &[BodyId]) -> bool {
        let vertices = || {
            let vertices = bodies.iter().filter_map(|body| faces.vertices.get(body));
            vertices.flatten()
        };
        self.through.is_empty()
            || (vertices().next().is_some()
                && self.through.iter().all(|end| {
                    vertices()
                        .all(|vertex| vertex.vector_from(end.point).dot(end.normal) <= AGREEMENT_MM)
                }))
    }

    /// Whether each face of `bodies` lies on a face of this boundary, and the
    /// reverse.
    pub(crate) fn covers(
        &self,
        ctx: &DecodeContext<'_>,
        faces: &BodyFaces<'_>,
        bodies: &[BodyId],
    ) -> Result<bool, CodecError> {
        let kernel = faces.of(bodies);
        if kernel.is_empty() {
            return Ok(false);
        }
        for face in &kernel {
            let Some(face) = face else {
                return Ok(false);
            };
            let mut matched = false;
            for samples in &self.faces {
                if face.holds(ctx, samples, false)? {
                    matched = true;
                    break;
                }
            }
            if !matched {
                return Ok(false);
            }
        }
        for samples in &self.faces {
            let mut matched = false;
            for face in kernel.iter().flatten() {
                if face.holds(ctx, samples, false)? {
                    matched = true;
                    break;
                }
            }
            if !matched {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// This boundary under a rigid `placement`.
    pub(crate) fn placed(&self, placement: Transform) -> Option<Self> {
        let place = Place(placement);
        let point = |point: &Point3| place.point([point.x, point.y, point.z]);
        let vector = |vector: Vector3| place.vector([vector.x, vector.y, vector.z]);
        let placed = |samples: &Vec<Sample>| {
            let samples = samples.iter().map(|sample| {
                Some(Sample {
                    point: point(&sample.point)?,
                    normal: vector(sample.normal)?,
                })
            });
            samples.collect::<Option<Vec<_>>>()
        };
        (placement.rigid_deviation() <= SIMILARITY_TOLERANCE).then_some(())?;
        Some(Self {
            faces: self.faces.iter().map(placed).collect::<Option<_>>()?,
            through: placed(&self.through)?,
            corners: self.corners.iter().map(point).collect::<Option<_>>()?,
            arc_middles: self.arc_middles.iter().map(point).collect::<Option<_>>()?,
            rings: self
                .rings
                .iter()
                .map(|ring| {
                    Some(Ring {
                        center: point(&ring.center)?,
                        axis: vector(ring.axis)?,
                        ..*ring
                    })
                })
                .collect::<Option<_>>()?,
        })
    }

    /// Whether faces of `bodies` that hold the position of this solid in two
    /// directions or more lie on its faces: with its outward normals, or with
    /// the opposite ones where it `removes` material.
    pub(crate) fn meets(
        &self,
        ctx: &DecodeContext<'_>,
        faces: &BodyFaces<'_>,
        bodies: &[BodyId],
        removes: bool,
    ) -> Result<bool, CodecError> {
        let mut flat: Option<Vector3> = None;
        for face in faces.of(bodies).iter().flatten() {
            for samples in &self.faces {
                if !face.holds(ctx, samples, removes)? {
                    continue;
                }
                let Some(normal) = samples.first().map(|sample| sample.normal) else {
                    continue;
                };
                if face.is_curved(samples)
                    || flat.is_some_and(|flat| flat.dot(normal).abs() < PARALLEL)
                {
                    return Ok(true);
                }
                flat = Some(normal);
            }
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests;
