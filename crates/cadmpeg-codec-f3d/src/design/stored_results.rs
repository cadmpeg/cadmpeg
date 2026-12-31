// SPDX-License-Identifier: Apache-2.0
//! The result bodies that the scopes of a timeline state themselves.

use std::collections::HashSet;

use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::ids::BodyId;

use crate::record_ids::neutral_feature_id;
use cadmpeg_f3d_native::ids::{native_stream, DEFAULT_STREAM};
use cadmpeg_f3d_native::records::bodies::by_entity::BodyRows;
use cadmpeg_f3d_native::records::bodies::DesignBodyBinding;
use cadmpeg_f3d_native::records::entity_header::DesignFeatureTimeline;
use cadmpeg_f3d_native::records::feature::derived_base::{
    projected_derived_base_group, timeline_items,
};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

use super::feature_project::scope_order::ScopeOrder;

#[cfg(test)]
mod tests;

#[derive(Debug)]
pub(crate) struct Producer<'a> {
    pub(crate) scope: &'a DesignParameterScope,
    pub(crate) id: FeatureId,
    pub(crate) group: Option<Vec<&'a DesignParameterScope>>,
    pub(crate) results: Option<Vec<BodyId>>,
    pub(crate) history_bindings: Option<Vec<&'a DesignBodyBinding>>,
}

pub(crate) fn read<'a>(
    scopes: &'a [DesignParameterScope],
    timelines: &[DesignFeatureTimeline],
    ordinals: &ScopeOrder<'_>,
    rows: &BodyRows<'a>,
) -> Vec<Producer<'a>> {
    let items = timeline_items(timelines);
    scopes
        .iter()
        .filter(|scope| {
            native_stream(&scope.id).is_some_and(|stream| {
                ordinals
                    .positions
                    .contains_key(&(stream, scope.record_index))
            })
        })
        .map(|scope| {
            let group = projected_derived_base_group(scope, scopes, &ordinals.positions, &items);
            Producer {
                scope,
                id: neutral_feature_id(scope),
                results: results(scope, group.as_deref(), rows),
                history_bindings: history_bindings(scope, rows),
                group,
            }
        })
        .collect()
}

pub(crate) fn body_producers(native: &cadmpeg_f3d_native::native::F3dNative) -> HashSet<FeatureId> {
    let scopes = &native.design_parameter_scopes;
    let timelines = &native.design_feature_timelines;
    read(
        scopes,
        timelines,
        &super::features::ordinals(scopes, timelines),
        &BodyRows::new(&native.design_body_bindings),
    )
    .into_iter()
    .filter(|producer| {
        !producer.scope.output_bodies.is_empty()
            || producer
                .results
                .as_ref()
                .is_some_and(|results| !results.is_empty())
    })
    .map(|producer| producer.id)
    .collect()
}

fn results(
    scope: &DesignParameterScope,
    group: Option<&[&DesignParameterScope]>,
    rows: &BodyRows<'_>,
) -> Option<Vec<BodyId>> {
    if let Some(suffixes) = group.and_then(derived_results) {
        return bound_bodies(scope, suffixes.into_iter(), rows);
    }
    match scope.kind() {
        DesignFeatureKind::CopyPasteBodies => {
            let operation = scope.copy_paste_bodies_operation()?;
            let copies = operation.bodies().iter();
            bound_bodies(scope, copies.map(|body| u64::from(body.copied.value)), rows)
        }
        DesignFeatureKind::BaseFeature => {
            let construction = scope.base_feature_construction()?;
            bound_bodies(scope, construction.body_entity_suffixes(), rows)
        }
        _ => None,
    }
}

pub(crate) fn history_bindings<'a>(
    scope: &DesignParameterScope,
    rows: &BodyRows<'a>,
) -> Option<Vec<&'a DesignBodyBinding>> {
    let construction = scope.base_feature_construction()?;
    let stream = scope_stream(scope);
    let named = construction
        .body_entity_suffixes()
        .map(|suffix| rows.row(stream, suffix))
        .collect::<Option<Vec<_>>>()?;
    named
        .iter()
        .any(|row| row.history_only && row.body.is_none())
        .then_some(named)
}

pub(crate) fn derived_results(group: &[&DesignParameterScope]) -> Option<Vec<u64>> {
    group
        .iter()
        .map(|scope| Some(u64::from(scope.derived_base_owner?.result_body?.value)))
        .collect()
}

fn scope_stream(scope: &DesignParameterScope) -> &str {
    native_stream(&scope.id).unwrap_or(DEFAULT_STREAM)
}

fn distinct(bodies: &[BodyId]) -> bool {
    bodies.iter().collect::<HashSet<_>>().len() == bodies.len()
}

pub(crate) fn bound_bodies_in_stream(
    rows: &BodyRows<'_>,
    stream: &str,
    suffixes: impl IntoIterator<Item = u64>,
) -> Option<Vec<BodyId>> {
    let bodies = suffixes
        .into_iter()
        .map(|suffix| rows.row(stream, suffix)?.body.clone())
        .collect::<Option<Vec<_>>>()?;
    distinct(&bodies).then_some(bodies)
}

pub(crate) fn bound_bodies(
    scope: &DesignParameterScope,
    suffixes: impl Iterator<Item = u64>,
    rows: &BodyRows<'_>,
) -> Option<Vec<BodyId>> {
    bound_bodies_in_stream(rows, scope_stream(scope), suffixes)
}
