// SPDX-License-Identifier: Apache-2.0
//! The quantities of a Part Studio, as its feature records store them.

use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::features::parameters::DesignParameter;
use cadmpeg_ir::features::{FeatureId, ParameterId};
use serde_json::Value;

use super::expression::{self, Definition, Dimension, SourceText};
use super::{id, Mapping};

/// What a stored quantity is.
#[derive(Debug, Clone)]
pub(super) enum Kind {
    /// A variable of the Part Studio.
    Variable {
        display_unit: Option<String>,
        description: Option<String>,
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
            index,
        }
    }
}

/// One stored quantity: a variable, a quantity of a feature, or a dimension
/// of a sketch.
#[derive(Debug, Clone)]
pub(super) struct Parameter {
    pub(super) id: ParameterId,
    pub(super) owner: Option<FeatureId>,
    /// Its position among the quantities of its owner.
    pub(super) ordinal: usize,
    pub(super) name: String,
    pub(super) dimension: Dimension,
    /// Its evaluated value.
    pub(super) value: Option<f64>,
    pub(super) definition: Definition,
    pub(super) kind: Kind,
    pub(super) row: Row,
}

impl Parameter {
    /// The parameter arena's copy of the quantity.
    pub(super) fn arena(&self) -> Mapping<DesignParameter> {
        let kind = match self.dimension {
            Dimension::Length => "length",
            Dimension::Angle => "angle",
            Dimension::Scalar => "real",
        };
        let mut properties = match &self.definition.text {
            SourceText::Rendered => json!({}),
            SourceText::Source(text) => json!({"source_expression": text}),
            SourceText::Untranslated => json!({"untranslated_expression": "true"}),
        };
        if matches!(self.kind, Kind::Variable { .. }) || self.value.is_none() {
            properties["quantity_kind"] = json!(kind);
        }
        match &self.kind {
            Kind::Variable { display_unit, .. } => {
                properties["retain_without_sketches"] = json!("true");
                if let Some(unit) = display_unit {
                    properties["display_unit"] = json!(unit);
                }
            }
            Kind::Quantity(role) => properties["source_kind"] = json!(role),
            Kind::SketchDimension => {}
        }
        let mut record = json!({"id": self.id, "ordinal": self.ordinal, "name": self.name,
            "expression": self.definition.expression,
            "dependencies": self.definition.dependencies, "properties": properties});
        if let Some(owner) = &self.owner {
            record["owner"] = json!(owner);
        }
        if let Some(value) = self.value {
            record["value"] = json!({"kind": kind, "value": value});
        }
        json::from_value(record).map_err(|error| error.to_string())
    }

    /// Whether its value follows from an expression the reader evaluates.
    pub(super) fn evaluated(&self) -> bool {
        !self.definition.dependencies.is_empty() || self.definition.expression.contains('(')
    }
}

pub(super) fn mint(native: &str) -> Mapping<ParameterId> {
    ParameterId::mint(id("parameter", native)).map_err(|_| "the parameter id is not an id".into())
}

pub(super) fn owner(native: &str) -> Mapping<FeatureId> {
    FeatureId::mint(id("feature", native)).map_err(|_| "the feature id is not an id".into())
}
