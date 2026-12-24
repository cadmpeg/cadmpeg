// SPDX-License-Identifier: Apache-2.0
//! Sphere chart and circular edge image tests.

use std::f64::consts::{FRAC_PI_2, FRAC_PI_3, FRAC_PI_4, PI, TAU};

use cadmpeg_ir::eval::arc_chart::ArcChart;
use cadmpeg_ir::geometry::analytic::{CircleCurve, SphereSurface};
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::{Point3, Vector3};

use super::{better_frame, circle_image, circle_point, edge_circle_image, ChartCost, CircleImage};
use crate::families::standard::decode::lifted_standard_support_parameters;
use crate::nurbs::LaneRefusals;
use crate::test_support::with_service_context;

const CENTER: Point3 = Point3 {
    x: 3.0,
    y: -2.0,
    z: 7.0,
};
const RADIUS: f64 = 5.0;
const EXACT_MM: f64 = 1.0e-9;
const SECTION_MM: f64 = 1.0e-6;
const STATIONS: [f64; 9] = [0.0, 0.125, 0.25, 0.375, 0.5, 0.625, 0.75, 0.875, 1.0];

fn sphere() -> SphereSurface {
    SphereSurface::try_new(
        CENTER,
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        RADIUS,
    )
    .expect("valid sphere")
}

fn surface() -> SurfaceGeometry {
    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere()))
}

/// Section of the sphere by the plane at `offset` along `axis`.
fn section(axis: Vector3, offset: f64) -> CircleCurve {
    let axis = axis.unit().expect("nonzero axis");
    CircleCurve::try_new(
        CENTER.translated(axis, offset),
        axis,
        cadmpeg_ir::geometry::derive_reference_direction(axis),
        (RADIUS * RADIUS - offset * offset).sqrt(),
    )
    .expect("valid section")
}

fn image(circle: &CircleCurve, arc: [f64; 2]) -> Option<CircleImage> {
    with_service_context(|ctx| circle_image(ctx, &surface(), circle, arc, &mut LaneRefusals::new()))
        .expect("image within the work budget")
}

fn lifted(image: &CircleImage) -> [Point3; 9] {
    with_service_context(|ctx| {
        lifted_standard_support_parameters(
            ctx,
            &surface(),
            &ArcChart::default(),
            &image.geometry,
            STATIONS,
        )
    })
    .expect("lift within the work budget")
    .map(|point| point.expect("finite lift"))
}

fn assert_follows(circle: &CircleCurve, arc: [f64; 2], image: &CircleImage, tolerance: f64) {
    for (fraction, point) in STATIONS.into_iter().zip(lifted(image)) {
        let expected = circle_point(circle, arc[0] + (arc[1] - arc[0]) * fraction);
        assert!(
            point.distance(expected) <= tolerance,
            "station {fraction} misses by {}",
            point.distance(expected)
        );
    }
}

#[test]
fn parallel_keeps_its_latitude_over_the_long_arc() {
    let circle = section(Vector3::new(0.0, 0.0, -1.0), 3.0);
    let arc = [0.5, 0.5 + 1.5 * PI];
    let image = image(&circle, arc).expect("parallel image");
    let PcurveGeometry::Line(line) = &image.geometry else {
        panic!("a parallel maps to a line");
    };
    assert_eq!(line.direction().as_raw().v, 0.0);
    assert!((line.direction().as_raw().u + 1.5 * PI).abs() < EXACT_MM);
    assert_follows(&circle, arc, &image, EXACT_MM);
}

#[test]
fn meridian_ends_at_the_pole_with_its_own_azimuth() {
    let circle = section(Vector3::new(1.0, -1.0, 0.0), 0.0);
    let pole = CENTER.translated(Vector3::new(0.0, 0.0, 1.0), RADIUS);
    let angle = (0..4)
        .map(|quarter| f64::from(quarter) * FRAC_PI_2)
        .find(|&angle| circle_point(&circle, angle).distance(pole) < EXACT_MM)
        .expect("the section meets the pole at a quarter turn");
    for arc in [[angle, angle + 1.0], [angle - 1.0, angle]] {
        let image = image(&circle, arc).expect("meridian image");
        let PcurveGeometry::Line(line) = &image.geometry else {
            panic!("a meridian maps to a line");
        };
        assert_eq!(line.direction().as_raw().u, 0.0);
        assert_follows(&circle, arc, &image, EXACT_MM);
    }
}

#[test]
fn arc_over_the_pole_has_no_image() {
    let circle = section(Vector3::new(1.0, 0.0, 0.0), 0.0);
    let pole = CENTER.translated(Vector3::new(0.0, 0.0, 1.0), RADIUS);
    let angle = (0..4)
        .map(|quarter| f64::from(quarter) * FRAC_PI_2)
        .find(|&angle| circle_point(&circle, angle).distance(pole) < EXACT_MM)
        .expect("the section meets the pole at a quarter turn");
    assert!(image(&circle, [angle - 0.4, angle + 0.7]).is_none());
}

#[test]
fn tilted_great_circle_maps_to_its_locus_on_the_directed_arc() {
    let circle = section(Vector3::new(0.3, -0.5, 0.8), 0.0);
    for arc in [
        [0.2, 0.2 + FRAC_PI_3],
        [1.1, 1.1 - FRAC_PI_4],
        [0.4, 0.4 + 1.25 * PI],
        [0.0, TAU],
    ] {
        let image = image(&circle, arc).expect("great-circle image");
        assert!(matches!(
            image.geometry,
            PcurveGeometry::SphericalGreatCircle(_)
        ));
        assert!(image.fit_tolerance.is_none());
        let points = lifted(&image);
        assert!(points[0].distance(circle_point(&circle, arc[0])) < EXACT_MM);
        assert!(points[8].distance(circle_point(&circle, arc[1])) < EXACT_MM);
        let reference = *circle.frame().reference().as_raw();
        let binormal = *circle.frame().binormal().as_raw();
        let normal = *circle.frame().axis().as_raw();
        let mut last = -EXACT_MM;
        for point in &points[..8] {
            let offset = point.vector_from(CENTER);
            assert!(offset.dot(normal).abs() < EXACT_MM);
            let angle = offset.dot(binormal).atan2(offset.dot(reference));
            let progress =
                ((angle - arc[0]) * (arc[1] - arc[0]).signum() + EXACT_MM).rem_euclid(TAU);
            assert!(progress > last && progress < (arc[1] - arc[0]).abs() + SECTION_MM);
            last = progress;
        }
    }
}

#[test]
fn chord_through_the_ascending_node_is_not_a_straight_image() {
    let circle = section(Vector3::new(0.0, -1.0, 1.0), 0.0);
    let node = (0..4)
        .map(|quarter| f64::from(quarter) * FRAC_PI_2)
        .find(|&angle| (circle_point(&circle, angle).z - CENTER.z).abs() < EXACT_MM)
        .expect("the section meets the equator at a quarter turn");
    let image = image(&circle, [node - 1.0, node + 1.0]).expect("great-circle image");
    assert!(matches!(
        image.geometry,
        PcurveGeometry::SphericalGreatCircle(_)
    ));
}

#[test]
fn tilted_small_circle_interpolates_the_arc_at_equal_angles() {
    let circle = section(Vector3::new(1.0, 0.4, 0.1), 3.0);
    for arc in [[0.3, 1.9], [1.9, 0.3], [0.0, TAU]] {
        let image = image(&circle, arc).expect("section image");
        assert!(matches!(image.geometry, PcurveGeometry::Nurbs { .. }));
        assert!(image
            .fit_tolerance
            .is_some_and(|fit| fit.get() > 0.0 && fit.get() <= SECTION_MM));
        assert_follows(&circle, arc, &image, SECTION_MM);
    }
}

#[test]
fn arc_that_misses_the_edge_endpoints_has_no_edge_image() {
    let circle = section(Vector3::new(0.0, 0.0, 1.0), 1.0);
    let ends = [0.0, 1.0].map(|angle| circle_point(&circle, angle));
    let attempt = |arc| {
        with_service_context(|ctx| {
            edge_circle_image(
                ctx,
                &surface(),
                &circle,
                arc,
                ends,
                &mut LaneRefusals::new(),
            )
        })
        .expect("image within the work budget")
    };
    assert!(attempt([0.0, 1.0]).is_some());
    assert!(attempt([1.0, 0.0]).is_none());
}

#[test]
fn rotated_corner_takes_the_axis_that_makes_every_edge_straight() {
    let first = Vector3::new(1.0, 2.0, 2.0).unit().expect("axis");
    let second = Vector3::new(2.0, 1.0, -2.0).unit().expect("axis");
    let circles = [first, second, first.cross(second)]
        .map(|axis| (section(axis, 0.0), Some([0.0, FRAC_PI_4])));
    let sphere = sphere();
    assert!(ChartCost::of(&sphere, sphere.frame(), &circles) > ChartCost::STRAIGHT);
    let frame = better_frame(&sphere, &circles).expect("a better frame");
    assert!(ChartCost::of(&sphere, &frame, &circles) == ChartCost::STRAIGHT);
}

#[test]
fn small_circle_selects_the_polar_axis() {
    let axis = Vector3::new(1.0, 2.0, 2.0).unit().expect("axis");
    let circles = [
        (section(axis, 3.0), Some([0.0, TAU])),
        (section(axis, -1.0), None),
        (section(Vector3::new(0.0, 1.0, 0.0), 0.0), Some([0.1, 0.4])),
    ];
    let frame = better_frame(&sphere(), &circles).expect("a better frame");
    assert!(frame.axis().as_raw().cross(axis).norm() < EXACT_MM);
}

#[test]
fn straight_chart_keeps_its_frame() {
    let circles = [(section(Vector3::new(0.0, 0.0, 1.0), 2.0), Some([0.0, 1.0]))];
    assert!(better_frame(&sphere(), &circles).is_none());
}

#[test]
fn a_small_circle_through_the_pole_has_no_image_and_moves_the_chart() {
    let parallel = section(Vector3::new(0.0, 0.0, 1.0), 2.0);
    let axis = Vector3::new(0.6, 0.0, 0.8);
    let through_pole = section(axis, 0.8 * RADIUS);
    let pole = CENTER.translated(Vector3::new(0.0, 0.0, 1.0), RADIUS);
    let offset = pole.vector_from(through_pole.center().get());
    let at_pole = offset
        .dot(*through_pole.frame().binormal().as_raw())
        .atan2(offset.dot(*through_pole.frame().reference().as_raw()));
    assert!(circle_point(&through_pole, at_pole).distance(pole) < EXACT_MM);
    let arc = [at_pole - 0.4, at_pole + 0.7];
    assert!(image(&through_pole, arc).is_none());

    let circles = [(parallel, Some([0.0, 1.0])), (through_pole, Some(arc))];
    let sphere = sphere();
    assert_eq!(ChartCost::of(&sphere, sphere.frame(), &circles).absent, 1);
    let frame = better_frame(&sphere, &circles).expect("the axis of the second circle");
    assert!(frame.axis().as_raw().cross(axis).norm() < EXACT_MM);

    let clear = [(through_pole, Some([at_pole + 1.0, at_pole + 2.0]))];
    assert_eq!(ChartCost::of(&sphere, sphere.frame(), &clear).absent, 0);
}
