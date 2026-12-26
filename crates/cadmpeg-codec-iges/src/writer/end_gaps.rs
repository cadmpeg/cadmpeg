// SPDX-License-Identifier: Apache-2.0
//! Edges whose vertices lie beside the ends of their curve. Another kernel
//! keeps such a gap as the tolerance of a vertex, and a document can hold it
//! without one. IGES has no vertex tolerance, and an edge whose vertices are
//! not on its curve costs its face, so a small gap is stated as the tolerance
//! of the edge, which the minimum resolution of the file then covers.
//!
//! The rounding that two positions may differ by grows with their distance from
//! the origin. A transform changes that distance, so an edge of a document with
//! placed bodies states a gap that is rounding only at its present place.

use std::borrow::Cow;

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::EvaluationFailure;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::CadIr;

use super::records::TopologyIndex;
use super::{
    close_point_with_tolerance, topology_edge_explicit_tolerance,
    WRITER_ENDPOINT_RELATIVE_TOLERANCE,
};
use crate::loss::IgesLossCode;

/// The widest gap in millimeters that is a tolerance and no other place.
// resource-cap: MAX_GAP_MM = N
const MAX_GAP_MM: f64 = 1e-2;
/// Room for the rounding when a transform moves the vertex and the curve.
const ROUNDING_MM: f64 = 1e-9;

pub(super) fn end_gaps_as_tolerances<'ir>(
    ctx: &DecodeContext<'_>,
    ir: &'ir CadIr,
) -> Result<(Cow<'ir, CadIr>, Vec<LossNote>), ResourceLimit> {
    let index = ModelIndex::new_model_only(ir);
    let topology = TopologyIndex::new(ir);
    let is_placed = (ir.geometry.bodies.iter()).any(|body| body.transform.is_some());
    let mut raised = Vec::new();
    for (at, edge) in ir.geometry.edges.iter().enumerate() {
        let (Some(curve), Some(range), Some(ends)) =
            (edge.curve(), edge.param_range(), edge.ends.as_ref())
        else {
            continue;
        };
        let stated = topology_edge_explicit_tolerance(&topology, edge);
        let mut widest = None::<f64>;
        let mut is_rounding = true;
        for (vertex, parameter) in [(&ends.start, range.get()[0]), (&ends.end, range.get()[1])] {
            let Some((position, _)) = index.vertex_position(vertex.as_str()) else {
                continue;
            };
            let end = match cadmpeg_ir::eval::model_curve_point_by_id(
                EvaluationAdmission::Write(ctx),
                &index,
                curve,
                parameter,
            ) {
                Ok(end) => end.get(),
                Err(EvaluationFailure::ResourceLimit(limit)) => return Err(limit),
                Err(_) => continue,
            };
            let gap = position.distance(end);
            let is_close = close_point_with_tolerance(*position, end, stated);
            if !is_close || is_placed && gap > stated.max(WRITER_ENDPOINT_RELATIVE_TOLERANCE) {
                widest = Some(widest.map_or(gap, |widest| widest.max(gap)));
                is_rounding &= is_close;
            }
        }
        if let Some(tolerance) = widest
            .filter(|gap| *gap <= MAX_GAP_MM)
            .and_then(|gap| PositiveLength::new(gap + ROUNDING_MM))
        {
            raised.push((at, tolerance, is_rounding));
        }
    }
    if raised.is_empty() {
        return Ok((Cow::Borrowed(ir), Vec::new()));
    }
    let mut result = ir.clone();
    let mut losses = Vec::new();
    for (at, tolerance, is_rounding) in raised {
        let edge = &mut result.geometry.edges[at];
        edge.tolerance = Some(tolerance);
        if is_rounding {
            continue;
        }
        losses.push(IgesLossCode::VertexToleranceWidened.note(format!(
            "edge {}: a vertex lies {} mm from the end of its curve, and the edge takes that tolerance",
            edge.id,
            tolerance.get()
        )));
    }
    Ok((Cow::Owned(result), losses))
}
