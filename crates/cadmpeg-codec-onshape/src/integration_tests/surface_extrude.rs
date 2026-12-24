// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::indexing_slicing)]
use super::projection::{replace_query, stored_thin};
use crate::loss::OnshapeLossCode;
use crate::reader::id;
use crate::test_support::fixture;
use crate::test_support::review::{decode, design_operation, edit, members, parameter, validate};
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::codec::DecodeResult;
use serde_json::Value;

const STUDIO: &str = "partstudios/studio";

fn edge(entity: &str) -> Value {
    let mut query = json!({});
    replace_query(
        &mut query,
        &json!({"entityType":"EDGE","historyType":"CREATION","queryType":"SKETCH_ENTITY",
            "operationId":["Base sketch.wireOp"],"sketchEntityId":entity}),
    );
    query
}

fn as_surface(feature: &mut Value, operation: &str) {
    parameter(feature, "bodyType")["value"] = json!("SURFACE");
    let boolean = parameter(feature, "operationType");
    boolean["parameterId"] = json!("surfaceOperationType");
    boolean["value"] = json!(operation);
}

/// A blind surface extrude of an open two-line chain, or of a circle.
fn surface(open: bool, symmetric: bool, operation: &str) -> Vec<u8> {
    edit(&stored_thin(false, false, false), |path, response| {
        if !path.ends_with("features.json") {
            return;
        }
        let entities = if open {
            json!([
                {"btType":"BTMSketchCurveSegment-155","entityId":"line0",
                    "startPointId":"line0.start","endPointId":"line0.end",
                    "startParam":0,"endParam":0.02,
                    "geometry":{"btType":"BTCurveGeometryLine-117",
                        "pntX":0,"pntY":0,"dirX":1.0,"dirY":0.0}},
                {"btType":"BTMSketchCurveSegment-155","entityId":"line1",
                    "startPointId":"line1.start","endPointId":"line1.end",
                    "startParam":0,"endParam":0.01,
                    "geometry":{"btType":"BTCurveGeometryLine-117",
                        "pntX":0.02,"pntY":0,"dirX":0.0,"dirY":1.0}}
            ])
        } else {
            response["features"][0]["entities"].clone()
        };
        response["features"][0]["entities"] = entities;
        let feature = &mut response["features"][1];
        as_surface(feature, operation);
        let profile = parameter(feature, "wallShape");
        profile["parameterId"] = json!("surfaceEntities");
        profile["queries"] = if open {
            json!([edge("line0"), edge("line1")])
        } else {
            json!([edge("circle")])
        };
        let parameters = feature["parameters"].as_array_mut().unwrap();
        parameters.retain(|row| row["parameterId"] != "symmetric");
        parameters.push(json!({"parameterId":"symmetric","value":symmetric}));
    })
}

fn charges(result: &DecodeResult, code: OnshapeLossCode, text: &str) -> bool {
    result
        .report()
        .losses
        .iter()
        .any(|loss| code.matches(loss) && loss.message.contains(text))
}

#[test]
fn surface_curves_keep_sheet_output_and_span() {
    for (open, curves) in [(true, vec!["line0", "line1"]), (false, vec!["circle"])] {
        for symmetric in [true, false] {
            let result = decode(&surface(open, symmetric, "NEW"));
            let operation = design_operation(result.ir(), "Plate");
            assert_eq!(operation["kind"], "extrude", "{:?}", result.report().losses);
            let extrude = &operation["value"];
            assert_eq!(extrude["output"]["body"]["kind"], "sheet");
            assert_eq!(extrude["output"]["boolean"]["kind"], "new_body");
            let profile = extrude["profile"].to_string();
            for curve in &curves {
                let curve = id("entity", &format!("Base sketch/{curve}"));
                assert!(profile.contains(&curve), "{profile}");
            }
            let span = &extrude["span"];
            if symmetric {
                assert_eq!(span["kind"], "symmetric");
                assert_eq!(span["measure"], "total");
            } else {
                assert_eq!(span["kind"], "between");
                assert_eq!(span["start"]["kind"], "at_origin");
                assert_eq!(span["end"]["kind"], "amount");
            }
            assert!(!charges(&result, OnshapeLossCode::HistoryNotSupported, ""));
            validate(result);
        }
    }
}

#[test]
fn added_surface_curves_are_sewn_into_their_sheets() {
    for open in [true, false] {
        let result = decode(&surface(open, false, "ADD"));
        let operation = design_operation(result.ir(), "Plate");
        assert_eq!(operation["kind"], "extrude", "{:?}", result.report().losses);
        let output = &operation["value"]["output"];
        assert_eq!(output["body"]["kind"], "sheet");
        assert_eq!(output["boolean"]["kind"], "apply");
        assert_eq!(output["boolean"]["op"]["kind"], "sew");
    }
}

#[test]
fn unsupported_surface_forms_keep_their_own_reason() {
    let profile = |queries: Value| {
        edit(&surface(true, false, "NEW"), |path, response| {
            if path.ends_with("features.json") {
                parameter(&mut response["features"][1], "surfaceEntities")["queries"] =
                    queries.clone();
            }
        })
    };
    let point = edit(&profile(json!([edge("point")])), |path, response| {
        if path.ends_with("features.json") {
            response["features"][0]["entities"]
                .as_array_mut()
                .unwrap()
                .push(json!({"btType":"BTMSketchPoint-158","entityId":"point",
                    "x":0.03,"y":0.04}));
        }
    });
    for (bytes, reason) in [
        (point, "the selected sketch entity is not a curve"),
        (
            profile(json!([{"btType":"BTMIndividualQuery-138","deterministicIds":["face"]}])),
            "deterministic sketch-region subsets are not supported yet",
        ),
    ] {
        let result = decode(&bytes);
        assert_eq!(
            design_operation(result.ir(), "Plate")["kind"],
            "unresolved",
            "{reason}"
        );
        assert!(
            result
                .report()
                .losses
                .iter()
                .any(|loss| loss.message.contains(reason)),
            "{reason}: {:?}",
            result.report().losses
        );
    }
}

#[test]
fn a_whole_sketch_surface_profile_keeps_both_surface_operations() {
    for (operation, boolean) in [("NEW", "new_body"), ("ADD", "apply")] {
        let bytes = edit(&fixture("plate-fillet"), |path, response| {
            if !path.ends_with("features.json") {
                return;
            }
            response["features"].as_array_mut().unwrap().truncate(2);
            response["rollbackIndex"] = json!(2);
            let feature = &mut response["features"][1];
            as_surface(feature, operation);
            parameter(feature, "entities")["parameterId"] = json!("surfaceEntities");
        });
        let result = decode(&bytes);
        let design = design_operation(result.ir(), "Plate");
        assert_eq!(design["kind"], "extrude", "{:?}", result.report().losses);
        assert_eq!(design["value"]["output"]["boolean"]["kind"], boolean);
    }
}

/// A sheet extrude, `between`, and a split of `target` by the sheet. `states` lists the bodies
/// before each feature that follows the sheet extrude.
fn split(suppressed: bool, between: &[Value], states: &[&[&str]]) -> DecodeResult {
    let bytes = members(&surface(true, false, "NEW"), |members| {
        let path = format!("{STUDIO}/features.json");
        let mut response: Value = json::from_slice(&members[&path]).unwrap();
        let features = response["features"].as_array_mut().unwrap();
        features[1]["suppressed"] = json!(suppressed);
        features.extend(between.iter().cloned());
        let mut tool = json!({"btType":"BTMIndividualQuery-138","deterministicIds":["sheet"]});
        replace_query(
            &mut tool,
            &json!({"entityType":"BODY","historyType":"CREATION","queryType":"SWEPT_BODY",
                "operationId":["Plate.opExtrude"]}),
        );
        features.push(json!({
            "btType":"BTMFeature-134","featureId":"Cut","name":"Cut","featureType":"splitPart",
            "parameters":[
                {"parameterId":"splitType","value":"PART"},
                {"parameterId":"targets","queries":[
                    {"btType":"BTMIndividualQuery-138","deterministicIds":["target"]}]},
                {"parameterId":"tool","queries":[tool]}
            ]
        }));
        let count = features.len();
        response["rollbackIndex"] = json!(count);
        members.insert(path, json::to_vec(&response).unwrap());
        let ordinals: Vec<usize> = (2..).take(states.len()).collect();
        members.insert(
            format!("{STUDIO}/bodydetails/index.json"),
            json::to_vec(&ordinals).unwrap(),
        );
        for (ordinal, bodies) in ordinals.iter().zip(states) {
            let bodies: Vec<Value> = bodies
                .iter()
                .map(|body| json!({"id":body,"faces":[],"edges":[],"vertices":[]}))
                .collect();
            members.insert(
                format!("{STUDIO}/bodydetails/{ordinal}.json"),
                json::to_vec(&json!({"bodies":bodies,
                    "microversionId":{"theId":"synthetic-microversion"}}))
                .unwrap(),
            );
        }
    });
    decode(&bytes)
}

#[test]
fn a_sheet_body_at_the_input_splits_its_target() {
    let result = split(false, &[], &[&["target", "sheet"]]);
    let operation = design_operation(result.ir(), "Cut");
    assert_eq!(operation["kind"], "split", "{:?}", result.report().losses);
    assert_eq!(operation["value"]["mode"]["kind"], "by_tools");
    assert_eq!(operation["value"]["mode"]["method"]["kind"], "intersect");
    assert!(operation["value"]["mode"]["tools"]
        .to_string()
        .contains("sheet"));
    assert!(!charges(
        &result,
        OnshapeLossCode::SplitToolStateAssumed,
        ""
    ));
    assert!(charges(
        &result,
        OnshapeLossCode::SplitConsumedToolRetained,
        "sheet"
    ));
    validate(result);
}

#[test]
fn states_that_never_list_the_sheet_charge_its_assumed_presence() {
    let result = split(false, &[], &[&["target"]]);
    assert_eq!(
        design_operation(result.ir(), "Cut")["kind"],
        "split",
        "{:?}",
        result.report().losses
    );
    assert!(charges(
        &result,
        OnshapeLossCode::SplitToolStateAssumed,
        "Cut"
    ));
    validate(result);
}

#[test]
fn a_sheet_that_is_consumed_or_never_created_is_no_split_tool() {
    let delete = json!({
        "btType":"BTMFeature-134","featureId":"Remove","name":"Remove",
        "featureType":"deleteBodies","parameters":[
            {"parameterId":"entities","queries":[
                {"btType":"BTMIndividualQuery-138","deterministicIds":["sheet"]}]}
        ]
    });
    for result in [
        split(false, &[delete], &[&["target", "sheet"], &["target"]]),
        split(true, &[], &[&["target"]]),
    ] {
        assert_eq!(design_operation(result.ir(), "Cut")["kind"], "unresolved");
        assert!(charges(
            &result,
            OnshapeLossCode::SplitDeleteFaceNotSupported,
            "tool: "
        ));
    }
}
