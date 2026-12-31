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
            ir.geometry
                .curves
                .push(Curve::new(id.clone(), line.clone()));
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
            .map(crate::scalar::FinitePoint3::get),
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
        ir.geometry
            .curves
            .push(Curve::new(id.clone(), line.clone()));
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
        ir.geometry.curves.push(Curve::new(
            id.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Line(
                crate::geometry::analytic::LineCurve::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap(),
            )),
        ));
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
        .map(crate::scalar::FinitePoint3::get),
        Ok(Point3::new(0.0, 0.0, 0.0))
    );
}

#[test]
fn model_differential_refusal_stops_later_derivatives() {
    use crate::eval::EvaluationFailure;
    use crate::scalar::{FinitePoint3, FiniteVector3};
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
    ir.geometry.surfaces.push(Surface::new(
        plane_id.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        )),
    ));
    let source_id = CurveId::mint("test:model:curve#source").unwrap();
    ir.geometry.curves.push(Curve::new(
        source_id.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Line(
            crate::geometry::analytic::LineCurve::try_new(
                Point3::new(0.0, 1.0, 5.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        )),
    ));
    let side = |surface, pcurve| IntcurveSupportSide {
        surface,
        pcurve,
        ..IntcurveSupportSide::new()
    };
    let proj_context = IntcurveSupportContext::try_new(
        [side(Some(plane_id.clone()), None), side(None, None)],
        [0.0, 4.0],
        std::array::from_fn(|_| Vec::new()),
    )
    .unwrap();
    let proj_id = CurveId::mint("test:model:curve#proj").unwrap();
    let proj_proc = ProceduralCurveId::mint("test:model:procedural-curve#proj").unwrap();
    ir.geometry.curves.push(Curve::new(
        proj_id.clone(),
        CurveGeometry::Procedural {
            construction: proj_proc.clone(),
            cache: None,
        },
    ));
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
    ir.geometry.curves.push(Curve::new(
        sc_id.clone(),
        CurveGeometry::Procedural {
            construction: sc_proc.clone(),
            cache: None,
        },
    ));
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
        ir.geometry.surfaces.push(Surface::new(
            sweep_id.clone(),
            SurfaceGeometry::Procedural {
                construction: sweep_proc.clone(),
                cache: None,
            },
        ));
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
        ir.geometry.surfaces.push(Surface::new(
            id.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                PlaneSurface::try_new(origin, normal, ref_dir).unwrap(),
            )),
        ));
        supports.push(id);
    }
    let supports: [SurfaceId; 2] = supports.try_into().unwrap();
    let pcurve = PcurveGeometry::Line(
        LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)).unwrap(),
    );
    let curve_id = CurveId::mint("test:model:curve#ti").unwrap();
    // Shifted cache (y = 5.0) disagrees with the supports (y = 0.0).
    ir.geometry.curves.push(Curve::new(
        curve_id.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Line(
            crate::geometry::analytic::LineCurve::try_new(
                Point3::new(0.0, 5.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        )),
    ));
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
    assert_eq!(
        model_curve_parameter_near_point_with_tolerance(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &index,
            &curve_id,
            point.get(),
            0.5,
            NonNegativeLength::new(1.0e-6).unwrap(),
        )
        .unwrap()
        .map(crate::scalar::FiniteReal::get),
        Some(1.0)
    );
}

fn projection_fixture(
    surface: crate::geometry::SolvedSurfaceGeometry,
    source_geom: SolvedCurveGeometry,
) -> (CadIr, CurveId) {
    use crate::geometry::curve_payloads::ProjectionCurvePayload;
    use crate::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
    use crate::geometry::surface_curves::ProjectionTail;
    use crate::geometry::{Surface, SurfaceGeometry};
    use crate::ids::SurfaceId;

    let mut ir = CadIr::empty();
    let source = CurveId::mint("test:proj:curve#source").unwrap();
    let proj = CurveId::mint("test:proj:curve#proj").unwrap();
    let support = SurfaceId::mint("test:proj:surface#support").unwrap();
    ir.geometry.curves.push(Curve::new(
        source.clone(),
        CurveGeometry::Solved(source_geom),
    ));
    ir.geometry.surfaces.push(Surface::new(
        support.clone(),
        SurfaceGeometry::Solved(surface),
    ));
    let side = |s| IntcurveSupportSide {
        surface: s,
        ..IntcurveSupportSide::new()
    };
    let context = IntcurveSupportContext::try_new(
        [side(Some(support)), side(None)],
        [-10.0, 10.0],
        std::array::from_fn(|_| Vec::new()),
    )
    .unwrap();
    let payload = ProjectionCurvePayload::try_new(
        context,
        false,
        source,
        ProjectionTail::EarlyClose { flag: false },
        None,
    )
    .unwrap();
    let proc_id = ProceduralCurveId::mint("test:proj:proc#proj").unwrap();
    ir.geometry.curves.push(Curve::new(
        proj.clone(),
        CurveGeometry::Procedural {
            construction: proc_id.clone(),
            cache: None,
        },
    ));
    ir.geometry.procedural_curves.push(ProceduralCurve::new(
        proc_id,
        ProceduralCurveDefinition::Projection(payload),
    ));
    (ir, proj)
}

#[test]
fn projection_differential_matches_finite_differences_on_cylinder_nurbs_transformed_and_small_scale(
) {
    use crate::geometry::analytic::CylinderSurface;
    use crate::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
    use crate::geometry::SolvedSurfaceGeometry;
    use crate::transform::Transform;

    let adm = crate::eval::admission::EvaluationAdmission::Standard;
    let check = |name: &str,
                 surface: SolvedSurfaceGeometry,
                 source: SolvedCurveGeometry,
                 t: f64,
                 h: f64,
                 scale: f64| {
        let (ir, proj) = projection_fixture(surface, source);
        let index = crate::index::ModelIndex::build(&ir);
        let p_m = model_curve_point_by_id(adm, &index, &proj, t - h)
            .unwrap_or_else(|e| panic!("{name} p- failed: {e:?}"))
            .get();
        let p_0 = model_curve_point_by_id(adm, &index, &proj, t)
            .unwrap_or_else(|e| panic!("{name} p0 failed: {e:?}"))
            .get();
        let p_p = model_curve_point_by_id(adm, &index, &proj, t + h)
            .unwrap_or_else(|e| panic!("{name} p+ failed: {e:?}"))
            .get();
        let fd_tan = p_p.vector_from(p_m).scale(0.5 / h);
        let diff = model_curve_differential_by_id(adm, &index, &proj, t)
            .unwrap_or_else(|e| panic!("{name} diff failed: {e:?}"));
        assert!(
            diff.point.distance(p_0) <= 1.0e-12 * scale,
            "{name}: point mismatch"
        );
        let tan = diff
            .tangent
            .unwrap_or_else(|e| panic!("{name} tangent failed: {e:?}"))
            .get();
        assert!(
            (tan - fd_tan).norm() <= 1.0e-5 * fd_tan.norm().max(scale),
            "{name}: tan={tan:?} fd={fd_tan:?}"
        );
        assert_eq!(
            diff.acceleration,
            Err(crate::eval::EvaluationFailure::NoValue),
            "{name}: non-plane projection acceleration must be NoValue"
        );
    };

    let unit = |x: f64, y: f64, z: f64| {
        let v = Vector3::new(x, y, z);
        v.scale(v.norm().recip())
    };
    // Cylinder (unit scale) with off-surface skewed line.
    let cyl = CylinderSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        3.0,
    )
    .unwrap();
    let line = SolvedCurveGeometry::Line(
        crate::geometry::analytic::LineCurve::try_new(
            Point3::new(5.0, 0.4, 0.2),
            unit(0.1, 1.0, 0.5),
        )
        .unwrap(),
    );
    check(
        "cylinder",
        SolvedSurfaceGeometry::Cylinder(cyl),
        line,
        0.5,
        1.0e-4,
        1.0,
    );

    // Small-scale cylinder (r = 1e-5 => det ~ 1e-20, below old 1e-18 threshold).
    let s = 1.0e-5;
    let small_cyl = CylinderSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        3.0 * s,
    )
    .unwrap();
    let small_line = SolvedCurveGeometry::Line(
        crate::geometry::analytic::LineCurve::try_new(
            Point3::new(5.0 * s, 0.4 * s, 0.2 * s),
            unit(0.1, 1.0, 0.5),
        )
        .unwrap(),
    );
    check(
        "small-cylinder",
        SolvedSurfaceGeometry::Cylinder(small_cyl),
        small_line,
        0.5 * s,
        1.0e-4 * s,
        s,
    );

    // Bicubic NURBS saddle patch with off-surface line.
    let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    let mut rows = Vec::new();
    for i in 0..4 {
        let x = -1.0 + 2.0 * f64::from(i) / 3.0;
        let mut row = Vec::new();
        for j in 0..4 {
            let y = -1.0 + 2.0 * f64::from(j) / 3.0;
            let z = 0.4 * (x * x - y * y) + 0.1 * x * y;
            row.push(Point3::new(x, y, z));
        }
        rows.push(row);
    }
    let nurbs = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(3, knots.clone(), false),
        NurbsSurfaceAxis::new(3, knots, false),
        NurbsSurfaceLanes::new(rows, None),
        false,
    )
    .unwrap();
    let nurbs_line = SolvedCurveGeometry::Line(
        crate::geometry::analytic::LineCurve::try_new(
            Point3::new(-0.3, -0.2, 0.8),
            unit(0.6, 0.5, 0.1),
        )
        .unwrap(),
    );
    check(
        "nurbs",
        SolvedSurfaceGeometry::Nurbs(nurbs),
        nurbs_line,
        0.6,
        1.0e-4,
        1.0,
    );

    // Rigid transformed cylinder.
    let angle = 0.7_f64;
    let rigid = Transform::affine([
        [angle.cos(), -angle.sin(), 0.0, 1.5],
        [angle.sin(), angle.cos(), 0.0, -0.8],
        [0.0, 0.0, 1.0, 0.3],
    ])
    .unwrap();
    let placed_rigid = crate::geometry::PlacedSurface::try_new(
        Box::new(SolvedSurfaceGeometry::Cylinder(cyl)),
        rigid,
    )
    .unwrap();
    check(
        "rigid-transformed-cylinder",
        SolvedSurfaceGeometry::Transformed(placed_rigid),
        SolvedCurveGeometry::Line(
            crate::geometry::analytic::LineCurve::try_new(
                rigid.apply_point(Point3::new(5.0, 0.4, 0.2)).unwrap().get(),
                rigid.apply_vector(unit(0.1, 1.0, 0.5)).unwrap().get(),
            )
            .unwrap(),
        ),
        0.5,
        1.0e-4,
        1.0,
    );

    // Non-uniformly scaled transformed cylinder.
    let scaled = Transform::affine([
        [1.5, 0.0, 0.0, 0.5],
        [0.0, 1.0, 0.0, -0.2],
        [0.0, 0.0, 1.2, 0.1],
    ])
    .unwrap();
    let placed_scaled = crate::geometry::PlacedSurface::try_new(
        Box::new(SolvedSurfaceGeometry::Cylinder(cyl)),
        scaled,
    )
    .unwrap();
    check(
        "scaled-transformed-cylinder",
        SolvedSurfaceGeometry::Transformed(placed_scaled),
        SolvedCurveGeometry::Line(
            crate::geometry::analytic::LineCurve::try_new(
                Point3::new(7.5, 1.2, 0.4),
                unit(0.2, 1.0, 0.3),
            )
            .unwrap(),
        ),
        0.4,
        1.0e-4,
        1.0,
    );
}

#[test]
fn projection_differential_propagates_work_exhausted_refusal() {
    use crate::geometry::analytic::CylinderSurface;
    use crate::geometry::SolvedSurfaceGeometry;

    let cyl = CylinderSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        3.0,
    )
    .unwrap();
    let line = SolvedCurveGeometry::Line(
        crate::geometry::analytic::LineCurve::try_new(
            Point3::new(5.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
        )
        .unwrap(),
    );
    let (ir, proj) = projection_fixture(SolvedSurfaceGeometry::Cylinder(cyl), line);
    let index = crate::index::ModelIndex::build(&ir);
    let mut saw_exhausted = false;
    for budget_size in 0..=8 {
        let budget = cadmpeg_core::decode::WorkBudget::new(budget_size);
        let result = crate::eval::admission::EvaluationAdmission::Standard
            .within_work_slice(&budget, |adm| {
                model_curve_differential_by_id(adm, &index, &proj, 0.25)
            });
        match result {
            Err(crate::eval::EvaluationFailure::WorkExhausted) => saw_exhausted = true,
            Ok(diff) => {
                assert!(
                    !matches!(
                        diff.tangent,
                        Err(crate::eval::EvaluationFailure::WorkExhausted)
                    ),
                    "WorkExhausted trapped in Ok tangent at budget {budget_size}"
                );
                assert!(
                    !matches!(
                        diff.acceleration,
                        Err(crate::eval::EvaluationFailure::WorkExhausted)
                    ),
                    "WorkExhausted trapped in Ok acceleration at budget {budget_size}"
                );
            }
            Err(_) => {}
        }
    }
    assert!(
        saw_exhausted,
        "expected at least one budget to exhaust work"
    );
}

#[test]
fn unsettled_affine_projection_returns_no_value() {
    use crate::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
    use crate::geometry::SolvedSurfaceGeometry;
    use crate::transform::Transform;

    // Quadratic-in-u surface S(u, v) = (u^2, u^2 v, u^2): at u = 0 both first
    // partials (du and dv) are identically zero, so `foot::surface_foot` cannot
    // compute a step from the clamped seed at u = 0 (`settled == false`) and
    // projection must return `NoValue` rather than the unsettled seed point.
    let nurbs = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceLanes::new(
            vec![
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 0.0, 0.0)],
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 0.0, 0.0)],
                vec![Point3::new(1.0, 0.0, 1.0), Point3::new(1.0, 1.0, 1.0)],
            ],
            None,
        ),
        false,
    )
    .unwrap();
    let scaled = Transform::affine([
        [2.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .unwrap();
    let placed = crate::geometry::PlacedSurface::try_new(
        Box::new(SolvedSurfaceGeometry::Nurbs(nurbs)),
        scaled,
    )
    .unwrap();
    let line = SolvedCurveGeometry::Line(
        crate::geometry::analytic::LineCurve::try_new(
            Point3::new(0.0, 0.0, -2.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    );
    let (ir, proj) = projection_fixture(SolvedSurfaceGeometry::Transformed(placed), line);
    let index = crate::index::ModelIndex::build(&ir);
    let adm = crate::eval::admission::EvaluationAdmission::Standard;
    assert_eq!(
        model_curve_point_by_id(adm, &index, &proj, 0.0),
        Err(crate::eval::EvaluationFailure::NoValue)
    );
    assert!(matches!(
        model_curve_differential_by_id(adm, &index, &proj, 0.0),
        Err(crate::eval::EvaluationFailure::NoValue)
    ));
}

#[test]
fn surface_on_pcurve_differential_reversed_range_scale_overflow_and_refusal() {
    use crate::geometry::analytic::CylinderSurface;
    use crate::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
    use crate::geometry::pcurve::{LinePcurve, PcurveGeometry};
    use crate::geometry::procedural_curves::SupportPcurve;
    use crate::geometry::surface_curves::SurfaceCurveFamily;
    use crate::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
    use crate::ids::SurfaceId;
    use crate::math::Point2;
    use crate::scalar::DirectedParameterRange;

    let build = |source_range: [f64; 2], pcurve_range: [f64; 2]| {
        let mut ir = CadIr::empty();
        let surf_id = SurfaceId::mint("test:soc:surface#cyl").unwrap();
        let curve_id = CurveId::mint("test:soc:curve#param").unwrap();
        let proc_id = ProceduralCurveId::mint("test:soc:proc#param").unwrap();
        ir.geometry.surfaces.push(Surface::new(
            surf_id.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                CylinderSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    2.0,
                )
                .unwrap(),
            )),
        ));
        let pcurve = SupportPcurve::new(
            PcurveGeometry::Line(
                LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(0.25, 0.5)).unwrap(),
            ),
            Some(DirectedParameterRange::new(pcurve_range).unwrap()),
        );
        let context = IntcurveSupportContext::try_new(
            [
                IntcurveSupportSide {
                    surface: Some(surf_id),
                    pcurve: Some(pcurve),
                    ..IntcurveSupportSide::new()
                },
                IntcurveSupportSide::new(),
            ],
            source_range,
            std::array::from_fn(|_| Vec::new()),
        )
        .unwrap();
        ir.geometry.curves.push(Curve::new(
            curve_id.clone(),
            CurveGeometry::Procedural {
                construction: proc_id.clone(),
                cache: None,
            },
        ));
        ir.geometry.procedural_curves.push(ProceduralCurve::new(
            proc_id,
            ProceduralCurveDefinition::SurfaceCurve {
                family: SurfaceCurveFamily::Parametric {
                    context,
                    tail: None,
                },
                fit_tolerance: None,
            },
        ));
        (ir, curve_id)
    };

    // Reversed pcurve range with non-unit scale (-2.0).
    let (ir, curve_id) = build([0.0, 2.0], [4.0, 0.0]);
    let index = crate::index::ModelIndex::build(&ir);
    let adm = crate::eval::admission::EvaluationAdmission::Standard;
    let t = 0.7;
    let h = 1.0e-5;
    let p_m = model_curve_point_by_id(adm, &index, &curve_id, t - h)
        .unwrap()
        .get();
    let p_0 = model_curve_point_by_id(adm, &index, &curve_id, t)
        .unwrap()
        .get();
    let p_p = model_curve_point_by_id(adm, &index, &curve_id, t + h)
        .unwrap()
        .get();
    let fd_tan = p_p.vector_from(p_m).scale(0.5 / h);
    let fd_acc = (p_p.vector_from(p_0) - p_0.vector_from(p_m)).scale(1.0 / (h * h));
    let diff = model_curve_differential_by_id(adm, &index, &curve_id, t).unwrap();
    assert!((diff.tangent.unwrap().get() - fd_tan).norm() < 1.0e-6);
    assert!((diff.acceleration.unwrap().get() - fd_acc).norm() < 1.0e-3);

    // Budget exhaustion never leaves WorkExhausted inside an Ok differential.
    let mut saw_exhausted = false;
    for budget_size in 0..=8 {
        let budget = cadmpeg_core::decode::WorkBudget::new(budget_size);
        let result = crate::eval::admission::EvaluationAdmission::Standard
            .within_work_slice(&budget, |limited| {
                model_curve_differential_by_id(limited, &index, &curve_id, t)
            });
        match result {
            Err(crate::eval::EvaluationFailure::WorkExhausted) => saw_exhausted = true,
            Ok(diff) => {
                assert!(
                    !matches!(
                        diff.tangent,
                        Err(crate::eval::EvaluationFailure::WorkExhausted)
                    ),
                    "WorkExhausted trapped in Ok tangent at budget {budget_size}"
                );
                assert!(
                    !matches!(
                        diff.acceleration,
                        Err(crate::eval::EvaluationFailure::WorkExhausted)
                    ),
                    "WorkExhausted trapped in Ok acceleration at budget {budget_size}"
                );
            }
            Err(_) => {}
        }
    }
    assert!(
        saw_exhausted,
        "expected at least one budget to exhaust work"
    );

    // Overflowing scale in parametric_parameter returns NonFinite.
    let (overflow_ir, overflow_id) = build([0.0, 1.0e-200], [0.0, 1.0e200]);
    let overflow_index = crate::index::ModelIndex::build(&overflow_ir);
    assert!(matches!(
        model_curve_differential_by_id(adm, &overflow_index, &overflow_id, 0.5e-200),
        Err(crate::eval::EvaluationFailure::NonFinite(_))
    ));
}

#[test]
fn nurbs_pcurve_differential_keeps_valid_tangent_when_second_basis_is_none() {
    use crate::math::Point2;
    use crate::scalar::FiniteReal;

    let knots = vec![0.0, 0.0, 0.0, 1.0e-200, 1.0e-200, 1.0e-200];
    let poles = [
        Point2::new(0.0, 0.0),
        Point2::new(0.5, 1.0),
        Point2::new(1.0, 0.0),
    ];
    let adm = crate::eval::admission::EvaluationAdmission::Standard;
    let scratch = crate::eval::decode::Scratch::new(adm);
    let t = FiniteReal::new(0.5e-200).unwrap();
    let diff = crate::eval::nurbs_pcurve_differential_with(
        &scratch,
        2,
        &knots,
        poles.len(),
        |i| {
            poles
                .get(i)
                .and_then(|p| crate::scalar::FinitePoint3::new(Point3::new(p.u, p.v, 0.0)))
        },
        None,
        t,
    )
    .expect("pcurve differential should succeed");
    assert!(
        diff.tangent.is_ok(),
        "valid finite tangent must not be dropped when second derivative overflows: {:?}",
        diff.tangent
    );
    assert!(diff.acceleration.is_none());
}
