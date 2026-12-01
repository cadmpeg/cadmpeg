// SPDX-License-Identifier: Apache-2.0
//! The arenas of the earlier design model, copied from the records of the file.
//!
//! Conversion reads them. Nothing in this decoder does.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::names::NameKind;
use cadmpeg_ir::design::projection::restated::Restater;
use cadmpeg_ir::document::{CadIr, Model};
use cadmpeg_ir::features::evaluation::{
    FeatureEvaluation, FeatureResultMembers, FeatureResultTopology,
};
use cadmpeg_ir::features::parameters::{DesignParameter, DimensionDisplay, ParameterValue};
use cadmpeg_ir::features::selections::DistinctMembers;
use cadmpeg_ir::features::{Feature, FeatureContent, FeatureId, FeatureSourceContent, ParameterId};

use super::build::design_v11::names::{Names, EDGE, FACE, SURFACE};
use super::feature_history::dimensions::dimension_measurement_value;
use super::feature_history::outputs::insert_feature_source_property;
use super::feature_record::{FeatureRecord, RowParameter, RowValue};
use super::feature_result::FeatureResult;
use super::operation::Operation;
use super::parameter::{Parameter, ParameterReading, ParameterSource};
use super::source_carriers::SourceUnitCarriers;

mod operation;
pub(super) mod section;

/// Copies the records of the file to the arenas, which stay empty where they
/// cannot hold one of the records.
pub(super) fn fill(carriers: &SourceUnitCarriers, ir: &mut CadIr) {
    if copy(carriers, &mut ir.model).is_err() {
        let model = &mut ir.model;
        model.features.clear();
        model.feature_result_topologies.clear();
        model.parameters.clear();
        model.sketches.clear();
        model.sketch_entities.clear();
        model.sketch_constraints.clear();
    }
}

fn copy(carriers: &SourceUnitCarriers, model: &mut Model) -> Result<(), CodecError> {
    for result in carriers.results() {
        model.feature_result_topologies.push(result.arena()?);
    }
    for parameter in carriers.parameters() {
        model.parameters.push(parameter.arena()?);
    }
    for section in carriers.sections() {
        model.sketch_entities.extend(section.arena_entities()?);
        model.sketches.push(section.arena_sketch()?);
        for relation in &section.relations {
            model.sketch_constraints.push(relation.arena(section)?);
        }
    }
    for feature in carriers.features() {
        model.features.push(feature.arena()?);
    }
    for feature in carriers.features() {
        if let Some(parent) = &feature.copy.regeneration_parent {
            model.set_feature_regeneration_parent(&feature.id, parent)?;
        }
    }
    Ok(())
}

/// What the feature arena holds of a feature beside what its record states.
/// Conversion reads it; `design` does not.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct ArenaCopy {
    /// The label of a feature whose rows store no name.
    pub(super) label: Option<String>,
    pub(super) ordinal: u64,
    /// Values the decoder computes beside those the rows store.
    pub(super) computed: Vec<RowParameter>,
    pub(super) source_properties: BTreeMap<String, String>,
    pub(super) source_tag: Option<String>,
    pub(super) source_text: Option<String>,
    /// The parameters that the record of the feature holds, in their order.
    pub(super) source_parameters: Vec<ParameterId>,
    /// The recipe parent of the feature, which precedes it.
    pub(super) regeneration_parent: Option<FeatureId>,
}

impl FeatureRecord {
    /// The copy of the record that the feature arena holds.
    fn arena(&self) -> Result<Feature, CodecError> {
        let copy = &self.copy;
        let parameters = parameter_texts(self.parameters.iter().chain(&copy.computed));
        let mut source_properties = copy.source_properties.clone();
        if !matches!(self.operation, Operation::Native { .. }) {
            for (name, value) in &parameters {
                insert_feature_source_property(
                    &mut source_properties,
                    format_args!("native_parameter.{name}"),
                    value,
                );
            }
        }
        let distinct = |error| CodecError::from(error);
        Ok(Feature {
            product_definition: None,
            id: self.id.clone(),
            ordinal: copy.ordinal,
            name: self.name.clone().or_else(|| copy.label.clone()),
            suppressed: Some(false),
            dependencies: DistinctMembers::try_from(self.dependencies.clone()).map_err(distinct)?,
            source_properties: cadmpeg_core::text::named_entries(
                self.id.as_str(),
                source_properties,
            )?,
            source_tag: copy.source_tag.clone(),
            source_text: copy.source_text.clone(),
            source_content: FeatureContent::try_from(
                copy.source_parameters
                    .iter()
                    .cloned()
                    .map(FeatureSourceContent::Parameter)
                    .collect::<Vec<_>>(),
            )?,
            evaluation: FeatureEvaluation::new(
                self.operation.arena(&self.id, parameters)?,
                DistinctMembers::try_from(self.outputs.clone()).map_err(distinct)?,
            ),
            native_ref: self.native_ref.clone(),
        })
    }
}

/// The texts of row values by name. A repeated name takes the number of its
/// occurrence.
fn parameter_texts<'a>(
    parameters: impl IntoIterator<Item = &'a RowParameter>,
) -> BTreeMap<String, String> {
    let mut texts = BTreeMap::new();
    for RowParameter { name, value } in parameters {
        let mut add = |name: &str, text: String| {
            let mut key = name.to_owned();
            let mut occurrence = 2usize;
            while texts.contains_key(&key) {
                key = format!("{name}#{occurrence}");
                occurrence += 1;
            }
            texts.insert(key, text);
        };
        if let RowValue::Generated(entities) = value {
            for generated in entities {
                let entity = format!("generated_entity.{}", generated.entity);
                add(
                    &format!("{entity}.source_section_entity_id"),
                    generated.source.to_string(),
                );
                add(
                    &format!("{entity}.entry_class"),
                    generated.class.to_string(),
                );
            }
        } else {
            add(name, value.to_string());
        }
    }
    texts
}

impl FeatureResult {
    /// The result topology arena's copy of the result.
    pub(super) fn arena(&self) -> Result<FeatureResultTopology, CodecError> {
        let local = |kind: &str, ids: &[u32]| {
            ids.iter()
                .map(|id| {
                    NonBlankString::new(format!("{kind}#{id}"))
                        .ok_or_else(|| CodecError::malformed("a feature result id is blank"))
                })
                .collect::<Result<Vec<_>, _>>()
        };
        let members = FeatureResultMembers::new(
            Vec::new(),
            local("surface", &self.surfaces)?,
            local("curve", &self.curves)?,
            Vec::new(),
        )
        .map_err(CodecError::malformed)?;
        Ok(FeatureResultTopology::new(
            self.copy.clone(),
            self.feature.clone(),
            members,
            None,
        ))
    }
}

impl Parameter {
    /// The parameter arena's copy of the parameter.
    pub(super) fn arena(&self) -> Result<DesignParameter, CodecError> {
        Ok(DesignParameter {
            product_definition: None,
            id: self.id.clone(),
            owner: Some(self.owner.clone()),
            ordinal: self.ordinal,
            name: self.name.clone(),
            expression: match &self.source {
                ParameterSource::Dimension { dimension, .. } => {
                    dimension_measurement_value(dimension)
                        .map(|value| value.to_string())
                        .unwrap_or_default()
                }
                ParameterSource::Assignment { assignment, .. } => assignment.expression.clone(),
            },
            display: match &self.source {
                ParameterSource::Dimension { dimension, .. } => match dimension.dimension_type {
                    0x03 => Some(DimensionDisplay::Radius),
                    0x04 => Some(DimensionDisplay::Diameter),
                    _ => None,
                },
                ParameterSource::Assignment { .. } => None,
            },
            value: match &self.reading {
                Some(ParameterReading::Length(value)) => Some(ParameterValue::Length(*value)),
                Some(ParameterReading::Angle(value)) => Some(ParameterValue::Angle(*value)),
                Some(ParameterReading::Real(value)) => Some(ParameterValue::Real(*value)),
                Some(ParameterReading::Text(value)) => Some(ParameterValue::String(value.clone())),
                Some(ParameterReading::Quantity(_)) | None => None,
            },
            dependencies: DistinctMembers::try_from(self.dependencies.clone())?,
            properties: cadmpeg_core::text::named_entries(
                self.id.as_str(),
                self.arena_properties(),
            )?,
            pmi: None,
            native_ref: Some(self.native_ref.clone()),
        })
    }

    fn arena_properties(&self) -> BTreeMap<String, String> {
        let mut properties = BTreeMap::new();
        let mut insert = |name: &str, value: String| {
            properties.insert(name.to_owned(), value);
        };
        match &self.source {
            ParameterSource::Dimension {
                definition,
                row,
                dimension,
            } => {
                insert("definition_id", definition.to_string());
                insert("source_ordinal", row.to_string());
                insert("external_id", dimension.external_id.to_string());
                insert("dimension_type", dimension.dimension_type.to_string());
                insert("direction_byte", dimension.direction_byte.to_string());
                if let Some(auxiliary) = dimension.auxiliary_value {
                    insert("auxiliary_value", auxiliary.to_string());
                }
                if dimension_measurement_value(dimension).is_none() {
                    insert("value_state", "unresolved".to_owned());
                }
                let token = dimension.value.unresolved_token();
                let encoding = match token {
                    Some([0x00, _, _]) => Some("three_byte_placeholder"),
                    Some([0x01, _, _, _]) => Some("four_byte_placeholder"),
                    _ => None,
                };
                if let (Some(token), Some(encoding)) = (token, encoding) {
                    insert("value_encoding", encoding.to_owned());
                    insert(
                        "value_token",
                        token
                            .iter()
                            .flat_map(|byte| [byte >> 4, byte & 0x0f])
                            .filter_map(|nibble| char::from_digit(nibble.into(), 16))
                            .collect(),
                    );
                }
            }
            ParameterSource::Assignment {
                ordinal,
                assignment,
                external,
                ambiguous,
                cyclic,
            } => {
                let independent = assignment
                    .dependencies
                    .iter()
                    .filter(|name| name.eq_ignore_ascii_case("t"))
                    .cloned()
                    .collect::<Vec<_>>();
                for (name, names) in [
                    ("external_dependencies", external),
                    ("ambiguous_dependencies", ambiguous),
                    ("independent_variables", &independent),
                    ("cyclic_dependencies", cyclic),
                ] {
                    if !names.is_empty() {
                        insert(name, names.join(","));
                    }
                }
                insert("source_assignment_ordinal", ordinal.to_string());
                insert("activation", assignment.activation.token().to_owned());
                if let Some((source_name, declared_unit)) = assignment.parameter_target() {
                    if let Some(unit) = declared_unit {
                        insert("declared_unit", unit.to_owned());
                    }
                    if source_name != self.name {
                        insert("source_name", source_name.to_owned());
                    }
                }
                if let Some(ParameterReading::Quantity(quantity)) = &self.reading {
                    let [length, mass, time, angle, temperature] = quantity.powers();
                    insert("evaluated_canonical_value", quantity.value().to_string());
                    insert(
                        "evaluated_dimension",
                        format!(
                            "length:{length},mass:{mass},time:{time},angle:{angle},\
                             temperature:{temperature}"
                        ),
                    );
                }
            }
        }
        properties
    }
}

impl Names {
    /// Accounts for the arena copies of `results`: the name table restates
    /// the copy of each result that names a current face or edge, where the
    /// table names every member with the producing feature (§5.7). A copy with
    /// a member the table does not name so is restated without its members: a
    /// member a later feature consumed is no current entity.
    pub(in crate::decode) fn restate_results(&self, results: &[FeatureResult], ir: &mut CadIr) {
        let numbered = |id: &str, prefix: &str| crate::identity::numbered_identity(id, prefix);
        let surfaces = ir
            .geometry
            .faces
            .iter()
            .filter_map(|face| numbered(face.id.as_str(), FACE))
            .chain(
                ir.geometry
                    .surfaces
                    .iter()
                    .filter_map(|surface| numbered(surface.id.as_str(), SURFACE)),
            )
            .collect::<BTreeSet<_>>();
        let edges = ir
            .geometry
            .edges
            .iter()
            .filter_map(|edge| numbered(edge.id.as_str(), EDGE))
            .collect::<BTreeSet<_>>();
        let named = |kind: NameKind, id: &u32, current: &BTreeSet<u32>, feature: &FeatureId| {
            current.contains(id) && self.producer(kind, *id).as_ref() == Some(feature)
        };
        for result in results {
            let members = result
                .surfaces
                .iter()
                .map(|id| named(NameKind::Face, id, &surfaces, &result.feature))
                .chain(
                    result
                        .curves
                        .iter()
                        .map(|id| named(NameKind::Edge, id, &edges, &result.feature)),
                )
                .collect::<Vec<_>>();
            if members.contains(&true) {
                let cut = members.contains(&false).then_some("members");
                ir.model
                    .restated_mut()
                    .record(result.copy.as_str(), Restater::Names, cut);
            }
        }
    }
}

#[cfg(test)]
mod tests;
