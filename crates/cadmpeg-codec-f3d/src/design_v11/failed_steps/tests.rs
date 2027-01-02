// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeSet;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::native::native_record_id;

use super::charge;
use crate::design::decode::operands::failed_steps::FailedSteps;
use crate::loss::F3dLossCode;
use crate::test_support::stored_states::{base, document, id, STREAM};

fn scope(number: usize) -> String {
    format!("{STREAM}:design-parameter-scope#{number}")
}

#[test]
fn a_failed_feature_is_charged_and_its_state_stays_current() {
    let (mut ir, _) = document(base(&[1]), &[("before", &["1"]), ("base", &["1"])]);
    for (number, feature) in ir.design.features.iter_mut().enumerate() {
        feature.native_ref = native_record_id(scope(number));
    }
    let failed = FailedSteps(BTreeSet::from([scope(1)]));
    let mut losses = Vec::new();
    charge(&failed, &ir.design.features, &mut losses);
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}")
    };
    assert_eq!(loss.code, F3dLossCode::FeatureComputationFailed.kind());
    assert_eq!(loss.entity.as_deref(), Some(id("base").as_str()));
    assert!(loss.is_about(scope(1)));
    assert!(loss.message.contains("is assumed to have failed"));
    let mut evaluations = ir.design.evaluations.iter();
    assert!(evaluations.all(|evaluation| evaluation.status == EvaluationStatus::Current));
}

#[test]
fn a_suppressed_feature_and_a_scope_without_a_feature_are_not_charged() {
    let (mut ir, _) = document(base(&[1]), &[]);
    ir.design.features[1].native_ref = native_record_id(scope(1));
    ir.design.features[1].suppressed = Some(Dimension::Literal(true));
    let failed = FailedSteps(BTreeSet::from([scope(1), scope(2)]));
    let mut losses = Vec::new();
    charge(&failed, &ir.design.features, &mut losses);
    assert!(losses.is_empty(), "{losses:?}");
}
