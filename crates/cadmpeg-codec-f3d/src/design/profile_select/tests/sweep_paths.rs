// SPDX-License-Identifier: Apache-2.0

use super::{group, operand, placement, stream_sketch_curve};
use crate::design::sketches::{Sketch, SketchEntity, SketchGeometry};
use crate::ids::neutral_sketch_curve_id;
use crate::record_ids::neutral_sketch_id;
use crate::records::topology::entity_selection::DesignEntitySelectionOperand;
use cadmpeg_ir::math::Point2;

#[test]
fn sweep_path_binds_a_complete_ordered_multi_member_curve_selection() {
    let placement = placement();
    let sketch = neutral_sketch_id(&placement);
    let curves = [
        stream_sketch_curve(30, 100, 101),
        stream_sketch_curve(31, 200, 201),
    ];
    let line = |id, start, end| {
        SketchEntity::new(
            id,
            sketch.clone(),
            SketchGeometry::line(start, end).unwrap(),
        )
    };
    let sketch_entities = [
        line(
            neutral_sketch_curve_id(&sketch, 100, 101),
            Point2::new(0.0, 0.0),
            Point2::new(1.0, 0.0),
        ),
        line(
            neutral_sketch_curve_id(&sketch, 200, 201),
            Point2::new(1.0, 0.0),
            Point2::new(1.0, 1.0),
        ),
    ];
    let sketches = [Sketch {
        id: sketch.clone(),
        name: None,
        visible: None,
        frame: crate::design::test_support::sketch_frame(),
        origin: None,
        profiles: Vec::new(),
        native_ref: None,
    }];
    let groups = [group()];
    let operands = [operand(10, 0, 100), operand(11, 1, 200)];
    let placements = [placement];
    let bound_path = |operands: &[DesignEntitySelectionOperand]| {
        super::super::resolve_entity_selection_path(
            &groups[0],
            &super::super::EntitySelectionPathResolution {
                operands,
                profile_curves: &[],
                placements: &placements,
                curve_identities: &curves,
                sketches: &sketches,
                sketch_entities: &sketch_entities,
                spatial_sketches: &[],
                spatial_sketch_entities: &[],
            },
        )
    };
    assert_eq!(
        bound_path(&operands),
        Some(
            crate::design::profiles::PathCurves::sketch(
                sketch.clone(),
                vec![
                    neutral_sketch_curve_id(&sketch, 100, 101),
                    neutral_sketch_curve_id(&sketch, 200, 201),
                ],
            )
            .unwrap()
        )
    );
    assert_eq!(bound_path(&operands[..1]), None);
}
