// SPDX-License-Identifier: Apache-2.0
//! The dimensions of a part as its records state them.

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Parameter {
    pub(crate) id: ParameterId,
    pub(crate) owner: Option<FeatureId>,
    pub(crate) ordinal: u32,
    pub(crate) name: String,
    pub(crate) expression: String,
    pub(crate) display: Option<DimensionDisplay>,
    pub(crate) value: Option<ParameterValue>,
    pub(crate) dependencies: Vec<ParameterId>,
    pub(crate) properties: BTreeMap<NonBlankString, String>,
    pub(crate) pmi: Option<Pmi>,
    pub(crate) native_ref: Option<String>,
}

impl Parameter {
    pub(crate) fn quantity(&self) -> Option<Quantity> {
        match self.value.as_ref()? {
            ParameterValue::Length(_) => Some(Quantity::LENGTH),
            ParameterValue::Angle(_) => Some(Quantity::ANGLE),
            ParameterValue::Real(_) => Some(Quantity::REAL),
            ParameterValue::Integer(_) | ParameterValue::Boolean(_) | ParameterValue::String(_) => {
                None
            }
        }
    }

    pub(crate) fn length(&self) -> Option<Length> {
        match self.value {
            Some(ParameterValue::Length(length)) => Some(length),
            _ => None,
        }
    }

    pub(crate) fn angle(&self) -> Option<Angle> {
        match self.value {
            Some(ParameterValue::Angle(angle)) => Some(angle),
            _ => None,
        }
    }

    pub(crate) fn radius(&self) -> Option<f64> {
        let value = self.length()?.get();
        let radius = match self.display? {
            DimensionDisplay::Radius => value,
            DimensionDisplay::Diameter => value * 0.5,
        };
        (radius > 0.0).then_some(radius)
    }

    pub(crate) fn stored(&self, quantity: Quantity) -> Option<FiniteReal> {
        match (self.value.as_ref()?, quantity) {
            (ParameterValue::Length(length), Quantity::LENGTH) => FiniteReal::new(length.get()),
            (ParameterValue::Angle(angle), Quantity::ANGLE) => FiniteReal::new(angle.get()),
            (ParameterValue::Real(real), Quantity::REAL) => Some(*real),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Pmi {
    pub(crate) subtype: PmiDimensionSubtype,
    pub(crate) precision: i64,
    pub(crate) display_text: Option<String>,
    pub(crate) basic: bool,
    pub(crate) inspection: bool,
    pub(crate) reference_only: bool,
    pub(crate) native_ref: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PmiDimensionSubtype {
    Linear,
    Angle,
    Diameter,
    Radial,
    Ordinate,
    Count,
    Native(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DimensionDisplay {
    Diameter,
    Radius,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ParameterValue {
    Length(Length),
    Angle(Angle),
    Real(FiniteReal),
    Integer(i64),
    Boolean(bool),
    String(String),
}
