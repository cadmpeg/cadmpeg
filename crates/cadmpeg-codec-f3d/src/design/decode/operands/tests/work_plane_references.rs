// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;

#[test]
fn a_placement_three_point_construction_takes_the_solved_frame_or_reports_its_loss() {
    use crate::design::decode::operands::work_constructions::bind_placement_three_point;
    use crate::design::decode::placement_construction::work_planes::solved_frame;
    use crate::loss::F3dLossCode;
    use crate::test_support::work_plane::{placements, scope};
    use cadmpeg_f3d_native::records::feature::work_geometry::{
        DesignVertexRecipe, DesignWorkPlaneConstruction,
    };
    let placement = placements().remove(0);
    let recipe: DesignVertexRecipe = json::from_value(cadmpeg_core::json!({
        "record_index": 2, "byte_offset": 10, "class_tag": "369", "paired_byte_offset": 20,
        "paired_class_tag": "261", "recipe_record_index": 5, "recipe_record_byte_offset": 30,
        "recipe_id": "f3d:design:recipe#1", "recipe_prefix_offset": 41,
        "recipe_prefix_bytes": "00ff", "recipe_references": [],
        "recipe_program_offset": 43, "recipe_program": [0], "next_record_index": 7, "next_byte_offset": 50
    }))
    .unwrap();
    let construction = DesignWorkPlaneConstruction::try_new(
        21,
        Box::new([recipe.clone(), recipe.clone(), recipe]),
    )
    .unwrap();

    let mut bound = scope(&placement);
    let placements = [placement];
    assert!(bind_placement_three_point(&mut bound, &placements, construction.clone()).is_none());
    assert_eq!(bound.work_plane_construction(), Some(&construction));
    assert_eq!(
        bound.work_plane_transform(),
        solved_frame(&bound, &placements).map(|frame| frame.work_plane_transform)
    );

    let twice = [placements[0].clone(), placements[0].clone()];
    let mut unbound = scope(&placements[0]);
    let loss = bind_placement_three_point(&mut unbound, &twice, construction)
        .expect("a construction with no solved frame has a loss");
    assert_eq!(loss.code, F3dLossCode::WorkPlaneThreePointUnchecked.kind());
    assert_eq!(unbound.work_plane_construction(), None);
}
