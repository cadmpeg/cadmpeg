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

#[test]
fn a_hidden_nested_occurrence_is_written_as_its_path() {
    use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};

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
    let plan = crate::test_support::encoder()
        .plan(
            EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit("solidcraft:json-v87")),
        )
        .unwrap();
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).unwrap();
    let document: serde_json::Value = cadmpeg_core::serde_erase::json::from_slice(&bytes).unwrap();
    assert_eq!(
        document["visibility"]["hidden_occurrences"],
        json!([[1, 3], [2]])
    );
}
