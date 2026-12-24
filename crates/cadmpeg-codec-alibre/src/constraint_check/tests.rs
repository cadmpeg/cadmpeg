// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use super::Geometry;
use crate::history::{Constraint, Curve, PointRole, Primitive, SketchAxis, SketchPoint, Vec2};

fn at(record: u32, position: Vec2, owner: u32, role: PointRole) -> SketchPoint {
    SketchPoint {
        record,
        position,
        owner: Some((owner, role)),
    }
}

/// A line 1 along x from the origin to (10, 0), a circle 2 about (3, 4), and
/// an arc 3 from (10, 0) to (0, 10) about the origin. The points 13, 15, and
/// 18 lie 0.01 mm off their places.
fn check(run: impl FnOnce(&Geometry<'_>)) {
    let points = [
        at(11, [0.0, 0.0], 1, PointRole::Start),
        at(12, [10.0, 0.0], 1, PointRole::End),
        at(13, [10.0, 0.01], 1, PointRole::End),
        at(14, [3.0, 4.0], 2, PointRole::Center),
        at(15, [3.0, 4.01], 2, PointRole::Center),
        at(16, [10.0, 0.000_001], 3, PointRole::Start),
        at(17, [0.0, 10.0], 3, PointRole::End),
        at(18, [0.0, 0.01], 3, PointRole::Center),
        at(19, [0.0, 0.0], 9, PointRole::Start),
    ];
    let primitives = [
        (
            1,
            Curve::Line {
                start: [0.0, 0.0],
                end: [10.0, 0.0],
            },
        ),
        (
            2,
            Curve::Circle {
                center: [3.0, 4.0],
                radius: 1.0,
            },
        ),
        (
            3,
            Curve::Arc {
                center: [0.0, 0.0],
                radius: 10.0,
                start: [10.0, 0.0],
                end: [0.0, 10.0],
            },
        ),
    ]
    .map(|(record, curve)| Primitive {
        record,
        curve,
        number: None,
    });
    let index: BTreeMap<u32, &SketchPoint> =
        points.iter().map(|point| (point.record, point)).collect();
    run(&Geometry::new(&index, &primitives));
}

#[test]
fn two_points_coincide_where_they_lie_together() {
    let pair = |a, b| Constraint::Coincident { record: 90, a, b };
    check(|geometry| {
        assert_eq!(geometry.refuses(&pair(12, 16)), None);
        assert_eq!(
            geometry.refuses(&pair(12, 13)),
            Some("the two points lie apart")
        );
        assert_eq!(
            geometry.refuses(&pair(12, 99)),
            Some("a point of the pair is not read")
        );
    });
}

#[test]
fn a_line_is_parallel_to_the_axis_it_runs_along() {
    let pair = |line, axis| Constraint::Parallel {
        record: 90,
        line,
        axis,
    };
    check(|geometry| {
        assert_eq!(geometry.refuses(&pair(1, SketchAxis::X)), None);
        assert_eq!(
            geometry.refuses(&pair(1, SketchAxis::Y)),
            Some("the line is not parallel to the sketch axis")
        );
        for other in [2, 9] {
            assert_eq!(
                geometry.refuses(&pair(other, SketchAxis::X)),
                Some("the pair names no line that is read")
            );
        }
    });
}

#[test]
fn a_point_of_a_curve_lies_at_the_place_its_role_names() {
    check(|geometry| {
        for (kind, point) in [(6, 11), (6, 12), (2, 14), (6, 16), (6, 17)] {
            assert_eq!(geometry.refuses_own_point(kind, point), None, "{point}");
        }
        for (kind, point) in [(6, 13), (2, 15), (2, 18)] {
            assert_eq!(
                geometry.refuses_own_point(kind, point),
                Some("the point lies apart from its place on the curve"),
                "{point}"
            );
        }
        for (kind, point) in [(2, 11), (6, 14), (4, 11)] {
            assert_eq!(
                geometry.refuses_own_point(kind, point),
                Some("the pair kind does not agree with the role of the point on its curve"),
                "{point}"
            );
        }
        assert_eq!(
            geometry.refuses_own_point(6, 19),
            Some("the pair names no curve that is read")
        );
        assert_eq!(
            geometry.refuses_own_point(6, 99),
            Some("the point of the pair is not read")
        );
    });
}
