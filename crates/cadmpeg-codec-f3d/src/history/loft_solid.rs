// SPDX-License-Identifier: Apache-2.0
//! Solid setting of projected Lofts from the kinds of their output bodies.

use cadmpeg_ir::features::operation_settings::BooleanOp;
use cadmpeg_ir::topology::{Body, BodyKind};
use cadmpeg_ir::{
    design::ids::FeatureId,
    features::{Feature, FeatureDefinition, FeatureOperation},
};
use std::collections::HashMap;

/// Sets `solid` of each projected Loft.
///
/// `result_kinds` holds the output-body kinds that the Loft's own history state
/// decodes. A Loft without an entry reads the bodies of the final model.
pub(crate) fn bind(
    features: &mut [Feature],
    result_kinds: &HashMap<FeatureId, Vec<BodyKind>>,
    bodies: &[Body],
) {
    let body_kinds = bodies
        .iter()
        .map(|body| (&body.id, body.kind))
        .collect::<HashMap<_, _>>();
    for feature in features {
        let FeatureDefinition::Operation(FeatureOperation::Loft { op, .. }) =
            feature.evaluation.definition()
        else {
            continue;
        };
        let kinds = match result_kinds.get(&feature.id) {
            Some(kinds) => kinds.iter().copied().map(Some).collect::<Vec<_>>(),
            None => feature
                .evaluation
                .outputs()
                .iter()
                .map(|output| body_kinds.get(output).copied())
                .collect(),
        };
        let sheets = kinds
            .iter()
            .filter(|kind| **kind == Some(BodyKind::Sheet))
            .count();
        let new_body = *op == BooleanOp::NewBody;
        let surface = new_body && !kinds.is_empty() && sheets == kinds.len();
        if surface {
            feature.evaluation.edit(|definition, _| {
                if let FeatureDefinition::Operation(FeatureOperation::Loft { solid, .. }) =
                    definition
                {
                    *solid = false;
                }
            });
        }
    }
}

#[cfg(test)]
mod tests;
