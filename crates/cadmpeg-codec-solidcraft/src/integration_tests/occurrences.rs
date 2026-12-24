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
