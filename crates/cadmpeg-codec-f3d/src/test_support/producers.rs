// SPDX-License-Identifier: Apache-2.0
//! The producers of features that a test states as v10 feature rows, without
//! their timeline records.

use std::collections::HashMap;

use cadmpeg_ir::features::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::{
    features::selections::{BodySelection, InsertedBodies},
    members::DistinctMembers,
};

use crate::design::stored_results::Producer;
use crate::history::feature_outputs::SourceOutputs;
use crate::history_records::AsmHistory;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

/// The derived base scopes that `feature` names in its `derived_base_scopes`
/// property, in record-index order.
fn derived_base_scopes<'a>(
    feature: &Feature,
    scopes: &'a [DesignParameterScope],
) -> Option<Vec<&'a DesignParameterScope>> {
    let records = feature
        .source_properties
        .get(&cadmpeg_core::nonblank_literal!("derived_base_scopes"))?;
    let stream = feature
        .native_ref
        .as_deref()
        .and_then(crate::ids::native_stream)?;
    records
        .split(',')
        .map(|record| {
            let record = record.parse::<u32>().ok()?;
            scopes.iter().find(|scope| {
                scope.record_index == record && crate::ids::native_stream(&scope.id) == Some(stream)
            })
        })
        .collect()
}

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
                group: derived_base_scopes(feature, scopes),
                results: results.map(<[_]>::to_vec),
            })
        })
        .collect()
}

/// [`crate::history::feature_outputs::bind_source_outputs`] over the
/// producers of `features`. Each feature of a producer then states as its
/// outputs the bodies that the decoder takes as the bodies it makes: its stored
/// results, else the bodies bound to its scope, else none.
pub(crate) fn bind_feature_outputs(
    features: &mut [Feature],
    scopes: &[DesignParameterScope],
    histories: &mut [AsmHistory],
    active_bodies: &[cadmpeg_ir::topology::Body],
    scope_histories: &HashMap<String, String>,
    primary_brep: Option<&str>,
) -> Result<SourceOutputs, cadmpeg_core::CodecError> {
    let producers = producers(features, scopes);
    let bound = crate::history::feature_outputs::bind_source_outputs(
        &producers,
        histories,
        active_bodies,
        scope_histories,
        primary_brep,
    )?;
    for feature in features.iter_mut() {
        let Some(producer) = producers.iter().find(|producer| producer.id == feature.id) else {
            continue;
        };
        let bodies = producer
            .results
            .clone()
            .or_else(|| bound.bodies.get(&producer.scope.id).cloned())
            .unwrap_or_default();
        feature
            .evaluation
            .set_outputs(DistinctMembers::try_from(bodies).expect("distinct bound bodies"));
    }
    Ok(bound)
}
