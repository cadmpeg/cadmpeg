// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::math::Point3;
use cadmpeg_ir::physics::ColliderShape;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::PositiveReal;

use super::prim;

fn point(x: f64, y: f64, z: f64) -> FinitePoint3 {
    FinitePoint3::new(Point3::new(x, y, z)).unwrap()
}

#[test]
fn a_shape_of_the_geometry_or_a_capsule_with_no_axis_has_no_prim() {
    assert!(prim(&ColliderShape::ConvexHull, 1.0).is_none());
    let shape = ColliderShape::Capsule {
        start: point(1.0, 1.0, 1.0),
        end: point(1.0, 1.0, 1.0),
        radius: PositiveReal::new(1.0).unwrap(),
    };
    assert!(prim(&shape, 1.0).is_none());
}
