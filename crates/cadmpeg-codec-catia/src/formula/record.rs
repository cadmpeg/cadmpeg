// SPDX-License-Identifier: Apache-2.0
//! A parameter as the formula reader admits it.
//!
//! The record holds the stored text, the value the reader admits, and the
//! parameters that text names. The design parameter is built from it.

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::ids::ParameterId;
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
