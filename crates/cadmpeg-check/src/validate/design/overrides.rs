// SPDX-License-Identifier: Apache-2.0
//! D16 (§5.11): in a `FeatureStateOverride.definition`, of a configuration or
//! an arrangement, every `Dimension` at a place the base feature's definition
//! also has equals the base's; a dimension difference is a parameter
//! override.
//!
//! A place is the path of field names, variant names, map keys, and list
//! indices from the definition to the dimension; a struct's `kind` tag, once
//! written, also names the place of the struct's later fields. The dimensions
//! of a definition are found through [`crate::validate::json_walk`]:
//! `Dimension` is serialized under `"Dimension:length"`, `"Dimension:angle"`,
//! `"Dimension:real"`, or `"Dimension"` so each literal real is compared with
//! its own tolerance (linear for lengths, angular for angles, and relative for
//! dimensionless reals). Names and picks hold no dimension, and a dimension's
//! value is not entered.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::validate::json_walk::{walk_structs, Action, StructVisitor};
use cadmpeg_ir::design::configuration::Overrides;
use cadmpeg_ir::design::feature::FeatureDefinition;
use cadmpeg_ir::queries::design::DesignRecords;
use cadmpeg_ir::report::check::Finding;
use cadmpeg_ir::units::Tolerances;

pub(super) fn check(records: &DesignRecords<'_>, findings: &mut Vec<Finding>) {
    let design = &records.ir.design;
    let tolerances = &records.ir.tolerances;
    let holders = design
        .configurations
        .iter()
        .map(|configuration| (configuration.id.as_str(), &configuration.overrides))
        .chain(
            design
                .arrangements
                .iter()
                .map(|arrangement| (arrangement.id.as_str(), &arrangement.overrides)),
        );
    for (holder, overrides) in holders {
        check_overrides(records, holder, overrides, tolerances, findings);
    }
}

fn check_overrides(
    records: &DesignRecords<'_>,
    holder: &str,
    overrides: &Overrides,
    tolerances: &Tolerances,
    findings: &mut Vec<Finding>,
) {
    for (feature, state) in &overrides.features {
        let (Some(definition), Some(base)) =
            (&state.definition, records.features.get(feature.as_str()))
        else {
            continue;
        };
        let (Some(own), Some(base)) = (dimensions(definition), dimensions(&base.definition)) else {
            continue;
        };
        for (place, dimension) in &own {
            let Some(stated) = base.get(place) else {
                continue;
            };
            if !dimension.equals(stated, tolerances) {
                super::error(findings, holder, cadmpeg_ir::rule!("design.definition-override-states-another-dimension-base",
                    "definition override of {} states another dimension at {} than the base definition; a dimension difference is a parameter override",
                    feature.as_str(),
                    place.join(".")
                ));
            }
        }
    }
}

#[derive(Clone, Copy)]
enum DimensionKind {
    Length,
    Angle,
    Other,
}

impl DimensionKind {
    fn tolerance(self, tolerances: &Tolerances) -> f64 {
        match self {
            Self::Length => tolerances.linear.get(),
            Self::Angle => tolerances.angular.get(),
            Self::Other => 0.0,
        }
    }
}

struct Found {
    kind: DimensionKind,
    arm: String,
    value: Value,
}

impl Found {
    fn equals(&self, other: &Self, tolerances: &Tolerances) -> bool {
        let tolerance = self.kind.tolerance(tolerances);
        self.arm == other.arm && close(&self.value, &other.value, tolerance)
    }
}

const LITERAL_RELATIVE_TOLERANCE: f64 = 1e-9;

fn close(left: &Value, right: &Value, tolerance: f64) -> bool {
    let reals = |left: f64, right: f64| {
        (left - right).abs()
            <= tolerance.max(LITERAL_RELATIVE_TOLERANCE * left.abs().max(right.abs()))
    };
    match (left, right) {
        (Value::Number(left), Value::Number(right)) if left.is_f64() && right.is_f64() => left
            .as_f64()
            .zip(right.as_f64())
            .is_some_and(|(left, right)| reals(left, right)),
        (Value::Array(left), Value::Array(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .zip(right)
                    .all(|(left, right)| close(left, right, tolerance))
        }
        (Value::Object(left), Value::Object(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .zip(right)
                    .all(|((left_key, left), (right_key, right))| {
                        left_key == right_key && close(left, right, tolerance)
                    })
        }
        _ => left == right,
    }
}

type Places = BTreeMap<Vec<String>, Found>;

fn dimensions(definition: &FeatureDefinition) -> Option<Places> {
    let mut visitor = DimensionVisitor::default();
    walk_structs(definition, true, &mut visitor).ok()?;
    Some(visitor.found)
}

#[derive(Default)]
struct DimensionVisitor {
    found: Places,
}

impl StructVisitor for DimensionVisitor {
    type Token = DimensionKind;

    fn enter(&mut self, name: &'static str) -> Action<Self::Token> {
        let token = match name {
            "TopoName" | "Picked" => return Action::SkipSubtree,
            "Dimension:length" => DimensionKind::Length,
            "Dimension:angle" => DimensionKind::Angle,
            "Dimension:real" | "Dimension" => DimensionKind::Other,
            _ => return Action::Enter,
        };
        Action::Capture {
            token,
            skip_children: true,
        }
    }

    fn finish(&mut self, kind: Self::Token, path: Vec<String>, mut members: Map<String, Value>) {
        let Some(Value::String(arm)) = members.remove("kind") else {
            return;
        };
        if !matches!(arm.as_str(), "literal" | "parameter" | "negated") {
            return;
        }
        let Some(value) = members.remove("value") else {
            return;
        };
        self.found.insert(path, Found { kind, arm, value });
    }
}

#[cfg(test)]
mod tests;
