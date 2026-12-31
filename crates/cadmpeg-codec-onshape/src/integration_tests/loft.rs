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
                    if body == "SURFACE" {
                        feature["parameters"].as_array_mut().unwrap().extend([
                            json!({"parameterId":"defaultSurfaceScope","value":true}),
                            json!({"parameterId":"booleanSurfaceScope","queries":[]}),
                        ]);
                    }
                }
            });
            let result = review::decode(&bytes);
            let loft = review::design_operation(result.ir(), "Corner round");
            assert_eq!(loft["kind"], "loft");
            assert_eq!(loft["value"]["sections"].as_array().unwrap().len(), 2);
            if body == "SURFACE" {
                let boolean = &loft["value"]["output"]["boolean"];
                if *operation == "NEW" {
                    assert_eq!(boolean["kind"], "new_body");
                } else {
                    assert_eq!(boolean["op"]["kind"], "sew");
                }
                assert!(result
                    .report()
                    .losses
                    .iter()
                    .all(|loss| !loss.message.contains("SurfaceScope")));
            }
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

#[test]
fn loft_sections_keep_each_sketch_in_array_order() {
    for count in [2, 3] {
        let bytes = review::edit(&fixture("plate-fillet"), |path, value| {
            if !path.ends_with("/features.json") {
                return;
            }
            let base = value["features"][0].clone();
            let mut features = Vec::new();
            let mut items = Vec::new();
            for index in 0..count {
                let name = format!("section-{index}");
                let mut sketch = base.clone();
                sketch["featureId"] = json!(name);
                features.push(sketch);
                items.push(json!({"parameters":[{"parameterId":"sheetProfileEntities",
                    "queries":[{"btType":"BTMIndividualSketchRegionQuery-140","featureId":name}]}]}));
            }
            items.reverse();
            features.push(
                json!({"featureId":"sections", "featureType":"loft", "parameters":[
                    {"parameterId":"bodyType","value":"SOLID"},
                    {"parameterId":"operationType","value":"NEW"},
                    {"parameterId":"sheetProfilesArray","items":items}
                ]}),
            );
            value["rollbackIndex"] = json!(features.len());
            value["features"] = json!(features);
        });
        let result = review::decode(&bytes);
        let operation = review::design_operation(result.ir(), "sections");
        assert_eq!(operation["kind"], "loft");
        let sections = operation["value"]["sections"].as_array().unwrap();
        assert_eq!(sections.len(), count);
        for (index, section) in sections.iter().enumerate() {
            assert!(section
                .to_string()
                .contains(&format!("sketch#section-{}", count - index - 1)));
        }
        assert!(!result.report().losses.iter().any(|loss| loss
            .message
            .contains("stored geometry replay is unresolved")));
        review::validate(result);
    }
}

#[test]
fn loft_end_magnitude_expression_binds_parameter_or_reports_loss() {
    let bytes = review::edit(&fixture("plate-fillet"), |path, value| {
        if !path.ends_with("/features.json") {
            return;
        }
        let profile = review::parameter(&mut value["features"][1], "entities")["queries"].clone();
        let item = json!({"parameters":[{"parameterId":"sheetProfileEntities","queries":profile}]});
        let feature = &mut value["features"][2];
        feature["featureType"] = json!("loft");
        feature["parameters"] = json!([
            {"parameterId":"bodyType","value":"SOLID"},
            {"parameterId":"operationType","value":"NEW"},
            {"parameterId":"sheetProfilesArray","items":[item.clone(),item]},
            {"parameterId":"startCondition","value":"DEFAULT"},
            {"parameterId":"endCondition","value":"NORMAL_TO_PROFILE"},
            {"parameterId":"endMagnitude","expression":"1 + 1","value":2.0,"units":""}
        ]);
    });
    let result = review::decode(&bytes);
    let loft = review::design_operation(result.ir(), "Corner round");
    assert_eq!(loft["kind"], "loft");
    let weight = &loft["value"]["sections"][1]["condition"]["value"]["weight"];
    let bound = weight["kind"] == "parameter";
    let lost = result.report().losses.iter().any(|loss| {
        loss.message.contains("endMagnitude")
            || loss.code.to_string() == "onshape/variable.evaluated"
    });
    assert!(
        bound || lost,
        "endMagnitude expression dropped without parameter or loss: {weight} {:?}",
        result.report().losses
    );
}

#[test]
fn loft_end_magnitude_negative_expression_refuses() {
    let bytes = review::edit(&fixture("plate-fillet"), |path, value| {
        if !path.ends_with("/features.json") {
            return;
        }
        let profile = review::parameter(&mut value["features"][1], "entities")["queries"].clone();
        let item = json!({"parameters":[{"parameterId":"sheetProfileEntities","queries":profile}]});
        let feature = &mut value["features"][2];
        feature["featureType"] = json!("loft");
        feature["parameters"] = json!([
            {"parameterId":"bodyType","value":"SOLID"},
            {"parameterId":"operationType","value":"NEW"},
            {"parameterId":"sheetProfilesArray","items":[item.clone(),item]},
            {"parameterId":"startCondition","value":"DEFAULT"},
            {"parameterId":"endCondition","value":"NORMAL_TO_PROFILE"},
            {"parameterId":"endMagnitude","expression":"1 - 2","value":-1.0,"units":""}
        ]);
    });
    let result = review::decode(&bytes);
    let operation = review::design_operation(result.ir(), "Corner round");
    assert_eq!(operation["kind"], "unresolved");
    assert!(result.report().losses.iter().any(|loss| loss
        .message
        .contains("positive scalar magnitude is required")));
}

#[test]
fn loft_sketch_curve_guide_projects_to_loft_guide() {
    let bytes = review::edit(&fixture("plate-fillet"), |path, value| {
        if !path.ends_with("/features.json") {
            return;
        }
        let sketch = &value["features"][0];
        let sketch_id = sketch["featureId"].as_str().unwrap().to_owned();
        let entity_id = sketch["entities"][0]["entityId"]
            .as_str()
            .unwrap()
            .to_owned();
        let profile = review::parameter(&mut value["features"][1], "entities")["queries"].clone();
        let item = json!({"parameters":[{"parameterId":"sheetProfileEntities","queries":profile}]});
        let mut guide_query = json!({});
        super::projection::replace_query(
            &mut guide_query,
            &json!({
                "entityType":"EDGE",
                "historyType":"CREATION",
                "queryType":"SKETCH_ENTITY",
                "operationId":[format!("{sketch_id}.wireOp")],
                "sketchEntityId":entity_id
            }),
        );
        let guide = json!({"parameters":[
            {"parameterId":"guideEntities","queries":[guide_query]},
            {"parameterId":"guideDerivativeType","value":"DEFAULT"}
        ]});
        let feature = &mut value["features"][2];
        feature["featureType"] = json!("loft");
        feature["parameters"] = json!([
            {"parameterId":"bodyType","value":"SOLID"},
            {"parameterId":"operationType","value":"NEW"},
            {"parameterId":"sheetProfilesArray","items":[item.clone(),item]},
            {"parameterId":"startCondition","value":"DEFAULT"},
            {"parameterId":"endCondition","value":"DEFAULT"},
            {"parameterId":"addGuides","value":true},
            {"parameterId":"trimGuidesByProfiles","value":true},
            {"parameterId":"guidesArray","items":[guide]}
        ]);
    });
    let result = review::decode(&bytes);
    let loft = review::design_operation(result.ir(), "Corner round");
    assert_eq!(loft["kind"], "loft", "{:?}", result.report().losses);
    assert_eq!(loft["value"]["guides"].as_array().unwrap().len(), 1);
}

#[test]
fn unreadable_middle_loft_section_keeps_its_place_as_unread() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::swept::SectionForm;
    use cadmpeg_ir::design::selection::Picks;
    let bytes = review::edit(&fixture("plate-fillet"), |path, value| {
        if !path.ends_with("/features.json") {
            return;
        }
        let base = value["features"][0].clone();
        let mut features = Vec::new();
        for name in ["section-0", "section-2"] {
            let mut sketch = base.clone();
            sketch["featureId"] = json!(name);
            features.push(sketch);
        }
        let item = |name: &str| {
            json!({"parameters":[{"parameterId":"sheetProfileEntities",
                "queries":[{"btType":"BTMIndividualSketchRegionQuery-140","featureId":name}]}]})
        };
        features.push(json!({
            "featureId":"sections",
            "featureType":"loft",
            "parameters":[
                {"parameterId":"bodyType","value":"SOLID"},
                {"parameterId":"operationType","value":"NEW"},
                {"parameterId":"sheetProfilesArray","items":[
                    item("section-0"),
                    item("missing-section"),
                    item("section-2")
                ]}
            ]
        }));
        value["rollbackIndex"] = json!(features.len());
        value["features"] = json!(features);
    });
    let result = review::decode(&bytes);
    let loft = result
        .ir()
        .design
        .features
        .iter()
        .find_map(|feature| match &feature.definition.operation {
            FeatureOperation::Loft(loft) => Some(loft),
            _ => None,
        })
        .unwrap_or_else(|| panic!("expected loft, got {:?}", result.report().losses));
    assert_eq!(loft.sections.len(), 3);
    assert!(matches!(
        &loft.sections[0].form,
        SectionForm::Profile(selection) if matches!(selection.picks, Picks::Named(_))
    ));
    assert!(matches!(
        &loft.sections[1].form,
        SectionForm::Profile(selection) if matches!(selection.picks, Picks::Unread)
    ));
    assert!(matches!(
        &loft.sections[2].form,
        SectionForm::Profile(selection) if matches!(selection.picks, Picks::Named(_))
    ));
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains("sheetProfilesArray[1]")));
    review::validate(result);
}
