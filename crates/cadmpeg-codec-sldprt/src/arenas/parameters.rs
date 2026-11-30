// SPDX-License-Identifier: Apache-2.0
//! The parameters of the model and the values of its configurations.

use std::collections::BTreeMap;

use cadmpeg_ir::document::Model;
use cadmpeg_ir::features::parameters as arena;
use cadmpeg_ir::features::ParameterId;

use crate::design_read::parameters::{
    DimensionDisplay, Parameter, ParameterValue, Pmi, PmiDimensionSubtype,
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

/// The parameters and the configurations' values that a model states.
pub(crate) fn values_read(model: &Model) -> DesignRead {
    DesignRead {
        parameters: model.parameters.iter().map(parameter_read).collect(),
        values: model
            .configurations
            .iter()
            .map(|configuration| {
                let values = configuration
                    .parameter_values
                    .iter()
                    .map(|(id, value)| (id.clone(), value_read(value)))
                    .collect::<BTreeMap<ParameterId, _>>();
                (configuration.id.clone(), values)
            })
            .collect(),
        ..DesignRead::default()
    }
}

fn parameter_read(stated: &arena::DesignParameter) -> Parameter {
    Parameter {
        id: stated.id.clone(),
        owner: stated.owner.clone(),
        ordinal: stated.ordinal,
        name: stated.name.clone(),
        expression: stated.expression.clone(),
        display: stated.display.map(|display| match display {
            arena::DimensionDisplay::Diameter => DimensionDisplay::Diameter,
            arena::DimensionDisplay::Radius => DimensionDisplay::Radius,
        }),
        value: stated.value.as_ref().map(value_read),
        dependencies: stated.dependencies.as_slice().to_vec(),
        properties: stated.properties.clone(),
        pmi: stated.pmi.as_ref().map(|pmi| Pmi {
            subtype: match &pmi.subtype {
                arena::PmiDimensionSubtype::Linear => PmiDimensionSubtype::Linear,
                arena::PmiDimensionSubtype::Angle => PmiDimensionSubtype::Angle,
                arena::PmiDimensionSubtype::Diameter => PmiDimensionSubtype::Diameter,
                arena::PmiDimensionSubtype::Radial => PmiDimensionSubtype::Radial,
                arena::PmiDimensionSubtype::Ordinate => PmiDimensionSubtype::Ordinate,
                arena::PmiDimensionSubtype::Count => PmiDimensionSubtype::Count,
                arena::PmiDimensionSubtype::Native(name) => {
                    PmiDimensionSubtype::Native(name.clone())
                }
            },
            precision: pmi.precision,
            display_text: pmi.display_text.clone(),
            basic: pmi.basic,
            inspection: pmi.inspection,
            reference_only: pmi.reference_only,
            native_ref: pmi.native_ref.clone(),
        }),
        native_ref: stated.native_ref.clone(),
    }
}

fn value_read(stated: &arena::ParameterValue) -> ParameterValue {
    match stated {
        arena::ParameterValue::Length(length) => ParameterValue::Length(*length),
        arena::ParameterValue::Angle(angle) => ParameterValue::Angle(*angle),
        arena::ParameterValue::Real(real) => ParameterValue::Real(*real),
        arena::ParameterValue::Integer(integer) => ParameterValue::Integer(*integer),
        arena::ParameterValue::Boolean(flag) => ParameterValue::Boolean(*flag),
        arena::ParameterValue::String(text) => ParameterValue::String(text.clone()),
    }
}
