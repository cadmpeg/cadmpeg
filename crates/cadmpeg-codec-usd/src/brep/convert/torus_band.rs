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

use cadmpeg_ir::geometry::periods::{ring_band, RingBand};

use super::{periodic_span, whole_turns, Brep, LoopTrace, Turns, FULL_TURN};
use crate::brep::{AnalyticSurface, SurfaceKind};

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
    mut turns: Turns,
    traces: Option<&[LoopTrace]>,
) -> Result<(Option<[f64; 2]>, Turns), String> {
    let unchanged = |turns| Ok((None, turns));
    if surface.kind != SurfaceKind::Torus {
        return unchanged(turns);
    }
    let (Some(record), Some(rings @ [first, second])) = (brep.faces.get(face), traces) else {
        return unchanged(turns);
    };
    let travel = |ring: &LoopTrace| {
        let [start, end] = ring.ends;
        [end[0] - start[0], end[1] - start[1]]
    };
    let around = |ring: &LoopTrace| {
        let [across, along] = travel(ring);
        (whole_turns(across, 1.0) || whole_turns(across, -1.0)) && whole_turns(along, 0.0)
    };
    if !(around(first) && around(second)) {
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
    let middle = |ring: &LoopTrace| 0.5 * (ring.v_span[0] + ring.v_span[1]);
    // The face lies above a loop that runs toward +u where it lies to the
    // left of its loops.
    let above = |ring: &LoopTrace| Some((travel(ring)[0] > 0.0) == record.same_sense);
    let RingBand::Above { lower, turns: lift } = ring_band(
        [middle(first), middle(second)],
        [above(first), above(second)],
        TAU,
        FULL_TURN * TAU,
    ) else {
        return undecided("both loops have the face on the same side");
    };
    if lift == 0.0 {
        return unchanged(turns);
    }
    let upper = &rings[1 - lower];
    for oriented in &upper.uses {
        match turns.iter_mut().find(|(index, _)| index == oriented) {
            Some((_, shift)) => shift[1] += lift * TAU,
            None => turns.push((*oriented, [0.0, lift * TAU])),
        }
    }
    let moved = upper.v_span.map(|v| v + lift * TAU);
    let span = periodic_span(rings[lower].v_span.into_iter().chain(moved));
    Ok((span, turns))
}

#[cfg(test)]
mod tests;
