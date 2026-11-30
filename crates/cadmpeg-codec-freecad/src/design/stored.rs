// SPDX-License-Identifier: Apache-2.0
//! A parameter or a spreadsheet as the document's property records state it,
//! before the parameter arena is ordered for the writers that still read it.
//!
//! The design builder reads these records. It does not read the parameter or
//! spreadsheet arenas. The arenas are filled from the same records.

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::spreadsheet::Spreadsheet;
use cadmpeg_ir::features::{FeatureId, ParameterId};
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};

/// Parameters and sheets read from the document.
pub(crate) struct FileParameters {
    pub(crate) parameters: Vec<StoredParameter>,
    pub(crate) sheets: Vec<StoredSheet>,
}

/// One parameter read from a cell, a constraint, a property, or an
/// expression-engine entry.
#[derive(Clone)]
pub(crate) struct StoredParameter {
    pub(crate) id: ParameterId,
    pub(crate) owner: Option<FeatureId>,
    /// The place in the one source list that holds the parameter: a
    /// constraint's index, or a property's order. A cell, a placement
    /// component, and an attachment-offset component have a place here too,
    /// and the builder states it only where the owner has one list.
    pub(crate) position: u32,
    pub(crate) name: String,
    pub(crate) expression: String,
    pub(crate) value: Option<StoredValue>,
    pub(crate) properties: BTreeMap<NonBlankString, String>,
    pub(crate) native_ref: Option<String>,
}

/// The number a property or a cell stores.
#[derive(Clone)]
pub(crate) enum StoredValue {
    Length(Length),
    Angle(Angle),
    Real(FiniteReal),
    Integer(i64),
    String(String),
}

/// A sheet read from a `Spreadsheet::PropertySheet`, with the feature that
/// owns it.
pub(crate) struct StoredSheet {
    pub(crate) feature: FeatureId,
    pub(crate) sheet: Spreadsheet,
}
