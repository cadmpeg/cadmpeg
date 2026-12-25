// SPDX-License-Identifier: Apache-2.0
//! Documents whose records repeat an id or have none.

use std::io::Cursor;

use cadmpeg_core::json;
use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::unknown::part::Cause;
use cadmpeg_test_support::losses::charged_kind;

use crate::loss::SolidcraftLossCode;
use crate::test_support::cached_design_editing;
use crate::SolidcraftCodec;

fn decoded(bytes: Vec<u8>) -> DecodeResult {
    SolidcraftCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap()
}

#[test]
fn a_repeated_feature_id_costs_the_history_and_not_the_model() {
    let result = decoded(cached_design_editing(|document| {
        let features = document["features"].as_array_mut().unwrap();
        let repeated = features[0].clone();
        features.push(repeated);
    }));
    let ir = result.ir();
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.model.product_definitions.len(), 1);
    assert!(ir.design.features.is_empty());
    let losses = charged_kind(&result.report().losses, &Cause::Undecoded.kind());
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert!(
        losses[0].contains("two features have the id"),
        "{losses:?}"
    );
}

#[test]
fn a_feature_record_without_an_id_is_counted() {
    let result = decoded(cached_design_editing(|document| {
        let features = document["features"].as_array_mut().unwrap();
        let mut nameless = features[0].clone();
        nameless.as_object_mut().unwrap().remove("id");
        features.push(nameless);
    }));
    assert!(!result.ir().design.features.is_empty());
    let losses = charged_kind(
        &result.report().losses,
        &SolidcraftLossCode::HistoryUndecoded.kind(),
    );
    assert!(
        losses
            .iter()
            .any(|loss| loss.starts_with("1 feature records have no id")),
        "{losses:?}"
    );
}

#[test]
fn a_repeated_occurrence_id_places_the_first_record_alone() {
    let document = json!({
        "format": "solidcraft/57",
        "name": "Placements",
        "units": "mm",
        "params": [],
        "components": [{"id": 1, "name": "Leaf", "parent": 0}],
        "occurrences": [
            {"id": 2, "component": 1, "parent": 0, "name": "Leaf:1"},
            {"id": 2, "component": 1, "parent": 0, "name": "Leaf:2"}
        ],
        "features": []
    });
    let result = decoded(serde_json::to_vec(&document).unwrap());
    let occurrences = &result.ir().model.occurrences;
    assert_eq!(occurrences.len(), 1);
    assert_eq!(occurrences[0].name.as_deref(), Some("Leaf:1"));
    let losses = charged_kind(
        &result.report().losses,
        &SolidcraftLossCode::AssemblyOccurrenceUnplaced.kind(),
    );
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert!(losses[0].starts_with("1 placements repeat"), "{losses:?}");
}
