// SPDX-License-Identifier: Apache-2.0
//! Placements of occurrences through the whole decode.

use std::io::Cursor;

use cadmpeg_core::json;
use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::loss::SolidcraftLossCode;
use crate::SolidcraftCodec;

#[test]
fn an_occurrence_whose_transform_does_not_read_states_no_placement() {
    let perspective = json!([
        [1.0, 0.0, 0.0, 0.5],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [10.0, 20.0, 30.0, 1.0]
    ]);
    let three_columns = json!([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0]
    ]);
    let mirrored = json!([
        [-1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [10.0, 20.0, 30.0, 1.0]
    ]);
    let document = json!({
        "format": "solidcraft/57",
        "name": "Placements",
        "units": "mm",
        "params": [],
        "components": [{"id": 1, "name": "Leaf", "parent": 0}],
        "occurrences": [
            {"id": 2, "component": 1, "parent": 0, "name": "Leaf:1", "transform": perspective},
            {"id": 3, "component": 1, "parent": 0, "name": "Leaf:2", "transform": three_columns},
            {"id": 4, "component": 1, "parent": 0, "name": "Leaf:3"},
            {"id": 5, "component": 1, "parent": 0, "name": "Leaf:4", "transform": mirrored}
        ],
        "features": []
    });
    let result = SolidcraftCodec
        .decode(
            &mut Cursor::new(serde_json::to_vec(&document).unwrap()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let transforms: Vec<_> = result
        .ir()
        .model
        .occurrences
        .iter()
        .map(|occurrence| {
            occurrence
                .transform
                .map(cadmpeg_ir::transform::Transform::affine_rows)
        })
        .collect();
    let mirror = [
        [-1.0, 0.0, 0.0, 10.0],
        [0.0, 1.0, 0.0, 20.0],
        [0.0, 0.0, 1.0, 30.0],
    ];
    assert_eq!(transforms, [None, None, None, Some(mirror)]);
    let losses = cadmpeg_test_support::losses::charged_kind(
        &result.report().losses,
        &SolidcraftLossCode::AssemblyPlacementUnread.kind(),
    );
    assert_eq!(losses.len(), 1);
    assert!(losses[0].starts_with("3 occurrences"));
}

fn hidden_occurrences_written(ir: &cadmpeg_ir::CadIr) -> serde_json::Value {
    use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
    let plan = crate::test_support::encoder()
        .plan(
            EncodeInput::new(ir, None).with_target(TargetRequest::Explicit("solidcraft:json-v87")),
        )
        .unwrap();
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).unwrap();
    let mut document: serde_json::Value =
        cadmpeg_core::serde_erase::json::from_slice(&bytes).unwrap();
    document["visibility"]["hidden_occurrences"].take()
}

#[test]
fn a_hidden_nested_occurrence_is_written_as_its_path() {
    let ir = crate::test_support::design_ir(&json!({
        "format": "solidcraft/87", "name": "Nested", "units": "mm", "params": [],
        "features": [{"id": 1, "name": "Block", "type": "box", "corner": [0.0, 0.0, 0.0],
            "length": "5 mm", "width": "5 mm", "height": "5 mm", "operation": "new_body",
            "component": 2}],
        "components": [{"id": 1, "name": "Sub", "parent": 0}, {"id": 2, "name": "Leaf", "parent": 1}],
        "occurrences": [
            {"id": 1, "component": 1, "parent": 0},
            {"id": 2, "component": 1, "parent": 0},
            {"id": 3, "component": 2, "parent": 1}
        ],
        "visibility": {"hidden_occurrences": [[1, 3], [2]]}
    }));
    assert_eq!(hidden_occurrences_written(&ir), json!([[1, 3], [2]]));
}

#[test]
fn an_occurrence_inside_a_component_hides_its_nested_one_below_each_placement() {
    let mut ir = crate::test_support::design_ir(&json!({
        "format": "solidcraft/87", "name": "Nested", "units": "mm", "params": [],
        "features": [{"id": 1, "name": "Block", "type": "box", "corner": [0.0, 0.0, 0.0],
            "length": "5 mm", "width": "5 mm", "height": "5 mm", "operation": "new_body",
            "component": 3}],
        "components": [{"id": 1, "name": "Outer", "parent": 0},
            {"id": 2, "name": "Inner", "parent": 1}, {"id": 3, "name": "Leaf", "parent": 2}],
        "occurrences": [
            {"id": 1, "component": 1, "parent": 0},
            {"id": 2, "component": 1, "parent": 0},
            {"id": 3, "component": 2, "parent": 1},
            {"id": 4, "component": 3, "parent": 2}
        ],
        "visibility": {"hidden_occurrences": [[1, 3, 4]]}
    }));
    let mut hides = std::mem::take(&mut ir.model.occurrences[0].overrides);
    hides[0].path.0.remove(0);
    ir.model.occurrences[2].overrides = hides;
    assert_eq!(
        hidden_occurrences_written(&ir),
        json!([[1, 3, 4], [2, 3, 4]])
    );
}

#[test]
fn occurrences_are_charged_once_against_entity_limit() {
    let occurrences: Vec<_> = (1..=10)
        .map(|id| json!({"id": id, "component": 1, "parent": 0}))
        .collect();
    let document = json!({
        "format": "solidcraft/57",
        "name": "Limit",
        "units": "mm",
        "params": [],
        "components": [{"id": 1, "name": "Leaf", "parent": 0}],
        "occurrences": occurrences,
        "features": []
    });
    let mut policy = cadmpeg_core::decode::DecodePolicy::default();
    policy.limits.max_entities = 15;
    let options = DecodeOptions {
        policy,
        ..DecodeOptions::default()
    };
    let result = SolidcraftCodec.decode(
        &mut Cursor::new(serde_json::to_vec(&document).unwrap()),
        &options,
    );
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn malformed_hidden_occurrence_path_charges_a_loss() {
    let document = json!({
        "format": "solidcraft/57",
        "name": "Hidden",
        "units": "mm",
        "params": [],
        "components": [],
        "occurrences": [],
        "visibility": {"hidden_occurrences": [["bad"], [999]]},
        "features": []
    });
    let result = SolidcraftCodec
        .decode(
            &mut Cursor::new(serde_json::to_vec(&document).unwrap()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let losses = cadmpeg_test_support::losses::charged_kind(
        &result.report().losses,
        &SolidcraftLossCode::AssemblyOccurrenceUnplaced.kind(),
    );
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert!(losses[0].starts_with("2 hidden occurrences"), "{losses:?}");
}

#[test]
fn a_hidden_path_starting_at_a_non_root_occurrence_is_reported() {
    let document = json!({
        "format": "solidcraft/57",
        "name": "HiddenNonRoot",
        "units": "mm",
        "params": [],
        "components": [
            {"id": 1, "name": "Outer", "parent": 0},
            {"id": 2, "name": "Inner", "parent": 1},
            {"id": 3, "name": "Leaf", "parent": 2}
        ],
        "occurrences": [
            {"id": 1, "component": 1, "parent": 0, "name": "Outer:1"},
            {"id": 2, "component": 2, "parent": 1, "name": "Inner:1"},
            {"id": 3, "component": 3, "parent": 2, "name": "Leaf:1"}
        ],
        "visibility": {"hidden_occurrences": [[2, 3]]},
        "features": []
    });
    let result = SolidcraftCodec
        .decode(
            &mut Cursor::new(serde_json::to_vec(&document).unwrap()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let overrides: usize = result
        .ir()
        .model
        .occurrences
        .iter()
        .map(|occurrence| occurrence.overrides.len())
        .sum();
    assert_eq!(overrides, 0, "{:?}", result.ir().model.occurrences);
    let losses = cadmpeg_test_support::losses::charged_kind(
        &result.report().losses,
        &SolidcraftLossCode::AssemblyOccurrenceUnplaced.kind(),
    );
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert!(losses[0].starts_with("1 hidden occurrences"), "{losses:?}");
}
