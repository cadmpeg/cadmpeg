// SPDX-License-Identifier: Apache-2.0
//! Decode-owner unit tests.

use crate::decode::selection::{
    rmfastload_selected_bodies, rmfastload_stream_indices, select_active_body,
};
use cadmpeg_core::decode::WorkBudget;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{
    intersection_curves::IntcurveSupportContext,
    intersection_curves::IntcurveSupportSide,
    nurbs::{NurbsCurve, NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes},
    pcurve::PcurveGeometry,
    procedural_curves::ProceduralCurveDefinition,
    procedural_surfaces::ProceduralSurfaceDefinition,
    Curve, CurveGeometry, ProceduralCurve, ProceduralSurface, SolvedCurveGeometry,
    SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CurveId, EdgeId, PointId, ProceduralCurveId, ProceduralSurfaceId, SurfaceId, VertexId,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{NonNegativeLength, NonNegativeReal};
use cadmpeg_ir::topology::{Body, BodyKind, Edge, Point, Vertex};
use cadmpeg_ir::AnnotationBuilder;
use cadmpeg_parasolid::xt::carrier::blend::{surface_contact_direction, surface_offset_lineage};
use cadmpeg_parasolid::xt::carrier::offset::test_support::certified_offset_cache_fit;
use cadmpeg_parasolid::xt::carrier::offset::{subdivide_offset_rectangle, translation_net_normal};
use cadmpeg_parasolid::xt::carrier::pcurves::test_support::{
    exact_analytic_isocurve_pcurve, pcurve_matches_edge,
};
use cadmpeg_parasolid::xt::carrier::pcurves::{coincident_pcurve_pair, exact_boundary_pcurve};
use cadmpeg_parasolid::xt::project::test_support::orient_edge_range;
use cadmpeg_test_support::edit;
use std::collections::{BTreeMap, BTreeSet};

/// The closed intersection's plane side is transferred by bisection until each
/// chord lies within this fit; at 1e-4 a circle of radius √3 needs 63 samples
/// per coarse segment where 1e-8 needs 4,095.
const TOLERANT_INTERSECTION_FIT: f64 = 1.0e-4;
const EPS_TOPOLOGY_TOLERANCE: f64 = 1.0e-8;
const EPS_PCURVE_POINT_MATCH: f64 = 1.0e-12;
const EPS_PCURVE_PARAMETERS: f64 = 1.0e-12;
const EPS_BOUNDARY_FIT: f64 = 1.0e-8;

#[test]
fn active_body_selection_accepts_a_complete_singleton_membership() {
    let first = BodyId::mint("nx:test:body#first").expect("identity grammar");
    let second = BodyId::mint("nx:test:body#second").expect("identity grammar");
    let mut ir = CadIr::empty();
    ir.geometry.bodies.extend([
        Body {
            id: first.clone(),
            kind: BodyKind::Solid,
            transform: None,
            name: None,
            color: None,
            visible: None,
            unstated: None,
        },
        Body {
            id: second.clone(),
            kind: BodyKind::Solid,
            transform: None,
            name: None,
            color: None,
            visible: None,
            unstated: None,
        },
    ]);
    let body_node_ids = BTreeMap::from([
        (first.clone(), BTreeSet::from([7])),
        (second, BTreeSet::from([8])),
    ]);

    assert!(select_active_body(&mut ir, &body_node_ids, &[7]));
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.bodies[0].id, first);
}

#[test]
fn rmfastload_preselection_keeps_only_streams_with_selected_body_images() {
    let first = BodyId::mint("nx:s3:body#first").expect("identity grammar");
    let second = BodyId::mint("nx:s8:body#second").expect("identity grammar");
    let body_node_ids = BTreeMap::from([
        (first.clone(), BTreeSet::from([7, 8])),
        (second, BTreeSet::from([8, 9])),
    ]);

    ({
        let selected = rmfastload_selected_bodies(&body_node_ids, &[7, 8]);
        assert_eq!(selected, BTreeSet::from([first]));
        assert_eq!(
            rmfastload_stream_indices(&selected),
            Some(BTreeSet::from([3]))
        );
    });
}

#[test]
fn analytic_closed_isocurves_retain_the_native_full_turn() {
    crate::test_support::with_decode_context(|ctx| {
        let mut ir = CadIr::empty();
        let cone = SurfaceId::mint("test:model:entity#nx:test:cone").expect("identity grammar");
        let sphere = SurfaceId::mint("test:model:entity#nx:test:sphere").expect("identity grammar");
        let torus = SurfaceId::mint("test:model:entity#nx:test:torus").expect("identity grammar");
        ir.geometry.surfaces.extend([
            Surface {
                id: cone.clone(),
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
                    cadmpeg_ir::geometry::analytic::ConeSurface::try_new(
                        Point3::new(0.0, 0.0, 0.0),
                        Vector3::new(0.0, 0.0, 1.0),
                        Vector3::new(1.0, 0.0, 0.0),
                        2.0,
                        0.5,
                        0.25_f64.atan(),
                    )
                    .unwrap(),
                )),
                source_object: None,
            },
            Surface {
                id: sphere.clone(),
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
                    cadmpeg_ir::geometry::analytic::SphereSurface::try_new(
                        Point3::new(0.0, 0.0, 0.0),
                        Vector3::new(0.0, 0.0, 1.0),
                        Vector3::new(1.0, 0.0, 0.0),
                        2.0,
                    )
                    .unwrap(),
                )),
                source_object: None,
            },
            Surface {
                id: torus.clone(),
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(
                    cadmpeg_ir::geometry::analytic::TorusSurface::try_new(
                        Point3::new(0.0, 0.0, 0.0),
                        Vector3::new(0.0, 0.0, 1.0),
                        Vector3::new(1.0, 0.0, 0.0),
                        3.0,
                        1.0,
                    )
                    .unwrap(),
                )),
                source_object: None,
            },
        ]);
        let plane = SurfaceId::mint("test:model:entity#nx:test:plane").expect("identity grammar");
        ir.geometry.surfaces.push(Surface {
            id: plane.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 1.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap(),
            )),
            source_object: None,
        });
        let cone_ellipse =
            CurveId::mint("test:model:entity#nx:test:cone-ellipse").expect("identity grammar");
        let sphere_circle =
            CurveId::mint("test:model:entity#nx:test:sphere-circle").expect("identity grammar");
        let torus_circle =
            CurveId::mint("test:model:entity#nx:test:torus-circle").expect("identity grammar");
        ir.geometry.curves.extend([
            Curve {
                parameter_range: None,
                id: cone_ellipse.clone(),
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(
                    cadmpeg_ir::geometry::analytic::EllipseCurve::try_new(
                        Point3::new(0.0, 0.0, 1.0),
                        Vector3::new(0.0, 0.0, 1.0),
                        Vector3::new(1.0, 0.0, 0.0),
                        2.25,
                        1.125,
                    )
                    .unwrap(),
                )),
                source_object: None,
            },
            Curve {
                parameter_range: None,
                id: sphere_circle.clone(),
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                    cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                        Point3::new(0.0, 0.0, 1.0),
                        Vector3::new(0.0, 0.0, 1.0),
                        Vector3::new(1.0, 0.0, 0.0),
                        3.0_f64.sqrt(),
                    )
                    .unwrap(),
                )),
                source_object: None,
            },
            Curve {
                parameter_range: None,
                id: torus_circle.clone(),
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                    cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                        Point3::new(3.0, 0.0, 0.0),
                        Vector3::new(0.0, -1.0, 0.0),
                        Vector3::new(1.0, 0.0, 0.0),
                        1.0,
                    )
                    .unwrap(),
                )),
                source_object: None,
            },
        ]);

        let range = [0.0, std::f64::consts::TAU];
        let cone_pcurve =
            exact_analytic_isocurve_pcurve(ctx, &ir, &cone_ellipse, &cone, range, 1.0e-12)
                .expect("evaluation stays within session limits")
                .expect("cone ellipse");
        let sphere_pcurve =
            exact_analytic_isocurve_pcurve(ctx, &ir, &sphere_circle, &sphere, range, 1.0e-12)
                .expect("evaluation stays within session limits")
                .expect("sphere parallel");
        let torus_pcurve =
            exact_analytic_isocurve_pcurve(ctx, &ir, &torus_circle, &torus, range, 1.0e-12)
                .expect("evaluation stays within session limits")
                .expect("torus meridian");
        assert!(matches!(sphere_pcurve, PcurveGeometry::Line(line_pcurve)
            if {
                let origin = line_pcurve.origin().as_raw();
        let direction = line_pcurve.direction().as_raw();
                (origin.v - std::f64::consts::FRAC_PI_6).abs() < EPS_PCURVE_PARAMETERS
                    && direction.u == 1.0
                    && direction.v == 0.0
            }));
        assert!(matches!(torus_pcurve, PcurveGeometry::Line(line_pcurve)
            if {
                let origin = line_pcurve.origin().as_raw();
        let direction = line_pcurve.direction().as_raw();
                origin.u.abs() < EPS_PCURVE_PARAMETERS && direction.u == 0.0 && direction.v == 1.0
            }));
        assert!(matches!(cone_pcurve, PcurveGeometry::Line(line_pcurve)
            if {
                let origin = line_pcurve.origin().as_raw();
        let direction = line_pcurve.direction().as_raw();
                (origin.v - 1.0).abs() < EPS_PCURVE_PARAMETERS && direction.u == 1.0 && direction.v == 0.0
            }));
        for parameter in [0.0, 1.0, 3.0, 5.0, std::f64::consts::TAU] {
            for (curve, surface, pcurve) in [
                (&cone_ellipse, &cone, &cone_pcurve),
                (&sphere_circle, &sphere, &sphere_pcurve),
                (&torus_circle, &torus, &torus_pcurve),
            ] {
                let curve = ir
                    .geometry
                    .curves
                    .iter()
                    .find(|candidate| &candidate.id == curve)
                    .unwrap();
                let expected = cadmpeg_ir::eval::decode::curve_point(
                    cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                    &curve.geometry,
                    parameter,
                )
                .unwrap();
                let uv = cadmpeg_ir::eval::decode::pcurve_uv(
                    cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                    pcurve,
                    parameter,
                )
                .unwrap()
                .get();
                let actual = cadmpeg_ir::eval::model_surface_point_by_id(
                    cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                    &cadmpeg_ir::index::ModelIndex::build(&ir),
                    surface,
                    uv.u,
                    uv.v,
                )
                .unwrap()
                .get();
                assert!(Point3::distance(expected.get(), actual) < EPS_PCURVE_POINT_MATCH);
            }
        }

        let construction = ProceduralCurveId::mint("test:model:entity#nx:test:closed-intersection")
            .expect("identity grammar");
        let _attached = ir.geometry.add_procedural_curve(
            &sphere_circle,
            ProceduralCurve::new(
                construction,
                ProceduralCurveDefinition::TolerantIntersection {
                    construction: cadmpeg_ir::geometry::intersection_curves::TolerantIntersectionConstruction::try_new(
                        [sphere, plane],
                        [
                            Point3::new(3.0_f64.sqrt(), 0.0, 1.0),
                            Point3::new(3.0_f64.sqrt(), 0.0, 1.0),
                        ],
                        TOLERANT_INTERSECTION_FIT,
                    )
                    .unwrap(),
                    parameterization: None,
                    cache: None,
                },
            ),
        );
        let point =
            PointId::mint("test:model:entity#nx:test:closed-point").expect("identity grammar");
        let vertex =
            VertexId::mint("test:model:entity#nx:test:closed-vertex").expect("identity grammar");
        ir.geometry.points.push(Point::new(
            point.clone(),
            cadmpeg_ir::units::FinitePoint3::new(Point3::new(3.0_f64.sqrt(), 0.0, 1.0))
                .expect("a finite position is a point"),
            None,
        ));
        ir.geometry.vertices.push(Vertex {
            id: vertex.clone(),
            point,
            tolerance: Some(
                cadmpeg_ir::scalar::PositiveLength::new(EPS_TOPOLOGY_TOLERANCE)
                    .expect("positive finite tolerance"),
            ),
        });
        ir.geometry.edges.push(Edge {
            id: EdgeId::mint("test:model:entity#nx:test:closed-edge").expect("identity grammar"),
            carrier: cadmpeg_ir::topology::EdgeCarrier::unbounded(Some(sphere_circle)),
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(vertex.clone(), vertex)),
            tolerance: Some(
                cadmpeg_ir::scalar::PositiveLength::new(EPS_TOPOLOGY_TOLERANCE)
                    .expect("positive finite tolerance"),
            ),
        });

        let procedural_start = ir.geometry.procedural_curves.len();
        let mut annotations = AnnotationBuilder::new();
        let transfer_budget = WorkBudget::new(usize::MAX);
        let geometry_budget =
            cadmpeg_parasolid::xt::carrier::geometry_work::GeometryWorkBudget::from_context(
                ctx,
                usize::MAX,
            );
        cadmpeg_parasolid::xt::carrier::pcurves::complete_exact_boundary_intersection_pcurves_with_budget(
            &mut ir,
            &mut annotations,
            (procedural_start, &cadmpeg_parasolid::xt::carrier::support_uv::CompletionLedger::default()),
            &transfer_budget,
            &geometry_budget,)
        .expect("valid exactness fields");
        let ProceduralCurveDefinition::TolerantIntersection {
            parameterization, ..
        } = ir.geometry.procedural_curves[0].definition()
        else {
            panic!("closed intersection construction");
        };
        assert!(parameterization.is_none());
        cadmpeg_parasolid::xt::carrier::pcurves::complete_exact_boundary_intersection_pcurves_with_budget(
            &mut ir,
            &mut annotations,
            (0, &cadmpeg_parasolid::xt::carrier::support_uv::CompletionLedger::default()),
            &transfer_budget,
            &geometry_budget,)
        .expect("valid exactness fields");
        let ProceduralCurveDefinition::TolerantIntersection {
            construction: intersection,
            parameterization: Some(parameterization),
            ..
        } = ir.geometry.procedural_curves[0].definition()
        else {
            panic!("closed intersection parameterization");
        };
        let supports = intersection.supports();

        assert_eq!(parameterization.parameter_range().endpoints(), range);
        assert_eq!(
            ir.geometry.edges[0]
                .param_range()
                .map(cadmpeg_ir::units::FiniteVector::get),
            Some(range)
        );
        assert!(parameterization
            .pcurves
            .iter()
            .enumerate()
            .all(|(side, pcurve)| {
                for parameter in [0.0, 1.0, 3.0, 5.0, std::f64::consts::TAU] {
                    let Ok(uv) = cadmpeg_ir::eval::decode::pcurve_uv(
                        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                        pcurve,
                        parameter,
                    ) else {
                        return false;
                    };
                    let Ok(point) = cadmpeg_ir::eval::model_surface_point_by_id(
                        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                        &cadmpeg_ir::index::ModelIndex::build(&ir),
                        &supports[side],
                        uv.u,
                        uv.v,
                    ) else {
                        return false;
                    };
                    if (point.z - 1.0).abs() > 1.0e-8 {
                        return false;
                    }
                }
                true
            }));
        for parameter in [0.0, 1.0, 3.0, 5.0, std::f64::consts::TAU] {
            let curve = ir
                .geometry
                .procedural_curve_owner(&ir.geometry.procedural_curves[0].id)
                .expect("closed intersection owner");
            let point = cadmpeg_ir::eval::model_curve_point_by_id(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                &cadmpeg_ir::index::ModelIndex::build(&ir),
                curve,
                parameter,
            )
            .expect("closed intersection evaluates");
            let inverse = cadmpeg_ir::eval::model_curve_parameter_near_point_in_index(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                &cadmpeg_ir::index::ModelIndex::build(&ir),
                curve,
                point.get(),
                parameter,
            )
            .expect("find the model curve parameter near the point")
            .unwrap_or_else(|| panic!("closed intersection inverts at parameter {parameter}"));
            assert!((inverse.get() - parameter).abs() < 1.0e-10);
        }
    });
}

#[test]
fn boundary_pcurve_requires_an_affine_carrier_witness() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let mut ir = CadIr::empty();
        let curve = CurveId::mint("test:model:entity#nx:test:bowed-boundary-curve")
            .expect("identity grammar");
        let surface =
            SurfaceId::mint("test:model:entity#nx:test:boundary-plane").expect("identity grammar");
        ir.geometry.curves.push(Curve {
            parameter_range: None,
            id: curve.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                NurbsCurve::from_lanes(
                    2,
                    vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                    vec![
                        Point3::new(0.0, 0.0, 0.0),
                        Point3::new(5.0, 5.0, 0.0),
                        Point3::new(10.0, 0.0, 0.0),
                    ],
                    None,
                    false,
                )
                .unwrap(),
            )),
            source_object: None,
        });
        ir.geometry.surfaces.push(Surface {
            id: surface.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap(),
            )),
            source_object: None,
        });

        assert!(exact_boundary_pcurve(
            geometry_ctx,
            &ir,
            &curve,
            &surface,
            [Point3::new(0.0, 0.0, 0.0), Point3::new(10.0, 0.0, 0.0)],
            [0.0, 1.0],
            NonNegativeReal::new(1.0e-8).expect("nonnegative tolerance"),
        )
        .expect("evaluation stays within session limits")
        .is_none());

        ir.geometry.curves[0].geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            NurbsCurve::from_lanes(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(10.0, 0.0, 0.0)],
                None,
                false,
            )
            .unwrap(),
        ));
        assert!(matches!(
            exact_boundary_pcurve(
                geometry_ctx,
                &ir,
                &curve,
                &surface,
                [Point3::new(0.0, 0.0, 0.0), Point3::new(10.0, 0.0, 0.0)],
                [0.0, 1.0],
                NonNegativeReal::new(EPS_BOUNDARY_FIT).expect("nonnegative tolerance"),
            )
            .expect("evaluation stays within session limits"),
            Some(PcurveGeometry::Line(_))
        ));
    });
}

#[test]
fn boundary_plane_pcurve_keeps_wide_finite_parameterization() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let mut ir = CadIr::empty();
        let curve = CurveId::mint("test:model:entity#nx:test:wide-boundary-curve")
            .expect("identity grammar");
        let surface = SurfaceId::mint("test:model:entity#nx:test:wide-boundary-plane")
            .expect("identity grammar");
        ir.geometry.curves.push(Curve {
            parameter_range: None,
            id: curve.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                NurbsCurve::from_lanes(
                    1,
                    vec![-f64::MAX, -f64::MAX, f64::MAX, f64::MAX],
                    vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
                    None,
                    false,
                )
                .expect("finite wide boundary curve"),
            )),
            source_object: None,
        });
        ir.geometry.surfaces.push(Surface {
            id: surface.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .expect("finite plane"),
            )),
            source_object: None,
        });

        let Some(PcurveGeometry::Nurbs { nurbs }) = exact_boundary_pcurve(
            geometry_ctx,
            &ir,
            &curve,
            &surface,
            [Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
            [-f64::MAX, f64::MAX],
            NonNegativeReal::new(EPS_BOUNDARY_FIT).expect("nonnegative tolerance"),
        )
        .expect("evaluation stays within session limits") else {
            panic!("finite NURBS boundary pcurve");
        };
        assert_eq!(
            nurbs.knots().as_slice(),
            [-f64::MAX, -f64::MAX, f64::MAX, f64::MAX]
        );
        assert_eq!(
            nurbs.control_points(),
            vec![Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)]
        );
    });
}

#[test]
fn boundary_cylinder_generator_keeps_wide_finite_parameterization() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let mut ir = CadIr::empty();
        let curve = CurveId::mint("test:model:entity#nx:test:wide-generator-curve")
            .expect("identity grammar");
        let surface = SurfaceId::mint("test:model:entity#nx:test:wide-generator-cylinder")
            .expect("identity grammar");
        ir.geometry.curves.push(Curve {
            parameter_range: None,
            id: curve.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                NurbsCurve::from_lanes(
                    1,
                    vec![-f64::MAX, -f64::MAX, f64::MAX, f64::MAX],
                    vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 0.0, 1.0)],
                    None,
                    false,
                )
                .expect("finite wide generator"),
            )),
            source_object: None,
        });
        ir.geometry.surfaces.push(Surface {
            id: surface.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    1.0,
                )
                .expect("finite cylinder"),
            )),
            source_object: None,
        });
        let Some(PcurveGeometry::Nurbs { nurbs }) = exact_boundary_pcurve(
            geometry_ctx,
            &ir,
            &curve,
            &surface,
            [Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 0.0, 1.0)],
            [-f64::MAX, f64::MAX],
            NonNegativeReal::new(EPS_BOUNDARY_FIT).expect("nonnegative tolerance"),
        )
        .expect("evaluation stays within session limits") else {
            panic!("finite generator pcurve");
        };
        assert_eq!(
            nurbs.knots().as_slice(),
            [-f64::MAX, -f64::MAX, f64::MAX, f64::MAX]
        );
        assert_eq!(
            nurbs.control_points(),
            vec![Point2::new(0.0, 0.0), Point2::new(0.0, 1.0)]
        );
    });
}

#[test]
fn rational_generator_does_not_get_an_affine_boundary_certificate() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let mut ir = CadIr::empty();
        let surface = SurfaceId::mint("test:model:entity#nx:test:rational-generator-cylinder")
            .expect("identity grammar");
        ir.geometry.surfaces.push(Surface {
            id: surface.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    1.0,
                )
                .expect("finite cylinder"),
            )),
            source_object: None,
        });
        let rational = PcurveGeometry::Nurbs {
            nurbs: cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                vec![Point2::new(0.0, 0.0), Point2::new(0.0, 1.0)],
                Some(vec![1.0, 2.0]),
                false,
            )
            .expect("rational generator"),
        };
        let linear = PcurveGeometry::Line(
            cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                Point2::new(0.0, 0.0),
                Point2::new(0.0, 1.0),
            )
            .expect("linear generator"),
        );
        assert!(!coincident_pcurve_pair(
            geometry_ctx,
            &ir,
            [&surface, &surface],
            [&rational, &linear],
            [0.0, 1.0],
            NonNegativeReal::new(EPS_BOUNDARY_FIT).expect("nonnegative tolerance"),
        )
        .expect("evaluation stays within session limits"));
    });
}

#[test]
fn boundary_pcurve_accepts_a_certified_affine_nurbs_boundary() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let mut ir = CadIr::empty();
        let curve = CurveId::mint("test:model:entity#nx:test:affine-nurbs-boundary-curve")
            .expect("identity grammar");
        let surface = SurfaceId::mint("test:model:entity#nx:test:affine-nurbs-boundary-surface")
            .expect("identity grammar");
        ir.geometry.curves.push(Curve {
            parameter_range: None,
            id: curve.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                NurbsCurve::from_lanes(
                    1,
                    vec![0.0, 0.0, 1.0, 1.0],
                    vec![Point3::new(0.0, 0.0, 0.0), Point3::new(3.0, 0.0, 0.0)],
                    None,
                    false,
                )
                .unwrap(),
            )),
            source_object: None,
        });
        ir.geometry.surfaces.push(Surface {
            id: surface.clone(),
            geometry: affine_nurbs_surface(0.0),
            source_object: None,
        });

        assert!(matches!(exact_boundary_pcurve(geometry_ctx,
                &ir,
                &curve,
                &surface,
                [Point3::new(0.0, 0.0, 0.0), Point3::new(3.0, 0.0, 0.0)],
                [0.0, 1.0],
                NonNegativeReal::new(EPS_BOUNDARY_FIT).expect("nonnegative tolerance"),
            ).expect("evaluation stays within session limits"), Some(PcurveGeometry::Line(line_pcurve))
                    if {
                        let origin = line_pcurve.origin().as_raw();
        let direction = line_pcurve.direction().as_raw();
                        origin.v == 0.0 && direction.u == 1.0 && direction.v == 0.0
                    }));
    });
}

#[test]
fn boundary_nurbs_surface_keeps_wide_finite_affine_pcurve() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let mut ir = CadIr::empty();
        let curve = CurveId::mint("test:model:entity#nx:test:wide-nurbs-boundary-curve")
            .expect("identity grammar");
        let surface = SurfaceId::mint("test:model:entity#nx:test:wide-nurbs-boundary-surface")
            .expect("identity grammar");
        ir.geometry.curves.push(Curve {
            parameter_range: None,
            id: curve.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                NurbsCurve::from_lanes(
                    1,
                    vec![-f64::MAX, -f64::MAX, f64::MAX, f64::MAX],
                    vec![Point3::new(0.0, 0.0, 0.0), Point3::new(3.0, 0.0, 0.0)],
                    None,
                    false,
                )
                .expect("finite wide boundary curve"),
            )),
            source_object: None,
        });
        ir.geometry.surfaces.push(Surface {
            id: surface.clone(),
            geometry: affine_nurbs_surface(0.0),
            source_object: None,
        });
        let Some(PcurveGeometry::Nurbs { nurbs }) = exact_boundary_pcurve(
            geometry_ctx,
            &ir,
            &curve,
            &surface,
            [Point3::new(0.0, 0.0, 0.0), Point3::new(3.0, 0.0, 0.0)],
            [-f64::MAX, f64::MAX],
            NonNegativeReal::new(EPS_BOUNDARY_FIT).expect("nonnegative tolerance"),
        )
        .expect("evaluation stays within session limits") else {
            panic!("finite wide NURBS boundary pcurve");
        };
        assert_eq!(
            nurbs.control_points(),
            vec![Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)]
        );
        assert_eq!(
            nurbs.knots().as_slice(),
            [-f64::MAX, -f64::MAX, f64::MAX, f64::MAX]
        );
    });
}

fn affine_nurbs_surface(z: f64) -> SurfaceGeometry {
    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
        NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsSurfaceLanes::new(
                vec![
                    vec![Point3::new(0.0, 0.0, z), Point3::new(0.0, 2.0, z)],
                    vec![Point3::new(3.0, 0.0, z), Point3::new(3.0, 2.0, z)],
                ],
                None,
            ),
            false,
        )
        .unwrap(),
    ))
}

fn quadratic_translation_surface(z: f64) -> SurfaceGeometry {
    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
        NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], false),
            NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], false),
            NurbsSurfaceLanes::new(
                [0.0, 1.0, 3.0]
                    .into_iter()
                    .map(|x| {
                        [0.0, 2.0, 5.0]
                            .into_iter()
                            .map(|y| Point3::new(x, y, z))
                            .collect()
                    })
                    .collect(),
                Some(vec![2.0; 9])
                    .map(|values| values.chunks(3_usize).map(<[_]>::to_vec).collect()),
            ),
            false,
        )
        .unwrap(),
    ))
}

fn degree_elevated_affine_surface(z: f64) -> SurfaceGeometry {
    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
        NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], false),
            NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], false),
            NurbsSurfaceLanes::new(
                [0.0, 1.5, 3.0]
                    .into_iter()
                    .map(|x| {
                        [0.0, 1.0, 2.0]
                            .into_iter()
                            .map(|y| Point3::new(x, y, z))
                            .collect()
                    })
                    .collect(),
                None,
            ),
            false,
        )
        .unwrap(),
    ))
}

fn quadratic_paraboloid_surface() -> SurfaceGeometry {
    let coordinates = [0.0, 0.5, 1.0];
    let square_controls = [0.0, 0.0, 1.0];
    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
        NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], false),
            NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], false),
            NurbsSurfaceLanes::new(
                (0..3)
                    .map(|u| {
                        (0..3)
                            .map(|v| {
                                Point3::new(
                                    coordinates[u],
                                    coordinates[v],
                                    square_controls[u] + square_controls[v],
                                )
                            })
                            .collect()
                    })
                    .collect(),
                None,
            ),
            false,
        )
        .unwrap(),
    ))
}

#[test]
fn planar_offset_cache_fit_is_certified_over_the_control_net() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let support = affine_nurbs_surface(0.0);
        let mut candidate = affine_nurbs_surface(4.0);
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(candidate)) = &mut candidate
        else {
            panic!("unexpected branch");
        };
        candidate
            .try_map_control_points(|index, pole| {
                let mut pole = pole.get();
                if index == 2 {
                    pole.z += 0.000_5;
                }
                cadmpeg_ir::units::FinitePoint3::new(pole).ok_or_else(|| {
                    cadmpeg_ir::geometry::nurbs::NurbsError::Structure(
                        "control_points contains a non-finite point".into(),
                    )
                })
            })
            .unwrap();

        let fit = certified_offset_cache_fit(
            geometry_ctx,
            &support,
            &SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(candidate.clone())),
            4.0,
            NonNegativeLength::new(0.001).expect("nonnegative tolerance"),
        )
        .expect("evaluation stays within session limits")
        .expect("whole-patch fit");
        assert!((fit - 0.000_5).abs() < 1.0e-12);
        assert!(certified_offset_cache_fit(
            geometry_ctx,
            &support,
            &SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(candidate.clone())),
            4.0,
            NonNegativeLength::new(0.000_4).expect("nonnegative tolerance")
        )
        .expect("evaluation stays within session limits")
        .is_none());
    });
}

#[test]
fn adaptive_offset_certification_fails_closed_when_the_work_slice_is_empty() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let support = quadratic_paraboloid_surface();
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(support)) = &support else {
            panic!("unexpected branch");
        };
        let budget =
            cadmpeg_parasolid::xt::carrier::geometry_work::GeometryWorkBudget::from_context(
                geometry_ctx,
                0,
            );

        let fit =
            cadmpeg_parasolid::xt::carrier::offset::certified_curved_offset_cache_fit_with_budget(
                support, support, 0.01, 0.02, true, &budget,
            )
            .expect("an empty geometry work slice skips certification");
        assert!(fit.is_none());
        assert!(budget.exhausted());
        assert!(geometry_ctx.resource_refusal().is_none());
    });
}

#[test]
fn adaptive_bezier_root_isolation_fails_closed_when_the_work_slice_is_empty() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let budget =
            cadmpeg_parasolid::xt::carrier::geometry_work::GeometryWorkBudget::from_context(
                geometry_ctx,
                0,
            );
        let span = cadmpeg_parasolid::xt::carrier::blend::ScalarBezierSpan {
            domain: [0.0, 1.0],
            controls: vec![-1.0, 1.0],
        };

        let roots =
            cadmpeg_parasolid::xt::carrier::blend::scalar_bezier_roots_with_budget(span, &budget);
        assert!(roots.is_none());
        assert!(budget.exhausted());
        assert!(geometry_ctx.resource_refusal().is_none());
    });
}

#[test]
fn pcurve_edge_admission_fails_closed_when_the_geometry_slice_is_empty() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let surface =
            SurfaceId::mint("test:model:entity#nx:test:budget-plane").expect("identity grammar");
        let start_point = PointId::mint("test:model:entity#nx:test:budget-start-point")
            .expect("identity grammar");
        let end_point =
            PointId::mint("test:model:entity#nx:test:budget-end-point").expect("identity grammar");
        let start_vertex = VertexId::mint("test:model:entity#nx:test:budget-start-vertex")
            .expect("identity grammar");
        let end_vertex = VertexId::mint("test:model:entity#nx:test:budget-end-vertex")
            .expect("identity grammar");
        let edge = EdgeId::mint("test:model:entity#nx:test:budget-edge").expect("identity grammar");
        let mut ir = CadIr::empty();
        ir.geometry.surfaces.push(Surface {
            id: surface.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap(),
            )),
            source_object: None,
        });
        ir.geometry.points.extend([
            Point::new(
                start_point.clone(),
                cadmpeg_ir::units::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0))
                    .expect("a finite position is a point"),
                None,
            ),
            Point::new(
                end_point.clone(),
                cadmpeg_ir::units::FinitePoint3::new(Point3::new(1.0, 0.0, 0.0))
                    .expect("a finite position is a point"),
                None,
            ),
        ]);
        ir.geometry.vertices.extend([
            Vertex {
                id: start_vertex.clone(),
                point: start_point,
                tolerance: None,
            },
            Vertex {
                id: end_vertex.clone(),
                point: end_point,
                tolerance: None,
            },
        ]);
        ir.geometry.edges.push(Edge {
            id: edge.clone(),
            carrier: cadmpeg_ir::topology::EdgeCarrier::unbounded(None),
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                start_vertex,
                end_vertex,
            )),
            tolerance: None,
        });
        let index = cadmpeg_ir::index::ModelIndex::build(&ir);
        let budget =
            cadmpeg_parasolid::xt::carrier::geometry_work::GeometryWorkBudget::from_context(
                geometry_ctx,
                0,
            );
        let pcurve = PcurveGeometry::Line(
            cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                Point2::new(0.0, 0.0),
                Point2::new(1.0, 0.0),
            )
            .unwrap(),
        );

        let matches = cadmpeg_parasolid::xt::carrier::pcurves::pcurve_matches_edge_range_with_index_and_budget(
            &index,
            &edge,
            &surface,
            &pcurve,
            Some([0.0, 1.0]),
            None,
            &budget,
        )
        .expect("an empty geometry work slice skips edge admission");
        assert!(!matches);
        assert!(budget.exhausted());
        assert!(geometry_ctx.resource_refusal().is_none());
    });
}

#[test]
fn offset_cache_fit_accepts_higher_degree_translation_nets() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        assert_eq!(
            certified_offset_cache_fit(
                geometry_ctx,
                &quadratic_translation_surface(0.0),
                &quadratic_translation_surface(4.0),
                4.0,
                NonNegativeLength::ZERO
            )
            .expect("evaluation stays within session limits"),
            Some(0.0)
        );
    });
}

#[test]
fn periodic_offset_cache_fit_covers_the_complete_active_domain() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let mut support = quadratic_paraboloid_surface();
        let mut candidate = support.clone();
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(support_surface)) = &mut support
        else {
            panic!("unexpected branch");
        };
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(candidate_surface)) =
            &mut candidate
        else {
            panic!("unexpected branch");
        };
        {
            let replacement = true;
            edit::replace(support_surface, |previous| {
                NurbsSurface::new(
                    NurbsSurfaceAxis::new(
                        previous.u_degree(),
                        previous.u_knots().to_vec(),
                        replacement,
                    ),
                    NurbsSurfaceAxis::new(
                        previous.v_degree(),
                        previous.v_knots().to_vec(),
                        previous.v_periodic(),
                    ),
                    previous.pole_grid().clone(),
                    previous.normal_reversed(),
                )
            })
            .unwrap();
        };
        {
            let replacement = true;
            edit::replace(candidate_surface, |previous| {
                NurbsSurface::new(
                    NurbsSurfaceAxis::new(
                        previous.u_degree(),
                        previous.u_knots().to_vec(),
                        replacement,
                    ),
                    NurbsSurfaceAxis::new(
                        previous.v_degree(),
                        previous.v_knots().to_vec(),
                        previous.v_periodic(),
                    ),
                    previous.pole_grid().clone(),
                    previous.normal_reversed(),
                )
            })
            .unwrap();
        };

        assert_eq!(
            certified_offset_cache_fit(
                geometry_ctx,
                &support,
                &candidate,
                0.0,
                NonNegativeLength::ZERO
            )
            .expect("evaluation stays within session limits"),
            Some(0.0)
        );
    });
}

#[test]
fn offset_cache_fit_certifies_differing_bases_on_one_parameter_domain() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let bound = certified_offset_cache_fit(
            geometry_ctx,
            &affine_nurbs_surface(0.0),
            &degree_elevated_affine_surface(4.0),
            4.0,
            NonNegativeLength::new(0.1).expect("nonnegative tolerance"),
        )
        .expect("evaluation stays within session limits")
        .expect("degree-elevated cache fit");
        assert!(bound <= 0.1);
    });
}

#[test]
fn curved_offset_cache_fit_uses_span_local_derivative_bounds() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let support = quadratic_paraboloid_surface();
        assert_eq!(
            certified_offset_cache_fit(
                geometry_ctx,
                &support,
                &support,
                0.0,
                NonNegativeLength::ZERO
            )
            .expect("evaluation stays within session limits"),
            Some(0.0)
        );
        let bound = certified_offset_cache_fit(
            geometry_ctx,
            &support,
            &support,
            0.01,
            NonNegativeLength::new(0.02).expect("nonnegative tolerance"),
        )
        .expect("evaluation stays within session limits")
        .expect("nonzero curved offset certified");
        assert!((0.01..=0.02).contains(&bound));
    });
}

#[test]
fn offset_cache_fit_decouples_distant_knot_span_scale() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let x = [0.0, 0.25, 0.5, 1.0e9 + 0.5];
        let z = [0.0, 0.0, 0.1, 0.2];
        let support = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
            NurbsSurface::from_lanes(
                NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0], false),
                NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
                NurbsSurfaceLanes::new(
                    (0..4)
                        .flat_map(|u| (0..2).map(move |v| Point3::new(x[u], f64::from(v), z[u])))
                        .collect::<Vec<_>>()
                        .chunks(2_usize)
                        .map(<[_]>::to_vec)
                        .collect(),
                    None,
                ),
                false,
            )
            .unwrap(),
        ));

        let bound = certified_offset_cache_fit(
            geometry_ctx,
            &support,
            &support,
            0.01,
            NonNegativeLength::new(0.02).expect("nonnegative tolerance"),
        )
        .expect("evaluation stays within session limits")
        .expect("each regular knot span certifies independently");
        assert!((0.01..=0.02).contains(&bound));
    });
}

#[test]
fn offset_cache_fit_certifies_regular_c0_knot_spans() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let x = [0.0, 0.25, 0.5, 1.0, 1.5];
        let z = [0.0, 0.0, 0.1, 0.1, 0.2];
        let support = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
            NurbsSurface::from_lanes(
                NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0], false),
                NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
                NurbsSurfaceLanes::new(
                    (0..5)
                        .flat_map(|u| (0..2).map(move |v| Point3::new(x[u], f64::from(v), z[u])))
                        .collect::<Vec<_>>()
                        .chunks(2_usize)
                        .map(<[_]>::to_vec)
                        .collect(),
                    None,
                ),
                false,
            )
            .unwrap(),
        ));

        let bound = certified_offset_cache_fit(
            geometry_ctx,
            &support,
            &support,
            0.01,
            NonNegativeLength::new(0.02).expect("nonnegative tolerance"),
        )
        .expect("evaluation stays within session limits")
        .expect("regular spans certify across the C0 knot break");
        assert!((0.01..=0.02).contains(&bound));
    });
}

#[test]
fn curved_offset_cache_fit_rejects_an_uncertified_fold() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let mut support = quadratic_paraboloid_surface();
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)) = &mut support else {
            panic!("unexpected branch");
        };
        let replacement = (0..3)
            .map(|v| surface.control_grid()[1][v])
            .collect::<Vec<_>>();
        surface
            .try_map_control_points(|index, pole| {
                let mut pole = pole.get();
                if let Some(source) = index.checked_sub(6).and_then(|v| replacement.get(v)) {
                    pole = source.get();
                }
                cadmpeg_ir::units::FinitePoint3::new(pole).ok_or_else(|| {
                    cadmpeg_ir::geometry::nurbs::NurbsError::Structure(
                        "control_points contains a non-finite point".into(),
                    )
                })
            })
            .unwrap();
        assert!(certified_offset_cache_fit(
            geometry_ctx,
            &support,
            &support,
            0.0,
            NonNegativeLength::new(1.0).expect("nonnegative tolerance")
        )
        .expect("evaluation stays within session limits")
        .is_none());
    });
}

#[test]
fn curved_offset_cache_fit_accepts_a_regular_turning_control_net() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let mut support = quadratic_paraboloid_surface();
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)) = &mut support else {
            panic!("unexpected branch");
        };
        surface
            .try_map_control_points(|index, pole| {
                let mut pole = pole.get();
                if (6..9).contains(&index) {
                    pole.x = 0.0;
                }
                cadmpeg_ir::units::FinitePoint3::new(pole).ok_or_else(|| {
                    cadmpeg_ir::geometry::nurbs::NurbsError::Structure(
                        "control_points contains a non-finite point".into(),
                    )
                })
            })
            .unwrap();
        assert_eq!(
            certified_offset_cache_fit(
                geometry_ctx,
                &support,
                &support,
                0.0,
                NonNegativeLength::ZERO
            )
            .expect("evaluation stays within session limits"),
            Some(0.0)
        );
    });
}

#[test]
fn curved_offset_cache_fit_certifies_deeply_localized_regularity() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let epsilon = 2.0_f64.powi(-100);
        let x = [0.0, epsilon / 3.0, 2.0 * epsilon / 3.0, 1.0 + epsilon];
        let z = [0.0, 0.0, 1.0 / 3.0, 1.0];
        let support = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
            NurbsSurface::from_lanes(
                NurbsSurfaceAxis::new(3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], false),
                NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
                NurbsSurfaceLanes::new(
                    (0..4)
                        .flat_map(|u| (0..2).map(move |v| Point3::new(x[u], f64::from(v), z[u])))
                        .collect::<Vec<_>>()
                        .chunks(2_usize)
                        .map(<[_]>::to_vec)
                        .collect(),
                    None,
                ),
                false,
            )
            .unwrap(),
        ));
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)) = &support else {
            panic!("unexpected branch");
        };

        assert!(translation_net_normal(surface).is_none());
        assert_eq!(
            certified_offset_cache_fit(
                geometry_ctx,
                &support,
                &support,
                0.0,
                NonNegativeLength::ZERO
            )
            .expect("evaluation stays within session limits"),
            Some(0.0)
        );
    });
}

#[test]
fn offset_cache_subdivision_uses_the_remaining_divisible_axis() {
    let u0 = 1.0_f64;
    let u1 = f64::from_bits(u0.to_bits() + 1);
    let u = u0 + (u1 - u0) * 0.5;
    let mut rectangles = Vec::new();

    assert!(subdivide_offset_rectangle(
        &mut rectangles,
        [u0, u1, 0.0, 1.0],
        [u, 0.5],
        true
    ));
    assert_eq!(rectangles, vec![[u0, u1, 0.0, 0.5], [u0, u1, 0.5, 1.0]]);
}

#[test]
fn curved_offset_cache_fit_certifies_varying_positive_weights() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let mut support = quadratic_paraboloid_surface();
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)) = &mut support else {
            panic!("unexpected branch");
        };
        let axis_weights = [1.0, 1.01, 1.02];
        let weight_grid = (0..3)
            .map(|u| (0..3).map(|v| axis_weights[u] * axis_weights[v]).collect())
            .collect::<Vec<Vec<f64>>>();
        let poles = NurbsPoleGrid::from_lanes(surface.pole_grid().raw_points(), Some(weight_grid));
        {
            let replacement = poles.unwrap();
            edit::replace(surface, |previous| {
                NurbsSurface::new(
                    NurbsSurfaceAxis::new(
                        previous.u_degree(),
                        previous.u_knots().to_vec(),
                        previous.u_periodic(),
                    ),
                    NurbsSurfaceAxis::new(
                        previous.v_degree(),
                        previous.v_knots().to_vec(),
                        previous.v_periodic(),
                    ),
                    replacement,
                    previous.normal_reversed(),
                )
            })
        }
        .unwrap();

        assert_eq!(
            certified_offset_cache_fit(
                geometry_ctx,
                &support,
                &support,
                0.0,
                NonNegativeLength::ZERO
            )
            .expect("evaluation stays within session limits"),
            Some(0.0)
        );
        assert!(certified_offset_cache_fit(
            geometry_ctx,
            &support,
            &support,
            0.01,
            NonNegativeLength::new(0.02).expect("nonnegative tolerance")
        )
        .expect("evaluation stays within session limits")
        .is_some());
    });
}

#[test]
fn rational_offset_cache_bounds_are_translation_invariant() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let mut support = quadratic_paraboloid_surface();
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)) = &mut support else {
            panic!("unexpected branch");
        };
        surface
            .try_map_control_points(|_, point| {
                let mut point = point.get();
                point.x += 1.0e12;
                point.y -= 2.0e12;
                point.z += 3.0e12;
                cadmpeg_ir::units::FinitePoint3::new(point).ok_or_else(|| {
                    cadmpeg_ir::geometry::nurbs::NurbsError::Structure(
                        "control_points contains a non-finite point".into(),
                    )
                })
            })
            .unwrap();
        let axis_weights = [1.0, 1.01, 1.02];
        let weight_grid = (0..3)
            .map(|u| (0..3).map(|v| axis_weights[u] * axis_weights[v]).collect())
            .collect::<Vec<Vec<f64>>>();
        let poles = NurbsPoleGrid::from_lanes(surface.pole_grid().raw_points(), Some(weight_grid));
        {
            let replacement = poles.unwrap();
            edit::replace(surface, |previous| {
                NurbsSurface::new(
                    NurbsSurfaceAxis::new(
                        previous.u_degree(),
                        previous.u_knots().to_vec(),
                        previous.u_periodic(),
                    ),
                    NurbsSurfaceAxis::new(
                        previous.v_degree(),
                        previous.v_knots().to_vec(),
                        previous.v_periodic(),
                    ),
                    replacement,
                    previous.normal_reversed(),
                )
            })
        }
        .unwrap();

        let bound = certified_offset_cache_fit(
            geometry_ctx,
            &support,
            &support,
            0.01,
            NonNegativeLength::new(0.02).expect("nonnegative tolerance"),
        )
        .expect("evaluation stays within session limits")
        .expect("absolute placement does not widen rational derivative bounds");
        assert!(bound <= 0.02);
    });
}

#[test]
fn nurbs_surface_fit_uses_the_declared_geometric_tolerance() {
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)) =
        quadratic_paraboloid_surface()
    else {
        panic!("unexpected branch");
    };
    let mut point = cadmpeg_ir::eval::decode::nurbs_surface_point(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        &surface,
        0.4,
        0.6,
    )
    .unwrap()
    .get();
    point.z += 0.001;

    let parameters = cadmpeg_ir::eval::nurbs_surface_parameter_within_tolerance(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &surface,
        point,
        None,
        0.01,
    )
    .expect("find the NURBS surface parameters within tolerance")
    .unwrap();
    let mapped = cadmpeg_ir::eval::decode::nurbs_surface_point(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        &surface,
        parameters.u,
        parameters.v,
    )
    .unwrap();

    assert!(Point3::distance(mapped.get(), point) <= 0.01);
}

#[test]
fn nurbs_blend_contact_requires_the_declared_radius_shell() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let mut ir = CadIr::empty();
        let surface =
            SurfaceId::mint("test:model:entity#nx:test:contact-support").expect("identity grammar");
        ir.geometry.surfaces.push(Surface {
            id: surface.clone(),
            geometry: affine_nurbs_surface(0.0),
            source_object: None,
        });
        let center = Point3::new(1.2, 0.7, 2.0);

        let direction = surface_contact_direction(geometry_ctx, &ir, &surface, center, 2.0, 0)
            .expect("evaluation stays within session limits")
            .expect("the support contains one contact at the blend radius");
        assert!((direction - Vector3::new(0.0, 0.0, -1.0)).norm() < 1.0e-10);
        assert!(
            surface_contact_direction(geometry_ctx, &ir, &surface, center, 1.0, 0)
                .expect("evaluation stays within session limits")
                .is_none()
        );
    });
}

#[test]
fn saved_offset_cache_retains_its_procedural_lineage() {
    let mut ir = CadIr::empty();
    let support = SurfaceId::mint("test:model:entity#nx:test:support").expect("identity grammar");
    let cache = SurfaceId::mint("test:model:entity#nx:test:cache").expect("identity grammar");
    ir.geometry.surfaces.extend([
        Surface {
            id: support.clone(),
            geometry: affine_nurbs_surface(0.0),
            source_object: None,
        },
        Surface {
            id: cache.clone(),
            geometry: affine_nurbs_surface(4.0),
            source_object: None,
        },
    ]);
    let procedural = ProceduralSurface::new(
        ProceduralSurfaceId::mint("test:model:entity#nx:test:offset").expect("identity grammar"),
        ProceduralSurfaceDefinition::Offset(
            cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction::try_new(
                support.clone(),
                4.0,
                cadmpeg_ir::geometry::OffsetAsm::Legacy {
                    u_sense: 0,
                    v_sense: 0,
                    flags: cadmpeg_ir::geometry::LegacyExtensionFlags::Absent {},
                    cache: Some(
                        cadmpeg_ir::geometry::legacy_cache::LegacyCache::try_new(0.0)
                            .expect("fit tolerance"),
                    ),
                },
            )
            .unwrap(),
        ),
        None,
    );
    ir.geometry
        .add_procedural_surface(&cache, procedural)
        .unwrap();

    assert_eq!(
        surface_offset_lineage(&ir, &cache, 0)
            .expect("the service context admits the lineage query"),
        Some((support, 4.0))
    );
}

#[test]
fn edge_incidence_uses_only_declared_tolerances_at_large_scale() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let mut ir = CadIr::empty();
        let curve_id = CurveId::mint("nx:test:curve#0").expect("identity grammar");
        ir.geometry.curves.push(Curve {
            parameter_range: None,
            id: curve_id.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                NurbsCurve::from_lanes(
                    1,
                    vec![0.0, 0.0, 1.0, 1.0],
                    vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
                    None,
                    false,
                )
                .unwrap(),
            )),
            source_object: None,
        });
        let procedural = ProceduralCurve::new(
            ProceduralCurveId::mint("nx:test:intersection#0").expect("identity grammar"),
            ProceduralCurveDefinition::Intersection {
                context: IntcurveSupportContext::try_new(
                    [
                        IntcurveSupportSide {
                            surface: None,
                            pcurve: None,
                        },
                        IntcurveSupportSide {
                            surface: None,
                            pcurve: None,
                        },
                    ],
                    [0.0, 1.0],
                    [Vec::new(), Vec::new(), Vec::new()],
                )
                .unwrap(),
                asm: None,
                cache: Some(
                    cadmpeg_ir::geometry::legacy_cache::LegacyCache::try_new(2.0)
                        .expect("fit tolerance"),
                ),
            },
        );
        ir.geometry
            .add_procedural_curve(&curve_id, procedural)
            .unwrap();

        let start_point = PointId::mint("nx:test:point#0").expect("identity grammar");
        let end_point = PointId::mint("nx:test:point#1").expect("identity grammar");
        ir.geometry.points.extend([
            Point::new(
                start_point.clone(),
                cadmpeg_ir::units::FinitePoint3::new(Point3::new(0.0, 0.0, 1.0))
                    .expect("a finite position is a point"),
                None,
            ),
            Point::new(
                end_point.clone(),
                cadmpeg_ir::units::FinitePoint3::new(Point3::new(1.0, 0.005, 1.0))
                    .expect("a finite position is a point"),
                None,
            ),
        ]);
        let start = VertexId::mint("nx:test:vertex#0").expect("identity grammar");
        let end = VertexId::mint("nx:test:vertex#1").expect("identity grammar");
        ir.geometry.vertices.extend([
            Vertex {
                id: start.clone(),
                point: start_point,
                tolerance: None,
            },
            Vertex {
                id: end.clone(),
                point: end_point,
                tolerance: None,
            },
        ]);
        let edge = EdgeId::mint("nx:test:edge#0").expect("identity grammar");
        ir.geometry.edges.push(Edge {
            id: edge.clone(),
            carrier: cadmpeg_ir::topology::EdgeCarrier::unbounded(Some(curve_id.clone())),
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                start.clone(),
                end.clone(),
            )),
            tolerance: None,
        });
        let support = SurfaceId::mint("nx:test:surface-support#0").expect("identity grammar");
        let surface = SurfaceId::mint("nx:test:surface#0").expect("identity grammar");
        let construction =
            ProceduralSurfaceId::mint("nx:test:surface-offset#0").expect("identity grammar");
        ir.geometry.surfaces.extend([
            Surface {
                id: support.clone(),
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                    cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                        Point3::new(0.0, 0.0, 0.0),
                        Vector3::new(0.0, 0.0, 1.0),
                        Vector3::new(1.0, 0.0, 0.0),
                    )
                    .unwrap(),
                )),
                source_object: None,
            },
            Surface {
                id: surface.clone(),
                geometry: SurfaceGeometry::Procedural {
                    construction: construction.clone(),
                    cache: None,
                },
                source_object: None,
            },
        ]);
        ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
            construction,
            ProceduralSurfaceDefinition::Offset(
                cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction::try_new(
                    support,
                    1.0,
                    cadmpeg_ir::geometry::OffsetAsm::Legacy {
                        u_sense: 0,
                        v_sense: 0,
                        flags: cadmpeg_ir::geometry::LegacyExtensionFlags::Absent {},
                        cache: None,
                    },
                )
                .unwrap(),
            ),
            None,
        ));
        let pcurve = PcurveGeometry::Nurbs {
            nurbs: cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                vec![Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)],
                None,
                false,
            )
            .unwrap(),
        };

        assert!(
            orient_edge_range(geometry_ctx, &ir, &curve_id, [0.0, 1.0], &start, &end, None)
                .expect("evaluation stays within session limits")
                .is_none()
        );
        assert!(
            !pcurve_matches_edge(geometry_ctx, &ir, &edge, &surface, &pcurve, None,)
                .expect("evaluation stays within session limits")
        );
        assert!(
            pcurve_matches_edge(geometry_ctx, &ir, &edge, &surface, &pcurve, Some(0.01),)
                .expect("evaluation stays within session limits")
        );
        let large_distance = Point3::distance(
            Point3::new(1.0e200, 1.0e200, 1.0e200),
            Point3::new(0.0, 0.0, 0.0),
        );
        assert!(large_distance.is_finite());
        assert!((large_distance / 1.0e200 - 3.0_f64.sqrt()).abs() < 1.0e-15);
    });
}

#[test]
fn an_edge_endpoint_within_the_document_tolerance_keeps_its_curve_range() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let mut ir = CadIr::empty();
        let curve_id = CurveId::mint("nx:test:curve#0").expect("identity grammar");
        ir.geometry.curves.push(Curve {
            parameter_range: None,
            id: curve_id.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                NurbsCurve::from_lanes(
                    1,
                    vec![0.0, 0.0, 1.0, 1.0],
                    vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
                    None,
                    false,
                )
                .unwrap(),
            )),
            source_object: None,
        });
        let start_point = PointId::mint("nx:test:point#0").expect("identity grammar");
        let end_point = PointId::mint("nx:test:point#1").expect("identity grammar");
        ir.geometry.points.extend([
            Point::new(
                start_point.clone(),
                cadmpeg_ir::units::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0))
                    .expect("a finite position is a point"),
                None,
            ),
            Point::new(
                end_point.clone(),
                cadmpeg_ir::units::FinitePoint3::new(Point3::new(1.0, 0.005, 0.0))
                    .expect("a finite position is a point"),
                None,
            ),
        ]);
        let start = VertexId::mint("nx:test:vertex#0").expect("identity grammar");
        let end = VertexId::mint("nx:test:vertex#1").expect("identity grammar");
        ir.geometry.vertices.extend([
            Vertex {
                id: start.clone(),
                point: start_point,
                tolerance: None,
            },
            Vertex {
                id: end.clone(),
                point: end_point,
                tolerance: None,
            },
        ]);
        assert_eq!(
            orient_edge_range(geometry_ctx, &ir, &curve_id, [0.0, 1.0], &start, &end, None)
                .expect("evaluation stays within session limits"),
            Some(([0.0, 1.0], false))
        );
    });
}

#[test]
fn boundary_coincidence_is_certified_between_uniform_samples() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let mut ir = CadIr::empty();
        let surfaces = [
            SurfaceId::mint("nx:test:surface#0").expect("identity grammar"),
            SurfaceId::mint("nx:test:surface#1").expect("identity grammar"),
        ];
        let surface = || {
            NurbsSurface::from_lanes(
                NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
                NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 0.01, 0.02, 1.0, 1.0], false),
                NurbsSurfaceLanes::new(
                    [0.0, 1.0]
                        .into_iter()
                        .flat_map(|y| {
                            [0.0, 0.1, 0.2, 10.0]
                                .into_iter()
                                .map(move |x| Point3::new(x, y, 0.0))
                        })
                        .collect::<Vec<_>>()
                        .chunks(4_usize)
                        .map(<[_]>::to_vec)
                        .collect(),
                    None,
                ),
                false,
            )
            .unwrap()
        };
        ir.geometry.surfaces.extend([
            Surface {
                id: surfaces[0].clone(),
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface())),
                source_object: None,
            },
            Surface {
                id: surfaces[1].clone(),
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface())),
                source_object: None,
            },
        ]);
        let pcurve = PcurveGeometry::Line(
            cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                Point2::new(0.0, 0.0),
                Point2::new(0.0, 1.0),
            )
            .unwrap(),
        );
        assert!(coincident_pcurve_pair(
            geometry_ctx,
            &ir,
            [&surfaces[0], &surfaces[1]],
            [&pcurve, &pcurve],
            [0.0, 1.0],
            NonNegativeReal::new(0.1).expect("nonnegative tolerance"),
        )
        .expect("evaluation stays within session limits"));

        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(second)) =
            &mut ir.geometry.surfaces[1].geometry
        else {
            panic!("unexpected branch")
        };
        second
            .try_map_control_points(|index, pole| {
                let mut pole = pole.get();
                if index == 1 {
                    pole.z = 1.0;
                }
                cadmpeg_ir::units::FinitePoint3::new(pole).ok_or_else(|| {
                    cadmpeg_ir::geometry::nurbs::NurbsError::Structure(
                        "control_points contains a non-finite point".into(),
                    )
                })
            })
            .unwrap();
        assert!(!coincident_pcurve_pair(
            geometry_ctx,
            &ir,
            [&surfaces[0], &surfaces[1]],
            [&pcurve, &pcurve],
            [0.0, 1.0],
            NonNegativeReal::new(0.1).expect("nonnegative tolerance"),
        )
        .expect("evaluation stays within session limits"));
    });
}
