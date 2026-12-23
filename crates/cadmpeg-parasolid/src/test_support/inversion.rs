// SPDX-License-Identifier: Apache-2.0
//! Round trips through a surface parameter inversion.

use crate::xt::carrier::geometry_work::{GeometryWorkBudget, MAX_ADAPTIVE_GEOMETRY_WORK};
use cadmpeg_core::decode::ResourceLimit;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::model_surface_point_by_id;
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::{Point2, Point3};

/// The parameters `parameters` finds for the point of `surface` at `uv`. Found
/// parameters must map back to that point within `fit_tolerance`.
pub(crate) fn invert_surface_point(
    ir: &CadIr,
    surface: &SurfaceId,
    uv: Point2,
    seed: Option<Point2>,
    fit_tolerance: f64,
    parameters: impl FnOnce(
        &ModelIndex<'_>,
        &SurfaceId,
        Point3,
        Option<Point2>,
        f64,
        &GeometryWorkBudget<'_>,
    ) -> Result<Option<Point2>, ResourceLimit>,
) -> Option<Point2> {
    crate::test_support::with_decode_context(|ctx| {
        let index = ModelIndex::new_model_only(ir);
        let point =
            model_surface_point_by_id(EvaluationAdmission::Standard, &index, surface, uv.u, uv.v)
                .expect("the surface evaluates")
                .get();
        let budget = GeometryWorkBudget::from_context(ctx, MAX_ADAPTIVE_GEOMETRY_WORK);
        let found = parameters(&index, surface, point, seed, fit_tolerance, &budget)
            .expect("evaluation stays within session limits")?;
        let image = model_surface_point_by_id(
            EvaluationAdmission::Standard,
            &index,
            surface,
            found.u,
            found.v,
        )
        .expect("the found parameters evaluate")
        .get();
        assert!(Point3::distance(image, point) <= fit_tolerance);
        Some(found)
    })
}
