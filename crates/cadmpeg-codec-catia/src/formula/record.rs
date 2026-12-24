// SPDX-License-Identifier: Apache-2.0
//! Parameters, programs, and table rows as the relation reader admits them.

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::configuration::ParameterOverride;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId, ParameterProgramId};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::parameter::{ParameterDefinition, ParameterValue, Tolerance};
use cadmpeg_ir::design::program::ProgramBody;
use cadmpeg_ir::design::units::ValueKind;

/// One parameter the relation reader admits.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Parameter {
    pub(crate) id: ParameterId,
    /// Place among the admitted parameters, in source order.
    pub(crate) ordinal: u32,
    pub(crate) name: String,
    pub(crate) kind: ValueKind,
    /// The stored value in canonical units.
    pub(crate) value: Option<ParameterValue>,
    /// The relation that drives the parameter, or the literal of its stored
    /// value. It has no tokens where neither is read.
    pub(crate) definition: ParameterDefinition,
    /// The tolerance deviations of the parameter in canonical units.
    pub(crate) tolerance: Option<Tolerance>,
    /// A parameter set lists the parameter, so no feature owns it.
    pub(crate) user: bool,
    pub(crate) options: NativeOptions,
    pub(crate) native_ref: Option<String>,
    /// The feature that the record of the parameter is, where it is one.
    pub(crate) feature: Option<FeatureId>,
}

/// A rule or a law that sets parameters.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Program {
    pub(crate) id: ParameterProgramId,
    pub(crate) name: Option<NonBlankString>,
    pub(crate) body: ProgramBody,
}

/// The rows of the design table that configures a part.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Table {
    /// The entity record of the table.
    pub(crate) native_ref: String,
    /// The position in `rows` of the row in force.
    pub(crate) active: usize,
    pub(crate) rows: Vec<Row>,
}

/// One data row of a design table.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Row {
    /// The value of each bound parameter whose cell has a reading.
    pub(crate) cells: BTreeMap<ParameterId, ParameterOverride>,
    /// Every cell of a bound parameter has a reading.
    pub(crate) complete: bool,
}
