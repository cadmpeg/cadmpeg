// SPDX-License-Identifier: Apache-2.0
#![allow(warnings, clippy::all, clippy::pedantic)]
use crate::design::geometry::point_on_sketch_curve;
use crate::design::sketches::{SketchEntity, SketchGeometry};
use crate::design::solved_relation::{midpoint_relation, tangent, MidpointCarrier};
use cadmpeg_ir::design::ids::*;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::stated_relation::SketchLocus;
use cadmpeg_ir::math::planar::segment::{angle_in_sweep, point_chord_distance, PlanarSegment};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::{Angle, Length, PositiveLength};
use std::f64::consts::TAU;
const EPS_CIRCULAR_TANGENCY: f64 = 1.0e-9;
const EPS_CIRCULAR_TANGENCY_LENGTH: f64 = 1.0e-12;
const EPS_DIMENSIONS_MIDPOINT_CONSTRAINT_E9: f64 = 1.0e-9;
const EPS_DIMENSIONS_EXACT_LINE_ARC_TANGENCY_E9: f64 = 1.0e-9;
const EPS_DIMENSIONS_EXACT_LINE_ARC_TANGENCY_E12: f64 = 1.0e-12;
fn midpoint_constraint(
    entities: &[&crate::design::sketches::SketchEntity],
    carrier: MidpointCarrier,
) -> Option<crate::design::sketches::SketchConstraintDefinition> {
    use crate::design::sketches::SketchConstraintDefinition as Definition;

    let [first, second] = entities else {
        return None;
    };
    let (curve, point, position) = match (&first.geometry, &second.geometry) {
        (_, SketchGeometry::Curve(PlanarCurve::Point(position))) => (*first, *second, position),
        (SketchGeometry::Curve(PlanarCurve::Point(position)), _) => (*second, *first, position),
        _ => return None,
    };
    let midpoint = match curve.geometry.curve()? {
        PlanarCurve::Line { start, end } => {
            Point2::new(start.u.midpoint(end.u), start.v.midpoint(end.v))
        }
        arc @ PlanarCurve::Arc { start, end, .. } if carrier == MidpointCarrier::LineOrArc => {
            arc.conic_point(start.get().midpoint(end.get()))?.get()
        }
        _ => return None,
    };
    if (position.u - midpoint.u).abs() > EPS_DIMENSIONS_MIDPOINT_CONSTRAINT_E9
        || (position.v - midpoint.v).abs() > EPS_DIMENSIONS_MIDPOINT_CONSTRAINT_E9
    {
        return None;
    }
    Some(Definition::Midpoint {
        point: SketchLocus::Entity(point.id().clone()),
        entity: curve.id().clone(),
    })
}
fn exact_line_arc_tangency(
    entities: &[&crate::design::sketches::SketchEntity],
    linear_tolerance: f64,
) -> bool {
    let [first, second] = entities else {
        return false;
    };
    if let (
        SketchGeometry::Curve(PlanarCurve::Line {
            start: line_start,
            end: line_end,
        }),
        SketchGeometry::Curve(PlanarCurve::Circle { center, radius }),
    )
    | (
        SketchGeometry::Curve(PlanarCurve::Circle { center, radius }),
        SketchGeometry::Curve(PlanarCurve::Line {
            start: line_start,
            end: line_end,
        }),
    ) = (&first.geometry, &second.geometry)
    {
        let direction = Point2::new(line_end.u - line_start.u, line_end.v - line_start.v);
        let length = direction.u.hypot(direction.v);
        if !length.is_finite() || length <= EPS_DIMENSIONS_EXACT_LINE_ARC_TANGENCY_E12 {
            return false;
        }
        let offset = Point2::new(center.u - line_start.u, center.v - line_start.v);
        let distance = (offset.u * direction.v - offset.v * direction.u).abs() / length;
        let tolerance = linear_tolerance.max(EPS_CIRCULAR_TANGENCY * (1.0 + radius.get().abs()));
        return distance.is_finite() && (distance - radius.get()).abs() <= tolerance;
    }
    let (line, arc_entity) = match (first.geometry.curve(), second.geometry.curve()) {
        (Some(line @ PlanarCurve::Line { .. }), Some(PlanarCurve::Arc { .. })) => (line, *second),
        (Some(PlanarCurve::Arc { .. }), Some(line @ PlanarCurve::Line { .. })) => (line, *first),
        _ => return false,
    };
    let Some(arc @ PlanarCurve::Arc { center, radius, .. }) = arc_entity.geometry.curve() else {
        return false;
    };
    let (Some([line_start, line_end]), Some([arc_start, arc_end])) = (line.ends(), arc.ends())
    else {
        return false;
    };
    let radius = radius.get();
    let line_direction = Point2::new(line_end.u - line_start.u, line_end.v - line_start.v);
    let line_length = line_direction.u.hypot(line_direction.v);
    if line_length <= EPS_DIMENSIONS_EXACT_LINE_ARC_TANGENCY_E12 {
        return false;
    }
    let endpoint_tangent = [line_start, line_end].into_iter().any(|line_point| {
        [arc_start, arc_end].into_iter().any(|arc_point| {
            let scale = 1.0
                + line_point
                    .u
                    .abs()
                    .max(line_point.v.abs())
                    .max(arc_point.u.abs())
                    .max(arc_point.v.abs())
                    .max(radius);
            let point_tolerance = linear_tolerance.max(EPS_CIRCULAR_TANGENCY * scale.max(1.0));
            let radius_direction = Point2::new(arc_point.u - center.u, arc_point.v - center.v);
            (line_point.u - arc_point.u).abs() <= point_tolerance
                && (line_point.v - arc_point.v).abs() <= point_tolerance
                && (line_direction.u * radius_direction.u + line_direction.v * radius_direction.v)
                    .abs()
                    <= EPS_DIMENSIONS_EXACT_LINE_ARC_TANGENCY_E9 * line_length * radius
        })
    });
    if endpoint_tangent {
        return true;
    }
    let offset = Point2::new(center.u - line_start.u, center.v - line_start.v);
    let distance = (offset.u * line_direction.v - offset.v * line_direction.u).abs() / line_length;
    let tolerance = linear_tolerance.max(EPS_CIRCULAR_TANGENCY * (1.0 + radius.abs()));
    if !distance.is_finite() || (distance - radius).abs() > tolerance {
        return false;
    }
    let param =
        (offset.u * line_direction.u + offset.v * line_direction.v) / (line_length * line_length);
    let foot = Point2::new(
        line_start.u + param * line_direction.u,
        line_start.v + param * line_direction.v,
    );
    point_on_sketch_curve(foot, &arc_entity.geometry, tolerance)
}
fn exact_circular_tangency(
    entities: &[&crate::design::sketches::SketchEntity],
    linear_tolerance: f64,
) -> bool {
    let [first, second] = entities else {
        return false;
    };
    if first.id() == second.id() {
        return false;
    }
    let circular = |geometry: &crate::design::sketches::SketchGeometry| match geometry {
        SketchGeometry::Curve(
            PlanarCurve::Circle { center, radius } | PlanarCurve::Arc { center, radius, .. },
        ) => Some((*center, radius.get())),
        _ => None,
    };
    let Some((first_center, first_radius)) = circular(&first.geometry) else {
        return false;
    };
    let Some((second_center, second_radius)) = circular(&second.geometry) else {
        return false;
    };
    let center_delta = Point2::new(
        second_center.u - first_center.u,
        second_center.v - first_center.v,
    );
    let center_distance = center_delta.u.hypot(center_delta.v);
    if !center_distance.is_finite() || center_distance <= EPS_CIRCULAR_TANGENCY_LENGTH {
        return false;
    }
    let tangent_tolerance =
        linear_tolerance.max(EPS_CIRCULAR_TANGENCY * (1.0 + first_radius.max(second_radius)));
    let close = |left: f64, right: f64| (left - right).abs() <= tangent_tolerance;
    if !close(center_distance, first_radius + second_radius)
        && !close(center_distance, (first_radius - second_radius).abs())
    {
        return false;
    }
    let unit = Point2::new(
        center_delta.u / center_distance,
        center_delta.v / center_distance,
    );
    let candidate_points = [
        Point2::new(
            first_center.u + first_radius * unit.u,
            first_center.v + first_radius * unit.v,
        ),
        Point2::new(
            first_center.u - first_radius * unit.u,
            first_center.v - first_radius * unit.v,
        ),
    ];
    candidate_points.into_iter().any(|point| {
        [first, second]
            .iter()
            .all(|entity| point_on_sketch_curve(point, &entity.geometry, tangent_tolerance))
    })
}

fn distance(a: Point2, b: Point2) -> f64 {
    (a.u - b.u).hypot(a.v - b.v)
}
fn point_distance(a: Point2, b: Point2) -> f64 {
    distance(a, b)
}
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

impl From<PlanarSegment> for Piece {
    fn from(segment: PlanarSegment) -> Self {
        match segment {
            PlanarSegment::Line { start, end } => Self::Line(start, end),
            PlanarSegment::Arc {
                center,
                radius,
                start_angle,
                end_angle,
            } => Self::Arc {
                center,
                radius: radius.get(),
                start: start_angle,
                sweep: end_angle - start_angle,
            },
        }
    }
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
                let angle = (point.v - center.v).atan2(point.u - center.u);
                if angle_in_sweep(angle, start, start + sweep, 0.0) {
                    (distance(point, center) - radius).abs()
                } else {
                    let [first, _, last] = self.points();
                    distance(point, first).min(distance(point, last))
                }
            }
        }
    }
}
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
fn piece_is_covered(piece: &PlanarSegment, edges: &[PlanarSegment], tolerance: f64) -> bool {
    let (length, spans) = match piece {
        PlanarSegment::Line { start: a, end: b } => {
            let length = point_distance(*a, *b);
            if length <= tolerance {
                return false;
            }
            let (du, dv) = ((b.u - a.u) / length, (b.v - a.v) / length);
            let along = |point: Point2| (point.u - a.u) * du + (point.v - a.v) * dv;
            let across = |point: Point2| ((point.u - a.u) * dv - (point.v - a.v) * du).abs();
            let spans = edges
                .iter()
                .filter_map(|edge| {
                    let PlanarSegment::Line { start: c, end: d } = edge else {
                        return None;
                    };
                    (across(*c) <= tolerance && across(*d) <= tolerance).then(|| {
                        let (from, to) = (along(*c), along(*d));
                        [from.min(to), from.max(to)]
                    })
                })
                .collect::<Vec<_>>();
            (length, spans)
        }
        PlanarSegment::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } => {
            let sweep = end_angle - start_angle;
            let length = sweep.abs();
            if length * radius.get() <= tolerance {
                return false;
            }
            let direction = sweep.signum();
            let along =
                |angle: f64| ((angle - start_angle) * direction).rem_euclid(std::f64::consts::TAU);
            let mut spans = Vec::new();
            for edge in edges {
                let PlanarSegment::Arc {
                    center: other,
                    radius: other_radius,
                    start_angle: from,
                    end_angle: to,
                } = edge
                else {
                    continue;
                };
                if point_distance(*center, *other) > tolerance
                    || (radius.get() - other_radius.get()).abs() > tolerance
                {
                    continue;
                }
                let first = if direction > 0.0 {
                    from.min(*to)
                } else {
                    from.max(*to)
                };
                let lo = along(first);
                let extent = (to - from).abs();
                for shift in [0.0, -std::f64::consts::TAU] {
                    spans.push([lo + shift, lo + extent + shift]);
                }
            }
            return spans_cover(length, spans, tolerance / radius.get());
        }
    };
    spans_cover(length, spans, tolerance)
}
fn spans_cover(length: f64, spans: Vec<[f64; 2]>, tolerance: f64) -> bool {
    let mut spans: Vec<[f64; 2]> = spans
        .into_iter()
        .map(|[from, to]| [from.max(0.0), to.min(length)])
        .filter(|[from, to]| to - from > tolerance)
        .collect();
    spans.sort_by(|left, right| left[0].total_cmp(&right[0]));
    let mut reach = 0.0_f64;
    for [from, to] in spans {
        if from > reach + tolerance {
            return false;
        }
        reach = reach.max(to);
    }
    reach >= length - tolerance
}

struct Rng(u64);
impl Rng {
    fn unit(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    fn pick(&mut self, n: usize) -> usize {
        (self.unit() * n as f64) as usize
    }
    fn grid(&mut self) -> f64 {
        (self.unit() * 9.0).floor() - 4.0
    }
    fn jitter(&mut self) -> f64 {
        [0.0, 0.0, 1e-12, 1e-10, 1e-8, 5e-7, 2e-6, 1e-4][self.pick(8)] * (self.unit() * 2.0 - 1.0)
    }
}
fn entity(name: usize, geometry: SketchGeometry) -> SketchEntity {
    SketchEntity::new(
        SketchEntityId::mint(format!("synthetic:test:id#{name}")).unwrap(),
        SketchId::mint("synthetic:test:id#s").unwrap(),
        geometry,
    )
}
fn pt(u: f64, v: f64) -> Point2 {
    Point2::new(u, v)
}

#[test]
fn throwaway_tangent() {
    let mut rng = Rng(0x9E3779B97F4A7C15);
    let (mut both, mut only_old, mut only_new) = (0, 0, 0);
    for round in 0..400_000 {
        let tol = [0.0, 1e-6][rng.pick(2)];
        let r = 0.5 + rng.pick(4) as f64;
        let c = pt(rng.grid(), rng.grid());
        let a0 = rng.pick(8) as f64 * TAU / 8.0;
        let sweep = (1 + rng.pick(7)) as f64 * TAU / 8.0;
        let circle = |c: Point2, r: f64, full: bool, a0: f64, sweep: f64| {
            if full {
                SketchGeometry::circle(c, Length::new(r).unwrap()).unwrap()
            } else {
                SketchGeometry::arc(
                    c,
                    Length::new(r).unwrap(),
                    Angle::new(a0).unwrap(),
                    Angle::new(a0 + sweep).unwrap(),
                )
                .unwrap()
            }
        };
        let full = rng.pick(2) == 0;
        let first = circle(c, r, full, a0, sweep);
        let line = rng.pick(2) == 0;
        let t = rng.pick(8) as f64 * TAU / 8.0;
        let on = pt(
            c.u + r * t.cos() + rng.jitter(),
            c.v + r * t.sin() + rng.jitter(),
        );
        let second = if line {
            let (s, e) = [(0.0, 3.0), (-2.0, 0.0), (-1.0, 1.5), (1.0, 2.0)][rng.pick(4)];
            let turn = t + TAU / 4.0 + rng.jitter();
            match SketchGeometry::line(
                pt(on.u + s * turn.cos(), on.v + s * turn.sin()),
                pt(on.u + e * turn.cos(), on.v + e * turn.sin()),
            ) {
                Some(l) => l,
                None => continue,
            }
        } else {
            let r2 = 0.5 + rng.pick(4) as f64;
            let side = [1.0, -1.0][rng.pick(2)];
            let c2 = pt(on.u + side * r2 * t.cos(), on.v + side * r2 * t.sin());
            let (f, a, s) = (
                rng.pick(2) == 0,
                rng.pick(8) as f64 * TAU / 8.0,
                (1 + rng.pick(7)) as f64 * TAU / 8.0,
            );
            circle(c2, r2, f, a, s)
        };
        let (a, b) = (entity(1, first), entity(2, second));
        let old =
            exact_line_arc_tangency(&[&a, &b], tol) || exact_circular_tangency(&[&a, &b], tol);
        let new = tangent(&a, &b, tol);
        match (old, new) {
            (true, true) => both += 1,
            (true, false) => {
                only_old += 1;
                if only_old < 30 {
                    eprintln!("ONLY OLD {tol} {:?} | {:?}", a.geometry, b.geometry)
                }
            }
            (false, true) => {
                only_new += 1;
                if only_new < 30 {
                    eprintln!("ONLY NEW {tol} {:?} | {:?}", a.geometry, b.geometry)
                }
            }
            _ => {}
        }
    }
    eprintln!("TANGENT both {both} only_old {only_old} only_new {only_new}");
}

#[test]
fn throwaway_midpoint() {
    let mut rng = Rng(77);
    let (mut both, mut only_old, mut only_new) = (0, 0, 0);
    for _ in 0..200_000 {
        let (a, b) = (pt(rng.grid(), rng.grid()), pt(rng.grid(), rng.grid()));
        let far = [1.0, 1.0, 1000.0][rng.pick(3)];
        let curve = if rng.pick(2) == 0 {
            match SketchGeometry::line(pt(a.u * far, a.v * far), pt(b.u * far, b.v * far)) {
                Some(l) => l,
                None => continue,
            }
        } else {
            SketchGeometry::arc(
                a,
                Length::new(2.0).unwrap(),
                Angle::new(b.u).unwrap(),
                Angle::new(b.u + 1.0 + b.v.abs()).unwrap(),
            )
            .unwrap()
        };
        let m = curve.segment().unwrap().middle();
        let p = SketchGeometry::point(pt(m.u + rng.jitter(), m.v + rng.jitter())).unwrap();
        let (c, p) = (entity(1, curve), entity(2, p));
        for (oc, nc) in [
            (MidpointCarrier::Line, MidpointCarrier::Line),
            (MidpointCarrier::LineOrArc, MidpointCarrier::LineOrArc),
        ] {
            let old = midpoint_constraint(&[&c, &p], oc).is_some();
            let new = midpoint_relation(&[&c, &p], nc, 0.0).is_some();
            match (old, new) {
                (true, true) => both += 1,
                (true, false) => only_old += 1,
                (false, true) => only_new += 1,
                _ => {}
            }
            if old && !new && only_old < 5 {
                eprintln!("ONLY OLD {:?} {:?}", c.geometry, p.geometry)
            }
        }
    }
    eprintln!("MIDPOINT both {both} only_old {only_old} only_new {only_new}");
}

#[test]
fn throwaway_cover() {
    let mut rng = Rng(4242);
    let tol = 1e-6;
    let mut counts = [0usize; 8];
    for _ in 0..400_000 {
        let line = rng.pick(2) == 0;
        let mut make = |rng: &mut Rng| {
            let (s, e) = (
                rng.pick(9) as f64 + rng.jitter(),
                rng.pick(9) as f64 + rng.jitter(),
            );
            if line {
                let off = if rng.pick(6) == 0 { rng.jitter() } else { 0.0 };
                PlanarSegment::Line {
                    start: pt(s, 2.0 * s + off),
                    end: pt(e, 2.0 * e),
                }
            } else {
                PlanarSegment::Arc {
                    center: pt(1.0 + if rng.pick(6) == 0 { rng.jitter() } else { 0.0 }, 2.0),
                    radius: PositiveLength::try_from(3.0).unwrap(),
                    start_angle: s * TAU / 8.0,
                    end_angle: (if rng.pick(8) == 0 { s + 8.0 } else { e }) * TAU / 8.0,
                }
            }
        };
        let piece = make(&mut rng);
        let by: Vec<_> = (0..1 + rng.pick(5)).map(|_| make(&mut rng)).collect();
        let new = piece.covered_by(&by, tol);
        let old_by: Vec<Piece> = by.iter().map(|p| Piece::from(*p)).collect();
        let cap = Piece::from(piece).covered_by(&old_by.iter().collect::<Vec<_>>(), tol);
        let inc = piece_is_covered(&piece, &by, tol);
        let at = usize::from(new) | usize::from(cap) << 1 | usize::from(inc) << 2;
        counts[at] += 1;
        if at != 0 && at != 7 && counts[at] < 5 {
            eprintln!("new/cap/inc {at:03b} {piece:?} by {by:?}")
        }
    }
    eprintln!("COVER by bits inc cap new {counts:?}");
}
