// SPDX-License-Identifier: Apache-2.0
//! The result bodies that the scopes of a timeline state themselves.

use std::collections::HashSet;

use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::ids::BodyId;

use crate::ids::{native_stream, DEFAULT_STREAM};
use crate::record_ids::neutral_feature_id;
use crate::records::bodies::DesignBodyBinding;
use crate::records::entity_header::DesignFeatureTimeline;
use crate::records::feature::base_feature::DesignBaseFeatureConstruction;
use crate::records::feature::derived_base::{projected_derived_base_group, timeline_items};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

use super::feature_project::scope_order::ScopeOrder;

#[cfg(test)]
mod tests;

/// A feature of a timeline, with the bodies that its records state as its
/// results. The body history states the results of the others.
#[derive(Debug)]
pub(crate) struct Producer<'a> {
    pub(crate) scope: &'a DesignParameterScope,
    pub(crate) id: FeatureId,
    /// The derived base scopes that are one feature, in record-index order.
    pub(crate) group: Option<Vec<&'a DesignParameterScope>>,
    pub(crate) results: Option<Vec<BodyId>>,
    pub(crate) history_bindings: Option<Vec<&'a DesignBodyBinding>>,
}

/// The producer of each scope that `ordinals` positions, in the order of
/// `scopes`.
pub(crate) fn read<'a>(
    scopes: &'a [DesignParameterScope],
    timelines: &[DesignFeatureTimeline],
    ordinals: &ScopeOrder<'_>,
    bindings: &'a [DesignBodyBinding],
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
                results: results(scope, group.as_deref(), bindings),
                history_bindings: history_bindings(scope, bindings),
                group,
            }
        })
        .collect()
}

/// The features whose records state a result body or to which the body
/// history binds one.
pub(crate) fn body_producers(native: &crate::native::F3dNative) -> HashSet<FeatureId> {
    let scopes = &native.design_parameter_scopes;
    let timelines = &native.design_feature_timelines;
    read(
        scopes,
        timelines,
        &super::features::ordinals(scopes, timelines),
        &native.design_body_bindings,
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
    bindings: &[DesignBodyBinding],
) -> Option<Vec<BodyId>> {
    if let Some(suffixes) = group.and_then(derived_results) {
        return bound_bodies(scope, suffixes.into_iter(), bindings);
    }
    match scope.kind() {
        DesignFeatureKind::CopyPasteBodies => {
            let operation = scope.copy_paste_bodies_operation()?;
            let copies = operation.bodies().iter();
            bound_bodies(
                scope,
                copies.map(|body| u64::from(body.copied.value)),
                bindings,
            )
        }
        DesignFeatureKind::BaseFeature => {
            let construction = scope.base_feature_construction()?;
            same_component_copies(scope, construction, bindings)
                .map(|(_, copies)| copies)
                .or_else(|| cross_component_copies(scope, construction, bindings))
                .or_else(|| bound_bodies(scope, construction.body_entity_suffixes(), bindings))
        }
        _ => None,
    }
}

pub(crate) fn history_bindings<'a>(
    scope: &DesignParameterScope,
    bindings: &'a [DesignBodyBinding],
) -> Option<Vec<&'a DesignBodyBinding>> {
    let construction = scope.base_feature_construction()?;
    let rows = construction
        .body_entity_suffixes()
        .map(|suffix| scope_binding(scope, bindings, suffix))
        .collect::<Option<Vec<_>>>()?;
    rows.iter()
        .any(|row| row.history_only && row.body.is_none())
        .then_some(rows)
}

/// The result body that each scope of a derived base group names.
pub(crate) fn derived_results(group: &[&DesignParameterScope]) -> Option<Vec<u64>> {
    group
        .iter()
        .map(|scope| Some(u64::from(scope.derived_base_owner?.result_body?.value)))
        .collect()
}

/// The one body binding of `suffix` in the stream of `scope`.
fn scope_binding<'a>(
    scope: &DesignParameterScope,
    bindings: &'a [DesignBodyBinding],
    suffix: u64,
) -> Option<&'a DesignBodyBinding> {
    let stream = native_stream(&scope.id).unwrap_or(DEFAULT_STREAM);
    let mut matches = bindings.iter().filter(|binding| {
        native_stream(binding.id()) == Some(stream) && binding.entity_suffix == suffix
    });
    let binding = matches.next()?;
    matches.next().is_none().then_some(binding)
}

fn distinct(bodies: &[BodyId]) -> bool {
    bodies.iter().collect::<HashSet<_>>().len() == bodies.len()
}

/// The distinct current bodies that the entities `suffixes` of the stream of
/// `scope` bind.
pub(crate) fn bound_bodies(
    scope: &DesignParameterScope,
    suffixes: impl Iterator<Item = u64>,
    bindings: &[DesignBodyBinding],
) -> Option<Vec<BodyId>> {
    let stream = native_stream(&scope.id).unwrap_or(DEFAULT_STREAM);
    let bodies = suffixes
        .map(|suffix| {
            let mut matches = bindings.iter().filter(|binding| {
                native_stream(binding.id()) == Some(stream) && binding.entity_suffix == suffix
            });
            let body = matches.next()?.body.as_ref()?;
            matches
                .all(|binding| binding.body.as_ref() == Some(body))
                .then(|| body.clone())
        })
        .collect::<Option<Vec<_>>>()?;
    distinct(&bodies).then_some(bodies)
}

/// The sources and the copies of a paste of distinct copies whose every source
/// and copy are current bodies of one component.
pub(crate) fn same_component_copies(
    scope: &DesignParameterScope,
    construction: &DesignBaseFeatureConstruction,
    bindings: &[DesignBodyBinding],
) -> Option<(Vec<BodyId>, Vec<BodyId>)> {
    let current_body = |suffix: u64| {
        let binding = scope_binding(scope, bindings, suffix)?;
        let component = binding.component_owner.as_ref()?.component_for(suffix)?;
        Some((binding.body.as_ref()?, component))
    };
    let sources = construction.copy_source_suffixes();
    let copies = construction.body_entity_suffixes();
    if sources.len() == 0 || sources.len() != copies.len() {
        return None;
    }
    let mut source_bodies = Vec::new();
    let mut copy_bodies = Vec::new();
    let mut component = None;
    for (source, copy) in sources.zip(copies) {
        let (source_body, source_component) = current_body(source)?;
        let (copy_body, copy_component) = current_body(copy)?;
        if source_component != copy_component
            || *component.get_or_insert(source_component) != source_component
        {
            return None;
        }
        source_bodies.push(source_body.clone());
        copy_bodies.push(copy_body.clone());
    }
    (distinct(&source_bodies)
        && distinct(&copy_bodies)
        && !copy_bodies.iter().any(|copy| source_bodies.contains(copy)))
    .then_some((source_bodies, copy_bodies))
}

/// The copies of a paste of distinct copies into one component that holds none
/// of their sources.
pub(crate) fn cross_component_copies(
    scope: &DesignParameterScope,
    construction: &DesignBaseFeatureConstruction,
    bindings: &[DesignBodyBinding],
) -> Option<Vec<BodyId>> {
    let binding = |suffix: u64| scope_binding(scope, bindings, suffix);
    let sources = construction.copy_source_suffixes();
    let copies = construction.body_entity_suffixes();
    if sources.len() == 0 || sources.len() != copies.len() {
        return None;
    }
    let mut copy_bodies = Vec::new();
    let mut component = None;
    for copy in copies {
        let binding = binding(copy)?;
        let copy_component = binding.component_owner.as_ref()?.component_for(copy)?;
        if *component.get_or_insert(copy_component) != copy_component {
            return None;
        }
        copy_bodies.push(binding.body.as_ref()?.clone());
    }
    let component = component?;
    for source in sources {
        let source_component = binding(source)?
            .component_owner
            .as_ref()?
            .component_for(source)?;
        if source_component == component {
            return None;
        }
    }
    distinct(&copy_bodies).then_some(copy_bodies)
}
