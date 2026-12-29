// SPDX-License-Identifier: Apache-2.0
//! Sketch native identity, table headers, and feature-definition record ids.

use std::collections::BTreeMap;

use cadmpeg_ir::design::ids::FeatureId as IrFeatureId;
use cadmpeg_ir::design::ids::{SketchConstraintId, SketchEntityId, SketchId};
use cadmpeg_ir::ids::CurveId;

use crate::container::ContainerScan;

use super::feature_history::outputs::{has_rejected_state, owned_section_feature_id};
use super::native_records::{CreoSketchBucketHeader, CreoSketchTableHeader, CreoSketchTableKind};
use crate::uniqueness::exactly_one;

pub(super) fn feature_definition_has_sketch_design(
    definition: &crate::feature::definitions::FeatureDefinition,
) -> bool {
    if definition.variables.is_some()
        || definition.segments.is_some()
        || definition.trim_entities.is_some()
        || definition.trim_vertices.is_some()
        || definition.order_table.is_some()
        || definition.section_3d.is_some()
        || definition.saved_section.is_some()
        || definition.dimensions.is_some()
        || definition.relations.is_some()
    {
        return true;
    }
    crate::feature::definitions::equation_table(&definition.body, 0, definition.body.len())
        .is_some()
}

pub(super) fn sketch_table_headers(
    definition: &crate::feature::definitions::FeatureDefinition,
) -> Result<Vec<CreoSketchTableHeader>, cadmpeg_core::CodecError> {
    let mut headers = Vec::new();
    let mut push = |kind, row_count, offset| -> Result<(), cadmpeg_core::CodecError> {
        headers.push(CreoSketchTableHeader {
            kind,
            row_count,
            offset,
        });
        Ok(())
    };
    if let Some(table) = &definition.variables {
        push(
            CreoSketchTableKind::Variables {
                declared_count: table.declared_count,
                entity_ref: table.entity_ref,
            },
            table.rows.len(),
            table.offset,
        )?;
    }
    if let Some(table) =
        crate::feature::definitions::equation_table(&definition.body, 0, definition.body.len())
    {
        push(
            CreoSketchTableKind::Equations {
                declared_count: table.declared_count,
                entity_ref: table.entity_ref,
            },
            table.rows.len(),
            definition.body_position(table.offset)?.source()?.get(),
        )?;
    }
    if let Some(table) = &definition.segments {
        push(
            CreoSketchTableKind::Segments {
                declared_count: table.declared_count,
                entity_ref: table.entity_ref,
            },
            table.rows.len(),
            table.offset,
        )?;
    }
    if let Some(table) = &definition.trim_entities {
        let mut buckets = Vec::new();
        buckets.extend(table.buckets.iter().map(|bucket| CreoSketchBucketHeader {
            index: bucket.index,
            declared_entry_count: bucket.declared_entry_count,
            decoded_entry_count: bucket.decoded_entry_count,
            offset: bucket.offset,
        }));
        push(
            CreoSketchTableKind::TrimEntities {
                declared_count: table.declared_count,
                entity_ref: table.entity_ref,
                entry_ref: table.entry_ref,
                buckets,
            },
            table.rows.len(),
            table.offset,
        )?;
    }
    if let Some(table) = &definition.trim_vertices {
        let mut buckets = Vec::new();
        buckets.extend(table.buckets.iter().map(|bucket| CreoSketchBucketHeader {
            index: bucket.index,
            declared_entry_count: bucket.declared_entry_count,
            decoded_entry_count: bucket.decoded_entry_count,
            offset: bucket.offset,
        }));
        push(
            CreoSketchTableKind::TrimVertices {
                declared_count: table.declared_count,
                entity_ref: table.entity_ref,
                entry_ref: table.entry_ref,
                buckets,
            },
            table.rows.len(),
            table.offset,
        )?;
    }
    if let Some(table) = &definition.order_table {
        push(
            CreoSketchTableKind::Order {
                declared_count: table.declared_count,
                entity_ref: table.entity_ref,
            },
            table.rows.len(),
            table.offset,
        )?;
    }
    if let Some(table) = &definition.dimensions {
        push(
            CreoSketchTableKind::Dimensions {
                declared_count: table.declared_count,
                entity_ref: table.entity_ref,
            },
            table.rows.len(),
            table.offset,
        )?;
    }
    if let Some(table) = &definition.relations {
        push(
            CreoSketchTableKind::Relations {
                declared_count: table.declared_count,
                entity_ref: table.entity_ref,
            },
            table.rows.len(),
            table.offset,
        )?;
        if let Some(header) = table.skamps.as_ref().and_then(|table| table.header()) {
            push(
                CreoSketchTableKind::SolverIncidences {
                    declared_count: header.declared_count,
                    entity_ref: header.entity_ref,
                },
                table.skamps().len(),
                header.offset,
            )?;
        }
        if let Some(header) = table.triples.as_ref().and_then(|table| table.header()) {
            push(
                CreoSketchTableKind::RelationTriples {
                    declared_count: header.declared_count,
                    entity_ref: header.entity_ref,
                },
                table.triples().len(),
                header.offset,
            )?;
        }
    }
    if let Some(table) = &definition.saved_section {
        push(
            CreoSketchTableKind::SavedEntities,
            table.entities.len(),
            table.offset,
        )?;
    }
    headers.as_mut_slice().sort_by_key(|left| left.offset);
    Ok(headers)
}

pub(super) fn binary_flag_value(flag: crate::feature::definitions::BinaryFlag) -> bool {
    match flag {
        crate::feature::definitions::BinaryFlag::Clear => false,
        crate::feature::definitions::BinaryFlag::Set => true,
    }
}

/// How many definitions share each identity. A later edit of `scan` needs a new map.
pub(super) fn definition_id_counts(scan: &ContainerScan) -> BTreeMap<u32, usize> {
    let mut counts = BTreeMap::new();
    for definition in &scan.features.definitions {
        *counts.entry(definition.identity.id()).or_default() += 1;
    }
    counts
}

/// The record id of one definition. A repeated or zero identity uses the definition offset.
pub(super) fn definition_scoped_id(
    counts: &BTreeMap<u32, usize>,
    definition: &crate::feature::definitions::FeatureDefinition,
    prefix: &str,
) -> String {
    let id = definition.identity.id();
    let key = if id == 0 || counts.get(&id).copied() != Some(1) {
        format!("offset:{}", definition.offset)
    } else {
        id.to_string()
    };
    format!("{prefix}#{key}")
}

pub(super) fn feature_definition_record_id(
    scan: &ContainerScan,
    definition: &crate::feature::definitions::FeatureDefinition,
) -> String {
    definition_scoped_id(
        &definition_id_counts(scan),
        definition,
        "creo:featdefs:feature_definition",
    )
}

pub(super) fn feature_sketch_record_id(
    counts: &BTreeMap<u32, usize>,
    definition: &crate::feature::definitions::FeatureDefinition,
) -> String {
    definition_scoped_id(counts, definition, "creo:featdefs:sketch")
}

pub(super) fn feature_sketch_record_id_in_scan(
    scan: &ContainerScan,
    definition: &crate::feature::definitions::FeatureDefinition,
) -> String {
    feature_sketch_record_id(&definition_id_counts(scan), definition)
}

pub(super) fn model_sketch_id_with_counts(
    counts: &BTreeMap<u32, usize>,
    definition: &crate::feature::definitions::FeatureDefinition,
) -> Option<SketchId> {
    SketchId::try_from(definition_scoped_id(
        counts,
        definition,
        "creo:model:sketch",
    ))
    .ok()
}

pub(super) fn model_sketch_id(
    scan: &ContainerScan,
    definition: &crate::feature::definitions::FeatureDefinition,
) -> Option<SketchId> {
    model_sketch_id_with_counts(&definition_id_counts(scan), definition)
}

pub(super) fn sketch_identity_scope(sketch: &SketchId) -> &str {
    sketch
        .as_str()
        .strip_prefix("creo:model:sketch#")
        .unwrap_or(sketch.as_str())
}

pub(in crate::decode) fn sketch_member_text(
    sketch: &SketchId,
    kind: &str,
    suffix: impl std::fmt::Display,
) -> String {
    format!(
        "creo:featdefs:{kind}#{}:{suffix}",
        sketch_identity_scope(sketch),
    )
}

pub(super) fn sketch_entity_id(
    sketch: &SketchId,
    suffix: impl std::fmt::Display,
) -> Option<SketchEntityId> {
    SketchEntityId::try_from(sketch_member_text(sketch, "sketch_entity", suffix)).ok()
}

pub(super) fn sketch_constraint_id(
    sketch: &SketchId,
    suffix: impl std::fmt::Display,
) -> Option<SketchConstraintId> {
    SketchConstraintId::try_from(sketch_member_text(sketch, "sketch_constraint", suffix)).ok()
}

pub(super) fn sketch_native_ref(sketch: &SketchId) -> String {
    format!("creo:featdefs:sketch#{}", sketch_identity_scope(sketch))
}

pub(super) fn typed_sketch_section_curve_id(
    sketch: &SketchId,
    suffix: impl std::fmt::Display,
) -> Option<CurveId> {
    let namespace = &crate::identity::FEATDEFS_SECTION_CURVE;
    let text = format!(
        "{}:{}:{}#{}:{suffix}",
        namespace.format(),
        namespace.scope(),
        namespace.kind(),
        sketch_identity_scope(sketch)
    );
    CurveId::try_from(text).ok()
}

pub(super) fn sketch_point_ref(sketch: &SketchId, point: u32) -> String {
    format!(
        "creo:featdefs:sketch#{}:point#{point}",
        sketch_identity_scope(sketch)
    )
}

pub(super) fn sketch_feature_id(sketch: &SketchId) -> Option<IrFeatureId> {
    let namespace = &crate::identity::MODEL_SKETCH_FEATURE;
    let text = format!(
        "{}:{}:{}#{}",
        namespace.format(),
        namespace.scope(),
        namespace.kind(),
        sketch_identity_scope(sketch)
    );
    IrFeatureId::try_from(text).ok()
}

pub(super) fn listed_section_feature_id(scan: &ContainerScan, definition_id: u32) -> Option<u32> {
    owned_section_feature_id(scan, definition_id)
        .filter(|feature_id| !has_rejected_state(scan, *feature_id))
}

pub(super) fn section_owner_feature_id(
    scan: &ContainerScan,
    definition_id: u32,
    sketch: &SketchId,
) -> Option<IrFeatureId> {
    let text = if let Some(feature_id) = listed_section_feature_id(scan, definition_id) {
        format!("creo:model:feature#{feature_id}")
    } else {
        format!(
            "creo:model:sketch_feature#{}",
            sketch_identity_scope(sketch)
        )
    };
    IrFeatureId::try_from(text).ok()
}

pub(super) fn owning_feature_definition_ref_with_counts(
    scan: &ContainerScan,
    counts: &BTreeMap<u32, usize>,
    feature_id: u32,
) -> Option<String> {
    let definition = exactly_one(
        scan.features
            .definitions
            .iter()
            .filter(|definition| definition.identity.owner_feature_id() == Some(feature_id)),
    )?;
    Some(definition_scoped_id(
        counts,
        definition,
        "creo:featdefs:feature_definition",
    ))
}

#[cfg(test)]
pub(super) fn owning_feature_definition_ref(
    scan: &ContainerScan,
    feature_id: u32,
) -> Option<String> {
    owning_feature_definition_ref_with_counts(scan, &definition_id_counts(scan), feature_id)
}

#[cfg(test)]
mod tests;
