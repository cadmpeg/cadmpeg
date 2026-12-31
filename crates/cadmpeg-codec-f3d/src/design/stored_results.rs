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

/// The bodies that the records of the scopes of a timeline name.
#[derive(Debug)]
pub(crate) struct StoredResults<'a> {
    /// The scopes that are features. A body history can also give their bodies.
    pub(crate) producers: Vec<Producer<'a>>,
    /// The linked scopes that released their position, by scope id. They are
    /// parts of the feature of their item, and only their records give bodies.
    pub(crate) released: Vec<(&'a str, Vec<BodyId>)>,
}

pub(crate) fn read<'a>(
    scopes: &'a [DesignParameterScope],
    timelines: &[DesignFeatureTimeline],
    ordinals: &ScopeOrder<'_>,
    rows: &BodyRows<'a>,
) -> StoredResults<'a> {
    let items = timeline_items(timelines);
    let authored = ordinals.authored_positions();
    let mut producers = Vec::new();
    let mut released = Vec::new();
    for scope in scopes {
        let Some(stream) = native_stream(&scope.id) else {
            continue;
        };
        let key = (stream, scope.record_index);
        if ordinals.positions.contains_key(&key) {
            let group = projected_derived_base_group(scope, scopes, &ordinals.positions, &items);
            producers.push(Producer {
                scope,
                id: neutral_feature_id(scope),
                results: results(scope, group.as_deref(), rows),
                history_bindings: history_bindings(scope, rows),
                group,
            });
        } else if ordinals.released.contains_key(&key) {
            let group = projected_derived_base_group(scope, scopes, &authored, &items);
            let named = results(scope, group.as_deref(), rows);
            released.extend(named.map(|bodies| (scope.id.as_str(), bodies)));
        }
    }
    StoredResults {
        producers,
        released,
    }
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
