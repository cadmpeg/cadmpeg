// SPDX-License-Identifier: Apache-2.0
//! Placement of a sketch-block instance.

use crate::records::Feature;
use cadmpeg_ir::transform::Transform;

use crate::history::literals::parse_point3_mm;

pub(crate) fn sketch_block_placement(feature: &Feature) -> Option<Transform> {
    let origin = parse_point3_mm(feature.properties.get("BlockOrigin")?)?.get();
    Transform::affine([
        [1.0, 0.0, 0.0, origin.x],
        [0.0, 1.0, 0.0, origin.y],
        [0.0, 0.0, 1.0, origin.z],
    ])
}
