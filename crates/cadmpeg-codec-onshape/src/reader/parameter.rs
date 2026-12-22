// SPDX-License-Identifier: Apache-2.0
//! The quantities of a Part Studio, as its feature records store them.

use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::ids::ProductDefinitionId;
use serde_json::Value;

use super::expression::{self, Definition, Dimension};
use super::{id, Mapping};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum VariableReferenceScope {
    LocalTable,
    SameDocument,
    External,
}

#[derive(Debug, Clone)]
pub(super) struct ReferenceProvenance {
    pub(super) scope: VariableReferenceScope,
    pub(super) document_id: Option<String>,
    pub(super) version_id: Option<String>,
    pub(super) element_id: Option<String>,
    pub(super) definition: Option<ProductDefinitionId>,
    pub(super) source_name: String,
}

/// What a stored quantity is.
#[derive(Debug, Clone)]
pub(super) enum Kind {
    /// A variable of the Part Studio.
    Variable {
        display_unit: Option<String>,
        description: Option<String>,
        active: bool,
        reference: Option<ReferenceProvenance>,
    },
    /// The quantity of a feature with this `FeatureScript` role.
    Quantity(&'static str),
    /// A dimension of a sketch.
    SketchDimension,
}

/// The stored row of a quantity.
#[derive(Debug, Clone)]
pub(super) struct Row {
    pub(super) expression: Option<String>,
    pub(super) units: Option<String>,
    pub(super) value: Option<f64>,
    /// The position of the feature in the history.
    pub(super) feature: usize,
    /// Timeline slot for variable resolution (`None` for pre-timeline tables,
    /// `Some(ordinal)` for feature parameters).
    pub(super) timeline: Option<usize>,
    /// The position of the row in its list.
    pub(super) index: usize,
}

impl Row {
    pub(super) fn new(row: &Value, dimension: Dimension, feature: usize, index: usize) -> Self {
        let text = |key| row.get(key).and_then(Value::as_str).map(str::to_owned);
        Self {
            expression: text("expression"),
            units: text("units"),
            value: expression::stored(row, dimension),
            feature,
            timeline: Some(feature),
            index,
        }
    }

    /// The row with `value` where the source row states no value.
    pub(super) fn with_value(mut self, value: Option<f64>) -> Self {
        self.value = self.value.or(value);
        self
    }

    pub(super) fn with_pre_timeline(mut self) -> Self {
        self.timeline = None;
        self
    }
}

/// One stored quantity: a variable, a quantity of a feature, or a dimension
/// of a sketch.
#[derive(Debug, Clone)]
pub(super) struct Parameter {
    pub(super) id: ParameterId,
    pub(super) owner: Option<FeatureId>,
    pub(super) name: String,
    pub(super) dimension: Dimension,
    /// Its evaluated value.
    pub(super) value: Option<f64>,
    pub(super) definition: Definition,
    pub(super) kind: Kind,
    pub(super) row: Row,
}

impl Parameter {
    /// Whether its value follows from an expression the reader evaluates.
    pub(super) fn evaluated(&self) -> bool {
        !self.definition.dependencies.is_empty() || self.definition.expression.contains('(')
    }

    /// Whether this parameter defines an active Part Studio variable binding.
    pub(super) fn is_active_variable(&self) -> bool {
        match &self.kind {
            Kind::Variable { active, .. } => *active,
            Kind::Quantity(_) | Kind::SketchDimension => false,
        }
    }
}

pub(super) fn mint(native: &str) -> Mapping<ParameterId> {
    ParameterId::mint(id("parameter", native)).map_err(|_| "the parameter id is not an id".into())
}

pub(super) fn owner(native: &str) -> Mapping<FeatureId> {
    FeatureId::mint(id("feature", native)).map_err(|_| "the feature id is not an id".into())
}
