//! One-based arc parameters shared by E5 bounds and current limits.

use cadmpeg_ir::scalar::FiniteReal;

const EPS_ARC_LOCAL_BOUND: f64 = 1.0e-9;

/// Resolve a finite local parameter inside its selected knot span.
pub(super) fn arc_local_parameter(start: f64, end: f64, local: f64) -> Option<FiniteReal> {
    let width = end - start;
    let tolerance = EPS_ARC_LOCAL_BOUND * (1.0 + local.abs());
    if !start.is_finite()
        || !end.is_finite()
        || !local.is_finite()
        || width <= 0.0
        || local < -tolerance
        || local > width + tolerance
    {
        return None;
    }
    FiniteReal::new(start + local)
}

/// Zero-based distinct-knot span of a one-based arc number. `first_arc` is the
/// stored index of the knot where arc one starts; it is negative when the knots
/// before that arc are not stored.
pub(super) fn arc_span(first_arc: i32, arc: u32) -> Option<usize> {
    usize::try_from(i64::from(arc) - 1 + i64::from(first_arc)).ok()
}

/// Resolve two current limits through their one-based distinct-knot arcs.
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
