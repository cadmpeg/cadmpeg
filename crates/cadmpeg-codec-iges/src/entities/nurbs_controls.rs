// SPDX-License-Identifier: Apache-2.0
//! The work limit of Bézier edits, and the active part of a surface.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
use cadmpeg_core::decode::index_from_u32;
use cadmpeg_ir::geometry::nurbs::homogeneous::RANGE_ROUNDING;
use cadmpeg_ir::geometry::nurbs::NurbsSurface;

pub(crate) fn trim_surface(surface: &NurbsSurface, ranges: [[f64; 2]; 2]) -> Option<NurbsSurface> {
    let [rows, columns] = [surface.u_count(), surface.v_count()];
    let u_domain_end = surface.u_knots()[rows];
    let v_domain_end = surface.v_knots()[columns];
    let domains = [
        [
            surface.u_knots()[index_from_u32(surface.u_degree())],
            u_domain_end,
        ],
        [
            surface.v_knots()[index_from_u32(surface.v_degree())],
            v_domain_end,
        ],
    ];
    let break_at = |degree: u32, knots: &[f64], end: f64| {
        let after = knots.partition_point(|knot| *knot <= end);
        let before = knots.partition_point(|knot| *knot < end);
        let pole = after.checked_sub(index_from_u32(degree).checked_add(1)?)?;
        if pole >= before.max(1) {
            Some([pole.checked_sub(1)?, pole])
        } else {
            None
        }
    };
    let [u_end, v_end] = ranges.map(|range| range[1]);
    let breaks_u = u_end < u_domain_end
        && break_at(surface.u_degree(), surface.u_knots(), u_end).is_some_and(|[left, right]| {
            (0..columns).any(|v| surface.pole(left, v) != surface.pole(right, v))
        });
    let breaks_v = v_end < v_domain_end
        && break_at(surface.v_degree(), surface.v_knots(), v_end).is_some_and(|[left, right]| {
            (0..rows).any(|u| surface.pole(u, left) != surface.pole(u, right))
        });
    if breaks_u || breaks_v {
        return None;
    }
    let [u_range, v_range] =
        [0, 1].map(|axis| (ranges[axis] != domains[axis]).then_some(ranges[axis]));
    surface.restricted(u_range, v_range, RANGE_ROUNDING).ok()
}

#[cfg(test)]
mod tests;
