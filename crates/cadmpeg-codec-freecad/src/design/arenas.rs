// SPDX-License-Identifier: Apache-2.0
//! The copies of the design records in the parameter, spreadsheet, sketch and
//! feature arenas, for the writers that read them. No decision of the decoder
//! reads them.

use std::collections::BTreeSet;

use cadmpeg_core::CodecError;
use cadmpeg_ir::document::{CadIr, Model};
use cadmpeg_ir::features::parameters::{DesignParameter, ParameterValue};
use cadmpeg_ir::features::selections::DistinctMembers;
use cadmpeg_ir::features::ParameterId;
use cadmpeg_ir::sketches::{Sketch, SketchConstraint, SketchEntity};
use cadmpeg_ir::spreadsheets::Spreadsheet;

use super::feature::ReadFeature;
use super::stored::{FileParameters, StoredParameter, StoredSheet, StoredValue};

/// What only the copies hold.
#[derive(Default)]
pub(crate) struct Copies {
    pub(super) sketches: Vec<Sketch>,
    pub(super) entities: Vec<SketchEntity>,
    pub(super) constraints: Vec<SketchConstraint>,
    /// The parameters in the order of their dependencies.
    pub(super) parameters: Vec<ParameterCopy>,
}

/// The place of one parameter among the copies.
pub(super) struct ParameterCopy {
    /// Its index in the parameters read.
    pub(super) index: usize,
    pub(super) ordinal: u32,
    pub(super) dependencies: Vec<ParameterId>,
}

/// Writes the parameter, spreadsheet, sketch and feature arenas of `model`.
pub(crate) fn fill(
    copies: Copies,
    stored: &FileParameters,
    features: &[ReadFeature],
    model: &mut Model,
) -> Result<(), CodecError> {
    for copy in copies.parameters {
        let read = stored
            .parameters
            .get(copy.index)
            .ok_or_else(|| CodecError::malformed("parameter copy names no parameter"))?;
        model.parameters.push(parameter(read, copy)?);
    }
    for sheet in &stored.sheets {
        model.spreadsheets.push(spreadsheet(sheet)?);
    }
    model.sketches.extend(copies.sketches);
    model.sketch_entities.extend(copies.entities);
    model.sketch_constraints.extend(copies.constraints);
    for feature in features {
        model.features.push(feature.arena()?);
    }
    Ok(())
}

fn parameter(stored: &StoredParameter, copy: ParameterCopy) -> Result<DesignParameter, CodecError> {
    Ok(DesignParameter {
        product_definition: None,
        id: stored.id.clone(),
        owner: stored.owner.clone(),
        ordinal: copy.ordinal,
        name: stored.name.clone(),
        expression: stored.expression.clone(),
        display: None,
        value: stored.value.as_ref().map(value),
        dependencies: DistinctMembers::try_from(copy.dependencies)?,
        properties: stored.properties.clone(),
        pmi: None,
        native_ref: stored.native_ref.clone(),
    })
}

fn value(value: &StoredValue) -> ParameterValue {
    match value {
        StoredValue::Length(value) => ParameterValue::Length(*value),
        StoredValue::Angle(value) => ParameterValue::Angle(*value),
        StoredValue::Real(value) => ParameterValue::Real(*value),
        StoredValue::Integer(value) => ParameterValue::Integer(*value),
        StoredValue::String(value) => ParameterValue::String(value.clone()),
    }
}

fn spreadsheet(stored: &StoredSheet) -> Result<Spreadsheet, CodecError> {
    let sheet = &stored.sheet;
    Spreadsheet::new(
        sheet.id.clone(),
        stored.feature.clone(),
        sheet.cells().to_vec(),
        sheet.column_widths().to_vec(),
        sheet.row_heights().to_vec(),
        sheet.merged_ranges().to_vec(),
        sheet.native_ref.clone(),
    )
    .map_err(CodecError::malformed)
}

/// Drops the outputs of the feature copies that are no body of the current
/// model.
pub(super) fn drop_outputs(ir: &mut CadIr) -> Result<(), CodecError> {
    let bodies = ir
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.as_str())
        .collect::<BTreeSet<_>>();
    for feature in &mut ir.model.features {
        let current = |body: &str| bodies.contains(body);
        let held = feature.evaluation.outputs();
        if held.iter().all(|body| current(body.as_str())) {
            continue;
        }
        let outputs = held
            .iter()
            .filter(|body| current(body.as_str()))
            .cloned()
            .collect::<Vec<_>>();
        feature.evaluation.set_outputs(
            outputs
                .try_into()
                .map_err(|_| CodecError::malformed("feature outputs repeat a body"))?,
        );
    }
    Ok(())
}
