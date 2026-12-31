// SPDX-License-Identifier: Apache-2.0
//! Feature dimension parameters, relation tables, and transfer.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_ir::{AnnotationBuilder, Exactness};
use std::collections::{BTreeMap, BTreeSet};

use crate::container::ContainerScan;
use crate::decode::parameter::{Parameter, ParameterReading, ParameterSource};
use crate::feature::definitions::SolverSubtable;

use super::super::native::annotate;
use super::super::sketch_ids::{
    definition_id_counts, feature_sketch_record_id, model_sketch_id_with_counts,
    section_owner_feature_id, sketch_identity_scope,
};

pub(in super::super) fn has_feature_form(
    scan: &ContainerScan,
    feature_id: u32,
    class: crate::feature::schema::SchemaClass,
    form: u32,
) -> bool {
    let mut rows = scan
        .features
        .rows
        .iter()
        .filter(|row| row.feature_id == feature_id)
        .peekable();
    rows.peek().is_some()
        && rows.all(|row| row.root_schema_class == Some(class) && row.feature_form() == Some(form))
}

pub(in super::super) fn unique_dimension_value<T: PartialEq>(
    dimensions: &[crate::feature::dimensions::ModelDimension],
    feature_id: u32,
    dim_type: u32,
    convert: impl Fn(f64) -> Option<T>,
) -> Option<T> {
    let mut value = None;
    for dimension in dimensions
        .iter()
        .filter(|row| row.feature_id == Some(feature_id) && row.dim_type == dim_type)
    {
        let candidate = convert(dimension.value?)?;
        if value
            .as_ref()
            .is_some_and(|previous| previous != &candidate)
        {
            return None;
        }
        value = Some(candidate);
    }
    value
}

pub(in crate::decode) fn dimension_measurement_value(
    dimension: &crate::feature::definitions::FeatureDimension,
) -> Option<f64> {
    let stored = dimension.value.resolved()?;
    let value = if dimension.dimension_type == 4 {
        2.0 * stored
    } else {
        stored
    };
    value.is_finite().then_some(value)
}

pub(in crate::decode) fn linear_dimension_measurement_value(
    dimension: &crate::feature::definitions::FeatureDimension,
) -> Option<f64> {
    matches!(dimension.dimension_type, 1..=5)
        .then(|| dimension_measurement_value(dimension))
        .flatten()
}

pub(in crate::decode) fn diameter_projection_losses(
    scan: &ContainerScan,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let names = scan
        .features
        .definitions
        .iter()
        .filter_map(|definition| Some((definition.identity.id(), definition.dimensions.as_ref()?)))
        .flat_map(|(id, table)| table.rows.iter().map(move |dimension| (id, dimension)))
        .filter(|(_, dimension)| {
            dimension.dimension_type == 4
                && dimension.value.resolved().is_some()
                && dimension_measurement_value(dimension).is_none()
        })
        .map(|(id, dimension)| format!("{id} (dimension {})", dimension.external_id))
        .collect::<Vec<_>>();
    crate::loss::CreoLossCode::SectionDiameterValueUnresolved
        .notes_naming(
            "Diameter parameters of these section definitions retain native radius values whose \
             doubled values are not finite",
            &names,
        )
        .collect()
}

pub(in super::super) fn feature_dimension_parameter_row_id(
    sketch: &SketchId,
    external_id: u32,
    occurrence: Option<usize>,
) -> Result<Option<ParameterId>, cadmpeg_core::CodecError> {
    let text = if let Some(occurrence) = occurrence {
        let ordinal = occurrence.checked_add(1_usize).ok_or_else(|| {
            cadmpeg_core::CodecError::malformed("Creo dimension parameter identity overflows")
        })?;
        format!(
            "creo:featdefs:parameter#{}:{external_id}:{ordinal}",
            sketch_identity_scope(sketch),
        )
    } else {
        format!(
            "creo:featdefs:parameter#{}:{external_id}",
            sketch_identity_scope(sketch),
        )
    };
    Ok(ParameterId::try_from(text).ok())
}

pub(in super::super) fn resolved_feature_dimension_parameter<'a>(
    sketch: &SketchId,
    table: &'a crate::feature::definitions::FeatureDimensionTable,
    ordinal: usize,
) -> Result<
    Option<(
        &'a crate::feature::definitions::FeatureDimension,
        ParameterId,
    )>,
    cadmpeg_core::CodecError,
> {
    if !feature_dimension_table_complete(table) {
        return Ok(None);
    }
    let Some(dimension) = table.rows.get(ordinal) else {
        return Ok(None);
    };
    if table.rows.iter().enumerate().any(|(index, candidate)| {
        index != ordinal && candidate.external_id == dimension.external_id
    }) {
        return Ok(None);
    }
    Ok(
        feature_dimension_parameter_row_id(sketch, dimension.external_id, None)?
            .map(|parameter| (dimension, parameter)),
    )
}

pub(in super::super) fn planned_feature_dimension_parameter_ids(
    scan: &ContainerScan,
) -> BTreeSet<ParameterId> {
    let mut ids = BTreeSet::new();
    let counts = definition_id_counts(scan);
    for definition in &scan.features.definitions {
        let Some(table) = &definition.dimensions else {
            continue;
        };
        let Some(sketch) = model_sketch_id_with_counts(&counts, definition) else {
            continue;
        };
        if !feature_dimension_table_complete(table) {
            continue;
        }
        for dimension in crate::identity::uniquely_identified_rows(&table.rows, |d| d.external_id) {
            let text = format!(
                "creo:featdefs:parameter#{}:{}",
                crate::decode::sketch_ids::sketch_identity_scope(&sketch),
                dimension.external_id,
            );
            let Ok(parameter) = ParameterId::try_from(text) else {
                continue;
            };
            ids.insert(parameter);
        }
    }
    ids
}

pub(in super::super) fn feature_dimension_table_complete(
    table: &crate::feature::definitions::FeatureDimensionTable,
) -> bool {
    usize::try_from(table.declared_count).ok() == Some(table.rows.len())
}

pub(in super::super) fn feature_relation_table_complete(
    table: &crate::feature::definitions::FeatureRelationTable,
) -> bool {
    feature_relation_table_expected_rows(table) == Some(table.rows.len())
}

pub(in super::super) fn feature_relation_table_expected_rows(
    table: &crate::feature::definitions::FeatureRelationTable,
) -> Option<usize> {
    match table.declared_count {
        0 => None,
        1 => Some(0),
        count => count
            .checked_sub(2_u32)
            .and_then(|n| usize::try_from(n).ok()),
    }
}

pub(in super::super) fn feature_relation_table_missing_rows(
    table: &crate::feature::definitions::FeatureRelationTable,
) -> Result<usize, cadmpeg_core::CodecError> {
    let Some(expected) = feature_relation_table_expected_rows(table) else {
        return Ok(0);
    };
    expected.checked_sub(table.rows.len()).ok_or_else(|| {
        cadmpeg_core::CodecError::malformed("relation row count exceeds the declared count")
    })
}

pub(in super::super) fn feature_skamp_table_complete(
    table: &crate::feature::definitions::FeatureRelationTable,
) -> bool {
    table
        .skamps
        .as_ref()
        .is_none_or(SolverSubtable::is_complete)
}

pub(in super::super) fn feature_dimension_parameter_layout(
    keys: &[(SketchId, u32)],
) -> Result<Vec<(String, Option<usize>)>, cadmpeg_core::CodecError> {
    let unique_local_ids = cadmpeg_core::decode::unique_keys(keys);
    let mut local_occurrences = BTreeMap::<&(SketchId, u32), usize>::new();
    let mut layout = Vec::new();
    for key @ (sketch, external_id) in keys {
        if unique_local_ids.contains(key) {
            layout.push((format!("d{external_id}"), None));
            continue;
        }
        let next = local_occurrences.entry(key).or_insert(0_usize);
        let occurrence = *next;
        *next = next.checked_add(1_usize).ok_or_else(|| {
            cadmpeg_core::CodecError::malformed("Creo dimension parameter occurrence overflows")
        })?;
        let name = format!("d{}_{external_id}_{next}", sketch_identity_scope(sketch));
        layout.push((name, Some(occurrence)));
    }
    Ok(layout)
}

pub(in super::super) fn transfer_feature_dimensions(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    annotations: &mut AnnotationBuilder,
    source_carriers: &mut crate::decode::source_carriers::SourceUnitCarriers,
) -> Result<(usize, BTreeMap<String, ParameterId>), cadmpeg_core::CodecError> {
    let feature_ids = source_carriers.feature_ids();
    let mut candidates = Vec::new();
    let counts = definition_id_counts(scan);
    for definition in &scan.features.definitions {
        let Some(sketch) = model_sketch_id_with_counts(&counts, definition) else {
            continue;
        };
        let Some(owner) = section_owner_feature_id(scan, definition.identity.id(), &sketch) else {
            continue;
        };
        if !feature_ids.contains(&owner) {
            continue;
        }
        let Some(table) = &definition.dimensions else {
            continue;
        };
        for (source_ordinal, dimension) in table.rows.iter().enumerate() {
            candidates.push((sketch.clone(), definition, source_ordinal, dimension));
        }
    }
    candidates.as_mut_slice().sort_by(
        |(_, left, left_ordinal, _), (_, right, right_ordinal, _)| {
            (left.offset, left.identity.id(), *left_ordinal).cmp(&(
                right.offset,
                right.identity.id(),
                *right_ordinal,
            ))
        },
    );
    let mut keys = Vec::new();
    for (sketch, _, _, dimension) in &candidates {
        keys.push((sketch.clone(), dimension.external_id));
    }
    let layout = feature_dimension_parameter_layout(&keys)?;
    let unique_external_ids =
        cadmpeg_core::decode::unique_keys(keys.iter().map(|(_, external_id)| *external_id));
    let transferred = layout.len();
    let mut relation_parameters = BTreeMap::new();
    for ((sketch, definition, source_ordinal, dimension), (name, occurrence)) in
        candidates.into_iter().zip(layout)
    {
        let Some(owner_id) = section_owner_feature_id(scan, definition.identity.id(), &sketch)
        else {
            continue;
        };
        let Some(id) =
            feature_dimension_parameter_row_id(&sketch, dimension.external_id, occurrence)?
        else {
            continue;
        };
        if unique_external_ids.contains(&dimension.external_id) {
            relation_parameters.insert(format!("d{}", dimension.external_id), id.clone());
        }
        annotate(
            annotations,
            &id,
            "FeatDefs",
            cadmpeg_core::decode::u64_from_index(dimension.offset),
            "section_dimension",
            Exactness::Derived,
        )?;
        let reading =
            dimension_measurement_value(dimension).and_then(|value| match dimension.unit() {
                crate::feature::definitions::DimensionUnit::Radians => {
                    Angle::new(value).map(ParameterReading::Angle)
                }
                crate::feature::definitions::DimensionUnit::Millimeters => {
                    Length::new(value).map(ParameterReading::Length)
                }
                crate::feature::definitions::DimensionUnit::SchemaDefined => {
                    cadmpeg_ir::scalar::FiniteReal::new(value).map(ParameterReading::Real)
                }
            });
        ctx.charge_entities(1, "admit Creo model parameters")?;
        source_carriers.admit_parameter(Parameter {
            id,
            owner: owner_id,
            name,
            reading,
            source: ParameterSource::Dimension {
                definition: definition.identity.id(),
                row: source_ordinal,
                dimension: dimension.clone(),
            },
            dependencies: Vec::new(),
            native_ref: feature_sketch_record_id(&counts, definition),
        });
    }
    Ok((transferred, relation_parameters))
}

#[cfg(test)]
mod tests;
