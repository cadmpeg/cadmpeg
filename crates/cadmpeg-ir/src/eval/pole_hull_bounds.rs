// SPDX-License-Identifier: Apache-2.0
//! Lower bounds of the distance from a point to a NURBS surface, from the
//! bounding boxes of the poles that state each start node or each knot span.

use super::admission::{EvaluationAdmission, EvaluationRefusal};
use super::basis;
use crate::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, WeightedPole3};
use crate::math::Point3;
use crate::scalar::FiniteReal;
use crate::units::FinitePoint3;
use cadmpeg_core::decode::WorkBudget;

/// Grid subdivisions per axis for the unseeded coarse start grid.
pub(super) const COARSE_GRID: usize = 8;
/// Nodes per axis on the coarse start grid.
pub(super) const COARSE_AXIS: usize = COARSE_GRID + 1;
/// Total nodes on the coarse start grid (`9 * 9 = 81`).
pub(super) const COARSE_NODES: usize = COARSE_AXIS * COARSE_AXIS;

/// Relative rounding allowance of an evaluated surface point against the
/// hull of the poles that state it.
const EPS_HULL_ROUNDING: f64 = 1.0e-9;

/// The lowest and the highest coordinates of a box.
type Aabb = ([f64; 3], [f64; 3]);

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
    let far = |boxes: &[Aabb]| {
        let mut joined = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for (low, high) in boxes {
            for axis in 0..3 {
                joined.0[axis] = joined.0[axis].min(low[axis]);
                joined.1[axis] = joined.1[axis].max(high[axis]);
            }
        }
        box_distance(joined.0, joined.1, point) > reach
    };
    let mut spans = Vec::new();
    let mut columns = Vec::with_capacity(surface.v_count());
    for u in u_spans {
        if !budget.charge() {
            return None;
        }
        columns.clear();
        for v in 0..surface.v_count() {
            let u_range = [u, u + u_degree];
            columns.push(match surface.pole_grid() {
                NurbsPoleGrid::Polynomial { rows } => {
                    support_aabb(rows, u_range, [v, v], |pole| Some(*pole))
                }
                NurbsPoleGrid::Rational { rows } => {
                    support_aabb(rows, u_range, [v, v], positive_weight_point)
                }
            }?);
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

/// The first of the `degree + 1` poles that act on each knot span of an axis
/// with `count` poles, without the empty spans.
fn first_poles(knots: &[f64], degree: usize, count: usize) -> Option<Vec<usize>> {
    let active = knots.get(degree..=count)?;
    let mut poles = Vec::new();
    for (first, pair) in active.windows(2).enumerate() {
        if pair[0] < pair[1] {
            poles.push(first);
        }
    }
    Some(poles)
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
    /// Unique `(u_span, v_span)` support pole AABBs (`None` if out of bounds or
    /// any pole has weight `<= 0`). Length is in `1..=COARSE_NODES`.
    boxes: Vec<Option<Aabb>>,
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
        if surface.u_periodic() || surface.v_periodic() {
            return Ok(None);
        }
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
        match surface.pole_grid() {
            NurbsPoleGrid::Polynomial { rows } => {
                for &u_span in &unique_u[..nu] {
                    let u_first = u_span - u_degree;
                    for &v_span in &unique_v[..nv] {
                        let v_first = v_span - v_degree;
                        boxes.push(support_aabb(
                            rows,
                            [u_first, u_span],
                            [v_first, v_span],
                            |pole| Some(*pole),
                        ));
                    }
                }
            }
            NurbsPoleGrid::Rational { rows } => {
                for &u_span in &unique_u[..nu] {
                    let u_first = u_span - u_degree;
                    for &v_span in &unique_v[..nv] {
                        let v_first = v_span - v_degree;
                        boxes.push(support_aabb(
                            rows,
                            [u_first, u_span],
                            [v_first, v_span],
                            positive_weight_point,
                        ));
                    }
                }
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
        for (dist, aabb) in box_dists.iter_mut().zip(&self.boxes) {
            *dist = match aabb {
                Some((low, high)) => box_distance(*low, *high, point),
                None => 0.0,
            };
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

/// The box of the finite points `point` gives the poles of the block; `None`
/// where the block leaves `rows` or a pole has no point.
fn support_aabb<P>(
    rows: &[Vec<P>],
    u_range: [usize; 2],
    v_range: [usize; 2],
    point: impl Fn(&P) -> Option<FinitePoint3>,
) -> Option<Aabb> {
    let mut low = [f64::INFINITY; 3];
    let mut high = [f64::NEG_INFINITY; 3];
    for row in rows.get(u_range[0]..=u_range[1])? {
        for pole in row.get(v_range[0]..=v_range[1])? {
            let pt = point(pole)?;
            for (axis, value) in [pt.x, pt.y, pt.z].into_iter().enumerate() {
                low[axis] = low[axis].min(value);
                high[axis] = high[axis].max(value);
            }
        }
    }
    Some((low, high))
}

/// A pole of negative weight leaves the hull of its block unstated.
fn positive_weight_point(pole: &WeightedPole3<FinitePoint3>) -> Option<FinitePoint3> {
    (pole.weight.get() > 0.0).then_some(pole.point)
}

/// The distance from `point` to the box, less the rounding allowance, or zero
/// when no bound holds.
#[inline]
fn box_distance(low: [f64; 3], high: [f64; 3], point: Point3) -> f64 {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::nurbs::{NurbsSurfaceAxis, NurbsSurfaceLanes};

    fn multi_span_surface(rational: bool) -> NurbsSurface {
        let u_knots = vec![0.0, 0.0, 0.0, 0.0, 0.4, 0.7, 1.0, 1.0, 1.0, 1.0];
        let v_knots = vec![0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0];
        let mut points = Vec::new();
        for i in 0..6 {
            let mut row = Vec::new();
            for j in 0..4 {
                row.push(Point3::new(
                    f64::from(i) * 2.1,
                    f64::from(j) * 1.7,
                    f64::from(i + j).sin(),
                ));
            }
            points.push(row);
        }
        let weights = rational.then(|| {
            (0..6)
                .map(|i| (0..4).map(|j| 0.5 + 0.25 * f64::from(i + j)).collect())
                .collect()
        });
        NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(3, u_knots, false),
            NurbsSurfaceAxis::new(2, v_knots, false),
            NurbsSurfaceLanes::new(points, weights),
            false,
        )
        .unwrap()
    }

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
            let surface = multi_span_surface(rational);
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
