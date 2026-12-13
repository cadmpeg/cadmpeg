// SPDX-License-Identifier: Apache-2.0
//! A feature whose typed operation is refused and whose Onshape type has no
//! operation family stays a native operation with a named loss.
#![allow(clippy::indexing_slicing)]

use super::bundle::{changed, design_kinds, read};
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

#[test]
fn a_derived_feature_without_a_pinned_reference_stays_native_with_a_loss() {
    let bytes = changed(&fixture("derived"), |path, value| {
        if path == HOST {
            value["features"][2]["parameters"][1]["documentId"] = json!("not-a-document-id");
        }
    });
    let (model, report) = read(&bytes).unwrap();
    assert_eq!(design_kinds(&model)[2], "native", "{:?}", report.losses());
    let operation = crate::test_support::review::design_operation(&model.ir, "Derived");
    assert_eq!(operation["kind"], "native");
    let losses = native(&report);
    let [loss] = losses.as_slice() else {
        panic!("one {NATIVE} loss: {:?}", report.losses());
    };
    assert!(
        loss.detail
            .contains("the derived reference has no pinned document/version/element identity"),
        "{}",
        loss.detail
    );
    assert!(
        loss.detail.ends_with("; subject: Derived"),
        "{}",
        loss.detail
    );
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
    assert_eq!(design_kinds(&model)[2], "native", "{:?}", report.losses());
    let losses = native(&report);
    let [loss] = losses.as_slice() else {
        panic!("one {NATIVE} loss: {:?}", report.losses());
    };
    assert!(
        loss.detail
            .contains("the derived Part Studio reference is not resolved"),
        "{}",
        loss.detail
    );
    assert!(
        loss.detail.ends_with("; subject: Derived"),
        "{}",
        loss.detail
    );
}

#[test]
fn a_derived_feature_with_its_captured_studio_charges_no_native_operation() {
    let (model, report) = read(&fixture("derived")).unwrap();
    assert_eq!(design_kinds(&model)[2], "stored", "{:?}", report.losses());
    assert!(native(&report).is_empty(), "{:?}", report.losses());
}
