// SPDX-License-Identifier: Apache-2.0
//! The boundary that a stored sweep definition implies, and its comparison
//! with a kernel body (`ironcad.md` §6.3).

use std::collections::HashMap;
use std::f64::consts::TAU;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::eval::decode::{curve_point, outer_refusal};
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{BodyKind, EdgeCarrier, Sense};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::FinitePoint3;

/// The distance up to which a stored definition and the kernel body agree.
const AGREEMENT_MM: f64 = 1.0e-4;
/// The cosine from which two unit normals agree.
const PARALLEL: f64 = 1.0 - PARALLEL_SLACK;
const PARALLEL_SLACK: f64 = 1.0e-6;
/// The bulge of a semicircle.
const SEMICIRCLE: f64 = 0.5;
const SIMILARITY_TOLERANCE: f64 = 1.0e-9;
/// The chords that stand for an arc where loops are nested.
const ARC_CHORDS: u32 = 16;
/// Profile segments, and circles, that are compared with each other and with
/// the faces of a body.
// resource-cap: MAX_PROFILE_SEGMENTS = 4
const MAX_PROFILE_SEGMENTS: usize = 4096;

/// A profile swept along the axis of its frame or turned about its y axis.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Swept {
    pub(crate) profile: Profile,
    pub(crate) extent: Extent,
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

    /// The segments of a closed chain, with one segment for each run of them
    /// on one line or circle, as a kernel body has one edge there.
    fn joined_segments(&self) -> Vec<Segment> {
        let mut joined: Vec<Segment> = Vec::with_capacity(self.segments.len());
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
                (apart(a.center, b.center) <= AGREEMENT_MM
                    && (a.radius - b.radius).abs() <= AGREEMENT_MM
                    && a.turn.signum() == b.turn.signum()
                    && turn.abs() < TAU)
                    .then(|| -(turn / 4.0).portable_tan() / 2.0)
            }
            _ => None,
        }?;
        Some(Self {
            start: self.start,
            end: next.end,
            bulge,
        })
    }

    /// The point at the share `t` of the segment and the unit normal to the
    /// right of the direction there.
    fn at(&self, t: f64) -> ([f64; 2], [f64; 2]) {
        if let Some(arc) = self.arc() {
            let (sin, cos) = arc.turn.mul_add(t, arc.start).portable_sin_cos();
            let side = arc.turn.signum();
            return (
                [
                    arc.radius.mul_add(cos, arc.center[0]),
                    arc.radius.mul_add(sin, arc.center[1]),
                ],
                [side * cos, side * sin],
            );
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
    Length { behind: f64, ahead: f64 },
    /// A full turn about the y axis of the profile.
    FullTurn,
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
        let across = (from - self.axis.scale(height)).norm();
        height.portable_hypot(across - self.radius) <= AGREEMENT_MM
    }
}

/// One closed curve of the profile, with the side of its material.
struct Outline {
    /// Points of the curve, for the nesting of the loops.
    polygon: Vec<[f64; 2]>,
    /// Points and outward normals of each segment.
    segments: Vec<[([f64; 2], [f64; 2]); 3]>,
    circle: Option<([f64; 2], f64)>,
    corners: Vec<[f64; 2]>,
    arc_middles: Vec<[f64; 2]>,
    largest_bulge: f64,
}

impl Outline {
    fn of(curve: &Curve) -> Option<Self> {
        match curve {
            Curve::Circle { center, radius } => {
                let half = |start: f64, end: f64| Segment {
                    start: [center[0] + start, center[1]],
                    end: [center[0] + end, center[1]],
                    bulge: -SEMICIRCLE,
                };
                let halves = [half(*radius, -radius), half(-radius, *radius)];
                Some(Self {
                    circle: Some((*center, *radius)),
                    corners: Vec::new(),
                    arc_middles: Vec::new(),
                    largest_bulge: 0.0,
                    ..Self::closed(&halves)
                })
            }
            Curve::Chain(chain) if chain.is_closed() => {
                Some(Self::closed(&chain.joined_segments()))
            }
            Curve::Chain(_) | Curve::Construction { .. } => None,
        }
    }

    fn closed(segments: &[Segment]) -> Self {
        let polygon: Vec<[f64; 2]> = segments
            .iter()
            .flat_map(|segment| {
                let chords = if segment.bulge == 0.0 { 1 } else { ARC_CHORDS };
                (0..chords).map(move |at| segment.at(f64::from(at) / f64::from(chords)).0)
            })
            .collect();
        let area: f64 = polygon
            .iter()
            .zip(polygon.iter().cycle().skip(1))
            .map(|(a, b)| a[0].mul_add(b[1], -(b[0] * a[1])))
            .sum();
        let side = area.signum();
        Self {
            segments: segments
                .iter()
                .map(|segment| {
                    [0.0, 0.5, 1.0].map(|t| {
                        let (point, [x, y]) = segment.at(t);
                        (point, [side * x, side * y])
                    })
                })
                .collect(),
            circle: None,
            corners: segments.iter().map(|segment| segment.start).collect(),
            arc_middles: segments
                .iter()
                .filter(|segment| segment.bulge != 0.0)
                .map(|segment| segment.at(0.5).0)
                .collect(),
            largest_bulge: segments
                .iter()
                .fold(0.0, |largest, segment| segment.bulge.abs().max(largest)),
            polygon,
        }
    }

    fn encloses(&self, [x, y]: [f64; 2]) -> bool {
        let sides = self.polygon.iter().zip(self.polygon.iter().cycle().skip(1));
        sides
            .filter(|(a, b)| (a[1] > y) != (b[1] > y))
            .filter(|(a, b)| x < (b[0] - a[0]) * (y - a[1]) / (b[1] - a[1]) + a[0])
            .count()
            % 2
            == 1
    }
}

impl Swept {
    /// The boundary of the solid that the sweep makes, in the feature frame.
    ///
    /// A closed curve inside an odd number of the others bounds a hole. `None`
    /// where no closed curve bounds a region, where a segment has no length,
    /// where the profile has more than [`MAX_PROFILE_SEGMENTS`],
    /// and where a turned profile crosses its axis or holds an arc of a half
    /// circle or more, which its two circles do not tell from the rest of the
    /// circle.
    pub(crate) fn boundary(&self) -> Option<Boundary> {
        let segments = self.profile.curves.iter().map(|curve| match curve {
            Curve::Chain(chain) => chain.segments.len(),
            Curve::Circle { .. } | Curve::Construction { .. } => 1,
        });
        if segments.sum::<usize>() > MAX_PROFILE_SEGMENTS {
            return None;
        }
        let chains = self.profile.curves.iter().filter_map(|curve| match curve {
            Curve::Chain(chain) => Some(chain),
            Curve::Circle { .. } | Curve::Construction { .. } => None,
        });
        let degenerate = chains
            .flat_map(|chain| &chain.segments)
            .any(|segment| apart(segment.start, segment.end) <= AGREEMENT_MM);
        let mut outlines: Vec<Outline> =
            self.profile.curves.iter().filter_map(Outline::of).collect();
        if degenerate || outlines.is_empty() {
            return None;
        }
        let holes: Vec<bool> = (0..outlines.len())
            .map(|at| {
                let inside = outlines[at].polygon[0];
                let around = outlines
                    .iter()
                    .enumerate()
                    .filter(|(other, outline)| *other != at && outline.encloses(inside));
                around.count() % 2 == 1
            })
            .collect();
        for (outline, _) in outlines.iter_mut().zip(holes).filter(|(_, hole)| *hole) {
            for (_, normal) in outline.segments.iter_mut().flatten() {
                *normal = normal.map(|component| -component);
            }
        }
        let place = Place(self.profile.frame);
        match self.extent {
            Extent::Length { behind, ahead } => {
                (behind + ahead > AGREEMENT_MM).then_some(())?;
                extruded(&outlines, [-behind, ahead], place)
            }
            Extent::FullTurn => turned(&outlines, place),
        }
    }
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

fn extruded(outlines: &[Outline], levels: [f64; 2], place: Place) -> Option<Boundary> {
    let mut boundary = Boundary::default();
    let middle = f64::midpoint(levels[0], levels[1]);
    for segment in outlines.iter().flat_map(|outline| &outline.segments) {
        let samples = segment.iter().flat_map(|&([x, y], [nx, ny])| {
            [levels[0], middle, levels[1]].map(|z| place.sample([x, y, z], [nx, ny, 0.0]))
        });
        boundary.faces.push(samples.collect::<Option<_>>()?);
    }
    for (z, normal) in [(levels[0], -1.0), (levels[1], 1.0)] {
        let cap = outlines
            .iter()
            .flat_map(|outline| outline.segments.iter().flatten())
            .map(|&([x, y], _)| place.sample([x, y, z], [0.0, 0.0, normal]));
        boundary.faces.push(cap.collect::<Option<_>>()?);
        for outline in outlines {
            for &[x, y] in &outline.corners {
                boundary.corners.push(place.point([x, y, z])?);
            }
            for &[x, y] in &outline.arc_middles {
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

fn turned(outlines: &[Outline], place: Place) -> Option<Boundary> {
    let points = || {
        outlines
            .iter()
            .flat_map(|outline| outline.segments.iter().flatten())
            .map(|&([x, _], _)| x)
    };
    let crosses = points().any(|x| x > AGREEMENT_MM) && points().any(|x| x < -AGREEMENT_MM);
    let ambiguous = outlines
        .iter()
        .any(|outline| outline.largest_bulge >= SEMICIRCLE);
    if crosses || ambiguous {
        return None;
    }
    let mut boundary = Boundary::default();
    let on_axis = |x: f64| x.abs() <= AGREEMENT_MM;
    for segment in outlines.iter().flat_map(|outline| &outline.segments) {
        if segment.iter().all(|&([x, _], _)| on_axis(x)) {
            continue;
        }
        let samples =
            segment
                .iter()
                .filter(|&&([x, _], _)| !on_axis(x))
                .flat_map(|&([x, y], [nx, ny])| {
                    [0.0, TAU / 3.0, 2.0 * TAU / 3.0].map(|turn: f64| {
                        let (sin, cos) = turn.portable_sin_cos();
                        place.sample([x * cos, y, x * sin], [nx * cos, ny, nx * sin])
                    })
                });
        boundary.faces.push(samples.collect::<Option<_>>()?);
    }
    for &[x, y] in outlines.iter().flat_map(|outline| &outline.corners) {
        boundary.rings.push(Ring {
            center: place.point([0.0, y, 0.0])?,
            axis: place.vector([0.0, 1.0, 0.0])?,
            radius: x.abs(),
            has_vertex: !on_axis(x),
        });
    }
    Some(boundary)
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

impl KernelFace<'_> {
    /// Whether the carrier holds each sample with its normal, or with the
    /// opposite normal where `opposed`.
    fn holds(&self, samples: &[Sample], opposed: bool) -> bool {
        let side = if self.reversed == opposed { 1.0 } else { -1.0 };
        samples.iter().all(|sample| {
            let Some(local) = self.inverse.apply_point(sample.point) else {
                return false;
            };
            let distance = self.surface.signed_distance(local.get());
            let normal = self
                .surface
                .normal_at(local.get())
                .and_then(|normal| self.placement.apply_unit_normal(normal));
            match (distance, normal) {
                (Some(distance), Some(normal)) => {
                    (distance * self.scale).abs() <= AGREEMENT_MM
                        && side * normal.as_raw().dot(sample.normal) >= PARALLEL
                }
                _ => false,
            }
        })
    }

    fn is_flat(&self) -> bool {
        matches!(self.surface, SolvedSurfaceGeometry::Plane(_))
    }
}

/// The faces of each body of a topology.
pub(crate) struct BodyFaces<'a>(HashMap<&'a BodyId, Vec<Option<KernelFace<'a>>>>);

impl<'a> BodyFaces<'a> {
    pub(crate) fn new(topology: &'a Topology) -> Self {
        let regions: HashMap<_, _> = topology
            .regions
            .iter()
            .map(|region| (&region.id, &region.body))
            .collect();
        let shells: HashMap<_, _> = topology
            .shells
            .iter()
            .filter_map(|shell| Some((&shell.id, *regions.get(&shell.region)?)))
            .collect();
        let surfaces: HashMap<_, _> = topology
            .surfaces
            .iter()
            .map(|surface| (&surface.id, &surface.geometry))
            .collect();
        let maps: HashMap<_, _> = topology
            .bodies
            .iter()
            .map(|body| (&body.id, body_map(body.transform)))
            .collect();
        let mut faces: HashMap<_, Vec<_>> = HashMap::new();
        for face in &topology.faces {
            let Some(&body) = shells.get(&face.shell) else {
                continue;
            };
            let carrier = surfaces
                .get(&face.surface)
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
            faces.entry(body).or_default().push(kernel);
        }
        Self(faces)
    }

    fn of(&self, bodies: &[BodyId]) -> Vec<Option<KernelFace<'a>>> {
        bodies
            .iter()
            .filter_map(|body| self.0.get(body))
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
            || !self.covers(&BodyFaces::new(topology), std::slice::from_ref(&body.id))
        {
            return Ok(false);
        }
        let points: HashMap<_, _> = topology
            .points
            .iter()
            .map(|point| (&point.id, point.position()))
            .collect();
        let vertices: Option<Vec<Point3>> = topology
            .vertices
            .iter()
            .map(|vertex| {
                let point = points.get(&vertex.point)?;
                Some(placement.apply_point(point.get())?.get())
            })
            .collect();
        let Some(vertices) = vertices else {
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
        let curves: HashMap<_, _> = topology
            .curves
            .iter()
            .map(|curve| (&curve.id, &curve.geometry))
            .collect();
        let mut middles = Vec::new();
        for edge in &topology.edges {
            let EdgeCarrier::Bounded(curve, interval) = &edge.carrier else {
                continue;
            };
            let Some(geometry) = curves.get(curve) else {
                continue;
            };
            let [start, end] = interval.endpoints();
            let point = curve_point(ctx, geometry, f64::midpoint(start, end));
            let point = finite_or_refusal(outer_refusal(point)?)?
                .and_then(|point| placement.apply_point(point.get()));
            middles.extend(point.map(FinitePoint3::get));
        }
        Ok(self
            .arc_middles
            .iter()
            .all(|middle| middles.iter().any(|point| near(*point, *middle))))
    }

    /// Whether each face of `bodies` lies on a face of this boundary, and the
    /// reverse.
    pub(crate) fn covers(&self, faces: &BodyFaces<'_>, bodies: &[BodyId]) -> bool {
        let kernel = faces.of(bodies);
        !kernel.is_empty()
            && kernel.iter().all(|face| {
                face.is_some_and(|face| self.faces.iter().any(|samples| face.holds(samples, false)))
            })
            && self.faces.iter().all(|samples| {
                kernel
                    .iter()
                    .flatten()
                    .any(|face| face.holds(samples, false))
            })
    }

    /// This boundary under a rigid `placement`.
    pub(crate) fn placed(&self, placement: Transform) -> Option<Self> {
        let place = Place(placement);
        let point = |point: &Point3| place.point([point.x, point.y, point.z]);
        let vector = |vector: Vector3| place.vector([vector.x, vector.y, vector.z]);
        placement.is_proper_rigid().then_some(())?;
        Some(Self {
            faces: self
                .faces
                .iter()
                .map(|samples| {
                    samples
                        .iter()
                        .map(|sample| {
                            Some(Sample {
                                point: point(&sample.point)?,
                                normal: vector(sample.normal)?,
                            })
                        })
                        .collect()
                })
                .collect::<Option<_>>()?,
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
    pub(crate) fn meets(&self, faces: &BodyFaces<'_>, bodies: &[BodyId], removes: bool) -> bool {
        let mut flat: Option<Vector3> = None;
        for face in faces.of(bodies).iter().flatten() {
            for samples in self
                .faces
                .iter()
                .filter(|samples| face.holds(samples, removes))
            {
                let Some(normal) = samples.first().map(|sample| sample.normal) else {
                    continue;
                };
                if !face.is_flat() || flat.is_some_and(|flat| flat.dot(normal).abs() < PARALLEL) {
                    return true;
                }
                flat = Some(normal);
            }
        }
        false
    }
}

#[cfg(test)]
mod tests;
