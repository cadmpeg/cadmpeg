// SPDX-License-Identifier: Apache-2.0
//! The tube band of a torus face whose loops are two circles about the axis
//! (spec §17.2).
//!
//! Two loops that each close only after a whole turn about the axis bound
//! two bands of the tube, and the pcurve values alone do not tell which one
//! is the face. The face lies to the left of each loop in `(u, v)` where its
//! sense agrees with the outward normal of the standard torus, and to the
//! right where it does not.

use std::f64::consts::TAU;

use super::{
    analytic_pcurve, evaluate, on_axis, periodic_span, projected_pcurve, shifted, whole_turns,
    Brep, Catalog, ParamMap, TraceTolerance, Turns,
};
use crate::brep::{AnalyticSurface, NurbsCurveRecord, SurfaceKind};

/// One loop of a face as its exact pcurves run, each after the whole turns
/// that start it where the one before ends.
struct LoopRun {
    /// The oriented edges of the loop.
    uses: Vec<usize>,
    /// The `v` range of the control points of the joined pcurves.
    tube: [f64; 2],
    /// The `u` and `v` the joined pcurves travel from start to end.
    travel: [f64; 2],
}

impl LoopRun {
    /// The middle of the `v` range.
    fn middle(&self) -> f64 {
        0.5 * (self.tube[0] + self.tube[1])
    }
}

/// The record pcurve of an oriented edge as a NURBS curve, in the direction
/// of the oriented edge.
fn guide(brep: &Brep, oriented: usize) -> Option<NurbsCurveRecord<2>> {
    match brep.oriented_edges.get(oriented)?.pcurve? {
        (Catalog::Nurbs, index) => brep.nurbs_pcurves.get(index).cloned(),
        (Catalog::Analytic, index) => {
            Some(analytic_pcurve(brep.analytic_pcurves.get(index)?).ok()?.0)
        }
    }
}

/// The run of `loop_` on `surface`, from the edge curves of `converted` on
/// the angle branches of the record pcurves, joined as the exact pcurves of
/// the face are, or `None` when an oriented edge has no record pcurve or no
/// exact pcurve.
fn loop_run(
    brep: &Brep,
    loop_: usize,
    surface: &AnalyticSurface,
    converted: &Brep,
    tolerance: f64,
) -> Option<LoopRun> {
    let identity = [ParamMap::Identity, ParamMap::Identity];
    let uses = brep.loops.get(loop_)?.oriented_edges.clone();
    let mut tube = [f64::INFINITY, f64::NEG_INFINITY];
    let mut first: Option<[f64; 2]> = None;
    let mut end: Option<[f64; 2]> = None;
    for index in &uses {
        let oriented = brep.oriented_edges.get(*index)?;
        let curve = converted.nurbs_curves.get(oriented.edge)?;
        let range = converted.edges.get(oriented.edge)?.range;
        let traced = projected_pcurve(
            surface,
            &guide(brep, *index)?,
            curve,
            range,
            oriented.orientation,
            &identity,
            TraceTolerance::in_parameters(tolerance),
        )?;
        let start = *traced.points.first()?;
        let at = if oriented.orientation {
            range[0]
        } else {
            range[1]
        };
        let shift = match end {
            Some(end) if !on_axis(surface, evaluate(curve, at)?) => {
                std::array::from_fn(|axis| ((end[axis] - start[axis]) / TAU).round() * TAU)
            }
            _ => [0.0; 2],
        };
        let points = shifted(&traced.points, shift);
        first.get_or_insert(*points.first()?);
        end = points.last().copied();
        for point in &points {
            tube[0] = tube[0].min(point[1]);
            tube[1] = tube[1].max(point[1]);
        }
    }
    let (first, end) = (first?, end?);
    Some(LoopRun {
        uses,
        tube,
        travel: [end[0] - first[0], end[1] - first[1]],
    })
}

/// The `v` range of `face` on the torus `surface`, with the whole `v` turns
/// that move its upper loop to its band added to `turns`, where the face has
/// exactly two loops whose exact pcurves each travel one whole turn of `u`
/// and no turn of `v`, and the band they bound is not the one from the
/// lowest to the highest `v` of those pcurves. The loop with the face above
/// it is the lower loop. The other loop moves by the whole turns of `v` that
/// put the middle of its `v` range above the middle of the lower loop's and
/// at most a turn above it, and the range spans both loops. `None` with
/// `turns` unchanged for every other face, which keeps the range of its
/// pcurves.
///
/// # Errors
///
/// A face with the two loops whose band the loops do not decide: both have
/// the face on the same side, or the torus is not a standard torus whose
/// outward normal states the side.
pub(super) fn tube_band(
    brep: &Brep,
    face: usize,
    surface: &AnalyticSurface,
    converted: &Brep,
    tolerance: f64,
    mut turns: Turns,
    traces: Option<&[super::LoopTrace]>,
) -> Result<(Option<[f64; 2]>, Turns), String> {
    let unchanged = |turns| Ok((None, turns));
    if surface.kind != SurfaceKind::Torus {
        return unchanged(turns);
    }
    let Some(record) = brep.faces.get(face) else {
        return unchanged(turns);
    };
    let [first, second] = record.loops.as_slice() else {
        return unchanged(turns);
    };
    let run = |position: usize, loop_: usize| {
        if let Some(trace) = traces
            .filter(|all| all.len() == 2)
            .and_then(|all| all.get(position))
        {
            let [start, end] = trace.ends;
            return Some(LoopRun {
                uses: trace.uses.clone(),
                tube: trace.v_span,
                travel: [end[0] - start[0], end[1] - start[1]],
            });
        }
        loop_run(brep, loop_, surface, converted, tolerance)
    };
    let (Some(first), Some(second)) = (run(0, *first), run(1, *second)) else {
        return unchanged(turns);
    };
    let around = |run: &LoopRun| {
        (whole_turns(run.travel[0], 1.0) || whole_turns(run.travel[0], -1.0))
            && whole_turns(run.travel[1], 0.0)
    };
    if !(around(&first) && around(&second)) {
        return unchanged(turns);
    }
    let undecided = |why: &str| {
        Err(format!(
            "the tube band of torus face {face} is undecided: {why}"
        ))
    };
    if !matches!(surface.params.as_slice(), [major, minor] if *minor > 0.0 && major > minor) {
        return undecided("the torus has no outward normal to state the side of its loops");
    }
    // The face lies above a loop that runs toward +u where it lies to the
    // left of its loops.
    let above = |run: &LoopRun| (run.travel[0] > 0.0) == record.same_sense;
    let (lower, upper) = match (above(&first), above(&second)) {
        (true, false) => (first, second),
        (false, true) => (second, first),
        _ => return undecided("both loops have the face on the same side"),
    };
    let lift = ((lower.middle() - upper.middle()) / TAU).floor() + 1.0;
    if lift == 0.0 {
        return unchanged(turns);
    }
    for oriented in &upper.uses {
        match turns.iter_mut().find(|(index, _)| index == oriented) {
            Some((_, shift)) => shift[1] += lift * TAU,
            None => turns.push((*oriented, [0.0, lift * TAU])),
        }
    }
    let moved = upper.tube.map(|v| v + lift * TAU);
    Ok((periodic_span(lower.tube.into_iter().chain(moved)), turns))
}

#[cfg(test)]
mod tests;
