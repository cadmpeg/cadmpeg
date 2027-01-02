// SPDX-License-Identifier: Apache-2.0
//! Sweeps of one section along a path.

use super::super::operation::{Operation, Sweep, SweepPath};
use super::super::sketch_ids::{model_sketch_id_with_counts, sketch_entity_id};
use super::super::sketch_transfer::recipe::feature_section_sweep_semantics_conflict;
use super::super::source_carriers::SourceUnitCarriers;
use super::super::uniqueness::{unique_feature_profile_definition, unique_feature_profile_ref};
use super::class_steps::references;
use super::dimensions::has_feature_form;
use super::draft::sweep_effect;
use crate::container::{section_region, ContainerScan};
use crate::feature::definitions::{FeatureSegmentKind, FeatureSegmentTable};
use crate::feature::entity::{sketch_curve_sources, FeatureEntityTable};
use crate::feature::operations::lists::Entry;
use crate::feature::operations::name_records;
use crate::feature::schema::SchemaClass;
use crate::feature::segment_rows::SegmentRow;
use cadmpeg_core::decode::exactly_one;
use cadmpeg_ir::design::options::BodyForm;
use cadmpeg_ir::design::regions::chains;
use std::collections::BTreeSet;

const PATH_SWEEP_FORM: u32 = 4;
const PATH_SWEEP_RECIPE: &[u8] = b"featvarswp";
/// The type of a reference to the curves of a sketch.
const CURVE_CHAIN_REFERENCE: u32 = 3;
const START_CAP_CLASS: u32 = 204;
const END_CAP_CLASS: u32 = 203;

/// The path sweep that the rows of a protrusion or cut state by their form.
pub(super) fn operation(
    scan: &ContainerScan,
    carriers: &SourceUnitCarriers,
    feature: u32,
    class: Option<SchemaClass>,
) -> Result<Option<Operation>, cadmpeg_core::CodecError> {
    let (class, kind) = match class {
        Some(class @ SchemaClass::Protrusion) => (class, "Protrusion"),
        Some(class @ SchemaClass::Cut) => (class, "Cut"),
        _ => return Ok(None),
    };
    if !has_feature_form(scan, feature, class, PATH_SWEEP_FORM)
        || feature_section_sweep_semantics_conflict(scan, feature)
    {
        return Ok(None);
    }
    let Some(named) = recipe_agrees(scan, feature, class) else {
        return Ok(None);
    };
    Ok(Some(Operation::Sweep(Sweep {
        profile: unique_feature_profile_ref(scan, carriers, feature),
        path: path(scan, carriers, feature, &references(scan, feature)),
        effect: sweep_effect(scan, carriers, feature, kind, false)?,
        solid: capped_solid(&scan.features.entity_tables, feature),
        form_only: !named,
    })))
}

/// Whether name records state the path-sweep recipe of the feature. A record
/// with another recipe or class gives `None`.
fn recipe_agrees(scan: &ContainerScan, feature: u32, class: SchemaClass) -> Option<bool> {
    let mut named = false;
    for record in scan
        .framing
        .sections
        .iter()
        .filter(|section| matches!(section.name(), "MdlStatus" | "DEPDB_DATA"))
        .filter_map(|section| section_region(&scan.framing.data, section))
        .flat_map(name_records)
        .filter(|record| record.feature_id == feature)
    {
        (record.root_schema_class == class && record.recipe == PATH_SWEEP_RECIPE).then_some(())?;
        named = true;
    }
    Some(named)
}

fn path(
    scan: &ContainerScan,
    carriers: &SourceUnitCarriers,
    feature: u32,
    references: &[Entry<'_>],
) -> Option<SweepPath> {
    let chain = exactly_one(references.iter().filter(|entry| {
        entry.kind == CURVE_CHAIN_REFERENCE
            && entry.feature != 0
            && entry.feature != feature
            && !entry.keys.is_empty()
    }))?;
    let sources = sketch_curve_sources(&scan.features.entity_tables, chain.feature, &chain.keys)?;
    let definition = unique_feature_profile_definition(
        &scan.features.definitions,
        &scan.features.section_transforms,
        chain.feature,
    )?;
    let sketch = model_sketch_id_with_counts(carriers.definition_counts(scan), definition)?;
    let section = carriers.section(&sketch)?;
    let segments = definition.segments.as_ref()?;
    let mut ends = Vec::new();
    for source in &sources {
        match segments.rows.get(*source)? {
            SegmentRow::Point(_) => return None,
            SegmentRow::Ordinary(segment) => match segment.kind {
                FeatureSegmentKind::Point(_) => return None,
                FeatureSegmentKind::Line(points) | FeatureSegmentKind::Arc(points) => {
                    ends.push(points);
                }
            },
            SegmentRow::BoundedCurve(segment) => ends.push(segment.point_ids),
            _ => {}
        }
    }
    let ordered = if sources.len() == 1 {
        sources
    } else if ends.len() == sources.len() {
        chains::path(&ends, |curve| curve)?
            .links
            .iter()
            .map(|link| sources.get(link.curve).copied())
            .collect::<Option<Vec<_>>>()?
    } else {
        return draws_only(segments, &sources).then_some(SweepPath {
            sketch,
            curves: None,
        });
    };
    let curves = ordered
        .into_iter()
        .map(|source| {
            sketch_entity_id(&sketch, source).filter(|curve| section.curve(curve).is_some())
        })
        .collect::<Option<Vec<_>>>()?;
    Some(SweepPath {
        sketch,
        curves: Some(curves),
    })
}

/// Whether the section draws `curves` and no other curve that is not
/// construction, so that the sketch is the same path as these curves.
fn draws_only(segments: &FeatureSegmentTable, curves: &[u32]) -> bool {
    let rows = &segments.rows;
    let curves = curves.iter().copied().collect::<BTreeSet<_>>();
    segments.is_complete()
        && rows.conflicting_ids().next().is_none()
        && rows.unique_ids().all(|id| {
            curves.contains(&id)
                || rows.excludes_profile(id)
                || match rows.get(id) {
                    Some(SegmentRow::Point(_)) => true,
                    Some(SegmentRow::Ordinary(segment)) => {
                        matches!(segment.kind, FeatureSegmentKind::Point(_))
                    }
                    _ => false,
                }
        })
}

/// A solid where the one entity table of the feature names a cap at both ends.
fn capped_solid(tables: &[FeatureEntityTable], feature: u32) -> Option<BodyForm> {
    let table = exactly_one(tables.iter().filter(|table| table.feature_id == feature))?;
    let has = |class| table.entries.iter().any(|entry| entry.class_id() == class);
    (has(START_CAP_CLASS) && has(END_CAP_CLASS)).then_some(BodyForm::Solid)
}

#[cfg(test)]
mod tests;
