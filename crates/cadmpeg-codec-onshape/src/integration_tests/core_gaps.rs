// SPDX-License-Identifier: Apache-2.0
use crate::test_support::{core_gaps, review::decode};
use cadmpeg_ir::design::feature::FeatureOperation;

fn operation_of<'a>(
    decoded: &'a cadmpeg_ir::codec::DecodeResult,
    name: &str,
) -> &'a FeatureOperation {
    &decoded
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some(name))
        .unwrap()
        .definition
        .operation
}

#[test]
fn malformed_scope_keeps_the_extrude_native() {
    let decoded = decode(&core_gaps::malformed_scope());
    assert!(matches!(
        operation_of(&decoded, "Plate"),
        FeatureOperation::Native { .. }
    ));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| crate::loss::OnshapeLossCode::ScopeMalformed.matches(loss)));
}
