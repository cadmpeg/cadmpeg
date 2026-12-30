//! One-based arc parameters shared by E5 bounds and current limits.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::scalar::FiniteReal;

const EPS_ARC_LOCAL_BOUND: f64 = 1.0e-9;

pub(super) fn arc_local_parameter(start: f64, end: f64, local: f64) -> Option<FiniteReal> {
    let tolerance = EPS_ARC_LOCAL_BOUND * (1.0 + local.abs());
    crate::families::knot_lane::arc_local(start, end, local, tolerance, false)
        .and_then(FiniteReal::new)
}

pub(super) fn arc_span(first_arc: i32, arc: u32) -> Option<usize> {
    let shifted = u32::try_from(i64::from(arc).checked_add(i64::from(first_arc))?).ok()?;
    crate::families::knot_lane::arc_start(0, shifted)
}

pub(super) fn current_limits(
    arcs: [u16; 2],
    first_arc: i32,
    locals: [f64; 2],
    mut span: impl FnMut(usize) -> Option<[f64; 2]>,
) -> Option<[FiniteReal; 2]> {
    let mut limits = [FiniteReal::ZERO; 2];
    for index in 0..2 {
        let [start, end] = span(arc_span(first_arc, u32::from(arcs[index]))?)?;
        limits[index] = arc_local_parameter(start, end, locals[index])?;
    }
    (limits[0] < limits[1]).then_some(limits)
}
