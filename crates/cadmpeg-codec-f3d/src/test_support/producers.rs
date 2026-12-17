// SPDX-License-Identifier: Apache-2.0
//! The producers of features that a test states as rows, without their
//! timeline records.

use std::collections::HashMap;

use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::ids::BodyId;

use crate::design::stored_results::Producer;
use crate::history::feature_outputs::SourceOutputs;
use crate::history_records::AsmHistory;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

/// What a feature row states about the bodies its feature makes.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Made {
    /// Nothing: the feature has no stored results.
    Unstated,
    /// The stored results of a Base Feature.
    Stored(Vec<BodyId>),
    /// An Insert Bodies feature, whose outputs are its results.
    Inserted,
    /// A Move Body feature, whose outputs are its results in a Base Feature
    /// scope.
    Moved,
}

/// A feature as a test states it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FeatureRow {
    pub(crate) id: FeatureId,
    pub(crate) ordinal: u64,
    pub(crate) suppressed: Option<bool>,
    /// The scope the feature projects.
    pub(crate) native_ref: Option<String>,
    /// The record indices, comma separated, of the derived base scopes that
    /// are one feature with it.
    pub(crate) derived_base_scopes: Option<String>,
    pub(crate) made: Made,
    /// The bodies the feature makes.
    pub(crate) outputs: Vec<BodyId>,
}

impl FeatureRow {
    /// The unsuppressed feature `id` of `scope`, which states no results and
    /// makes no bodies.
    pub(crate) fn new(id: &str, scope: &str) -> Self {
        Self {
            id: FeatureId::mint(id).unwrap(),
            ordinal: 0,
            suppressed: None,
            native_ref: Some(scope.to_owned()),
            derived_base_scopes: None,
            made: Made::Unstated,
            outputs: Vec::new(),
        }
    }
}

/// The derived base scopes that `feature` names, in record-index order.
fn derived_base_scopes<'a>(
    feature: &FeatureRow,
    scopes: &'a [DesignParameterScope],
) -> Option<Vec<&'a DesignParameterScope>> {
    let records = feature.derived_base_scopes.as_deref()?;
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

fn producers<'a>(features: &[FeatureRow], scopes: &'a [DesignParameterScope]) -> Vec<Producer<'a>> {
    features
        .iter()
        .filter_map(|feature| {
            let native = feature.native_ref.as_deref()?;
            let scope = scopes.iter().find(|scope| scope.id == native)?;
            let results = match &feature.made {
                Made::Stored(bodies) => Some(bodies.clone()),
                Made::Inserted => Some(feature.outputs.clone()),
                Made::Moved if scope.kind() == DesignFeatureKind::BaseFeature => {
                    Some(feature.outputs.clone())
                }
                Made::Moved | Made::Unstated => None,
            };
            Some(Producer {
                scope,
                id: feature.id.clone(),
                history_bindings: None,
                group: derived_base_scopes(feature, scopes),
                results,
            })
        })
        .collect()
}

/// [`crate::history::feature_outputs::bind_source_outputs`] over the
/// producers of `features`. Each feature of a producer then states as its
/// outputs the bodies that the decoder takes as the bodies it makes: its stored
/// results, else the bodies bound to its scope, else none.
pub(crate) fn bind_feature_outputs(
    features: &mut [FeatureRow],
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
        &[],
        &Default::default(),
    )?;
    for feature in features.iter_mut() {
        let Some(producer) = producers.iter().find(|producer| producer.id == feature.id) else {
            continue;
        };
        feature.outputs = producer
            .results
            .clone()
            .or_else(|| bound.bodies.get(&producer.scope.id).cloned())
            .unwrap_or_default();
    }
    Ok(bound)
}
