// SPDX-License-Identifier: Apache-2.0
//! Lower bounds of the distance from a point to a NURBS surface, from the
//! bounding boxes of the poles that state each start node.

use super::admission::{EvaluationAdmission, EvaluationRefusal};
use super::basis;
use crate::geometry::nurbs::NurbsSurface;
use crate::math::Point3;
use crate::scalar::FiniteReal;

/// Relative rounding allowance of an evaluated surface point against the
/// hull of the poles that state it.
const EPS_HULL_ROUNDING: f64 = 1.0e-9;

/// For each coarse start node, a lower bound of the distance from `point` to
/// the surface point at that node, or `None` when no bound is stated.
///
/// The surface point at a node is a positive-weight combination of the poles
/// in the node's span support, so it lies in their bounding box up to
/// rounding. A node whose support has a pole of weight zero or less, or any
/// periodic or malformed surface, states bound zero, which prunes nothing.
pub(super) fn coarse_node_lower_bounds<'ctx, 'arena: 'ctx>(
    admission: EvaluationAdmission<'ctx, 'arena>,
    surface: &NurbsSurface,
    nodes: &[(FiniteReal, FiniteReal)],
    point: Point3,
) -> Result<Option<Vec<f64>>, EvaluationRefusal> {
    if surface.u_periodic() || surface.v_periodic() {
        return Ok(None);
    }
    let (Ok(u_degree), Ok(v_degree)) = (
        usize::try_from(surface.u_degree()),
        usize::try_from(surface.v_degree()),
    ) else {
        return Ok(None);
    };
    let mut bounds = Vec::with_capacity(nodes.len());
    for (u, v) in nodes {
        let Some(u_span) = basis::bspline_span(
            admission,
            surface.u_knots(),
            u_degree,
            surface.u_count(),
            u.get(),
        )?
        else {
            return Ok(None);
        };
        let Some(v_span) = basis::bspline_span(
            admission,
            surface.v_knots(),
            v_degree,
            surface.v_count(),
            v.get(),
        )?
        else {
            return Ok(None);
        };
        let (Some(u_first), Some(v_first)) =
            (u_span.checked_sub(u_degree), v_span.checked_sub(v_degree))
        else {
            return Ok(None);
        };
        bounds.push(support_box_distance(
            surface,
            [u_first, u_span],
            [v_first, v_span],
            point,
        ));
    }
    Ok(Some(bounds))
}

/// The distance from `point` to the bounding box of the poles with grid
/// indices in the inclusive ranges, less the rounding allowance, or zero when
/// no bound holds.
fn support_box_distance(
    surface: &NurbsSurface,
    u_range: [usize; 2],
    v_range: [usize; 2],
    point: Point3,
) -> f64 {
    let mut low = [f64::INFINITY; 3];
    let mut high = [f64::NEG_INFINITY; 3];
    for u in u_range[0]..=u_range[1] {
        for v in v_range[0]..=v_range[1] {
            let Some(pole) = surface.pole(u, v) else {
                return 0.0;
            };
            if surface
                .weight(u, v)
                .is_some_and(|weight| weight.get() <= 0.0)
            {
                return 0.0;
            }
            for (axis, value) in [pole.x, pole.y, pole.z].into_iter().enumerate() {
                low[axis] = low[axis].min(value);
                high[axis] = high[axis].max(value);
            }
        }
    }
    let coordinates = [point.x, point.y, point.z];
    let mut scale = 1.0_f64;
    let mut squared = 0.0_f64;
    for ((low, high), coordinate) in low.into_iter().zip(high).zip(coordinates) {
        scale = scale.max(low.abs()).max(high.abs()).max(coordinate.abs());
        let excess = (low - coordinate).max(coordinate - high);
        if excess > 0.0 {
            squared += excess * excess;
        }
    }
    let bound = squared.sqrt() - EPS_HULL_ROUNDING * scale;
    if bound.is_finite() && bound > 0.0 {
        bound
    } else {
        0.0
    }
}
