// SPDX-License-Identifier: Apache-2.0
use super::{positive_radius, ProfileBoundary};
use cadmpeg_ir::math::Point2;

#[test]
fn certified_loop_containment_uses_existing_tube_vertices() {
    let vertices = [
        Point2::new(0.0, 0.0),
        Point2::new(2.0, 0.0),
        Point2::new(0.0, 2.0),
    ];
    let loop_ = crate::design::geometry::CertifiedProfileLoop::from_vertices(&vertices).unwrap();
    assert_eq!(loop_.contains_point(Point2::new(0.25, 0.25)), Some(true));
    assert_eq!(loop_.contains_point(Point2::new(1.5, 1.5)), Some(false));
    assert_eq!(loop_.contains_point(Point2::new(0.0, 0.0)), None);
}

#[test]
fn loops_lie_beside_each_other_when_they_meet_only_at_ends() {
    let square = |low: (f64, f64), size: f64| {
        ProfileBoundary::Polygon(vec![
            Point2::new(low.0, low.1),
            Point2::new(low.0 + size, low.1),
            Point2::new(low.0 + size, low.1 + size),
            Point2::new(low.0, low.1 + size),
        ])
    };
    let circle = |center: (f64, f64), radius: f64| ProfileBoundary::Circle {
        center: Point2::new(center.0, center.1),
        radius: positive_radius(radius),
    };
    let base = square((0.0, 0.0), 10.0);
    for (name, other, beside) in [
        ("a common side", square((10.0, 0.0), 10.0), true),
        ("a part of a side", square((10.0, 2.0), 5.0), true),
        ("a common corner", square((10.0, 10.0), 5.0), true),
        ("a common part", square((8.0, 2.0), 5.0), false),
        ("a corner inside", square((5.0, 5.0), 10.0), false),
        ("inside at a corner", square((0.0, 0.0), 5.0), false),
        (
            "a circle about a point of a side",
            circle((5.0, 10.0), 2.0),
            false,
        ),
        (
            "a circle that a side touches",
            circle((5.0, 12.0), 2.0),
            false,
        ),
    ] {
        assert_eq!(base.lies_beside(&other, 1.0e-6), beside, "{name}");
        assert_eq!(other.lies_beside(&base, 1.0e-6), beside, "{name}");
    }
}
