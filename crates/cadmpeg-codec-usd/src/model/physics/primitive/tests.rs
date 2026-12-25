// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::physics::ColliderShape;
use cadmpeg_ir::transform::Transform;

use super::placed;
use crate::schema::physics::PrimitiveShape;

/// The map that scales each axis and then moves by `x` along the first.
fn scaled(scales: [f64; 3], x: f64) -> Transform {
    Transform::affine([
        [scales[0], 0.0, 0.0, x],
        [0.0, scales[1], 0.0, 0.0],
        [0.0, 0.0, scales[2], 0.0],
    ])
    .unwrap()
}

/// A capsule of height 2 along y, moved by (1, 0, 0) cm, in millimetres.
#[test]
fn a_capsule_takes_its_segment_from_its_axis_and_height() {
    let shape = PrimitiveShape::Capsule {
        axis: 1,
        height: 2.0,
        radius: 0.5,
    };
    let Some(ColliderShape::Capsule { start, end, radius }) =
        placed(shape, scaled([1.0; 3], 1.0), 10.0)
    else {
        panic!("not a capsule");
    };
    let (start, end) = (start.get(), end.get());
    assert_eq!([start.x, start.y, start.z], [10.0, -10.0, 0.0]);
    assert_eq!([end.x, end.y, end.z], [10.0, 10.0, 0.0]);
    assert_eq!(radius.get(), 5.0);
}

#[test]
fn a_cube_takes_its_edge_lengths_from_its_scale() {
    let matrix = scaled([2.0, 1.0, 3.0], 0.0);
    let Some(ColliderShape::Cuboid { placement, size }) =
        placed(PrimitiveShape::Cube { size: 1.0 }, matrix, 1.0)
    else {
        panic!("not a box");
    };
    assert!(placement.is_proper_rigid());
    assert_eq!(
        size.map(cadmpeg_ir::scalar::PositiveReal::get),
        [2.0, 1.0, 3.0]
    );
}

#[test]
fn a_sphere_with_an_uneven_scale_or_a_mirrored_box_is_not_a_primitive() {
    let stretched = scaled([2.0, 1.0, 1.0], 0.0);
    assert!(placed(PrimitiveShape::Sphere { radius: 1.0 }, stretched, 1.0).is_none());
    let mirrored = scaled([1.0, 1.0, -1.0], 0.0);
    assert!(placed(PrimitiveShape::Cube { size: 1.0 }, mirrored, 1.0).is_none());
}
