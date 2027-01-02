// SPDX-License-Identifier: Apache-2.0
//! The result bodies that the scopes of a timeline state themselves.

use std::collections::{HashMap, HashSet};

use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::ids::BodyId;

use crate::record_ids::neutral_feature_id;
use cadmpeg_f3d_native::ids::{native_stream, DEFAULT_STREAM};
use cadmpeg_f3d_native::records::bodies::by_entity::BodyRows;
use cadmpeg_f3d_native::records::bodies::DesignBodyBinding;
use cadmpeg_f3d_native::records::feature::derived_base::{
    is_derived_base, projected_derived_base_group, timeline_items, OrderRecords,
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
    /// The bodies that the record of each scope names, by scope id. A scope
    /// names them with or without a position.
    pub(crate) named: HashMap<&'a str, Vec<BodyId>>,
}

pub(crate) fn read<'a>(
    scopes: &'a [DesignParameterScope],
    records: OrderRecords<'_>,
    ordinals: &ScopeOrder<'_>,
    rows: &BodyRows<'a>,
) -> StoredResults<'a> {
    let items = timeline_items(records.timelines);
    let named = scopes
        .iter()
        .filter_map(|scope| Some((scope.id.as_str(), named_bodies(scope, rows)?)))
        .collect::<HashMap<_, _>>();
    let producers = scopes
        .iter()
        .filter(|scope| {
            native_stream(&scope.id).is_some_and(|stream| {
                let key = (stream, scope.record_index);
                ordinals.positions.contains_key(&key)
            })
        })
        .map(|scope| {
            let group = projected_derived_base_group(
                scope,
                scopes,
                records.bodies,
                &ordinals.positions,
                &items,
            );
            Producer {
                scope,
                id: neutral_feature_id(scope),
                results: results(scope, group.as_deref(), &named),
                history_bindings: history_bindings(scope, rows),
                group,
            }
        })
        .collect();
    StoredResults { producers, named }
}

/// The bodies of the feature at `scope`. A derived base has the bodies of its
/// operation, and no stored ones where its scopes do not form a group.
fn results(
    scope: &DesignParameterScope,
    group: Option<&[&DesignParameterScope]>,
    named: &HashMap<&str, Vec<BodyId>>,
) -> Option<Vec<BodyId>> {
    let own = [scope];
    let members = match group {
        Some(group) => group,
        None if is_derived_base(scope) => {
            return scope.derived_base_without_bodies.then(Vec::new);
        }
        None => &own,
    };
    let bodies = members
        .iter()
        .map(|member| Some(named.get(member.id.as_str())?.as_slice()))
        .collect::<Option<Vec<_>>>()?
        .concat();
    distinct(&bodies).then_some(bodies)
}

fn named_bodies(scope: &DesignParameterScope, rows: &BodyRows<'_>) -> Option<Vec<BodyId>> {
    if is_derived_base(scope) {
        let result = scope.derived_base_owner?.result_body?;
        return bound_bodies(scope, std::iter::once(u64::from(result.value)), rows);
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
