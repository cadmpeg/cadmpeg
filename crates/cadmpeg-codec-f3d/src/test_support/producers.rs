// SPDX-License-Identifier: Apache-2.0
//! The producers of features that a test states as rows, without their
//! timeline records.

use std::collections::HashMap;

use crate::design::scope_histories::ScopeHistories;

use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::ids::BodyId;

use crate::design::made::{self, MadeBodies};
use crate::design::stored_results::{Producer, StoredResults};
use crate::history::feature_outputs::SourceOutputs;
use cadmpeg_f3d_native::history_records::AsmHistory;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Made {
    Unstated,
    Stored(Vec<BodyId>),
    Inserted,
    Moved,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FeatureRow {
    pub(crate) id: FeatureId,
    pub(crate) ordinal: u64,
    pub(crate) suppressed: Option<bool>,
    pub(crate) native_ref: Option<String>,
    pub(crate) derived_base_scopes: Option<String>,
    pub(crate) made: Made,
    pub(crate) outputs: Vec<BodyId>,
}

impl FeatureRow {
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

fn derived_base_scopes<'a>(
    feature: &FeatureRow,
    scopes: &'a [DesignParameterScope],
) -> Option<Vec<&'a DesignParameterScope>> {
    let records = feature.derived_base_scopes.as_deref()?;
    let stream = feature
        .native_ref
        .as_deref()
        .and_then(cadmpeg_f3d_native::ids::native_stream)?;
    records
        .split(',')
        .map(|record| {
            let record = record.parse::<u32>().ok()?;
            scopes.iter().find(|scope| {
                scope.record_index == record
                    && cadmpeg_f3d_native::ids::native_stream(&scope.id) == Some(stream)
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

/// What the scopes of `native` make, where the body history changes the bodies
/// of `changed`, by scope id.
pub(crate) fn made_bodies(
    native: &cadmpeg_f3d_native::native::F3dNative,
    changed: &HashMap<String, Vec<BodyId>>,
) -> MadeBodies {
    let scopes = &native.design_parameter_scopes;
    let in_history = |scope: &str| changed.get(scope).cloned().unwrap_or_default();
    let stated = changed.iter().filter(|(_, bodies)| !bodies.is_empty());
    let changes = stated.map(|(scope, bodies)| {
        let made = made::Made::Changed {
            bodies: bodies.clone(),
            unbound: Vec::new(),
            inactive: false,
        };
        (scope.clone(), made)
    });
    let named = crate::design::stored_results::read(
        scopes,
        native.order_records(),
        &crate::design::features::ordinals(scopes, native.order_records()),
        &cadmpeg_f3d_native::records::bodies::by_entity::BodyRows::new(
            &native.design_body_bindings,
        ),
    )
    .producers
    .into_iter()
    .filter_map(|producer| {
        let made = match (producer.results, producer.history_bindings) {
            (Some(results), _) => made::Made::Named(results),
            (None, Some(_)) => made::Made::NamedInHistory(in_history(&producer.scope.id)),
            (None, None) => return None,
        };
        Some((producer.scope.id.clone(), made))
    });
    changes.chain(named).collect()
}

pub(crate) fn bind_feature_outputs(
    features: &mut [FeatureRow],
    scopes: &[DesignParameterScope],
    histories: &mut [AsmHistory],
    active_bodies: &[cadmpeg_ir::topology::Body],
    scope_histories: &ScopeHistories,
    primary_brep: Option<&str>,
) -> Result<SourceOutputs, cadmpeg_core::CodecError> {
    let stored = StoredResults {
        producers: producers(features, scopes),
        named: HashMap::new(),
    };
    let bound = crate::history::feature_outputs::bind_source_outputs(
        &stored,
        histories,
        active_bodies,
        scope_histories,
        primary_brep,
        &[],
    )?;
    for feature in features.iter_mut() {
        let Some(producer) = stored
            .producers
            .iter()
            .find(|producer| producer.id == feature.id)
        else {
            continue;
        };
        let made = bound.made.of(&producer.scope.id);
        feature.outputs = made.bodies().unwrap_or_default().to_vec();
    }
    Ok(bound)
}
