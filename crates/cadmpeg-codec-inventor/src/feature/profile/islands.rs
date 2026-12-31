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

use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::regions::nesting::Nesting;
use cadmpeg_ir::design::regions::{ArrangedEntity, EntityRole};
use cadmpeg_ir::geometry::nurbs::crossings::{PlanarSpans, MAX_PAIR_EVALS};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::numeric::planar::segment::{loop_winding, on_circle};
use cadmpeg_ir::numeric::planar::{
    circle_intersections, circle_touch, line_circle_contacts, line_circle_touch, line_crossing,
    same_circle, LineCircleContacts,
};
use cadmpeg_ir::scalar::FinitePoint2;

use super::{distance, LoopCurve, LoopRegion, ProfileIndex, EPS_PROFILE_WIRE_POINT_MM};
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
                    let (sin, cos) = angle.portable_sin_cos();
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

fn split_encloses<'a>(
    curves: impl IntoIterator<Item = &'a SplitCurve> + Clone,
    point: Point2,
) -> bool {
    if curves
        .clone()
        .into_iter()
        .all(|curve| matches!(curve, SplitCurve::Basic(_)))
    {
        return loop_winding(
            point,
            curves.into_iter().filter_map(|curve| match curve {
                SplitCurve::Basic(basic) => Some(basic.segment()),
                SplitCurve::Spans(_) => None,
            }),
        ) != 0;
    }
    let total: f64 = curves.into_iter().map(|curve| curve.turned(point)).sum();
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

fn curves_cross(left: &SplitCurve, right: &SplitCurve) -> bool {
    match (left, right) {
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
    }
}

fn unsplit_region(selected: &[usize], outer: usize, holes: &[usize]) -> Option<LoopRegion> {
    Some(LoopRegion {
        outer: u32::try_from(selected[outer]).ok()?,
        holes: holes
            .iter()
            .map(|hole| u32::try_from(selected[*hole]).ok())
            .collect::<Option<Vec<_>>>()?,
    })
}

enum RegionSplit {
    Unchanged,
    Refused,
    Split(Vec<LoopRegion>),
}

struct SplitContext<'a> {
    sketch: &'a ReadSketch,
    used: HashSet<&'a cadmpeg_ir::design::ids::SketchEntityId>,
    curves: Vec<Vec<SplitCurve>>,
    selected_loops: HashSet<usize>,
    incomplete: &'a [Option<LoopCurve>],
}

impl ProfileIndex<'_> {
    fn region_faces(
        &self,
        context: &SplitContext<'_>,
        outer_idx: usize,
        hole_idxs: &[usize],
    ) -> Option<RegionSplit> {
        let count = context.curves.len();
        let outer_ring = &context.curves[outer_idx];
        let inner_selected = context
            .selected_loops
            .iter()
            .copied()
            .filter(|ring| {
                *ring != outer_idx
                    && !hole_idxs.contains(ring)
                    && clear_points(outer_ring, &context.curves[*ring])
                        .any(|point| split_encloses(outer_ring, point))
            })
            .collect::<Vec<_>>();
        let free = (0..count)
            .filter(|loop_| {
                !context.selected_loops.contains(loop_)
                    && clear_points(outer_ring, &context.curves[*loop_]).any(|point| {
                        split_encloses(outer_ring, point)
                            && !hole_idxs
                                .iter()
                                .any(|hole| split_encloses(&context.curves[*hole], point))
                            && !inner_selected
                                .iter()
                                .any(|ring| split_encloses(&context.curves[*ring], point))
                    })
            })
            .collect::<Vec<_>>();
        if free.is_empty() {
            return Some(RegionSplit::Unchanged);
        }
        let mut local_indices = vec![outer_idx];
        local_indices.extend_from_slice(hole_idxs);
        local_indices.extend_from_slice(&free);
        let local_set = local_indices.iter().copied().collect::<HashSet<_>>();
        let meets_other = local_indices.iter().any(|loop_| {
            (0..count)
                .filter(|other| !local_set.contains(other))
                .any(|other| loops_meet(&context.curves[*loop_], &context.curves[other]))
        });
        if meets_other {
            return Some(RegionSplit::Refused);
        }
        let affects = |curve: Option<SplitCurve>| {
            let Some(curve) = curve else {
                return true;
            };
            local_indices
                .iter()
                .any(|index| loops_meet(std::slice::from_ref(&curve), &context.curves[*index]))
                || clear_points(outer_ring, std::slice::from_ref(&curve))
                    .any(|point| split_encloses(outer_ring, point))
        };
        let outside = self.by_id.values().any(|entity| {
            let mut arranged = ArrangedEntity::from(*entity);
            arranged.point = entity.is_point();
            arranged.non_curve = self.non_curves.contains(entity.id.as_str());
            entity.sketch == context.sketch.id
                && arranged.role() == EntityRole::Curve
                && !context.used.contains(&entity.id)
                && affects(SplitCurve::of_entity(entity, false))
        }) || context
            .incomplete
            .iter()
            .copied()
            .any(|curve| affects(curve.map(SplitCurve::Basic)));
        if outside {
            return Some(RegionSplit::Refused);
        }
        let local_curves = local_indices
            .iter()
            .map(|index| context.curves[*index].iter().collect::<Vec<_>>())
            .collect::<Vec<_>>();
        let Some(local_nesting) = nesting_of(
            &local_curves,
            |l, r| split_curves_meet(l, r),
            |l, r| curves_cross(l, r),
            |l, r| split_curves_meet(l, r),
            |c, t| c.sample(t),
            |c, p| c.touches(p),
            |ring, p| split_encloses(ring.iter().copied(), p),
        ) else {
            return Some(RegionSplit::Refused);
        };
        let local_holes = (1..=hole_idxs.len()).collect::<Vec<_>>();
        let local_free =
            (1_usize.checked_add(hole_idxs.len())?..local_indices.len()).collect::<Vec<_>>();
        let local_faces = faces_of(&local_nesting, 0, &local_holes, &local_free)?;
        let mut mapped = Vec::new();
        for face in local_faces {
            let outer =
                u32::try_from(*local_indices.get(usize::try_from(face.outer).ok()?)?).ok()?;
            let holes = face
                .holes
                .into_iter()
                .map(|hole| u32::try_from(*local_indices.get(usize::try_from(hole).ok()?)?).ok())
                .collect::<Option<Vec<_>>>()?;
            mapped.push(LoopRegion { outer, holes });
        }
        Some(RegionSplit::Split(mapped))
    }

    /// Counts a refused split where material that takes only part of a curve
    /// may cover a loop of the sketch that runs along none of its curves.
    pub(super) fn refuse_covering_pieces(
        &self,
        sketch: &ReadSketch,
        rings: &[Vec<LoopCurve>],
        used: &HashSet<&SketchEntityId>,
        nested: &[(usize, Vec<usize>)],
    ) -> Option<()> {
        let rings = rings
            .iter()
            .map(|ring| {
                ring.iter()
                    .copied()
                    .map(SplitCurve::Basic)
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let loops = sketch
            .profiles
            .iter()
            .filter(|profile| !profile.iter().any(|use_| used.contains(&use_.entity)))
            .map(|profile| self.split_ring(profile))
            .collect::<Vec<_>>();
        let covered = nested.iter().any(|(outer, holes)| {
            let holes = holes
                .iter()
                .map(|hole| rings[*hole].as_slice())
                .collect::<Vec<_>>();
            loops
                .iter()
                .any(|loop_| may_cover(Some(&rings[*outer]), &holes, loop_.as_deref()))
        });
        if covered {
            self.split_refused_hits
                .set(self.split_refused_hits.get().checked_add(1)?);
        }
        Some(())
    }

    fn split_ring(&self, profile: &[CurveUse]) -> Option<Vec<SplitCurve>> {
        profile
            .iter()
            .map(|use_| {
                let entity = self.by_id.get(use_.entity.as_str())?;
                SplitCurve::of_entity(entity, use_.reversed)
            })
            .collect()
    }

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
        let rings = table
            .iter()
            .map(|profile| self.split_ring(profile))
            .collect::<Vec<_>>();
        if rings.iter().any(Option::is_none) {
            // A loop that cannot be placed cannot be shown to lie outside the material.
            let covers_unselected = nested.iter().any(|(outer, holes)| {
                let holes = holes
                    .iter()
                    .filter_map(|hole| rings[selected[*hole]].as_deref())
                    .collect::<Vec<_>>();
                (0..rings.len())
                    .filter(|index| !selected_loops.contains(index))
                    .any(|index| {
                        may_cover(
                            rings[selected[*outer]].as_deref(),
                            &holes,
                            rings[index].as_deref(),
                        )
                    })
            });
            if covers_unselected {
                self.split_refused_hits
                    .set(self.split_refused_hits.get().checked_add(1)?);
            }
            return None;
        }
        let curves = rings.into_iter().flatten().collect::<Vec<_>>();
        let used = table
            .iter()
            .flatten()
            .map(|use_| &use_.entity)
            .collect::<HashSet<_>>();
        let context = SplitContext {
            sketch,
            used,
            curves,
            selected_loops,
            incomplete,
        };
        let mut regions = Vec::new();
        let mut split = false;
        let mut refused = false;
        for (outer, holes) in nested {
            let outer_idx = selected[*outer];
            let hole_idxs = holes.iter().map(|hole| selected[*hole]).collect::<Vec<_>>();
            match self.region_faces(&context, outer_idx, &hole_idxs)? {
                RegionSplit::Split(faces) => {
                    split = true;
                    regions.extend(faces);
                }
                RegionSplit::Unchanged => regions.push(unsplit_region(selected, *outer, holes)?),
                RegionSplit::Refused => {
                    refused = true;
                    regions.push(unsplit_region(selected, *outer, holes)?);
                }
            }
        }
        if refused {
            self.split_refused_hits
                .set(self.split_refused_hits.get().checked_add(1)?);
        }
        split.then_some(regions)
    }
}

/// Whether the material inside `outer` and outside `holes` may cover `ring`. A
/// curve that cannot be placed cannot be shown to lie outside it.
fn may_cover(
    outer: Option<&[SplitCurve]>,
    holes: &[&[SplitCurve]],
    ring: Option<&[SplitCurve]>,
) -> bool {
    let (Some(outer), Some(ring)) = (outer, ring) else {
        return true;
    };
    clear_points(outer, ring).any(|point| {
        split_encloses(outer, point) && !holes.iter().any(|hole| split_encloses(*hole, point))
    })
}

/// Points of `ring` that no curve of `outer` passes through.
fn clear_points<'a>(
    outer: &'a [SplitCurve],
    ring: &'a [SplitCurve],
) -> impl Iterator<Item = Point2> + 'a {
    ring.iter()
        .flat_map(|curve| [0.0, 0.25, 0.5, 0.75, 1.0].map(|t| curve.sample(t)))
        .filter(|point| !outer.iter().any(|curve| curve.touches(*point)))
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
            match line_circle_contacts(start, end, center, radius.get(), EPS_PROFILE_WIRE_POINT_MM)
            {
                LineCircleContacts::None => Vec::new(),
                LineCircleContacts::Touch(_, point) => vec![point.get()],
                LineCircleContacts::Crossings(hits) => {
                    hits.into_iter().map(|(_, p)| p.get()).collect()
                }
            }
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
            if let Some(point) = circle_touch(a, ra.get(), b, rb.get(), EPS_PROFILE_WIRE_POINT_MM) {
                return vec![point.get()];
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
                candidates.extend([on_circle(a, ra.get(), 0.0), left.middle(), right.middle()]);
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
