// SPDX-License-Identifier: Apache-2.0
//! A CC0 Fusion API save of one Cut through bodies of two components.

use std::collections::BTreeSet;

use serde_json::Value;

use crate::loss::F3dLossCode;
use crate::test_support::design_facts::{operation, resolved_bodies, rows, wire};

/// The one body that the Cut `feature` takes material from.
fn target(feature: &Value) -> String {
    let boolean = &operation(feature, "extrude")["output"]["boolean"];
    assert_eq!(boolean["op"]["kind"], "cut", "{feature}");
    let [body] = <[String; 1]>::try_from(resolved_bodies(&boolean["targets"])).expect("one body");
    body
}

#[test]
fn a_cut_through_two_components_is_one_feature_for_each_component() {
    // Fusion: one timeline item Extrude2. Component A lists an Extrude2 with
    // d5 and d6, and component B an Extrude2 with d7 and d8.
    let result = super::corpus_decode(include_bytes!(
        "../../../../corpus/f3d/extrude_cut_two_components.f3d"
    ));
    let ir = wire(result.ir());
    let [timeline] = rows(&ir["design"]["containers"]) else {
        panic!("one timeline");
    };
    let cuts = rows(&timeline["value"]["members"])
        .iter()
        .filter_map(|member| {
            rows(&ir["design"]["features"])
                .iter()
                .find(|feature| feature["id"] == member["value"])
        })
        .filter(|feature| feature["name"] == "Extrude2")
        .collect::<Vec<_>>();
    let [first, second] = cuts.as_slice() else {
        panic!("two cuts: {cuts:#?}");
    };
    let members = rows(&timeline["value"]["members"]);
    let [.., before_last, last] = members else {
        panic!("two members");
    };
    assert_eq!(before_last["value"], first["id"]);
    assert_eq!(last["value"], second["id"]);
    assert_ne!(first["component"], second["component"]);
    assert_ne!(target(first), target(second));

    for (cut, names) in [(first, ["d5", "d6"]), (second, ["d7", "d8"])] {
        let owned = rows(&ir["design"]["parameters"])
            .iter()
            .filter(|parameter| parameter["owner"]["value"] == cut["id"])
            .filter_map(|parameter| parameter["name"].as_str())
            .collect::<BTreeSet<_>>();
        assert_eq!(owned, BTreeSet::from(names));
    }

    // The state after the first cut changes the body of the second one only.
    let state = rows(&ir["design"]["evaluations"])
        .iter()
        .find(|evaluation| evaluation["of"]["value"]["value"]["value"] == first["id"])
        .expect("the state after the first cut");
    let brep = |body: &str| body.rsplit_once(':').expect("a body id").0.to_owned();
    let removed = rows(&state["content"]["delta"]["removed"])
        .iter()
        .filter(|record| record["kind"] == "face")
        .collect::<Vec<_>>();
    assert!(!removed.is_empty(), "{state}");
    for record in removed {
        let id = record["value"].as_str().expect("a record");
        assert!(id.starts_with(&brep(&target(second))), "{record}");
    }

    let incomplete = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::FeatureBodyHistoryIncomplete.kind())
        .collect::<Vec<_>>();
    assert!(incomplete.is_empty(), "{incomplete:#?}");
}
