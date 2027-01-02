// SPDX-License-Identifier: Apache-2.0
//! The planar area of a swept CSG solid: the boundary loops of a
//! `CURVE_BOUNDED_SURFACE` whose basis surface is a `PLANE`
//! (ISO 10303-42 §6.4.37, `swept_area_solid` WR1).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::design::regions::nesting::Nesting;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::numeric::planar::rings::{loop_crosses_itself, loops_cross};
use cadmpeg_ir::numeric::planar::segment::{loop_winding, on_circle, PlanarSegment};
use std::f64::consts::TAU;

use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{PositiveLength, UnitVector3};
use cadmpeg_ir::transform::Turn;

use super::super::geometry::{prefers_cartesian_trim, trim_selectors, GeometryData};
use super::super::{RecordExt, ValueExt};
use super::angles::AngleUnits;
use super::frame::{unit, Frame};
use crate::parse::{Exchange, RawRecord, Value};

#[derive(Debug, Clone, Copy)]
pub(super) enum Segment {
    Line {
        start: Point3,
        end: Point3,
    },
    /// A circular arc that turns counterclockwise about `normal` through
    /// `sweep` radians, in `(0, 2π]`, from `start`.
    Arc {
        center: Point3,
        normal: Vector3,
        radius: f64,
        start: Point3,
        sweep: f64,
    },
}

impl Segment {
    pub(super) fn start(&self) -> Point3 {
        match *self {
            Self::Line { start, .. } | Self::Arc { start, .. } => start,
        }
    }

    pub(super) fn end(&self) -> Point3 {
        match *self {
            Self::Line { end, .. } => end,
            Self::Arc { .. } => self.point_at(1.0),
        }
    }

    pub(super) fn point_at(&self, fraction: f64) -> Point3 {
        match *self {
            Self::Line { start, end } => start.translated(end.vector_from(start), fraction),
            Self::Arc {
                center,
                normal,
                start,
                sweep,
                ..
            } => UnitVector3::normalized(normal).map_or(start, |axis| {
                Turn::new(axis, sweep * fraction).point(center, start)
            }),
        }
    }

    pub(super) fn tangent_at(&self, fraction: f64) -> Option<Vector3> {
        match *self {
            Self::Line { start, end } => unit(end.vector_from(start)),
            Self::Arc { center, normal, .. } => {
                unit(normal.cross(self.point_at(fraction).vector_from(center)))
            }
        }
    }

    pub(super) fn reversed(&self) -> Self {
        match *self {
            Self::Line { start, end } => Self::Line {
                start: end,
                end: start,
            },
            Self::Arc {
                center,
                normal,
                radius,
                sweep,
                ..
            } => Self::Arc {
                center,
                normal: normal.scale(-1.0),
                radius,
                start: self.end(),
                sweep,
            },
        }
    }

    pub(super) fn moved(
        &self,
        place: &impl Fn(Point3) -> Point3,
        turn: &impl Fn(Vector3) -> Vector3,
    ) -> Self {
        match *self {
            Self::Line { start, end } => Self::Line {
                start: place(start),
                end: place(end),
            },
            Self::Arc {
                center,
                normal,
                radius,
                start,
                sweep,
            } => Self::Arc {
                center: place(center),
                normal: turn(normal),
                radius,
                start: place(start),
                sweep,
            },
        }
    }
}

pub(super) type ProfileLoop = Vec<Segment>;

#[derive(Debug, Clone)]
pub(super) struct Profile {
    pub(super) origin: Point3,
    pub(super) normal: Vector3,
    pub(super) loops: Vec<ProfileLoop>,
}

const AREA_CHORDS_PER_ARC: u32 = 16;

impl Profile {
    /// Orient even-depth loops counterclockwise about `normal` and odd-depth
    /// loops (holes) clockwise about it, determined by 2D containment, and
    /// return each outer loop with its direct hole children.
    pub(super) fn oriented_groups(mut self, normal: Vector3) -> (Self, Vec<Vec<usize>>) {
        let Some(frame) = Frame::about(self.origin, normal) else {
            let groups = (0..self.loops.len()).map(|index| vec![index]).collect();
            return (self, groups);
        };
        let polygons: Vec<Vec<[f64; 2]>> = self
            .loops
            .iter()
            .map(|profile_loop| chord_polygon_2d(profile_loop, &frame))
            .collect();
        let segments: Vec<Vec<PlanarSegment>> = self
            .loops
            .iter()
            .map(|profile_loop| planar_segments(profile_loop, &frame))
            .collect();
        let signed_areas: Vec<f64> = segments
            .iter()
            .map(|segments| signed_area(segments))
            .collect();
        let areas: Vec<f64> = signed_areas.iter().map(|area| area.abs()).collect();
        let probes: Vec<Point2> = polygons
            .iter()
            .zip(&signed_areas)
            .map(|(poly, &area)| Point2::from(interior_point(poly, area > 0.0)))
            .collect();
        let nesting = Nesting::new(self.loops.len(), |outer, inner| {
            areas[outer] > areas[inner]
                && loop_winding(probes[inner], segments[outer].iter().copied()) != 0
        });
        for (index, &area) in signed_areas.iter().enumerate() {
            if (area > 0.0) != nesting.around(index).len().is_multiple_of(2) {
                self.loops[index] = reversed_loop(&self.loops[index]);
            }
        }
        let groups = nesting
            .alternating()
            .map(|(outer, holes)| {
                std::iter::once(outer)
                    .chain(holes.iter().copied())
                    .collect()
            })
            .collect();
        (self, groups)
    }

    pub(super) fn mapped(
        &self,
        origin: Point3,
        normal: Vector3,
        place: impl Fn(Point3) -> Point3,
        slide: impl Fn(Point3) -> Option<Vector3>,
    ) -> Self {
        let mut loops = Vec::with_capacity(self.loops.len());
        for profile_loop in &self.loops {
            let count = profile_loop.len();
            let mut mapped = Vec::with_capacity(count);
            for (index, segment) in profile_loop.iter().enumerate() {
                let start = place(segment.start());
                let next_index = index
                    .checked_add(1)
                    .and_then(|n| n.checked_rem(count))
                    .unwrap_or(0);
                let end = place(profile_loop[next_index].start());
                mapped.push(match *segment {
                    Segment::Line { .. } => Segment::Line { start, end },
                    Segment::Arc {
                        center,
                        normal: arc_normal,
                        sweep,
                        ..
                    } => {
                        let center = equidistant(place(center), start, end, slide(center));
                        let arc_normal = normal.scale(arc_normal.dot(normal).signum());
                        let sweep = if count == 1 {
                            sweep
                        } else {
                            turn_between(center, arc_normal, start, end).unwrap_or(sweep)
                        };
                        Segment::Arc {
                            center,
                            normal: arc_normal,
                            radius: start.distance(center),
                            start,
                            sweep,
                        }
                    }
                });
            }
            loops.push(mapped);
        }
        Self {
            origin,
            normal,
            loops,
        }
    }

    pub(super) fn moved(
        &self,
        place: &impl Fn(Point3) -> Point3,
        turn: &impl Fn(Vector3) -> Vector3,
    ) -> Self {
        Self {
            origin: place(self.origin),
            normal: turn(self.normal),
            loops: self
                .loops
                .iter()
                .map(|profile_loop| {
                    profile_loop
                        .iter()
                        .map(|segment| segment.moved(place, turn))
                        .collect()
                })
                .collect(),
        }
    }

    pub(super) fn sample_points(&self) -> Vec<Point3> {
        let mut points = Vec::new();
        for segment in self.loops.iter().flatten() {
            points.push(segment.start());
            points.push(segment.point_at(0.5));
        }
        points
    }
}

fn equidistant(center: Point3, start: Point3, end: Point3, direction: Option<Vector3>) -> Point3 {
    let Some(direction) = direction.or_else(|| unit(end.vector_from(start))) else {
        return center;
    };
    let span = direction.dot(start.vector_from(end));
    if span.abs() <= f64::EPSILON * start.distance(end).max(1.0) {
        return center;
    }
    let excess = start.distance_squared(center) - end.distance_squared(center);
    center.translated(direction, excess / (2.0 * span))
}

fn reversed_loop(profile_loop: &[Segment]) -> ProfileLoop {
    profile_loop.iter().rev().map(Segment::reversed).collect()
}

fn chord_polygon_2d(profile_loop: &[Segment], frame: &Frame) -> Vec<[f64; 2]> {
    let mut polygon = Vec::new();
    let mut push = |point: Point3| {
        let offset = point.vector_from(frame.origin);
        polygon.push([offset.dot(frame.x), offset.dot(frame.y)]);
    };
    for segment in profile_loop {
        match segment {
            Segment::Line { start, .. } => push(*start),
            Segment::Arc { .. } => {
                for step in 0..AREA_CHORDS_PER_ARC {
                    push(segment.point_at(f64::from(step) / f64::from(AREA_CHORDS_PER_ARC)));
                }
            }
        }
    }
    polygon
}

fn orient_2d(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

/// Returns a point guaranteed to lie strictly inside a simple closed polygon
/// using the ear/diagonal-midpoint rule on a lexicographically extreme convex
/// vertex.
fn interior_point(polygon: &[[f64; 2]], ccw: bool) -> [f64; 2] {
    let count = polygon.len();
    let Some(&fallback) = polygon.first() else {
        return [0.0, 0.0];
    };
    if count < 3 {
        return fallback;
    }
    let sign = if ccw { 1.0 } else { -1.0 };
    let wrap_prev = |i: usize| match i.checked_sub(1) {
        Some(prev) => prev,
        None => count.abs_diff(1),
    };
    let wrap_next = |i: usize| {
        i.checked_add(1)
            .and_then(|n| n.checked_rem(count))
            .unwrap_or(0)
    };
    let Some(index) = (0..count)
        .filter(|&i| {
            let prev = polygon[wrap_prev(i)];
            let next = polygon[wrap_next(i)];
            sign * orient_2d(prev, polygon[i], next) > 0.0
        })
        .min_by(|&left, &right| {
            polygon[left][0]
                .total_cmp(&polygon[right][0])
                .then_with(|| polygon[left][1].total_cmp(&polygon[right][1]))
        })
    else {
        return fallback;
    };
    let prev_index = wrap_prev(index);
    let next_index = wrap_next(index);
    let (prev, vertex, next) = (polygon[prev_index], polygon[index], polygon[next_index]);
    let closest = (0..count)
        .filter(|&j| j != prev_index && j != index && j != next_index)
        .filter_map(|j| {
            let point = polygon[j];
            let dist = sign * orient_2d(next, prev, point);
            (sign * orient_2d(prev, vertex, point) >= 0.0
                && sign * orient_2d(vertex, next, point) >= 0.0
                && dist >= 0.0)
                .then_some((dist, point))
        })
        .max_by(|(left, _), (right, _)| left.total_cmp(right));
    match closest {
        Some((_, point)) => [
            f64::midpoint(vertex[0], point[0]),
            f64::midpoint(vertex[1], point[1]),
        ],
        None => [
            (prev[0] + vertex[0] + next[0]) / 3.0,
            (prev[1] + vertex[1] + next[1]) / 3.0,
        ],
    }
}

/// The lines and arcs of a loop in the axes of the profile plane.
fn planar_segments(profile_loop: &[Segment], frame: &Frame) -> Vec<PlanarSegment> {
    profile_loop
        .iter()
        .filter_map(|segment| planar_segment(segment, frame))
        .collect()
}

/// Twice the area that a closed loop bounds, positive where it runs
/// counterclockwise.
fn signed_area(segments: &[PlanarSegment]) -> f64 {
    let Some(about) = segments.first().map(|segment| segment.ends().0) else {
        return 0.0;
    };
    segments
        .iter()
        .map(|segment| segment.doubled_area(about))
        .sum()
}

pub(super) const PROFILE_RELATIVE_RESOLUTION: f64 = 1.0e-7;

pub(super) struct ReadProfile {
    pub(super) profile: Profile,
    pub(super) gap: f64,
}

/// Read the planar area of `CURVE_BOUNDED_SURFACE` `surface`.
///
/// Each boundary is a `boundary_curve`, closed by its WHERE rule, whose
/// segments meet with positional continuity (ISO 10303-42 §4.5.82 and
/// §4.5.45). A junction gap closes when it is within the larger of
/// `uncertainty` and [`PROFILE_RELATIVE_RESOLUTION`] of the profile's
/// extent; a larger gap refuses the profile. A junction between a straight
/// segment and an arc takes the straight segment's end; the arc runs through
/// the junction points on its circle.
pub(super) fn read(
    surface: u64,
    exchange: &Exchange,
    geometry: &GeometryData,
    angles: &AngleUnits<'_>,
    uncertainty: f64,
) -> Result<ReadProfile, String> {
    let record = record_of(exchange, surface)?;
    let parameters = simple_parameters(record, "CURVE_BOUNDED_SURFACE", surface)?;
    let plane = parameters
        .get(1)
        .and_then(Value::reference)
        .ok_or_else(|| format!("CURVE_BOUNDED_SURFACE #{surface} has no basis surface"))?;
    let plane_record = record_of(exchange, plane)?;
    let position = simple_parameters(plane_record, "PLANE", plane)?
        .get(1)
        .and_then(Value::reference)
        .ok_or_else(|| format!("PLANE #{plane} has no position"))?;
    let Some(&(origin, axis, _)) = geometry.placements.get(&position) else {
        return Err(format!(
            "PLANE #{plane} has an unresolved position #{position}"
        ));
    };
    let boundaries = parameters
        .get(2)
        .and_then(Value::list)
        .ok_or_else(|| format!("CURVE_BOUNDED_SURFACE #{surface} has no boundary list"))?;
    let mut read_loops = Vec::new();
    for boundary in boundaries {
        let boundary = boundary.reference().ok_or_else(|| {
            format!("CURVE_BOUNDED_SURFACE #{surface} has a non-reference boundary")
        })?;
        read_loops.push((
            boundary,
            boundary_segments(boundary, exchange, geometry, angles)?,
        ));
    }
    if read_loops.is_empty() {
        return Err(format!("CURVE_BOUNDED_SURFACE #{surface} has no boundary"));
    }
    let size = extent(read_loops.iter().flat_map(|(_, read)| read));
    let tolerance = uncertainty.max(PROFILE_RELATIVE_RESOLUTION * size);
    let mut gap = 0.0_f64;
    let mut loops = Vec::new();
    for (boundary, read) in &read_loops {
        let (closed, closed_gap) = close_junctions(read, tolerance).map_err(|message| {
            format!("boundary #{boundary} of CURVE_BOUNDED_SURFACE #{surface} {message}")
        })?;
        gap = gap.max(closed_gap);
        loops.push(closed);
    }
    let normal = *axis.as_raw();
    if boundaries_cross(&loops, origin.get(), normal, tolerance) {
        return Err(format!(
            "CURVE_BOUNDED_SURFACE #{surface} has a boundary that crosses itself or another"
        ));
    }
    Ok(ReadProfile {
        profile: Profile {
            origin: origin.get(),
            normal,
            loops,
        },
        gap,
    })
}

/// Whether a side of a loop on the plane through `origin` passes through
/// another side of the same or another loop.
fn boundaries_cross(
    loops: &[ProfileLoop],
    origin: Point3,
    normal: Vector3,
    tolerance: f64,
) -> bool {
    let Some(frame) = Frame::about(origin, normal) else {
        return false;
    };
    let Some(loops) = loops
        .iter()
        .map(|profile_loop| {
            profile_loop
                .iter()
                .map(|segment| planar_segment(segment, &frame))
                .collect::<Option<Vec<_>>>()
        })
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    loops.iter().enumerate().any(|(at, first)| {
        loop_crosses_itself(first, tolerance)
            || loops
                .iter()
                .skip(at)
                .skip(1)
                .any(|second| loops_cross(first, second, tolerance))
    })
}

/// The side `segment` in the plane of `frame`.
fn planar_segment(segment: &Segment, frame: &Frame) -> Option<PlanarSegment> {
    let place = |point: Point3| {
        let offset = point.vector_from(frame.origin);
        Point2::new(offset.dot(frame.x), offset.dot(frame.y))
    };
    Some(match *segment {
        Segment::Line { start, end } => PlanarSegment::Line {
            start: place(start),
            end: place(end),
        },
        Segment::Arc {
            center,
            normal,
            radius,
            start,
            sweep,
        } => {
            let (center, start) = (place(center), place(start));
            let start_angle = (start.v - center.v).portable_atan2(start.u - center.u);
            PlanarSegment::Arc {
                center,
                radius: PositiveLength::new(radius)?,
                start_angle,
                end_angle: start_angle + sweep * normal.dot(frame.z).signum(),
            }
        }
    })
}

fn extent<'a>(read: impl Iterator<Item = &'a ReadSegment>) -> f64 {
    let mut low = [f64::INFINITY; 3];
    let mut high = [f64::NEG_INFINITY; 3];
    let mut include = |point: Point3, reach: f64| {
        for (axis, value) in [point.x, point.y, point.z].into_iter().enumerate() {
            low[axis] = low[axis].min(value - reach);
            high[axis] = high[axis].max(value + reach);
        }
    };
    for piece in read {
        match piece.segment {
            Segment::Line { start, end } => {
                include(start, 0.0);
                include(end, 0.0);
            }
            Segment::Arc { center, radius, .. } => include(center, radius),
        }
    }
    (0..3)
        .map(|axis| (high[axis] - low[axis]).max(0.0).powi(2))
        .sum::<f64>()
        .sqrt()
}

fn record_of(exchange: &Exchange, id: u64) -> Result<&RawRecord, String> {
    exchange
        .records()
        .get(id)
        .ok_or_else(|| format!("#{id} is not an entity instance of the exchange"))
}

fn simple_parameters<'a>(
    record: &'a RawRecord,
    name: &str,
    id: u64,
) -> Result<&'a [Value], String> {
    match record.simple_name() {
        Some(simple) if simple == name => Ok(record.parameters()),
        _ => Err(format!("#{id} is not a simple {name} instance")),
    }
}

struct ReadSegment {
    segment: Segment,
    exact_ends: bool,
}

fn boundary_segments(
    boundary: u64,
    exchange: &Exchange,
    geometry: &GeometryData,
    angles: &AngleUnits<'_>,
) -> Result<Vec<ReadSegment>, String> {
    let record = record_of(exchange, boundary)?;
    let name = record
        .simple_name()
        .filter(|name| {
            matches!(
                *name,
                "BOUNDARY_CURVE" | "OUTER_BOUNDARY_CURVE" | "COMPOSITE_CURVE"
            )
        })
        .ok_or_else(|| format!("boundary #{boundary} is not a composite curve"))?;
    let segments = record
        .parameters()
        .get(1)
        .and_then(Value::list)
        .ok_or_else(|| format!("{name} #{boundary} has no segment list"))?;
    let mut read = Vec::new();
    for segment in segments {
        let segment = segment
            .reference()
            .ok_or_else(|| format!("{name} #{boundary} has a non-reference segment"))?;
        let segment_record = record_of(exchange, segment)?;
        let parameters = match segment_record.simple_name() {
            Some("COMPOSITE_CURVE_SEGMENT" | "REPARAMETRISED_COMPOSITE_CURVE_SEGMENT") => {
                segment_record.parameters()
            }
            _ => return Err(format!("#{segment} is not a composite curve segment")),
        };
        let same_sense = parameters
            .get(1)
            .and_then(Value::logical)
            .ok_or_else(|| format!("composite curve segment #{segment} has no same_sense"))?;
        let parent = parameters
            .get(2)
            .and_then(Value::reference)
            .ok_or_else(|| format!("composite curve segment #{segment} has no parent curve"))?;
        let mut pieces = parent_curve(parent, exchange, geometry, angles)?;
        if !same_sense {
            pieces.reverse();
            for piece in &mut pieces {
                piece.segment = piece.segment.reversed();
            }
        }
        read.extend(pieces);
    }
    Ok(read)
}

fn close_junctions(read: &[ReadSegment], tolerance: f64) -> Result<(ProfileLoop, f64), String> {
    let wide = |gap: f64| {
        format!("leaves a gap of {gap:e} mm, above the closing tolerance {tolerance:e} mm")
    };
    if let [only] = read {
        let gap = only.segment.end().distance(only.segment.start());
        if gap > tolerance {
            return Err(wide(gap));
        }
        return match only.segment {
            Segment::Arc {
                center,
                normal,
                radius,
                start,
                ..
            } => Ok((
                vec![Segment::Arc {
                    center,
                    normal,
                    radius,
                    start,
                    sweep: TAU,
                }],
                gap,
            )),
            Segment::Line { .. } => Err("is one straight segment".to_owned()),
        };
    }
    let count = read.len();
    if count == 0 {
        return Err("has no segment".to_owned());
    }
    let mut gap = 0.0_f64;
    let mut junctions = Vec::with_capacity(count);
    for index in 0..count {
        let before = &read[index];
        let next = index
            .checked_add(1)
            .and_then(|n| n.checked_rem(count))
            .ok_or("boundary index overflow")?;
        let after = &read[next];
        let end = before.segment.end();
        let start = after.segment.start();
        gap = gap.max(end.distance(start));
        let point = match (before.exact_ends, after.exact_ends) {
            (true, _) => end,
            (false, true) => start,
            (false, false) => start.translated(end.vector_from(start), 0.5),
        };
        junctions.push(point);
    }
    if gap > tolerance {
        return Err(wide(gap));
    }
    let mut closed = Vec::with_capacity(count);
    for (index, piece) in read.iter().enumerate() {
        let prev = match index.checked_sub(1) {
            Some(prev) => prev,
            None => count.checked_sub(1).ok_or("boundary is empty")?,
        };
        let start = junctions[prev];
        let end = junctions[index];
        closed.push(match piece.segment {
            Segment::Line { .. } => Segment::Line { start, end },
            Segment::Arc {
                center,
                normal,
                radius,
                sweep: stated_sweep,
                ..
            } => {
                let sweep =
                    turn_between(center, normal, start, end).ok_or("has an arc of zero radius")?;
                let angle_slack =
                    2.0 * (tolerance / radius) + super::angles::FULL_TURN_RELATIVE_TOLERANCE;
                if stated_sweep < TAU && (sweep - stated_sweep).abs() > angle_slack {
                    return Err(
                        "has an arc whose sweep changes beyond the closing tolerance".to_owned(),
                    );
                }
                Segment::Arc {
                    center,
                    normal,
                    radius,
                    start,
                    sweep,
                }
            }
        });
    }
    Ok((closed, gap))
}

/// The counterclockwise turn about `normal` from `start` to `end`, in
/// `(0, 2π]`.
fn turn_between(center: Point3, normal: Vector3, start: Point3, end: Point3) -> Option<f64> {
    let from = unit(start.vector_from(center))?;
    let to = unit(end.vector_from(center))?;
    let angle = normal.dot(from.cross(to)).atan2(from.dot(to));
    let angle = if angle <= 0.0 { angle + TAU } else { angle };
    Some(angle)
}

fn parent_curve(
    curve: u64,
    exchange: &Exchange,
    geometry: &GeometryData,
    angles: &AngleUnits<'_>,
) -> Result<Vec<ReadSegment>, String> {
    let record = record_of(exchange, curve)?;
    match record.simple_name() {
        Some("TRIMMED_CURVE") => {
            trimmed_curve(curve, record.parameters(), exchange, geometry, angles)
                .map(|piece| vec![piece])
        }
        Some("CIRCLE") => {
            let circle = circle(curve, record.parameters(), geometry)?;
            Ok(vec![ReadSegment {
                segment: circle.arc(0.0, TAU),
                exact_ends: false,
            }])
        }
        Some("POLYLINE") => {
            let points = record
                .parameters()
                .get(1)
                .and_then(Value::list)
                .ok_or_else(|| format!("POLYLINE #{curve} has no point list"))?;
            let mut positions = Vec::new();
            for point in points {
                positions.push(point_of(point.reference(), geometry, curve)?);
            }
            Ok(positions
                .windows(2)
                .map(|pair| ReadSegment {
                    segment: Segment::Line {
                        start: pair[0],
                        end: pair[1],
                    },
                    exact_ends: true,
                })
                .collect())
        }
        Some(other) => Err(format!("profile curve #{curve} is a {other}")),
        None => Err(format!("profile curve #{curve} is a complex instance")),
    }
}

fn point_of(id: Option<u64>, geometry: &GeometryData, owner: u64) -> Result<Point3, String> {
    id.and_then(|id| geometry.points.get(&id))
        .map(|point| point.get())
        .ok_or_else(|| format!("#{owner} names an unresolved point"))
}

struct Circle {
    frame: Frame,
    radius: f64,
}

impl Circle {
    fn point(&self, angle: f64) -> Point3 {
        let at = on_circle(Point2::new(0.0, 0.0), self.radius, angle);
        self.frame.point(at.u, at.v, 0.0)
    }

    /// The arc from parameter `from` turning by `turn`, negative clockwise.
    fn arc(&self, from: f64, turn: f64) -> Segment {
        let normal = if turn < 0.0 {
            self.frame.z.scale(-1.0)
        } else {
            self.frame.z
        };
        Segment::Arc {
            center: self.frame.origin,
            normal,
            radius: self.radius,
            start: self.point(from),
            sweep: turn.abs().min(TAU),
        }
    }

    fn parameter_of(&self, point: Point3) -> f64 {
        let offset = point.vector_from(self.frame.origin);
        cadmpeg_ir::numeric::planar::planar_angle(
            offset.dot(self.frame.x),
            offset.dot(self.frame.y),
        )
    }
}

fn circle(id: u64, parameters: &[Value], geometry: &GeometryData) -> Result<Circle, String> {
    let position = parameters
        .get(1)
        .and_then(Value::reference)
        .ok_or_else(|| format!("CIRCLE #{id} has no position"))?;
    let frame = geometry
        .placements
        .get(&position)
        .map(|&placement| Frame::from_placement(placement))
        .ok_or_else(|| format!("CIRCLE #{id} has an unresolved position #{position}"))?;
    let radius = parameters
        .get(2)
        .and_then(Value::number)
        .map(|radius| radius * geometry.units.length([id]).get())
        .filter(|radius| radius.is_finite() && *radius > 0.0)
        .ok_or_else(|| format!("CIRCLE #{id} has no positive radius"))?;
    Ok(Circle { frame, radius })
}

struct Trim {
    point: Option<Point3>,
    parameter: Option<f64>,
}

fn trim(value: Option<&Value>, geometry: &GeometryData, owner: u64) -> Result<Trim, String> {
    let value = value.ok_or_else(|| format!("TRIMMED_CURVE #{owner} has no trim list"))?;
    let (parameter, point) = trim_selectors(value);
    Ok(Trim {
        point: point
            .map(|point| point_of(point.reference(), geometry, owner))
            .transpose()?,
        parameter: parameter.and_then(|parameter| match parameter {
            Value::Typed(_, inner) => inner.number(),
            number => number.number(),
        }),
    })
}

fn trimmed_curve(
    id: u64,
    parameters: &[Value],
    exchange: &Exchange,
    geometry: &GeometryData,
    angles: &AngleUnits<'_>,
) -> Result<ReadSegment, String> {
    let basis = parameters
        .get(1)
        .and_then(Value::reference)
        .ok_or_else(|| format!("TRIMMED_CURVE #{id} has no basis curve"))?;
    let first = trim(parameters.get(2), geometry, id)?;
    let second = trim(parameters.get(3), geometry, id)?;
    let sense = parameters
        .get(4)
        .and_then(Value::logical)
        .ok_or_else(|| format!("TRIMMED_CURVE #{id} has no sense_agreement"))?;
    let cartesian_master = prefers_cartesian_trim(parameters.get(5).and_then(Value::enumeration));
    let basis_record = record_of(exchange, basis)?;
    match basis_record.simple_name() {
        Some("LINE") => {
            let line = basis_record.parameters();
            let origin = point_of(line.get(1).and_then(Value::reference), geometry, basis)?;
            let vector = line
                .get(2)
                .and_then(Value::reference)
                .and_then(|vector| geometry.vectors.get(&vector))
                .copied()
                .ok_or_else(|| format!("LINE #{basis} has an unresolved vector"))?;
            let end = |trim: &Trim| {
                let parametric = trim.parameter.map(|t| origin.translated(vector, t));
                if cartesian_master {
                    trim.point.or(parametric)
                } else {
                    parametric.or(trim.point)
                }
            };
            let (Some(start), Some(finish)) = (end(&first), end(&second)) else {
                return Err(format!("TRIMMED_CURVE #{id} has unresolved trims"));
            };
            Ok(ReadSegment {
                segment: Segment::Line { start, end: finish },
                exact_ends: true,
            })
        }
        Some("CIRCLE") => {
            let circle = circle(basis, basis_record.parameters(), geometry)?;
            let parameter = |trim: &Trim| {
                let stated = trim.parameter.map(|t| angles.radians(id, t));
                let located = trim.point.map(|point| circle.parameter_of(point));
                if cartesian_master {
                    located.or(stated)
                } else {
                    stated.or(located)
                }
            };
            let (Some(from), Some(to)) = (parameter(&first), parameter(&second)) else {
                return Err(format!("TRIMMED_CURVE #{id} has unresolved trims"));
            };
            let mut turn = to - from;
            if sense && turn <= 0.0 {
                turn += TAU;
            } else if !sense && turn >= 0.0 {
                turn -= TAU;
            }
            let exact_ends = cartesian_master && first.point.is_some() && second.point.is_some();
            Ok(ReadSegment {
                segment: circle.arc(from, turn),
                exact_ends,
            })
        }
        Some(other) => Err(format!("TRIMMED_CURVE #{id} trims a {other}")),
        None => Err(format!("TRIMMED_CURVE #{id} trims a complex instance")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loop_area(profile_loop: &[Segment], normal: Vector3) -> f64 {
        let frame = Frame::about(Point3::new(0.0, 0.0, 0.0), normal).expect("unit normal");
        signed_area(&planar_segments(profile_loop, &frame))
    }

    fn line(start: [f64; 3], end: [f64; 3]) -> Segment {
        Segment::Line {
            start: start.into(),
            end: end.into(),
        }
    }

    #[test]
    fn a_square_reverses_to_counterclockwise_about_its_normal() {
        let clockwise = vec![
            line([0.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            line([0.0, 1.0, 0.0], [1.0, 1.0, 0.0]),
            line([1.0, 1.0, 0.0], [1.0, 0.0, 0.0]),
            line([1.0, 0.0, 0.0], [0.0, 0.0, 0.0]),
        ];
        let normal = Vector3::new(0.0, 0.0, 1.0);
        assert!(loop_area(&clockwise, normal) < 0.0);
        let (profile, _) = Profile {
            origin: Point3::new(0.0, 0.0, 0.0),
            normal,
            loops: vec![clockwise],
        }
        .oriented_groups(normal);
        assert!((loop_area(&profile.loops[0], normal) - 2.0).abs() < 1.0e-12);
    }

    #[test]
    fn a_full_circle_is_the_outer_loop_of_a_hole_of_nearly_its_radius() {
        let normal = Vector3::new(0.0, 0.0, 1.0);
        let circle = vec![Segment::Arc {
            center: Point3::new(0.0, 0.0, 0.0),
            normal,
            radius: 1.0,
            start: Point3::new(1.0, 0.0, 0.0),
            sweep: std::f64::consts::TAU,
        }];
        let corner = |index: u32| {
            let angle = std::f64::consts::TAU * f64::from(index % 64) / 64.0;
            [0.995 * angle.cos(), 0.995 * angle.sin(), 0.0]
        };
        let hole = (0..64)
            .map(|index| line(corner(index), corner(index + 1)))
            .collect();
        let (_, groups) = Profile {
            origin: Point3::new(0.0, 0.0, 0.0),
            normal,
            loops: vec![circle, hole],
        }
        .oriented_groups(normal);
        assert_eq!(groups, [vec![0, 1]]);
    }

    #[test]
    fn an_arc_ends_at_its_parameter_and_a_line_keeps_the_stored_end() {
        let arc = Segment::Arc {
            center: Point3::new(0.0, 0.0, 0.0),
            normal: Vector3::new(0.0, 0.0, 1.0),
            radius: 2.0,
            start: Point3::new(2.0, 0.0, 0.0),
            sweep: 1.25,
        };
        assert_eq!(arc.end(), arc.point_at(1.0));
        let start = Point3::new(-731_271.511_775_197_6, 0.0, 0.0);
        let end = Point3::new(694_867.473_874_465_3, 0.0, 0.0);
        let segment = Segment::Line { start, end };
        assert_eq!(segment.end(), end);
        assert_ne!(segment.point_at(1.0), end);
    }

    #[test]
    fn an_island_inside_a_hole_forms_its_own_counterclockwise_group() {
        let square = |lo: f64, hi: f64| {
            vec![
                line([lo, lo, 0.0], [lo, hi, 0.0]),
                line([lo, hi, 0.0], [hi, hi, 0.0]),
                line([hi, hi, 0.0], [hi, lo, 0.0]),
                line([hi, lo, 0.0], [lo, lo, 0.0]),
            ]
        };
        let normal = Vector3::new(0.0, 0.0, 1.0);
        let (profile, groups) = Profile {
            origin: Point3::new(0.0, 0.0, 0.0),
            normal,
            loops: vec![square(2.0, 4.0), square(0.0, 10.0), square(5.0, 7.0)],
        }
        .oriented_groups(normal);
        assert_eq!(groups, vec![vec![1, 0, 2]]);
        assert!(loop_area(&profile.loops[1], normal) > 0.0);
        assert!(loop_area(&profile.loops[0], normal) < 0.0);
        assert!(loop_area(&profile.loops[2], normal) < 0.0);

        let (nested, groups) = Profile {
            origin: Point3::new(0.0, 0.0, 0.0),
            normal,
            loops: vec![square(0.0, 10.0), square(1.0, 9.0), square(3.0, 7.0)],
        }
        .oriented_groups(normal);
        assert_eq!(groups, vec![vec![0, 1], vec![2]]);
        assert!(loop_area(&nested.loops[0], normal) > 0.0);
        assert!(loop_area(&nested.loops[1], normal) < 0.0);
        assert!(loop_area(&nested.loops[2], normal) > 0.0);
    }

    #[test]
    fn a_concave_loop_wrapping_a_disjoint_rectangle_stays_an_outer() {
        let polygon = |corners: &[[f64; 2]]| {
            (0..corners.len())
                .map(|index| {
                    let [ax, ay] = corners[index];
                    let [bx, by] = corners[(index + 1) % corners.len()];
                    line([ax, ay, 0.0], [bx, by, 0.0])
                })
                .collect::<Vec<_>>()
        };
        let normal = Vector3::new(0.0, 0.0, 1.0);
        let rect = polygon(&[[0.0, 0.0], [2.0, 0.0], [2.0, 10.0], [0.0, 10.0]]);
        let c_shape = polygon(&[
            [3.0, -1.0],
            [3.0, -1.5],
            [-1.5, -1.5],
            [-1.5, 11.5],
            [3.0, 11.5],
            [3.0, 11.0],
            [-1.0, 11.0],
            [-1.0, -1.0],
        ]);
        let (profile, groups) = Profile {
            origin: Point3::new(0.0, 0.0, 0.0),
            normal,
            loops: vec![rect, c_shape],
        }
        .oriented_groups(normal);
        assert_eq!(groups, vec![vec![0], vec![1]]);
        assert!(loop_area(&profile.loops[0], normal) > 0.0);
        assert!(loop_area(&profile.loops[1], normal) > 0.0);
    }

    #[test]
    fn touching_loops_keep_their_nesting() {
        let polygon = |corners: &[[f64; 2]]| {
            (0..corners.len())
                .map(|index| {
                    let [ax, ay] = corners[index];
                    let [bx, by] = corners[(index + 1) % corners.len()];
                    line([ax, ay, 0.0], [bx, by, 0.0])
                })
                .collect::<Vec<_>>()
        };
        let normal = Vector3::new(0.0, 0.0, 1.0);
        // Inner square touches outer square at origin (0, 0) and along x=0, y=0.
        let outer = polygon(&[[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]]);
        let inner = polygon(&[[0.0, 0.0], [2.0, 0.0], [2.0, 2.0], [0.0, 2.0]]);
        let (nested, groups) = Profile {
            origin: Point3::new(0.0, 0.0, 0.0),
            normal,
            loops: vec![outer, inner],
        }
        .oriented_groups(normal);
        assert_eq!(groups, vec![vec![0, 1]]);
        assert!(loop_area(&nested.loops[0], normal) > 0.0);
        assert!(loop_area(&nested.loops[1], normal) < 0.0);

        // Disjoint squares sharing edge x=2 (vertex [2, 0] touches both).
        let left = polygon(&[[0.0, 0.0], [2.0, 0.0], [2.0, 2.0], [0.0, 2.0]]);
        let right = polygon(&[[2.0, 0.0], [5.0, 0.0], [5.0, 3.0], [2.0, 3.0]]);
        let (disjoint, groups) = Profile {
            origin: Point3::new(0.0, 0.0, 0.0),
            normal,
            loops: vec![left, right],
        }
        .oriented_groups(normal);
        assert_eq!(groups, vec![vec![0], vec![1]]);
        assert!(loop_area(&disjoint.loops[0], normal) > 0.0);
        assert!(loop_area(&disjoint.loops[1], normal) > 0.0);
    }

    #[test]
    fn a_single_arc_boundary_closes_into_the_full_circle_within_tolerance() {
        let arc = |sweep: f64| ReadSegment {
            segment: Segment::Arc {
                center: Point3::new(0.0, 0.0, 0.0),
                normal: Vector3::new(0.0, 0.0, 1.0),
                radius: 2.0,
                start: Point3::new(2.0, 0.0, 0.0),
                sweep,
            },
            exact_ends: false,
        };
        let almost = TAU - CLOSING_TEST_TURN;
        let (closed, gap) = close_junctions(&[arc(almost)], CLOSING_TEST_TOLERANCE)
            .expect("a nearly closed circle closes");
        let Segment::Arc { sweep, .. } = closed[0] else {
            panic!("an arc");
        };
        assert_eq!(sweep, TAU);
        assert!(gap <= CLOSING_TEST_TOLERANCE);
        assert!(close_junctions(&[arc(6.0)], CLOSING_TEST_TOLERANCE).is_err());
    }

    #[test]
    fn closing_junctions_refuses_an_arc_inverted_by_the_gap_tolerance() {
        let radius = 1.0_f64;
        let stated_sweep = 0.004_f64;
        let arc_end = Point3::new(
            stated_sweep.cos() * radius,
            stated_sweep.sin() * radius,
            0.0,
        );
        let past_end = Point3::new(0.005_f64.cos() * radius, 0.005_f64.sin() * radius, 0.0);
        let top = Point3::new(0.0, 1.0, 0.0);
        let read = [
            ReadSegment {
                segment: Segment::Line {
                    start: Point3::new(0.0, 0.0, 0.0),
                    end: past_end,
                },
                exact_ends: true,
            },
            ReadSegment {
                segment: Segment::Arc {
                    center: Point3::new(0.0, 0.0, 0.0),
                    normal: Vector3::new(0.0, 0.0, 1.0),
                    radius,
                    start: Point3::new(radius, 0.0, 0.0),
                    sweep: stated_sweep,
                },
                exact_ends: false,
            },
            ReadSegment {
                segment: Segment::Line {
                    start: arc_end,
                    end: top,
                },
                exact_ends: true,
            },
            ReadSegment {
                segment: Segment::Line {
                    start: top,
                    end: Point3::new(0.0, 0.0, 0.0),
                },
                exact_ends: true,
            },
        ];
        let err = close_junctions(&read, 0.01).expect_err("inverted arc refused");
        assert!(err.contains("sweep"), "{err}");
    }

    const CLOSING_TEST_TURN: f64 = 1.0e-9;

    const CLOSING_TEST_TOLERANCE: f64 = 1.0e-6;
}
