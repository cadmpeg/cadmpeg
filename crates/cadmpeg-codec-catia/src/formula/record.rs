// SPDX-License-Identifier: Apache-2.0
//! A parameter as the formula reader admits it.
//!
//! The record holds the stored text, the value the reader admits, and the
//! parameters that text names. `arena` is the copy the parameter arena still
//! carries for the writers that read it. The design parameter is built from
//! this record, not from that copy.

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::features::parameters::{DesignParameter, ParameterValue};
use cadmpeg_ir::features::selections::DistinctMembers;
use cadmpeg_ir::features::ParameterId;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};

/// The value a parameter stores.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value {
    /// Length in millimetres.
    Length(Length),
    /// Angle in radians.
    Angle(Angle),
    /// A dimensionless real.
    Real(FiniteReal),
    /// An integer.
    Integer(i64),
    /// A Boolean.
    Boolean(bool),
    /// Text.
    String(String),
}

impl Value {
    /// The parameter arena's value.
    pub(crate) fn arena(&self) -> ParameterValue {
        match self {
            Self::Length(value) => ParameterValue::Length(*value),
            Self::Angle(value) => ParameterValue::Angle(*value),
            Self::Real(value) => ParameterValue::Real(*value),
            Self::Integer(value) => ParameterValue::Integer(*value),
            Self::Boolean(value) => ParameterValue::Boolean(*value),
            Self::String(value) => ParameterValue::String(value.clone()),
        }
    }
}

/// One parameter the formula reader admits.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Parameter {
    pub(crate) id: ParameterId,
    /// Place among the admitted parameters, in source order.
    pub(crate) ordinal: u32,
    pub(crate) name: String,
    /// The stored expression text.
    pub(crate) expression: String,
    pub(crate) value: Option<Value>,
    /// Parameters the expression names, in the order it names them, without
    /// a repeated name.
    pub(crate) dependencies: Vec<ParameterId>,
    pub(crate) properties: BTreeMap<NonBlankString, String>,
    pub(crate) native_ref: Option<String>,
}

impl Parameter {
    /// The parameter arena's copy.
    pub(crate) fn arena(&self) -> Result<DesignParameter, CodecError> {
        Ok(DesignParameter {
            product_definition: None,
            id: self.id.clone(),
            owner: None,
            ordinal: self.ordinal,
            name: self.name.clone(),
            expression: self.expression.clone(),
            display: None,
            value: self.value.as_ref().map(Value::arena),
            dependencies: DistinctMembers::try_from(self.dependencies.clone())?,
            properties: self.properties.clone(),
            pmi: None,
            native_ref: self.native_ref.clone(),
        })
    }
}
