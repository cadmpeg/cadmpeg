// SPDX-License-Identifier: Apache-2.0
//! Decoding of sketches that were solved again after their last edit.
#![allow(clippy::indexing_slicing)]
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use serde_json::Value;

use crate::test_support::{fixture, review};

const GROWTH: f64 = 1.5;

/// The sketch of `plate-fillet` with each line grown by `GROWTH`.
fn grown(features: &mut Value) {
    for entity in features["features"][0]["entities"].as_array_mut().unwrap() {
        for (row, key) in [("geometry", "pntX"), ("geometry", "pntY")] {
            let value = entity[row][key].as_f64().unwrap_or(0.0) * GROWTH;
            entity[row][key] = json!(value);
        }
        for key in ["startParam", "endParam"] {
            let value = entity[key].as_f64().unwrap() * GROWTH;
            entity[key] = json!(value);
        }
    }
}

fn solution(features: &Value) -> Value {
    let sketch = &features["features"][0];
    let entities: Vec<Value> = sketch["entities"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entity| {
            let g = &entity["geometry"];
            json!({"jsonType":"BTSketchCurveSegmentInfo","sketchEntityType":"skLineSegment",
                "sketchEntityId":entity["entityId"],"startPointId":entity["startPointId"],
                "endPointId":entity["endPointId"],"startParameter":entity["startParam"],
                "endParameter":entity["endParam"],
                "geometry":{"position2d":{"x":g["pntX"],"y":g["pntY"]},
                    "direction2d":{"x":g["dirX"],"y":g["dirY"]}}})
        })
        .collect();
    json!({"sketches":[{"featureId":sketch["featureId"],"entities":entities}]})
}

#[test]
fn a_solved_sketch_decodes_like_an_edited_one() {
    let source = fixture("plate-fillet");
    let mut solved = Value::Null;
    let edited = review::edit(&source, |path, value| {
        if path.ends_with("/features.json") {
            grown(value);
            solved = solution(value);
        }
    });
    let outdated = review::members(&source, |members| {
        members.insert(
            "partstudios/studio/sketches.json".into(),
            json::to_vec(&solved).unwrap(),
        );
    });
    let [source, edited, outdated] =
        [&source, &edited, &outdated].map(|bytes| review::decode(bytes));
    let design = |result| review::wire(result)["design"].clone();
    assert_eq!(design(&outdated), design(&edited));
    assert_ne!(design(&outdated), design(&source));
    assert!(!outdated
        .report()
        .losses
        .iter()
        .any(|loss| crate::loss::OnshapeLossCode::SketchSolutionUnread.matches(loss)));
}
