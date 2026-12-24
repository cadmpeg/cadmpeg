// SPDX-License-Identifier: Apache-2.0
//! The work limit of Bézier edits, and the active part of a surface.
use cadmpeg_core::decode::index_from_u32;
use cadmpeg_ir::geometry::nurbs::homogeneous::RANGE_ROUNDING;
use cadmpeg_ir::geometry::nurbs::NurbsSurface;

/// Control-point blends that one Bézier extraction, split, or degree
/// elevation of a curve may perform.
///
/// Splitting or elevating a span of degree `d` blends about `(d + 1)²`
/// controls, so [`bezier_blends`] bounds the work of a curve by its span
/// count. A curve over this limit is not processed, and its caller reports
/// a loss naming this limit.
// resource-cap: MAX_BEZIER_BLENDS = 4
pub(crate) const MAX_BEZIER_BLENDS: usize = 1 << 26;

/// The blends that processing `spans` Bézier spans of `degree` costs, or
/// `None` when the count does not fit `usize`.
pub(crate) fn bezier_blends(spans: usize, degree: usize) -> Option<usize> {
    let width = degree.checked_add(1)?;
    spans.checked_mul(width)?.checked_mul(width)
}

/// The nonempty spans of the non-decreasing `knots` inside `domain`: one
/// more than the distinct knots strictly between its ends.
pub(crate) fn bezier_span_count(knots: &[f64], domain: [f64; 2]) -> usize {
    let mut previous = None;
    let mut interior = 0_usize;
    for &knot in knots {
        if domain[0] < knot && knot < domain[1] && previous != Some(knot) {
            interior += 1;
        }
        previous = Some(knot);
    }
    interior + 1
}

/// The part of `surface` over its active `ranges`, in the same parameters.
/// `None` where a range has no part of the surface, or ends at a break.
///
/// A surface takes the pole after a full inner knot as its point there. The
/// part before the knot ends at the pole before it, so the two must agree.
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
        let pole = after.checked_sub(index_from_u32(degree) + 1)?;
        (pole >= before.max(1)).then(|| [pole - 1, pole])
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
