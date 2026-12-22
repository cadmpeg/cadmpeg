// SPDX-License-Identifier: Apache-2.0
//! Unit tests for neutral XT IR projection.

use super::{
    bound_trim_range, canonical_trim_range, decoded_tolerance, off_chart_edge_range_with_budget,
    orient_edge_range_for_geometry_with_budget, orient_edge_range_with_budget,
    polyline_vertex_range, prune_unreferenced_carriers, retain_live_annotations, CurvePointCache,
    EdgeGeometryRange, EdgeRangeReading,
};
use crate::xt::carrier::geometry_work::GeometryWorkBudget;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::math::Point3;

/// A service-policy decode context for bounded geometry evaluation.
fn with_decode_context<T>(f: impl FnOnce(&DecodeContext<'_>) -> T) -> T {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy)
        .expect("empty test input fits the service policy");
    f(&ctx)
}

#[test]
fn a_pcurve_use_range_snaps_to_the_knot_domain() {
    let geometry = cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs {
        nurbs: cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![
                cadmpeg_ir::math::Point2::new(0.0, 0.0),
                cadmpeg_ir::math::Point2::new(1.0, 0.0),
            ],
            None,
            false,
        )
        .unwrap(),
    };
    assert_eq!(
        super::snap_pcurve_use_range(&geometry, [-7.9e-12, 0.999_999_093_146_194]),
        Some([0.0, 0.999_999_093_146_194])
    );
    assert_eq!(
        super::snap_pcurve_use_range(
            &geometry,
            [-1.438_813_812_988_390_4e-7, 0.999_998_949_171_122]
        ),
        Some([0.0, 0.999_998_949_171_122])
    );
    assert_eq!(super::snap_pcurve_use_range(&geometry, [-1.0, 0.0]), None);
}

#[test]
fn a_periodic_pcurve_use_range_keeps_one_period_across_the_seam() {
    let geometry = cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs {
        nurbs: cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
            1,
            vec![-0.25, 0.0, 0.25, 0.5, 0.75, 1.0],
            vec![
                cadmpeg_ir::math::Point2::new(0.0, 0.0),
                cadmpeg_ir::math::Point2::new(1.0, 0.0),
                cadmpeg_ir::math::Point2::new(1.0, 1.0),
                cadmpeg_ir::math::Point2::new(0.0, 1.0),
            ],
            None,
            true,
        )
        .unwrap(),
    };
    assert_eq!(
        super::snap_pcurve_use_range(&geometry, [0.6, 1.2]),
        Some([0.6, 1.2])
    );
    assert_eq!(super::snap_pcurve_use_range(&geometry, [0.0, 0.9]), None);
}

/// One model holding a single pcurve with the given NURBS lanes.
fn model_with_pcurve(
    knots: Vec<f64>,
    points: Vec<cadmpeg_ir::math::Point2>,
    weights: Option<Vec<f64>>,
) -> (cadmpeg_ir::document::CadIr, cadmpeg_ir::ids::PcurveId) {
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let id = cadmpeg_ir::ids::PcurveId::mint("test:model:pcurve#linear").expect("identity grammar");
    ir.geometry
        .pcurves
        .push(cadmpeg_ir::geometry::pcurve::Pcurve {
            id: id.clone(),
            geometry: cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs {
                nurbs: cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
                    1, knots, points, weights, false,
                )
                .expect("a degree-1 pcurve"),
            },
            metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::default(),
        });
    (ir, id)
}

#[test]
fn a_degree_one_pcurve_extends_linearly_over_its_trim_ranges() {
    use cadmpeg_ir::math::Point2;
    let (mut ir, id) = model_with_pcurve(
        vec![0.0, 0.0, 0.5, 1.0, 1.0],
        vec![
            Point2::new(1.0, 2.0),
            Point2::new(2.0, 2.0),
            Point2::new(2.0, 4.0),
        ],
        None,
    );
    let pcurves = std::collections::BTreeMap::from([(7, id.clone()), (8, id)]);
    let trim_ranges = std::collections::BTreeMap::from([(7, [0.25, -0.5]), (8, [0.5, 1.5])]);
    assert_eq!(
        super::extend_linear_pcurve_domains(&mut ir, &pcurves, &trim_ranges).unwrap(),
        1
    );
    let cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs { nurbs } =
        &ir.geometry.pcurves[0].geometry
    else {
        panic!("the extension keeps the NURBS family");
    };
    assert_eq!(
        nurbs.knots().as_slice(),
        [-0.5, -0.5, 0.0, 0.5, 1.0, 1.5, 1.5]
    );
    let points: Vec<Point2> = nurbs
        .control_points()
        .into_iter()
        .map(cadmpeg_ir::units::FinitePoint2::get)
        .collect();
    assert_eq!(
        points,
        [
            Point2::new(0.0, 2.0),
            Point2::new(1.0, 2.0),
            Point2::new(2.0, 2.0),
            Point2::new(2.0, 4.0),
            Point2::new(2.0, 6.0),
        ]
    );
}

#[test]
fn a_pcurve_trim_range_within_the_snap_distance_or_a_rational_pcurve_keeps_its_domain() {
    use cadmpeg_ir::math::Point2;
    let points = vec![Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)];
    let (mut ir, id) = model_with_pcurve(vec![0.0, 0.0, 1.0, 1.0], points.clone(), None);
    let pcurves = std::collections::BTreeMap::from([(7, id)]);
    let near = std::collections::BTreeMap::from([(7, [-1.0e-9, 1.0])]);
    assert_eq!(
        super::extend_linear_pcurve_domains(&mut ir, &pcurves, &near).unwrap(),
        0
    );
    let (mut rational, id) =
        model_with_pcurve(vec![0.0, 0.0, 1.0, 1.0], points, Some(vec![1.0, 2.0]));
    let pcurves = std::collections::BTreeMap::from([(7, id)]);
    let far = std::collections::BTreeMap::from([(7, [-1.0, 1.0])]);
    assert_eq!(
        super::extend_linear_pcurve_domains(&mut rational, &pcurves, &far).unwrap(),
        0
    );
}

#[test]
fn curve_point_cache_reuses_an_exact_parameter_evaluation() {
    with_decode_context(|geometry_ctx| {
        let curve = CurveId::mint("test:model:entity#synthetic:curve").expect("identity grammar");
        let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                vec![Point3::new(1.0, 2.0, 3.0), Point3::new(5.0, 7.0, 9.0)],
                None,
                false,
            )
            .expect("valid test curve"),
        ));
        let geometry_budget = GeometryWorkBudget::from_context(geometry_ctx, 1024);
        let mut cache = CurvePointCache::default();

        ({
            let first = cache
                .point_with_budget(&curve, &geometry, 0.25, &geometry_budget)
                .expect("evaluation stays within session limits")
                .expect("NURBS evaluation");
            let remaining_after_first = geometry_budget.remaining();
            let second = cache
                .point_with_budget(&curve, &geometry, 0.25, &geometry_budget)
                .expect("evaluation stays within session limits")
                .expect("cached NURBS evaluation");

            assert_eq!(first, second);
            assert_eq!(geometry_budget.remaining(), remaining_after_first);
        });
    });
}

#[test]
fn a_curve_point_that_an_exhausted_budget_misses_evaluates_in_a_later_slice() {
    with_decode_context(|geometry_ctx| {
        let curve = CurveId::mint("test:model:entity#synthetic:curve").expect("identity grammar");
        // A quintic basis charges evaluation work.
        let first = Point3::new(1.0, 2.0, 3.0);
        let poles = (0..6_u8)
            .map(|index| {
                let step = f64::from(index);
                Point3::new(first.x + step, first.y + step * step, first.z)
            })
            .collect();
        let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
                5,
                [[0.0; 6], [1.0; 6]].concat(),
                poles,
                None,
                false,
            )
            .expect("valid test curve"),
        ));
        let exhausted = GeometryWorkBudget::from_context(geometry_ctx, 1);
        exhausted.exhaust();
        let mut cache = CurvePointCache::default();
        assert_eq!(
            cache
                .point_with_budget(&curve, &geometry, 0.0, &exhausted)
                .expect("evaluation stays within session limits"),
            None
        );
        let slice =
            GeometryWorkBudget::from_context(geometry_ctx, super::MAX_CLOSED_EDGE_VERTEX_WORK);
        let start = cache
            .point_with_budget(&curve, &geometry, 0.0, &slice)
            .expect("evaluation stays within session limits")
            .expect("the curve evaluates in a slice of its own")
            .get();
        assert!(Point3::distance(start, first) < 1.0e-12);
    });
}

#[test]
fn decoded_tolerance_has_no_model_magnitude_limit() {
    assert_eq!(
        decoded_tolerance(1_001.0).map(cadmpeg_ir::scalar::PositiveLength::get),
        Some(1_001_000.0)
    );
    assert_eq!(decoded_tolerance(0.0), None);
    assert_eq!(decoded_tolerance(f64::INFINITY), None);
    assert_eq!(decoded_tolerance(f64::MAX), None);
}

#[test]
fn decoded_tolerance_refuses_the_missing_tolerance_sentinel() {
    assert_eq!(decoded_tolerance(-31_415_800_000_000.0), None);
}

#[test]
fn live_annotation_lookup_scales_with_tree_depth() {
    let mut ir = cadmpeg_ir::CadIr::empty();
    let mut annotations = {
        let mut builder = cadmpeg_ir::annotations::AnnotationBuilder::new();
        for index in 0..4000 {
            let id = cadmpeg_ir::ids::PointId::mint(format!("nx:model:point#{index}"))
                .expect("identity");
            builder.exactness(&id, cadmpeg_ir::Exactness::Derived);
            ir.geometry.points.push(cadmpeg_ir::topology::Point::new(
                id,
                cadmpeg_ir::units::FinitePoint3::new(cadmpeg_ir::math::Point3::new(0., 0., 0.))
                    .expect("position"),
                None,
            ));
        }
        builder.exactness(
            cadmpeg_ir::ids::Identity::new("nx:model:point#absent").unwrap(),
            cadmpeg_ir::Exactness::Derived,
        );
        builder.build()
    };
    ({
        retain_live_annotations(&ir, &[], &mut annotations);
    });
    assert_eq!(annotations.exactness().len(), 4000);
    assert!(!annotations
        .exactness()
        .contains_key("nx:model:point#absent"));
}

#[test]
fn wire_members_classify_a_body_as_wire_or_general() {
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::ids::{BodyId, EdgeId, FaceId, RegionId, ShellId};
    use cadmpeg_ir::topology::{Body, BodyKind, Region, Shell};

    let mut ir = CadIr::empty();
    for (name, faces, wire_edges) in [
        (1, Vec::new(), vec!["t:s0:edge#1"]),
        (2, vec!["t:s0:face#2"], vec!["t:s0:edge#3"]),
    ] {
        let body: BodyId = format!("t:s0:body#{name}").try_into().expect("identity");
        let region: RegionId = format!("t:s0:region#{name}").try_into().expect("identity");
        let shell: ShellId = format!("t:s0:shell#{name}").try_into().expect("identity");
        ir.geometry.bodies.push(Body {
            id: body.clone(),
            kind: BodyKind::Solid,
            transform: None,
            name: None,
            color: None,
            visible: None,
            unstated: None,
        });
        ir.geometry
            .regions
            .push(Region::new(region.clone(), body, vec![shell.clone()]));
        for face in faces {
            ir.geometry.faces.push(cadmpeg_ir::topology::Face {
                id: FaceId::try_from(face).expect("identity"),
                shell: shell.clone(),
                surface: "t:s0:surface#0".try_into().expect("identity"),
                sense: cadmpeg_ir::topology::Sense::Forward,
                loops: cadmpeg_ir::topology::FaceLoops::unspecified(Vec::new()),
                name: None,
                color: None,
                tolerance: None,
            });
        }
        ir.geometry.shells.push(Shell::with_members(
            shell,
            region,
            wire_edges
                .into_iter()
                .map(|edge| EdgeId::try_from(edge).expect("identity"))
                .collect(),
            Vec::new(),
        ));
    }
    super::classify_body_kinds(&mut ir);
    let kinds: Vec<BodyKind> = ir.geometry.bodies.iter().map(|body| body.kind).collect();
    assert_eq!(kinds, [BodyKind::Wire, BodyKind::General]);
}

#[test]
fn an_unevaluated_procedural_edge_keeps_its_stated_direction() {
    with_decode_context(|geometry_ctx| {
        let curve = CurveId::mint("test:model:entity#synthetic:curve").expect("identity grammar");
        let geometry = CurveGeometry::Procedural {
            construction: cadmpeg_ir::ids::ProceduralCurveId::mint(
                "test:model:entity#synthetic:construction",
            )
            .expect("identity grammar"),
            cache: None,
        };
        let budget = GeometryWorkBudget::from_context(geometry_ctx, 1024);
        let orient = |range: [f64; 2]| {
            orient_edge_range_for_geometry_with_budget(
                &EdgeGeometryRange {
                    geometry: &geometry,
                    curve: &curve,
                    range,
                    start_position: Point3::new(1.0, 0.0, 0.0),
                    start_tolerance: None,
                    end_position: Point3::new(0.0, 0.0, 0.0),
                    end_tolerance: None,
                    edge_tolerance: None,
                    cache_fit_tolerance: None,
                    document_tolerance: 1.0e-6,
                    procedural_curve: true,
                },
                &mut CurvePointCache::default(),
                &budget,
            )
            .expect("an unevaluated curve is not a decode error")
        };
        assert_eq!(orient([1.0, 0.0]), Some(([0.0, 1.0], true)));
        assert_eq!(orient([0.0, 1.0]), Some(([0.0, 1.0], false)));
    });
}

#[test]
fn a_full_turn_circle_range_rounded_past_two_pi_keeps_its_phase() {
    with_decode_context(|geometry_ctx| {
        let curve = CurveId::mint("test:model:entity#synthetic:curve").expect("identity grammar");
        let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
                cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
                6.0,
            )
            .expect("circle"),
        ));
        let budget = GeometryWorkBudget::from_context(geometry_ctx, 1024);
        let vertex = Point3::new(-6.0, 0.0, 0.0);
        let range = [
            std::f64::consts::PI - 4.0 * f64::EPSILON,
            3.0 * std::f64::consts::PI - 4.0 * f64::EPSILON,
        ];
        assert!(range[1] - range[0] > std::f64::consts::TAU);
        let oriented = orient_edge_range_for_geometry_with_budget(
            &EdgeGeometryRange {
                geometry: &geometry,
                curve: &curve,
                range,
                start_position: vertex,
                start_tolerance: None,
                end_position: vertex,
                end_tolerance: None,
                edge_tolerance: None,
                cache_fit_tolerance: None,
                document_tolerance: 1.0e-6,
                procedural_curve: false,
            },
            &mut CurvePointCache::default(),
            &budget,
        )
        .expect("a circle evaluates");
        assert_eq!(oriented, Some((range, false)));
    });
}

#[test]
fn a_body_of_loopless_faces_on_closed_surfaces_is_a_solid() {
    let (vertices, triangles) = crate::test_support::mesh::tetrahedron();
    let mut ir = crate::test_support::mesh::mesh_body(vertices.clone(), triangles);
    super::classify_body_kinds(&mut ir);
    assert_eq!(
        ir.geometry.bodies[0].kind,
        cadmpeg_ir::topology::BodyKind::Solid
    );
    let mut open = crate::test_support::mesh::mesh_body(vertices, vec![[0, 2, 1], [0, 1, 3]]);
    super::classify_body_kinds(&mut open);
    assert_eq!(
        open.geometry.bodies[0].kind,
        cadmpeg_ir::topology::BodyKind::Sheet
    );
}

#[test]
fn polyline_vertices_inside_a_chart_bound_its_sub_range() {
    let chart = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
        cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 2.0, 3.0, 3.0],
            vec![
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(2.0, 0.0, 0.0),
                Point3::new(3.0, 0.0, 0.0),
            ],
            None,
            false,
        )
        .expect("valid test curve"),
    ));
    let ([low, high], reversed) = polyline_vertex_range(
        &chart,
        [Point3::new(2.5, 0.1, 0.0), Point3::new(0.5, -0.1, 0.0)],
        0.2,
    )
    .expect("both vertices lie within the allowance");
    assert!((low - 0.5).abs() < 1e-12);
    assert!((high - 2.5).abs() < 1e-12);
    assert!(reversed);
    assert!(polyline_vertex_range(
        &chart,
        [Point3::new(0.5, 0.5, 0.0), Point3::new(2.5, 0.0, 0.0)],
        0.2,
    )
    .is_none());
}

#[test]
fn trim_limits_that_miss_the_vertices_take_the_range_the_vertices_give() {
    let chart = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
        cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 2.0, 3.0, 3.0],
            vec![
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(2.0, 0.0, 0.0),
                Point3::new(3.0, 0.0, 0.0),
            ],
            None,
            false,
        )
        .expect("valid test curve"),
    ));
    let curve = CurveId::mint("test:model:entity#synthetic:curve").expect("identity grammar");
    with_decode_context(|geometry_ctx| {
        let budget = GeometryWorkBudget::from_context(geometry_ctx, 1024);
        let orient = |range: [f64; 2], vertices: [Point3; 2]| {
            orient_edge_range_with_budget(
                &EdgeGeometryRange {
                    geometry: &chart,
                    curve: &curve,
                    range,
                    start_position: vertices[0],
                    start_tolerance: None,
                    end_position: vertices[1],
                    end_tolerance: None,
                    edge_tolerance: None,
                    cache_fit_tolerance: Some(0.01),
                    document_tolerance: 1.0e-6,
                    procedural_curve: false,
                },
                Some([0.0, 3.0]),
                false,
                &mut CurvePointCache::default(),
                &budget,
            )
            .expect("a B-curve evaluates")
        };
        let inside = [Point3::new(1.0, 0.0, 0.0), Point3::new(2.0, 0.0, 0.0)];
        assert_eq!(
            orient([1.0, 2.0], inside),
            Some((([1.0, 2.0], false), EdgeRangeReading::Stated))
        );
        let Some((([low, high], reversed), reading)) = orient([1.03, 2.06], inside) else {
            panic!("the vertices lie on the chart");
        };
        assert_eq!(reading, EdgeRangeReading::Vertices);
        assert!(!reversed);
        assert!((low - 1.0).abs() < 1e-12 && (high - 2.0).abs() < 1e-12);
        let Some((([low, high], reversed), reading)) = orient([2.06, 1.03], [inside[1], inside[0]])
        else {
            panic!("the vertices lie on the chart");
        };
        assert_eq!(reading, EdgeRangeReading::Vertices);
        assert!(reversed);
        assert!((low - 1.0).abs() < 1e-12 && (high - 2.0).abs() < 1e-12);
        assert_eq!(
            orient(
                [0.0, 2.9],
                [Point3::new(0.0, 0.0, 0.0), Point3::new(3.0, 0.0, 0.0)]
            ),
            Some((([0.0, 3.0], false), EdgeRangeReading::Domain))
        );
        assert_eq!(
            orient(
                [1.03, 2.06],
                [Point3::new(1.0, 0.5, 0.0), Point3::new(2.0, 0.0, 0.0)]
            ),
            None
        );
    });
}

#[test]
fn trim_limits_past_a_b_curve_domain_clamp_and_bind_at_their_vertices() {
    let line = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
        cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 3.0, 3.0],
            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(3.0, 0.0, 0.0)],
            None,
            false,
        )
        .expect("valid test curve"),
    ));
    let raw = [-8.9e-6, 3.0 + 4.6e-4];
    assert!(canonical_trim_range(&line, raw).is_none());
    let range = bound_trim_range(&line, raw).expect("the limits clamp");
    assert_eq!(range, [0.0, 3.0]);
    assert_eq!(bound_trim_range(&line, [3.1, 3.2]), None);
    let curve = CurveId::mint("test:model:entity#synthetic:curve").expect("identity grammar");
    with_decode_context(|geometry_ctx| {
        let budget = GeometryWorkBudget::from_context(geometry_ctx, 1024);
        let orient = |vertices: [Point3; 2]| {
            orient_edge_range_with_budget(
                &EdgeGeometryRange {
                    geometry: &line,
                    curve: &curve,
                    range,
                    start_position: vertices[0],
                    start_tolerance: None,
                    end_position: vertices[1],
                    end_tolerance: None,
                    edge_tolerance: None,
                    cache_fit_tolerance: Some(0.01),
                    document_tolerance: 1.0e-6,
                    procedural_curve: false,
                },
                Some([0.0, 3.0]),
                false,
                &mut CurvePointCache::default(),
                &budget,
            )
            .expect("a B-curve evaluates")
        };
        assert_eq!(
            orient([Point3::new(0.0, 0.0, 0.0), Point3::new(3.0, 0.0, 0.0)]),
            Some((([0.0, 3.0], false), EdgeRangeReading::Stated))
        );
        assert_eq!(
            orient([Point3::new(0.0, 0.0, 0.0), Point3::new(3.5, 0.0, 0.0)]),
            None
        );
    });
}

/// A model whose intersection curve, of a cylinder of radius `radius` about
/// the z axis and the plane `z = 0`, has a degree-1 chart through `chart`.
fn circle_intersection_model(
    radius: f64,
    chart: Vec<Point3>,
    knots: Vec<f64>,
) -> (cadmpeg_ir::document::CadIr, CurveId) {
    use cadmpeg_ir::geometry::analytic::{CylinderSurface, PlaneSurface};
    use cadmpeg_ir::geometry::{
        intersection_curves::IntcurveSupportContext, intersection_curves::IntcurveSupportSide,
        procedural_curves::ProceduralCurveDefinition, Curve, ProceduralCurve,
        SolvedSurfaceGeometry, Surface, SurfaceGeometry,
    };
    use cadmpeg_ir::ids::{ProceduralCurveId, SurfaceId};
    use cadmpeg_ir::math::Vector3;

    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let supports = [
        SurfaceId::mint("test:model:entity#cylinder").expect("identity grammar"),
        SurfaceId::mint("test:model:entity#plane").expect("identity grammar"),
    ];
    let origin = Point3::new(0.0, 0.0, 0.0);
    let geometries = [
        SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(
                origin,
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                radius,
            )
            .expect("valid cylinder"),
        ),
        SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                origin,
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .expect("valid plane"),
        ),
    ];
    for (id, geometry) in supports.iter().zip(geometries) {
        ir.geometry.surfaces.push(Surface {
            id: id.clone(),
            geometry: SurfaceGeometry::Solved(geometry),
            source_object: None,
        });
    }
    let domain = [knots[0], knots[knots.len() - 1]];
    let construction =
        ProceduralCurveId::mint("test:model:entity#intersection").expect("identity grammar");
    let carrier = CurveId::mint("test:model:entity#intersection-curve").expect("identity grammar");
    ir.geometry.curves.push(Curve {
        parameter_range: None,
        id: carrier.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(1, knots, chart, None, false)
                .expect("valid chart"),
        )),
        source_object: None,
    });
    ir.geometry
        .add_procedural_curve(
            &carrier,
            ProceduralCurve::new(
                construction,
                ProceduralCurveDefinition::Intersection {
                    context: IntcurveSupportContext::try_new(
                        supports.map(|surface| IntcurveSupportSide {
                            surface: Some(surface),
                            pcurve: None,
                        }),
                        domain,
                        [Vec::new(), Vec::new(), Vec::new()],
                    )
                    .expect("valid support context"),
                    asm: None,
                    cache: None,
                },
            ),
        )
        .expect("one construction per carrier");
    (ir, carrier)
}

#[test]
fn trim_limits_at_the_chart_points_closest_to_off_chart_vertices_bind() {
    let radius = 4.0;
    let on_circle = |degrees: f64| {
        let angle = degrees.to_radians();
        Point3::new(radius * angle.cos(), radius * angle.sin(), 0.0)
    };
    let (ir, carrier) = circle_intersection_model(
        radius,
        vec![on_circle(0.0), on_circle(80.0), on_circle(90.0)],
        vec![0.0, 0.0, 1.0, 2.0, 2.0],
    );
    let geometry = &ir.geometry.curves[0].geometry;
    let chord = on_circle(80.0).vector_from(on_circle(0.0));
    let chart_parameter =
        |vertex: Point3| vertex.vector_from(on_circle(0.0)).dot(chord) / chord.dot(chord);
    let vertices = [on_circle(20.0), on_circle(60.0)];
    let stated = vertices.map(chart_parameter);
    with_decode_context(|geometry_ctx| {
        let budget = GeometryWorkBudget::from_context(geometry_ctx, 1024);
        let read = |range: [f64; 2], vertices: [Point3; 2]| {
            off_chart_edge_range_with_budget(
                &ir,
                &EdgeGeometryRange {
                    geometry,
                    curve: &carrier,
                    range,
                    start_position: vertices[0],
                    start_tolerance: None,
                    end_position: vertices[1],
                    end_tolerance: None,
                    edge_tolerance: None,
                    cache_fit_tolerance: Some(0.01),
                    document_tolerance: 1.0e-6,
                    procedural_curve: true,
                },
                &mut CurvePointCache::default(),
                &budget,
            )
            .expect("a chart evaluates")
        };
        // A vertex on the arc lies `r (cos 20° - cos 40°)` from the chord of
        // the 0°–80° span, and the span midpoint lies `r (1 - cos 40°)` from
        // the cylinder.
        let gap = radius * (20.0_f64.to_radians().cos() - 40.0_f64.to_radians().cos());
        let Some((([low, high], reversed), EdgeRangeReading::OffChart(read_gap))) =
            read(stated, vertices)
        else {
            panic!("the trim limits are the chart points closest to the vertices");
        };
        assert!(!reversed);
        assert!((low - stated[0]).abs() < 1e-12 && (high - stated[1]).abs() < 1e-12);
        assert!((read_gap - gap).abs() < 1e-9);
        let Some(((_, reversed), _)) = read([stated[1], stated[0]], [vertices[1], vertices[0]])
        else {
            panic!("the reversed edge reads the same limits");
        };
        assert!(reversed);
        let lifted = [vertices[0], Point3::new(vertices[1].x, vertices[1].y, 0.5)];
        assert!(read(stated, lifted).is_none());
        assert!(read([stated[0], 1.5], vertices).is_none());
        let far = [on_circle(20.0), on_circle(200.0)];
        assert!(read([stated[0], 0.0], far).is_none());
    });
}

#[test]
fn a_pcurve_trim_range_clamps_to_its_knot_domain_within_modeler_noise() {
    use cadmpeg_ir::math::Point2;
    let (ir, _) = model_with_pcurve(
        vec![0.0, 0.0, 0.5, 1.0, 1.0],
        vec![
            Point2::new(1.0, 2.0),
            Point2::new(2.0, 2.0),
            Point2::new(2.0, 4.0),
        ],
        None,
    );
    let geometry = &ir.geometry.pcurves[0].geometry;
    assert_eq!(
        super::canonical_pcurve_trim_range(geometry, [1.000_000_012, 0.0]),
        [1.0, 0.0]
    );
    assert_eq!(
        super::canonical_pcurve_trim_range(geometry, [1.5, 0.0]),
        [1.5, 0.0],
        "a range past the noise bound stays as stated"
    );
}

#[test]
fn a_pcurve_on_a_sphere_pole_latitude_bounds_a_point_edge() {
    use cadmpeg_ir::geometry::pcurve::{LinePcurve, PcurveGeometry, PcurveNurbs};
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::math::{Point2, Vector3};
    use std::f64::consts::{FRAC_PI_2, TAU};

    let sphere = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
        cadmpeg_ir::geometry::analytic::SphereSurface::try_new(
            Point3::new(1.0, 2.0, 3.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            4.0,
        )
        .unwrap(),
    ));
    let latitude = |v: f64| PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::from_lanes(
            1,
            vec![0.0, 0.0, TAU, TAU],
            vec![Point2::new(0.0, v), Point2::new(TAU, v)],
            None,
            false,
        )
        .unwrap(),
    };
    assert_eq!(
        super::sphere_pole_of_pcurve(&sphere, &latitude(FRAC_PI_2)),
        Some(Point3::new(1.0, 2.0, 7.0))
    );
    assert_eq!(
        super::sphere_pole_of_pcurve(&sphere, &latitude(-FRAC_PI_2)),
        Some(Point3::new(1.0, 2.0, -1.0))
    );
    assert_eq!(
        super::sphere_pole_of_pcurve(
            &sphere,
            &PcurveGeometry::Line(
                LinePcurve::try_new(Point2::new(0.0, FRAC_PI_2), Point2::new(1.0, 0.0)).unwrap()
            )
        ),
        Some(Point3::new(1.0, 2.0, 7.0))
    );
    assert_eq!(super::sphere_pole_of_pcurve(&sphere, &latitude(1.0)), None);
    assert_eq!(
        super::sphere_pole_of_pcurve(
            &sphere,
            &PcurveGeometry::Line(
                LinePcurve::try_new(Point2::new(0.0, FRAC_PI_2), Point2::new(1.0, 1.0)).unwrap()
            )
        ),
        None
    );
}

#[test]
fn a_cacheless_surface_curve_starts_on_its_support_at_its_pcurve_start() {
    use cadmpeg_ir::geometry::analytic::CylinderSurface;
    use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
    use cadmpeg_ir::geometry::{
        intersection_curves::IntcurveSupportContext, intersection_curves::IntcurveSupportSide,
        procedural_curves::ProceduralCurveDefinition, surface_curves::SurfaceCurveFamily, Curve,
        ProceduralCurve, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
    };
    use cadmpeg_ir::ids::{ProceduralCurveId, SurfaceId};
    use cadmpeg_ir::math::{Point2, Vector3};

    let radius = 12.7;
    let height = 3.0;
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let surface = SurfaceId::mint("test:model:entity#cylinder").expect("identity grammar");
    ir.geometry.surfaces.push(Surface {
        id: surface.clone(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                radius,
            )
            .expect("valid cylinder"),
        )),
        source_object: None,
    });
    let construction =
        ProceduralCurveId::mint("test:model:entity#surface-curve").expect("identity grammar");
    let carrier =
        CurveId::mint("test:model:entity#surface-curve-carrier").expect("identity grammar");
    ir.geometry.curves.push(Curve {
        parameter_range: None,
        id: carrier.clone(),
        geometry: CurveGeometry::Procedural {
            construction: construction.clone(),
            cache: None,
        },
        source_object: None,
    });
    let quarter = std::f64::consts::FRAC_PI_2;
    let pcurve = PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![
                Point2::new(quarter, height),
                Point2::new(quarter + std::f64::consts::TAU, height),
            ],
            None,
            false,
        )
        .expect("a degree-1 pcurve"),
    };
    ir.geometry
        .add_procedural_curve(
            &carrier,
            ProceduralCurve::new(
                construction.clone(),
                ProceduralCurveDefinition::SurfaceCurve {
                    family: SurfaceCurveFamily::Parametric {
                        context: IntcurveSupportContext::try_new(
                            [
                                IntcurveSupportSide {
                                    surface: Some(surface),
                                    pcurve: Some(pcurve.into()),
                                },
                                IntcurveSupportSide {
                                    surface: None,
                                    pcurve: None,
                                },
                            ],
                            [0.0, 1.0],
                            [Vec::new(), Vec::new(), Vec::new()],
                        )
                        .expect("a one-sided context"),
                        tail: None,
                    },
                    fit_tolerance: None,
                },
            ),
        )
        .expect("the construction attaches");
    with_decode_context(|ctx| {
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        let budget = GeometryWorkBudget::from_context(ctx, super::MAX_CLOSED_EDGE_VERTEX_WORK);
        let start = super::surface_curve_start(&index, &carrier, &construction, &budget)
            .expect("no resource limit")
            .expect("the surface curve evaluates")
            .get();
        assert!(Point3::distance(start, Point3::new(0.0, radius, height)) < 1.0e-9);
    });
}

#[test]
fn a_surface_curve_on_a_cacheless_rolling_ball_blend_starts_on_a_contact_rail() {
    use cadmpeg_ir::geometry::analytic::{LineCurve, PlaneSurface};
    use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
    use cadmpeg_ir::geometry::{
        blends::BlendCrossSection, blends::BlendRadiusLaw, blends::BlendSupport,
        intersection_curves::IntcurveSupportContext, intersection_curves::IntcurveSupportSide,
        legacy_cache::CacheContract, procedural_curves::ProceduralCurveDefinition,
        procedural_surfaces::ProceduralSurfaceDefinition, surface_curves::SurfaceCurveFamily,
        Curve, ProceduralCurve, ProceduralSurface, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
    };
    use cadmpeg_ir::ids::{ProceduralCurveId, ProceduralSurfaceId, SurfaceId};
    use cadmpeg_ir::math::{Point2, Vector3};

    let radius = 2.0;
    let spine_offset = 2.0;
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let mut plane = |name: &str, normal: Vector3| {
        let id = SurfaceId::mint(format!("test:model:entity#{name}")).expect("identity grammar");
        ir.geometry.surfaces.push(Surface {
            id: id.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    normal,
                    Vector3::new(0.0, 0.0, 1.0),
                )
                .expect("valid plane"),
            )),
            source_object: None,
        });
        id
    };
    let first = plane("first-plane", Vector3::new(1.0, 0.0, 0.0));
    let second = plane("second-plane", Vector3::new(0.0, 1.0, 0.0));
    let spine = CurveId::mint("test:model:entity#spine").expect("identity grammar");
    ir.geometry.curves.push(Curve {
        parameter_range: None,
        id: spine.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
            LineCurve::try_new(
                Point3::new(spine_offset, spine_offset, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            )
            .expect("valid line"),
        )),
        source_object: None,
    });
    let blend = SurfaceId::mint("test:model:entity#blend").expect("identity grammar");
    let blend_construction = ProceduralSurfaceId::mint("test:model:entity#blend-construction")
        .expect("identity grammar");
    ir.geometry.surfaces.push(Surface {
        id: blend.clone(),
        geometry: SurfaceGeometry::Procedural {
            construction: blend_construction.clone(),
            cache: None,
        },
        source_object: None,
    });
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        blend_construction,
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
                BlendRadiusLaw::constant(radius).expect("a constant radius"),
                BlendCrossSection::Circular,
                CacheContract::from_form(None),
            )
            .expect("a rolling-ball blend"),
        ),
        None,
    ));
    let construction =
        ProceduralCurveId::mint("test:model:entity#surface-curve").expect("identity grammar");
    let carrier =
        CurveId::mint("test:model:entity#surface-curve-carrier").expect("identity grammar");
    ir.geometry.curves.push(Curve {
        parameter_range: None,
        id: carrier.clone(),
        geometry: CurveGeometry::Procedural {
            construction: construction.clone(),
            cache: None,
        },
        source_object: None,
    });
    let spine_start = 5.0;
    let pcurve = PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point2::new(spine_start, 0.0), Point2::new(9.0, 0.0)],
            None,
            false,
        )
        .expect("a degree-1 pcurve"),
    };
    ir.geometry
        .add_procedural_curve(
            &carrier,
            ProceduralCurve::new(
                construction.clone(),
                ProceduralCurveDefinition::SurfaceCurve {
                    family: SurfaceCurveFamily::Parametric {
                        context: IntcurveSupportContext::try_new(
                            [
                                IntcurveSupportSide {
                                    surface: Some(blend),
                                    pcurve: Some(pcurve.into()),
                                },
                                IntcurveSupportSide {
                                    surface: None,
                                    pcurve: None,
                                },
                            ],
                            [0.0, 1.0],
                            [Vec::new(), Vec::new(), Vec::new()],
                        )
                        .expect("a one-sided context"),
                        tail: None,
                    },
                    fit_tolerance: None,
                },
            ),
        )
        .expect("the construction attaches");
    with_decode_context(|ctx| {
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        let budget = GeometryWorkBudget::from_context(ctx, super::MAX_CLOSED_EDGE_VERTEX_WORK);
        let start = super::surface_curve_start(&index, &carrier, &construction, &budget)
            .expect("no resource limit")
            .expect("the blend evaluates at the pcurve start")
            .get();
        let center = Point3::new(spine_offset, spine_offset, spine_start);
        assert!((Point3::distance(start, center) - radius).abs() < 1.0e-9);
        assert!(start.x.abs().min(start.y.abs()) < 1.0e-9);
        assert!((start.z - spine_start).abs() < 1.0e-9);
    });
}

#[test]
fn an_edge_whose_vertices_sit_in_reverse_order_on_an_open_spline_runs_against_it() {
    let spline = |poles: Vec<cadmpeg_ir::math::Point3>| {
        cadmpeg_ir::geometry::CurveGeometry::Solved(
            cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(
                cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
                    2,
                    vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                    poles,
                    None,
                    false,
                )
                .unwrap(),
            ),
        )
    };
    let open = spline(vec![
        cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
        cadmpeg_ir::math::Point3::new(5.0, 4.0, 0.0),
        cadmpeg_ir::math::Point3::new(10.0, 0.0, 0.0),
    ]);
    let (near_start, near_end) = (
        cadmpeg_ir::math::Point3::new(2.0, 1.5, 0.0),
        cadmpeg_ir::math::Point3::new(8.0, 1.5, 0.0),
    );

    assert!(!super::open_spline_runs_from_end_to_start(
        &open, near_start, near_end
    ));
    assert!(super::open_spline_runs_from_end_to_start(
        &open, near_end, near_start
    ));

    let closed = spline(vec![
        cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
        cadmpeg_ir::math::Point3::new(5.0, 4.0, 0.0),
        cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
    ]);
    assert!(!super::open_spline_runs_from_end_to_start(
        &closed, near_end, near_start
    ));
}

/// One fixed-length record: a `00 <tag>` header then a zeroed payload the
/// caller fills at the documented offsets.
fn record(tag: u8, len: usize) -> Vec<u8> {
    let mut bytes = vec![0_u8; len];
    bytes[1] = tag;
    bytes
}

fn put_ref(bytes: &mut [u8], at: usize, value: u16) {
    bytes[at..at + 2].copy_from_slice(&value.to_be_bytes());
}

fn put_f64(bytes: &mut [u8], at: usize, value: f64) {
    bytes[at..at + 8].copy_from_slice(&value.to_be_bytes());
}

fn put_vec3(bytes: &mut [u8], at: usize, xyz: [f64; 3]) {
    for (index, value) in xyz.into_iter().enumerate() {
        put_f64(bytes, at + 8 * index, value);
    }
}

fn cone_record(xmt: u16, sine: f64, cosine: f64) -> Vec<u8> {
    let mut bytes = record(0x34, 115);
    put_ref(&mut bytes, 2, xmt);
    bytes[18] = b'+';
    put_vec3(&mut bytes, 43, [0.0, 0.0, 1.0]);
    put_f64(&mut bytes, 67, 0.001);
    put_f64(&mut bytes, 75, sine);
    put_f64(&mut bytes, 83, cosine);
    put_vec3(&mut bytes, 91, [1.0, 0.0, 0.0]);
    bytes
}

fn torus_record(xmt: u16, major: f64) -> Vec<u8> {
    let mut bytes = record(0x36, 107);
    put_ref(&mut bytes, 2, xmt);
    bytes[18] = b'+';
    put_vec3(&mut bytes, 43, [0.0, 0.0, 1.0]);
    put_f64(&mut bytes, 67, major);
    put_f64(&mut bytes, 75, 0.003);
    put_vec3(&mut bytes, 83, [1.0, 0.0, 0.0]);
    bytes
}

fn refusal_graph(stream: &[u8]) -> crate::xt::topology::Graph {
    crate::xt::topology::Graph::parse(stream, &crate::xt::layout_profile::ParasolidFixedLayout)
}

/// The give-up cause of each refused record, each checked to give the
/// record up as a `parasolid-record` part over its own bytes in its stream,
/// inside the retained record of that stream, with one loss of that cause.
fn surface_refusal_causes(stream: &[u8]) -> Vec<cadmpeg_ir::unknown::part::Cause> {
    let graph = refusal_graph(stream);
    let part_stream = crate::xt::give_up::PartStream {
        index: 0,
        ordinal: 0,
        name: cadmpeg_ir::stream_name!("nx:parasolid#0:partition"),
        part_name: cadmpeg_ir::stream_name!("nx:parasolid#0:partition"),
        holder: cadmpeg_ir::ids::Identity::new("nx:container:parasolid#0")
            .expect("identity grammar"),
    };
    with_decode_context(|ctx| {
        super::surface_refusals(0, &graph)
            .into_iter()
            .map(|(node, cause, why)| {
                let pos = node.pos();
                assert!(why.contains(&format!("at byte {pos} ")), "{why}");
                let part = crate::xt::give_up::give_up_record(
                    ctx,
                    "parasolid",
                    &part_stream,
                    node,
                    (cause, why.clone()),
                )
                .expect("the refused record is given up");
                let loss = part.loss();
                assert_eq!(loss.code, cause.kind());
                assert!(
                    loss.message.starts_with(&format!(
                        "part parasolid-record stream=\"nx:parasolid#0:partition\" offset={pos} \
                         length={} record={}: ",
                        node.bytes().len(),
                        part.id()
                    )),
                    "{loss:#?}"
                );
                assert!(loss.message.contains(&why), "{loss:#?}");
                cause
            })
            .collect()
    })
}

#[test]
fn a_negative_cone_half_angle_field_reports_a_loss_and_a_negative_torus_major_radius_decodes() {
    use cadmpeg_ir::unknown::part::Cause;
    let root_half = std::f64::consts::FRAC_1_SQRT_2;
    let mut stream = cone_record(2, root_half, root_half);
    stream.extend(cone_record(3, -root_half, root_half));
    stream.extend(torus_record(4, 0.002));
    stream.extend(torus_record(5, -0.002));
    assert_eq!(surface_refusal_causes(&stream), [Cause::Undecoded]);
    let graph = refusal_graph(&stream);
    assert_eq!(
        graph
            .of_kind(crate::xt::node_kind::NodeKind::Torus)
            .filter(|node| node.surface_geometry().is_some())
            .count(),
        2
    );
}

#[test]
fn a_cone_pair_off_the_unit_identity_by_1e7_reports_a_loss() {
    use cadmpeg_ir::unknown::part::Cause;
    let sine = 0.6_f64;
    let cosine = (1.0 + 1.0e-7 - sine * sine).sqrt();
    assert_eq!(
        surface_refusal_causes(&cone_record(2, sine, cosine)),
        [Cause::Unreadable]
    );
}

#[test]
fn pruning_keeps_the_curves_a_kept_procedural_surface_references() {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("the example builds");
    let sum = cadmpeg_ir::examples::directed_subd_sum().expect("the example builds");
    let sum_surface = sum
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.geometry.procedural_construction().is_some())
        .expect("the example states a procedural surface")
        .id
        .clone();
    let profile_curves: Vec<_> = sum
        .geometry
        .curves
        .iter()
        .map(|curve| curve.id.clone())
        .collect();
    ir.geometry.curves.extend(sum.geometry.curves);
    ir.geometry.surfaces.extend(sum.geometry.surfaces);
    ir.geometry
        .procedural_surfaces
        .extend(sum.geometry.procedural_surfaces);
    ir.geometry.faces[0].surface = sum_surface;
    with_decode_context(|ctx| prune_unreferenced_carriers(ctx, &mut ir, &[]))
        .expect("the reference walk stays within its nesting limit");
    for curve in &profile_curves {
        assert!(
            ir.geometry.curves.iter().any(|kept| &kept.id == curve),
            "{} survives pruning",
            curve.as_str()
        );
    }
}

#[test]
fn a_periodic_b_curve_ring_range_spans_one_period_from_its_ring_vertex() {
    with_decode_context(|geometry_ctx| {
        let curve = CurveId::mint("test:model:entity#synthetic:curve").expect("identity grammar");
        let nurbs = cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
            2,
            vec![-2.0, -1.0, 0.0, 1.0, 2.0, 3.0, 4.0],
            vec![
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(4.0, 0.0, 0.0),
                Point3::new(4.0, 4.0, 0.0),
                Point3::new(0.0, 4.0, 0.0),
            ],
            None,
            true,
        )
        .expect("valid periodic test curve");
        let solved = SolvedCurveGeometry::Nurbs(nurbs);
        let [low, high] = solved
            .closed_traversal_range()
            .expect("a periodic curve is closed")
            .endpoints();
        let geometry = CurveGeometry::Solved(solved);
        let range = super::ring_bcurve_domain(&geometry).expect("a ring range");
        assert_eq!(range, [-2.0, -2.0 + (high - low)]);
        let budget = GeometryWorkBudget::from_context(geometry_ctx, 1024);
        let mut cache = CurvePointCache::default();
        let mut point = |parameter: f64| {
            cache
                .point_with_budget(&curve, &geometry, parameter, &budget)
                .expect("evaluation stays within session limits")
                .expect("NURBS evaluation")
                .get()
        };
        let [start, end] = range.map(&mut point);
        assert!(start.distance(end) < 1.0e-9);
    });
}

#[test]
fn an_unclamped_open_b_curve_has_no_ring_range() {
    let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
        cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
            1,
            vec![-1.0, 0.0, 1.0, 2.0, 3.0],
            vec![
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(0.0, 0.0, 0.0),
            ],
            None,
            false,
        )
        .expect("valid test curve"),
    ));
    assert_eq!(super::ring_bcurve_domain(&geometry), None);
}

#[test]
fn parallel_vertex_range_nurbs_matches_serial_and_nurbs_vertex_range_ref() {
    let mut curves = Vec::new();
    let mut jobs = Vec::new();
    for index in 0..16_u32 {
        let offset = f64::from(index);
        let nurbs = cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 2.0, 2.0, 2.0],
            vec![
                Point3::new(offset, 0.0, 0.0),
                Point3::new(offset + 1.0, 1.0, 0.0),
                Point3::new(offset + 2.0, 0.0, 0.0),
                Point3::new(offset + 3.0, 1.0, 0.0),
            ],
            None,
            false,
        )
        .expect("valid non-periodic test curve");
        let endpoints = if index % 2 == 0 {
            [
                Point3::new(offset, 0.0, 0.0),
                Point3::new(offset + 3.0, 1.0, 0.0),
            ]
        } else {
            [
                Point3::new(offset + 3.0, 1.0, 0.0),
                Point3::new(offset, 0.0, 0.0),
            ]
        };
        curves.push(nurbs);
        jobs.push(endpoints);
    }

    let run = |workers: usize| {
        with_decode_context(|ctx| {
            let (results, trace) = ctx.record_trace(|| {
                let prefix = if workers > 1 {
                    ctx.fork_prefix(workers, &jobs, |fork_ctx, endpoints| {
                        let idx = jobs.iter().position(|e| e == endpoints).unwrap();
                        super::vertex_range_nurbs(
                            fork_ctx,
                            &curves[idx],
                            *endpoints,
                            [None, None],
                            None,
                        )
                        .ok()
                    })
                } else {
                    Vec::new()
                };
                let mut results = Vec::with_capacity(jobs.len());
                for (idx, endpoints) in jobs.iter().enumerate() {
                    let res = if let Some(&cached) = prefix.get(idx) {
                        cached
                    } else {
                        super::vertex_range_nurbs(ctx, &curves[idx], *endpoints, [None, None], None)
                            .expect("vertex_range_nurbs succeeds")
                    };
                    results.push(res);
                }
                results
            });
            (results, format!("{trace:?}"))
        })
    };

    let (serial_results, serial_state) = run(1);
    let (par_results, par_state) = run(4);
    assert_eq!(par_results, serial_results);
    assert_eq!(par_state, serial_state);

    with_decode_context(|ctx| {
        let solved = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curves[0].clone()));
        assert_eq!(
            crate::xt::emitted::project::nurbs_vertex_range_ref(ctx, &curves[0], jobs[0], 1.0e-6)
                .unwrap(),
            crate::xt::emitted::project::nurbs_vertex_range(ctx, &solved, jobs[0], 1.0e-6).unwrap(),
        );
    });
}

#[test]
fn curve_sense_follows_trimmed_curve_basis_chain() {
    use crate::test_support::xt_nodes::XtNodes;
    use crate::xt::layout_profile::ParasolidFixedLayout;
    use crate::xt::topology::Graph;
    use cadmpeg_ir::topology::Sense;
    use std::collections::BTreeSet;

    let trim_pts = [[1.0, 0.0, 0.0], [1.0, 0.0, 0.0]];
    let trim_params = [0.0, std::f64::consts::TAU];
    let mut nodes = XtNodes::new();
    // Base circles: forward (10) and reversed (11).
    nodes
        .circle(10, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 1.0)
        .sense(true)
        .circle(11, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 1.0)
        .sense(false)
        // Single-hop trimmed curves over forward and reversed circles.
        .trimmed_curve(20, 11, trim_pts, trim_params)
        .sense(true)
        .trimmed_curve(21, 11, trim_pts, trim_params)
        .sense(false)
        .trimmed_curve(22, 10, trim_pts, trim_params)
        .sense(true)
        .trimmed_curve(23, 10, trim_pts, trim_params)
        .sense(false)
        // Multi-hop even: (+) -> (-) -> (-) -> (+) => Forward.
        .trimmed_curve(30, 10, trim_pts, trim_params)
        .sense(false)
        .trimmed_curve(31, 30, trim_pts, trim_params)
        .sense(false)
        .trimmed_curve(32, 31, trim_pts, trim_params)
        .sense(true)
        // Multi-hop odd: (+) -> (-) -> (-) -> (-) => Reversed.
        .trimmed_curve(40, 11, trim_pts, trim_params)
        .sense(false)
        .trimmed_curve(41, 40, trim_pts, trim_params)
        .sense(false)
        .trimmed_curve(42, 41, trim_pts, trim_params)
        .sense(true)
        // Multi-hop odd with leading minus: (-) -> (+) -> (-) -> (-) => Reversed.
        .trimmed_curve(50, 11, trim_pts, trim_params)
        .sense(false)
        .trimmed_curve(51, 50, trim_pts, trim_params)
        .sense(true)
        .trimmed_curve(52, 51, trim_pts, trim_params)
        .sense(false);

    let stream = nodes.plain_nodes();
    let graph = Graph::parse(&stream, &ParasolidFixedLayout);
    let reversed_curves = BTreeSet::new();

    assert_eq!(
        super::curve_sense(&graph, &reversed_curves, 20),
        Some(Sense::Reversed)
    );
    assert_eq!(
        super::curve_sense(&graph, &reversed_curves, 21),
        Some(Sense::Forward)
    );
    assert_eq!(
        super::curve_sense(&graph, &reversed_curves, 22),
        Some(Sense::Forward)
    );
    assert_eq!(
        super::curve_sense(&graph, &reversed_curves, 23),
        Some(Sense::Reversed)
    );
    assert_eq!(
        super::curve_sense(&graph, &reversed_curves, 32),
        Some(Sense::Forward)
    );
    assert_eq!(
        super::curve_sense(&graph, &reversed_curves, 42),
        Some(Sense::Reversed)
    );
    assert_eq!(
        super::curve_sense(&graph, &reversed_curves, 52),
        Some(Sense::Reversed)
    );
}

#[test]
fn curve_sense_terminates_on_cyclic_and_dangling_trimmed_curves() {
    use crate::test_support::xt_nodes::XtNodes;
    use crate::xt::layout_profile::ParasolidFixedLayout;
    use crate::xt::topology::Graph;
    use cadmpeg_ir::topology::Sense;
    use std::collections::BTreeSet;

    let trim_pts = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]];
    let mut nodes = XtNodes::new();
    nodes
        // Self-cycle with '-' sense.
        .trimmed_curve(10, 10, trim_pts, [0.0, 1.0])
        .sense(false)
        // Two-node cycle: 20(+) -> 21(-) -> 20.
        .trimmed_curve(20, 21, trim_pts, [0.0, 1.0])
        .sense(true)
        .trimmed_curve(21, 20, trim_pts, [0.0, 1.0])
        .sense(false)
        // Dangling basis (999 absent).
        .trimmed_curve(30, 999, trim_pts, [0.0, 1.0])
        .sense(false)
        // Null basis (1).
        .trimmed_curve(31, 1, trim_pts, [0.0, 1.0])
        .sense(true);

    let stream = nodes.plain_nodes();
    let graph = Graph::parse(&stream, &ParasolidFixedLayout);
    let reversed_curves = BTreeSet::new();

    assert_eq!(
        super::curve_sense(&graph, &reversed_curves, 10),
        Some(Sense::Reversed)
    );
    assert_eq!(
        super::curve_sense(&graph, &reversed_curves, 20),
        Some(Sense::Reversed)
    );
    assert_eq!(
        super::curve_sense(&graph, &reversed_curves, 30),
        Some(Sense::Reversed)
    );
    assert_eq!(
        super::curve_sense(&graph, &reversed_curves, 31),
        Some(Sense::Forward)
    );
    assert_eq!(super::curve_sense(&graph, &reversed_curves, 999), None);
}

#[test]
fn curve_sense_preserves_non_trimmed_curves_and_reversed_basis_fallback() {
    use crate::test_support::xt_nodes::XtNodes;
    use crate::xt::layout_profile::ParasolidFixedLayout;
    use crate::xt::topology::Graph;
    use cadmpeg_ir::topology::Sense;
    use std::collections::BTreeSet;

    let mut nodes = XtNodes::new();
    nodes
        .line(10, [0.0, 0.0, 0.0], [1.0, 0.0, 0.0])
        .sense(false)
        .circle(11, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 1.0)
        .sense(true)
        .ellipse(
            12,
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
            2.0,
            1.0,
        )
        .sense(false)
        .nurbs_curve(
            14,
            15,
            1,
            &[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]],
            &[0.0, 1.0],
            &[2, 2],
        )
        .sp_curve(16, 1, 14)
        .sense(false)
        // Trimmed curves over a non-graph carrier recorded in `reversed_curves`.
        .trimmed_curve(20, 50, [[0.0; 3], [1.0, 0.0, 0.0]], [0.0, 1.0])
        .sense(true)
        .trimmed_curve(21, 50, [[0.0; 3], [1.0, 0.0, 0.0]], [0.0, 1.0])
        .sense(false);

    // 6-reference INTERSECTION record (type 38) with sense '-'.
    let mut reversed_intersection = [0_u8; 31];
    reversed_intersection[1] = 38;
    reversed_intersection[2..4].copy_from_slice(&13_u16.to_be_bytes());
    for offset in [8, 10, 12, 14, 16, 19, 21, 23, 25, 27, 29] {
        reversed_intersection[offset..offset + 2].copy_from_slice(&1_u16.to_be_bytes());
    }
    reversed_intersection[18] = b'-';
    nodes.raw(&reversed_intersection);

    let mut reversed_bcurve = [0_u8; 23];
    reversed_bcurve[1] = 134;
    reversed_bcurve[2..4].copy_from_slice(&19_u16.to_be_bytes());
    for offset in [8, 10, 12, 14, 16, 19, 21] {
        reversed_bcurve[offset..offset + 2].copy_from_slice(&1_u16.to_be_bytes());
    }
    reversed_bcurve[18] = b'-';
    nodes.raw(&reversed_bcurve);

    let stream = nodes.plain_nodes();
    let graph = Graph::parse(&stream, &ParasolidFixedLayout);
    let reversed_curves = BTreeSet::from([50_u32]);

    assert_eq!(
        super::curve_sense(&graph, &reversed_curves, 10),
        Some(Sense::Reversed)
    );
    assert_eq!(
        super::curve_sense(&graph, &reversed_curves, 11),
        Some(Sense::Forward)
    );
    assert_eq!(
        super::curve_sense(&graph, &reversed_curves, 12),
        Some(Sense::Reversed)
    );
    assert_eq!(
        super::curve_sense(&graph, &reversed_curves, 13),
        Some(Sense::Reversed)
    );
    assert_eq!(
        super::curve_sense(&graph, &reversed_curves, 14),
        Some(Sense::Forward)
    );
    assert_eq!(
        super::curve_sense(&graph, &reversed_curves, 19),
        Some(Sense::Reversed)
    );
    assert_eq!(
        super::curve_sense(&graph, &reversed_curves, 16),
        Some(Sense::Reversed)
    );
    assert_eq!(
        super::curve_sense(&graph, &reversed_curves, 20),
        Some(Sense::Reversed)
    );
    assert_eq!(
        super::curve_sense(&graph, &reversed_curves, 21),
        Some(Sense::Forward)
    );
    assert_eq!(
        super::curve_sense(&graph, &reversed_curves, 50),
        Some(Sense::Reversed)
    );
}
