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

#[derive(Debug, Clone)]
pub(super) struct Row {
    pub(super) expression: Option<String>,
    pub(super) units: Option<String>,
    pub(super) value: Option<f64>,
    pub(super) feature: usize,
    pub(super) timeline: Option<usize>,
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

    pub(super) fn with_value(mut self, value: Option<f64>) -> Self {
        self.value = self.value.or(value);
        self
    }

    pub(super) fn with_pre_timeline(mut self) -> Self {
        self.timeline = None;
        self
    }
}

#[derive(Debug, Clone)]
pub(super) struct Parameter {
    pub(super) id: ParameterId,
    pub(super) owner: Option<FeatureId>,
    pub(super) name: String,
    pub(super) dimension: Dimension,
    pub(super) value: Option<f64>,
    pub(super) definition: Definition,
    pub(super) kind: Kind,
    pub(super) row: Row,
}

impl Parameter {
    pub(super) fn evaluated(&self) -> bool {
        !self.definition.dependencies.is_empty() || self.definition.computed
    }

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
