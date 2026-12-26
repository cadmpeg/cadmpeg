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

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Parameter {
    pub(crate) id: ParameterId,
    pub(crate) ordinal: u32,
    pub(crate) name: String,
    pub(crate) kind: ValueKind,
    pub(crate) value: Option<ParameterValue>,
    pub(crate) definition: ParameterDefinition,
    pub(crate) tolerance: Option<Tolerance>,
    pub(crate) user: bool,
    pub(crate) options: NativeOptions,
    pub(crate) native_ref: Option<String>,
    pub(crate) feature: Option<FeatureId>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Program {
    pub(crate) id: ParameterProgramId,
    pub(crate) name: Option<NonBlankString>,
    pub(crate) body: ProgramBody,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Table {
    pub(crate) native_ref: String,
    pub(crate) active: usize,
    pub(crate) rows: Vec<Row>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Row {
    pub(crate) cells: BTreeMap<ParameterId, ParameterOverride>,
    pub(crate) complete: bool,
}
