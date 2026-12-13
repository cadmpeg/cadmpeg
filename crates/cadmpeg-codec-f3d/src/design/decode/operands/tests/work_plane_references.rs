// SPDX-License-Identifier: Apache-2.0

use crate::design::decode::operands::work_constructions::placement_reference;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::identity::ReferenceRun;
use crate::records::placement_construction::{DesignPlacementConstruction, PlacementReference};
use cadmpeg_core::serde_erase::json;

const STREAM: &str = "f3d:Design/BulkStream.dat";

fn plane(members: Vec<u32>) -> DesignParameterScope {
    let mut scope = DesignParameterScope::empty(
        &format!("{STREAM}:design-parameter-scope#406"),
        DesignFeatureKind::WorkPlane,
        406,
    );
    scope
        .try_edit(|draft| {
            draft.frame_length = 430;
            draft.paired_byte_offset = 430;
            draft.reference_count_offset = 235;
            draft.reference_members = ReferenceRun::unlocated(members);
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    scope
}

fn placement(record_index: u64, extra_offset: Option<u32>) -> DesignPlacementConstruction {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../test_support/placement_construction/extra-scalar-v14.json"
    ))
    .unwrap();
    let mut placement: DesignPlacementConstruction =
        json::from_value(fixture["native"].clone()).unwrap();
    placement.id = format!("{STREAM}:design-placement-construction#{record_index}");
    placement.record_index = record_index;
    placement.fields.ref_type.value = 12;
    placement.fields.values.count.value = 0;
    placement.fields.values.members.clear();
    placement.fields.extra_offset = Some(match extra_offset {
        Some(target) => {
            let mut encoding = vec![1];
            encoding.extend_from_slice(&target.to_le_bytes());
            encoding.extend_from_slice(&[0; 6]);
            PlacementReference::new(0, encoding).unwrap()
        }
        None => PlacementReference::null(),
    });
    placement
}

#[test]
fn a_scope_takes_the_extra_offset_of_its_one_first_placement() {
    let scope = plane(vec![407, 410, 415, 420, 429]);
    assert_eq!(
        placement_reference(&scope, &[placement(407, Some(429))]),
        Some(429)
    );
}

#[test]
fn a_scope_without_one_first_placement_has_no_placement_reference() {
    let scope = plane(vec![407, 410, 415, 420, 429]);
    assert_eq!(placement_reference(&scope, &[]), None);
    assert_eq!(
        placement_reference(
            &scope,
            &[placement(407, Some(429)), placement(410, Some(429))]
        ),
        None
    );
    assert_eq!(
        placement_reference(&scope, &[placement(410, Some(429))]),
        None
    );
    assert_eq!(placement_reference(&scope, &[placement(407, None)]), None);
    let mut angle = placement(407, Some(429));
    angle.fields.ref_type.value = 3;
    assert_eq!(placement_reference(&scope, &[angle]), None);
    let mut valued = placement(407, Some(429));
    valued.fields.values.count.value = 1;
    assert_eq!(placement_reference(&scope, &[valued]), None);
    let mut planed = placement(407, Some(429));
    planed.fields.plane_references.count.value = 1;
    assert_eq!(placement_reference(&scope, &[planed]), None);
    let mut edged = placement(407, Some(429));
    if let Some(edges) = edged.fields.edge_references.as_mut() {
        edges.count.value = 1;
    }
    assert_eq!(placement_reference(&scope, &[edged]), None);
    let mut foreign = placement(407, Some(429));
    foreign.id = "f3d:Other/BulkStream.dat:design-placement-construction#407".to_owned();
    assert_eq!(placement_reference(&scope, &[foreign]), None);
}

#[test]
fn a_placement_three_point_construction_takes_the_solved_frame_or_reports_its_loss() {
    use crate::design::decode::operands::work_constructions::bind_placement_three_point;
    use crate::design::decode::placement_construction::work_planes::solved_frame;
    use crate::loss::F3dLossCode;
    use crate::records::feature::work_geometry::{DesignVertexRecipe, DesignWorkPlaneConstruction};
    use crate::test_support::work_plane::{placements, scope};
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
