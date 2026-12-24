// SPDX-License-Identifier: Apache-2.0
//! Certified local NURBS fits before complete surface inversion.

use super::blend::{SurfaceFit, SurfaceFitQuery};
use super::geometry_work::GeometryWorkBudget;
use cadmpeg_core::decode::{DecodeContext, ResourceLimit, WorkBudget};
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::units::FinitePoint2;

/// Fit a stored support or contact point to `surface`, the carrier of the
/// model surface `id`. `budget` keeps each fit it completes, and the same fit
/// under it charges nothing more.
pub(crate) fn fit_nurbs_surface_parameter(
    id: &SurfaceId,
    surface: &NurbsSurface,
    point: Point3,
    seed: Option<Point2>,
    tolerance: f64,
    budget: &GeometryWorkBudget<'_>,
) -> Result<Option<FinitePoint2>, ResourceLimit> {
    let query = SurfaceFitQuery::new(id, point, seed, tolerance);
    let known = budget.blend_frame_cache().borrow_mut().surface_fit(query);
    if let Some(SurfaceFit(parameter)) = known {
        return Ok(parameter);
    }
    let parameter =
        search_nurbs_surface_parameter(budget.ctx, surface, point, seed, tolerance, budget)?;
    if !budget.exhausted() && budget.ctx.resource_refusal().is_none() {
        budget
            .blend_frame_cache()
            .borrow_mut()
            .remember_surface_fit(query, SurfaceFit(parameter));
    }
    Ok(parameter)
}

/// A local branch needs only a forward residual certificate; a failed local
/// fit retains the complete search.
pub(super) fn search_nurbs_surface_parameter(
    ctx: &DecodeContext<'_>,
    surface: &NurbsSurface,
    point: Point3,
    seed: Option<Point2>,
    tolerance: f64,
    budget: &WorkBudget,
) -> Result<Option<FinitePoint2>, ResourceLimit> {
    super::geometry_work::projections::solve(ctx, surface, point, seed, tolerance, budget, |work| {
        let local =
            fit_nurbs_surface_parameter_locally(ctx, surface, point, seed, tolerance, work)?;
        if local.is_some() {
            return Ok(local);
        }
        cadmpeg_ir::eval::nurbs_surface_parameter_within_tolerance_with_budget(
            ctx, surface, point, seed, tolerance, work,
        )
    })
}

/// Return a forward-certified local candidate without starting a complete
/// search. Callers with several stored seeds can try all local branches first.
pub(crate) fn fit_nurbs_surface_parameter_locally(
    ctx: &DecodeContext<'_>,
    surface: &NurbsSurface,
    point: Point3,
    seed: Option<Point2>,
    tolerance: f64,
    budget: &WorkBudget,
) -> Result<Option<FinitePoint2>, ResourceLimit> {
    if !tolerance.is_finite() || tolerance < 0.0 {
        return Ok(None);
    }
    finite_or_refusal(
        EvaluationAdmission::Decode(ctx).within_work_slice(budget, |admission| {
            cadmpeg_ir::eval::nurbs_surface_parameter_fit_near_point(
                admission, surface, point, seed, tolerance,
            )
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::{
        fit_nurbs_surface_parameter, fit_nurbs_surface_parameter_locally,
        search_nurbs_surface_parameter,
    };
    use crate::xt::carrier::geometry_work::GeometryWorkBudget;
    use cadmpeg_core::decode::WorkBudget;
    use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
    use cadmpeg_ir::ids::SurfaceId;
    use cadmpeg_ir::math::{Point2, Point3};

    const EPS_FIT: f64 = 1.0e-10;

    fn surface(u_knots: Vec<f64>, x_coordinates: &[f64]) -> NurbsSurface {
        NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(1, u_knots, false),
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsSurfaceLanes::new(
                x_coordinates
                    .iter()
                    .map(|&x| vec![Point3::new(x, 0.0, 0.0), Point3::new(x, 1.0, 0.0)])
                    .collect(),
                None,
            ),
            false,
        )
        .expect("valid surface")
    }

    #[test]
    fn local_fit_certifies_an_unseeded_point_in_a_small_work_slice() {
        let surface = surface(vec![0.0, 0.0, 1.0, 1.0], &[0.0, 1.0]);
        crate::test_support::with_decode_context(|ctx| {
            let budget = WorkBudget::new(10_000);
            let parameters = search_nurbs_surface_parameter(
                ctx,
                &surface,
                Point3::new(0.3, 0.7, 0.0),
                None,
                EPS_FIT,
                &budget,
            )
            .expect("bounded search")
            .expect("forward-certified point");
            assert!((parameters.u - 0.3).abs() <= EPS_FIT);
            assert!((parameters.v - 0.7).abs() <= EPS_FIT);
            assert!(budget.consumed() > 0);
            assert!(budget.remaining() > 0);
        });
    }

    #[test]
    fn stored_fit_seed_does_not_require_newton_derivatives() {
        let surface = surface(vec![0.0, 0.0, 1.0, 1.0], &[0.0, 1.0]);
        crate::test_support::with_decode_context(|ctx| {
            let budget = WorkBudget::new(128);
            let parameters = search_nurbs_surface_parameter(
                ctx,
                &surface,
                Point3::new(0.3, 0.7, 0.0),
                Some(Point2::new(0.3, 0.7)),
                EPS_FIT,
                &budget,
            )
            .expect("point evaluation fits the slice")
            .expect("stored seed fits");
            assert_eq!(parameters.get(), Point2::new(0.3, 0.7));
        });
    }

    #[test]
    fn failed_local_branch_keeps_the_complete_search() {
        let surface = surface(vec![0.0, 0.0, 0.5, 1.0, 1.0], &[0.0, 0.0, 1.0]);
        crate::test_support::with_decode_context(|ctx| {
            let budget = WorkBudget::new(2_000_000);
            let parameters = search_nurbs_surface_parameter(
                ctx,
                &surface,
                Point3::new(0.8, 0.3, 0.0),
                Some(Point2::new(0.1, 0.3)),
                EPS_FIT,
                &budget,
            )
            .expect("bounded search")
            .expect("complete search reaches the nondegenerate span");
            assert!((parameters.u - 0.9).abs() <= EPS_FIT);
            assert!((parameters.v - 0.3).abs() <= EPS_FIT);
        });
    }

    #[test]
    fn failed_stored_seed_leaves_work_for_other_local_branches() {
        let surface = surface(vec![0.0, 0.0, 0.5, 1.0, 1.0], &[0.0, 0.0, 1.0]);
        crate::test_support::with_decode_context(|ctx| {
            let budget = WorkBudget::new(10_000);
            assert!(fit_nurbs_surface_parameter_locally(
                ctx,
                &surface,
                Point3::new(0.8, 0.3, 0.0),
                Some(Point2::new(0.1, 0.3)),
                EPS_FIT,
                &budget,
            )
            .expect("local branch stays bounded")
            .is_none());
            assert!(fit_nurbs_surface_parameter_locally(
                ctx,
                &surface,
                Point3::new(0.8, 0.3, 0.0),
                Some(Point2::new(0.9, 0.3)),
                EPS_FIT,
                &budget,
            )
            .expect("later stored seed can still be tried")
            .is_some());
        });
    }

    #[test]
    fn local_inverse_without_a_fit_certificate_is_rejected() {
        let surface = surface(vec![0.0, 0.0, 1.0, 1.0], &[0.0, 1.0]);
        crate::test_support::with_decode_context(|ctx| {
            let budget = WorkBudget::new(2_000_000);
            assert!(search_nurbs_surface_parameter(
                ctx,
                &surface,
                Point3::new(0.3, 0.7, 0.2),
                Some(Point2::new(0.3, 0.7)),
                0.1,
                &budget,
            )
            .expect("bounded search")
            .is_none());
        });
    }

    #[test]
    fn a_budget_pays_once_for_each_fit() {
        let surface = surface(vec![0.0, 0.0, 1.0, 1.0], &[0.0, 1.0]);
        let id = SurfaceId::mint("test:model:surface#1").expect("identity grammar");
        crate::test_support::with_decode_context(|ctx| {
            let budget = GeometryWorkBudget::from_context(ctx, 2_000_000);
            let fit = |point, seed, budget: &GeometryWorkBudget<'_>| {
                fit_nurbs_surface_parameter(&id, &surface, point, seed, EPS_FIT, budget)
                    .expect("bounded search")
            };
            let on = Point3::new(0.3, 0.7, 0.0);
            let off = Point3::new(0.3, 0.7, 0.2);
            for point in [on, off] {
                let first = fit(point, None, &budget);
                assert_eq!(first.is_some(), point == on);
                let paid = budget.consumed();
                assert!(paid > 0);
                assert_eq!(fit(point, None, &budget), first);
                assert_eq!(fit(point, None, &budget.child_slice(1)), first);
                assert_eq!(budget.consumed(), paid);
            }
            let paid = budget.consumed();
            fit(on, Some(Point2::new(0.3, 0.7)), &budget);
            assert!(budget.consumed() > paid);

            let other = GeometryWorkBudget::from_context(ctx, 2_000_000);
            fit(on, None, &other);
            assert!(other.consumed() > 0);
        });
    }

    #[test]
    fn a_budget_forgets_a_fit_that_its_work_cut_short() {
        let surface = surface(vec![0.0, 0.0, 1.0, 1.0], &[0.0, 1.0]);
        let id = SurfaceId::mint("test:model:surface#1").expect("identity grammar");
        crate::test_support::with_decode_context(|ctx| {
            let budget = GeometryWorkBudget::from_context(ctx, 2_000_000);
            let fit = |budget: &GeometryWorkBudget<'_>| {
                let point = Point3::new(0.3, 0.7, 0.0);
                fit_nurbs_surface_parameter(&id, &surface, point, None, EPS_FIT, budget)
                    .expect("bounded search")
            };
            let slice = budget.child_slice(1);
            assert!(fit(&slice).is_none());
            assert!(slice.exhausted());
            assert!(fit(&budget).is_some());
        });
    }
}
