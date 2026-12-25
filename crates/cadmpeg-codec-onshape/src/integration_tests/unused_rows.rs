// SPDX-License-Identifier: Apache-2.0
//! Rows that the stored options of a feature leave without an effect, and sizes out of range.
use crate::loss::OnshapeLossCode;
use crate::test_support::{fixture, projection, review};
use cadmpeg_core::json;
use cadmpeg_ir::codec::DecodeResult;
use serde_json::Value;

/// `name` with each of `rows` put in place of the parameter of that id in the
/// feature `feature`, and a length variable `#v` and an angle variable `#a`.
fn with_rows(name: &str, feature: &str, rows: &[Value]) -> DecodeResult {
    let bytes = projection::with_variables(
        &fixture(name),
        &[
            projection::variable("length-variable", "v", "LENGTH", "lengthValue", "1 mm"),
            projection::variable("angle-variable", "a", "ANGLE", "angleValue", "10 deg"),
        ],
        |response| {
            let feature = response["features"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|row| row["featureId"] == feature)
                .unwrap();
            let parameters = feature["parameters"].as_array_mut().unwrap();
            for row in rows {
                parameters.retain(|p| p["parameterId"] != row["parameterId"]);
                parameters.push(row.clone());
            }
        },
    );
    review::decode(&bytes)
}

fn evaluated(result: &DecodeResult) -> Vec<&str> {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| OnshapeLossCode::VariableEvaluated.matches(loss))
        .map(|loss| loss.message.as_str())
        .collect()
}

#[test]
fn a_variable_in_a_row_without_effect_names_no_loss() {
    for (name, feature, rows) in [
        (
            "plate-fillet",
            "Plate",
            vec![
                json!({"parameterId":"hasDraft","value":false}),
                json!({"parameterId":"draftAngle","expression":"#a","value":0.17}),
            ],
        ),
        (
            "hole-forms",
            "Counterbore",
            vec![json!({"parameterId":"tipAngle","expression":"#a","value":0.17})],
        ),
        (
            "hole-forms",
            "Tapped",
            vec![json!({"parameterId":"cBoreDepth","expression":"#v","value":0.001})],
        ),
    ] {
        let result = with_rows(name, feature, &rows);
        assert_eq!(evaluated(&result), Vec::<&str>::new(), "{rows:?}");
        review::validate(result);
    }
}

#[test]
fn a_versioned_hole_row_supersedes_the_variable_of_its_legacy_row() {
    let rows = |legacy: &str, versioned: &str| {
        [
            json!({"parameterId":"isV2","value":true}),
            json!({"parameterId":"holeDiameter","expression":legacy,"value":0.003}),
            json!({"parameterId":"holeDiameterV2","expression":versioned,"value":0.003}),
        ]
    };
    let result = with_rows("hole-forms", "Counterbore", &rows("#v", "3 mm"));
    assert_eq!(evaluated(&result), Vec::<&str>::new());
}

#[test]
fn a_chamfer_without_a_stated_type_keeps_its_width() {
    let bytes = review::edit(&fixture("plate-fillet"), |path, value| {
        if path.ends_with("/features.json") {
            let feature = &mut value["features"][2];
            feature["featureType"] = json!("chamfer");
            let parameters = feature["parameters"].as_array_mut().unwrap();
            parameters.truncate(1);
            parameters.push(json!({"parameterId":"width","expression":"1 mm"}));
        }
    });
    let result = review::decode(&bytes);
    let operation = review::design_operation(result.ir(), "Corner round");
    let refused = result
        .report()
        .losses
        .iter()
        .any(|loss| OnshapeLossCode::HistoryNotSupported.matches(loss));
    assert_eq!(
        (operation["kind"].as_str(), refused),
        (Some("chamfer"), false),
        "{:?}",
        result.report().losses
    );
}

#[test]
fn a_width_fillet_does_not_read_its_unused_radius() {
    let result = with_rows(
        "plate-fillet",
        "Corner round",
        &[
            json!({"parameterId":"blendControlType","value":"WIDTH"}),
            json!({"parameterId":"width","expression":"2 mm"}),
            json!({"parameterId":"radius","expression":"#missing"}),
        ],
    );
    assert_eq!(
        review::design_operation(result.ir(), "Corner round")["kind"],
        "fillet"
    );
    assert!(
        !result
            .report()
            .losses
            .iter()
            .any(|loss| OnshapeLossCode::HistoryNotSupported.matches(loss)),
        "{:?}",
        result.report().losses
    );
    review::validate(result);
}

#[test]
fn an_unused_empty_part_selection_does_not_refuse_a_face_removal_shell() {
    let bytes = super::shell::shell_bundle(|parameters| {
        parameters.push(json!({"parameterId":"parts","queries":[]}));
    });
    let result = review::decode(&bytes);
    assert_eq!(
        review::design_operation(result.ir(), "Corner round")["kind"],
        "shell"
    );
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| OnshapeLossCode::ShellNotSupported.matches(loss)));
    review::validate(result);
}

/// Whether the operation of `feature` is refused over the value of `key`.
fn refused(result: &DecodeResult, feature: &str, key: &str) -> bool {
    let subject = format!("subject: {feature}");
    result.report().losses.iter().any(|loss| {
        OnshapeLossCode::DesignOperationUnresolved.matches(loss)
            && loss.message.contains(key)
            && loss.message.ends_with(&subject)
    })
}

#[test]
fn a_blind_hole_without_a_positive_depth_is_refused() {
    for expression in ["-5 mm", "0 mm", "-5 * #v"] {
        let result = with_rows(
            "hole-forms",
            "Tapped",
            &[json!({"parameterId":"holeDepth","expression":expression})],
        );
        assert!(
            refused(&result, "Tapped", "holeDepth"),
            "{expression}: {:?}",
            result.report().losses
        );
    }
}

#[test]
fn a_size_that_a_variable_drives_to_zero_or_less_is_refused() {
    for (name, feature, key) in [
        ("plate-fillet", "Corner round", "radius"),
        ("hole-forms", "Tapped", "tappedDepth"),
    ] {
        for expression in ["0 * #v", "-2 * #v"] {
            let result = with_rows(
                name,
                feature,
                &[json!({"parameterId":key,"expression":expression})],
            );
            assert!(
                refused(&result, feature, key),
                "{key} {expression}: {:?}",
                result.report().losses
            );
        }
    }
}
