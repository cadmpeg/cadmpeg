// SPDX-License-Identifier: Apache-2.0

use super::super::geometry_work::GeometryWorkBudget;
use super::super::geometry_work::MAX_ADAPTIVE_GEOMETRY_WORK;
use super::test_support::offset_surface_parameters_with_tolerance;
use super::{
    offset_support_control_hull_excludes_point,
    refine_offset_surface_parameters_with_index_and_budget,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::geometry::SurfaceGeometry;
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::math::Vector3;

#[test]
fn coarse_surface_search_samples_a_wide_finite_nurbs_domain() {
    use cadmpeg_ir::geometry::nurbs::{NurbsSurfaceAxis, NurbsSurfaceLanes};
    use cadmpeg_ir::geometry::Surface;

    crate::test_support::with_decode_context(|geometry_ctx| {
        let mut ir = CadIr::empty();
        let surface = SurfaceId::mint("test:model:entity#nx:test:wide-coarse-surface")
            .expect("identity grammar");
        ir.geometry.surfaces.push(Surface::new(
            surface.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
                NurbsSurface::from_lanes(
                    NurbsSurfaceAxis::new(1, vec![-f64::MAX, -f64::MAX, f64::MAX, f64::MAX], false),
                    NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
                    NurbsSurfaceLanes::new(
                        vec![
                            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                            vec![Point3::new(2.0, 0.0, 0.0), Point3::new(2.0, 1.0, 0.0)],
                        ],
                        None,
                    ),
                    false,
                )
                .expect("finite wide surface"),
            )),
        ));
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        let geometry_budget =
            GeometryWorkBudget::from_context(geometry_ctx, MAX_ADAPTIVE_GEOMETRY_WORK);
        let parameters = super::coarse_model_surface_parameters(
            &index,
            &surface,
            Point3::new(1.0, 0.5, 0.0),
            [[-f64::MAX, f64::MAX], [0.0, 1.0]],
            &geometry_budget,
        )
        .expect("evaluation stays within session limits")
        .expect("finite grid candidate");
        assert!(parameters.is_finite());
        assert_eq!(parameters.u, 0.0);
    });
}

#[test]
fn damped_rank_deficient_solve_preserves_scale() {
    const RELATIVE_ERROR: f64 = 2e-12;
    for a in [1e-200, 1.0, 1e200] {
        let step = super::solve_damped_least_squares_4x4(
            [
                [a, 0.0, 0.0, 0.0],
                [0.0, a, 0.0, 0.0],
                [0.0, 0.0, a, 0.0],
                [0.0; 4],
            ],
            [a, a, a, 0.0],
        )
        .unwrap();
        for value in &step[..3] {
            assert!((value - 1.0).abs() <= RELATIVE_ERROR);
        }
        assert_eq!(step[3], 0.0);
    }
}

#[test]
fn offset_inverse_continues_past_a_linear_support_boundary() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let support = SurfaceId::mint("test:model:entity#synthetic:linear-support")
            .expect("identity grammar");
        let offset =
            SurfaceId::mint("test:model:entity#synthetic:linear-offset").expect("identity grammar");
        let construction = cadmpeg_ir::ids::ProceduralSurfaceId::mint(
            "test:model:entity#synthetic:linear-offset-construction",
        )
        .expect("identity grammar");
        let mut ir = CadIr::empty();
        ir.geometry
            .surfaces
            .push(cadmpeg_ir::geometry::Surface::new(
                support.clone(),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
                    NurbsSurface::from_lanes(
                        cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                            1,
                            vec![0.0, 0.0, 1.0, 1.0],
                            false,
                        ),
                        cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                            1,
                            vec![0.0, 0.0, 1.0, 1.0],
                            false,
                        ),
                        cadmpeg_ir::geometry::nurbs::NurbsSurfaceLanes::new(
                            vec![
                                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                                vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
                            ],
                            None,
                        ),
                        false,
                    )
                    .expect("valid linear support"),
                )),
            ));
        ir.geometry
            .surfaces
            .push(cadmpeg_ir::geometry::Surface::new(
                offset.clone(),
                SurfaceGeometry::Procedural {
                    construction: construction.clone(),
                    cache: None,
                },
            ));
        ir.geometry
            .procedural_surfaces
            .push(cadmpeg_ir::geometry::ProceduralSurface::new(
                construction,
                ProceduralSurfaceDefinition::Offset(
                    cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction::neutral(
                        support,
                        cadmpeg_ir::scalar::FiniteReal::new(1.0).unwrap(),
                    )
                    .with_linear_support_extension(true),
                ),
                None,
            ));

        let fit_tolerance = f64::EPSILON.sqrt();
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        let target = Point3::new(3.0, 0.25, 1.0);
        let evaluated = cadmpeg_ir::eval::model_surface_point_by_id(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &index,
            &offset,
            3.0,
            0.25,
        )
        .expect("linear offset evaluation")
        .get();
        assert!(Point3::distance(evaluated, target) <= fit_tolerance);
        assert!(!offset_support_control_hull_excludes_point(
            &index,
            &offset,
            target,
            fit_tolerance
        ));
        let parameters = offset_surface_parameters_with_tolerance(
            geometry_ctx,
            &ir,
            &offset,
            target,
            None,
            Some(fit_tolerance),
        )
        .expect("evaluation stays within session limits")
        .expect("linear support extension parameters");

        assert!((parameters.u - 3.0).abs() <= fit_tolerance);
        assert!((parameters.v - 0.25).abs() <= fit_tolerance);

        let geometry_budget =
            GeometryWorkBudget::from_context(geometry_ctx, MAX_ADAPTIVE_GEOMETRY_WORK);
        let refined = refine_offset_surface_parameters_with_index_and_budget(
            &index,
            &offset,
            target,
            Point2::new(2.5, 0.25),
            fit_tolerance,
            &geometry_budget,
        )
        .expect("evaluation stays within session limits")
        .expect("linear support extension refinement");
        assert!((refined.u - 3.0).abs() <= fit_tolerance);
        assert!((refined.v - 0.25).abs() <= fit_tolerance);

        let remote = Point3::new(3.0, 0.25, 1e200);
        assert!(offset_surface_parameters_with_tolerance(
            geometry_ctx,
            &ir,
            &offset,
            remote,
            Some(Point2::new(3.0, 0.25)),
            Some(1e190),
        )
        .expect("evaluation stays within session limits")
        .is_none());
        let geometry_budget =
            GeometryWorkBudget::from_context(geometry_ctx, MAX_ADAPTIVE_GEOMETRY_WORK);
        assert!(super::coarse_model_surface_parameters(
            &index,
            &offset,
            remote,
            [[0., 1.], [0., 1.]],
            &geometry_budget,
        )
        .expect("evaluation stays within session limits")
        .is_some());

        let mut near_zero = ir.clone();
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(support)) =
            &mut near_zero.geometry.surfaces[0].geometry
        else {
            panic!("the test support is a NURBS plane");
        };
        support
            .try_map_control_points(|_, point| {
                let mut point = point.get();
                point.z = -1.0;
                cadmpeg_ir::scalar::FinitePoint3::new(point).ok_or_else(|| {
                    cadmpeg_ir::geometry::nurbs::NurbsError::Structure(
                        "control_points contains a non-finite point".into(),
                    )
                })
            })
            .expect("finite translated support");
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&near_zero);
        let target = Point3::new(3., 0.25, 1e-200);
        assert!(offset_surface_parameters_with_tolerance(
            geometry_ctx,
            &near_zero,
            &offset,
            target,
            Some(Point2::new(3., 0.25)),
            Some(1e-210),
        )
        .expect("evaluation stays within session limits")
        .is_none());
        let geometry_budget =
            GeometryWorkBudget::from_context(geometry_ctx, MAX_ADAPTIVE_GEOMETRY_WORK);
        assert!(refine_offset_surface_parameters_with_index_and_budget(
            &index,
            &offset,
            target,
            Point2::new(3., 0.25),
            1e-210,
            &geometry_budget,
        )
        .expect("evaluation stays within session limits")
        .is_none());
    });
}
#[test]
fn intersection_null_vector_is_invariant_under_row_scaling() {
    for a in [1e-200, 1e-5, 1., 1e100, 1e200] {
        let v =
            super::null_vector_3x4([[a, 0., -a, 0.], [0., a, 0., 0.], [0., 0., 0., -a]]).unwrap();
        assert_eq!(v[0], v[2]);
        assert_eq!(v[1], 0.);
        assert_eq!(v[3], 0.);
        assert!((v[0].abs() - std::f64::consts::FRAC_1_SQRT_2).abs() <= f64::EPSILON);
    }
    assert!(super::null_vector_3x4([[0.; 4]; 3]).is_none());
}
#[test]
fn derivative_bounds_ignore_common_weight_scale() {
    use cadmpeg_ir::geometry::nurbs::{NurbsSurfaceAxis, NurbsSurfaceLanes};

    for weight in [1., 1e-300, 1e-200, 1e-120, 1e120, 1e200, 1e300] {
        let axis = NurbsSurfaceAxis::new(1, vec![0., 0., 1., 1.], false);
        let surface = NurbsSurface::from_lanes(
            axis.clone(),
            axis,
            NurbsSurfaceLanes::new(
                vec![
                    vec![Point3::new(0., 0., 0.), Point3::new(0., 1., 0.)],
                    vec![Point3::new(1., 0., 0.), Point3::new(1., 1., 0.)],
                ],
                Some(vec![vec![weight, weight], vec![weight, weight]]),
            ),
            false,
        )
        .unwrap();
        let net = super::HomogeneousSurfaceNet::from_homogeneous_surface(&surface).unwrap();
        let derivatives = super::RationalSurfaceDerivativeNets::from_net(&net).unwrap();
        let bounds =
            super::rational_surface_derivative_bounds_with_nets(&net, &derivatives, 0.5, 0.5)
                .unwrap();
        assert!((bounds.u - 1.).abs() <= 16. * f64::EPSILON);
        assert!((bounds.v - 1.).abs() <= 16. * f64::EPSILON);
        assert_eq!([bounds.uu, bounds.uv, bounds.vv], [0., 0., 0.]);
    }
}

#[test]
fn translation_normal_rejects_constant_parameter_axes() {
    use cadmpeg_ir::geometry::nurbs::{NurbsSurfaceAxis, NurbsSurfaceLanes};
    for degrees in [[0, 0], [0, 1], [1, 0]] {
        let axes = degrees.map(|degree| {
            let knots = if degree == 0 {
                vec![0., 1.]
            } else {
                vec![0., 0., 1., 1.]
            };
            NurbsSurfaceAxis::new(degree, knots, false)
        });
        let points = (0..=degrees[0])
            .map(|u| {
                (0..=degrees[1])
                    .map(|v| Point3::new(f64::from(u), f64::from(v), 0.))
                    .collect()
            })
            .collect();
        let [u, v] = axes;
        let surface = NurbsSurface::from_lanes(u, v, NurbsSurfaceLanes::new(points, None), false)
            .expect("a degree-zero axis can contain a single pole");
        assert!(super::translation_net_normal(&surface).is_none());
    }
}

fn offset_cylinder_model(
    support_origin_x: f64,
    placed_x: Option<f64>,
    radius: f64,
    distance: f64,
) -> (CadIr, SurfaceId) {
    let support = SurfaceId::mint("test:nx:surface#cylinder-support").expect("identity grammar");
    let offset = SurfaceId::mint("test:nx:surface#cylinder-offset").expect("identity grammar");
    let construction =
        cadmpeg_ir::ids::ProceduralSurfaceId::mint("test:nx:procedural#cylinder-offset")
            .expect("identity grammar");
    let cylinder = SolvedSurfaceGeometry::Cylinder(
        cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
            Point3::new(support_origin_x, 0.0, 0.0),
            cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
            cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
            radius,
        )
        .expect("valid CylinderSurface fixture"),
    );
    let geometry = match placed_x {
        Some(x) => SolvedSurfaceGeometry::Transformed(
            cadmpeg_ir::geometry::PlacedSurface::try_new(
                Box::new(cylinder),
                cadmpeg_ir::transform::Transform::affine([
                    [1.0, 0.0, 0.0, x],
                    [0.0, 1.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0],
                ])
                .expect("affine transform"),
            )
            .expect("valid PlacedSurface fixture"),
        ),
        None => cylinder,
    };
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.extend([
        cadmpeg_ir::geometry::Surface::new(support.clone(), SurfaceGeometry::Solved(geometry)),
        cadmpeg_ir::geometry::Surface::new(
            offset.clone(),
            SurfaceGeometry::Procedural {
                construction: construction.clone(),
                cache: None,
            },
        ),
    ]);
    ir.geometry
        .procedural_surfaces
        .push(cadmpeg_ir::geometry::ProceduralSurface::new(
            construction,
            ProceduralSurfaceDefinition::Offset(
                cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction::neutral(
                    support,
                    cadmpeg_ir::scalar::FiniteReal::new(distance).unwrap(),
                )
                .with_linear_support_extension(true),
            ),
            None,
        ));
    (ir, offset)
}

fn refine_across_the_overflowing_step(ir: &CadIr, offset: &SurfaceId) -> Option<Point2> {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let axis_x = 1.701e308;
        let radius = 1.0e307;
        let target = Point3::new(axis_x + radius * 0.3_f64.cos(), radius * 0.3_f64.sin(), 0.0);
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
        let first_candidate = cadmpeg_ir::eval::model_surface_point_by_id(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &index,
            offset,
            -0.2,
            0.0,
        );
        assert!(
            matches!(
                first_candidate,
                Err(cadmpeg_ir::eval::EvaluationFailure::NonFinite(_))
            ),
            "{first_candidate:?}"
        );
        let geometry_budget =
            GeometryWorkBudget::from_context(geometry_ctx, MAX_ADAPTIVE_GEOMETRY_WORK);
        refine_offset_surface_parameters_with_index_and_budget(
            &index,
            offset,
            target,
            Point2::new(-1.2, 0.0),
            1.0e295,
            &geometry_budget,
        )
        .expect("evaluation stays within session limits")
    })
}

#[test]
fn the_offset_refinement_halves_a_step_whose_offset_point_overflows() {
    let (ir, offset) = offset_cylinder_model(1.701e308, None, 5.0e306, 5.0e306);
    let refined =
        refine_across_the_overflowing_step(&ir, &offset).expect("the halved step converges");
    assert!((refined.u - 0.3).abs() <= 1.0e-9, "{refined:?}");
}

const REVOLVED_POINT_TOLERANCE: f64 = 1.0e-12;

fn axis_revolution_on(
    profile: cadmpeg_ir::geometry::CurveGeometry,
) -> (CadIr, SurfaceGeometry, SurfaceId) {
    let directrix = cadmpeg_ir::ids::CurveId::mint("test:model:curve#profile").expect("identity");
    let construction =
        cadmpeg_ir::ids::ProceduralSurfaceId::mint("test:model:spin#0").expect("identity");
    let surface_id = SurfaceId::mint("test:model:surface#spin").expect("identity");
    let mut ir = CadIr::empty();
    ir.geometry
        .curves
        .push(cadmpeg_ir::geometry::Curve::new(directrix.clone(), profile));
    ir.geometry
        .procedural_surfaces
        .push(cadmpeg_ir::geometry::ProceduralSurface::new(
            construction.clone(),
            ProceduralSurfaceDefinition::AxisRevolution(
                cadmpeg_ir::geometry::surface_payloads::AxisRevolutionSurfaceConstruction::try_new(
                    directrix,
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                )
                .expect("a unit axis"),
            ),
            None,
        ));
    let surface = SurfaceGeometry::Procedural {
        construction,
        cache: None,
    };
    ir.geometry
        .surfaces
        .push(cadmpeg_ir::geometry::Surface::new(
            surface_id.clone(),
            surface.clone(),
        ));
    (ir, surface, surface_id)
}

fn push_offset(ir: &mut CadIr, support: SurfaceId, distance: f64) -> (SurfaceGeometry, SurfaceId) {
    let ordinal = ir.geometry.procedural_surfaces.len();
    let construction =
        cadmpeg_ir::ids::ProceduralSurfaceId::mint(format!("test:model:offset#{ordinal}"))
            .expect("identity");
    let surface_id =
        SurfaceId::mint(format!("test:model:surface#offset{ordinal}")).expect("identity");
    ir.geometry
        .procedural_surfaces
        .push(cadmpeg_ir::geometry::ProceduralSurface::new(
            construction.clone(),
            ProceduralSurfaceDefinition::Offset(
                cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction::neutral(
                    support,
                    cadmpeg_ir::scalar::FiniteReal::new(distance).expect("a finite distance"),
                ),
            ),
            None,
        ));
    let surface = SurfaceGeometry::Procedural {
        construction,
        cache: None,
    };
    ir.geometry
        .surfaces
        .push(cadmpeg_ir::geometry::Surface::new(
            surface_id.clone(),
            surface.clone(),
        ));
    (surface, surface_id)
}

#[test]
fn an_offset_distance_follows_the_sense_oriented_serialized_normal() {
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    let line = CurveGeometry::Solved(SolvedCurveGeometry::Line(
        cadmpeg_ir::geometry::analytic::LineCurve::try_new(
            Point3::new(10.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
        )
        .expect("a unit line"),
    ));
    let (mut ir, _, spun_id) = axis_revolution_on(line);
    assert_eq!(distance_factor(&ir, &spun_id, false), -1.0);
    assert_eq!(distance_factor(&ir, &spun_id, true), 1.0);
    let distance = distance_factor(&ir, &spun_id, false);
    let (_, inner_id) = push_offset(&mut ir, spun_id, distance);
    assert_eq!(distance_factor(&ir, &inner_id, false), -1.0);
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
    let point = cadmpeg_ir::eval::model_surface_point_by_id(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        &index,
        &inner_id,
        0.0,
        2.0,
    )
    .expect("the offset evaluates")
    .get();
    assert!(
        Point3::distance(point, Point3::new(9.0, 0.0, 2.0)) <= REVOLVED_POINT_TOLERANCE,
        "{point:?}"
    );

    let plane = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("a plane"),
    ));
    let plane_id = SurfaceId::mint("test:model:surface#plane").expect("identity");
    ir.geometry
        .surfaces
        .push(cadmpeg_ir::geometry::Surface::new(plane_id.clone(), plane));
    let (_, plane_offset) = push_offset(&mut ir, plane_id.clone(), 1.0);
    assert_eq!(distance_factor(&ir, &plane_id, false), 1.0);
    assert_eq!(distance_factor(&ir, &plane_id, true), -1.0);
    assert_eq!(distance_factor(&ir, &plane_offset, true), -1.0);
    assert_eq!(
        super::serialized_offset_distance_factor(
            &cadmpeg_ir::index::records::TopologyRecords::new(&ir.geometry),
            &plane_offset
        ),
        1.0
    );
}

#[test]
fn each_offset_of_a_long_chain_lies_on_the_side_that_its_base_states() {
    use crate::xt::node_kind::NodeKind;
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    const OFFSETS: u16 = 12;
    let line = CurveGeometry::Solved(SolvedCurveGeometry::Line(
        cadmpeg_ir::geometry::analytic::LineCurve::try_new(
            Point3::new(100.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
        )
        .expect("a unit line"),
    ));
    let (mut ir, _, mut outer) = axis_revolution_on(line);
    for _ in 0..OFFSETS {
        let distance = distance_factor(&ir, &outer, false);
        (_, outer) = push_offset(&mut ir, outer, distance);
    }
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
    let point = cadmpeg_ir::eval::model_surface_point_by_id(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        &index,
        &outer,
        0.0,
        2.0,
    )
    .expect("the offset evaluates")
    .get();
    let expected = Point3::new(100.0 - f64::from(OFFSETS), 0.0, 2.0);
    assert!(
        Point3::distance(point, expected) <= REVOLVED_POINT_TOLERANCE * 100.0,
        "{point:?}"
    );

    let mut nodes = crate::test_support::xt_nodes::XtNodes::new();
    nodes
        .line(9, [0.1, 0.0, 0.0], [0.0, 0.0, 1.0])
        .spun_surface(20, 9, [0.0; 3], [0.0, 0.0, 1.0]);
    for support in 20..20 + OFFSETS {
        nodes.offset_surface(support + 1, support, 0.001);
    }
    let graph = super::Graph::parse(
        &nodes.plain_nodes(),
        &crate::xt::layout_profile::ParasolidFixedLayout,
    );
    let outer = graph
        .get(NodeKind::OffsetSurface, u32::from(20 + OFFSETS))
        .expect("the outer offset");
    assert!(super::spun_offset_lineage(&graph, outer));
}

#[test]
fn a_serialized_lane_on_an_offset_cylinder_continues_across_the_seam() {
    use std::f64::consts::TAU;
    let (ir, offset) = offset_cylinder_model(0.0, None, 10.0, 2.0);
    let geometry = ir
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id == offset)
        .map(|surface| surface.geometry.clone())
        .expect("the offset surface");
    let maps = super::SupportParameterMaps::default();
    let periods = maps.periods(&ir, &geometry);
    assert_eq!(periods, [Some(TAU), None]);
    assert_eq!(
        periods,
        super::model_surface_periods(&cadmpeg_ir::index::ModelIndex::new_model_only(&ir), &offset)
    );
    let map = maps.get(&ir, &geometry).expect("an offset of a cylinder");
    let lane = [[TAU - 0.02, 0.001], [0.03, 0.002], [0.08, 0.003]]
        .map(|pair| cadmpeg_ir::scalar::FiniteVector::new(pair).expect("finite"));
    let side = super::intersection_side(
        Some((&offset, Some((map, periods)))),
        Some((&lane, &[0.0, 1.0, 2.0])),
    )
    .expect("a side");
    let Some(cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs { nurbs }) =
        side.pcurve.as_ref().map(|pcurve| &pcurve.geometry)
    else {
        panic!("a degree-1 lane");
    };
    let expected = [
        Point2::new(TAU - 0.02, 1.0),
        Point2::new(TAU + 0.03, 2.0),
        Point2::new(TAU + 0.08, 3.0),
    ];
    for (actual, expected) in nurbs.pole_rows().raw_points().iter().zip(expected) {
        assert!((actual.u - expected.u).abs() <= 1.0e-12, "{actual:?}");
        assert!((actual.v - expected.v).abs() <= 1.0e-12, "{actual:?}");
    }
}

/// A blend whose spine is `spine`.
fn blend_along(spine: cadmpeg_ir::geometry::SolvedCurveGeometry) -> (CadIr, SurfaceId) {
    use cadmpeg_ir::geometry::blends::BlendCrossSection;
    let mut ir = crate::test_support::intersection::intersection_on_blend(
        0.25,
        Some(1),
        BlendCrossSection::Circular,
    )
    .expect("the blend fixture");
    let blend = SurfaceId::mint("test:model:blend-surf#0").expect("identity grammar");
    ir.geometry.curves[1].geometry = cadmpeg_ir::geometry::CurveGeometry::Solved(spine);
    (ir, blend)
}

#[test]
fn a_serialized_lane_on_a_blend_with_a_closed_spine_continues_across_the_seam() {
    use std::f64::consts::TAU;
    let circle = cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        10.0,
    )
    .expect("a circle");
    let (ir, blend) = blend_along(cadmpeg_ir::geometry::SolvedCurveGeometry::Circle(circle));
    let geometry = ir
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id == blend)
        .map(|surface| surface.geometry.clone())
        .expect("the blend");
    assert_eq!(
        super::SupportParameterMaps::default().periods(&ir, &geometry),
        [Some(TAU), None]
    );
    assert_lane_near(
        &continued_lane(
            &ir,
            &blend,
            vec![
                Point2::new(0.24, 0.1),
                Point2::new(0.03, 0.0),
                Point2::new(TAU - 0.02, 0.0),
                Point2::new(TAU - 0.24, 0.1),
            ],
        ),
        &[
            Point2::new(0.24, 0.1),
            Point2::new(0.03, 0.0),
            Point2::new(-0.02, 0.0),
            Point2::new(-0.24, 0.1),
        ],
    );
}

#[test]
fn a_lane_on_a_blend_continues_across_the_ends_of_a_spline_spine_that_meet() {
    let ring = [
        [0.0, 0.0],
        [10.0, 0.0],
        [10.0, 10.0],
        [0.0, 10.0],
        [0.0, 0.0],
    ]
    .map(|[x, y]| Point3::new(x, y, 0.0));
    let ring = cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0],
        ring.to_vec(),
        None,
        false,
    )
    .expect("a closed spline");
    let (ir, blend) = blend_along(cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(ring));
    assert_lane_near(
        &continued_lane(
            &ir,
            &blend,
            vec![
                Point2::new(0.2, 1.0),
                Point2::new(3.9, 1.0),
                Point2::new(3.5, 0.9),
            ],
        ),
        &[
            Point2::new(0.2, 1.0),
            Point2::new(-0.1, 1.0),
            Point2::new(-0.5, 0.9),
        ],
    );
}

#[test]
fn a_blend_with_an_open_spine_has_no_parameter_period() {
    let line = cadmpeg_ir::geometry::analytic::LineCurve::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .expect("a line");
    let (ir, blend) = blend_along(cadmpeg_ir::geometry::SolvedCurveGeometry::Line(line));
    assert_eq!(
        super::model_surface_periods(&cadmpeg_ir::index::ModelIndex::new_model_only(&ir), &blend),
        [None, None]
    );
}

fn continued_lane(ir: &CadIr, surface: &SurfaceId, mut uv: Vec<Point2>) -> Vec<Point2> {
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
    cadmpeg_ir::geometry::periods::unwrap_lane(
        super::model_surface_periods(&index, surface),
        &mut uv,
    );
    uv
}

fn assert_lane_near(actual: &[Point2], expected: &[Point2]) {
    assert_eq!(actual.len(), expected.len());
    for (actual, expected) in actual.iter().zip(expected) {
        assert!((actual.u - expected.u).abs() <= 1.0e-12, "{actual:?}");
        assert!((actual.v - expected.v).abs() <= 1.0e-12, "{actual:?}");
    }
}

fn periodic_prism(u_knots: Vec<f64>) -> NurbsSurface {
    let poles = [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0), (1.0, 0.0)]
        .into_iter()
        .map(|(x, y)| vec![Point3::new(x, y, 0.0), Point3::new(x, y, 1.0)])
        .collect::<Vec<_>>();
    NurbsSurface::from_lanes(
        cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(1, u_knots, true),
        cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        cadmpeg_ir::geometry::nurbs::NurbsSurfaceLanes::new(poles, None),
        false,
    )
    .expect("a periodic B-surface")
}

#[test]
fn a_derived_lane_on_a_periodic_b_surface_continues_across_its_knot_domain_end() {
    let nurbs = periodic_prism(vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0]);
    let surface = SurfaceId::mint("test:model:surface#periodic-nurbs").expect("identity");
    let mut ir = CadIr::empty();
    ir.geometry
        .surfaces
        .push(cadmpeg_ir::geometry::Surface::new(
            surface.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)),
        ));
    let lane = continued_lane(
        &ir,
        &surface,
        vec![
            Point2::new(3.8, 0.2),
            Point2::new(0.1, 0.5),
            Point2::new(0.3, 0.9),
        ],
    );
    assert_lane_near(
        &lane,
        &[
            Point2::new(3.8, 0.2),
            Point2::new(4.1, 0.5),
            Point2::new(4.3, 0.9),
        ],
    );
}

#[test]
fn a_derived_lane_on_an_analytic_support_unwraps_its_angles() {
    use std::f64::consts::PI;
    let torus = SurfaceId::mint("test:model:surface#torus").expect("identity");
    let cylinder = SurfaceId::mint("test:model:surface#cylinder").expect("identity");
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.extend([
        cadmpeg_ir::geometry::Surface::new(
            torus.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(
                cadmpeg_ir::geometry::analytic::TorusSurface::try_new(
                    Point3::new(0., 0., 0.),
                    Vector3::new(0., 0., 1.),
                    Vector3::new(1., 0., 0.),
                    5.,
                    1.,
                )
                .expect("a torus"),
            )),
        ),
        cadmpeg_ir::geometry::Surface::new(
            cylinder.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                    Point3::new(0., 0., 0.),
                    Vector3::new(0., 0., 1.),
                    Vector3::new(1., 0., 0.),
                    1.,
                )
                .expect("a cylinder"),
            )),
        ),
    ]);
    let lane = continued_lane(
        &ir,
        &torus,
        vec![
            Point2::new(-2.9, 2.6),
            Point2::new(-3.0, 2.95),
            Point2::new(3.1, -PI),
        ],
    );
    assert_eq!(lane[1], Point2::new(-3.0, 2.95));
    assert!((lane[2].u - (3.1 - 2. * PI)).abs() < 1e-12);
    assert!((lane[2].v - PI).abs() < 1e-12);

    let lane = continued_lane(
        &ir,
        &cylinder,
        vec![Point2::new(3.0, 2.95), Point2::new(-3.1, -PI)],
    );
    assert!((lane[1].u - (2. * PI - 3.1)).abs() < 1e-12);
    assert_eq!(lane[1].v, -PI);
}

#[test]
fn offset_parameter_maps_match_parameterization_support_at_depth_limit() {
    use cadmpeg_ir::eval::swept::MAX_OFFSET_DEPTH;
    use std::f64::consts::TAU;

    let (mut ir, mut current) = offset_cylinder_model(0.0, None, 10.0, 1.0);
    // offset_cylinder_model already added 1 offset over the cylinder.
    for _ in 1..MAX_OFFSET_DEPTH {
        (_, current) = push_offset(&mut ir, current, 0.5);
    }
    let at_limit = ir
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id == current)
        .unwrap()
        .geometry
        .clone();
    let maps = super::SupportParameterMaps::default();
    assert!(maps.get(&ir, &at_limit).is_some());
    assert_eq!(maps.periods(&ir, &at_limit), [Some(TAU), None]);

    let (over_limit, over_id) = push_offset(&mut ir, current, 0.5);
    let maps = super::SupportParameterMaps::default();
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
    assert_eq!(super::model_surface_periods(&index, &over_id), [None, None]);
    assert_eq!(maps.periods(&ir, &over_limit), [None, None]);
    assert_eq!(
        maps.get(&ir, &over_limit),
        None,
        "SupportParameterMaps::get must stop at the same offset depth as parameterization_support"
    );
}

fn distance_factor(
    ir: &cadmpeg_ir::CadIr,
    support: &cadmpeg_ir::ids::SurfaceId,
    reversed: bool,
) -> f64 {
    super::SurfaceSlots::default().offset_distance_factor(ir, support, reversed)
}
