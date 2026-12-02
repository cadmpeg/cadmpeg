// SPDX-License-Identifier: Apache-2.0
//! The producers of v10 features that a test states without their records.

use std::collections::HashMap;

use cadmpeg_ir::features::selections::{BodySelection, InsertedBodies};
use cadmpeg_ir::features::{Feature, FeatureDefinition, FeatureOperation};

use crate::design::stored_results::Producer;
use crate::history::feature_outputs::BoundFeatureOutputs;
use crate::history_records::AsmHistory;
use crate::records::feature::derived_base::feature_derived_base_scopes;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

fn producers<'a>(features: &[Feature], scopes: &'a [DesignParameterScope]) -> Vec<Producer<'a>> {
    features
        .iter()
        .filter_map(|feature| {
            let native = feature.native_ref.as_deref()?;
            let scope = scopes.iter().find(|scope| scope.id == native)?;
            let outputs = feature.evaluation.outputs().as_slice();
            let results = match feature.evaluation.definition() {
                FeatureDefinition::Operation(FeatureOperation::BaseFeature {
                    bodies: BodySelection::Resolved { bodies, .. },
                }) => Some(bodies.as_slice()),
                FeatureDefinition::Operation(FeatureOperation::InsertBodies {
                    bodies: InsertedBodies::Resolved { .. },
                }) => Some(outputs),
                FeatureDefinition::Operation(FeatureOperation::MoveBody { .. })
                    if scope.kind() == DesignFeatureKind::BaseFeature =>
                {
                    Some(outputs)
                }
                _ => None,
            };
            Some(Producer {
                scope,
                id: feature.id.clone(),
                group: feature_derived_base_scopes(feature, scopes),
                results: results.map(<[_]>::to_vec),
            })
        })
        .collect()
}

/// [`crate::history::feature_outputs::bind_feature_outputs`] over the
/// producers of `features`.
pub(crate) fn bind_feature_outputs(
    features: &mut [Feature],
    scopes: &[DesignParameterScope],
    histories: &mut [AsmHistory],
    active_bodies: &[cadmpeg_ir::topology::Body],
    scope_histories: &HashMap<String, String>,
    primary_brep: Option<&str>,
) -> Result<BoundFeatureOutputs, cadmpeg_core::CodecError> {
    let producers = producers(features, scopes);
    crate::history::feature_outputs::bind_feature_outputs(
        features,
        &producers,
        scopes,
        histories,
        active_bodies,
        scope_histories,
        primary_brep,
    )
}
