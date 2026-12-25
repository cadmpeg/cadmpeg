// SPDX-License-Identifier: Apache-2.0

use super::placed;
use crate::schema::physics::PrimitiveShape;
use crate::schema::xform::IDENTITY;

#[test]
fn a_sphere_with_an_uneven_scale_or_a_mirrored_box_is_not_a_primitive() {
    let mut stretched = IDENTITY;
    stretched[0][0] = 2.0;
    assert!(placed(PrimitiveShape::Sphere { radius: 1.0 }, &stretched, 1.0).is_none());
    let mut mirrored = IDENTITY;
    mirrored[2][2] = -1.0;
    assert!(placed(PrimitiveShape::Cube { size: 1.0 }, &mirrored, 1.0).is_none());
}
