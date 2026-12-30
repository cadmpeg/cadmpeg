// SPDX-License-Identifier: Apache-2.0
//! Selected material regions split into faces of the sketch loop arrangement.
//!
//! A boundary patch selects the rings that bound the extruded material. A
//! sketch loop that no ring selects and that lies in that material does not
//! bound it, so the material covers the loop. A consumer that matches regions
//! to the faces of the sketch arrangement needs one region per face. This
//! module states the material as the exterior face, with every loop directly
//! inside it as a hole, followed by one face for each unselected loop inside
//! the material.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::borrow::Cow;
use std::collections::HashSet;
use std::f64::consts::{PI, TAU};

use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::regions::nesting::Nesting;
use cadmpeg_ir::geometry::nurbs::crossings::{PlanarSpans, MAX_PAIR_EVALS};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::numeric::planar::segment::loop_winding;
use cadmpeg_ir::numeric::planar::{
    circle_intersections, circle_touch, line_circle_intersections, line_circle_touch,
    line_crossing, same_circle,
};
use cadmpeg_ir::scalar::FinitePoint2;

use super::{distance, polar, LoopCurve, LoopRegion, ProfileIndex, EPS_PROFILE_WIRE_POINT_MM};
use crate::sketch::read::{CurveUse, ReadEntity, ReadSketch};

const SPLIT_LOOP_LIMIT: usize = 128;
const EPS_PARALLEL_SINE: f64 = 1.0e-12;

enum SplitCurve {
    Basic(LoopCurve),
    Spans(PlanarSpans),
}

impl SplitCurve {
    fn of_entity(entity: &ReadEntity, reversed: bool) -> Option<Self> {
        if let Some(basic) = LoopCurve::new(entity, reversed) {
            return Some(Self::Basic(basic));
        }
        match entity.curve.planar.as_ref()? {
            PlanarCurve::Ellipse {
                center,
                major,
                radii: [a, b],
                range,
            } => {
                let [ux, uy] = major.get();
                let (from, to) = range.map_or((0.0, TAU), |[s, e]| (s.get(), e.get()));
                let (from, to) = if reversed { (to, from) } else { (from, to) };
                let center = center.get();
                PlanarSpans::of_ellipse(center, [from, to], |angle| {
                    let (sin, cos) = angle.sin_cos();
                    let along = a.get() * cos;
                    let across = b.get() * sin;
                    Point2::new(
                        along.mul_add(ux, (-across).mul_add(uy, center.u)),
                        along.mul_add(uy, across.mul_add(ux, center.v)),
                    )
                })
                .map(Self::Spans)
            }
            PlanarCurve::Nurbs(curve) => PlanarSpans::build(curve).map(Self::Spans),
            _ => None,
        }
    }

    fn spans(&self) -> Option<Cow<'_, PlanarSpans>> {
        match self {
            Self::Spans(spans) => Some(Cow::Borrowed(spans)),
            Self::Basic(curve) => PlanarSpans::of_segment(&curve.segment()).map(Cow::Owned),
        }
    }

    fn sample(&self, t: f64) -> Point2 {
        match self {
            Self::Basic(curve) => curve.sample(t),
            Self::Spans(spans) => {
                let [from, to] = spans.domain();
                spans.point_at(t.mul_add(to - from, from))
            }
        }
    }

    fn middle(&self) -> Point2 {
        match self {
            Self::Basic(curve) => curve.middle(),
            Self::Spans(_) => self.sample(0.5),
        }
    }

    fn touches(&self, point: Point2) -> bool {
        match self {
            Self::Basic(curve) => curve.touches(point),
            Self::Spans(spans) => spans.passes(spans.domain(), point, EPS_PROFILE_WIRE_POINT_MM),
        }
    }

    fn turned(&self, point: Point2) -> f64 {
        match self {
            Self::Basic(curve) => {
                let winding = loop_winding(point, std::iter::once(curve.segment()));
                f64::from(winding) * TAU
            }
            Self::Spans(spans) => {
                let [from, to] = spans.domain();
                spans.turned(from, to, point)
            }
        }
    }
}

fn split_encloses(curves: &[SplitCurve], point: Point2) -> bool {
    if curves
        .iter()
        .all(|curve| matches!(curve, SplitCurve::Basic(_)))
    {
        return loop_winding(
            point,
            curves.iter().filter_map(|curve| match curve {
                SplitCurve::Basic(basic) => Some(basic.segment()),
                SplitCurve::Spans(_) => None,
            }),
        ) != 0;
    }
    let total: f64 = curves.iter().map(|curve| curve.turned(point)).sum();
    total.is_finite() && total.abs() > PI
}

fn nesting_of<T>(
    rings: &[Vec<T>],
    meet: impl Fn(&T, &T) -> bool,
    cross: impl Fn(&T, &T) -> bool,
    pair_blocked: impl Fn(&T, &T) -> bool,
    sample: impl Fn(&T, f64) -> Point2,
    touches: impl Fn(&T, Point2) -> bool,
    encloses: impl Fn(&[T], Point2) -> bool,
) -> Option<Nesting> {
    if rings.iter().any(|ring| {
        ring.len() >= 2
            && (ring.windows(2).any(|pair| cross(&pair[0], &pair[1]))
                || ring
                    .last()
                    .zip(ring.first())
                    .is_some_and(|(last, first)| cross(last, first))
                || has_non_adjacent_meet(ring, &meet))
    }) || has_blocked_ring_pair(rings, &pair_blocked)
    {
        return None;
    }
    Nesting::try_new(rings.len(), |outer, inner| {
        let mut contained = None;
        for curve in &rings[inner] {
            for t in [0.0, 0.25, 0.5, 0.75, 1.0] {
                let point = sample(curve, t);
                if rings[outer].iter().any(|other| touches(other, point)) {
                    continue;
                }
                let inside = encloses(&rings[outer], point);
                if contained.is_some_and(|prev| prev != inside) {
                    return Err(());
                }
                contained = Some(inside);
            }
        }
        contained.ok_or(())
    })
    .ok()
}

fn has_non_adjacent_meet<T>(ring: &[T], meet: &impl Fn(&T, &T) -> bool) -> bool {
    if ring.len() < 4 {
        return false;
    }
    let mut is_first = true;
    let mut iter = ring.iter();
    while let Some(left) = iter.next() {
        let Some((_, non_adjacent)) = iter.as_slice().split_first() else {
            break;
        };
        let candidates = if is_first {
            is_first = false;
            let Some((_, interior)) = non_adjacent.split_last() else {
                break;
            };
            interior
        } else {
            non_adjacent
        };
        if candidates.iter().any(|right| meet(left, right)) {
            return true;
        }
    }
    false
}

fn has_blocked_ring_pair<T>(rings: &[Vec<T>], pair_blocked: &impl Fn(&T, &T) -> bool) -> bool {
    let mut iter = rings.iter();
    while let Some(left_ring) = iter.next() {
        if iter.as_slice().iter().any(|right_ring| {
            left_ring
                .iter()
                .any(|left| right_ring.iter().any(|right| pair_blocked(left, right)))
        }) {
            return true;
        }
    }
    false
}

pub(super) fn simple_nesting(
    rings: &[Vec<LoopCurve>],
    encloses: impl Fn(&[LoopCurve], Point2) -> bool,
) -> Option<Nesting> {
    nesting_of(
        rings,
        |l, r| curves_meet(*l, *r),
        |l, r| curves_cross_properly(*l, *r),
        |l, r| curves_cross_properly(*l, *r),
        |c, t| c.sample(t),
        |c, p| c.touches(p),
        encloses,
    )
}

impl ProfileIndex<'_> {
    pub(super) fn material_faces(
        &self,
        sketch: &ReadSketch,
        table: &[Vec<CurveUse>],
        selected: &[usize],
        nested: &[(usize, Vec<usize>)],
        incomplete: &[Option<LoopCurve>],
    ) -> Option<Vec<LoopRegion>> {
        let count = table.len();
        let selected_loops = selected.iter().copied().collect::<HashSet<_>>();
        if count > SPLIT_LOOP_LIMIT {
            self.split_limit_hits
                .set(self.split_limit_hits.get().checked_add(1)?);
            return None;
        }
        let curves = table
            .iter()
            .map(|profile| {
                profile
                    .iter()
                    .map(|use_| {
                        let entity = self.by_id.get(use_.entity.as_str())?;
                        SplitCurve::of_entity(entity, use_.reversed)
                    })
                    .collect::<Option<Vec<_>>>()
            })
            .collect::<Option<Vec<_>>>()?;
        let Some(nesting) = nesting_of(
            &curves,
            split_curves_meet,
            |left, right| match (left, right) {
                (SplitCurve::Basic(l), SplitCurve::Basic(r)) => curves_cross_properly(*l, *r),
                _ => {
                    let (Some(a), Some(b)) = (left.spans(), right.spans()) else {
                        return true;
                    };
                    let ends_of = |s: &PlanarSpans| {
                        let [f, t] = s.domain();
                        [s.point_at(f), s.point_at(t)]
                    };
                    let (le, re) = (ends_of(&a), ends_of(&b));
                    let mut work = MAX_PAIR_EVALS;
                    a.crossings(None, &b, None, EPS_PROFILE_WIRE_POINT_MM, &mut work)
                        .is_none_or(|pts| pts.into_iter().any(|p| !shared_end(le, re, p)))
                }
            },
            split_curves_meet,
            SplitCurve::sample,
            SplitCurve::touches,
            split_encloses,
        ) else {
            let has_covered = (0..count).any(|loop_| {
                !selected_loops.contains(&loop_)
                    && nested.iter().any(|(outer, holes)| {
                        curves[loop_].iter().any(|curve| {
                            let point = curve.middle();
                            split_encloses(&curves[selected[*outer]], point)
                                && !holes
                                    .iter()
                                    .any(|hole| split_encloses(&curves[selected[*hole]], point))
                        })
                    })
            });
            if has_covered {
                self.split_refused_hits
                    .set(self.split_refused_hits.get().checked_add(1)?);
            }
            return None;
        };
        let mut regions = Vec::new();
        let mut involved = HashSet::new();
        let mut split = false;
        for (outer, holes) in nested {
            let outer = selected[*outer];
            let holes = holes.iter().map(|hole| selected[*hole]).collect::<Vec<_>>();
            let inner = selected
                .iter()
                .copied()
                .filter(|ring| nesting.contains(outer, *ring))
                .collect::<Vec<_>>();
            let free = (0..count)
                .filter(|loop_| {
                    !selected_loops.contains(loop_)
                        && nesting.contains(outer, *loop_)
                        && !inner.iter().any(|ring| nesting.contains(*ring, *loop_))
                })
                .collect::<Vec<_>>();
            split |= !free.is_empty();
            involved.insert(outer);
            involved.extend(holes.iter().chain(&free).copied());
            regions.extend(faces_of(&nesting, outer, &holes, &free)?);
        }
        if !split {
            return None;
        }
        let used = table
            .iter()
            .flatten()
            .map(|use_| &use_.entity)
            .collect::<HashSet<_>>();
        let affects = |curve| affects_loops(curve, &curves, &involved, selected, nested);
        let outside = self.by_id.values().any(|entity| {
            entity.sketch == sketch.id
                && !entity.is_construction()
                && !entity.is_point()
                && !self.non_curves.contains(entity.id.as_str())
                && !used.contains(&entity.id)
                && affects(SplitCurve::of_entity(entity, false))
        }) || incomplete
            .iter()
            .copied()
            .any(|curve| affects(curve.map(SplitCurve::Basic)));
        let meets = involved.iter().any(|loop_| {
            (0..count)
                .filter(|other| other != loop_)
                .any(|other| loops_meet(&curves[*loop_], &curves[other]))
        });
        if outside || meets {
            self.split_refused_hits
                .set(self.split_refused_hits.get().checked_add(1)?);
            return None;
        }
        Some(regions)
    }
}

fn affects_loops(
    curve: Option<SplitCurve>,
    loops: &[Vec<SplitCurve>],
    involved: &HashSet<usize>,
    selected: &[usize],
    nested: &[(usize, Vec<usize>)],
) -> bool {
    let Some(curve) = curve else {
        return true;
    };
    involved
        .iter()
        .any(|index| loops_meet(std::slice::from_ref(&curve), &loops[*index]))
        || nested
            .iter()
            .any(|(outer, _)| split_encloses(&loops[selected[*outer]], curve.middle()))
}

fn faces_of(
    nesting: &Nesting,
    outer: usize,
    holes: &[usize],
    free: &[usize],
) -> Option<Vec<LoopRegion>> {
    std::iter::once(&outer)
        .chain(free)
        .map(|face| {
            let holes = holes
                .iter()
                .chain(free)
                .filter(|member| nesting.parent(**member) == Some(*face))
                .map(|member| u32::try_from(*member).ok())
                .collect::<Option<Vec<_>>>()?;
            Some(LoopRegion {
                outer: u32::try_from(*face).ok()?,
                holes,
            })
        })
        .collect()
}

fn loops_meet(left: &[SplitCurve], right: &[SplitCurve]) -> bool {
    left.iter()
        .any(|a| right.iter().any(|b| split_curves_meet(a, b)))
}

fn split_curves_meet(left: &SplitCurve, right: &SplitCurve) -> bool {
    match (left, right) {
        (SplitCurve::Basic(left), SplitCurve::Basic(right)) => curves_meet(*left, *right),
        _ => {
            let (Some(a), Some(b)) = (left.spans(), right.spans()) else {
                return true;
            };
            if a.runs_along(a.domain(), &b, b.domain(), EPS_PROFILE_WIRE_POINT_MM) {
                return true;
            }
            let mut work = MAX_PAIR_EVALS;
            a.crossings(None, &b, None, EPS_PROFILE_WIRE_POINT_MM, &mut work)
                .is_none_or(|points| !points.is_empty())
        }
    }
}

fn shared_end(left: [Point2; 2], right: [Point2; 2], point: Point2) -> bool {
    let at_end = |ends: [Point2; 2]| {
        ends.iter()
            .any(|end| distance(*end, point) <= EPS_PROFILE_WIRE_POINT_MM)
    };
    at_end(left) && at_end(right)
}

fn curve_crossings(left: LoopCurve, right: LoopCurve) -> Vec<Point2> {
    match (left, right) {
        (LoopCurve::Line { start: a, end: b }, LoopCurve::Line { start: c, end: d }) => {
            line_crossing(a, b, c, d, EPS_PARALLEL_SINE)
                .map(FinitePoint2::get)
                .into_iter()
                .collect()
        }
        (LoopCurve::Line { start, end }, round) | (round, LoopCurve::Line { start, end }) => {
            let (LoopCurve::Arc { center, radius, .. } | LoopCurve::Circle { center, radius }) =
                round
            else {
                return Vec::new();
            };
            line_circle_intersections(start, end, center, radius.get())
                .into_iter()
                .flatten()
                .map(|(_, p)| p.get())
                .collect()
        }
        _ => {
            let (
                LoopCurve::Arc {
                    center: a,
                    radius: ra,
                    ..
                }
                | LoopCurve::Circle {
                    center: a,
                    radius: ra,
                },
                LoopCurve::Arc {
                    center: b,
                    radius: rb,
                    ..
                }
                | LoopCurve::Circle {
                    center: b,
                    radius: rb,
                },
            ) = (left, right)
            else {
                return Vec::new();
            };
            if distance(a, b) <= EPS_PROFILE_WIRE_POINT_MM {
                return Vec::new();
            }
            circle_intersections(a, ra.get(), b, rb.get())
                .into_iter()
                .flatten()
                .flatten()
                .map(FinitePoint2::get)
                .collect()
        }
    }
}

fn is_open_end(curve: LoopCurve, point: Point2) -> bool {
    !matches!(curve, LoopCurve::Circle { .. })
        && curve
            .ends()
            .iter()
            .any(|end| distance(*end, point) <= EPS_PROFILE_WIRE_POINT_MM)
}

fn curves_cross_properly(left: LoopCurve, right: LoopCurve) -> bool {
    let pts = curve_crossings(left, right);
    let tangent = !matches!(
        (left, right),
        (LoopCurve::Line { .. }, LoopCurve::Line { .. })
    ) && (pts.len() < 2 || distance(pts[0], pts[1]) <= EPS_PROFILE_WIRE_POINT_MM);
    !tangent
        && pts.into_iter().any(|p| {
            left.touches(p) && right.touches(p) && !is_open_end(left, p) && !is_open_end(right, p)
        })
}

pub(super) fn curves_meet(left: LoopCurve, right: LoopCurve) -> bool {
    let mut candidates = [left.ends(), right.ends()].concat();
    candidates.extend(curve_crossings(left, right));
    match (left, right) {
        (LoopCurve::Line { start, end }, round) | (round, LoopCurve::Line { start, end }) => {
            if let LoopCurve::Arc { center, radius, .. } | LoopCurve::Circle { center, radius } =
                round
            {
                candidates.extend(
                    line_circle_touch(start, end, center, radius.get(), EPS_PROFILE_WIRE_POINT_MM)
                        .into_iter()
                        .map(|(_, p)| p.get()),
                );
            }
        }
        (
            LoopCurve::Arc {
                center: a,
                radius: ra,
                ..
            }
            | LoopCurve::Circle {
                center: a,
                radius: ra,
            },
            LoopCurve::Arc {
                center: b,
                radius: rb,
                ..
            }
            | LoopCurve::Circle {
                center: b,
                radius: rb,
            },
        ) => {
            if same_circle((a, ra.get()), (b, rb.get()), EPS_PROFILE_WIRE_POINT_MM) {
                candidates.extend([polar(a, ra, 0.0), left.middle(), right.middle()]);
            } else if distance(a, b) > EPS_PROFILE_WIRE_POINT_MM {
                candidates.extend(
                    circle_touch(a, ra.get(), b, rb.get(), EPS_PROFILE_WIRE_POINT_MM)
                        .into_iter()
                        .map(FinitePoint2::get),
                );
            }
        }
    }
    candidates
        .into_iter()
        .any(|p| left.touches(p) && right.touches(p))
}

#[cfg(test)]
mod tests;
