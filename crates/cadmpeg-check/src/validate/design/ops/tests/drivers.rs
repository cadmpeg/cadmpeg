// SPDX-License-Identifier: Apache-2.0
//! Part 10, the feature that drives another (§5.10).

use super::super::super::fixture::{assert_finding, design_findings};
use super::{extruding, feature, linear, pattern_of};
use cadmpeg_ir::design::feature::{Driver, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::names::{InstanceIndex, NativeName, NativeNameValue};
use cadmpeg_ir::design::ops::body::{PatternInstances, PatternMember};

#[test]
fn a_driver_names_a_feature_of_another_scope() {
    let mut ir = extruding(|_| {});
    ir.design.features[0].driven_by = Some(Driver::Feature(feature("fillet")));
    assert_finding(&ir, "design.feature-driven-feature-own-scope");
    let mut ir = extruding(|_| {});
    ir.design.features[0].driven_by = Some(Driver::Feature(feature("absent")));
    assert_finding(&ir, "design.feature-driven-names-no-feature-design");
}

#[test]
fn a_driver_the_document_does_not_state_is_no_error() {
    let native = NativeName {
        codec: cadmpeg_ir::codec_id!("catia"),
        value: NativeNameValue::Integers(vec![7]),
    };
    let mut ir = extruding(|_| {});
    let before = design_findings(&ir);
    ir.design.features[0].driven_by = Some(Driver::Native(native));
    assert_eq!(design_findings(&ir), before);
}

#[test]
fn a_member_of_a_pattern_has_no_driver() {
    let mut ir = cadmpeg_ir::test_support::design::document();
    let FeatureOperation::Pattern(mut pattern) = pattern_of("fillet", linear(None, 3), Vec::new())
    else {
        panic!("unexpected branch")
    };
    pattern.instances = PatternInstances::Members(vec![PatternMember {
        features: vec![feature("copy")],
        ..PatternMember::new(InstanceIndex(vec![1]))
    }]);
    ir.design.features[0].definition.operation = FeatureOperation::Pattern(pattern);
    let mut copy = cadmpeg_ir::test_support::design::unresolved("copy", OperationFamily::Fillet);
    copy.driven_by = Some(Driver::Feature(feature("absent")));
    ir.design.features.push(copy);
    assert_finding(&ir, "design.driven");
}
