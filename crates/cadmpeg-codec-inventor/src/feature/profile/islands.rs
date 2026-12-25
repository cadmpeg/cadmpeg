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

use std::collections::HashSet;

use cadmpeg_ir::design::regions::nesting::Nesting;
use cadmpeg_ir::math::planar::{
    circle_intersections, circle_touch, line_circle_intersections, line_circle_touch, line_crossing,
};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::units::FinitePoint2;

use super::{
    distance, encloses, polar, ring_nesting, LoopCurve, LoopRegion, ProfileIndex,
    EPS_PROFILE_WIRE_POINT_MM,
};
use crate::sketch::read::{CurveUse, ReadSketch};

/// Most profile-table loops that a face split compares pairwise.
const SPLIT_LOOP_LIMIT: usize = 128;
/// Largest sine of the angle between two lines that still counts as parallel.
const EPS_PARALLEL_SINE: f64 = 1.0e-12;

impl ProfileIndex<'_> {
    /// The faces of the selected material, when an unselected loop lies in it
    /// and the faces are exact.
    ///
    /// `selected[ring]` is the profile-table index of each selected ring, and
    /// `nested` pairs each exterior ring with its hole rings, by ring. The
    /// result is `None` when no unselected loop lies in the material, so the
    /// selected rings state it completely. It is also `None` when the faces
    /// are not exact: the table holds a loop without loop geometry or more
    /// loops than a split compares, an unused curve affects the involved
    /// loops, or loops meet.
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
        let curves = if count > SPLIT_LOOP_LIMIT {
            None
        } else {
            table
                .iter()
                .map(|profile| self.loop_curves(profile))
                .collect::<Option<Vec<_>>>()
        };
        let curves = curves?;
        let nesting = ring_nesting(&curves)?;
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
                && !entity.construction
                && !entity.is_point()
                && !self.non_curves.contains(entity.id.as_str())
                && !used.contains(&entity.id)
                && affects(LoopCurve::new(entity, false))
        }) || incomplete.iter().copied().any(affects);
        let meets = involved.iter().any(|loop_| {
            (0..count)
                .filter(|other| other != loop_)
                .any(|other| loops_meet(&curves[*loop_], &curves[other]))
        });
        (!outside && !meets).then_some(regions)
    }
}

fn affects_loops(
    curve: Option<LoopCurve>,
    loops: &[Vec<LoopCurve>],
    involved: &HashSet<usize>,
    selected: &[usize],
    nested: &[(usize, Vec<usize>)],
) -> bool {
    let Some(curve) = curve else {
        return true;
    };
    involved
        .iter()
        .any(|index| loops_meet(&[curve], &loops[*index]))
        || nested
            .iter()
            .any(|(outer, _)| encloses(&loops[selected[*outer]], curve.middle()))
}

/// The faces of one material: the exterior, then each free loop, each with the
/// loops next inside it as holes: the selected `holes` before the `free` loops.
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

/// Whether two closed loops share a point.
fn loops_meet(left: &[LoopCurve], right: &[LoopCurve]) -> bool {
    left.iter()
        .any(|a| right.iter().any(|b| curves_meet(*a, *b)))
}

/// Whether two oriented curves share a point within the kernel linear
/// tolerance. Coincident circles and collinear overlapping lines meet.
fn curves_meet(left: LoopCurve, right: LoopCurve) -> bool {
    let mut candidates = [left.ends(), right.ends()].concat();
    match (left, right) {
        (LoopCurve::Line { start: a, end: b }, LoopCurve::Line { start: c, end: d }) => {
            candidates.extend(line_crossing(a, b, c, d, EPS_PARALLEL_SINE).map(FinitePoint2::get));
        }
        (LoopCurve::Line { start, end }, round) | (round, LoopCurve::Line { start, end }) => {
            candidates.extend(line_circle((start, end), round));
        }
        _ => candidates.extend(circle_circle(left, right)),
    }
    candidates
        .into_iter()
        .any(|point| left.touches(point) && right.touches(point))
}

/// The points where a line meets the circle of `round`.
fn line_circle((start, end): (Point2, Point2), round: LoopCurve) -> Vec<Point2> {
    let (LoopCurve::Arc { center, radius, .. } | LoopCurve::Circle { center, radius }) = round
    else {
        return Vec::new();
    };
    line_circle_intersections(start, end, center, radius.get())
        .into_iter()
        .flatten()
        .chain(line_circle_touch(
            start,
            end,
            center,
            radius.get(),
            EPS_PROFILE_WIRE_POINT_MM,
        ))
        .map(|(_, point)| point.get())
        .collect()
}

/// The meeting points of two circles. Concentric circles of equal radius
/// meet along their whole length, and the first circle's start stands for it.
fn circle_circle(left: LoopCurve, right: LoopCurve) -> Vec<Point2> {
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
    let between = distance(a, b);
    if between <= EPS_PROFILE_WIRE_POINT_MM {
        return if (ra.get() - rb.get()).abs() <= EPS_PROFILE_WIRE_POINT_MM {
            vec![polar(a, ra, 0.0), left.middle(), right.middle()]
        } else {
            Vec::new()
        };
    }
    let [ra, rb] = [ra, rb].map(PositiveLength::get);
    circle_intersections(a, ra, b, rb)
        .into_iter()
        .flatten()
        .flatten()
        .chain(circle_touch(a, ra, b, rb, EPS_PROFILE_WIRE_POINT_MM))
        .map(FinitePoint2::get)
        .collect()
}

#[cfg(test)]
mod tests;
