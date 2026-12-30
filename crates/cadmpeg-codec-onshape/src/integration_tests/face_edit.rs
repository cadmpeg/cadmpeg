// SPDX-License-Identifier: Apache-2.0
use crate::test_support::{fixture, review};
use cadmpeg_core::json;
use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::body::{MoveFaces, TransformStep};

fn bundle(mode: &str, output: &str, limit: &str, reverse: bool) -> Vec<u8> {
    review::edit(&fixture("plate-fillet"), |path, value| {
        if path.ends_with("/features.json") {
            value["features"][2]["featureType"] = json!("moveFace");
            value["features"][2]["parameters"] = json!([
                {"parameterId":"outputType","value":output},
                {"parameterId":"moveFaceType","value":mode},
                {"parameterId":"limitType","value":limit},
                {"parameterId":"oppositeDirection","value":reverse},
                {"parameterId":"moveFaces","queries":[{"deterministicIds":["face"]}]},
                {"parameterId":"direction","queries":[{"deterministicIds":["upright"]}]},
                {"parameterId":"axis","queries":[{"deterministicIds":["upright"]}]},
                {"parameterId":"offsetDistance","expression":"3 mm"},
                {"parameterId":"translationDistance","expression":"7 mm"},
                {"parameterId":"angle","expression":"90 deg"}
            ]);
        }
    })
}

#[test]
fn face_offset_moves_along_signed_normal() {
    for reverse in [false, true] {
        let result = review::decode(&bundle("OFFSET", "MOVE", "BLIND", reverse));
        let operation = &result
            .ir()
            .design
            .features
            .iter()
            .find(|f| matches!(f.definition.operation, FeatureOperation::Offset(_)))
            .unwrap()
            .definition
            .operation;
        let FeatureOperation::Offset(offset) = operation else {
            panic!("unexpected branch")
        };
        let Some(Dimension::Literal(distance)) = &offset.sets[0].distance else {
            panic!("literal offset")
        };
        assert_eq!(distance.get(), if reverse { -3.0 } else { 3.0 });
        review::validate(result);
    }
}

fn moved_faces(result: &DecodeResult) -> &MoveFaces {
    result
        .ir()
        .design
        .features
        .iter()
        .find_map(|f| match &f.definition.operation {
            FeatureOperation::MoveFaces(m) => Some(m),
            _ => None,
        })
        .unwrap()
}

#[test]
fn face_translation_uses_direction_and_blind_distance() {
    let result = review::decode(&bundle("TRANSLATE", "MOVE", "BLIND", true));
    let moved = moved_faces(&result);
    let TransformStep::Translate {
        direction,
        distance: Some(Dimension::Literal(distance)),
    } = &moved.transformation.steps[0]
    else {
        panic!("translation")
    };
    assert_eq!(distance.get(), -7.0);
    assert!(direction.resolved.is_some());
    review::validate(result);
}

#[test]
fn face_rotation_uses_axis_and_signed_angle() {
    let result = review::decode(&bundle("ROTATE", "MOVE", "BLIND", true));
    let moved = moved_faces(&result);
    let TransformStep::Rotate {
        axis,
        angle: Some(Dimension::Literal(angle)),
    } = &moved.transformation.steps[0]
    else {
        panic!("rotation")
    };
    assert!((angle.get() + std::f64::consts::FRAC_PI_2).abs() < 1e-12);
    assert!(axis.resolved.is_some());
    review::validate(result);
}

#[test]
fn face_creation_and_entity_limits_retain_native_controls() {
    for (output, limit) in [("CREATE", "BLIND"), ("MOVE", "UP_TO_ENTITY")] {
        let result = review::decode(&bundle("TRANSLATE", output, limit, false));
        let operation = review::design_operation(result.ir(), "Corner round");
        assert_eq!(review::family(&operation), Some("move_faces"));
        let stored = operation["value"]["native_options"].to_string();
        for text in [output, limit, "7 mm"] {
            assert!(stored.contains(text), "{stored}");
        }
        assert!(result
            .report()
            .losses
            .iter()
            .any(|l| l.code.to_string() == "onshape/move-face.native"));
        review::validate(result);
    }
}

#[test]
fn formula_face_motion_amounts_keep_their_parameter_and_direction() {
    use crate::test_support::projection::{variable, with_variables};
    for (mode, key, unit, path) in [
        ("OFFSET", "offsetDistance", "mm", "/value/sets/0/distance"),
        (
            "TRANSLATE",
            "translationDistance",
            "mm",
            "/value/transformation/steps/0/value/distance",
        ),
        (
            "ROTATE",
            "angle",
            "deg",
            "/value/transformation/steps/0/value/angle",
        ),
    ] {
        for reverse in [false, true] {
            let (kind, base) = if unit == "deg" {
                ("ANGLE", "angleValue")
            } else {
                ("LENGTH", "lengthValue")
            };
            let bytes = with_variables(
                &fixture("plate-fillet"),
                &[variable(
                    "gap-variable",
                    "gap",
                    kind,
                    base,
                    &format!("3 {unit}"),
                )],
                |response| {
                    let feature = &mut response["features"][2];
                    feature["featureType"] = json!("moveFace");
                    feature["parameters"] = json!([
                        {"parameterId":"outputType","value":"MOVE"},
                        {"parameterId":"moveFaceType","value":mode},
                        {"parameterId":"limitType","value":"BLIND"},
                        {"parameterId":"oppositeDirection","value":reverse},
                        {"parameterId":"moveFaces","queries":[{"deterministicIds":["face"]}]},
                        {"parameterId":"direction","queries":[{"deterministicIds":["upright"]}]},
                        {"parameterId":"axis","queries":[{"deterministicIds":["upright"]}]},
                        {"parameterId":"offsetDistance","expression":"3 mm"},
                        {"parameterId":"translationDistance","expression":"7 mm"},
                        {"parameterId":"angle","expression":"90 deg"}
                    ]);
                    for parameter in feature["parameters"].as_array_mut().unwrap() {
                        if parameter["parameterId"] == key {
                            parameter["expression"] = json!("#gap * 2");
                        }
                    }
                },
            );
            let result = review::decode(&bytes);
            let design = cadmpeg_core::serde_erase::json::to_value(&result.ir().design).unwrap();
            let owned = design["parameters"]
                .as_array()
                .unwrap()
                .iter()
                .find(|parameter| {
                    parameter["source_settings"]["onshape:source_expression"]["value"]["value"]
                        == "#gap * 2"
                })
                .unwrap()
                .clone();
            let operation = design["features"]
                .as_array()
                .unwrap()
                .iter()
                .map(|feature| &feature["definition"]["operation"])
                .find(|operation| {
                    operation["kind"] == "offset" || operation["kind"] == "move_faces"
                })
                .unwrap();
            assert_eq!(
                operation.pointer(path).unwrap(),
                &json!({"kind": if reverse { "negated" } else { "parameter" }, "value": owned["id"]}),
                "{mode}"
            );
            review::validate(result);
        }
    }
}

#[test]
fn moved_face_keeps_the_rollback_surface_witness() {
    for mode in ["OFFSET", "TRANSLATE", "ROTATE"] {
        let bytes = review::edit(&bundle(mode, "MOVE", "BLIND", false), |path, value| {
            if path.ends_with("bodydetails/2.json") {
                value["bodies"][0]["faces"] = json!([{"id":"face","loops":[],
                    "surface":{"type":"PLANE","origin":{"x":0.0,"y":0.0,"z":0.002},
                    "normal":{"x":0.0,"y":0.0,"z":1.0}}}]);
            }
        });
        let result = review::decode(&bytes);
        let operation = review::design_operation(result.ir(), "Corner round");
        let faces = if mode == "OFFSET" {
            &operation["value"]["sets"][0]["faces"]
        } else {
            &operation["value"]["faces"]
        };
        assert_eq!(
            faces["picks"]["value"][0]["witness"]["point"],
            json!({"x":0.0,"y":0.0,"z":2.0})
        );
        assert_eq!(
            faces["picks"]["value"][0]["witness"]["direction"],
            json!({"x":0.0,"y":0.0,"z":1.0})
        );
        review::validate(result);
    }
}
