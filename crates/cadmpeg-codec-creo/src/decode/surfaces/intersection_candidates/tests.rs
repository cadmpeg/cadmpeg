// SPDX-License-Identifier: Apache-2.0

use super::Figure;
use crate::decode::surfaces::intersections::carrier_intersection_components;
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::math::Point2;

use crate::decode::analytic::equations::{
    CarrierEquation, ConeEquation, CylinderEquation, SphereEquation, TorusEquation,
};
use crate::decode::analytic::planes::point_on_carrier;
use crate::plane::PlaneEquation;

#[test]
fn numerical_ranges_meridian_circles_retain_two_small_intersections() {
    for radius in [1e-7, 1.0, 1e100] {
        let circle = |center| Figure::Circle(Point2::new(center, 0.), radius);
        let roots = circle(0.).meets(circle(radius));
        assert_eq!(roots.len(), 2);
        for (point, _) in roots {
            assert!((point.u / radius - 0.5).abs() < 32.0 * f64::EPSILON);
            assert!((point.v.abs() / radius - 3.0_f64.sqrt() * 0.5).abs() < 32.0 * f64::EPSILON);
        }
        assert!(circle(0.).meets(circle(3. * radius)).is_empty());
    }
}

fn has_generators(plane: CarrierEquation, cone: CarrierEquation) -> bool {
    carrier_intersection_components(plane, cone)
        .iter()
        .any(|(_, tag)| tag.ends_with("generator") || tag.ends_with("line"))
}

#[test]
fn intersection_candidate_multiplicity_is_invariant_under_length_scale() {
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    let axis = [0.0, 0.0, 1.0];
    let reference = [1.0, 0.0, 0.0];
    for scale in [1e-200, 1e-10, 1.0, 1e200] {
        let cylinder = |radius, x| {
            CarrierEquation::Cylinder(CylinderEquation {
                origin: [x, 0.0, 0.0],
                axis,
                ref_direction: reference,
                radius,
            })
        };
        let sphere = |radius| {
            CarrierEquation::Sphere(SphereEquation {
                center: [0.0; 3],
                ref_direction: reference,
                radius,
            })
        };
        let cone = |radius| {
            CarrierEquation::Cone(
                ConeEquation::new(
                    [0.0; 3],
                    axis,
                    reference,
                    radius,
                    1.0,
                    std::f64::consts::FRAC_PI_4,
                )
                .expect("valid test cone"),
            )
        };
        let torus = CarrierEquation::Torus(TorusEquation {
            center: [0.0; 3],
            axis,
            ref_direction: reference,
            major_radius: 3.0 * scale,
            minor_radius: scale,
        });
        let plane = |z, normal| {
            CarrierEquation::Plane(PlaneEquation {
                origin: [0.0, 0.0, z],
                normal,
            })
        };
        assert!(
            carrier_intersection_components(cylinder(2.0 * scale, 0.0), sphere(scale)).is_empty()
        );
        let circles = carrier_intersection_components(cylinder(scale, 0.0), sphere(2.0 * scale));
        assert_eq!(circles.len(), 2);
        for (curve, _) in circles {
            let CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) = curve else {
                panic!("expected circle")
            };
            assert!(
                (circle.center().get().z.abs() / scale - 3.0_f64.sqrt()).abs()
                    < 64.0 * f64::EPSILON
            );
        }
        let circles = carrier_intersection_components(cone(scale), sphere(2.0 * scale));
        assert_eq!(circles.len(), 2);
        for (curve, _) in circles {
            let CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) = curve else {
                panic!("expected circle")
            };
            assert!(
                (circle.radius().get().hypot(circle.center().get().z) / scale - 2.0).abs()
                    < 64.0 * f64::EPSILON
            );
        }
        let circles = carrier_intersection_components(cone(3.0 * scale), torus);
        assert_eq!(circles.len(), 2);
        for (curve, _) in circles {
            let CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) = curve else {
                panic!("expected circle")
            };
            assert!(
                ((circle.radius().get() / scale - 3.0).hypot(circle.center().get().z / scale)
                    - 1.0)
                    .abs()
                    < 64.0 * f64::EPSILON
            );
        }
        assert!(carrier_intersection_components(cylinder(5.0 * scale, 0.0), torus).is_empty());
        assert!(carrier_intersection_components(plane(2.0 * scale, axis), torus).is_empty());
        assert_eq!(
            carrier_intersection_components(cylinder(3.0 * scale, 0.0), torus).len(),
            2
        );
        assert_eq!(
            carrier_intersection_components(plane(0.0, axis), torus).len(),
            2
        );
        assert_eq!(
            carrier_intersection_components(cylinder(scale, 0.0), cylinder(scale, scale)).len(),
            2
        );
        assert_eq!(
            carrier_intersection_components(plane(0.0, reference), cylinder(scale, 0.0)).len(),
            2
        );
    }
}

#[test]
fn numerical_followup_carrier_candidates_follow_geometry_scale() {
    let axis = [0., 0., 1.];
    let reference = [1., 0., 0.];
    for r in [1e-200, 1e-13, 1e-10, 1.0, 1e100] {
        let cone = |radius| {
            CarrierEquation::Cone(
                ConeEquation::new(
                    [0.; 3],
                    axis,
                    reference,
                    radius,
                    1.,
                    std::f64::consts::FRAC_PI_4,
                )
                .expect("valid finite regression fixture"),
            )
        };
        let plane = |x| {
            CarrierEquation::Plane(PlaneEquation {
                origin: [x, 0., 0.],
                normal: reference,
            })
        };
        let cylinder = CarrierEquation::Cylinder(CylinderEquation {
            origin: [0.; 3],
            axis,
            ref_direction: reference,
            radius: r,
        });
        let torus = |x| {
            CarrierEquation::Torus(TorusEquation {
                center: [x, 0., 0.],
                axis,
                ref_direction: reference,
                major_radius: 2. * r,
                minor_radius: r,
            })
        };
        assert_eq!(carrier_intersection_components(cone(r), cylinder).len(), 2);
        let cones = carrier_intersection_components(cone(r), cone(2. * r));
        assert_eq!(cones.len(), 1);
        let circle = cones[0]
            .0
            .solved()
            .expect("valid finite regression fixture");
        let cadmpeg_ir::geometry::SolvedCurveGeometry::Circle(circle) = circle else {
            panic!("circle")
        };
        assert!((circle.radius().get() / r - 0.5).abs() < 64. * f64::EPSILON);
        assert_eq!(carrier_intersection_components(plane(0.), cone(r)).len(), 2);
        assert!(!has_generators(plane(r), cone(r)));
        assert_eq!(
            carrier_intersection_components(plane(0.), torus(0.)).len(),
            2
        );
        let sphere = CarrierEquation::Sphere(SphereEquation {
            center: [5. * r, 0., 0.],
            ref_direction: reference,
            radius: 2. * r,
        });
        assert!(carrier_intersection_components(sphere, torus(0.)).is_empty());
        assert!(carrier_intersection_components(torus(0.), torus(5. * r)).is_empty());
    }
}

#[test]
fn numerical_followup_zero_radius_cone_retains_rotated_apex_plane() {
    let cone = CarrierEquation::Cone(
        ConeEquation::new(
            [0.; 3],
            [0., 0., 1.],
            [1., 0., 0.],
            0.,
            1.,
            std::f64::consts::FRAC_PI_4,
        )
        .expect("apex cone"),
    );
    let plane = |offset| {
        CarrierEquation::Plane(PlaneEquation {
            origin: [-4. + offset, 3., 0.],
            normal: [0.6, 0.8, 0.],
        })
    };
    assert_eq!(carrier_intersection_components(plane(0.), cone).len(), 2);
    assert!(!has_generators(plane(0.001), cone));
    let far_plane = CarrierEquation::Plane(PlaneEquation {
        origin: [-1.7e308, -1.7e308, 1.7e308],
        normal: [1., 1., 1.],
    });
    assert!(!has_generators(far_plane, cone));
}

#[test]
fn coaxial_circles_turn_about_the_framing_axis_and_lie_on_both_carriers() {
    let up = [0., 0., 1.];
    let down = [0., 0., -1.];
    let reference = [1., 0., 0.];
    let torus = |axis| {
        CarrierEquation::Torus(TorusEquation {
            center: [0.; 3],
            axis,
            ref_direction: reference,
            major_radius: 5.,
            minor_radius: 2.,
        })
    };
    let cylinder = CarrierEquation::Cylinder(CylinderEquation {
        origin: [0.; 3],
        axis: up,
        ref_direction: reference,
        radius: 6.,
    });
    let touching = CarrierEquation::Plane(PlaneEquation {
        origin: [0., 0., 2.],
        normal: up,
    });
    let crossing = 3.0_f64.sqrt();
    for (first, second, axis, radius, mut heights) in [
        (cylinder, torus(down), up, 6., vec![-crossing, crossing]),
        (touching, torus(down), down, 5., vec![2.]),
        (touching, torus(up), up, 5., vec![2.]),
    ] {
        let sections = carrier_intersection_components(first, second);
        assert_eq!(sections.len(), heights.len());
        for (geometry, _) in sections {
            let Some(SolvedCurveGeometry::Circle(circle)) = geometry.solved() else {
                panic!("circle")
            };
            let center = circle.center().get();
            assert!((circle.radius().get() - radius).abs() < 1e-12);
            assert!(center.x.hypot(center.y) < 1e-12);
            let near = heights
                .iter()
                .position(|height| (height - center.z).abs() < 1e-12)
                .expect("a height of the crossing");
            heights.remove(near);
            assert_eq!(<[f64; 3]>::from(*circle.frame().axis().as_raw()), axis);
            let [x, y] = [circle.frame().reference(), &circle.frame().binormal()]
                .map(|direction| <[f64; 3]>::from(*direction.as_raw()));
            for angle in [0.0_f64, 1., 2., 4.] {
                let point = std::array::from_fn(|lane| {
                    let along = angle.cos().mul_add(x[lane], angle.sin() * y[lane]);
                    <[f64; 3]>::from(center)[lane] + radius * along
                });
                assert!(point_on_carrier(point, first) && point_on_carrier(point, second));
            }
        }
    }
}
