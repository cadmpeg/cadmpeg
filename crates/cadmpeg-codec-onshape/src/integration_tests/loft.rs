// SPDX-License-Identifier: Apache-2.0
use crate::test_support::{fixture, review};
use cadmpeg_core::json;

#[test]
fn unresolved_loft_retains_ordered_parameters_and_names_the_missing_semantics() {
    let bytes = review::edit(&fixture("plate-fillet"), |path, value| {
        if path.ends_with("/features.json") {
            let feature = &mut value["features"][2];
            feature["featureType"] = json!("loft");
            feature["parameters"] = json!([
                {"parameterId":"profiles","items":[
                    {"parameters":[{"parameterId":"profile","expression":"second"}]},
                    {"parameters":[{"parameterId":"profile","expression":"first"}]}
                ]},
                {"parameterId":"guides","expression":"guide"},
                {"parameterId":"startCondition","value":"synthetic-start"},
                {"parameterId":"endCondition","value":"synthetic-end"}
            ]);
        }
    });
    let result = review::decode(&bytes);
    let operation = review::design_operation(result.ir(), "Corner round");
    assert_eq!(operation["kind"], "unresolved");
    assert_eq!(operation["value"]["family"], "loft");
    let options = &operation["value"]["native_options"];
    let text = |value: &str| json!({"kind":"text","value":{"kind":"literal","value":value}});
    assert_eq!(
        options["onshape:profiles"],
        json!({"kind":"list","value":[text("second"),text("first")]})
    );
    assert_eq!(options["onshape:guides"], text("guide"));
    assert_eq!(options["onshape:startCondition"], text("synthetic-start"));
    assert_eq!(options["onshape:endCondition"], text("synthetic-end"));
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.to_string() == "onshape/loft.not-supported"
            && loss.message.contains("bodyType")));
    review::validate(result);
}

#[test]
fn loft_profiles_map_body_and_boolean_forms() {
    for (body, operations) in [
        ("SOLID", &["NEW", "ADD", "REMOVE", "INTERSECT"][..]),
        ("SURFACE", &["NEW", "ADD"][..]),
    ] {
        for operation in operations {
            let bytes = review::edit(&fixture("plate-fillet"), |path, value| {
                if path.ends_with("/features.json") {
                    let profile =
                        review::parameter(&mut value["features"][1], "entities")["queries"].clone();
                    let (array, key, op) = if body == "SOLID" {
                        (
                            "sheetProfilesArray",
                            "sheetProfileEntities",
                            "operationType",
                        )
                    } else {
                        (
                            "wireProfilesArray",
                            "wireProfileEntities",
                            "surfaceOperationType",
                        )
                    };
                    let item = json!({"parameters":[{"parameterId":key,"queries":profile}]});
                    let feature = &mut value["features"][2];
                    feature["featureType"] = json!("loft");
                    feature["parameters"] = json!([
                        {"parameterId":"bodyType","value":body},
                        {"parameterId":op,"value":operation},
                        {"parameterId":array,"items":[item.clone(),item]},
                        {"parameterId":"startCondition","value":"DEFAULT"},
                        {"parameterId":"endCondition","value":"NORMAL_TO_PROFILE"},
                        {"parameterId":"endMagnitude","value":2.0,"units":""}
                    ]);
                }
            });
            let result = review::decode(&bytes);
            let loft = review::design_operation(result.ir(), "Corner round");
            assert_eq!(loft["kind"], "loft");
            assert_eq!(loft["value"]["sections"].as_array().unwrap().len(), 2);
            assert_eq!(
                loft["value"]["output"]["body"]["kind"],
                if body == "SOLID" { "solid" } else { "sheet" }
            );
            assert_eq!(
                loft["value"]["sections"][1]["condition"]["kind"],
                "normal_to_profile"
            );
            assert_eq!(
                loft["value"]["sections"][1]["condition"]["value"]["weight"]["value"],
                2.0
            );
            review::validate(result);
        }
    }
}
