// SPDX-License-Identifier: Apache-2.0

use crate::eval::model_curve_differential_by_id;
use crate::eval::model_curve_parameter_near_point_with_tolerance;
use crate::eval::model_curve_point_by_id;
use crate::geometry::procedural_curves::ProceduralCurveDefinition;
use crate::geometry::Curve;
use crate::geometry::CurveGeometry;
use crate::geometry::ProceduralCurve;
use crate::geometry::SolvedCurveGeometry;
use crate::ids::CurveId;
use crate::math::Point3;
use crate::math::Vector3;
use crate::scalar::NonNegativeLength;
use crate::CadIr;

use crate::ids::ProceduralCurveId;

#[test]
fn cached_subset_retains_local_parameters_for_points_derivatives_and_inversion() {
    let source = CurveId::mint("test:model:curve#source").unwrap();
    let subset = CurveId::mint("test:model:curve#subset").unwrap();
    let line = CurveGeometry::Solved(SolvedCurveGeometry::Line(
        crate::geometry::analytic::LineCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    ));
    for sense in [true, false] {
        let mut ir = CadIr::empty();
        for id in [&source, &subset] {
            ir.geometry.curves.push(Curve {
                parameter_range: None,
                id: id.clone(),
                geometry: line.clone(),
                source_object: None,
            });
        }
        ir.geometry
            .add_procedural_curve(
                &subset,
                ProceduralCurve::new(
                    ProceduralCurveId::mint("test:model:procedural-curve#subset").unwrap(),
                    ProceduralCurveDefinition::Subset(
                        crate::geometry::curve_payloads::SubsetCurveConstruction::try_new(
                            source.clone(),
                            [2.0, 5.0],
                            sense,
                            None,
                        )
                        .unwrap(),
                    ),
                ),
            )
            .unwrap();
        let index = crate::index::ModelIndex::build(&ir);
        let expected = Point3::new(if sense { 3.0 } else { 4.0 }, 0.0, 0.0);
        assert_eq!(
            model_curve_point_by_id(
                crate::eval::admission::EvaluationAdmission::Standard,
                &index,
                &subset,
                1.0
            )
            .map(crate::units::FinitePoint3::get),
            Ok(expected)
        );
        let differential = model_curve_differential_by_id(
            crate::eval::admission::EvaluationAdmission::Standard,
            &index,
            &subset,
            1.0,
        )
        .unwrap();
        assert_eq!(differential.point, expected);
        assert_eq!(
            differential.tangent.unwrap().get(),
            Vector3::new(if sense { 1.0 } else { -1.0 }, 0.0, 0.0)
        );
        assert_eq!(
            differential.acceleration.unwrap().get(),
            Vector3::new(0.0, 0.0, 0.0)
        );
        assert_eq!(
            model_curve_parameter_near_point_with_tolerance(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                &index,
                &subset,
                expected,
                1.0,
                NonNegativeLength::ZERO,
            )
            .expect("find the model curve parameter near the point")
            .map(crate::scalar::FiniteReal::get),
            Some(1.0),
        );
        assert_eq!(
            model_curve_point_by_id(
                crate::eval::admission::EvaluationAdmission::Standard,
                &index,
                &subset,
                4.0
            ),
            Err(crate::eval::EvaluationFailure::NoValue)
        );
    }
}

#[test]
fn a_replica_inverts_a_far_point_within_the_largest_tolerance() {
    let source = CurveId::mint("test:model:curve#source").unwrap();
    let replica = CurveId::mint("test:model:curve#replica").unwrap();
    let line = CurveGeometry::Solved(SolvedCurveGeometry::Line(
        crate::geometry::analytic::LineCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    ));
    let mut ir = CadIr::empty();
    for id in [&source, &replica] {
        ir.geometry.curves.push(Curve {
            parameter_range: None,
            id: id.clone(),
            geometry: line.clone(),
            source_object: None,
        });
    }
    ir.geometry
        .add_procedural_curve(
            &replica,
            ProceduralCurve::new(
                ProceduralCurveId::mint("test:model:procedural-curve#replica").unwrap(),
                ProceduralCurveDefinition::Replica {
                    source,
                    transform: crate::transform::Transform::identity(),
                },
            ),
        )
        .unwrap();
    let parameter = model_curve_parameter_near_point_with_tolerance(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &crate::index::ModelIndex::build(&ir),
        &replica,
        Point3::new(3.0, 40.0, 0.0),
        0.0,
        NonNegativeLength::new(f64::MAX).unwrap(),
    )
    .expect("find the model curve parameter near the point")
    .map(crate::scalar::FiniteReal::get);
    assert_eq!(parameter, Some(3.0));
}

#[test]
fn subset_curve_over_wide_interval_maps_finite_local_parameter() {
    let source = CurveId::mint("test:model:curve#wide-source").unwrap();
    let subset = CurveId::mint("test:model:curve#wide-subset").unwrap();
    let mut ir = CadIr::empty();
    for id in [&source, &subset] {
        ir.geometry.curves.push(Curve {
            parameter_range: None,
            id: id.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
                crate::geometry::analytic::LineCurve::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap(),
            )),
            source_object: None,
        });
    }
    ir.geometry
        .add_procedural_curve(
            &subset,
            ProceduralCurve::new(
                ProceduralCurveId::mint("test:model:procedural-curve#wide-subset").unwrap(),
                ProceduralCurveDefinition::Subset(
                    crate::geometry::curve_payloads::SubsetCurveConstruction::try_new(
                        source,
                        [-f64::MAX, f64::MAX],
                        true,
                        None,
                    )
                    .unwrap(),
                ),
            ),
        )
        .unwrap();
    let index = crate::index::ModelIndex::build(&ir);
    assert_eq!(
        model_curve_point_by_id(
            crate::eval::admission::EvaluationAdmission::Standard,
            &index,
            &subset,
            f64::MAX
        )
        .map(crate::units::FinitePoint3::get),
        Ok(Point3::new(0.0, 0.0, 0.0))
    );
}

#[test]
fn model_differential_refusal_stops_later_derivatives() {
    use crate::eval::EvaluationFailure;
    use crate::units::{FinitePoint3, FiniteVector3};
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    for tangent_refuses in [false, true] {
        let mut policy = DecodePolicy::service();
        policy.limits.max_recursion_depth = 0;
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let first = ctx
            .enter_nested_limit("test model derivative")
            .expect_err("zero depth refuses");
        let acceleration_called = std::cell::Cell::new(false);
        let result = crate::eval::differential_at(
            Ok(FinitePoint3::ZERO),
            || {
                if tangent_refuses {
                    Err(EvaluationFailure::ResourceLimit(first))
                } else {
                    Ok(FiniteVector3::ZERO)
                }
            },
            || {
                acceleration_called.set(true);
                Err(EvaluationFailure::ResourceLimit(first))
            },
        );
        let Err(failure) = result else {
            panic!("a derivative refusal must leave the model evaluation");
        };
        assert_eq!(failure, EvaluationFailure::ResourceLimit(first));
        assert_eq!(acceleration_called.get(), !tangent_refuses);
        assert!(
            matches!(ctx.finish_session(), Err(cadmpeg_core::CodecError::ResourceLimit(sticky)) if sticky == first)
        );
    }
}

#[test]
fn cacheless_projection_and_parametric_surface_curve_evaluate_differentials_and_sweep_partials() {
    use crate::geometry::analytic::PlaneSurface;
    use crate::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
    use crate::geometry::pcurve::{LinePcurve, PcurveGeometry};
    use crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use crate::geometry::surface_curves::{ProjectionTail, SurfaceCurveFamily};
    use crate::geometry::surface_payloads::LinearSweepSurfaceConstruction;
    use crate::geometry::{ProceduralSurface, SolvedSurfaceGeometry, Surface, SurfaceGeometry};
    use crate::ids::{ProceduralSurfaceId, SurfaceId};
    use crate::math::Point2;

    let mut ir = CadIr::empty();
    let plane_id = SurfaceId::mint("test:model:surface#plane").unwrap();
    ir.geometry.surfaces.push(Surface {
        id: plane_id.clone(),
        source_object: None,
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        )),
    });
    let source_id = CurveId::mint("test:model:curve#source").unwrap();
    ir.geometry.curves.push(Curve {
        id: source_id.clone(),
        source_object: None,
        parameter_range: None,
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
            crate::geometry::analytic::LineCurve::try_new(
                Point3::new(0.0, 1.0, 5.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        )),
    });
    let side = |surface, pcurve| IntcurveSupportSide { surface, pcurve };
    let proj_context = IntcurveSupportContext::try_new(
        [side(Some(plane_id.clone()), None), side(None, None)],
        [0.0, 4.0],
        std::array::from_fn(|_| Vec::new()),
    )
    .unwrap();
    let proj_id = CurveId::mint("test:model:curve#proj").unwrap();
    let proj_proc = ProceduralCurveId::mint("test:model:procedural-curve#proj").unwrap();
    ir.geometry.curves.push(Curve {
        id: proj_id.clone(),
        source_object: None,
        parameter_range: None,
        geometry: CurveGeometry::Procedural {
            construction: proj_proc.clone(),
            cache: None,
        },
    });
    ir.geometry.procedural_curves.push(ProceduralCurve::new(
        proj_proc,
        ProceduralCurveDefinition::Projection(
            crate::geometry::curve_payloads::ProjectionCurvePayload::try_new(
                proj_context,
                false,
                source_id,
                ProjectionTail::EarlyClose { flag: false },
                None,
            )
            .unwrap(),
        ),
    ));

    let pcurve = crate::geometry::procedural_curves::SupportPcurve::new(
        PcurveGeometry::Line(
            LinePcurve::try_new(Point2::new(0.0, 2.0), Point2::new(1.0, 0.0)).unwrap(),
        ),
        None,
    );
    let sc_context = IntcurveSupportContext::try_new(
        [side(Some(plane_id), Some(pcurve)), side(None, None)],
        [0.0, 4.0],
        std::array::from_fn(|_| Vec::new()),
    )
    .unwrap();
    let sc_id = CurveId::mint("test:model:curve#sc").unwrap();
    let sc_proc = ProceduralCurveId::mint("test:model:procedural-curve#sc").unwrap();
    ir.geometry.curves.push(Curve {
        id: sc_id.clone(),
        source_object: None,
        parameter_range: None,
        geometry: CurveGeometry::Procedural {
            construction: sc_proc.clone(),
            cache: None,
        },
    });
    ir.geometry.procedural_curves.push(ProceduralCurve::new(
        sc_proc,
        ProceduralCurveDefinition::SurfaceCurve {
            family: SurfaceCurveFamily::Parametric {
                context: sc_context,
                tail: None,
            },
            fit_tolerance: None,
        },
    ));

    for (name, directrix, expected_y) in
        [("projection", proj_id, 1.0), ("surface_curve", sc_id, 2.0)]
    {
        let sweep_id = SurfaceId::mint(format!("test:model:surface#sweep-{name}")).unwrap();
        let sweep_proc =
            ProceduralSurfaceId::mint(format!("test:model:procedural-surface#sweep-{name}"))
                .unwrap();
        ir.geometry.surfaces.push(Surface {
            id: sweep_id.clone(),
            source_object: None,
            geometry: SurfaceGeometry::Procedural {
                construction: sweep_proc.clone(),
                cache: None,
            },
        });
        ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
            sweep_proc,
            ProceduralSurfaceDefinition::LinearSweep(
                LinearSweepSurfaceConstruction::try_new(
                    directrix.clone(),
                    Vector3::new(0.0, 0.0, 1.0),
                )
                .unwrap(),
            ),
            None,
        ));
        let index = crate::index::ModelIndex::build(&ir);
        let adm = crate::eval::admission::EvaluationAdmission::Standard;
        let pt = crate::eval::model_surface_point_by_id(adm, &index, &sweep_id, 1.5, 2.0)
            .expect("sweep point");
        assert!(
            pt.distance(Point3::new(1.5, expected_y, 2.0)) < 1.0e-12,
            "{name}: {pt:?}"
        );
        let partials = crate::eval::model_surface_partials_by_id(adm, &index, &sweep_id, 1.5, 2.0)
            .unwrap_or_else(|e| panic!("{name} partials failed: {e:?}"));
        assert!(
            partials.point.distance(Point3::new(1.5, expected_y, 2.0)) < 1.0e-12,
            "{name}: {:?}",
            partials.point
        );
        assert!(
            (partials.du.get() - Vector3::new(1.0, 0.0, 0.0)).norm() < 1.0e-12,
            "{name}: du={:?}",
            partials.du
        );
        assert!(
            (partials.dv.get() - Vector3::new(0.0, 0.0, 1.0)).norm() < 1.0e-12,
            "{name}: dv={:?}",
            partials.dv
        );
    }
}

#[test]
fn parameterized_tolerant_intersection_point_and_differential_agree_with_cache() {
    use crate::geometry::analytic::PlaneSurface;
    use crate::geometry::intersection_curves::{
        TolerantIntersectionConstruction, TolerantIntersectionParameterization,
    };
    use crate::geometry::pcurve::{LinePcurve, PcurveGeometry};
    use crate::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
    use crate::ids::SurfaceId;
    use crate::math::Point2;

    let mut ir = CadIr::empty();
    let mut supports = Vec::new();
    for (name, origin, normal, ref_dir) in [
        (
            "s0",
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        ),
        (
            "s1",
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        ),
    ] {
        let id = SurfaceId::mint(format!("test:model:surface#{name}")).unwrap();
        ir.geometry.surfaces.push(Surface {
            id: id.clone(),
            source_object: None,
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                PlaneSurface::try_new(origin, normal, ref_dir).unwrap(),
            )),
        });
        supports.push(id);
    }
    let supports: [SurfaceId; 2] = supports.try_into().unwrap();
    let pcurve = PcurveGeometry::Line(
        LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)).unwrap(),
    );
    let curve_id = CurveId::mint("test:model:curve#ti").unwrap();
    ir.geometry.curves.push(Curve {
        id: curve_id.clone(),
        parameter_range: None,
        source_object: None,
        // Shifted cache (y = 5.0) disagrees with the supports (y = 0.0).
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
            crate::geometry::analytic::LineCurve::try_new(
                Point3::new(0.0, 5.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        )),
    });
    ir.geometry
        .add_procedural_curve(
            &curve_id,
            ProceduralCurve::new(
                ProceduralCurveId::mint("test:model:procedural-curve#ti").unwrap(),
                ProceduralCurveDefinition::TolerantIntersection {
                    construction: TolerantIntersectionConstruction::try_new(
                        supports,
                        [Point3::new(0.0, 0.0, 0.0), Point3::new(2.0, 0.0, 0.0)],
                        1.0e-6,
                    )
                    .unwrap(),
                    parameterization: Some(
                        TolerantIntersectionParameterization::try_new(
                            [pcurve.clone(), pcurve],
                            [0.0, 2.0],
                        )
                        .unwrap(),
                    ),
                    cache: None,
                },
            ),
        )
        .unwrap();
    let index = crate::index::ModelIndex::build(&ir);
    let adm = crate::eval::admission::EvaluationAdmission::Standard;
    let point = model_curve_point_by_id(adm, &index, &curve_id, 1.0).expect("point from supports");
    let diff = model_curve_differential_by_id(adm, &index, &curve_id, 1.0)
        .expect("differential from supports");
    assert!(
        diff.point.distance(point.get()) < 1.0e-12,
        "differential point {:?} disagrees with point {:?}",
        diff.point,
        point
    );
    assert!((diff.tangent.unwrap().get() - Vector3::new(1.0, 0.0, 0.0)).norm() < 1.0e-12);
}
