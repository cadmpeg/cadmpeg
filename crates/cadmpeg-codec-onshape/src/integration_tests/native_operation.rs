// SPDX-License-Identifier: Apache-2.0
//! A feature whose typed operation is refused and whose Onshape type has no
//! operation family stays a native operation with a named loss.
#![allow(clippy::indexing_slicing)]

use super::bundle::{changed, design_kinds, read};
use crate::reader::Model;
use crate::test_support::{fixture, Charge, Loss, Report};
use cadmpeg_core::json;

const HOST: &str = "partstudios/studio/features.json";
const NATIVE: &str = "onshape/history.design-operation-native";

fn native(report: &Report) -> Vec<&Loss> {
    report
        .losses()
        .iter()
        .filter(|loss| loss.states(NATIVE, Charge::Note))
        .collect()
}

/// Asserts that the derived feature stayed native and that its one loss states
/// `reason`.
#[track_caller]
fn assert_left_native(model: &Model, report: &Report, reason: &str) {
    assert_eq!(design_kinds(model)[2], "native", "{:?}", report.losses());
    let losses = native(report);
    let [loss] = losses.as_slice() else {
        panic!("one {NATIVE} loss: {:?}", report.losses());
    };
    assert!(loss.detail.contains(reason), "{}", loss.detail);
    assert!(
        loss.detail.ends_with("; subject: Derived"),
        "{}",
        loss.detail
    );
}

#[test]
fn a_derived_feature_without_a_pinned_reference_stays_native_with_a_loss() {
    let bytes = changed(&fixture("derived"), |path, value| {
        if path == HOST {
            value["features"][2]["parameters"][1]["documentId"] = json!("not-a-document-id");
        }
    });
    let (model, report) = read(&bytes).unwrap();
    assert_left_native(
        &model,
        &report,
        "the derived reference has no pinned document/version/element identity",
    );
    let operation = crate::test_support::review::design_operation(&model.ir, "Derived");
    assert_eq!(operation["kind"], "native");
}

#[test]
fn a_derived_feature_without_a_part_studio_parameter_stays_native_with_a_loss() {
    let bytes = changed(&fixture("derived"), |path, value| {
        if path == HOST {
            value["features"][2]["parameters"]
                .as_array_mut()
                .unwrap()
                .remove(1);
        }
    });
    let (model, report) = read(&bytes).unwrap();
    assert_left_native(
        &model,
        &report,
        "the derived Part Studio reference is not resolved",
    );
}

#[test]
fn a_derived_feature_with_its_captured_studio_charges_no_native_operation() {
    let (model, report) = read(&fixture("derived")).unwrap();
    assert_eq!(design_kinds(&model)[2], "stored", "{:?}", report.losses());
    assert!(native(&report).is_empty(), "{:?}", report.losses());
}

#[test]
fn a_native_operation_names_each_stored_value_that_its_options_do_not_state() {
    let bytes = changed(&fixture("derived"), |path, value| {
        if path == HOST {
            let parameters = value["features"][2]["parameters"].as_array_mut().unwrap();
            parameters.remove(1);
            parameters.extend([
                json!({"parameterId":"standard","value":{"type":"Tapped"}}),
                json!({"parameterId":"empty","value":null}),
                json!({"parameterId":"none","queries":[]}),
                json!({"parameterId":"picked","queries":[{"deterministicIds":[7]}]}),
                json!({"parameterId":"kept","value":true}),
            ]);
        }
    });
    let (model, report) = read(&bytes).unwrap();
    assert_eq!(design_kinds(&model)[2], "native", "{:?}", report.losses());
    let named = report
        .losses()
        .iter()
        .filter(|loss| loss.detail.contains("do not state the value of"))
        .map(|loss| loss.detail.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        named,
        ["the stored options do not state the value of: standard, picked; subject: Derived"]
    );
}
