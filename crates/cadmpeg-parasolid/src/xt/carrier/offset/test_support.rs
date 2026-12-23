// SPDX-License-Identifier: Apache-2.0
//! Session-backed entry points for offset-surface tests.

use super::{
    certified_offset_cache_fit_with_budget, offset_parameterization,
    offset_surface_parameters_with_tolerance_with_index_and_budget, OffsetSamples,
};
use crate::xt::carrier::geometry_work::{GeometryWorkBudget, MAX_ADAPTIVE_GEOMETRY_WORK};
use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::SurfaceGeometry;
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::scalar::NonNegativeLength;

/// Session-backed test entry point for the offset cache fit.
pub fn certified_offset_cache_fit(
    ctx: &DecodeContext<'_>,
    support: &SurfaceGeometry,
    candidate: &SurfaceGeometry,
    distance: f64,
    tolerance: NonNegativeLength,
) -> Result<Option<f64>, ResourceLimit> {
    if offset_parameterization(support)
        .is_none_or(|shared| offset_parameterization(candidate) != Some(shared))
    {
        return Ok(None);
    }
    let geometry_budget = GeometryWorkBudget::from_context(ctx, MAX_ADAPTIVE_GEOMETRY_WORK);
    let (Ok(support_id), Ok(candidate_id)) = (
        SurfaceId::mint("test:model:entity#synthetic:offset-support"),
        SurfaceId::mint("test:model:entity#synthetic:offset-candidate"),
    ) else {
        return Ok(None);
    };
    certified_offset_cache_fit_with_budget(
        (&support_id, support),
        (&candidate_id, candidate),
        distance,
        tolerance,
        &mut OffsetSamples::default(),
        &geometry_budget,
    )
}

/// Session-backed test entry point for offset-surface parameters.
pub fn offset_surface_parameters(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    surface: &SurfaceId,
    point: Point3,
    seed: Option<Point2>,
) -> Result<Option<Point2>, ResourceLimit> {
    offset_surface_parameters_with_tolerance(ctx, ir, surface, point, seed, None)
}

/// Session-backed test entry point for offset-surface parameters with a tolerance.
pub fn offset_surface_parameters_with_tolerance(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    surface: &SurfaceId,
    point: Point3,
    seed: Option<Point2>,
    fit_tolerance: Option<f64>,
) -> Result<Option<Point2>, ResourceLimit> {
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
    let geometry_budget = GeometryWorkBudget::from_context(ctx, MAX_ADAPTIVE_GEOMETRY_WORK);
    offset_surface_parameters_with_tolerance_with_index_and_budget(
        &index,
        surface,
        point,
        seed,
        fit_tolerance,
        &geometry_budget,
    )
}

/// Session-backed test entry point for continued intersection parameters.
#[cfg(test)]
pub fn continue_surface_intersection_parameters(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    surfaces: [&SurfaceId; 2],
    chart: &[Point3],
    fit_tolerance: f64,
) -> Option<[Vec<Point2>; 2]> {
    let geometry_budget = GeometryWorkBudget::from_context(ctx, MAX_ADAPTIVE_GEOMETRY_WORK);
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
    let wave_grids = std::collections::BTreeMap::new();
    let mut blend_parameter_grids = crate::xt::carrier::support_uv::LaneGrids::new(&wave_grids);
    super::continue_surface_intersection_parameters_with_index_and_seeds_and_budget_and_grid_cache(
        &index,
        surfaces,
        chart,
        fit_tolerance,
        [None, None],
        &geometry_budget,
        &mut blend_parameter_grids,
    )
    .unwrap_or_else(|error| panic!("evaluation stays within session limits: {error:?}"))
}
