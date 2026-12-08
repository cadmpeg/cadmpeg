// SPDX-License-Identifier: Apache-2.0
//! Fillet edits retain their source controls without creating a new blend.
use crate::test_support::{fixture, review};
use cadmpeg_core::json;
use cadmpeg_ir::design::feature::FeatureOperation;

#[test]
fn modify_fillet_retains_native_controls_and_validates() {
    let bytes = review::edit(&fixture("plate-fillet"), |path, value| {
        if path.ends_with("/features.json") {
            value["features"][2]["featureType"] = json!("modifyFillet");
        }
    });
    let result = review::decode(&bytes);
    let operation = review::design_operation(result.ir(), "Corner round");
    assert_eq!(operation["kind"], "native");
    assert!(result.ir().design.features.iter().any(|feature| {
        matches!(&feature.definition.operation, FeatureOperation::Native { native_options, .. }
            if !native_options.is_empty())
    }));
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| { loss.code.to_string() == "onshape/modify-fillet.native" }));
    review::validate(result);
}
