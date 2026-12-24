// SPDX-License-Identifier: Apache-2.0

use crate::design::sketches::{SketchEntity, SketchGeometry};
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::math::Point2;

fn rectangle_profiles(offset: f64, transpose: bool) -> usize {
    let sketch = SketchId::mint("f3d:model:sketch#cell-limit").expect("fixture sketch ID");
    let side = if offset == 0.0 { 2.0 } else { 1.0e20 };
    let points = [
        Point2::new(offset, 0.0),
        Point2::new(offset + side, 0.0),
        Point2::new(offset + side, 2.0),
        Point2::new(offset, 2.0),
    ]
    .map(|point| {
        if transpose {
            Point2::new(point.v, point.u)
        } else {
            point
        }
    });
    let entities = (0..4)
        .map(|index| {
            SketchEntity::new(
                SketchEntityId::mint(format!("synthetic:test:id#cell-edge-{index}"))
                    .expect("fixture edge ID"),
                sketch.clone(),
                SketchGeometry::line(points[index], points[(index + 1) % 4])
                    .expect("finite nonzero fixture line"),
            )
        })
        .collect::<Vec<_>>();
    crate::test_support::with_decode_context(|decode_ctx| {
        super::closed_sketch_profiles(decode_ctx, &sketch, &entities, 1.0)
    })
    .expect("profile computation has no resource refusal")
    .len()
}

#[test]
fn a_profile_beyond_the_range_of_a_grid_cell_is_found() {
    for transpose in [false, true] {
        for offset in [0.0, 1.0e30, -1.0e30] {
            assert_eq!(rectangle_profiles(offset, transpose), 1, "{offset}");
        }
    }
}
