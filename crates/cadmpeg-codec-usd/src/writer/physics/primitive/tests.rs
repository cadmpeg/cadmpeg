// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::math::Point3;
use cadmpeg_ir::physics::ColliderShape;
use cadmpeg_ir::scalar::PositiveReal;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::FinitePoint3;

use super::prim;

fn point(x: f64, y: f64, z: f64) -> FinitePoint3 {
    FinitePoint3::new(Point3::new(x, y, z)).unwrap()
}

/// A capsule from the origin to 100 mm along x with a 10 mm radius, in
/// metres: its z axis is the x axis and its origin the segment's middle.
#[test]
fn a_capsule_is_centred_on_its_segment_along_its_z_axis() {
    let shape = ColliderShape::Capsule {
        start: point(0.0, 0.0, 0.0),
        end: point(100.0, 0.0, 0.0),
        radius: PositiveReal::new(10.0).unwrap(),
    };
    let prim = prim(&shape, 1000.0).unwrap();
    assert_eq!(prim.type_name, "Capsule");
    assert_eq!(prim.scale, [1.0; 3]);
    let rows = prim.transform.affine_rows();
    assert_eq!([rows[0][2], rows[1][2], rows[2][2]], [1.0, 0.0, 0.0]);
    assert_eq!([rows[0][3], rows[1][3], rows[2][3]], [50.0, 0.0, 0.0]);
    assert!(prim.transform.is_proper_rigid());
    assert_eq!(
        prim.properties,
        [
            "uniform token axis = \"Z\"",
            "float3[] extent = [(-0.01, -0.01, -0.06), (0.01, 0.01, 0.06)]",
            "double height = 0.1",
            "double radius = 0.01",
        ]
    );
}

#[test]
fn a_box_is_a_unit_cube_scaled_to_its_size() {
    let size = [10.0, 20.0, 40.0].map(|value| PositiveReal::new(value).unwrap());
    let shape = ColliderShape::Cuboid {
        placement: Transform::identity(),
        size,
    };
    let prim = prim(&shape, 1000.0).unwrap();
    assert_eq!(prim.type_name, "Cube");
    assert_eq!(prim.scale, [0.01, 0.02, 0.04]);
    assert!(prim.properties.contains(&"double size = 1".to_owned()));
}

#[test]
fn a_sphere_is_placed_at_its_center() {
    let shape = ColliderShape::Sphere {
        center: point(1.0, 2.0, 3.0),
        radius: PositiveReal::new(5.0).unwrap(),
    };
    let prim = prim(&shape, 1.0).unwrap();
    assert_eq!(prim.type_name, "Sphere");
    let rows = prim.transform.affine_rows();
    assert_eq!([rows[0][3], rows[1][3], rows[2][3]], [1.0, 2.0, 3.0]);
    assert!(prim.properties.contains(&"double radius = 5".to_owned()));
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
