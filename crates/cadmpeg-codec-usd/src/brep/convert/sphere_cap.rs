// SPDX-License-Identifier: Apache-2.0
//! The pole cap of a sphere face that one loop around the axis bounds
//! (spec §17.2).
//!
//! A loop that closes only after a whole turn about the axis bounds two caps
//! of the sphere, and the pcurve values alone give only the latitudes of the
//! loop. The face lies to the left of its loops in `(u, v)` where its sense
//! agrees with the outward normal of the sphere, and to the right where it
//! does not.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::f64::consts::FRAC_PI_2;

use super::{span, whole_turns, LoopTrace};
use crate::brep::{AnalyticSurface, SurfaceKind};

fn travel(loop_: &LoopTrace) -> [f64; 2] {
    let [start, end] = loop_.ends;
    [end[0] - start[0], end[1] - start[1]]
}

pub(super) fn pole_cap(
    face: usize,
    surface: &AnalyticSurface,
    same_sense: bool,
    loops: &[LoopTrace],
) -> Result<Option<[f64; 2]>, String> {
    if surface.kind != SurfaceKind::Sphere || loops.iter().any(|loop_| loop_.pole) {
        return Ok(None);
    }
    let mut around = loops
        .iter()
        .filter(|loop_| !whole_turns(travel(loop_)[0], 0.0));
    let (Some(cap), None) = (around.next(), around.next()) else {
        return Ok(None);
    };
    let [u, v] = travel(cap);
    if !(whole_turns(u, 1.0) || whole_turns(u, -1.0)) || !whole_turns(v, 0.0) {
        return Ok(None);
    }
    let pole = if (u > 0.0) == same_sense {
        FRAC_PI_2
    } else {
        -FRAC_PI_2
    };
    let Some(range) = span(cap.v_span.into_iter().chain([pole])) else {
        return Ok(None);
    };
    if loops
        .iter()
        .any(|loop_| loop_.v_span[0] < range[0] || loop_.v_span[1] > range[1])
    {
        return Ok(None);
    }
    if !surface
        .params
        .first()
        .is_some_and(|radius| radius.is_finite() && *radius > 0.0)
    {
        return Err(format!(
            "the pole cap of sphere face {face} is undecided: the sphere has no outward normal to state the side of its loop"
        ));
    }
    Ok(Some(range))
}

#[cfg(test)]
mod tests;
