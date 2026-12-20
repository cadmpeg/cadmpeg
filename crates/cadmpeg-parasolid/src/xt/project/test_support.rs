// SPDX-License-Identifier: Apache-2.0
//! Session-backed entry points for edge-range orientation tests.

use super::{orient_edge_range_for_geometry_with_budget, CurvePointCache, EdgeGeometryRange};
use crate::xt::carrier::geometry_work::{GeometryWorkBudget, MAX_ADAPTIVE_GEOMETRY_WORK};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{CurveId, VertexId};

/// Session-backed entry point for orienting an edge range against its curve.
pub fn orient_edge_range(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    curve: &CurveId,
    range: [f64; 2],
    start: &VertexId,
    end: &VertexId,
    edge_tolerance: Option<f64>,
) -> Result<Option<([f64; 2], bool)>, CodecError> {
    let geometry_budget = GeometryWorkBudget::from_context(ctx, MAX_ADAPTIVE_GEOMETRY_WORK);
    let Some(carrier) = ir
        .geometry
        .curves
        .iter()
        .find(|candidate| candidate.id == *curve)
    else {
        return Ok(None);
    };
    let geometry = &carrier.geometry;
    let vertex_position = |vertex: &VertexId| {
        let vertex = ir
            .geometry
            .vertices
            .iter()
            .find(|candidate| candidate.id == *vertex)?;
        let point = ir
            .geometry
            .points
            .iter()
            .find(|candidate| candidate.id == vertex.point)?;
        Some((
            point.position().get(),
            vertex
                .tolerance
                .map(cadmpeg_ir::scalar::PositiveLength::get),
        ))
    };
    let (Some((start_position, start_tolerance)), Some((end_position, end_tolerance))) =
        (vertex_position(start), vertex_position(end))
    else {
        return Ok(None);
    };
    let procedural_curve = ir
        .geometry
        .procedural_curves
        .iter()
        .any(|procedural| ir.geometry.procedural_curve_owner(&procedural.id) == Some(curve));
    let mut curve_point_cache = CurvePointCache::default();
    orient_edge_range_for_geometry_with_budget(
        &EdgeGeometryRange {
            geometry,
            curve,
            range,
            start_position,
            start_tolerance,
            end_position,
            end_tolerance,
            edge_tolerance,
            cache_fit_tolerance: None,
            document_tolerance: ir.tolerances.linear.get(),
            procedural_curve,
        },
        &mut curve_point_cache,
        &geometry_budget,
    )
}
