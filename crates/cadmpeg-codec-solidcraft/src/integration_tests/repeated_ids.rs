// SPDX-License-Identifier: Apache-2.0
//! Documents whose records repeat an id or have none.

use std::io::Cursor;

use cadmpeg_core::json;
use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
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
fn a_repeated_feature_id_costs_only_the_repeated_record() {
    let edited = |repeats: bool| {
        decoded(cached_design_editing(|document| {
            let features = document["features"].as_array_mut().unwrap();
            let mut repeated = features[0].clone();
            repeated["name"] = json!("Again");
            if repeats {
                features.push(repeated);
            }
        }))
    };
    let (whole, result) = (edited(false), edited(true));
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(result.ir().design.features, whole.ir().design.features);
    assert!(!whole.ir().design.features.is_empty());
    let losses = charged_kind(
        &result.report().losses,
        &SolidcraftLossCode::HistoryUndecoded.kind(),
    );
    assert_eq!(losses.len(), 1, "{losses:?}");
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
fn a_cut_after_a_feature_without_an_id_names_no_wrong_body() {
    let target = |id: Option<u64>| {
        let document = json!({
            "format": "solidcraft/57",
            "name": "Bodies",
            "units": "mm",
            "params": [],
            "features": [
                {"id": 1, "type": "box", "dx": "1", "dy": "1", "dz": "1"},
                {"id": id, "type": "box", "dx": "2", "dy": "2", "dz": "2"},
                {"id": 3, "type": "box", "dx": "3", "dy": "3", "dz": "3"},
                {"id": 4, "type": "remove", "bodies": ["Body3"]}
            ]
        });
        let result = decoded(serde_json::to_vec(&document).unwrap());
        let last = result.ir().design.features.last().unwrap();
        cadmpeg_core::serde_erase::json::to_value(last).unwrap()["definition"]["operation"]["value"]
            ["bodies"]["picks"]
            .clone()
    };
    let named = target(Some(2));
    assert_eq!(named["kind"], "named", "{named}");
    assert!(
        named.to_string().contains("solidcraft:design:feature#3"),
        "{named}"
    );
    assert_eq!(target(None)["kind"], "unread");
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

#[test]
fn a_feature_is_in_the_component_that_its_record_names() {
    let result = decoded(cached_design_editing(|document| {
        document["components"] = json!([{"id": 1, "name": "Part", "parent": 0}]);
        for feature in document["features"].as_array_mut().unwrap() {
            feature["component"] = json!(1);
        }
    }));
    let features = &result.ir().design.features;
    assert!(!features.is_empty());
    for feature in features {
        let component = feature
            .component
            .as_ref()
            .map(cadmpeg_ir::ids::ProductDefinitionId::as_str);
        assert_eq!(
            component,
            Some("solidcraft:design:product#1"),
            "{}",
            feature.id
        );
    }
}
