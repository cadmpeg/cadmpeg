// SPDX-License-Identifier: Apache-2.0
//! The status of the states after features whose computation failed.

use std::collections::HashSet;

use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::document::Design;

use crate::design::decode::operands::failed_steps::FailedSteps;

/// Mark the evaluation of the state after each feature in `failed`.
pub(crate) fn mark(failed: &FailedSteps, design: &mut Design) {
    if failed.is_empty() {
        return;
    }
    let features = design
        .features
        .iter()
        .filter(|feature| {
            let native = feature.native_ref.as_ref();
            native.is_some_and(|native| failed.contains(native.as_str()))
        })
        .map(|feature| &feature.id)
        .collect::<HashSet<_>>();
    for evaluation in &mut design.evaluations {
        let after = evaluation.of.state().and_then(|state| state.feature());
        if after.is_some_and(|feature| features.contains(feature)) {
            evaluation.status = EvaluationStatus::Failed;
        }
    }
}

#[cfg(test)]
mod tests;
