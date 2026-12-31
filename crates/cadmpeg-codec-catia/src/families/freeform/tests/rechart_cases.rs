// SPDX-License-Identifier: Apache-2.0
//! rechart cases tests.

use super::{
    foreign_plane_chart_sites, pcurve_lift_reaches_endpoints, solve_planar_chart_rechart,
    with_admission, AnnotationBuilder, CadIr, ConsolidatedCarrierChart, PcurveGeometry, Point2,
    Point3, SolvedSurfaceGeometry, SurfaceGeometry, Vector3,
};
use crate::test_support::test_geometry::{cone_surface, line_pcurve, plane};

#[test]
fn planar_rechart_recovers_a_foreign_consolidated_chart() {
    let angle = 0.7;
    let shift = [12.5, -4.25];
    let (target, stored, loci) = foreign_plane_chart_sites(angle, shift);
    let chart = solve_planar_chart_rechart(&stored, &loci, &target)
        .expect("an isometric stored chart recharts onto the target plane");
    for (site, locus) in stored.iter().zip(&loci) {
        let [u, v] = chart.point(*site);
        let lifted = cadmpeg_ir::eval::decode::surface_point(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &target,
            u,
            v,
        )
        .expect("plane evaluates");
        assert!(
            (lifted.x - locus.x)
                .hypot(lifted.y - locus.y)
                .hypot(lifted.z - locus.z)
                < 1.0e-9,
            "recharted site must lift onto its definition locus"
        );
    }
    let naive = ConsolidatedCarrierChart::Identity;
    let [u, v] = naive.point(stored[0]);
    let lifted = cadmpeg_ir::eval::decode::surface_point(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        &target,
        u,
        v,
    )
    .expect("plane evaluates");
    assert!(
        (lifted.x - loci[0].x)
            .hypot(lifted.y - loci[0].y)
            .hypot(lifted.z - loci[0].z)
            > 1.0,
        "the unrecharted stored chart must not be mistaken for the target chart"
    );
    let derivative = chart.derivative([1.0, 0.0]).expect("a linear chart");
    assert!(
        (derivative[0].hypot(derivative[1]) - 1.0).abs() < 1.0e-12,
        "an isometry preserves derivative magnitude"
    );
}

#[test]
fn planar_rechart_declines_a_chart_that_is_not_an_isometry() {
    let (target, stored, loci) = foreign_plane_chart_sites(0.4, [1.0, 2.0]);
    let scaled = stored
        .iter()
        .map(|[u, v]| [*u * 1.5, *v])
        .collect::<Vec<_>>();
    assert!(solve_planar_chart_rechart(&scaled, &loci, &target).is_none());
    let lifted_loci = loci
        .iter()
        .map(|locus| Point3::new(locus.x + 4.0, locus.y, locus.z))
        .collect::<Vec<_>>();
    assert!(solve_planar_chart_rechart(&stored, &lifted_loci, &target).is_none());
    assert!(solve_planar_chart_rechart(
        &stored,
        &loci,
        &SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None })
    )
    .is_none());
    assert!(solve_planar_chart_rechart(&stored[..2], &loci[..2], &target).is_none());
    let collinear_sites = [[0.0, 0.0], [1.0, 1.0], [2.0, 2.0]];
    let collinear_loci = collinear_sites
        .iter()
        .map(|[u, v]| {
            cadmpeg_ir::eval::decode::surface_point(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                &target,
                *u,
                *v,
            )
            .expect("plane")
            .get()
        })
        .collect::<Vec<_>>();
    assert!(solve_planar_chart_rechart(&collinear_sites, &collinear_loci, &target).is_none());
}

#[test]
fn endpoint_lift_witness_refuses_a_pcurve_from_a_foreign_chart() {
    let (target, stored, loci) = foreign_plane_chart_sites(0.9, [-6.0, 3.5]);
    let endpoints = [*loci.first().expect("sites"), *loci.last().expect("sites")];
    let range = [0.0, 1.0];
    let line_through = |first: [f64; 2], last: [f64; 2]| PcurveGeometry::Nurbs {
        nurbs: cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
            1,
            vec![range[0], range[0], range[1], range[1]],
            vec![
                Point2::new(first[0], first[1]),
                Point2::new(last[0], last[1]),
            ],
            None,
            false,
        )
        .expect("valid endpoint witness pcurve"),
    };
    let chart = solve_planar_chart_rechart(&stored, &loci, &target).expect("isometry");
    let first = *stored.first().expect("sites");
    let last = *stored.last().expect("sites");
    let recharted = line_through(chart.point(first), chart.point(last));
    assert!(
        crate::test_support::with_service_context(|ctx| pcurve_lift_reaches_endpoints(
            ctx,
            &recharted,
            target.solved().expect("solved carrier"),
            range,
            endpoints,
            cadmpeg_ir::units::COINCIDENCE_TOLERANCE
        ))
        .expect("evaluator allocation succeeds"),
        "the recharted pcurve lifts onto the edge's vertex positions"
    );
    let naive = line_through(first, last);
    assert!(
        !crate::test_support::with_service_context(|ctx| pcurve_lift_reaches_endpoints(
            ctx,
            &naive,
            target.solved().expect("solved carrier"),
            range,
            endpoints,
            cadmpeg_ir::units::COINCIDENCE_TOLERANCE
        ))
        .expect("evaluator allocation succeeds"),
        "a pcurve stored in a foreign chart has no witness on this carrier"
    );
    assert!(
        crate::test_support::with_service_context(|ctx| pcurve_lift_reaches_endpoints(
            ctx,
            &recharted,
            target.solved().expect("solved carrier"),
            range,
            [endpoints[1], endpoints[0]],
            cadmpeg_ir::units::COINCIDENCE_TOLERANCE
        ))
        .expect("evaluator allocation succeeds")
    );
    assert!(
        !crate::test_support::with_service_context(|ctx| pcurve_lift_reaches_endpoints(
            ctx,
            &naive,
            &SolvedSurfaceGeometry::Unknown { record: None },
            range,
            endpoints,
            cadmpeg_ir::units::COINCIDENCE_TOLERANCE
        ))
        .expect("evaluator allocation succeeds")
    );
}

#[test]
fn a_revolution_frame_admitted_when_read_converts_to_a_torus_without_a_second_axis_test() {
    let (a, b) = (std::f64::consts::FRAC_1_SQRT_2, 1.0 / 3.0_f64.sqrt());
    let deviation = 0.9e-12;
    let axis = [b, b, b];
    let direction_y = [a, -a, 0.0];
    let direction_x = [
        -a * b + deviation,
        -a * b + deviation,
        2.0 * a * b + deviation,
    ];
    let normal_meets_axis =
        direction_x[0] * axis[0] + direction_x[1] * axis[1] + direction_x[2] * axis[2];
    assert!(normal_meets_axis > 1.0e-12 && normal_meets_axis < 2.0e-12);

    let mut bytes = crate::test_support::test_b2::b2_resolved_revolution_stream();
    let frame_start = bytes.len() - 0xae + 3;
    let frame = [[0.0; 3], direction_x, direction_y, axis].concat();
    for (index, value) in frame.into_iter().enumerate() {
        let at = frame_start + 8 * index;
        bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
    }
    let records = crate::wire::records::consolidated_records(&bytes);
    let resolved =
        { crate::families::b2::records::b2_resolved_revolutions_from_records(&bytes, &records) };
    assert_eq!(resolved.len(), 1);

    let bindings = with_admission(|admission| {
        super::super::append_consolidated_revolutions(
            &mut CadIr::empty(),
            &mut AnnotationBuilder::<()>::default(),
            &resolved,
            admission,
        )
    })
    .expect("append consolidated revolutions");
    let [binding] = bindings.as_slice() else {
        panic!("the admitted revolution converts to one torus");
    };
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus)) = &binding.geometry else {
        panic!("the conversion is a torus");
    };
    assert!((torus.major_radius().get() - 4.0).abs() <= 1.0e-9);
    assert_eq!(torus.minor_radius().get(), 3.0);
}

#[test]
fn a_revolved_circle_centered_on_the_axis_is_a_sphere() {
    let mut bytes = crate::test_support::test_b2::b2_resolved_revolution_stream();
    bytes[8..16].copy_from_slice(&2.0_f64.to_le_bytes());
    let records = crate::wire::records::consolidated_records(&bytes);
    let resolved =
        crate::families::b2::records::b2_resolved_revolutions_from_records(&bytes, &records);
    assert_eq!(resolved.len(), 1);
    let bindings = with_admission(|admission| {
        super::super::append_consolidated_revolutions(
            &mut CadIr::empty(),
            &mut AnnotationBuilder::<()>::default(),
            &resolved,
            admission,
        )
    })
    .expect("append consolidated revolutions");
    let [binding] = bindings.as_slice() else {
        panic!("the admitted revolution converts to one sphere");
    };
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere)) = &binding.geometry else {
        panic!("the revolution is a sphere");
    };
    assert_eq!(sphere.radius().get(), 3.0);
}

#[test]
fn a_torus_reference_tilted_off_the_axis_by_rounding_keeps_the_perpendicularity_refusal() {
    let deviation = 4.9e-13;
    let convert = |axis_z: f64| {
        let mut bytes = crate::test_support::test_b2::b2_resolved_revolution_stream();
        let frame_start = bytes.len() - 0xae + 3;
        let frame = [
            [0.0, 0.0, 1.0e5],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, axis_z],
        ]
        .concat();
        for (index, value) in frame.into_iter().enumerate() {
            let at = frame_start + 8 * index;
            bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
        }
        let records = crate::wire::records::consolidated_records(&bytes);
        let resolved =
            crate::families::b2::records::b2_resolved_revolutions_from_records(&bytes, &records);
        assert_eq!(resolved.len(), 1);
        with_admission(|admission| {
            super::super::append_consolidated_revolutions(
                &mut CadIr::empty(),
                &mut AnnotationBuilder::<()>::default(),
                &resolved,
                admission,
            )
        })
        .expect("append consolidated revolutions")
    };
    assert!(convert(1.0 + deviation).is_empty());
    let bindings = convert(1.0);
    let [binding] = bindings.as_slice() else {
        panic!("the exact unit axis converts to one torus");
    };
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus)) = &binding.geometry else {
        panic!("the conversion is a torus");
    };
    assert_eq!(torus.major_radius().get(), 4.0);
}

#[test]
fn large_planar_sites_recover_the_identity_chart() {
    let target = plane(
        Point3::new(0., 0., 0.),
        Vector3::new(0., 0., 1.),
        Vector3::new(1., 0., 0.),
    );
    for (a, origin) in [(1., 0.), (1e200, 0.), (1., 1e10)] {
        let sites = [
            [origin + a, origin],
            [origin, origin + a],
            [origin - a, origin],
            [origin, origin - a],
        ];
        let loci = sites.map(|p| Point3::new(p[0], p[1], 0.));
        let chart = solve_planar_chart_rechart(&sites, &loci, &target)
            .expect("planar chart for the four sites");
        for point in sites {
            assert_eq!(chart.point(point), point);
        }
    }
}

/// A unit-radius cone about +Z whose cross-section radius overflows at
/// v = 1e308, and the pcurve from its overflowing section at t = 0 to
/// its unit circle at t = 1.
fn overflowing_cone_lift() -> (SurfaceGeometry, PcurveGeometry) {
    (
        cone_surface(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
            1.0,
            1.5,
        ),
        line_pcurve(Point2::new(0.0, 1.0e308), Point2::new(0.0, -1.0e308)),
    )
}

fn lift_reaches((cone, pcurve): (SurfaceGeometry, PcurveGeometry), endpoints: [Point3; 2]) -> bool {
    crate::test_support::with_service_context(|ctx| {
        pcurve_lift_reaches_endpoints(
            ctx,
            &pcurve,
            cone.solved().expect("solved carrier"),
            [0.0, 1.0],
            endpoints,
            cadmpeg_ir::units::COINCIDENCE_TOLERANCE,
        )
    })
    .expect("evaluator allocation succeeds")
}

#[test]
fn a_pcurve_lift_with_an_overflowing_end_is_measured_at_its_finite_end() {
    assert!(lift_reaches(
        overflowing_cone_lift(),
        [Point3::new(5.0, 5.0, 5.0), Point3::new(1.0, 0.0, 0.0)]
    ));
}

fn placed_overflowing_cone_lift() -> (SurfaceGeometry, PcurveGeometry) {
    let (cone, pcurve) = overflowing_cone_lift();
    let SurfaceGeometry::Solved(cone) = cone else {
        panic!("the cone fixture is solved");
    };
    (
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Transformed(
            cadmpeg_ir::geometry::PlacedSurface::try_new(
                Box::new(cone),
                cadmpeg_ir::transform::Transform::identity(),
            )
            .expect("valid PlacedSurface fixture"),
        )),
        pcurve,
    )
}

#[test]
fn a_pcurve_lift_with_an_overflowing_placed_end_is_measured_at_its_finite_end() {
    assert!(lift_reaches(
        placed_overflowing_cone_lift(),
        [Point3::new(5.0, 5.0, 5.0), Point3::new(1.0, 0.0, 0.0)]
    ));
}

#[test]
fn standard_carrier_endpoints_refuse_caller_depth() {
    let (cone, pcurve) = overflowing_cone_lift();
    crate::test_support::with_depth_limit(0, |ctx| {
        let error = super::super::standard_carrier_endpoint_loci(ctx, &pcurve, &cone, [0.0, 1.0])
            .expect_err("carrier evaluation exceeds caller depth");
        let cadmpeg_core::CodecError::ResourceLimit(limit) = error else {
            panic!("resource refusal required")
        };
        assert_eq!(
            limit.dimension,
            cadmpeg_core::decode::ResourceDimension::RecursionDepth
        );
        assert_eq!(ctx.resource_refusal(), Some(limit));
    });
}

#[test]
fn planar_rechart_accepts_either_motion_for_sites_on_one_line() {
    let (target, _, _) = foreign_plane_chart_sites(0.4, [1.0, 2.0]);
    let sites = [[0.0, 0.0], [1.0, 1.0], [2.0, 2.0]];
    let loci = sites.map(|[u, v]| {
        cadmpeg_ir::eval::decode::surface_point(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &target,
            u,
            v,
        )
        .expect("plane")
        .get()
    });
    let along = std::iter::once([1.0, 1.0]);
    let chart = crate::test_support::with_service_context(|ctx| {
        super::super::solve_planar_chart_rechart(ctx, &sites, &along, &loci, &target)
    })
    .expect("solve planar chart rechart")
    .expect("a chart");
    for (site, image) in sites.into_iter().zip(sites) {
        let mapped = chart.point(site);
        assert!((mapped[0] - image[0]).hypot(mapped[1] - image[1]) < 1.0e-9);
    }
}
