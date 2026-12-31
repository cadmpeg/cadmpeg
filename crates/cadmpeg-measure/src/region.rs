// SPDX-License-Identifier: Apache-2.0
//! Region classification: which part of the carrier's domain a face covers.
//!
//! On an unbounded planar domain the loops decide the region without the
//! face's orientation: the outer loop is the one loop that winds around a
//! point of every other loop, and the rest are holes that do not contain
//! each other. Each loop is then oriented by its role, outer
//! counterclockwise and holes clockwise, so the region lies on the left of
//! every loop. Cylinders, cones and procedural carriers periodic in `u` follow the periodic
//! rules of [`periodic`], NURBS carriers the finite-domain rules of [`finite`].

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

mod closed;
mod finite;
mod lifts;
mod membership;
mod periodic;

pub(crate) use finite::FiniteContext;
pub(crate) use membership::Indicator;

use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::numeric::planar::point_segment_distance;
use cadmpeg_ir::scalar::FinitePoint2;
use cadmpeg_ir::topology::{Face, FaceLoops};

use crate::boundary::{LoopKind, LoopResolution, ResolvedFace, ResolvedLoop};
use crate::canonical::surface::Chart;
use crate::context::Eval;
use crate::failure::{Measure, MeasureFailure, Outcome};
use crate::reason::UnavailableReason;
use crate::report::{Classification, LoopRole, RegionRule, Winding};
use crate::tolerance::LOOP_DEGENERATE_RELATIVE_AREA;

pub(crate) struct LoopShape {
    pub(crate) points: Vec<[f64; 2]>,
    pub(crate) diagonal: f64,
    pub(crate) integral: LoopIntegral,
    pub(crate) integral_exact: bool,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct LoopIntegral {
    pub(crate) value: f64,
    pub(crate) error: f64,
    pub(crate) base: f64,
}

/// The diagonal of the bounds of `points`.
pub(crate) fn polyline_size(points: &[[f64; 2]]) -> f64 {
    let [low, high] = cadmpeg_ir::numeric::planar::bounds(points);
    (high[0] - low[0]).hypot(high[1] - low[1])
}

pub(crate) fn winding_number(polyline: &[[f64; 2]], point: [f64; 2]) -> i64 {
    let p = Point2::new(point[0], point[1]);
    let segments =
        polyline.windows(2).map(
            |pair| cadmpeg_ir::numeric::planar::segment::PlanarSegment::Line {
                start: Point2::new(pair[0][0], pair[0][1]),
                end: Point2::new(pair[1][0], pair[1][1]),
            },
        );
    i64::from(cadmpeg_ir::numeric::planar::segment::loop_winding(
        p, segments,
    ))
}

// resource-cap: MAX_MEMBERSHIP_PATHS = 4
const MAX_MEMBERSHIP_PATHS: usize = 8;

/// The points just left of the longest segments among `segments` that no other
/// segment comes near, longest first. `offset` gives how far left of side `index`
/// its point lies. `periods` are the periods of the chart axes.
fn longest_clear_left_points<'a>(
    segments: &'a [([f64; 2], [f64; 2])],
    periods: [Option<f64>; 2],
    offset: impl Fn(usize) -> f64 + 'a,
) -> impl Iterator<Item = Outcome<[f64; 2]>> + 'a {
    let length = |(a, b): ([f64; 2], [f64; 2])| (b[0] - a[0]).hypot(b[1] - a[1]);
    let mut longest = segments
        .iter()
        .enumerate()
        .map(|(index, &segment)| (index, length(segment)))
        .filter(|(_, length)| *length > 0.0)
        .collect::<Vec<_>>();
    longest.sort_by(|left, right| right.1.total_cmp(&left.1));
    longest
        .into_iter()
        .filter_map(move |(index, _)| {
            clear_left_point(segments, periods, index, offset(index)).transpose()
        })
        .take(MAX_MEMBERSHIP_PATHS)
}

/// The point `offset` to the left of the middle of `segments[index]`, where
/// every other segment stays farther from it than that. A loop that touches the
/// side, or runs within the step beside it, can hold a nearer point on its own
/// side, so such a point does not say what lies left of the side. On a periodic
/// axis a segment stands at every whole period from where it is stored.
fn clear_left_point(
    segments: &[([f64; 2], [f64; 2])],
    periods: [Option<f64>; 2],
    index: usize,
    offset: f64,
) -> Outcome<Option<[f64; 2]>> {
    let Some(&(a, b)) = segments.get(index) else {
        return Ok(None);
    };
    let length = (b[0] - a[0]).hypot(b[1] - a[1]);
    let point = [
        a[0].midpoint(b[0]) - (b[1] - a[1]) / length * offset,
        a[1].midpoint(b[1]) + (b[0] - a[0]) / length * offset,
    ];
    let finite = |[u, v]: [f64; 2]| FinitePoint2::new(Point2::new(u, v));
    if finite(point).is_none() {
        return Ok(None);
    }
    // The lift of the point that is the point itself and not a period from it.
    let stored = |lift: f64, axis: usize| {
        periods[axis].is_none_or(|period| (lift - point[axis]).abs() < 0.5 * period)
    };
    // A segment comes near the point where it comes near one of the point's
    // lifts.
    let clear = |other: usize, a: [f64; 2], b: [f64; 2]| -> Outcome<bool> {
        let (Some(from), Some(to)) = (finite(a), finite(b)) else {
            return Ok(false);
        };
        let span = |axis: usize| [a[axis].min(b[axis]) - offset, a[axis].max(b[axis]) + offset];
        for u in membership::lifts(point[0], span(0), periods[0])? {
            for v in membership::lifts(point[1], span(1), periods[1])? {
                let itself = other == index && stored(u, 0) && stored(v, 1);
                if !itself
                    && finite([u, v])
                        .is_none_or(|lift| point_segment_distance(lift, from, to) <= offset)
                {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    };
    for (other, &(a, b)) in segments.iter().enumerate() {
        if !clear(other, a, b)? {
            return Ok(None);
        }
    }
    Ok(Some(point))
}

pub(crate) fn winding(resolved: &ResolvedLoop<'_>, shape: Option<&LoopShape>) -> Winding {
    match resolved.kind {
        LoopKind::Vertex(_) => Winding::Point,
        LoopKind::Ring => {
            let shift = resolved.net_shift;
            if shift[0] > 0 || (shift[0] == 0 && shift[1] > 0) {
                Winding::NonContractibleForward
            } else if shift != [0, 0] {
                Winding::NonContractibleBackward
            } else if shape.is_some_and(|shape| shape.integral.value < 0.0) {
                Winding::Clockwise
            } else {
                Winding::Counterclockwise
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct LoopRegion {
    pub(crate) role: LoopRole,
    pub(crate) factor: f64,
}

pub(crate) struct Region {
    pub(crate) rule: RegionRule,
    pub(crate) loops: Vec<LoopRegion>,
    pub(crate) base: f64,
    pub(crate) classification: Classification,
    pub(crate) apex: Option<Point3>,
    pub(crate) exterior: f64,
    pub(crate) closed: Option<ClosedRegion>,
}

/// Where a closed region cuts the pieces of one loop.
#[derive(Clone, Copy)]
pub(crate) struct LoopCut<'a> {
    pub(crate) period: f64,
    pub(crate) breaks: &'a [Vec<f64>],
}

/// One term of the integral over a face.
pub(crate) enum RegionPart<'a> {
    /// The integral of loop `index` from the region base, times `factor`.
    Loop {
        index: usize,
        factor: f64,
        resolved: &'a ResolvedLoop<'a>,
        cut: Option<LoopCut<'a>>,
    },
    /// The integral over the whole domain, times `factor`.
    Domain { factor: f64 },
    /// The strips of a closed region from the base to the top of its domain.
    Top(&'a [[f64; 2]]),
}

impl Region {
    /// The terms that add to the integral over the face, for each quantity
    /// that is integrated over it.
    pub(crate) fn parts<'a>(
        &'a self,
        resolved: &'a [Option<&'a ResolvedLoop<'a>>],
    ) -> impl Iterator<Item = RegionPart<'a>> {
        let wrap = self.closed.as_ref().and_then(|closed| closed.wrap.as_ref());
        let loops = self
            .loops
            .iter()
            .enumerate()
            .filter(|(_, member)| member.factor != 0.0)
            .filter_map(move |(index, member)| {
                Some(RegionPart::Loop {
                    index,
                    factor: member.factor,
                    resolved: resolved.get(index).copied().flatten()?,
                    cut: wrap.map(|wrap| LoopCut {
                        period: wrap.period,
                        breaks: wrap.breaks.get(index).map_or(&[], Vec::as_slice),
                    }),
                })
            });
        let domain = (self.exterior != 0.0).then_some(RegionPart::Domain {
            factor: self.exterior,
        });
        let top = self
            .closed
            .as_ref()
            .map(|closed| RegionPart::Top(&closed.top));
        loops.chain(domain).chain(top)
    }
}

pub(crate) struct ClosedRegion {
    pub(crate) top: Vec<[f64; 2]>,
    pub(crate) wrap: Option<Wrap>,
    pub(crate) membership: Membership,
}

pub(crate) struct Wrap {
    pub(crate) period: f64,
    pub(crate) breaks: Vec<Vec<Vec<f64>>>,
}

pub(crate) enum Membership {
    Whole,
    Loops(Indicator),
}

impl Membership {
    pub(crate) fn member(&self, uv: [f64; 2]) -> Outcome<bool> {
        match self {
            Self::Whole => Ok(true),
            Self::Loops(indicator) => Ok(indicator.at(uv)? == 1),
        }
    }

    pub(crate) fn end(&self, toward: f64) -> Outcome<bool> {
        match self {
            Self::Whole => Ok(true),
            Self::Loops(indicator) => Ok(indicator.beyond(toward)? == 1),
        }
    }
}

pub(crate) struct RegionInput<'a, 'ir> {
    pub(crate) eval: Eval<'a, 'ir>,
    pub(crate) context: FiniteContext,
    pub(crate) seams: &'a [Vec<bool>],
}

fn ring_loops<'a, 'ir>(
    resolved: &'a ResolvedFace<'ir>,
) -> Measure<Vec<(usize, &'a ResolvedLoop<'ir>)>> {
    let mut rings = Vec::new();
    for (index, resolution) in resolved.loops.iter().enumerate() {
        let resolved_loop = resolution.outcome.as_ref().map_err(Clone::clone)?;
        if matches!(resolved_loop.kind, LoopKind::Ring) {
            rings.push((index, resolved_loop));
        }
    }
    Ok(rings)
}

fn invalid(message: &str) -> MeasureFailure {
    MeasureFailure::unavailable(
        UnavailableReason::BoundaryNestingInvalid,
        None,
        message.to_owned(),
    )
}

pub(crate) fn classify(
    face: &Face,
    chart: &Chart<'_>,
    resolved: &ResolvedFace<'_>,
    shapes: &[Option<LoopShape>],
    v_tolerance: f64,
    input: &RegionInput<'_, '_>,
) -> Measure<Region> {
    let context = input.context;
    if context.implicit_outer
        && matches!(
            chart,
            Chart::Plane(_)
                | Chart::Cylinder(_)
                | Chart::Cone(_)
                | Chart::Procedural(_)
                | Chart::Canal(_)
        )
    {
        return Err(MeasureFailure::unavailable(
            UnavailableReason::BoundaryUnboundedFace,
            Some(face.id.as_str()),
            "the face's outer boundary is the natural boundary of an unbounded support",
        ));
    }
    match chart {
        Chart::Plane(_) => planar(face, resolved, shapes),
        Chart::Cylinder(_) | Chart::Cone(_) => {
            periodic::classify(face, chart, resolved, shapes, v_tolerance)
        }
        Chart::Nurbs(_) => finite::classify(face, chart, resolved, shapes, v_tolerance, input),
        Chart::Canal(canal) => match canal.period() {
            Some(_) => periodic::classify(face, chart, resolved, shapes, v_tolerance),
            None => planar(face, resolved, shapes),
        },
        Chart::Procedural(procedural) => match procedural.periods {
            [Some(_), None] => periodic::classify(face, chart, resolved, shapes, v_tolerance),
            [None, None] => planar(face, resolved, shapes),
            _ => Err(MeasureFailure::unavailable(
                UnavailableReason::RegionDomainUnsupported,
                Some(face.id.as_str()),
                "the procedural carrier is periodic in v",
            )),
        },
        Chart::Sphere(_) | Chart::Torus(_) => {
            closed::classify(face, chart, resolved, shapes, input)
        }
    }
}

fn planar(
    face: &Face,
    resolved: &ResolvedFace<'_>,
    shapes: &[Option<LoopShape>],
) -> Measure<Region> {
    let rings = ring_loops(resolved)?;
    if rings.is_empty() {
        return Err(MeasureFailure::unavailable(
            UnavailableReason::BoundaryUnboundedFace,
            Some(face.id.as_str()),
            "a face on an unbounded plane has no boundary loop",
        ));
    }
    let mut members = Vec::new();
    for (index, resolved_loop) in &rings {
        let Some(Some(shape)) = shapes.get(*index) else {
            return Err(invalid("a loop has no parameter-plane polyline"));
        };
        if resolved_loop.net_shift != [0, 0] {
            return Err(invalid("a loop on a plane wraps a period"));
        }
        if degenerate(shape) {
            return Err(MeasureFailure::unavailable(
                UnavailableReason::BoundaryLoopDegenerate,
                Some(resolved.loops[*index].face_loop.id.as_str()),
                "a ring loop encloses no area relative to its own size",
            ));
        }
        members.push((*index, shape));
    }
    let outer = &members[nesting(&members, |(_, a), (_, b)| Ok(contains_sample(a, b)))?].0;
    let mut loops = vec![
        LoopRegion {
            role: LoopRole::Vertex,
            factor: 0.0,
        };
        resolved.loops.len()
    ];
    let mut base = f64::INFINITY;
    for (index, shape) in &members {
        let counterclockwise = shape.integral.value > 0.0;
        let (role, wanted) = if index == outer {
            (LoopRole::Outer, true)
        } else {
            (LoopRole::Inner, false)
        };
        loops[*index] = LoopRegion {
            role,
            factor: if counterclockwise == wanted {
                1.0
            } else {
                -1.0
            },
        };
        for point in &shape.points {
            base = base.min(point[1]);
        }
    }
    Ok(Region {
        rule: RegionRule::Nesting,
        loops,
        base,
        classification: classification(face, resolved, *outer),
        apex: None,
        exterior: 0.0,
        closed: None,
    })
}

fn degenerate(shape: &LoopShape) -> bool {
    shape.points.len() < 3
        || shape.integral.value.abs()
            <= LOOP_DEGENERATE_RELATIVE_AREA * shape.diagonal * shape.diagonal
}

fn contains_sample(a: &LoopShape, b: &LoopShape) -> bool {
    loop_sample(&b.points, true).is_some_and(|point| winding_number(&a.points, point) != 0)
}

fn loop_sample(points: &[[f64; 2]], closed: bool) -> Option<[f64; 2]> {
    let next = points
        .iter()
        .skip(1)
        .chain(points.first().filter(|_| closed));
    points
        .iter()
        .zip(next)
        .max_by(|(a, b), (c, d)| {
            let first = (b[0] - a[0]).hypot(b[1] - a[1]);
            let second = (d[0] - c[0]).hypot(d[1] - c[1]);
            first.total_cmp(&second)
        })
        .map(|(a, b)| [a[0].midpoint(b[0]), a[1].midpoint(b[1])])
}

fn nesting<T>(rings: &[T], contains: impl Fn(&T, &T) -> Measure<bool>) -> Measure<usize> {
    let nesting = cadmpeg_ir::design::regions::nesting::Nesting::try_new(rings.len(), |i, j| {
        contains(&rings[i], &rings[j])
    })?;
    let outer = nesting
        .outermost()
        .ok_or_else(|| invalid("no single loop encloses every other loop"))?;
    if nesting.deepest() > 1 {
        return Err(invalid("one hole contains another"));
    }
    if nesting.inside(outer).len().checked_add(1_usize) != Some(rings.len()) {
        return Err(invalid("no single loop encloses every other loop"));
    }
    Ok(outer)
}

fn classification(face: &Face, resolved: &ResolvedFace<'_>, outer: usize) -> Classification {
    match &face.loops {
        FaceLoops::Unspecified { .. }
        | FaceLoops::PartialUnspecified { .. }
        | FaceLoops::PartialClassified { .. } => Classification::Unspecified,
        FaceLoops::Classified { outer: stored, .. } => {
            let computed: Option<&LoopResolution<'_>> = resolved.loops.get(outer);
            if computed.is_some_and(|computed| computed.face_loop.id == *stored) {
                Classification::Consistent
            } else {
                Classification::Conflict
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::winding_number;

    #[test]
    fn winding_numbers_count_turns_around_a_point() {
        let square = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        assert_eq!(winding_number(&square, [0.5, 0.5]), 1);
        assert_eq!(winding_number(&square, [1.5, 0.5]), 0);
        let reversed: Vec<[f64; 2]> = square.iter().rev().copied().collect();
        assert_eq!(winding_number(&reversed, [0.5, 0.5]), -1);
    }
}
