// SPDX-License-Identifier: Apache-2.0
//! Point witnesses of chart lanes on exact supports.

use super::*;
use crate::xt::emitted::carrier::LINEAR_RESOLUTION_MM;
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
use cadmpeg_ir::geometry::legacy_cache::LegacyCache;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
use cadmpeg_ir::geometry::pcurve::{LinePcurve, PcurveGeometry};
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::{Curve, CurveGeometry, ProceduralCurve, SolvedCurveGeometry, Surface};
use cadmpeg_ir::ids::{CurveId, ProceduralCurveId};
use cadmpeg_ir::math::Vector3;

const CHORDAL_ERROR: f64 = 0.2;

fn chart() -> (
    CadIr,
    ProceduralCurveId,
    super::super::PendingExt11SupportUv,
) {
    let nurbs = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 0.5, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceLanes::new(
            [0.0, 0.0, 1.0]
                .into_iter()
                .map(|x| vec![Point3::new(x, 0.0, 0.0), Point3::new(x, 1.0, 0.0)])
                .collect(),
            None,
        ),
        false,
    )
    .unwrap();
    let surfaces = [
        Surface::new(
            SurfaceId::mint("test:model:surface#patch").unwrap(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)),
        ),
        Surface::new(
            SurfaceId::mint("test:model:surface#plane").unwrap(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                PlaneSurface::try_new(
                    Point3::new(0.0, 0.04, 0.0),
                    Vector3::new(0.0, 1.0, 0.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap(),
            )),
        ),
    ];
    let points = vec![Point3::new(0.08, 0.04, 0.0), Point3::new(0.24, 0.04, 0.0)];
    let curve = CurveId::mint("test:model:curve#chart").unwrap();
    let construction = ProceduralCurveId::mint("test:model:intersection#chart").unwrap();
    let mut ir = CadIr::empty();
    let context = IntcurveSupportContext::try_new(
        surfaces.each_ref().map(|surface| IntcurveSupportSide {
            surface: Some(surface.id.clone()),
            ..IntcurveSupportSide::new()
        }),
        [0.0, 1.0],
        [Vec::new(), Vec::new(), Vec::new()],
    )
    .unwrap();
    ir.geometry.surfaces.extend(surfaces);
    ir.geometry.curves.push(Curve::new(
        curve.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            NurbsCurve::from_lanes(1, vec![0.0, 0.0, 1.0, 1.0], points.clone(), None, false)
                .unwrap(),
        )),
    ));
    ir.geometry
        .add_procedural_curve(
            &curve,
            ProceduralCurve::new(
                construction.clone(),
                ProceduralCurveDefinition::Intersection {
                    context,
                    asm: None,
                    cache: Some(LegacyCache::try_new(CHORDAL_ERROR).unwrap()),
                },
            ),
        )
        .unwrap();
    let pending = (
        construction.clone(),
        super::super::ChartSamples::from_test_values(points, vec![0.0, 1.0]).unwrap(),
        CHORDAL_ERROR,
        super::super::SerializedSupportUv::from_values([None, None]),
    );
    (ir, construction, pending)
}

fn assert_chart_points_hold(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &CadIr,
    pending: &super::super::PendingExt11SupportUv,
) {
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
    let procedural = &ir.geometry.procedural_curves[0];
    let ProceduralCurveDefinition::Intersection { context, .. } = procedural.definition() else {
        panic!("intersection context");
    };
    for side in context.sides() {
        let pcurve = side.pcurve.as_ref().unwrap();
        let surface = side.surface.as_ref().unwrap();
        let geometry = &index
            .surfaces(surface.as_str(), cadmpeg_ir::index::StandardIndex)
            .unwrap()
            .geometry;
        let budget = GeometryWorkBudget::from_context(ctx, 1 << 20);
        for (parameter, expected) in pending.1.parameters().into_iter().zip(pending.1.points()) {
            let uv = cadmpeg_ir::eval::decode::pcurve_uv(ctx, &pcurve.geometry, parameter).unwrap();
            let actual =
                super::super::super::blend::decoded_surface_point_with_geometry_and_budget(
                    &index, surface, geometry, uv.u, uv.v, 0, &budget,
                )
                .unwrap()
                .unwrap();
            assert!(actual.distance(expected) <= LINEAR_RESOLUTION_MM);
        }
    }
}

#[test]
fn a_corner_seed_cannot_use_the_chordal_error_as_a_point_allowance() {
    crate::test_support::with_decode_context(|ctx| {
        let (mut ir, _, mut pending) = chart();
        pending.3 = super::super::SerializedSupportUv::from_values([
            Some(vec![[0.0, 0.0], [0.62, 0.04]]),
            None,
        ]);
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) =
            &ir.geometry.surfaces[0].geometry
        else {
            panic!("a spline support");
        };
        let budget = WorkBudget::new(1 << 20);
        let corner = super::super::super::nurbs_fit::fit_nurbs_surface_parameter_locally(
            ctx,
            nurbs,
            pending.1.endpoints()[0],
            Some(Point2::new(0.0, 0.0)),
            CHORDAL_ERROR,
            &budget,
        )
        .unwrap()
        .unwrap();
        assert_eq!(corner.get(), Point2::new(0.0, 0.0));
        super::complete(ctx, &mut ir, &pending, 1 << 16);
        assert_chart_points_hold(ctx, &ir, &pending);
    });
}

#[test]
fn an_unseeded_chart_point_refines_a_coarse_domain_corner() {
    crate::test_support::with_decode_context(|ctx| {
        let (ir, _, _) = chart();
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        let surface = &ir.geometry.surfaces[0];
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) = &surface.geometry else {
            panic!("a spline support");
        };
        let target = Point3::new(0.01, 0.01, 0.0);
        let budget = GeometryWorkBudget::from_context(ctx, 1 << 20);
        let parameters = unseeded_nurbs_surface_parameters_with_index_and_budget(
            &index,
            &surface.id,
            &surface.geometry,
            nurbs,
            target,
            CHORDAL_ERROR,
            &budget,
        )
        .unwrap()
        .unwrap();
        let actual = super::super::super::blend::decoded_surface_point_with_geometry_and_budget(
            &index,
            &surface.id,
            &surface.geometry,
            parameters.u,
            parameters.v,
            0,
            &budget,
        )
        .unwrap()
        .unwrap();
        assert!(actual.distance(target) <= LINEAR_RESOLUTION_MM);
    });
}

#[test]
fn a_two_point_chart_checks_the_far_end_of_each_existing_pcurve() {
    crate::test_support::with_decode_context(|ctx| {
        for spline_lane in [false, true] {
            let (mut ir, _, pending) = chart();
            let samples: Vec<_> = (0..=16).map(|node| f64::from(node) / 16.0).collect();
            let controls: Vec<_> = samples
                .iter()
                .map(|t| Point2::new(0.54 + 0.04 * t, 0.04))
                .collect();
            let patch_lane =
                super::super::linear_pcurve_geometry(&samples, &controls, [None, None]).unwrap();
            let plane_lane = if spline_lane {
                let controls: Vec<_> = samples
                    .iter()
                    .map(|t| Point2::new(0.08 + 0.08 * t, 0.0))
                    .collect();
                super::super::linear_pcurve_geometry(&samples, &controls, [None, None]).unwrap()
            } else {
                PcurveGeometry::Line(
                    LinePcurve::try_new(Point2::new(0.08, 0.0), Point2::new(0.08, 0.0)).unwrap(),
                )
            };
            let context = ir.geometry.procedural_curves[0]
                .intersection_context_mut()
                .unwrap();
            context.set_unmapped_pcurve(0, Some(patch_lane));
            context.set_unmapped_pcurve(1, Some(plane_lane));
            let budget = GeometryWorkBudget::from_context(ctx, 1 << 24);
            let support = WorkBudget::new(1 << 16);
            super::super::invalidate_inconsistent_support_uv_with_validated_lanes_and_status(
                ctx,
                &mut ir,
                std::slice::from_ref(&pending),
                &BTreeSet::new(),
                &support,
                &budget,
                None,
            )
            .unwrap();
            let context = ir.geometry.procedural_curves[0]
                .intersection_context_mut()
                .unwrap();
            assert!(context.sides().iter().all(|side| side.pcurve.is_none()));
            super::complete(ctx, &mut ir, &pending, 1 << 16);
            assert_chart_points_hold(ctx, &ir, &pending);
        }
    });
}
