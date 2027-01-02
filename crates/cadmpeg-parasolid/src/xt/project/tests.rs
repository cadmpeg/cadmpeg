// SPDX-License-Identifier: Apache-2.0
//! Unit tests for neutral XT IR projection.

use super::{
    bound_trim_range, canonical_trim_range, decoded_tolerance, off_chart_edge_range_with_budget,
    orient_edge_range_for_geometry_with_budget, orient_edge_range_with_budget,
    polyline_vertex_range, CurvePointCache, EdgeEnds, EdgeGeometryRange, EdgeRangeReading,
};
use crate::records::fields::NULL_REAL;
use crate::test_support::with_decode_context;
use crate::xt::carrier::geometry_work::GeometryWorkBudget;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::{CurveId, EdgeId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::PositiveLength;

const LINEAR: PositiveLength = PositiveLength::new(1.0e-6).expect("a positive length");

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
fn snap_pcurve_use_range_bounds_allowance_by_domain_width() {
    let geometry = cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs {
        nurbs: cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
            1,
            vec![10_000.0, 10_000.0, 10_001.0, 10_001.0],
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
        super::snap_pcurve_use_range(&geometry, [9_999.99, 10_001.0]),
        None
    );
    assert_eq!(
        super::snap_pcurve_use_range(&geometry, [9_999.999_5, 10_001.0]),
        None
    );
    assert_eq!(
        super::snap_pcurve_use_range(&geometry, [9_999.999_999_5, 10_001.0]),
        Some([10_000.0, 10_001.0])
    );
}

#[test]
fn classify_body_kinds_treats_doubly_periodic_nurbs_whole_face_as_solid() {
    use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
    use cadmpeg_ir::ids::{BodyId, FaceId, RegionId, ShellId, SurfaceId};
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::topology::{Body, BodyKind, Face, FaceLoops, Region, Sense, Shell};

    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let surface_id = SurfaceId::mint("t:s0:surface#0").unwrap();
    let body_id = BodyId::mint("t:s0:body#1").unwrap();
    let region_id = RegionId::mint("t:s0:region#1").unwrap();
    let shell_id = ShellId::mint("t:s0:shell#1").unwrap();
    let face_id = FaceId::mint("t:s0:face#1").unwrap();

    let poles: Vec<Vec<Point3>> = (0..4)
        .map(|u| {
            (0..4)
                .map(|v| {
                    let a = f64::from(u) * std::f64::consts::FRAC_PI_2;
                    let b = f64::from(v) * std::f64::consts::FRAC_PI_2;
                    Point3::new(
                        (2.0 + b.cos()) * a.cos(),
                        (2.0 + b.cos()) * a.sin(),
                        b.sin(),
                    )
                })
                .collect()
        })
        .collect();
    let knots = vec![-0.25, 0.0, 0.25, 0.5, 0.75, 1.0];
    let nurbs = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(1, knots.clone(), true),
        NurbsSurfaceAxis::new(1, knots, true),
        NurbsSurfaceLanes::new(poles, None),
        false,
    )
    .expect("doubly periodic nurbs");
    ir.geometry.surfaces.push(Surface::new(
        surface_id.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)),
    ));
    ir.geometry
        .bodies
        .push(Body::new(body_id.clone(), BodyKind::Sheet));
    ir.geometry.regions.push(Region::new(
        region_id.clone(),
        body_id,
        vec![shell_id.clone()],
    ));
    ir.geometry
        .shells
        .push(Shell::new(shell_id.clone(), region_id));
    ir.geometry.faces.push(Face::new(
        face_id,
        shell_id,
        surface_id,
        Sense::Forward,
        FaceLoops::unspecified(Vec::new()),
    ));

    super::classify_body_kinds(&mut ir);
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Solid);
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
        super::extend_linear_pcurve_domains(&mut ir, &pcurves, &trim_ranges)
            .unwrap()
            .0
            .len(),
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
        .map(cadmpeg_ir::scalar::FinitePoint2::get)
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
        super::extend_linear_pcurve_domains(&mut ir, &pcurves, &near)
            .unwrap()
            .0
            .len(),
        0
    );
    let (mut rational, id) =
        model_with_pcurve(vec![0.0, 0.0, 1.0, 1.0], points, Some(vec![1.0, 2.0]));
    let pcurves = std::collections::BTreeMap::from([(7, id)]);
    let far = std::collections::BTreeMap::from([(7, [-1.0, 1.0])]);
    assert_eq!(
        super::extend_linear_pcurve_domains(&mut rational, &pcurves, &far)
            .unwrap()
            .0
            .len(),
        0
    );
}

#[test]
fn extending_a_shared_linear_pcurve_records_original_domain_for_untrimmed_use() {
    use cadmpeg_ir::math::Point2;
    let (mut ir, id) = model_with_pcurve(
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)],
        None,
    );
    let pcurves = std::collections::BTreeMap::from([(7, id.clone()), (8, id.clone())]);
    let trim_ranges = std::collections::BTreeMap::from([(7, [-0.2, 1.0])]);
    let (extended, originals) =
        super::extend_linear_pcurve_domains(&mut ir, &pcurves, &trim_ranges).unwrap();
    assert_eq!(extended.len(), 1);
    assert_eq!(originals.get(&id).copied(), Some([0.0, 1.0]));
}

fn model_with_cylinder_and_pcurve(
    degree: u32,
    knots: Vec<f64>,
    points: Vec<cadmpeg_ir::math::Point2>,
    weights: Option<Vec<f64>>,
) -> (
    cadmpeg_ir::document::CadIr,
    cadmpeg_ir::ids::SurfaceId,
    cadmpeg_ir::ids::PcurveId,
) {
    use cadmpeg_ir::geometry::analytic::CylinderSurface;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let surface_id =
        cadmpeg_ir::ids::SurfaceId::mint("test:model:surf#cyl").expect("identity grammar");
    ir.geometry.surfaces.push(Surface::new(
        surface_id.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
                cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
                1.5,
            )
            .expect("unit cylinder"),
        )),
    ));
    let pcurve_id =
        cadmpeg_ir::ids::PcurveId::mint("test:model:pcurve#closed").expect("identity grammar");
    ir.geometry
        .pcurves
        .push(cadmpeg_ir::geometry::pcurve::Pcurve {
            id: pcurve_id.clone(),
            geometry: cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs {
                nurbs: cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
                    degree, knots, points, weights, false,
                )
                .expect("valid pcurve"),
            },
            metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::default(),
        });
    (ir, surface_id, pcurve_id)
}

#[test]
fn a_closed_non_periodic_degree_two_pcurve_concatenates_across_a_cylinder_seam() {
    use cadmpeg_ir::math::Point2;
    let tau = std::f64::consts::TAU;
    let base_points = vec![
        Point2::new(tau, 1.0),
        Point2::new(0.75 * tau, 1.2),
        Point2::new(0.5 * tau, 1.0),
        Point2::new(0.25 * tau, 0.8),
        Point2::new(0.0, 1.0),
    ];
    let base_knots = vec![0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0];
    let (mut ir, surface_id, pcurve_id) =
        model_with_cylinder_and_pcurve(2, base_knots.clone(), base_points.clone(), None);
    let pcurves = std::collections::BTreeMap::from([(7, pcurve_id.clone())]);
    let supports = std::collections::BTreeMap::from([(7, surface_id)]);
    let trim_ranges = std::collections::BTreeMap::from([(7, [0.6, 1.4])]);
    let (extended, originals) =
        super::extend_closed_pcurve_domains(&mut ir, &pcurves, &supports, &trim_ranges);
    assert_eq!(extended.len(), 1);
    assert!(originals.is_empty());
    let cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs { nurbs } =
        &ir.geometry.pcurves[0].geometry
    else {
        panic!("the extension keeps the NURBS family");
    };
    assert_eq!(nurbs.degree(), 2);
    assert!(!nurbs.periodic());
    assert_eq!(
        nurbs.knots().as_slice(),
        [0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.5, 1.5, 2.0, 2.0, 2.0]
    );
    let original_geometry = cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs {
        nurbs: cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
            2,
            base_knots,
            base_points,
            None,
            false,
        )
        .expect("original"),
    };
    with_decode_context(|ctx| {
        let at_wrap =
            cadmpeg_ir::eval::pcurve_point_and_tangent(ctx, &ir.geometry.pcurves[0].geometry, 1.4)
                .point
                .expect("evaluates cleanly across seam")
                .get();
        let at_base = cadmpeg_ir::eval::pcurve_point_and_tangent(ctx, &original_geometry, 0.4)
            .point
            .expect("base eval")
            .get();
        assert!((at_wrap.u - (at_base.u - tau)).abs() < 1.0e-12);
        assert!((at_wrap.v - at_base.v).abs() < 1.0e-12);
    });
    assert_eq!(
        super::snap_pcurve_use_range(&ir.geometry.pcurves[0].geometry, [0.6, 1.4]),
        Some([0.6, 1.4])
    );
}

#[test]
fn a_closed_non_periodic_degree_one_pcurve_wraps_before_linear_extension() {
    use cadmpeg_ir::math::Point2;
    let tau = std::f64::consts::TAU;
    let base_points = vec![
        Point2::new(tau, 1.0),
        Point2::new(0.5 * tau, 1.25),
        Point2::new(0.0, 1.0),
    ];
    let base_knots = vec![0.0, 0.0, 0.5, 1.0, 1.0];
    let (mut ir, surface_id, pcurve_id) =
        model_with_cylinder_and_pcurve(1, base_knots, base_points, None);
    let pcurves = std::collections::BTreeMap::from([(7, pcurve_id)]);
    let supports = std::collections::BTreeMap::from([(7, surface_id)]);
    let trim_ranges = std::collections::BTreeMap::from([(7, [0.5, 1.5])]);
    assert_eq!(
        super::extend_closed_pcurve_domains(&mut ir, &pcurves, &supports, &trim_ranges)
            .0
            .len(),
        1
    );
    assert_eq!(
        super::extend_linear_pcurve_domains(&mut ir, &pcurves, &trim_ranges)
            .unwrap()
            .0
            .len(),
        0
    );
    with_decode_context(|ctx| {
        let at_wrap =
            cadmpeg_ir::eval::pcurve_point_and_tangent(ctx, &ir.geometry.pcurves[0].geometry, 1.5)
                .point
                .expect("evaluates wrapped degree-1 point")
                .get();
        assert!((at_wrap.u - (-0.5 * tau)).abs() < 1.0e-12);
        assert!((at_wrap.v - 1.25).abs() < 1.0e-12);
    });
}

#[test]
fn an_open_or_weight_mismatched_pcurve_is_not_seam_concatenated() {
    use cadmpeg_ir::math::Point2;
    let tau = std::f64::consts::TAU;
    let (mut open_ir, surface_id, pcurve_id) = model_with_cylinder_and_pcurve(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        vec![
            Point2::new(tau, 1.0),
            Point2::new(0.5 * tau, 1.5),
            Point2::new(0.2, 1.0),
        ],
        None,
    );
    let pcurves = std::collections::BTreeMap::from([(7, pcurve_id)]);
    let supports = std::collections::BTreeMap::from([(7, surface_id)]);
    let trim_ranges = std::collections::BTreeMap::from([(7, [0.6, 1.4])]);
    assert_eq!(
        super::extend_closed_pcurve_domains(&mut open_ir, &pcurves, &supports, &trim_ranges)
            .0
            .len(),
        0
    );

    let (mut weight_ir, surface_id, pcurve_id) = model_with_cylinder_and_pcurve(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        vec![
            Point2::new(tau, 1.0),
            Point2::new(0.5 * tau, 1.5),
            Point2::new(0.0, 1.0),
        ],
        Some(vec![1.0, 1.0, 2.0]),
    );
    let pcurves = std::collections::BTreeMap::from([(7, pcurve_id)]);
    let supports = std::collections::BTreeMap::from([(7, surface_id)]);
    assert_eq!(
        super::extend_closed_pcurve_domains(&mut weight_ir, &pcurves, &supports, &trim_ranges)
            .0
            .len(),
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
    assert_eq!(decoded_tolerance(NULL_REAL), None);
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
        ir.geometry
            .bodies
            .push(Body::new(body.clone(), BodyKind::Solid));
        ir.geometry
            .regions
            .push(Region::new(region.clone(), body, vec![shell.clone()]));
        for face in faces {
            ir.geometry.faces.push(cadmpeg_ir::topology::Face::new(
                FaceId::try_from(face).expect("identity"),
                shell.clone(),
                "t:s0:surface#0".try_into().expect("identity"),
                cadmpeg_ir::topology::Sense::Forward,
                cadmpeg_ir::topology::FaceLoops::unspecified(Vec::new()),
            ));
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
                    ends: EdgeEnds::new(
                        [
                            (Point3::new(1.0, 0.0, 0.0), None),
                            (Point3::new(0.0, 0.0, 0.0), None),
                        ],
                        None,
                        None,
                        LINEAR,
                    ),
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
                ends: EdgeEnds::new([(vertex, None), (vertex, None)], None, None, LINEAR),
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
fn an_arc_range_rounded_below_zero_starts_at_zero() {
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
        let oriented = orient_edge_range_for_geometry_with_budget(
            &EdgeGeometryRange {
                geometry: &geometry,
                curve: &curve,
                range: [-1.0e-17, std::f64::consts::FRAC_PI_2],
                ends: EdgeEnds::new(
                    [
                        (Point3::new(6.0, 0.0, 0.0), None),
                        (Point3::new(0.0, 6.0, 0.0), None),
                    ],
                    None,
                    None,
                    LINEAR,
                ),
                procedural_curve: false,
            },
            &mut CurvePointCache::default(),
            &budget,
        )
        .expect("a circle evaluates");
        assert_eq!(oriented, Some(([0.0, std::f64::consts::FRAC_PI_2], false)));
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
fn a_closed_mesh_with_its_own_corners_for_each_triangle_is_a_solid() {
    let (vertices, triangles) = crate::test_support::mesh::tetrahedron();
    let corners: Vec<Point3> = triangles
        .iter()
        .flatten()
        .map(|&corner| vertices[usize::try_from(corner).expect("a corner index")])
        .collect();
    let split = (0..4).map(|triangle| [0, 1, 2].map(|corner| 3 * triangle + corner));
    let mut ir = crate::test_support::mesh::mesh_body(corners, split.collect());
    super::classify_body_kinds(&mut ir);
    assert_eq!(
        ir.geometry.bodies[0].kind,
        cadmpeg_ir::topology::BodyKind::Solid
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
        &EdgeEnds::new(
            [
                (Point3::new(2.5, 0.1, 0.0), None),
                (Point3::new(0.5, -0.1, 0.0), None),
            ],
            PositiveLength::new(0.2),
            None,
            LINEAR,
        ),
    )
    .expect("both vertices lie within the allowance");
    assert!((low - 0.5).abs() < 1e-12);
    assert!((high - 2.5).abs() < 1e-12);
    assert!(reversed);
    assert!(polyline_vertex_range(
        &chart,
        &EdgeEnds::new(
            [
                (Point3::new(0.5, 0.5, 0.0), None),
                (Point3::new(2.5, 0.0, 0.0), None),
            ],
            PositiveLength::new(0.2),
            None,
            LINEAR,
        ),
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
                    ends: EdgeEnds::new(
                        [(vertices[0], None), (vertices[1], None)],
                        None,
                        Some(0.01),
                        LINEAR,
                    ),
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

/// A straight range from the origin to 10 mm along X, whose end lies `miss`
/// beside the end vertex.
fn beside_end_vertex(miss: f64, vertex: Option<f64>, fit: Option<f64>) -> bool {
    let [start, end] = [Point3::new(0.0, 0.0, 0.0), Point3::new(10.0, 0.0, 0.0)];
    EdgeEnds::new([(start, None), (end, vertex)], None, fit, LINEAR)
        .orient([0.0, 10.0], [start, Point3::new(10.0, miss, 0.0)])
        .is_some()
}

#[test]
fn a_range_end_is_on_its_vertex_within_the_sum_of_part_10() {
    // 2^-44 of 10 mm is 5.7e-13 mm.
    assert!(beside_end_vertex(0.03 + 5.0e-13, Some(0.03), None));
    assert!(!beside_end_vertex(0.03 + 6.0e-13, Some(0.03), None));
    assert!(beside_end_vertex(0.049, Some(0.03), Some(0.02)));
    assert!(!beside_end_vertex(0.051, Some(0.03), Some(0.02)));
    assert!(beside_end_vertex(0.0099, None, None));
    assert!(!beside_end_vertex(0.0101, None, None));
}

#[test]
fn a_stated_direction_stands_where_both_directions_fit() {
    let edge = EdgeId::mint("test:model:edge#1").expect("identity grammar");
    let stated = EdgeEnds::new(
        [
            (Point3::new(0.1, 0.0, 0.0), Some(2.0)),
            (Point3::new(0.0, 0.0, 0.0), None),
        ],
        None,
        None,
        LINEAR,
    );
    let unstated = EdgeEnds {
        directed: false,
        ..stated
    };
    let range = [0.0, 0.1];
    let at = [Point3::new(0.0, 0.0, 0.0), Point3::new(0.1, 0.0, 0.0)];

    // (a) stated trim fits both ways with curve sense stated
    let (oriented, reverse_a) = stated.orient(range, at).expect("a fits");
    assert_eq!((oriented, reverse_a), (range, false));
    let super::OrientedRangeOutcome::Resolved(answer_a) =
        super::classify_oriented_range(oriented, reverse_a, EdgeRangeReading::Stated, true)
    else {
        panic!("a resolves");
    };
    assert_eq!(answer_a, super::EdgeRangeAnswer::Stated(range));
    assert!(answer_a.into_loss(0, edge.clone()).is_none());

    // (b) stated trim fits both ways without curve sense, closer direction wins
    let (oriented, reverse_b) = unstated.orient(range, at).expect("b fits reversed");
    assert_eq!((oriented, reverse_b), (range, true));
    let super::OrientedRangeOutcome::Resolved(answer_b) =
        super::classify_oriented_range(oriented, reverse_b, EdgeRangeReading::Stated, true)
    else {
        panic!("b resolves");
    };
    assert_eq!(answer_b, super::EdgeRangeAnswer::Stated(range));
    assert!(answer_b.into_loss(0, edge.clone()).is_none());

    let (oriented, reverse_b_fwd) = unstated
        .orient(range, [at[1], at[0]])
        .expect("b fits forward");
    assert_eq!((oriented, reverse_b_fwd), (range, false));

    // (c) stated trim fits both ways without curve sense, tie keeps FIN sense
    let middle = [Point3::new(0.05, 0.0, 0.0); 2];
    let (oriented, reverse_c) = unstated.orient(range, middle).expect("c ties");
    assert_eq!((oriented, reverse_c), (range, false));
    let super::OrientedRangeOutcome::Resolved(answer_c) =
        super::classify_oriented_range(oriented, reverse_c, EdgeRangeReading::Stated, true)
    else {
        panic!("c resolves");
    };
    assert_eq!(answer_c, super::EdgeRangeAnswer::Stated(range));
    assert!(answer_c.into_loss(0, edge.clone()).is_none());

    // (e2) untrimmed domain fits both ways without curve sense, reverse closer -> full domain
    let (oriented, reverse_e2) = unstated.orient(range, at).expect("e2 fits reversed");
    assert_eq!((oriented, reverse_e2), (range, true));
    let super::OrientedRangeOutcome::Resolved(answer_e2) =
        super::classify_oriented_range(oriented, reverse_e2, EdgeRangeReading::Domain, false)
    else {
        panic!("e2 resolves to full domain without running vertex search");
    };
    assert_eq!(answer_e2, super::EdgeRangeAnswer::Derived(range));
    assert!(answer_e2.into_loss(0, edge).is_none());
}

#[test]
fn no_curve_edge_charges_whenever_a_trim_is_stated() {
    use crate::xt::issue::XtLoss;

    let edge = EdgeId::mint("test:model:edge#2").expect("identity grammar");
    for (has_param_range, trim_node_stated, want_loss) in [
        (false, false, false),
        (true, false, true),
        (false, true, true),
        (true, true, true),
    ] {
        let answer = super::classify_no_curve(has_param_range, trim_node_stated);
        assert_eq!(
            answer,
            super::EdgeRangeAnswer::Absent(super::NoRangeReason::NoCurve {
                trim_stated: want_loss,
            })
        );
        let loss = answer.into_loss(3, edge.clone());
        if want_loss {
            let Some(XtLoss::EdgeIntervalCurveAbsent { stream, edge: got }) = loss else {
                panic!("expected EdgeIntervalCurveAbsent for ({has_param_range}, {trim_node_stated}), got {loss:?}");
            };
            assert_eq!(stream, 3);
            assert_eq!(got, edge);
        } else {
            assert!(
                loss.is_none(),
                "expected no loss for ({has_param_range}, {trim_node_stated}), got {loss:?}"
            );
        }
    }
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
                    ends: EdgeEnds::new(
                        [(vertices[0], None), (vertices[1], None)],
                        None,
                        Some(0.01),
                        LINEAR,
                    ),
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
        ir.geometry
            .surfaces
            .push(Surface::new(id.clone(), SurfaceGeometry::Solved(geometry)));
    }
    let domain = [knots[0], knots[knots.len() - 1]];
    let construction =
        ProceduralCurveId::mint("test:model:entity#intersection").expect("identity grammar");
    let carrier = CurveId::mint("test:model:entity#intersection-curve").expect("identity grammar");
    ir.geometry.curves.push(Curve::new(
        carrier.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(1, knots, chart, None, false)
                .expect("valid chart"),
        )),
    ));
    ir.geometry
        .add_procedural_curve(
            &carrier,
            ProceduralCurve::new(
                construction,
                ProceduralCurveDefinition::Intersection {
                    context: IntcurveSupportContext::try_new(
                        supports.map(|surface| IntcurveSupportSide {
                            surface: Some(surface),
                            ..IntcurveSupportSide::new()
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
        let procedural_curve_indices = ir
            .geometry
            .procedural_curves
            .iter()
            .enumerate()
            .map(|(index, procedural)| (procedural.id.clone(), index))
            .collect();
        let surface_indices = ir
            .geometry
            .surfaces
            .iter()
            .enumerate()
            .map(|(index, surface)| (surface.id.clone(), index))
            .collect();
        let read = |range: [f64; 2], vertices: [Point3; 2]| {
            off_chart_edge_range_with_budget(
                &ir,
                &EdgeGeometryRange {
                    geometry,
                    curve: &carrier,
                    range,
                    ends: EdgeEnds::new(
                        [(vertices[0], None), (vertices[1], None)],
                        None,
                        Some(0.01),
                        LINEAR,
                    ),
                    procedural_curve: true,
                },
                &procedural_curve_indices,
                &surface_indices,
                &mut CurvePointCache::default(),
                &budget,
            )
            .expect("a chart evaluates")
        };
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
    ir.geometry.surfaces.push(Surface::new(
        surface.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                radius,
            )
            .expect("valid cylinder"),
        )),
    ));
    let construction =
        ProceduralCurveId::mint("test:model:entity#surface-curve").expect("identity grammar");
    let carrier =
        CurveId::mint("test:model:entity#surface-curve-carrier").expect("identity grammar");
    ir.geometry.curves.push(Curve::new(
        carrier.clone(),
        CurveGeometry::Procedural {
            construction: construction.clone(),
            cache: None,
        },
    ));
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
                                    ..IntcurveSupportSide::new()
                                },
                                IntcurveSupportSide::new(),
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
        ir.geometry.surfaces.push(Surface::new(
            id.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    normal,
                    Vector3::new(0.0, 0.0, 1.0),
                )
                .expect("valid plane"),
            )),
        ));
        id
    };
    let first = plane("first-plane", Vector3::new(1.0, 0.0, 0.0));
    let second = plane("second-plane", Vector3::new(0.0, 1.0, 0.0));
    let spine = CurveId::mint("test:model:entity#spine").expect("identity grammar");
    ir.geometry.curves.push(Curve::new(
        spine.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Line(
            LineCurve::try_new(
                Point3::new(spine_offset, spine_offset, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            )
            .expect("valid line"),
        )),
    ));
    let blend = SurfaceId::mint("test:model:entity#blend").expect("identity grammar");
    let blend_construction = ProceduralSurfaceId::mint("test:model:entity#blend-construction")
        .expect("identity grammar");
    ir.geometry.surfaces.push(Surface::new(
        blend.clone(),
        SurfaceGeometry::Procedural {
            construction: blend_construction.clone(),
            cache: None,
        },
    ));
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
    ir.geometry.curves.push(Curve::new(
        carrier.clone(),
        CurveGeometry::Procedural {
            construction: construction.clone(),
            cache: None,
        },
    ));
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
                                    ..IntcurveSupportSide::new()
                                },
                                IntcurveSupportSide::new(),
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
fn parallel_vertex_range_nurbs_matches_serial() {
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
        jobs.push(EdgeEnds::new(
            endpoints.map(|point| (point, None)),
            None,
            None,
            LINEAR,
        ));
    }

    let run = |workers: usize| {
        with_decode_context(|ctx| {
            let (results, trace) = ctx.record_trace(|| {
                let prefix = if workers > 1 {
                    ctx.fork_prefix(workers, &jobs, |fork_ctx, ends| {
                        let idx = jobs
                            .iter()
                            .position(|job| job.positions == ends.positions)
                            .unwrap();
                        super::vertex_range_nurbs(fork_ctx, &curves[idx], ends).ok()
                    })
                } else {
                    Vec::new()
                };
                let mut results = Vec::with_capacity(jobs.len());
                for (idx, ends) in jobs.iter().enumerate() {
                    let res = if let Some(&cached) = prefix.get(idx) {
                        cached
                    } else {
                        super::vertex_range_nurbs(ctx, &curves[idx], ends)
                            .expect("vertex_range_nurbs succeeds")
                    };
                    results.push(res);
                }
                results
            });
            (
                results,
                (trace.additive_charges(), trace.retained_bytes_estimate()),
            )
        })
    };

    let (serial_results, serial_state) = run(1);
    let (par_results, par_state) = run(4);
    assert_eq!(par_results, serial_results);
    assert_eq!(par_state, serial_state);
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
    nodes
        .circle(10, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 1.0)
        .sense(true)
        .circle(11, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 1.0)
        .sense(false)
        .trimmed_curve(20, 11, trim_pts, trim_params)
        .sense(true)
        .trimmed_curve(21, 11, trim_pts, trim_params)
        .sense(false)
        .trimmed_curve(22, 10, trim_pts, trim_params)
        .sense(true)
        .trimmed_curve(23, 10, trim_pts, trim_params)
        .sense(false)
        .trimmed_curve(30, 10, trim_pts, trim_params)
        .sense(false)
        .trimmed_curve(31, 30, trim_pts, trim_params)
        .sense(false)
        .trimmed_curve(32, 31, trim_pts, trim_params)
        .sense(true)
        .trimmed_curve(40, 11, trim_pts, trim_params)
        .sense(false)
        .trimmed_curve(41, 40, trim_pts, trim_params)
        .sense(false)
        .trimmed_curve(42, 41, trim_pts, trim_params)
        .sense(true)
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
        .trimmed_curve(10, 10, trim_pts, [0.0, 1.0])
        .sense(false)
        .trimmed_curve(20, 21, trim_pts, [0.0, 1.0])
        .sense(true)
        .trimmed_curve(21, 20, trim_pts, [0.0, 1.0])
        .sense(false)
        .trimmed_curve(30, 999, trim_pts, [0.0, 1.0])
        .sense(false)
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
        .trimmed_curve(20, 50, [[0.0; 3], [1.0, 0.0, 0.0]], [0.0, 1.0])
        .sense(true)
        .trimmed_curve(21, 50, [[0.0; 3], [1.0, 0.0, 0.0]], [0.0, 1.0])
        .sense(false);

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

#[test]
fn a_closed_face_with_unread_loops_does_not_close_its_body() {
    use cadmpeg_ir::topology::{BodyKind, FaceLoops};

    let (vertices, triangles) = crate::test_support::mesh::tetrahedron();
    let mut ir = crate::test_support::mesh::mesh_body(vertices, triangles);
    ir.geometry.surfaces[0].geometry =
        SurfaceGeometry::Solved(cadmpeg_test_support::model::z_sphere(2.0));
    super::classify_body_kinds(&mut ir);
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Solid);
    ir.geometry.faces[0].loops = FaceLoops::PartialUnspecified { loops: Vec::new() };
    super::classify_body_kinds(&mut ir);
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Sheet);
}

/// The active domain runs from knot `degree` to knot `poles`, not from the
/// first knot to the last.
#[test]
fn a_pcurve_trim_range_ends_at_the_active_domain() {
    use cadmpeg_ir::math::Point2;
    let (ir, _) = model_with_pcurve(
        vec![0.0, 1.0, 2.0, 3.0, 4.0],
        vec![
            Point2::new(1.0, 2.0),
            Point2::new(2.0, 2.0),
            Point2::new(2.0, 4.0),
        ],
        None,
    );
    let geometry = &ir.geometry.pcurves[0].geometry;
    assert_eq!(
        super::canonical_pcurve_trim_range(geometry, [0.999_999_99, 3.000_000_01]),
        [1.0, 3.0]
    );
}
