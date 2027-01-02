// SPDX-License-Identifier: Apache-2.0
//! Decode-owner unit tests.

use super::EPS_TOPOLOGY_TOLERANCE;
use crate::xt::carrier::blend::{
    blend_surface_parameters, blend_surface_parameters_for_fit, blend_surface_point,
    blend_surface_u_derivative, coarse_blend_surface_parameters, refine_blend_surface_parameters,
    BlendParameterGrid,
};
use crate::xt::carrier::pcurves::{
    blend_boundary_parameter_from_support_spine, blend_boundary_parameter_on_section_circle,
};
use cadmpeg_ir::geometry::{
    blends::BlendCrossSection, blends::BlendRadiusLaw, pcurve::PcurveGeometry,
    procedural_surfaces::ProceduralSurfaceDefinition, CurveGeometry, SolvedCurveGeometry,
    SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_test_support::edit;

#[test]
fn rolling_ball_blend_parameters_invert_the_canal_surface_law() {
    use cadmpeg_ir::geometry::{
        blends::BlendSupport, intersection_curves::IntcurveSupportContext,
        intersection_curves::IntcurveSupportSide, procedural_curves::ProceduralCurveDefinition,
        Curve, ProceduralCurve, ProceduralSurface, Surface,
    };
    use cadmpeg_ir::ids::{
        CurveId, EdgeId, ProceduralCurveId, ProceduralSurfaceId, SurfaceId, VertexId,
    };
    use cadmpeg_ir::topology::Edge;

    const OUTSIDE_BLEND_SECTION_DELTA: f64 = 1.0e-6;
    const DIRECT_INVERSE_TOLERANCE: f64 = 1.0e-8;

    crate::test_support::with_decode_context(|geometry_ctx| {
        let mut ir = cadmpeg_ir::document::CadIr::empty();
        let first =
            SurfaceId::mint("test:model:entity#synthetic:first-plane").expect("identity grammar");
        let second =
            SurfaceId::mint("test:model:entity#synthetic:second-plane").expect("identity grammar");
        ir.geometry.surfaces.extend([
            Surface::new(
                first.clone(),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                    cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                        cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
                        Vector3::new(1.0, 0.0, 0.0),
                        Vector3::new(0.0, 0.0, 1.0),
                    )
                    .unwrap(),
                )),
            ),
            Surface::new(
                second.clone(),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                    cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                        cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
                        Vector3::new(0.0, 1.0, 0.0),
                        Vector3::new(0.0, 0.0, 1.0),
                    )
                    .unwrap(),
                )),
            ),
        ]);
        let first_spine_side = SurfaceId::mint("test:model:entity#synthetic:first-spine-side")
            .expect("identity grammar");
        let second_spine_side = SurfaceId::mint("test:model:entity#synthetic:second-spine-side")
            .expect("identity grammar");
        ir.geometry.surfaces.extend([
            Surface::new(
                first_spine_side.clone(),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                    cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                        cadmpeg_ir::math::Point3::new(2.0, 0.0, 0.0),
                        Vector3::new(1.0, 0.0, 0.0),
                        Vector3::new(0.0, 0.0, 1.0),
                    )
                    .unwrap(),
                )),
            ),
            Surface::new(
                second_spine_side.clone(),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                    cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                        cadmpeg_ir::math::Point3::new(0.0, 2.0, 0.0),
                        Vector3::new(0.0, 1.0, 0.0),
                        Vector3::new(0.0, 0.0, 1.0),
                    )
                    .unwrap(),
                )),
            ),
        ]);
        let spine = CurveId::mint("test:model:entity#synthetic:spine").expect("identity grammar");
        ir.geometry.curves.push(Curve::new(
            spine.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Line(
                cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                    cadmpeg_ir::math::Point3::new(2.0, 2.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                )
                .unwrap(),
            )),
        ));
        let surface =
            SurfaceId::mint("test:model:entity#synthetic:blend").expect("identity grammar");
        let construction =
            ProceduralSurfaceId::mint("test:model:entity#synthetic:blend-construction")
                .expect("identity grammar");
        ir.geometry.surfaces.push(Surface::new(
            surface.clone(),
            SurfaceGeometry::Procedural {
                construction: construction.clone(),
                cache: None,
            },
        ));
        ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
            construction,
            ProceduralSurfaceDefinition::Blend(
                cadmpeg_ir::geometry::surface_payloads::BlendSurfacePayload::try_new(
                    [
                        Some(BlendSupport {
                            surface: first.clone(),
                            reversed: false,
                        }),
                        Some(BlendSupport {
                            surface: second.clone(),
                            reversed: false,
                        }),
                    ],
                    Some(spine.clone()),
                    BlendRadiusLaw::constant(2.0).unwrap(),
                    BlendCrossSection::Circular,
                    cadmpeg_ir::geometry::legacy_cache::CacheContract::from_form(None),
                )
                .unwrap(),
            ),
            None,
        ));
        let expected = Point2::new(8.0, 0.35);
        let point = blend_surface_point(geometry_ctx, &ir, &surface, expected.u, expected.v)
            .expect("evaluation stays within session limits")
            .unwrap();
        let boundary_without_contact_chart =
            blend_surface_point(geometry_ctx, &ir, &surface, expected.u, 1.0)
                .expect("evaluation stays within session limits")
                .expect("analytic supports provide a blend boundary without a spine pcurve");
        let boundary_without_contact_parameters = blend_surface_parameters(
            geometry_ctx,
            &ir,
            &surface,
            boundary_without_contact_chart,
            None,
        )
        .expect("evaluation stays within session limits")
        .expect("blend inverse evaluates an analytic-support boundary");
        assert!((0.0..=1.0).contains(&boundary_without_contact_parameters.v));

        assert_eq!(
            crate::xt::carrier::support_uv::blend_spine_cache_fit_tolerance(&ir, &surface, 0.25),
            0.25
        );
        let procedural = ProceduralCurve::new(
            ProceduralCurveId::mint("test:model:entity#synthetic:spine-construction")
                .expect("identity grammar"),
            ProceduralCurveDefinition::Intersection {
                context: IntcurveSupportContext::try_new(
                    [
                        IntcurveSupportSide {
                            surface: Some(first_spine_side),
                            pcurve: Some(
                                PcurveGeometry::Line(
                                    cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                                        Point2::new(0.0, -2.0),
                                        Point2::new(1.0, 0.0),
                                    )
                                    .unwrap(),
                                )
                                .into(),
                            ),
                            ..IntcurveSupportSide::new()
                        },
                        IntcurveSupportSide {
                            surface: Some(second_spine_side),
                            pcurve: Some(
                                PcurveGeometry::Line(
                                    cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                                        Point2::new(0.0, 2.0),
                                        Point2::new(1.0, 0.0),
                                    )
                                    .unwrap(),
                                )
                                .into(),
                            ),
                            ..IntcurveSupportSide::new()
                        },
                    ],
                    [0.0, 10.0],
                    [Vec::new(), Vec::new(), Vec::new()],
                )
                .unwrap(),
                asm: None,
                cache: Some(
                    cadmpeg_ir::geometry::legacy_cache::LegacyCache::try_new(0.75)
                        .expect("fit tolerance"),
                ),
            },
        );
        ir.geometry
            .add_procedural_curve(&spine, procedural)
            .unwrap();
        assert_eq!(
            crate::xt::carrier::support_uv::blend_spine_cache_fit_tolerance(&ir, &surface, 0.25),
            1.0
        );

        let actual = blend_surface_parameters(geometry_ctx, &ir, &surface, point, None)
            .expect("evaluation stays within session limits")
            .unwrap();

        assert!((actual.u - expected.u).abs() < 1.0e-8);
        assert!((actual.v - expected.v).abs() < 1.0e-8);

        let boundary_point = blend_surface_point(geometry_ctx, &ir, &surface, expected.u, 1.0)
            .expect("evaluation stays within session limits")
            .unwrap();
        let boundary_parameters =
            blend_surface_parameters(geometry_ctx, &ir, &surface, boundary_point, None)
                .expect("evaluation stays within session limits")
                .expect("blend inverse returns the section boundary");
        assert!((0.0..=1.0).contains(&boundary_parameters.v));

        let outside_boundary_point = blend_surface_point(
            geometry_ctx,
            &ir,
            &surface,
            expected.u,
            1.0 + OUTSIDE_BLEND_SECTION_DELTA,
        )
        .expect("evaluation stays within session limits")
        .unwrap();
        let outside_parameters =
            blend_surface_parameters(geometry_ctx, &ir, &surface, outside_boundary_point, None)
                .expect("evaluation stays within session limits");
        assert!(outside_parameters.is_none());
        let geometry_budget = crate::xt::carrier::geometry_work::GeometryWorkBudget::from_context(
            geometry_ctx,
            crate::xt::carrier::geometry_work::MAX_ADAPTIVE_GEOMETRY_WORK,
        );
        let continuation_parameters =
            crate::xt::carrier::blend::blend_surface_parameters_for_fit_with_grid_and_budget(
                &cadmpeg_ir::index::ModelIndex::build(&ir),
                &surface,
                outside_boundary_point,
                None,
                1.0e-8,
                (
                    BlendParameterGrid::Disabled,
                    crate::xt::carrier::blend::BlendSectionDomain::SourceContinuation,
                ),
                &geometry_budget,
            )
            .expect("evaluation stays within session limits")
            .expect("bounded source continuation admits the certified section point");
        assert!((continuation_parameters.u - expected.u).abs() < 1.0e-8);
        assert!((continuation_parameters.v - (1.0 + OUTSIDE_BLEND_SECTION_DELTA)).abs() < 1.0e-8);

        let direct_geometry_budget =
            crate::xt::carrier::geometry_work::GeometryWorkBudget::from_context(
                geometry_ctx,
                crate::xt::carrier::geometry_work::MAX_ADAPTIVE_GEOMETRY_WORK,
            );
        let mut direct_contact_seeds = crate::xt::carrier::blend::BlendContactSeedCache::default();
        let direct_parameters =
            crate::xt::carrier::blend::blend_surface_parameters_from_point_with_index_and_budget(
                &cadmpeg_ir::index::ModelIndex::build(&ir),
                &surface,
                outside_boundary_point,
                None,
                DIRECT_INVERSE_TOLERANCE,
                &mut direct_contact_seeds,
                &direct_geometry_budget,
            )
            .expect("evaluation stays within session limits")
            .expect("direct blend inverse admits a certified continuation point");
        assert!((direct_parameters.u - expected.u).abs() < DIRECT_INVERSE_TOLERANCE);
        assert!(
            (direct_parameters.v - (1.0 + OUTSIDE_BLEND_SECTION_DELTA)).abs()
                < DIRECT_INVERSE_TOLERANCE
        );

        let continued = blend_surface_parameters_for_fit(
            geometry_ctx,
            &ir,
            &surface,
            point,
            Some(Point2::new(expected.u + 0.1, expected.v - 0.05)),
            1.0e-8,
        )
        .expect("evaluation stays within session limits")
        .unwrap();
        assert!((continued.u - expected.u).abs() < 1.0e-8);
        assert!((continued.v - expected.v).abs() < 1.0e-8);

        let mut varying_frame = ir.clone();
        let carrier = varying_frame
            .geometry
            .curves
            .iter_mut()
            .find(|curve| curve.id == spine)
            .unwrap();
        let CurveGeometry::Procedural { cache, .. } = &mut carrier.geometry else {
            panic!("procedural spine carrier");
        };
        *cache = Some(
            cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Parabola(
                cadmpeg_ir::geometry::analytic::ParabolaCurve::try_new(
                    cadmpeg_ir::math::Point3::new(2.0, 2.0, 0.0),
                    Vector3::new(0.0, 1.0, 0.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    0.5,
                )
                .unwrap(),
            ))
            .solved()
            .expect("solved carrier")
            .clone(),
        );
        varying_frame
            .geometry
            .procedural_curves
            .iter_mut()
            .find(|curve| {
                curve.id
                    == ProceduralCurveId::mint("test:model:entity#synthetic:spine-construction")
                        .expect("identity grammar")
            })
            .unwrap()
            .edit_definition(|definition| {
                let ProceduralCurveDefinition::Intersection { context, .. } = definition else {
                    panic!("unexpected branch")
                };
                edit::replace(context, |previous| {
                    let mut sides = previous.sides().clone();
                    let range = previous.parameter_range().endpoints();
                    let discontinuities = previous
                        .discontinuities()
                        .map(cadmpeg_ir::scalar::FiniteReal::raw_lanes);
                    {
                        let context_sides: &mut [cadmpeg_ir::geometry::intersection_curves::IntcurveSupportSide; 2] =
                            &mut sides;

                        (*context_sides)[0].pcurve = Some(
                            PcurveGeometry::Offset(
                                cadmpeg_ir::geometry::pcurve::OffsetPcurve::try_new(
                                    0.1,
                                    Box::new((*context_sides)[0].pcurve.take().unwrap().geometry),
                                )
                                .unwrap(),
                            )
                            .into(),
                        );
                    };
                    match discontinuities {
                        Some(discontinuities) => {
                            cadmpeg_ir::geometry::intersection_curves::IntcurveSupportContext::try_new(
                                sides,
                                range,
                                discontinuities,
                            )
                        }
                        None => cadmpeg_ir::geometry::intersection_curves::IntcurveSupportContext::without_discontinuities(
                            sides,
                            range,
                        ),
                    }
                })
                .unwrap();
            });
        let parameters = Point2::new(0.4, 0.35);
        let exact = blend_surface_u_derivative(
            geometry_ctx,
            &varying_frame,
            &surface,
            parameters.u,
            parameters.v,
            0,
        )
        .expect("evaluation stays within session limits")
        .expect("complete rolling-ball frame has an exact derivative");
        let step = 1.0e-6;
        let before = blend_surface_point(
            geometry_ctx,
            &varying_frame,
            &surface,
            parameters.u - step,
            parameters.v,
        )
        .expect("evaluation stays within session limits")
        .unwrap();
        let after = blend_surface_point(
            geometry_ctx,
            &varying_frame,
            &surface,
            parameters.u + step,
            parameters.v,
        )
        .expect("evaluation stays within session limits")
        .unwrap();
        let numerical = Vector3::new(
            (after.x - before.x) / (2.0 * step),
            (after.y - before.y) / (2.0 * step),
            (after.z - before.z) / (2.0 * step),
        );
        assert!((exact.x - numerical.x).abs() < 1.0e-7);
        assert!((exact.y - numerical.y).abs() < 1.0e-7);
        assert!((exact.z - numerical.z).abs() < 1.0e-7);

        let mut translated = ir.clone();
        for carrier in &mut translated.geometry.surfaces {
            if let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface)) =
                &mut carrier.geometry
            {
                let origin = plane_surface.origin();
                let normal = plane_surface.frame().axis().as_raw();
                let u_axis = plane_surface.frame().reference().as_raw();
                let mut origin = *origin;
                origin.x += 1.0e12;
                origin.y += 1.0e12;
                origin.z += 1.0e12;
                *plane_surface =
                    cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(origin, *normal, *u_axis)
                        .unwrap();
            }
        }
        let carrier = translated
            .geometry
            .curves
            .iter_mut()
            .find(|curve| curve.id == spine)
            .expect("translated spine");
        let CurveGeometry::Procedural {
            cache: Some(cache), ..
        } = &mut carrier.geometry
        else {
            panic!("procedural spine cache");
        };
        let mut geometry = cache.clone();
        let SolvedCurveGeometry::Line(line_curve) = &mut geometry else {
            panic!("line spine cache");
        };
        let direction = line_curve.direction();
        let mut origin = line_curve.origin().get();
        origin.x += 1.0e12;
        origin.y += 1.0e12;
        origin.z += 1.0e12;
        let origin = cadmpeg_ir::scalar::FinitePoint3::new(origin).unwrap();
        *line_curve = cadmpeg_ir::geometry::analytic::LineCurve::new(origin, direction);
        *cache = geometry;
        let translated_point =
            blend_surface_point(geometry_ctx, &translated, &surface, expected.u, expected.v)
                .expect("evaluation stays within session limits")
                .unwrap();
        let translated_parameters = blend_surface_parameters_for_fit(
            geometry_ctx,
            &translated,
            &surface,
            translated_point,
            Some(Point2::new(expected.u + 0.1, expected.v - 0.05)),
            1.0e-3,
        )
        .expect("evaluation stays within session limits")
        .expect("exact section tangent is independent of model-space magnitude");
        assert!((translated_parameters.u - expected.u).abs() < 1.0e-3);
        assert!((translated_parameters.v - expected.v).abs() < 1.0e-3);

        let boundary_curve = CurveId::mint("test:model:entity#synthetic:blend-boundary-curve")
            .expect("identity grammar");
        ir.geometry.curves.push(Curve::new(
            boundary_curve.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
        ));
        let _attached = ir.geometry.add_procedural_curve(
            &boundary_curve,
            ProceduralCurve::new(
                ProceduralCurveId::mint("test:model:entity#synthetic:blend-boundary")
                    .expect("identity grammar"),
                ProceduralCurveDefinition::Intersection {
                    context: IntcurveSupportContext::try_new(
                        [
                            IntcurveSupportSide {
                                surface: Some(first.clone()),
                                pcurve: Some(
                                    PcurveGeometry::Line(
                                        cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                                            Point2::new(0.0, -2.0),
                                            Point2::new(1.0, 0.0),
                                        )
                                        .unwrap(),
                                    )
                                    .into(),
                                ),
                                ..IntcurveSupportSide::new()
                            },
                            IntcurveSupportSide {
                                surface: Some(surface.clone()),
                                ..IntcurveSupportSide::new()
                            },
                        ],
                        [0.0, 1.0],
                        [Vec::new(), Vec::new(), Vec::new()],
                    )
                    .unwrap(),
                    asm: None,
                    cache: None,
                },
            ),
        );
        ir.geometry.edges.push(Edge {
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                VertexId::mint("test:model:entity#synthetic:blend-boundary-start")
                    .expect("identity grammar"),
                VertexId::mint("test:model:entity#synthetic:blend-boundary-end")
                    .expect("identity grammar"),
            )),
            tolerance: Some(
                cadmpeg_ir::scalar::PositiveLength::new(EPS_TOPOLOGY_TOLERANCE)
                    .expect("positive finite tolerance"),
            ),
            ..Edge::new(
                EdgeId::mint("test:model:entity#synthetic:blend-boundary-edge")
                    .expect("identity grammar"),
                cadmpeg_ir::topology::EdgeCarrier::new(Some(boundary_curve), Some([0.0, 1.0]))
                    .unwrap(),
            )
        });
        crate::xt::carrier::pcurves::complete_intersection_pcurves_from_opposite_charts(
            geometry_ctx,
            &mut ir,
        )
        .unwrap();
        let ProceduralCurveDefinition::Intersection { context, .. } =
            ir.geometry.procedural_curves.last().unwrap().definition()
        else {
            panic!("unexpected branch")
        };
        let PcurveGeometry::Nurbs { nurbs } = &context.sides()[1].pcurve.as_ref().unwrap().geometry
        else {
            panic!("unexpected branch")
        };
        assert_eq!(
            nurbs.pole_rows().raw_points().first(),
            Some(&Point2::new(0.0, 1.0))
        );
        assert_eq!(
            nurbs.pole_rows().raw_points().last(),
            Some(&Point2::new(1.0, 1.0))
        );
        assert_eq!(
            blend_boundary_parameter_from_support_spine(
                geometry_ctx,
                &ir,
                &surface,
                &first,
                cadmpeg_ir::math::Point3::new(0.0, 2.0, 0.0),
                None,
                1.0e-8,
            ),
            Ok(Some(Point2::new(0.0, 1.0)))
        );
        assert_eq!(
            blend_boundary_parameter_from_support_spine(
                geometry_ctx,
                &ir,
                &surface,
                &first,
                cadmpeg_ir::math::Point3::new(2.0, 0.0, 0.0),
                None,
                1.0e-8,
            ),
            Ok(None)
        );
        assert_eq!(
            blend_boundary_parameter_on_section_circle(
                geometry_ctx,
                &ir,
                &surface,
                &first,
                cadmpeg_ir::math::Point3::new(2.0, 0.0, 0.0),
                1.0e-8,
            ),
            Ok(Some(Point2::new(0.0, 1.0)))
        );
        assert_eq!(
            blend_boundary_parameter_on_section_circle(
                geometry_ctx,
                &ir,
                &surface,
                &first,
                cadmpeg_ir::math::Point3::new(2.0, -1.0, 0.0),
                1.0e-8,
            ),
            Ok(None)
        );
        ir.geometry
            .procedural_curves
            .iter_mut()
            .find(|procedural| {
                procedural.id
                    == ProceduralCurveId::mint("test:model:entity#synthetic:spine-construction")
                        .expect("identity grammar")
            })
            .unwrap()
            .replace_definition(ProceduralCurveDefinition::Unknown {
                native_kind: None,
                record: None,
                cache: None,
            });
        assert_eq!(
            blend_boundary_parameter_from_support_spine(
                geometry_ctx,
                &ir,
                &surface,
                &first,
                cadmpeg_ir::math::Point3::new(0.0, 2.0, 0.0),
                None,
                1.0e-8,
            ),
            Ok(Some(Point2::new(0.0, 1.0)))
        );

        let carrier = ir
            .geometry
            .curves
            .iter_mut()
            .find(|curve| curve.id == spine)
            .unwrap();
        let CurveGeometry::Procedural { cache, .. } = &mut carrier.geometry else {
            panic!("procedural spine carrier");
        };
        *cache = Some(
            cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
                    1,
                    vec![0.0, 0.0, 10.0, 10.0],
                    vec![
                        cadmpeg_ir::math::Point3::new(2.0, 2.0, 0.0),
                        cadmpeg_ir::math::Point3::new(2.0, 2.0, 10.0),
                    ],
                    None,
                    false,
                )
                .unwrap(),
            ))
            .solved()
            .expect("solved carrier")
            .clone(),
        );
        let coarse = coarse_blend_surface_parameters(geometry_ctx, &ir, &surface, point, 0)
            .expect("evaluation stays within session limits")
            .unwrap();
        let coarse_point = blend_surface_point(geometry_ctx, &ir, &surface, coarse.u, coarse.v)
            .expect("evaluation stays within session limits")
            .unwrap();
        assert!(
            ((coarse_point.x - point.x).powi(2)
                + (coarse_point.y - point.y).powi(2)
                + (coarse_point.z - point.z).powi(2))
            .sqrt()
                < 1.0
        );

        let refined = refine_blend_surface_parameters(
            geometry_ctx,
            &ir,
            &surface,
            point,
            Point2::new(expected.u + 0.5, expected.v + 0.1),
            0,
        )
        .expect("evaluation stays within session limits")
        .unwrap();
        let refined_point = blend_surface_point(geometry_ctx, &ir, &surface, refined.u, refined.v)
            .expect("evaluation stays within session limits")
            .unwrap();
        let refined_error = ((refined_point.x - point.x).powi(2)
            + (refined_point.y - point.y).powi(2)
            + (refined_point.z - point.z).powi(2))
        .sqrt();
        assert!(refined_error < 1.0e-9);

        let third =
            SurfaceId::mint("test:model:entity#synthetic:third-plane").expect("identity grammar");
        ir.geometry.surfaces.push(Surface::new(
            third.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    cadmpeg_ir::math::Point3::new(0.0, 8.0, 0.0),
                    Vector3::new(0.0, 1.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                )
                .unwrap(),
            )),
        ));
        let outer_spine =
            CurveId::mint("test:model:entity#synthetic:outer-spine").expect("identity grammar");
        ir.geometry.curves.push(Curve::new(
            outer_spine.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Line(
                cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                    cadmpeg_ir::math::Point3::new(4.0, 6.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                )
                .unwrap(),
            )),
        ));
        let outer =
            SurfaceId::mint("test:model:entity#synthetic:outer-blend").expect("identity grammar");
        let outer_construction =
            ProceduralSurfaceId::mint("test:model:entity#synthetic:outer-blend-construction")
                .expect("identity grammar");
        ir.geometry.surfaces.push(Surface::new(
            outer.clone(),
            SurfaceGeometry::Procedural {
                construction: outer_construction.clone(),
                cache: None,
            },
        ));
        ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
            outer_construction,
            ProceduralSurfaceDefinition::Blend(
                cadmpeg_ir::geometry::surface_payloads::BlendSurfacePayload::try_new(
                    [
                        Some(BlendSupport {
                            surface,
                            reversed: false,
                        }),
                        Some(BlendSupport {
                            surface: third,
                            reversed: false,
                        }),
                    ],
                    Some(outer_spine),
                    BlendRadiusLaw::constant(1.5).unwrap(),
                    BlendCrossSection::Circular,
                    cadmpeg_ir::geometry::legacy_cache::CacheContract::from_form(None),
                )
                .unwrap(),
            ),
            None,
        ));
        let expected = Point2::new(4.0, 0.2);
        let point = blend_surface_point(geometry_ctx, &ir, &outer, expected.u, expected.v)
            .expect("evaluation stays within session limits")
            .unwrap();
        let outer_geometry = ir
            .geometry
            .surfaces
            .iter()
            .find(|candidate| candidate.id == outer)
            .map(|surface| &surface.geometry)
            .unwrap();
        let index = cadmpeg_ir::index::ModelIndex::build(&ir);
        let geometry_budget = crate::xt::carrier::geometry_work::GeometryWorkBudget::from_context(
            geometry_ctx,
            crate::xt::carrier::geometry_work::MAX_ADAPTIVE_GEOMETRY_WORK,
        );
        let evaluated = crate::xt::carrier::blend::decoded_surface_point_with_geometry_and_budget(
            &index,
            &outer,
            outer_geometry,
            expected.u,
            expected.v,
            0,
            &geometry_budget,
        )
        .expect("evaluation stays within session limits")
        .expect("nested blend support evaluates to a surface point");
        assert!(Point3::distance(evaluated, point) <= 64.0 * f64::EPSILON);
        let actual = blend_surface_parameters(geometry_ctx, &ir, &outer, point, None)
            .expect("evaluation stays within session limits")
            .unwrap();
        assert!((actual.u - expected.u).abs() < 1.0e-8);
        assert!((actual.v - expected.v).abs() < 1.0e-8);

        let outer_definition = ir
            .geometry
            .procedural_surfaces
            .iter_mut()
            .find(|candidate| {
                candidate.id
                    == ProceduralSurfaceId::mint(
                        "test:model:entity#synthetic:outer-blend-construction",
                    )
                    .expect("identity grammar")
            })
            .unwrap();
        outer_definition.edit_definition(|definition| {
            let ProceduralSurfaceDefinition::Blend(definition_payload) = definition else {
                panic!("blend definition");
            };
            let mut edited_supports = definition_payload.supports().clone();
            let supports = &mut edited_supports;

            supports[0].as_mut().unwrap().surface = outer.clone();
            *definition_payload =
                cadmpeg_ir::geometry::surface_payloads::BlendSurfacePayload::try_new(
                    edited_supports,
                    definition_payload.spine().clone(),
                    definition_payload.radius().clone(),
                    definition_payload.cross_section().clone(),
                    cadmpeg_ir::geometry::legacy_cache::CacheContract::from_form(
                        definition_payload
                            .native()
                            .map(cadmpeg_ir::geometry::blends::RollingBallConstruction::to_raw)
                            .map(Box::new),
                    ),
                )
                .unwrap();
        });
        assert!(
            blend_surface_point(geometry_ctx, &ir, &outer, expected.u, expected.v)
                .expect("evaluation stays within session limits")
                .is_none()
        );
    });
}

#[test]
fn rolling_ball_section_starts_at_the_contact_whose_arc_turns_against_the_spine() {
    const CONTACT_TOLERANCE: f64 = 1.0e-9;

    let blend = two_plane_blend;
    let close =
        |actual: Point3, expected: Point3| Point3::distance(actual, expected) <= CONTACT_TOLERANCE;
    crate::test_support::with_decode_context(|geometry_ctx| {
        let (ir, surface) = blend(Vector3::new(0.0, 0.0, 1.0));
        let start = blend_surface_point(geometry_ctx, &ir, &surface, 3.0, 0.0)
            .expect("evaluation stays within session limits")
            .expect("analytic supports evaluate the blend");
        let end = blend_surface_point(geometry_ctx, &ir, &surface, 3.0, 1.0)
            .expect("evaluation stays within session limits")
            .expect("analytic supports evaluate the blend");
        assert!(close(start, Point3::new(2.0, 0.0, 3.0)), "{start:?}");
        assert!(close(end, Point3::new(0.0, 2.0, 3.0)), "{end:?}");

        let (ir, surface) = blend(Vector3::new(0.0, 0.0, -1.0));
        let start = blend_surface_point(geometry_ctx, &ir, &surface, 3.0, 0.0)
            .expect("evaluation stays within session limits")
            .expect("analytic supports evaluate the blend");
        let end = blend_surface_point(geometry_ctx, &ir, &surface, 3.0, 1.0)
            .expect("evaluation stays within session limits")
            .expect("analytic supports evaluate the blend");
        assert!(close(start, Point3::new(0.0, 2.0, -3.0)), "{start:?}");
        assert!(close(end, Point3::new(2.0, 0.0, -3.0)), "{end:?}");

        let point = |u: f64, v: f64| {
            blend_surface_point(geometry_ctx, &ir, &surface, u, v)
                .expect("evaluation stays within session limits")
                .expect("analytic supports evaluate the blend")
        };
        let step = 1.0e-4;
        let difference = |after: Point3, before: Point3| {
            Vector3::new(after.x - before.x, after.y - before.y, after.z - before.z)
        };
        let along = difference(point(3.0 + step, 0.5), point(3.0 - step, 0.5));
        let across = difference(point(3.0, 0.5 + step), point(3.0, 0.5 - step));
        let middle = point(3.0, 0.5);
        let radial = Vector3::new(middle.x - 2.0, middle.y - 2.0, 0.0);
        assert!(along.cross(across).dot(radial) > 0.0);
    });
}

#[test]
fn a_nested_blend_contact_at_a_polyline_spine_vertex_lies_on_the_vertex_ball() {
    const CONTACT_TOLERANCE: f64 = 1.0e-9;

    crate::test_support::with_decode_context(|geometry_ctx| {
        let (mut ir, surface) = two_plane_blend(Vector3::new(0.0, 0.0, 1.0));
        let vertex = Point3::new(2.0, 2.0, 0.0);
        let spine = ir
            .geometry
            .curves
            .iter_mut()
            .find(|curve| curve.id.as_str() == "test:model:entity#synthetic:spine")
            .unwrap();
        spine.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
                1,
                vec![0.0, 0.0, 10.0, 20.0, 20.0],
                vec![
                    Point3::new(2.0, 2.0, -10.0),
                    vertex,
                    Point3::new(2.0, 12.0, 10.0),
                ],
                None,
                false,
            )
            .unwrap(),
        ));
        let center = Point3::new(1.0, 1.0, 0.5);
        let direction = crate::xt::carrier::blend::surface_contact_direction(
            geometry_ctx,
            &ir,
            &surface,
            center,
            0.5,
            0,
        )
        .expect("evaluation stays within session limits")
        .expect("the nested blend gives a contact direction");
        let contact = Point3::new(
            center.x + 0.5 * direction.x,
            center.y + 0.5 * direction.y,
            center.z + 0.5 * direction.z,
        );
        let radial = Vector3::new(-1.0, -1.0, 0.5);
        let expected = Point3::new(
            vertex.x + 2.0 * radial.x / radial.norm(),
            vertex.y + 2.0 * radial.y / radial.norm(),
            vertex.z + 2.0 * radial.z / radial.norm(),
        );
        assert!(
            Point3::distance(contact, expected) <= CONTACT_TOLERANCE,
            "{contact:?}"
        );
    });
}

#[test]
fn a_blend_whose_spine_leaves_its_locus_recenters_the_ball_on_analytic_supports() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let (mut ir, surface) = two_plane_blend(Vector3::new(0.0, 0.0, 1.0));
        let spine = ir
            .geometry
            .curves
            .iter_mut()
            .find(|curve| curve.id.as_str() == "test:model:entity#synthetic:spine")
            .unwrap();
        spine.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Line(
            cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                Point3::new(2.01, 2.01, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            )
            .unwrap(),
        ));
        for (v, expected) in [
            (0.0, Point3::new(2.0, 0.0, 3.0)),
            (1.0, Point3::new(0.0, 2.0, 3.0)),
        ] {
            let point = blend_surface_point(geometry_ctx, &ir, &surface, 3.0, v)
                .expect("evaluation stays within session limits")
                .expect("analytic supports evaluate the blend");
            assert!(
                Point3::distance(point, expected) <= 1.0e-5,
                "{v}: {point:?}"
            );
        }
    });
}

#[test]
fn a_ball_within_the_fit_tolerance_of_its_spine_keeps_the_spine_center() {
    use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
    use cadmpeg_ir::geometry::{
        legacy_cache::LegacyCache, procedural_curves::ProceduralCurveDefinition, ProceduralCurve,
    };
    use cadmpeg_ir::ids::{CurveId, ProceduralCurveId};

    crate::test_support::with_decode_context(|geometry_ctx| {
        let (mut ir, surface) = two_plane_blend(Vector3::new(0.0, 0.0, 1.0));
        let spine = CurveId::mint("test:model:entity#synthetic:spine").expect("identity grammar");
        let curve = ir
            .geometry
            .curves
            .iter_mut()
            .find(|curve| curve.id == spine)
            .unwrap();
        curve.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Line(
            cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                Point3::new(2.01, 2.01, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            )
            .unwrap(),
        ));
        ir.geometry
            .add_procedural_curve(
                &spine,
                ProceduralCurve::new(
                    ProceduralCurveId::mint("test:model:entity#synthetic:spine-construction")
                        .expect("identity grammar"),
                    ProceduralCurveDefinition::Intersection {
                        context: IntcurveSupportContext::try_new(
                            [IntcurveSupportSide::new(), IntcurveSupportSide::new()],
                            [0.0, 10.0],
                            [Vec::new(), Vec::new(), Vec::new()],
                        )
                        .unwrap(),
                        asm: None,
                        cache: Some(LegacyCache::try_new(0.05).unwrap()),
                    },
                ),
            )
            .unwrap();
        for (v, expected) in [
            (0.0, Point3::new(2.01, 0.01, 3.0)),
            (1.0, Point3::new(0.01, 2.01, 3.0)),
        ] {
            let point = blend_surface_point(geometry_ctx, &ir, &surface, 3.0, v)
                .expect("evaluation stays within session limits")
                .expect("analytic supports evaluate the blend");
            assert!(
                Point3::distance(point, expected) <= 1.0e-5,
                "{v}: {point:?}"
            );
        }
    });
}

#[test]
fn a_cached_blend_frame_charges_no_work() {
    use crate::xt::carrier::geometry_work::GeometryWorkBudget;

    const WORK: usize = 1_000_000;
    crate::test_support::with_decode_context(|geometry_ctx| {
        let (ir, surface) = two_plane_blend(Vector3::new(0.0, 0.0, 1.0));
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        let budget = GeometryWorkBudget::from_context(geometry_ctx, WORK);
        let cold = super::super::super::blend_surface_point_inner_with_index_and_budget(
            &index, &surface, 3.0, 0.5, 0, &budget,
        )
        .expect("evaluation stays within session limits");
        let cold_work = budget.consumed();
        let warm = super::super::super::blend_surface_point_inner_with_index_and_budget(
            &index, &surface, 3.0, 0.5, 0, &budget,
        )
        .expect("evaluation stays within session limits");
        assert_eq!(cold, warm);
        assert!(cold_work > 0);
        assert_eq!(budget.consumed(), cold_work);
    });
}

fn two_plane_blend(
    spine_direction: Vector3,
) -> (cadmpeg_ir::document::CadIr, cadmpeg_ir::ids::SurfaceId) {
    use cadmpeg_ir::geometry::{blends::BlendSupport, Curve, ProceduralSurface, Surface};
    use cadmpeg_ir::ids::{CurveId, ProceduralSurfaceId, SurfaceId};

    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let plane = |name: &str, normal: Vector3| {
        Surface::new(
            SurfaceId::mint(format!("test:model:entity#synthetic:{name}"))
                .expect("identity grammar"),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    normal,
                    Vector3::new(0.0, 0.0, 1.0),
                )
                .unwrap(),
            )),
        )
    };
    let first = plane("first-plane", Vector3::new(1.0, 0.0, 0.0));
    let second = plane("second-plane", Vector3::new(0.0, 1.0, 0.0));
    let supports = [first.id.clone(), second.id.clone()];
    ir.geometry.surfaces.extend([first, second]);
    let spine = CurveId::mint("test:model:entity#synthetic:spine").expect("identity grammar");
    ir.geometry.curves.push(Curve::new(
        spine.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Line(
            cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                Point3::new(2.0, 2.0, 0.0),
                spine_direction,
            )
            .unwrap(),
        )),
    ));
    let surface = SurfaceId::mint("test:model:entity#synthetic:blend").expect("identity grammar");
    let construction = ProceduralSurfaceId::mint("test:model:entity#synthetic:blend-construction")
        .expect("identity grammar");
    ir.geometry.surfaces.push(Surface::new(
        surface.clone(),
        SurfaceGeometry::Procedural {
            construction: construction.clone(),
            cache: None,
        },
    ));
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction,
        ProceduralSurfaceDefinition::Blend(
            cadmpeg_ir::geometry::surface_payloads::BlendSurfacePayload::try_new(
                supports.map(|surface| {
                    Some(BlendSupport {
                        surface,
                        reversed: false,
                    })
                }),
                Some(spine),
                BlendRadiusLaw::constant(2.0).unwrap(),
                BlendCrossSection::Circular,
                cadmpeg_ir::geometry::legacy_cache::CacheContract::from_form(None),
            )
            .unwrap(),
        ),
        None,
    ));
    (ir, surface)
}

fn ball_over_support(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &cadmpeg_ir::document::CadIr,
    support: &cadmpeg_ir::ids::SurfaceId,
    foot: Point2,
    radius: f64,
) -> (Point3, Point3) {
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
    let partials = cadmpeg_ir::eval::model_surface_partials_by_id(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(ctx),
        &index,
        support,
        foot.u,
        foot.v,
    )
    .expect("the support evaluates at the foot")
    .into_raw();
    let normal = partials.du.cross(partials.dv);
    let normal = Vector3::new(
        normal.x / normal.norm(),
        normal.y / normal.norm(),
        normal.z / normal.norm(),
    );
    let center = Point3::new(
        partials.point.x + radius * normal.x,
        partials.point.y + radius * normal.y,
        partials.point.z + radius * normal.z,
    );
    (partials.point, center)
}

fn support_ir(
    geometry: SolvedSurfaceGeometry,
) -> (cadmpeg_ir::document::CadIr, cadmpeg_ir::ids::SurfaceId) {
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let support = cadmpeg_ir::ids::SurfaceId::mint("test:model:entity#synthetic:support")
        .expect("identity grammar");
    ir.geometry
        .surfaces
        .push(cadmpeg_ir::geometry::Surface::new(
            support.clone(),
            SurfaceGeometry::Solved(geometry),
        ));
    (ir, support)
}

fn exact_contact_from_seed(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &cadmpeg_ir::document::CadIr,
    support: &cadmpeg_ir::ids::SurfaceId,
    center: Point3,
    radius: f64,
    seed: Point2,
) -> Option<Point3> {
    use crate::xt::carrier::geometry_work::{GeometryWorkBudget, MAX_ADAPTIVE_GEOMETRY_WORK};

    let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
    let budget = GeometryWorkBudget::from_context(ctx, MAX_ADAPTIVE_GEOMETRY_WORK);
    let spine = cadmpeg_ir::ids::CurveId::mint("test:model:entity#synthetic:spine")
        .expect("identity grammar");
    super::super::super::exact_ball_contact_with_index_and_budget(
        &index,
        &super::super::super::BallContactQuery {
            support,
            spine: &spine,
            parameter: 0.0,
            center,
            radius,
        },
        seed,
        &budget,
    )
    .expect("evaluation stays within session limits")
}

#[test]
fn exact_rolling_ball_contact_from_a_remote_seed_lies_at_the_ball_radius() {
    const RADIUS: f64 = 2.0;
    const CONTACT_TOLERANCE: f64 = 1.0e-9;

    crate::test_support::with_decode_context(|ctx| {
        let plane = SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        );
        let cylinder = SolvedSurfaceGeometry::Cylinder(
            cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                4.0,
            )
            .unwrap(),
        );
        for (geometry, foot, seed) in [
            (plane, Point2::new(1.0, 2.0), Point2::new(50.0, -40.0)),
            (cylinder, Point2::new(0.0, 3.0), Point2::new(2.5, -7.0)),
        ] {
            let (ir, support) = support_ir(geometry);
            let (expected, center) = ball_over_support(ctx, &ir, &support, foot, RADIUS);
            let contact = exact_contact_from_seed(ctx, &ir, &support, center, RADIUS, seed)
                .expect("the closest support point lies at the ball radius");
            assert!(
                Point3::distance(contact, expected) <= CONTACT_TOLERANCE,
                "{contact:?}"
            );
            assert!((Point3::distance(contact, center) - RADIUS).abs() <= CONTACT_TOLERANCE);
        }
    });
}

#[test]
fn exact_rolling_ball_contact_rejects_a_support_point_off_the_ball_radius() {
    const RADIUS: f64 = 2.0;

    crate::test_support::with_decode_context(|ctx| {
        let (ir, support) = support_ir(SolvedSurfaceGeometry::Cylinder(
            cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                4.0,
            )
            .unwrap(),
        ));
        let (_, center) = ball_over_support(ctx, &ir, &support, Point2::new(0.0, 3.0), RADIUS);
        let far_side = Point2::new(std::f64::consts::PI, 3.0);
        assert!(exact_contact_from_seed(ctx, &ir, &support, center, RADIUS, far_side).is_none());
    });
}

#[test]
fn rolling_ball_contact_on_a_flat_cone_lies_on_the_generator_of_the_centre() {
    use crate::xt::carrier::geometry_work::{GeometryWorkBudget, MAX_ADAPTIVE_GEOMETRY_WORK};

    const RADIUS: f64 = 0.701_894_945_761_819_4;
    const CONTACT_TOLERANCE: f64 = 1.0e-9;

    crate::test_support::with_decode_context(|ctx| {
        let (ir, support) = support_ir(SolvedSurfaceGeometry::Cone(
            cadmpeg_ir::geometry::analytic::ConeSurface::try_new(
                Point3::new(179.861_444_450_234_4, 0.0, 40.64),
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                22.053_846_353_873_833,
                1.0,
                1.566_767_679_648_924_5,
            )
            .unwrap(),
        ));
        let foot = Point2::new(0.7355, 0.001);
        let (expected, center) = ball_over_support(ctx, &ir, &support, foot, -RADIUS);
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        let point_at = |parameters: Point2| {
            cadmpeg_ir::eval::model_surface_point_by_id(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(ctx),
                &index,
                &support,
                parameters.u,
                parameters.v,
            )
            .unwrap()
            .get()
        };
        let axial = cadmpeg_ir::eval::analytic_surface_parameters_solved(
            ir.geometry.surfaces[0].geometry.solved().unwrap(),
            center,
        )
        .map(Point2::from)
        .expect("the centre has analytic cone parameters");
        assert!(Point3::distance(point_at(axial), center) > 100.0 * RADIUS);

        let budget = GeometryWorkBudget::from_context(ctx, MAX_ADAPTIVE_GEOMETRY_WORK);
        let seed = super::super::super::projected_contact_parameters_with_index_and_budget(
            &index, &support, center, RADIUS, 0, &budget,
        )
        .expect("evaluation stays within session limits")
        .expect("the centre projects onto the cone");
        assert!(Point3::distance(point_at(seed), expected) <= CONTACT_TOLERANCE);
        let contact = exact_contact_from_seed(ctx, &ir, &support, center, RADIUS, seed)
            .expect("the closest cone point lies at the ball radius");
        assert!(
            Point3::distance(contact, expected) <= CONTACT_TOLERANCE,
            "{contact:?}"
        );
        assert!((Point3::distance(contact, center) - RADIUS).abs() <= CONTACT_TOLERANCE);
    });
}

fn periodic_nurbs_ring(radius: f64, z: f64) -> (Vec<f64>, Vec<Point3>, Vec<f64>) {
    let q = std::f64::consts::FRAC_PI_2;
    let tau = std::f64::consts::TAU;
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let knots = vec![
        0.0,
        0.0,
        0.0,
        q,
        q,
        2.0 * q,
        2.0 * q,
        3.0 * q,
        3.0 * q,
        tau,
        tau,
        tau,
    ];
    let ring = [
        (radius, 0.0, 1.0),
        (radius, radius, w),
        (0.0, radius, 1.0),
        (-radius, radius, w),
        (-radius, 0.0, 1.0),
        (-radius, -radius, w),
        (0.0, -radius, 1.0),
        (radius, -radius, w),
        (radius, 0.0, 1.0),
    ];
    let points = ring.iter().map(|&(x, y, _)| Point3::new(x, y, z)).collect();
    let weights = ring.iter().map(|&(_, _, wt)| wt).collect();
    (knots, points, weights)
}

#[test]
fn exact_rolling_ball_contact_wraps_periodic_nurbs_seam_and_slides_on_corner() {
    use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};

    const RADIUS: f64 = 2.0;
    crate::test_support::with_decode_context(|ctx| {
        let (knots, ring, weights) = periodic_nurbs_ring(4.0, 0.0);
        let rows = ring
            .iter()
            .map(|p| vec![Point3::new(p.x, p.y, 0.0), Point3::new(p.x, p.y, 10.0)])
            .collect();
        let w_rows = weights.iter().map(|&w| vec![w, w]).collect();
        let periodic = NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(2, knots, true),
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 10.0, 10.0], false),
            NurbsSurfaceLanes::new(rows, Some(w_rows)),
            false,
        )
        .unwrap();
        let (ir, support) = support_ir(SolvedSurfaceGeometry::Nurbs(periodic));
        let angle = -0.15_f64;
        let center = Point3::new(6.0 * angle.cos(), 6.0 * angle.sin(), 5.0);
        let expected = Point3::new(4.0 * angle.cos(), 4.0 * angle.sin(), 5.0);
        let contact =
            exact_contact_from_seed(ctx, &ir, &support, center, RADIUS, Point2::new(0.1, 5.0))
                .expect("contact should wrap across periodic seam");
        assert!(
            Point3::distance(contact, expected) <= 1.0e-6,
            "contact={contact:?} expected={expected:?}"
        );
    });
}

/// A ball of radius 2 between a plane and a cylinder, along a whole turn.
fn ring_blend(periodic: bool) -> (cadmpeg_ir::document::CadIr, cadmpeg_ir::ids::SurfaceId) {
    use cadmpeg_ir::geometry::blends::BlendSupport;
    use cadmpeg_ir::geometry::nurbs::NurbsCurve;
    use cadmpeg_ir::geometry::{Curve, ProceduralSurface, Surface};
    use cadmpeg_ir::ids::{CurveId, ProceduralSurfaceId, SurfaceId};

    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let first =
        SurfaceId::mint("test:model:entity#synthetic:seam-plane").expect("identity grammar");
    let second = SurfaceId::mint("test:model:entity#synthetic:seam-cyl").expect("identity grammar");
    ir.geometry.surfaces.extend([
        Surface::new(
            first.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap(),
            )),
        ),
        Surface::new(
            second.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    10.0,
                )
                .unwrap(),
            )),
        ),
    ]);
    let (knots, points, weights) = periodic_nurbs_ring(8.0, 2.0);
    let spine = CurveId::mint("test:model:entity#synthetic:seam-spine").expect("identity grammar");
    ir.geometry.curves.push(Curve::new(
        spine.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            NurbsCurve::from_lanes(2, knots, points, Some(weights), periodic).unwrap(),
        )),
    ));
    let surface =
        SurfaceId::mint("test:model:entity#synthetic:seam-blend").expect("identity grammar");
    let construction = ProceduralSurfaceId::mint("test:model:entity#synthetic:seam-blend-proc")
        .expect("identity grammar");
    ir.geometry.surfaces.push(Surface::new(
        surface.clone(),
        SurfaceGeometry::Procedural {
            construction: construction.clone(),
            cache: None,
        },
    ));
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction,
        ProceduralSurfaceDefinition::Blend(
            cadmpeg_ir::geometry::surface_payloads::BlendSurfacePayload::try_new(
                [
                    Some(BlendSupport {
                        surface: first,
                        reversed: false,
                    }),
                    Some(BlendSupport {
                        surface: second,
                        reversed: false,
                    }),
                ],
                Some(spine),
                BlendRadiusLaw::constant(2.0).unwrap(),
                BlendCrossSection::Circular,
                None,
            )
            .unwrap(),
        ),
        None,
    ));
    (ir, surface)
}

#[test]
fn a_grid_place_across_a_seam_does_not_hide_the_place_beside_the_point() {
    use crate::xt::carrier::blend::{
        blend_surface_parameter_grid_with_index_and_budget,
        blend_surface_parameters_from_grid_for_fit_and_budget, BlendSectionDomain,
    };
    use crate::xt::carrier::geometry_work::{GeometryWorkBudget, MAX_ADAPTIVE_GEOMETRY_WORK};

    crate::test_support::with_decode_context(|ctx| {
        let (ir, surface) = ring_blend(false);
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        let budget = GeometryWorkBudget::from_context(ctx, MAX_ADAPTIVE_GEOMETRY_WORK);
        let grid = blend_surface_parameter_grid_with_index_and_budget(&index, &surface, 0, &budget)
            .unwrap()
            .unwrap();
        for turn in [0.1, std::f64::consts::TAU - 0.1] {
            let target = blend_surface_point(ctx, &ir, &surface, turn, 0.5)
                .unwrap()
                .unwrap();
            let found = blend_surface_parameters_from_grid_for_fit_and_budget(
                &index,
                &surface,
                target,
                1.0e-7,
                &grid,
                BlendSectionDomain::Canonical,
                &budget,
            )
            .unwrap()
            .expect("one of the nearest places leads to the point");
            assert!((found.u - turn).abs() < 1.0e-6, "{found:?}");
        }
    });
}

#[test]
fn a_grid_place_within_a_wide_tolerance_is_not_the_answer() {
    use crate::xt::carrier::blend::{
        blend_surface_parameter_grid_with_index_and_budget,
        blend_surface_parameters_from_grid_for_fit_and_budget, BlendSectionDomain,
    };
    use crate::xt::carrier::geometry_work::{GeometryWorkBudget, MAX_ADAPTIVE_GEOMETRY_WORK};

    crate::test_support::with_decode_context(|ctx| {
        let (ir, surface) = ring_blend(false);
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        let budget = GeometryWorkBudget::from_context(ctx, MAX_ADAPTIVE_GEOMETRY_WORK);
        let grid = blend_surface_parameter_grid_with_index_and_budget(&index, &surface, 0, &budget)
            .unwrap()
            .unwrap();
        for turn in [0.9, 2.5] {
            let target = blend_surface_point(ctx, &ir, &surface, turn, 0.5)
                .unwrap()
                .unwrap();
            let found = blend_surface_parameters_from_grid_for_fit_and_budget(
                &index,
                &surface,
                target,
                10.0,
                &grid,
                BlendSectionDomain::Canonical,
                &budget,
            )
            .unwrap()
            .expect("the point is on the surface");
            assert!((found.u - turn).abs() < 1.0e-6, "{found:?}");
        }
    });
}

#[test]
fn curved_spline_spine_blend_converges_from_every_grid_start() {
    use crate::xt::carrier::blend::{
        blend_surface_parameter_grid_with_index_and_budget,
        blend_surface_parameters_from_grid_for_fit_and_budget, BlendSectionDomain,
    };
    use crate::xt::carrier::geometry_work::{GeometryWorkBudget, MAX_ADAPTIVE_GEOMETRY_WORK};

    crate::test_support::with_decode_context(|ctx| {
        let (ir, surface) = ring_blend(false);
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        let budget = GeometryWorkBudget::from_context(ctx, MAX_ADAPTIVE_GEOMETRY_WORK);
        let grid = blend_surface_parameter_grid_with_index_and_budget(&index, &surface, 0, &budget)
            .unwrap()
            .unwrap();
        // ring_blend(false) defines interior frames (v = 0.25, 0.5, 0.75) across all 9 u stations.
        assert_eq!(grid.len(), 9 * 3);
        for &(parameters, target) in &grid {
            let found = blend_surface_parameters_from_grid_for_fit_and_budget(
                &index,
                &surface,
                target,
                1.0e-7,
                &grid,
                BlendSectionDomain::Canonical,
                &budget,
            )
            .unwrap()
            .unwrap_or_else(|| panic!("grid start {parameters:?} must converge"));
            let eval = blend_surface_point(ctx, &ir, &surface, found.u, found.v)
                .unwrap()
                .unwrap();
            assert!(
                Point3::distance(eval, target) <= 1.0e-7,
                "start {parameters:?} -> {found:?} missed target"
            );
        }
        let u_mid = f64::midpoint(grid[0].0.u, grid[grid.len() - 1].0.u) * 0.37;
        let v_mid = 0.625;
        let off_grid = blend_surface_point(ctx, &ir, &surface, u_mid, v_mid)
            .unwrap()
            .unwrap();
        let found = blend_surface_parameters_from_grid_for_fit_and_budget(
            &index,
            &surface,
            off_grid,
            1.0e-7,
            &grid,
            BlendSectionDomain::Canonical,
            &budget,
        )
        .unwrap()
        .expect("off-grid midpoint target must converge");
        let eval = blend_surface_point(ctx, &ir, &surface, found.u, found.v)
            .unwrap()
            .unwrap();
        assert!(Point3::distance(eval, off_grid) <= 1.0e-7);
    });
}

#[test]
fn degree_1_spine_with_valid_contacts_skips_recentering() {
    use crate::xt::carrier::blend::{
        blend_section_frame_with_index_and_budget_and_options,
        model_curve_point_with_index_and_budget, model_curve_tangent_with_index_and_budget,
        parameter_on_spine,
    };
    use crate::xt::carrier::geometry_work::GeometryWorkBudget;

    const LIMIT: usize = 1 << 20;
    let (line_ir, surface) = two_plane_blend(Vector3::new(0.0, 0.0, 1.0));
    let mut deg1_ir = line_ir.clone();
    let spine = deg1_ir
        .geometry
        .curves
        .iter_mut()
        .find(|curve| curve.id.as_str() == "test:model:entity#synthetic:spine")
        .unwrap();
    spine.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
        cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 10.0, 10.0],
            vec![Point3::new(2.0, 2.0, 0.0), Point3::new(2.0, 2.0, 10.0)],
            None,
            false,
        )
        .unwrap(),
    ));
    let frame_work = |ir: &cadmpeg_ir::document::CadIr| {
        crate::test_support::with_decode_context(|ctx| {
            let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
            let spine_id = &ir
                .geometry
                .curves
                .iter()
                .find(|curve| curve.id.as_str() == "test:model:entity#synthetic:spine")
                .unwrap()
                .id;
            let spine_budget = GeometryWorkBudget::from_context(ctx, LIMIT);
            let u = parameter_on_spine(&index, spine_id, 5.0, &spine_budget).unwrap();
            let _ = model_curve_point_with_index_and_budget(&index, spine_id, u, &spine_budget)
                .unwrap();
            let _ = model_curve_tangent_with_index_and_budget(&index, spine_id, u, &spine_budget)
                .unwrap();
            let spine_work = LIMIT - spine_budget.remaining();
            let budget = GeometryWorkBudget::from_context(ctx, LIMIT);
            let mut seeds = Default::default();
            let frame = blend_section_frame_with_index_and_budget_and_options(
                &index, &surface, 5.0, 0, true, &mut seeds, &budget,
            )
            .unwrap()
            .expect("valid contacts yield a section frame");
            (frame, (LIMIT - budget.remaining()) - spine_work)
        })
    };
    let (line_frame, line_work) = frame_work(&line_ir);
    let (deg1_frame, deg1_work) = frame_work(&deg1_ir);
    assert_eq!(
        deg1_work, line_work,
        "degree-1 spine with valid contacts must skip recentering: deg1_work={deg1_work}, line_work={line_work}"
    );
    assert!(Point3::distance(deg1_frame.0 .0, line_frame.0 .0) < 1.0e-12);
}

#[test]
fn a_search_from_the_same_starts_finds_the_known_feet_at_any_tolerance() {
    use crate::xt::carrier::blend::{
        blend_surface_parameter_grid_with_index_and_budget,
        blend_surface_parameters_from_grid_for_fit_and_budget, BlendSectionDomain,
    };
    use crate::xt::carrier::geometry_work::GeometryWorkBudget;
    use cadmpeg_core::decode::test_support::work_charged;

    const GAP: f64 = 0.25;

    crate::test_support::with_decode_context(|ctx| {
        let (ir, surface) = ring_blend(false);
        let place = blend_surface_point(ctx, &ir, &surface, 1.1, 0.5)
            .unwrap()
            .unwrap();
        let point = Point3::new(place.x, place.y, place.z - GAP);
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        let known = GeometryWorkBudget::from_context(ctx, usize::MAX);
        let grid = blend_surface_parameter_grid_with_index_and_budget(&index, &surface, 0, &known)
            .unwrap()
            .unwrap();
        let find = |tolerance: f64, budget: &GeometryWorkBudget<'_>| {
            work_charged(|| {
                blend_surface_parameters_from_grid_for_fit_and_budget(
                    &index,
                    &surface,
                    point,
                    tolerance,
                    &grid,
                    BlendSectionDomain::Canonical,
                    budget,
                )
                .unwrap()
            })
        };
        let (narrow, searched) = find(1.0e-7, &known);
        assert_eq!(narrow, None);
        assert!(searched > 0);
        let (wide, again) = find(2.0 * GAP, &known);
        assert_eq!(again, 0);
        let fresh = GeometryWorkBudget::from_context(ctx, usize::MAX);
        assert!(wide.is_some());
        assert_eq!(wide, find(2.0 * GAP, &fresh).0);

        let work = fresh.consumed();
        assert!(work > 32);
        for part in 0..32 {
            let short = GeometryWorkBudget::from_context(ctx, work * part / 32);
            let (stopped, _) = find(2.0 * GAP, &short);
            assert!(
                stopped.is_none() || stopped == wide,
                "{part}: {stopped:?} is where the work ran out"
            );
        }
    });
}

#[test]
fn a_chart_point_searches_the_blend_grid_once_for_all_its_seeds() {
    use crate::xt::carrier::blend::{
        blend_surface_parameter_grid_with_index_and_budget,
        blend_surface_parameters_from_grid_for_fit_and_budget, BlendSectionDomain,
    };
    use crate::xt::carrier::geometry_work::GeometryWorkBudget;
    use crate::xt::carrier::intersection::chart_samples::ChartSamples;
    use crate::xt::carrier::support_uv::{
        complete_support_uv_with_budget_and_endpoint_witnesses, CompletionLedger,
        SerializedSupportUv, SupportUvCompletionScope, SupportUvLaneWork,
    };
    use cadmpeg_core::decode::test_support::work_charged;
    use cadmpeg_core::decode::WorkBudget;
    use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    use cadmpeg_ir::geometry::{Curve, ProceduralCurve};
    use cadmpeg_ir::ids::{CurveId, ProceduralCurveId};

    const FIT_TOLERANCE: f64 = 1.0e-7;

    crate::test_support::with_decode_context(|ctx| {
        let (mut ir, surface) = ring_blend(false);
        let off_surface = [1.1, 1.2].map(|turn| {
            let place = blend_surface_point(ctx, &ir, &surface, turn, 0.5)
                .unwrap()
                .unwrap();
            Point3::new(place.x, place.y, place.z - 0.25)
        });
        let grid_work = {
            let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
            let budget = GeometryWorkBudget::from_context(ctx, usize::MAX);
            let grid =
                blend_surface_parameter_grid_with_index_and_budget(&index, &surface, 0, &budget)
                    .unwrap()
                    .unwrap();
            let (found, work) = work_charged(|| {
                blend_surface_parameters_from_grid_for_fit_and_budget(
                    &index,
                    &surface,
                    off_surface[0],
                    FIT_TOLERANCE,
                    &grid,
                    BlendSectionDomain::Canonical,
                    &budget,
                )
            });
            assert_eq!(found.unwrap(), None);
            work
        };
        let curve = CurveId::mint("test:model:entity#synthetic:off-blend").unwrap();
        let procedural = ProceduralCurveId::mint("test:model:entity#synthetic:off-blend-proc")
            .expect("identity grammar");
        ir.geometry.curves.push(Curve::new(
            curve.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Line(
                cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                    off_surface[0],
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap(),
            )),
        ));
        let side = |surface| IntcurveSupportSide {
            surface,
            ..IntcurveSupportSide::new()
        };
        let context = IntcurveSupportContext::try_new(
            [side(Some(surface)), side(None)],
            [0.0, 1.0],
            [Vec::new(), Vec::new(), Vec::new()],
        )
        .unwrap();
        let _attached = ir.geometry.add_procedural_curve(
            &curve,
            ProceduralCurve::new(
                procedural.clone(),
                ProceduralCurveDefinition::Intersection {
                    context,
                    asm: None,
                    cache: None,
                },
            ),
        );
        let lane_work = |serialized: SerializedSupportUv| {
            let pending = [(
                procedural.clone(),
                ChartSamples::from_test_values(off_surface.to_vec(), vec![0.0, 1.0]).unwrap(),
                FIT_TOLERANCE,
                serialized,
            )];
            let budget = || GeometryWorkBudget::from_context(ctx, usize::MAX);
            let samples = || WorkBudget::new(usize::MAX);
            let (done, work) = work_charged(|| {
                let geometry = budget();
                geometry.with_workers(1, || {
                    complete_support_uv_with_budget_and_endpoint_witnesses(
                        &mut ir.clone(),
                        &pending,
                        (&samples(), &geometry),
                        (&samples(), &budget()),
                        SupportUvCompletionScope {
                            raises: &CompletionLedger::default(),
                            endpoint_witnesses: &mut std::collections::BTreeMap::new(),
                            lane_work: SupportUvLaneWork::default(),
                        },
                    )
                })
            });
            done.unwrap();
            work
        };
        let unseeded = lane_work(SerializedSupportUv::default());
        let seeds = Some(vec![[1.1, 0.5], [1.2, 0.5]]);
        let seeded = lane_work(SerializedSupportUv::from_values([seeds.clone(), seeds]));
        assert!(unseeded > grid_work, "{unseeded} {grid_work}");
        assert!(
            seeded < unseeded + grid_work,
            "{seeded} {unseeded} {grid_work}"
        );
    });
}

#[test]
fn refine_blend_surface_parameters_wraps_periodic_nurbs_spine_seam() {
    crate::test_support::with_decode_context(|ctx| {
        let (ir, surface) = ring_blend(true);
        let target_u = std::f64::consts::TAU - 0.1;
        let target = blend_surface_point(ctx, &ir, &surface, target_u, 0.5)
            .unwrap()
            .unwrap();
        let refined =
            refine_blend_surface_parameters(ctx, &ir, &surface, target, Point2::new(0.05, 0.5), 0)
                .unwrap()
                .expect("refined parameters across periodic spine seam");
        let reached = blend_surface_point(ctx, &ir, &surface, refined.u, refined.v)
            .unwrap()
            .unwrap();
        assert!(
            Point3::distance(reached, target) < 1.0e-7,
            "refined={refined:?} reached={reached:?} target={target:?}"
        );
        assert!(
            refined.u > std::f64::consts::PI,
            "expected wrapped spine u near TAU - 0.1, got {}",
            refined.u
        );
    });
}
