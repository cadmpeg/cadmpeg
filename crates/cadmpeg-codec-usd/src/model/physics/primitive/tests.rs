// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::transform::Transform;

use super::placed;
use crate::schema::intrinsic::Primitive;

fn scaled(scales: [f64; 3]) -> Transform {
    Transform::affine([
        [scales[0], 0.0, 0.0, 0.0],
        [0.0, scales[1], 0.0, 0.0],
        [0.0, 0.0, scales[2], 0.0],
    ])
    .unwrap()
}

#[test]
fn a_sphere_with_an_uneven_scale_or_a_mirrored_box_is_not_a_primitive() {
    let stretched = scaled([2.0, 1.0, 1.0]);
    assert_eq!(
        placed(Primitive::Sphere { radius: 1.0 }, stretched, 1.0),
        Err(None)
    );
    let mirrored = scaled([1.0, 1.0, -1.0]);
    assert_eq!(
        placed(Primitive::Cube { size: 1.0 }, mirrored, 1.0),
        Err(None)
    );
}
