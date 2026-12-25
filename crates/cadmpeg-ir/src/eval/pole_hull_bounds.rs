// SPDX-License-Identifier: Apache-2.0
//! Lower bounds of the distance from a point to a NURBS surface, from the
//! bounding boxes of the poles that state each start node or each knot span.

use super::admission::{EvaluationAdmission, EvaluationRefusal};
use super::basis;
use super::pole_box::{first_poles, PoleBox};
use crate::geometry::nurbs::NurbsSurface;
use crate::math::Point3;
use crate::scalar::FiniteReal;
use cadmpeg_core::decode::WorkBudget;

/// Grid subdivisions per axis for the unseeded coarse start grid.
pub(super) const COARSE_GRID: usize = 8;
/// Nodes per axis on the coarse start grid.
pub(super) const COARSE_AXIS: usize = COARSE_GRID + 1;
/// Total nodes on the coarse start grid (`9 * 9 = 81`).
pub(super) const COARSE_NODES: usize = COARSE_AXIS * COARSE_AXIS;

/// The first poles, as `[u, v]`, of the knot spans on which `surface` can come
/// within `reach` of `point`. Over one knot span a surface with positive
/// weights lies in the box of the poles that act on it. `None` where a weight
/// is not positive.
///
/// Each span along `u` costs one unit of work, and one unit for each span along
/// `v` where its poles come near the point.
pub(super) fn spans_near(
    surface: &NurbsSurface,
    point: Point3,
    reach: f64,
    budget: &WorkBudget,
) -> Option<Vec<[usize; 2]>> {
    let u_degree = usize::try_from(surface.u_degree()).ok()?;
    let v_degree = usize::try_from(surface.v_degree()).ok()?;
    let u_spans = first_poles(surface.u_knots(), u_degree, surface.u_count())?;
    let v_spans = first_poles(surface.v_knots(), v_degree, surface.v_count())?;
    let far = |boxes: &[PoleBox]| {
        let joined = boxes.iter().copied().reduce(PoleBox::merged);
        joined.is_some_and(|joined| joined.excludes(point, reach))
    };
    let mut spans = Vec::new();
    let mut columns = Vec::with_capacity(surface.v_count());
    for u in u_spans {
        if !budget.charge() {
            return None;
        }
        columns.clear();
        for v in 0..surface.v_count() {
            columns.push(PoleBox::of_block(surface, u..=u + u_degree, v..=v)?);
        }
        if far(&columns) {
            continue;
        }
        if !budget.charge_by(v_spans.len()) {
            return None;
        }
        for &v in &v_spans {
            if !far(columns.get(v..=v + v_degree)?) {
                spans.push([u, v]);
            }
        }
    }
    Some(spans)
}

/// The coarse-grid hull of one surface.
pub(super) enum CoarseHullState {
    Unbuilt,
    /// The surface states no bounds.
    NoBounds,
    Built(CoarseHull),
}

impl CoarseHullState {
    /// The hull of `surface` at the coarse start nodes, built at the first
    /// call, or `None` when the surface states no bounds.
    pub(super) fn get_or_build<'ctx, 'arena: 'ctx>(
        &mut self,
        admission: EvaluationAdmission<'ctx, 'arena>,
        surface: &NurbsSurface,
        u_vals: &[FiniteReal; COARSE_AXIS],
        v_vals: &[FiniteReal; COARSE_AXIS],
    ) -> Result<Option<&CoarseHull>, EvaluationRefusal> {
        if matches!(self, Self::Unbuilt) {
            *self = CoarseHull::build(admission, surface, u_vals, v_vals)?
                .map_or(Self::NoBounds, Self::Built);
        }
        Ok(match self {
            Self::Built(hull) => Some(hull),
            Self::Unbuilt | Self::NoBounds => None,
        })
    }
}

/// The bounding boxes of the poles that state each coarse start node.
pub(super) struct CoarseHull {
    /// Unique `(u_span, v_span)` support pole boxes (`None` if out of bounds or
    /// any pole has weight `<= 0`). Length is in `1..=COARSE_NODES`.
    boxes: Vec<Option<PoleBox>>,
    /// Maps each coarse node index `0..COARSE_NODES` into `boxes`.
    node_box: [u8; COARSE_NODES],
}

impl CoarseHull {
    fn build<'ctx, 'arena: 'ctx>(
        admission: EvaluationAdmission<'ctx, 'arena>,
        surface: &NurbsSurface,
        u_vals: &[FiniteReal; COARSE_AXIS],
        v_vals: &[FiniteReal; COARSE_AXIS],
    ) -> Result<Option<Self>, EvaluationRefusal> {
        let (Ok(u_degree), Ok(v_degree)) = (
            usize::try_from(surface.u_degree()),
            usize::try_from(surface.v_degree()),
        ) else {
            return Ok(None);
        };
        let (Some(u_spans), Some(v_spans)) = (
            axis_spans(
                admission,
                surface.u_knots(),
                u_degree,
                surface.u_count(),
                u_vals,
            )?,
            axis_spans(
                admission,
                surface.v_knots(),
                v_degree,
                surface.v_count(),
                v_vals,
            )?,
        ) else {
            return Ok(None);
        };
        Ok(Self::of_spans(
            surface,
            [u_degree, v_degree],
            &u_spans,
            &v_spans,
        ))
    }

    fn of_spans(
        surface: &NurbsSurface,
        [u_degree, v_degree]: [usize; 2],
        u_spans: &[usize; COARSE_AXIS],
        v_spans: &[usize; COARSE_AXIS],
    ) -> Option<Self> {
        let (unique_u, nu, u_map) = deduplicate_spans(u_spans)?;
        let (unique_v, nv, v_map) = deduplicate_spans(v_spans)?;
        let mut boxes = Vec::with_capacity(nu * nv);
        for &u_span in &unique_u[..nu] {
            for &v_span in &unique_v[..nv] {
                boxes.push(PoleBox::of_block(
                    surface,
                    u_span - u_degree..=u_span,
                    v_span - v_degree..=v_span,
                ));
            }
        }
        let nv_u8 = u8::try_from(nv).ok()?;
        let mut node_box = [0_u8; COARSE_NODES];
        for ui in 0..COARSE_AXIS {
            for vi in 0..COARSE_AXIS {
                node_box[ui * COARSE_AXIS + vi] = u_map[ui] * nv_u8 + v_map[vi];
            }
        }
        Some(Self { boxes, node_box })
    }

    /// The boxes one [`Self::eval_bounds`] measures.
    pub(super) fn box_count(&self) -> usize {
        self.boxes.len()
    }

    /// Write a lower bound of the distance from `point` to the surface point
    /// at each coarse start node.
    pub(super) fn eval_bounds(&self, point: Point3, bounds: &mut [f64; COARSE_NODES]) {
        let mut box_dists = [0.0_f64; COARSE_NODES];
        for (dist, support) in box_dists.iter_mut().zip(&self.boxes) {
            *dist = support.map_or(0.0, |support| support.distance_bound(point));
        }
        for (bound, &box_idx) in bounds.iter_mut().zip(&self.node_box) {
            *bound = box_dists[usize::from(box_idx)];
        }
    }
}

/// The knot span of each of `values`, or `None` when one of them has none.
fn axis_spans<'ctx, 'arena: 'ctx>(
    admission: EvaluationAdmission<'ctx, 'arena>,
    knots: &[f64],
    degree: usize,
    count: usize,
    values: &[FiniteReal; COARSE_AXIS],
) -> Result<Option<[usize; COARSE_AXIS]>, EvaluationRefusal> {
    let mut spans = [0_usize; COARSE_AXIS];
    for (slot, value) in spans.iter_mut().zip(values) {
        match basis::bspline_span(admission, knots, degree, count, value.get())? {
            Some(span) if span >= degree => *slot = span,
            _ => return Ok(None),
        }
    }
    Ok(Some(spans))
}

fn deduplicate_spans(
    spans: &[usize; COARSE_AXIS],
) -> Option<([usize; COARSE_AXIS], usize, [u8; COARSE_AXIS])> {
    let mut unique = [0_usize; COARSE_AXIS];
    let mut count = 0_usize;
    let mut map = [0_u8; COARSE_AXIS];
    for (i, &span) in spans.iter().enumerate() {
        if let Some(pos) = unique[..count].iter().position(|&u| u == span) {
            map[i] = u8::try_from(pos).ok()?;
        } else {
            unique[count] = span;
            map[i] = u8::try_from(count).ok()?;
            count += 1;
        }
    }
    Some((unique, count, map))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eval::pole_box::tests::{multi_span_surface, positive_weights};

    #[test]
    fn a_coarse_bound_never_exceeds_the_distance_to_its_node() {
        let grid_vals = || -> [FiniteReal; COARSE_AXIS] {
            std::array::from_fn(|index| {
                let index = f64::from(u32::try_from(index).unwrap());
                crate::math::interpolate(0.0, 1.0, index / 8.0).unwrap()
            })
        };
        let (u_vals, v_vals) = (grid_vals(), grid_vals());
        let mut positive = 0;
        for rational in [false, true] {
            let surface = multi_span_surface(rational.then(positive_weights));
            let budget = WorkBudget::new(1 << 20);
            let ctx = cadmpeg_core::decode::test_support::service_decode_context();
            let mut state = CoarseHullState::Unbuilt;
            let mut built = 0;
            for point in [
                Point3::new(3.5, 2.2, 4.0),
                Point3::new(-1.0, 2.0, 0.5),
                Point3::new(12.0, -3.0, 0.0),
            ] {
                let mut bounds = [0.0_f64; COARSE_NODES];
                EvaluationAdmission::Decode(&ctx)
                    .within_work_slice(&budget, |admission| {
                        let hull = state
                            .get_or_build(admission, &surface, &u_vals, &v_vals)?
                            .expect("a clamped surface states bounds");
                        assert!((2..COARSE_NODES).contains(&hull.box_count()));
                        hull.eval_bounds(point, &mut bounds);
                        Ok::<_, super::super::EvaluationFailure<()>>(())
                    })
                    .unwrap();
                if built == 0 {
                    built = budget.consumed();
                    assert!(built > 0);
                }
                assert_eq!(budget.consumed(), built);
                for (index, bound) in bounds.into_iter().enumerate() {
                    let node = crate::eval::decode::nurbs_surface_point(
                        EvaluationAdmission::Standard,
                        &surface,
                        u_vals[index / COARSE_AXIS].get(),
                        v_vals[index % COARSE_AXIS].get(),
                    )
                    .unwrap();
                    assert!(bound <= node.distance(point), "{point:?}, node {index}");
                    positive += usize::from(bound > 0.0);
                }
            }
        }
        assert!(positive > 0);
    }
}
