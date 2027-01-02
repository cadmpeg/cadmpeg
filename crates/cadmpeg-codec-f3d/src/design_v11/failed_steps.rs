// SPDX-License-Identifier: Apache-2.0
//! The features whose computation is assumed to have failed in the source.

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::report::loss::LossNote;

use crate::design::decode::operands::failed_steps::FailedSteps;
use crate::loss::F3dLossCode;

/// Charge each feature whose scope is in `failed`. A suppressed feature has no
/// computation to fail.
pub(crate) fn charge(failed: &FailedSteps, features: &[Feature], losses: &mut Vec<LossNote>) {
    if failed.is_empty() {
        return;
    }
    losses.extend(
        features
            .iter()
            .filter(|feature| feature.suppressed != Some(Dimension::Literal(true)))
            .filter_map(|feature| {
                let scope = feature.native_ref.as_ref()?.as_str();
                failed.contains(scope).then(|| {
                    F3dLossCode::FeatureComputationFailed
                        .note(format!(
                            "feature {}: its computation is assumed to have failed, because the status record of its scope {scope} stores the word 3. The state after the feature is then assumed to have the bodies of the state before it (DR-886).",
                            feature.id
                        ))
                        .with_entity(feature.id.as_str())
                        .about(scope)
                })
            }),
    );
}

#[cfg(test)]
mod tests;
