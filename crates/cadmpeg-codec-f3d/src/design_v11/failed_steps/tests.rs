// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeSet;

use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::native::native_record_id;

use super::mark;
use crate::design::decode::operands::failed_steps::FailedSteps;
use crate::test_support::stored_states::{base, document, id, STREAM};

#[test]
fn the_state_after_a_failed_feature_has_the_status_failed() {
    let (mut ir, _) = document(base(&[1]), &[("before", &["1"]), ("base", &["1"])]);
    let scope = |number: usize| format!("{STREAM}:design-parameter-scope#{number}");
    for (number, feature) in ir.design.features.iter_mut().enumerate() {
        feature.native_ref = native_record_id(scope(number));
    }
    let failed = FailedSteps(BTreeSet::from([scope(1)]));
    mark(&failed, &mut ir.design);
    let statuses = ir.design.evaluations.iter().map(|evaluation| {
        let after = evaluation.of.feature().cloned();
        (after, evaluation.status)
    });
    assert_eq!(
        statuses.collect::<Vec<_>>(),
        [
            (Some(id("before")), EvaluationStatus::Current),
            (Some(id("base")), EvaluationStatus::Failed),
        ]
    );
}
