// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves of one timeline item that edits bodies of several
//! components, one of them turned.

use std::collections::BTreeSet;

use cadmpeg_ir::DecodeResult;
use serde_json::Value;

use crate::loss::F3dLossCode;
use crate::test_support::design_facts::{operation, resolved_bodies, rows, wire};

/// The last `count` members of the one timeline, which are the features named
/// `name`.
fn last_features<'a>(ir: &'a Value, name: &str, count: usize) -> Vec<&'a Value> {
    let [timeline] = rows(&ir["design"]["containers"]) else {
        panic!("one timeline");
    };
    let members = rows(&timeline["value"]["members"]);
    let (positions, features): (Vec<_>, Vec<_>) = members
        .iter()
        .enumerate()
        .filter_map(|(position, member)| {
            let feature = rows(&ir["design"]["features"])
                .iter()
                .find(|feature| feature["id"] == member["value"])?;
            (feature["name"] == name).then_some((position, feature))
        })
        .unzip();
    let expected = (members.len() - count..members.len()).collect::<Vec<_>>();
    assert_eq!(positions, expected);
    features
}

/// The names of the parameters that `feature` owns.
fn parameters<'a>(ir: &'a Value, feature: &Value) -> BTreeSet<&'a str> {
    rows(&ir["design"]["parameters"])
        .iter()
        .filter(|parameter| parameter["owner"]["value"] == feature["id"])
        .filter_map(|parameter| parameter["name"].as_str())
        .collect()
}

/// The one body that the scope of `feature` changes.
fn changed_body(result: &DecodeResult, feature: &Value) -> String {
    let native = crate::test_support::native_fixture::f3d_native(result.ir());
    let scope = native
        .design_parameter_scopes
        .iter()
        .find(|scope| feature["native_ref"] == scope.id.as_str())
        .expect("the scope of the feature");
    let [body] = scope.output_bodies.as_slice() else {
        panic!("one changed body: {:?}", scope.output_bodies);
    };
    body.as_str().to_owned()
}

/// The ids of the faces of `body` in the current model.
fn faces_of(ir: &Value, body: &str) -> BTreeSet<String> {
    let owner = |list: &str, id: &Value, field: &str| {
        rows(&ir["geometry"][list])
            .iter()
            .find(|record| record["id"] == *id)
            .unwrap_or_else(|| panic!("{list} {id}"))[field]
            .clone()
    };
    rows(&ir["geometry"]["faces"])
        .iter()
        .filter(|face| {
            let region = owner("shells", &face["shell"], "region");
            owner("regions", &region, "body") == body
        })
        .map(|face| face["id"].as_str().expect("a face id").to_owned())
        .collect()
}

/// Checks that `features` belong to different components, that the state after
/// each of them but the last lacks faces of the body that the next one
/// changes and no face of another body, and that no change of a body lacks a
/// feature. Every one of them adds faces to its body.
fn assert_split(result: &DecodeResult, ir: &Value, features: &[&Value]) {
    let components = features
        .iter()
        .map(|feature| feature["component"].as_str().expect("a component"))
        .collect::<BTreeSet<_>>();
    assert_eq!(components.len(), features.len());
    for pair in features.windows(2) {
        let state = rows(&ir["design"]["evaluations"])
            .iter()
            .find(|evaluation| evaluation["of"]["value"]["value"]["value"] == pair[0]["id"])
            .expect("the state after the feature");
        let lacking = rows(&state["content"]["delta"]["removed"])
            .iter()
            .filter(|record| record["kind"] == "face")
            .map(|record| record["value"].as_str().expect("a face id").to_owned())
            .collect::<BTreeSet<_>>();
        assert!(!lacking.is_empty(), "{state}");
        let next = faces_of(ir, &changed_body(result, pair[1]));
        assert!(lacking.is_subset(&next), "{lacking:?} {next:?}");
    }
    let incomplete = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::FeatureBodyHistoryIncomplete.kind())
        .collect::<Vec<_>>();
    assert!(incomplete.is_empty(), "{incomplete:#?}");
}

#[test]
fn a_cut_through_three_components_is_one_feature_for_each_component() {
    // Fusion: one timeline item Extrude2, and an Extrude2 with parameters of
    // its own in each of A, B and C. B is turned by 90 degrees.
    let result = super::corpus_decode(include_bytes!(
        "../../../../corpus/f3d/extrude_cut_three_components.f3d"
    ));
    let ir = wire(result.ir());
    let cuts = last_features(&ir, "Extrude2", 3);
    assert_split(&result, &ir, &cuts);
    for (cut, names) in cuts
        .iter()
        .zip([["d7", "d8"], ["d9", "d10"], ["d11", "d12"]])
    {
        assert_eq!(parameters(&ir, cut), BTreeSet::from(names));
        let boolean = &operation(cut, "extrude")["output"]["boolean"];
        assert_eq!(boolean["op"]["kind"], "cut", "{cut}");
        assert_eq!(
            resolved_bodies(&boolean["targets"]),
            [changed_body(&result, cut)]
        );
    }
}

#[test]
fn a_fillet_on_edges_of_two_components_is_one_feature_for_each_component() {
    // Fusion: one timeline item Fillet1, and a Fillet1 with a radius of its
    // own in A (d6) and in the turned B (d8).
    let result = super::corpus_decode(include_bytes!(
        "../../../../corpus/f3d/fillet_two_components.f3d"
    ));
    let ir = wire(result.ir());
    let fillets = last_features(&ir, "Fillet1", 2);
    assert_split(&result, &ir, &fillets);
    for (fillet, radius) in fillets.iter().zip(["d6", "d8"]) {
        operation(fillet, "fillet");
        assert!(parameters(&ir, fillet).contains(radius), "{fillet}");
    }
}
