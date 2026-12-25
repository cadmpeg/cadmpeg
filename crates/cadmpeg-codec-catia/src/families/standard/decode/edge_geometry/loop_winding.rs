// SPDX-License-Identifier: Apache-2.0
//! The winding of one face boundary in the chart of a cylinder or cone.
//!
//! A boundary that turns about the axis once or twice holds an arc that was
//! read on the wrong side of its end points. [`arcs_to_turn`] names the arcs.

use std::f64::consts::{PI, TAU};

use cadmpeg_ir::geometry::analytic::CircleCurve;
use cadmpeg_ir::math::Vector3;

use super::cylindrical_arcs::{
    circle_bounds_excess, circle_point_at, conic_arcs, ellipse_bounds_excess, other_arc,
    shorter_arc, AXIS_PARALLEL_TOLERANCE,
};
use super::{
    ordered_range, CurveGeometry, DecodeContext, Point3, SolvedCurveGeometry,
    SolvedSurfaceGeometry, SurfaceGeometry, ANALYTIC_CURVE_ENDPOINT_TOLERANCE,
};
use crate::families::standard::records::StandardFaceBounds;

const SEGMENT_CROSSING_DENOM_TOLERANCE: f64 = 1.0e-12;

/// How near, in radians, a boundary must come to the winding conditions.
pub(super) struct WindingTolerance {
    /// Distance of the boundary's turn from a whole number of turns.
    turn: f64,
    /// Distance of the change that one turned arc makes from one turn.
    flip: f64,
    /// Excess of the chart span of a repaired boundary over one turn.
    span: f64,
}

/// The limits for the boundaries of the topology rows.
pub(super) const ROW_WINDING: WindingTolerance = WindingTolerance {
    turn: 0.08,
    flip: 0.15,
    span: 1.0e-2,
};

/// The limits for the boundaries of the assembled document.
pub(super) const DOCUMENT_WINDING: WindingTolerance = WindingTolerance {
    turn: 0.12,
    flip: 0.18,
    span: 2.0e-2,
};

/// The chart of a cylinder or cone: the angle about the axis and the height
/// along it.
pub(super) struct RevolutionChart {
    origin: Point3,
    axis: Vector3,
    reference: Vector3,
    tangent: Vector3,
    pub(super) is_cylinder: bool,
}

impl RevolutionChart {
    pub(super) fn of(surface: &SurfaceGeometry) -> Option<Self> {
        let (origin, axis, is_cylinder) = match surface {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(c)) => {
                (c.origin().get(), *c.frame().axis().as_raw(), true)
            }
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(c)) => {
                (c.origin().get(), *c.frame().axis().as_raw(), false)
            }
            _ => return None,
        };
        let reference = cadmpeg_ir::geometry::derive_reference_direction(axis);
        Some(Self {
            origin,
            axis,
            reference,
            tangent: axis.cross(reference),
            is_cylinder,
        })
    }

    /// The angle and height of `point`. `None` for a point on the axis.
    pub(super) fn uv(&self, point: Point3) -> Option<[f64; 2]> {
        let offset = point.vector_from(self.origin);
        let v = offset.dot(self.axis);
        let radial = offset - self.axis.scale(v);
        if radial.norm() <= ANALYTIC_CURVE_ENDPOINT_TOLERANCE {
            return None;
        }
        let u = radial.dot(self.tangent).atan2(radial.dot(self.reference));
        (u.is_finite() && v.is_finite()).then_some([u, v])
    }

    /// Whether `circle` turns about the axis of the chart.
    pub(super) fn is_coaxial(&self, circle: &CircleCurve) -> bool {
        circle.frame().axis().as_raw().cross(self.axis).norm() <= AXIS_PARALLEL_TOLERANCE
            && circle
                .center()
                .get()
                .vector_from(self.origin)
                .cross(self.axis)
                .norm()
                <= ANALYTIC_CURVE_ENDPOINT_TOLERANCE
    }

    /// The signed angle that the arc `[lo, hi]` of a coaxial circle turns
    /// when it starts at the end nearest to `start`.
    pub(super) fn coaxial_turn(
        &self,
        circle: &CircleCurve,
        [lo, hi]: [f64; 2],
        start: Point3,
    ) -> f64 {
        let forward = start.distance(circle_point_at(circle, lo))
            <= start.distance(circle_point_at(circle, hi));
        let axis_sign = if circle.frame().axis().as_raw().dot(self.axis) >= 0.0 {
            1.0
        } else {
            -1.0
        };
        let direction_sign = if forward { 1.0 } else { -1.0 };
        axis_sign * direction_sign * (hi - lo)
    }
}

/// One edge use of a boundary as a path in the chart.
pub(super) struct LoopEdge {
    /// The edge. A turn changes every use of it, so two turned arcs are never
    /// the same edge.
    pub(super) edge: usize,
    /// The angle that the path turns.
    pub(super) du: f64,
    /// The path, from the angle zero.
    pub(super) pts: Vec<[f64; 2]>,
    /// The path over the other arc, where the edge admits it.
    pub(super) flip: Option<Flip>,
}

/// The other arc between the end points of an edge.
pub(super) struct Flip {
    /// The interval of the other arc in the direction of the edge, so its end can
    /// be below its start.
    pub(super) range: [f64; 2],
    pub(super) du: f64,
    pub(super) pts: Vec<[f64; 2]>,
    /// The distance by which the arc leaves the face boxes, as read and as
    /// turned.
    pub(super) box_gap: [f64; 2],
}

impl LoopEdge {
    /// A path of sampled points that no other arc replaces.
    pub(super) fn sampled(edge: usize, (du, pts): (f64, Vec<[f64; 2]>)) -> Self {
        Self {
            edge,
            du,
            pts,
            flip: None,
        }
    }

    /// A straight path that turns by `du` between the heights of its ends.
    pub(super) fn straight(edge: usize, du: f64, start: [f64; 2], end: [f64; 2]) -> Self {
        Self::sampled(edge, (du, vec![[0.0, start[1]], [du, end[1]]]))
    }

    /// The path of an arc about the axis of the chart. `other` is the interval
    /// and the box distances of the other arc, which turns one turn the other
    /// way, where the edge admits it.
    pub(super) fn coaxial_arc(
        edge: usize,
        du: f64,
        start: [f64; 2],
        end: [f64; 2],
        other: Option<([f64; 2], [f64; 2])>,
    ) -> Self {
        let flip = other.map(|(range, box_gap)| {
            let du = if du > 0.0 { du - TAU } else { du + TAU };
            Flip {
                range,
                du,
                pts: vec![[0.0, start[1]], [du, end[1]]],
                box_gap,
            }
        });
        Self {
            flip,
            ..Self::straight(edge, du, start, end)
        }
    }

    /// The straight path of a line, the short way about the axis.
    pub(super) fn line(edge: usize, start: [f64; 2], end: [f64; 2]) -> Self {
        let du = (end[0] - start[0] + PI).rem_euclid(TAU) - PI;
        Self::straight(edge, du, start, end)
    }
}

/// One use of an edge in a boundary.
pub(super) struct BoundaryArc<'a> {
    pub(super) edge: usize,
    pub(super) curve: &'a CurveGeometry,
    /// The stated interval of the edge.
    pub(super) range: Option<[f64; 2]>,
    /// The end points of the edge.
    pub(super) ends: [Point3; 2],
    /// The end points in the direction of the boundary.
    pub(super) walk: [Point3; 2],
    /// The interval stays.
    pub(super) fixed: bool,
}

/// The path of `arc` in `chart`, with the other arc of a circle about the axis
/// or of an ellipse on a cylinder. `bounds` holds the boxes of the faces at the
/// edge. A circle or an ellipse without an interval takes the shorter of its
/// two arcs, and a spline its knot domain.
///
/// `None` where the edge has no interval or meets the axis.
pub(super) fn loop_edge(
    ctx: &DecodeContext<'_>,
    chart: &RevolutionChart,
    arc: &BoundaryArc<'_>,
    bounds: &[StandardFaceBounds],
) -> Result<Option<LoopEdge>, cadmpeg_core::CodecError> {
    let [start, end] = arc.walk;
    let (Some(start_uv), Some(end_uv)) = (chart.uv(start), chart.uv(end)) else {
        return Ok(None);
    };
    let solved = arc.curve.solved();
    if let Some(SolvedCurveGeometry::Line(_)) = solved {
        return Ok(Some(LoopEdge::line(arc.edge, start_uv, end_uv)));
    }
    let open = arc.ends[0].distance(arc.ends[1]) > ANALYTIC_CURVE_ENDPOINT_TOLERANCE;
    let arcs = solved
        .filter(|_| open)
        .and_then(|conic| conic_arcs(conic, arc.ends));
    let range = match (arc.range, arcs, solved) {
        (Some(range), ..) => range,
        (None, Some(arcs), _) => shorter_arc(arcs),
        (None, None, Some(SolvedCurveGeometry::Nurbs(nurbs))) => {
            nurbs.full_knot_endpoints().endpoints()
        }
        _ => return Ok(None),
    };
    let other = arcs
        .filter(|_| !arc.fixed)
        .map(|arcs| other_arc(arcs, range));
    if let Some(SolvedCurveGeometry::Circle(circle)) = solved {
        if open && chart.is_coaxial(circle) {
            let du = chart.coaxial_turn(circle, range, start);
            let excess = |range| circle_bounds_excess(circle, range, bounds);
            let other = other.map(|turned| (turned, [range, ordered_range(turned)].map(excess)));
            let edge = LoopEdge::coaxial_arc(arc.edge, du, start_uv, end_uv, other);
            return Ok(Some(edge));
        }
    }
    let Some(path) = sample_curve_uv(ctx, arc.curve, range, start, chart)? else {
        return Ok(None);
    };
    let mut edge = LoopEdge::sampled(arc.edge, path);
    if let (Some(SolvedCurveGeometry::Ellipse(ellipse)), Some(turned), true) =
        (solved, other, chart.is_cylinder)
    {
        let turned_range = ordered_range(turned);
        let excess = |range| ellipse_bounds_excess(ellipse, range, bounds);
        edge.flip =
            sample_curve_uv(ctx, arc.curve, turned_range, start, chart)?.map(|(du, pts)| Flip {
                range: turned,
                du,
                pts,
                box_gap: [range, turned_range].map(excess),
            });
    }
    Ok(Some(edge))
}

type SampledCurveUv = (f64, Vec<[f64; 2]>);

fn sample_curve_uv(
    ctx: &DecodeContext<'_>,
    curve: &CurveGeometry,
    range: [f64; 2],
    p_start: Point3,
    chart: &RevolutionChart,
) -> Result<Option<SampledCurveUv>, cadmpeg_core::CodecError> {
    const SAMPLES: u32 = 16;

    let point_at = |parameter| {
        let point = cadmpeg_ir::eval::decode::curve_point(ctx, curve, parameter);
        cadmpeg_ir::eval::finite_or_refusal(point)
    };
    let (Some(p_lo), Some(p_hi)) = (point_at(range[0])?, point_at(range[1])?) else {
        return Ok(None);
    };
    let (t0, t1) = if p_start.distance(p_lo.get()) <= p_start.distance(p_hi.get()) {
        (range[0], range[1])
    } else {
        (range[1], range[0])
    };
    let mut pts = Vec::with_capacity(usize::try_from(SAMPLES).unwrap_or(16) + 1);
    let mut prev_u: Option<f64> = None;
    let mut acc_u = 0.0_f64;
    for step in 0..=SAMPLES {
        let frac = f64::from(step) / f64::from(SAMPLES);
        let t = t0 + (t1 - t0) * frac;
        let Some(p) = point_at(t)? else {
            return Ok(None);
        };
        let Some([u, v]) = chart.uv(p.get()) else {
            return Ok(None);
        };
        if let Some(pu) = prev_u {
            let step_du = (u - pu + PI).rem_euclid(TAU) - PI;
            acc_u += step_du;
        }
        prev_u = Some(u);
        pts.push([acc_u, v]);
    }
    Ok(Some((acc_u, pts)))
}

/// The positions in `edges` of the one or two arcs to turn so that the boundary
/// stops turning about the axis. `None` when it does not turn once or twice.
///
/// A choice must give a boundary that neither crosses nor overlaps itself
/// within one turn. Where no one arc does, one arc is also taken when it alone
/// brings a boundary that left the face boxes back into them. Two turns are
/// solved only among at most 12 arcs.
pub(super) fn arcs_to_turn(edges: &[LoopEdge], limit: &WindingTolerance) -> Option<Vec<usize>> {
    let total_du: f64 = edges.iter().map(|e| e.du).sum();
    let turns = (total_du / TAU).round();
    if turns.abs() < 0.5 || (total_du - turns * TAU).abs() > limit.turn {
        return None;
    }
    let need: i32 = if (turns - 1.0).abs() < 0.1 {
        1
    } else if (turns + 1.0).abs() < 0.1 {
        -1
    } else if (turns - 2.0).abs() < 0.1 {
        2
    } else if (turns + 2.0).abs() < 0.1 {
        -2
    } else {
        return None;
    };

    // The arcs whose turn changes `total_du` by one turn against `need`.
    let want_delta = if need > 0 { -TAU } else { TAU };
    let candidates: Vec<(usize, &Flip)> = edges
        .iter()
        .enumerate()
        .filter_map(|(idx, e)| {
            let flip = e.flip.as_ref()?;
            ((flip.du - e.du - want_delta).abs() <= limit.flip).then_some((idx, flip))
        })
        .collect();
    let span_limit = TAU + limit.span;
    if need.abs() == 1 {
        let mut valid = Vec::new();
        let mut box_improved = Vec::new();
        for &(idx, flip) in &candidates {
            let eval = evaluate_uv_loop(edges, &[idx]);
            let [before, after] = flip.box_gap;
            if eval.u_span > span_limit {
                continue;
            }
            if !eval.has_crossing && !eval.has_overlap {
                valid.push((idx, after, eval.u_span));
            } else if before > 0.5 && after <= 0.05 * before {
                box_improved.push(idx);
            }
        }
        valid.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.2.total_cmp(&b.2)));
        match (valid.first(), box_improved.as_slice()) {
            (Some(&(idx, ..)), _) | (None, &[idx]) => Some(vec![idx]),
            _ => None,
        }
    } else if candidates.len() <= 12 {
        let mut valid = Vec::new();
        for (a, &(first, first_flip)) in candidates.iter().enumerate() {
            for &(second, second_flip) in &candidates[a + 1..] {
                if edges[first].edge == edges[second].edge {
                    continue;
                }
                let pair = [first, second];
                let eval = evaluate_uv_loop(edges, &pair);
                if !eval.has_crossing && !eval.has_overlap && eval.u_span <= span_limit {
                    let gap = first_flip.box_gap[1] + second_flip.box_gap[1];
                    valid.push((pair, gap, eval.u_span));
                }
            }
        }
        valid.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.2.total_cmp(&b.2)));
        valid.first().map(|(pair, ..)| pair.to_vec())
    } else {
        None
    }
}

struct UvLoopEval {
    u_span: f64,
    has_crossing: bool,
    has_overlap: bool,
}

fn evaluate_uv_loop(edges: &[LoopEdge], flip_indices: &[usize]) -> UvLoopEval {
    let mut cur_u = 0.0_f64;
    let mut min_u = 0.0_f64;
    let mut max_u = 0.0_f64;
    let mut edge_polys: Vec<Vec<[f64; 2]>> = Vec::with_capacity(edges.len());

    for (idx, edge) in edges.iter().enumerate() {
        let flipped = flip_indices.contains(&idx);
        let (du, local_pts) = match (&edge.flip, flipped) {
            (Some(flip), true) => (flip.du, flip.pts.as_slice()),
            _ => (edge.du, edge.pts.as_slice()),
        };
        let mut poly = Vec::with_capacity(local_pts.len());
        for &[lu, lv] in local_pts {
            let u = cur_u + lu;
            min_u = min_u.min(u);
            max_u = max_u.max(u);
            poly.push([u, lv]);
        }
        cur_u += du;
        edge_polys.push(poly);
    }

    let n = edge_polys.len();
    let mut has_crossing = false;
    let mut has_overlap = false;
    for i in 0..n {
        for j in (i + 1)..n {
            let adj = j == i + 1 || (i == 0 && j + 1 == n);
            let pi = &edge_polys[i];
            let pj = &edge_polys[j];
            // Check co-linear horizontal overlap at same v.
            if pi.len() == 2
                && pj.len() == 2
                && (pi[0][1] - pi[1][1]).abs() <= 1.0e-3
                && (pj[0][1] - pj[1][1]).abs() <= 1.0e-3
                && (pi[0][1] - pj[0][1]).abs() <= 1.0e-3
            {
                let lo_i = pi[0][0].min(pi[1][0]);
                let hi_i = pi[0][0].max(pi[1][0]);
                let lo_j = pj[0][0].min(pj[1][0]);
                let hi_j = pj[0][0].max(pj[1][0]);
                if hi_i.min(hi_j) - lo_i.max(lo_j) > 1.0e-3 {
                    has_overlap = true;
                }
            }
            if adj {
                continue;
            }
            for si in pi.windows(2) {
                for sj in pj.windows(2) {
                    if segments_properly_cross_2d(si[0], si[1], sj[0], sj[1]) {
                        has_crossing = true;
                    }
                }
            }
        }
    }

    UvLoopEval {
        u_span: max_u - min_u,
        has_crossing,
        has_overlap,
    }
}

fn segments_properly_cross_2d(p0: [f64; 2], p1: [f64; 2], q0: [f64; 2], q1: [f64; 2]) -> bool {
    let seg_p = [p1[0] - p0[0], p1[1] - p0[1]];
    let seg_q = [q1[0] - q0[0], q1[1] - q0[1]];
    let den = seg_p[0] * seg_q[1] - seg_p[1] * seg_q[0];
    if den.abs() <= SEGMENT_CROSSING_DENOM_TOLERANCE {
        return false;
    }
    let delta = [q0[0] - p0[0], q0[1] - p0[1]];
    let t_param = (delta[0] * seg_q[1] - delta[1] * seg_q[0]) / den;
    let u_param = (delta[0] * seg_p[1] - delta[1] * seg_p[0]) / den;
    t_param > 1.0e-3 && t_param < 1.0 - 1.0e-3 && u_param > 1.0e-3 && u_param < 1.0 - 1.0e-3
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use super::{arcs_to_turn, evaluate_uv_loop, Flip, LoopEdge, DOCUMENT_WINDING, ROW_WINDING};

    #[test]
    fn evaluate_uv_loop_rejects_overlap_and_accepts_repaired_winding() {
        let edges = vec![
            LoopEdge {
                edge: 0,
                du: 0.0,
                pts: vec![[0.0, 0.0], [0.0, 1.0]],
                flip: None,
            },
            LoopEdge {
                edge: 1,
                du: 1.0,
                pts: vec![[0.0, 1.0], [1.0, 1.0]],
                flip: Some(Flip {
                    range: [1.0, TAU],
                    du: 1.0 - TAU,
                    pts: vec![[0.0, 1.0], [1.0 - TAU, 1.0]],
                    box_gap: [0.0; 2],
                }),
            },
            LoopEdge {
                edge: 2,
                du: 0.0,
                pts: vec![[0.0, 1.0], [0.0, 0.0]],
                flip: None,
            },
            LoopEdge {
                edge: 3,
                du: TAU - 1.0,
                pts: vec![[0.0, 0.0], [TAU - 1.0, 0.0]],
                flip: Some(Flip {
                    range: [0.0, 1.0],
                    du: -1.0,
                    pts: vec![[0.0, 0.0], [-1.0, 0.0]],
                    box_gap: [0.0; 2],
                }),
            },
        ];
        let flip_short = evaluate_uv_loop(&edges, &[3]);
        assert!(!flip_short.has_crossing);
        assert!(!flip_short.has_overlap);
        assert!((flip_short.u_span - 1.0).abs() < 1.0e-12);
        let flip_long = evaluate_uv_loop(&edges, &[1]);
        assert!(!flip_long.has_crossing);
        assert!(!flip_long.has_overlap);
        assert!((flip_long.u_span - (TAU - 1.0)).abs() < 1.0e-12);
    }

    fn level(edge: usize, v: f64, du: f64, turned: Option<[f64; 2]>) -> LoopEdge {
        let other = turned.map(|box_gap| ([0.0, 1.0], box_gap));
        LoopEdge::coaxial_arc(edge, du, [0.0, v], [0.0, v], other)
    }

    #[test]
    fn the_choice_of_arcs_follows_the_limits_the_boxes_and_the_count() {
        let side = |edge, from: f64, to: f64| LoopEdge::straight(edge, 0.0, [0.0, from], [0.0, to]);
        // The sum misses one turn by 0.1.
        let near = [
            side(0, 0.0, 1.0),
            level(1, 1.0, 1.0, Some([0.0; 2])),
            side(2, 1.0, 0.0),
            level(3, 0.0, TAU - 1.1, None),
        ];
        assert_eq!(arcs_to_turn(&near, &ROW_WINDING), None);
        assert_eq!(arcs_to_turn(&near, &DOCUMENT_WINDING), Some(vec![1]));

        // Both arcs close the boundary. The box distance decides before the span.
        let two = |first_gap: f64, second_gap: f64| {
            [
                side(0, 0.0, 1.0),
                level(1, 1.0, 1.0, Some([0.0, first_gap])),
                side(2, 1.0, 0.0),
                level(3, 0.0, TAU - 1.0, Some([0.0, second_gap])),
            ]
        };
        assert_eq!(arcs_to_turn(&two(0.0, 0.0), &ROW_WINDING), Some(vec![3]));
        assert_eq!(arcs_to_turn(&two(0.0, 0.1), &ROW_WINDING), Some(vec![1]));

        // The turned arc overlaps the other, so only its box takes it.
        let overlapping = |box_gap| {
            [
                level(0, 0.0, 1.0, Some(box_gap)),
                level(1, 0.0, TAU - 1.0, None),
            ]
        };
        assert_eq!(arcs_to_turn(&overlapping([0.0; 2]), &ROW_WINDING), None);
        assert_eq!(
            arcs_to_turn(&overlapping([1.0, 0.01]), &ROW_WINDING),
            Some(vec![0])
        );

        let twice = |count: u32| {
            (0..count)
                .map(|edge| {
                    level(
                        usize::try_from(edge).expect("small count"),
                        f64::from(edge),
                        2.0 * TAU / f64::from(count),
                        Some([0.0; 2]),
                    )
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            arcs_to_turn(&twice(12), &ROW_WINDING).map(|arcs| arcs.len()),
            Some(2)
        );
        assert_eq!(arcs_to_turn(&twice(13), &ROW_WINDING), None);
    }
}
