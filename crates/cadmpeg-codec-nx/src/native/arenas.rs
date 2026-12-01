// SPDX-License-Identifier: Apache-2.0
//! The arenas of the earlier design model, copied from the records of the
//! feature history.
//!
//! Conversion reads them. Nothing in this decoder does.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::projection::restated::Restater;
use cadmpeg_ir::document::{CadIr, Model};
use cadmpeg_ir::features::evaluation::FeatureEvaluation;
use cadmpeg_ir::features::parameters::{DesignParameter, ParameterValue};
use cadmpeg_ir::features::selections::{BodySelection, DistinctMembers};
use cadmpeg_ir::features::tree::{FeatureTreeNodeRole, TreeChildren};
use cadmpeg_ir::features::{
    Feature, FeatureContent, FeatureDefinition, FeatureId, FeatureOperation, FeatureSourceContent,
};

use crate::decode::design_v11::results::{current, generated_by, members};

use super::operation::{
    Definition, EquationTable, ExpressionParameter, ExpressionValue, History, InitialBodies,
    Operation, ResultState,
};

mod operation;

/// What only the arena copy of an operation holds.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct ArenaCopy {
    /// The place of the label in the construction order.
    pub(crate) position: u64,
    pub(crate) dependencies: Vec<FeatureId>,
    pub(crate) source_properties: BTreeMap<String, String>,
    pub(crate) source_content: Vec<String>,
}

/// Copies the records of `history` to the arenas, which stay empty where they
/// cannot hold one of the records.
pub(in crate::native) fn fill(history: &History, model: &mut Model) {
    if copy(history, model).is_err() {
        model.configurations.clear();
        model.parameters.clear();
        model.features.clear();
        model.sketches.clear();
        model.sketch_entities.clear();
        model.feature_result_topologies.clear();
    }
}

fn copy(history: &History, model: &mut Model) -> Result<(), CodecError> {
    for (ordinal, arrangement) in (0_u32..).zip(&history.arrangements) {
        model.configurations.push(arrangement.arena(ordinal)?);
    }
    for parameter in &history.parameters {
        model.parameters.push(self::parameter(parameter)?);
    }
    for (ordinal, table) in (0_u64..).zip(&history.tables) {
        model.features.push(self::table(table, ordinal)?);
    }
    if let Some(initial) = &history.initial {
        model
            .features
            .push(initial_bodies(initial, history.initial_ordinal())?);
    }
    for operation in &history.operations {
        model
            .features
            .push(feature(operation, history.first_ordinal())?);
        if let Definition::Sketch(sketch) = &operation.definition {
            if !sketch.entities.is_empty() {
                let (sketch, entities) = sketch.arena(&operation.label)?;
                model.sketches.push(sketch);
                model.sketch_entities.extend(entities);
            }
        }
    }
    for result in &history.results {
        model
            .feature_result_topologies
            .push(result.arena().map_err(CodecError::malformed)?);
    }
    model
        .features
        .sort_by(|first, second| first.id.cmp(&second.id));
    Ok(())
}

fn parameter(parameter: &ExpressionParameter) -> Result<DesignParameter, CodecError> {
    Ok(DesignParameter {
        product_definition: None,
        id: parameter.id.clone(),
        owner: Some(parameter.owner.clone()),
        ordinal: parameter.ordinal,
        name: parameter.name.clone(),
        expression: parameter.expression.clone(),
        display: None,
        value: parameter.value.map(|value| match value {
            ExpressionValue::Length(value) => ParameterValue::Length(value),
            ExpressionValue::Angle(value) => ParameterValue::Angle(value),
        }),
        dependencies: DistinctMembers::try_from(parameter.dependencies.clone())?,
        properties: parameter.properties.clone(),
        pmi: None,
        native_ref: Some(parameter.native_ref.clone()),
    })
}

fn table(table: &EquationTable, ordinal: u64) -> Result<Feature, CodecError> {
    let content = table
        .parameters
        .iter()
        .map(|parameter| FeatureSourceContent::Parameter(parameter.clone()))
        .collect::<Vec<_>>();
    Ok(Feature {
        product_definition: None,
        id: table.id.clone(),
        ordinal,
        name: Some("NX expressions".to_owned()),
        suppressed: None,
        dependencies: DistinctMembers::default(),
        source_properties: BTreeMap::new(),
        source_tag: Some("hostglobalvariables".to_owned()),
        source_text: None,
        source_content: FeatureContent::try_from(content)?,
        evaluation: FeatureEvaluation::from_definition(FeatureDefinition::Operation(
            FeatureOperation::TreeNode {
                role: FeatureTreeNodeRole::Equations,
                children: TreeChildren::default(),
            },
        )),
        native_ref: None,
    })
}

fn initial_bodies(initial: &InitialBodies, ordinal: u64) -> Result<Feature, CodecError> {
    let bodies = DistinctMembers::try_from(initial.bodies.clone())?;
    Ok(Feature {
        product_definition: None,
        id: initial.id.clone(),
        ordinal,
        name: Some("Retained history input".to_owned()),
        suppressed: None,
        dependencies: DistinctMembers::default(),
        source_properties: initial
            .bindings
            .iter()
            .enumerate()
            .map(|(position, binding)| {
                (
                    cadmpeg_core::nonblank_literal!("segment_body_binding.{position}"),
                    binding.clone(),
                )
            })
            .collect(),
        source_tag: None,
        source_text: None,
        source_content: FeatureContent::default(),
        evaluation: FeatureEvaluation::new(
            FeatureDefinition::Operation(FeatureOperation::BaseFeature {
                bodies: BodySelection::Resolved {
                    bodies: bodies.clone(),
                    native: "nx:segment-body-bindings".to_owned(),
                },
            }),
            bodies,
        ),
        native_ref: None,
    })
}

fn feature(operation: &Operation, first_ordinal: u64) -> Result<Feature, CodecError> {
    let copy = &operation.copy;
    Ok(Feature {
        product_definition: None,
        id: operation.id.clone(),
        ordinal: first_ordinal + copy.position,
        name: Some(operation.label.clone()),
        suppressed: None,
        dependencies: DistinctMembers::try_from(copy.dependencies.clone())?,
        source_properties: cadmpeg_core::text::named_entries(
            &operation.native_ref,
            copy.source_properties.clone(),
        )?,
        source_tag: Some(operation.label.clone()),
        source_text: None,
        source_content: FeatureContent::text(copy.source_content.iter().cloned()),
        evaluation: FeatureEvaluation::new(
            operation.arena()?,
            DistinctMembers::try_from(operation.outputs.clone())?,
        ),
        native_ref: Some(operation.native_ref.clone()),
    })
}

/// Names the records of `history` that the stated design holds to the writers
/// of the model arenas.
pub(crate) fn restate(ir: &mut CadIr, history: &History) {
    if !ir.design.features.is_empty() {
        restate_results(ir, &history.results);
    }
    for arrangement in &history.arrangements {
        let id = arrangement.id.as_str();
        let cut = [
            ("name", arrangement.name.trim().is_empty()),
            ("properties", arrangement.active_use.is_some()),
            ("ordinal", history.arrangements.len() > 1),
        ];
        ir.model.restated_mut().record(
            id,
            Restater::Record(id.to_owned()),
            cut.into_iter()
                .filter_map(|(field, cut)| cut.then_some(field)),
        );
    }
}

/// States that the copy of each result state in the model arenas is restated
/// by its feature and, where the name table names every member with the
/// feature, by the name table.
fn restate_results(ir: &mut CadIr, results: &[ResultState]) {
    let named = {
        let current = current(ir);
        let entries = ir.design.names.entries();
        results
            .iter()
            .filter(|result| {
                result.bodies.is_empty()
                    && members(result).into_iter().all(|member| {
                        current
                            .get(&member)
                            .and_then(|entity| entries.get(entity))
                            .and_then(|entry| entry.name.as_ref())
                            .is_some_and(|name| generated_by(name, &result.feature))
                    })
            })
            .map(|result| result.id.as_str())
            .collect::<BTreeSet<_>>()
    };
    for result in results {
        let id = result.id.as_str();
        let by = Restater::Record(result.feature.as_str().to_owned());
        ir.model.restated_mut().record(id, by, ["members"]);
        if named.contains(id) {
            ir.model.restated_mut().record(id, Restater::Names, []);
        }
    }
}
