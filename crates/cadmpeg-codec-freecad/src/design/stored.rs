// SPDX-License-Identifier: Apache-2.0
//! A parameter or a spreadsheet as the document's property records state it.

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::spreadsheet::Spreadsheet;
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};

pub(crate) struct FileParameters {
    pub(crate) parameters: Vec<StoredParameter>,
    pub(crate) sheets: Vec<StoredSheet>,
}

#[derive(Clone)]
pub(crate) struct StoredParameter {
    pub(crate) id: ParameterId,
    pub(crate) owner: Option<FeatureId>,
    pub(crate) position: u32,
    pub(crate) name: String,
    pub(crate) expression: String,
    pub(crate) value: Option<StoredValue>,
    pub(crate) properties: BTreeMap<NonBlankString, String>,
    pub(crate) native_ref: Option<String>,
}

#[derive(Clone)]
pub(crate) enum StoredValue {
    Length(Length),
    Angle(Angle),
    Real(FiniteReal),
    Quantity {
        quantity: Quantity,
        value: FiniteReal,
    },
    Integer(i64),
    Boolean(bool),
    String(String),
}

pub(crate) struct StoredSheet {
    pub(crate) feature: FeatureId,
    pub(crate) sheet: Spreadsheet,
}
