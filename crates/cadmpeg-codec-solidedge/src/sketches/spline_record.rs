// SPDX-License-Identifier: Apache-2.0
//! The spline body that a spline member and the embedded spline of a topology
//! proxy share (`docs/formats/solidedge.md` §5.2, §5.5).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::decode::View;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;

use super::{point, REAL, WORD};
use crate::layout::spline_body_2d;

const POLE_LEN: usize = 2 * REAL;
const KNOT_ENTRY_LEN: usize = WORD + REAL;
/// Bytes from the last pole of a spline to its knot count (§5.2).
const KNOT_COUNT: usize = 1;

/// A spline: its poles, then its distinct knots with their multiplicities
/// (§5.2). `bytes` start at the spline body, and offsets are relative to it.
pub(super) fn spline_body(bytes: &[u8]) -> Option<PcurveNurbs> {
    let (pole_rows, poles_end) = crate::counted_rows(
        bytes,
        spline_body_2d::POLE_COUNT,
        spline_body_2d::FIRST_POLE_X,
        POLE_LEN,
    )?;
    let pole_count = pole_rows.chunks_exact(POLE_LEN).len();
    let mut poles = Vec::new();
    for index in 0_usize..pole_count {
        let offset = index
            .checked_mul(POLE_LEN)
            .and_then(|step| spline_body_2d::FIRST_POLE_X.checked_add(step))?;
        poles.push(point(bytes, offset)?);
    }
    let knot_count_at = poles_end.checked_add(KNOT_COUNT)?;
    let multiplicities_at = knot_count_at.checked_add(WORD)?;
    let (knot_rows, _) = crate::counted_span(bytes, knot_count_at, KNOT_ENTRY_LEN)?;
    let knot_count = knot_rows.chunks_exact(KNOT_ENTRY_LEN).len();
    let values_at = knot_count
        .checked_mul(WORD)
        .and_then(|len| multiplicities_at.checked_add(len))?;
    let mut knots = Vec::new();
    let mut order = 0_usize;
    let mut max_knots = 0_usize;
    let mut total_knots = 0_usize;
    let mut previous = None;
    for index in 0_usize..knot_count {
        let mult_at = index
            .checked_mul(WORD)
            .and_then(|step| multiplicities_at.checked_add(step))?;
        let multiplicity = usize::try_from(View::u32_le_at(bytes, mult_at)?).ok()?;
        if multiplicity == 0 || multiplicity > pole_count {
            return None;
        }
        if index == 0 {
            order = multiplicity;
            max_knots = pole_count.checked_add(order)?;
        }
        total_knots = total_knots.checked_add(multiplicity)?;
        if total_knots > max_knots {
            return None;
        }
        let value_at = index
            .checked_mul(REAL)
            .and_then(|step| values_at.checked_add(step))?;
        let value = View::f64_le_at(bytes, value_at)?;
        if previous.is_some_and(|previous| value <= previous) {
            return None;
        }
        previous = Some(value);
        for _ in 0..multiplicity {
            knots.push(value);
        }
    }
    if total_knots != max_knots {
        return None;
    }
    let degree = u32::try_from(order.checked_sub(1)?).ok()?;
    PcurveNurbs::from_lanes(degree, knots, poles, None, false).ok()
}
