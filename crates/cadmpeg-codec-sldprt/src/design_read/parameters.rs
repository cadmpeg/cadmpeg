// SPDX-License-Identifier: Apache-2.0
//! The dimensions of a part as its records state them.

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};

/// A dimension, or a value the decode reads of one.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Parameter {
    pub(crate) id: ParameterId,
    /// The feature that consumes the parameter.
    pub(crate) owner: Option<FeatureId>,
    /// The position among the parameters of the owner.
    pub(crate) ordinal: u32,
    pub(crate) name: String,
    /// The literal or expression text.
    pub(crate) expression: String,
    pub(crate) display: Option<DimensionDisplay>,
    pub(crate) value: Option<ParameterValue>,
    /// The parameters that `expression` names, each once, in its order.
    pub(crate) dependencies: Vec<ParameterId>,
    pub(crate) properties: BTreeMap<NonBlankString, String>,
    pub(crate) pmi: Option<Pmi>,
    /// The id of the scalar record bound to the parameter.
    pub(crate) native_ref: Option<String>,
}

impl Parameter {
    /// The quantity of the value the parameter stores: a length, an angle, or
    /// a real.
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

    /// The length the parameter stores.
    pub(crate) fn length(&self) -> Option<Length> {
        match self.value {
            Some(ParameterValue::Length(length)) => Some(length),
            _ => None,
        }
    }

    /// The angle the parameter stores.
    pub(crate) fn angle(&self) -> Option<Angle> {
        match self.value {
            Some(ParameterValue::Angle(angle)) => Some(angle),
            _ => None,
        }
    }

    /// The radius that a radius or a diameter dimension states, where it is
    /// positive.
    pub(crate) fn radius(&self) -> Option<f64> {
        let value = self.length()?.get();
        let radius = match self.display? {
            DimensionDisplay::Radius => value,
            DimensionDisplay::Diameter => value * 0.5,
        };
        (radius > 0.0).then_some(radius)
    }

    /// The value the parameter stores, where it is one of `quantity`.
    pub(crate) fn stored(&self, quantity: Quantity) -> Option<FiniteReal> {
        match (self.value.as_ref()?, quantity) {
            (ParameterValue::Length(length), Quantity::LENGTH) => FiniteReal::new(length.get()),
            (ParameterValue::Angle(angle), Quantity::ANGLE) => FiniteReal::new(angle.get()),
            (ParameterValue::Real(real), Quantity::REAL) => Some(*real),
            _ => None,
        }
    }
}

/// What a semantic dimension record states of a parameter.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Pmi {
    pub(crate) subtype: PmiDimensionSubtype,
    pub(crate) precision: i64,
    pub(crate) display_text: Option<String>,
    pub(crate) basic: bool,
    pub(crate) inspection: bool,
    pub(crate) reference_only: bool,
    /// The id of the semantic record.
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

/// The modifier that a dimension's text displays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DimensionDisplay {
    Diameter,
    Radius,
}

/// The value of a parameter: a length in millimetres, an angle in radians, or
/// a value without a dimension.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ParameterValue {
    Length(Length),
    Angle(Angle),
    Real(FiniteReal),
    Integer(i64),
    Boolean(bool),
    String(String),
}
