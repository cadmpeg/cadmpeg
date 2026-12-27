// SPDX-License-Identifier: Apache-2.0
//! Vertices that lie apart from the ends of the curves of their edges.
//!
//! A Type 504 edge names its vertices by pointer, so a distance between a
//! vertex and the end of the edge curve does not put the topology in doubt. The
//! vertex takes the distance as its tolerance while that tolerance leaves the
//! two ends of each edge apart.

use super::super::curve_uses::{agreed_range, AgreedRange};
use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::eval::decode::{curve_point_solved, outer_refusal};
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector};
use std::collections::BTreeMap;

/// A Type 502 list and the position of the vertex in it.
type VertexKey = (u32, usize);

struct EdgeReach {
    vertices: [VertexKey; 2],
    reach: f64,
}

#[derive(Default)]
pub(super) struct VertexGaps {
    gaps: BTreeMap<VertexKey, f64>,
    edges: Vec<EdgeReach>,
}

impl VertexGaps {
    /// The range of an edge on its curve, with the distances of its vertices
    /// from the two ends. A range that meets both vertices comes first. The
    /// range that does not meet them must be the only one on the curve.
    pub(super) fn agreed_range<I: Iterator<Item = FiniteVector<2>>>(
        &mut self,
        ctx: &DecodeContext<'_>,
        geometry: &SolvedCurveGeometry,
        ranges: impl Fn() -> I,
        vertices: [(VertexKey, Point3); 2],
        resolution: f64,
    ) -> Result<AgreedRange<()>, ResourceLimit> {
        let points = vertices.map(|(_, point)| point);
        let meeting = ranges().map(|range| (range, Some(points), ()));
        let agreed = match agreed_range(ctx, geometry, meeting, resolution)? {
            AgreedRange::Unstated => {
                let stated = ranges().map(|range| (range, None, ()));
                agreed_range(ctx, geometry, stated, resolution)?
            }
            agreed => agreed,
        };
        let AgreedRange::Stated(range, ()) = agreed else {
            return Ok(agreed);
        };
        let point_at = |parameter: f64| -> Result<Option<Point3>, ResourceLimit> {
            Ok(
                finite_or_refusal(outer_refusal(curve_point_solved(ctx, geometry, parameter))?)?
                    .map(FinitePoint3::get),
            )
        };
        let [start, end] = range.get();
        let [(start_key, start_point), (end_key, end_point)] = vertices;
        let (Some(curve_start), Some(curve_end), Some(middle)) = (
            point_at(start)?,
            point_at(end)?,
            point_at(start.midpoint(end))?,
        ) else {
            return Ok(AgreedRange::Unstated);
        };
        for (key, gap) in [
            (start_key, curve_start.distance(start_point)),
            (end_key, curve_end.distance(end_point)),
        ] {
            if gap > resolution {
                let widest = self.gaps.entry(key).or_insert(gap);
                *widest = widest.max(gap);
            }
        }
        let far_point = if start_key == end_key {
            middle
        } else {
            end_point
        };
        self.edges.push(EdgeReach {
            vertices: [start_key, end_key],
            reach: start_point.distance(far_point),
        });
        Ok(agreed)
    }

    pub(super) fn gap(&self, vertex: VertexKey) -> Option<f64> {
        self.gaps.get(&vertex).copied()
    }

    pub(super) fn count(&self) -> usize {
        self.gaps.len()
    }

    pub(super) fn widest(&self) -> f64 {
        self.gaps.values().copied().fold(0.0, f64::max)
    }

    /// Whether the tolerance balls of the two vertices of each edge stay
    /// disjoint. A closed edge has one vertex, and its middle stays outside the
    /// ball.
    pub(super) fn keep_edge_ends_apart(&self) -> bool {
        self.edges.iter().all(|edge| {
            let [start, end] = edge.vertices.map(|vertex| self.gap(vertex).unwrap_or(0.0));
            let covered = start + end;
            covered == 0.0 || covered < edge.reach
        })
    }
}
