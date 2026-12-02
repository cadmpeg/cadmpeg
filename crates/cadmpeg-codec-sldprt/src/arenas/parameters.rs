// SPDX-License-Identifier: Apache-2.0
//! The parameters of the model and the values of its configurations.

use cadmpeg_ir::document::Model;
use cadmpeg_ir::features::parameters as arena;

use crate::design_read::parameters::{
    DimensionDisplay, Parameter, ParameterValue, PmiDimensionSubtype,
};
use crate::design_read::DesignRead;

/// Fills the parameters of `model` and the values of its configurations from
/// `read`.
pub(crate) fn fill(model: &mut Model, read: &DesignRead) {
    model.parameters = read.parameters.iter().map(parameter).collect();
    for configuration in &mut model.configurations {
        configuration.parameter_values = read
            .values
            .get(&configuration.id)
            .into_iter()
            .flatten()
            .map(|(id, read)| (id.clone(), value(read)))
            .collect();
    }
}

fn parameter(read: &Parameter) -> arena::DesignParameter {
    arena::DesignParameter {
        product_definition: None,
        id: read.id.clone(),
        owner: read.owner.clone(),
        ordinal: read.ordinal,
        name: read.name.clone(),
        expression: read.expression.clone(),
        display: read.display.map(|display| match display {
            DimensionDisplay::Diameter => arena::DimensionDisplay::Diameter,
            DimensionDisplay::Radius => arena::DimensionDisplay::Radius,
        }),
        value: read.value.as_ref().map(value),
        dependencies: read.dependencies.iter().cloned().collect(),
        properties: read.properties.clone(),
        pmi: read.pmi.as_ref().map(|pmi| arena::ParameterPmi {
            subtype: pmi_subtype(&pmi.subtype),
            precision: pmi.precision,
            display_text: pmi.display_text.clone(),
            basic: pmi.basic,
            inspection: pmi.inspection,
            reference_only: pmi.reference_only,
            native_ref: pmi.native_ref.clone(),
        }),
        native_ref: read.native_ref.clone(),
    }
}

pub(crate) fn value(read: &ParameterValue) -> arena::ParameterValue {
    match read {
        ParameterValue::Length(length) => arena::ParameterValue::Length(*length),
        ParameterValue::Angle(angle) => arena::ParameterValue::Angle(*angle),
        ParameterValue::Real(real) => arena::ParameterValue::Real(*real),
        ParameterValue::Integer(integer) => arena::ParameterValue::Integer(*integer),
        ParameterValue::Boolean(flag) => arena::ParameterValue::Boolean(*flag),
        ParameterValue::String(text) => arena::ParameterValue::String(text.clone()),
    }
}

fn pmi_subtype(read: &PmiDimensionSubtype) -> arena::PmiDimensionSubtype {
    match read {
        PmiDimensionSubtype::Linear => arena::PmiDimensionSubtype::Linear,
        PmiDimensionSubtype::Angle => arena::PmiDimensionSubtype::Angle,
        PmiDimensionSubtype::Diameter => arena::PmiDimensionSubtype::Diameter,
        PmiDimensionSubtype::Radial => arena::PmiDimensionSubtype::Radial,
        PmiDimensionSubtype::Ordinate => arena::PmiDimensionSubtype::Ordinate,
        PmiDimensionSubtype::Count => arena::PmiDimensionSubtype::Count,
        PmiDimensionSubtype::Native(name) => arena::PmiDimensionSubtype::Native(name.clone()),
    }
}
