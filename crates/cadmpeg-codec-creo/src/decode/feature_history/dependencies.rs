// SPDX-License-Identifier: Apache-2.0
//! Feature dependency graphs, affected ids, and link reconciliation.

use super::super::surfaces::prototypes::unique_surface_prototype_associations;
use super::knit::surface_transition_dependencies;
use crate::container::ContainerScan;
use crate::decode::build::ir_features::refresh_feature_outputs;
use crate::decode::sketch_transfer::recipe::{
    admitted_feature_recipe, admitted_feature_recipe_parent, current_feature_recipe_parent,
};
use crate::decode::source_carriers::SourceUnitCarriers;
use crate::feature::rows::agreed_feature_affected_ids;
use crate::uniqueness::all_equal;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::FeatureId as IrFeatureId;
use cadmpeg_ir::document::CadIr;
use std::collections::{BTreeMap, BTreeSet};

fn admitted_recipe_operations<'a>(
    scan: &'a ContainerScan<'_>,
    feature_id: u32,
) -> &'a [crate::feature::operations::FeatureOperation] {
    if admitted_feature_recipe(scan, feature_id).is_some() {
        &scan.features.operations
    } else {
        &[]
    }
}

pub(in super::super) fn native_feature_dependency_ids(
    affected_ids: &[crate::feature::rows::FeatureAffectedIds],
    operations: &[crate::feature::operations::FeatureOperation],
    entity_tables: &[crate::feature::entity::FeatureEntityTable],
    surface_merge_replay_affected_ids: &[crate::feature::rows::FeatureSurfaceMergeAffectedIds],
    surface_rows: &[crate::surface::SurfaceRow],
    feature: (u32, &[u32]),
) -> Vec<u32> {
    let (feature_id, prototype_dependencies) = feature;

    let transition_dependencies =
        surface_transition_dependencies(feature_id, entity_tables, surface_rows);
    let parents = agreed_feature_parent_ids(affected_ids, feature_id);
    let merged = surface_merge_entity_dependencies(
        affected_ids,
        surface_merge_replay_affected_ids,
        entity_tables,
        feature_id,
    );
    let entity_dependencies = feature_entity_dependencies(entity_tables, feature_id);
    let surface_dependencies =
        feature_output_surface_dependencies(entity_tables, surface_rows, feature_id);
    let mut dependencies = Vec::new();
    for dependency in parents
        .into_iter()
        .chain(current_feature_recipe_parent(operations, feature_id))
        .chain(prototype_dependencies.iter().copied())
        .chain(merged)
        .chain(entity_dependencies)
        .chain(surface_dependencies)
        .chain(transition_dependencies)
    {
        if !dependencies.contains(&dependency) {
            dependencies.push(dependency);
        }
    }
    dependencies
}

pub(in super::super) fn feature_output_surface_dependencies(
    tables: &[crate::feature::entity::FeatureEntityTable],
    surface_rows: &[crate::surface::SurfaceRow],
    feature_id: u32,
) -> Vec<u32> {
    let mut owned_entities = BTreeSet::new();
    for entry in tables
        .iter()
        .filter(|table| table.feature_id == feature_id && table.table_class_id == 67)
        .flat_map(|table| &table.entries)
        .filter(|entry| entry.source_entity_id() == Some(feature_id))
    {
        owned_entities.insert(entry.entity_id);
    }
    let mut dependencies = Vec::new();
    for entry in tables
        .iter()
        .filter(|table| table.feature_id == feature_id && table.table_class_id == 100)
        .flat_map(|table| &table.entries)
        .filter(|entry| owned_entities.contains(&entry.entity_id))
    {
        let Some(row) = crate::surface::unique_surface_row(surface_rows, entry.class_id()) else {
            continue;
        };
        if row.feature_id != feature_id && !dependencies.contains(&row.feature_id) {
            dependencies.push(row.feature_id);
        }
    }
    dependencies
}

pub(in super::super) fn feature_entity_dependencies(
    tables: &[crate::feature::entity::FeatureEntityTable],
    feature_id: u32,
) -> Vec<u32> {
    let consumers = tables
        .iter()
        .enumerate()
        .filter(|(_, table)| table.feature_id == feature_id && table.table_class_id == 100)
        .flat_map(|(table_index, table)| {
            table
                .entries
                .iter()
                .enumerate()
                .map(move |(entry_index, entry)| {
                    let position = (table.offset, entry.offset, table_index, entry_index);
                    (entry.entity_id, position)
                })
        });
    let mut producers = BTreeMap::<u32, (EntryPosition, Option<u32>)>::new();
    for (id, position) in consumers.clone() {
        let (last_use, _) = producers.entry(id).or_insert((position, None));
        *last_use = position.max(*last_use);
    }
    if producers.is_empty() {
        return Vec::new();
    }
    for (entity_id, producer, position) in produced_entities(tables) {
        if producer == feature_id {
            continue;
        }
        if let Some((last_use, owner)) = producers.get_mut(&entity_id) {
            if position < *last_use && *owner.get_or_insert(producer) != producer {
                producers.remove(&entity_id);
            }
        }
    }
    let mut seen = BTreeSet::new();
    consumers
        .filter_map(|(id, _)| producers.remove(&id)?.1)
        .filter(|&owner| seen.insert(owner))
        .collect()
}

pub(super) type EntryPosition = (usize, usize, usize, usize);

pub(super) fn produced_entities(
    tables: &[crate::feature::entity::FeatureEntityTable],
) -> impl Iterator<Item = (u32, u32, EntryPosition)> + '_ {
    tables.iter().enumerate().flat_map(|(table_index, table)| {
        table
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.class_id() == 200)
            .map(move |(entry_index, entry)| {
                (
                    entry.entity_id,
                    table.feature_id,
                    (table.offset, entry.offset, table_index, entry_index),
                )
            })
    })
}

pub(super) fn preceding_producers<'a>(
    tables: &'a [crate::feature::entity::FeatureEntityTable],
    entity_id: u32,
    precedes: impl Fn(EntryPosition) -> bool + 'a,
) -> impl Iterator<Item = u32> + 'a {
    produced_entities(tables)
        .filter(move |(id, _, position)| *id == entity_id && precedes(*position))
        .map(|(_, feature_id, _)| feature_id)
}

pub(super) fn preceding_other_producer(
    tables: &[crate::feature::entity::FeatureEntityTable],
    feature_id: u32,
    entity_id: u32,
    precedes: impl Fn(EntryPosition) -> bool,
) -> Option<u32> {
    all_equal(
        preceding_producers(tables, entity_id, precedes).filter(|producer| *producer != feature_id),
    )
}

pub(in super::super) fn agreed_feature_record_ids<'a, R, T: PartialEq>(
    records: &'a [R],
    feature_id: u32,
    record_feature_id: impl Fn(&R) -> u32,
    ids: impl Fn(&'a R) -> &'a [T],
) -> Option<&'a [T]> {
    all_equal(
        records
            .iter()
            .filter(|record| record_feature_id(record) == feature_id)
            .map(ids),
    )
}

pub(in super::super) fn surface_merge_quilt_ids<'a>(
    affected_ids: &'a [crate::feature::rows::FeatureAffectedIds],
    replay: &'a [crate::feature::rows::FeatureSurfaceMergeAffectedIds],
    feature_id: u32,
) -> Option<&'a [u32]> {
    agreed_else_replay(
        affected_ids,
        feature_id,
        crate::feature::rows::AffectedIdKind::Quilts,
        || {
            agreed_feature_record_ids(
                replay,
                feature_id,
                |record| record.feature_id,
                |record| record.quilt_ids.as_slice(),
            )
        },
    )
    .map(|(ids, _)| ids)
    .filter(|ids| !ids.is_empty())
}

pub(super) fn surface_merge_quilt_state_offset(
    affected_ids: &[crate::feature::rows::FeatureAffectedIds],
    replay: &[crate::feature::rows::FeatureSurfaceMergeAffectedIds],
    feature_id: u32,
    quilt_ids: &[u32],
) -> Option<usize> {
    let (ids, source) = agreed_else_replay(
        affected_ids,
        feature_id,
        crate::feature::rows::AffectedIdKind::Quilts,
        || {
            agreed_feature_record_ids(
                replay,
                feature_id,
                |record| record.feature_id,
                |record| record.quilt_ids.as_slice(),
            )
        },
    )?;
    if ids != quilt_ids {
        return None;
    }
    match source {
        AffectedSource::Named => affected_ids
            .iter()
            .filter(|record| {
                record.feature_id == feature_id
                    && record.kind == crate::feature::rows::AffectedIdKind::Quilts
            })
            .map(|record| record.offset)
            .min(),
        AffectedSource::Replay => replay
            .iter()
            .filter(|record| record.feature_id == feature_id)
            .map(|record| record.offset)
            .min(),
    }
}

pub(in super::super) fn surface_merge_entity_dependencies(
    affected_ids: &[crate::feature::rows::FeatureAffectedIds],
    replay: &[crate::feature::rows::FeatureSurfaceMergeAffectedIds],
    tables: &[crate::feature::entity::FeatureEntityTable],
    feature_id: u32,
) -> Vec<u32> {
    let Some(ids) = surface_merge_quilt_ids(affected_ids, replay, feature_id) else {
        return Vec::new();
    };
    let Some(consumer_offset) =
        surface_merge_quilt_state_offset(affected_ids, replay, feature_id, ids)
    else {
        return Vec::new();
    };
    let mut dependencies = Vec::new();
    for &entity_id in ids {
        let Some(owner) =
            preceding_other_producer(tables, feature_id, entity_id, |(_, entry_offset, _, _)| {
                entry_offset < consumer_offset
            })
        else {
            continue;
        };
        if !dependencies.contains(&owner) {
            dependencies.push(owner);
        }
    }
    dependencies
}

/// The records that state the ids a feature affects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in super::super) enum AffectedSource {
    /// The named rows of the feature.
    Named,
    /// The positional replay records of the feature.
    Replay,
}

/// Whether a named row states the ids of `kind` that `feature_id` affects.
pub(super) fn has_named_ids(
    records: &[crate::feature::rows::FeatureAffectedIds],
    feature_id: u32,
    kind: crate::feature::rows::AffectedIdKind,
) -> bool {
    records
        .iter()
        .any(|record| record.feature_id == feature_id && record.kind == kind)
}

/// The ids of `kind` that the named rows of `feature_id` agree on, or `replay`
/// where the feature has no such row.
pub(super) fn agreed_else_replay<'a>(
    records: &'a [crate::feature::rows::FeatureAffectedIds],
    feature_id: u32,
    kind: crate::feature::rows::AffectedIdKind,
    replay: impl FnOnce() -> Option<&'a [u32]>,
) -> Option<(&'a [u32], AffectedSource)> {
    if has_named_ids(records, feature_id, kind) {
        agreed_feature_affected_ids(records, feature_id, kind)
            .map(|ids| (ids, AffectedSource::Named))
    } else {
        replay().map(|ids| (ids, AffectedSource::Replay))
    }
}

fn agreed_feature_parent_ids(
    records: &[crate::feature::rows::FeatureAffectedIds],
    feature_id: u32,
) -> Vec<u32> {
    let mut strong_emitted = false;
    let mut parent_emitted = false;
    let mut ids = Vec::new();
    for record in records.iter().filter(|record| {
        record.feature_id == feature_id
            && matches!(
                record.kind,
                crate::feature::rows::AffectedIdKind::StrongParents
                    | crate::feature::rows::AffectedIdKind::Parents
            )
    }) {
        let emitted = match record.kind {
            crate::feature::rows::AffectedIdKind::StrongParents => &mut strong_emitted,
            crate::feature::rows::AffectedIdKind::Parents => &mut parent_emitted,
            _ => continue,
        };
        if *emitted {
            continue;
        }
        *emitted = true;
        if let Some(agreed) = agreed_feature_affected_ids(records, feature_id, record.kind) {
            ids.extend_from_slice(agreed);
        }
    }
    ids
}

pub(in super::super) fn surface_prototype_feature_dependencies(
    scan: &ContainerScan,
) -> Result<BTreeMap<u32, Vec<u32>>, cadmpeg_core::CodecError> {
    let mut dependencies = BTreeMap::new();
    for (prototype, row, _, _) in unique_surface_prototype_associations(scan)? {
        let prototype = prototype.record();
        let mut fields = prototype
            .parameters
            .iter()
            .filter(|field| field.name == "parent_feats");
        let Some(field) = fields.next() else {
            continue;
        };
        if fields.next().is_some() {
            continue;
        }
        let crate::surface::SurfaceNamedValue::CompactIntArray(consumers) = &field.value else {
            continue;
        };
        add_surface_prototype_feature_dependencies(&mut dependencies, row.feature_id, consumers);
    }
    Ok(dependencies)
}

pub(in super::super) fn add_surface_prototype_feature_dependencies(
    dependencies: &mut BTreeMap<u32, Vec<u32>>,
    producer: u32,
    consumers: &[u32],
) {
    for &consumer in consumers {
        if consumer == 0 || consumer == producer {
            continue;
        }
        let producers = match dependencies.entry(consumer) {
            std::collections::btree_map::Entry::Vacant(entry) => entry.insert(Vec::new()),
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
        };
        if !producers.contains(&producer) {
            producers.push(producer);
        }
    }
}

pub(in super::super) fn reconcile_feature_links(
    scan: &ContainerScan,
    ir: &CadIr,
    source_carriers: &mut SourceUnitCarriers,
    prototype_dependencies: &BTreeMap<u32, Vec<u32>>,
) -> Result<(), cadmpeg_core::CodecError> {
    refresh_feature_outputs(
        &super::outputs::FeatureOutputIndex::new(scan, ir),
        source_carriers,
    )?;
    let emitted = source_carriers.feature_ids();
    for feature in source_carriers.features_mut() {
        let Some(feature_id) =
            crate::identity::numbered_identity(feature.id.as_str(), "creo:model:feature#")
        else {
            continue;
        };
        let mut native_dependencies = Vec::new();
        for dependency in native_feature_dependency_ids(
            &scan.features.affected_ids,
            admitted_recipe_operations(scan, feature_id),
            &scan.features.entity_tables,
            &scan.features.surface_merge_replay_affected_ids,
            &scan.surfaces.rows,
            (
                feature_id,
                prototype_dependencies
                    .get(&feature_id)
                    .map_or(&[], Vec::as_slice),
            ),
        ) {
            let text = format!("creo:model:feature#{dependency}");
            let id = IrFeatureId::mint(text).map_err(cadmpeg_core::CodecError::malformed)?;
            if emitted.contains(&id) && id != feature.id {
                native_dependencies.push(id);
            }
        }
        feature.recipe = admitted_feature_recipe(scan, feature_id);
        feature.recipe_parent = admitted_feature_recipe_parent(scan, feature_id)
            .map(|parent| IrFeatureId::mint(format!("creo:model:feature#{parent}")))
            .transpose()
            .map_err(CodecError::malformed)?
            .filter(|parent| parent != &feature.id && emitted.contains(parent));
        feature.dependencies = reconciled_dependencies(
            &feature.id,
            &feature.dependencies,
            native_dependencies
                .into_iter()
                .chain(feature.operation.producers().into_iter().cloned()),
            &emitted,
        )?;
    }
    Ok(())
}

pub(in super::super) fn reconciled_dependencies(
    feature_id: &IrFeatureId,
    established: &[IrFeatureId],
    native: impl IntoIterator<Item = IrFeatureId>,
    emitted: &BTreeSet<IrFeatureId>,
) -> Result<Vec<IrFeatureId>, CodecError> {
    let mut dependencies = Vec::new();
    for dependency in established {
        if !emitted.contains(dependency)
            || dependency == feature_id
            || dependencies.contains(dependency)
        {
            continue;
        }
        let id =
            IrFeatureId::mint(dependency.as_str().to_owned()).map_err(CodecError::malformed)?;
        dependencies.push(id);
    }
    for dependency in native {
        if emitted.contains(&dependency)
            && dependency != *feature_id
            && !dependencies.contains(&dependency)
        {
            dependencies.push(dependency);
        }
    }
    Ok(dependencies)
}

#[cfg(test)]
mod tests;
