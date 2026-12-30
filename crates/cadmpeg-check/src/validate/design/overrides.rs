// SPDX-License-Identifier: Apache-2.0
//! D16 (§5.11): in a `FeatureStateOverride.definition`, of a configuration or
//! an arrangement, every `Dimension` at a place the base feature's definition
//! also has equals the base's; a dimension difference is a parameter
//! override.
//!
//! A place is the path of field names, variant names, map keys, and list
//! indices from the definition to the dimension; a struct's `kind` tag, once
//! written, also names the place of the struct's later fields. The dimensions
//! of a definition are found in the JSON text the canonical walk writes for
//! it, with the structs that write it: `Dimension` is the adjacently tagged
//! enum serde names `Dimension`, tagged `literal`, `parameter`, or `negated`.
//! Names and picks hold no dimension, and a dimension's value is not entered.
//! Two literal reals are equal within the document's linear and angular
//! tolerances.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use serde_json::Value;

use crate::validate::json_walk::{parse_value, walk_json, WalkHook};
use cadmpeg_ir::design::configuration::Overrides;
use cadmpeg_ir::design::feature::FeatureDefinition;
use cadmpeg_ir::report::check::Finding;

use std::collections::BTreeMap;

use cadmpeg_ir::queries::design::DesignRecords;

pub(super) fn check(records: &DesignRecords<'_>, findings: &mut Vec<Finding>) {
    let design = &records.ir.design;
    let tolerances = &records.ir.tolerances;
    let tolerance = tolerances.linear.get().max(tolerances.angular.get());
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
        check_overrides(records, holder, overrides, tolerance, findings);
    }
}

fn check_overrides(
    records: &DesignRecords<'_>,
    holder: &str,
    overrides: &Overrides,
    tolerance: f64,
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
            if !dimension.equals(stated, tolerance) {
                super::error(findings, holder, cadmpeg_ir::rule!("design.definition-override-states-another-dimension-base", 
                    "definition override of {} states another dimension at {} than the base definition; a dimension difference is a parameter override",
                    feature.as_str(),
                    place.join(".")
                ));
            }
        }
    }
}

struct Found {
    arm: String,
    value: Value,
}

impl Found {
    fn equals(&self, other: &Self, tolerance: f64) -> bool {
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
    let mut collector = Collector::default();
    walk_json(definition, true, &mut collector).ok()?;
    Some(collector.found)
}

enum Role {
    Entered,
    Unentered,
    Dimension { place: Vec<String>, from: usize },
}

#[derive(Default)]
struct Collector {
    structs: Vec<Role>,
    unentered: usize,
    found: Places,
}

impl WalkHook for Collector {
    fn begin(
        &mut self,
        name: &'static str,
        path: impl FnOnce() -> Vec<String>,
        start: usize,
    ) -> bool {
        let role = if self.unentered > 0 || matches!(name, "TopoName" | "Picked") {
            Role::Unentered
        } else if name == "Dimension" {
            Role::Dimension {
                place: path(),
                from: start,
            }
        } else {
            Role::Entered
        };
        let captured = !matches!(role, Role::Entered);
        if captured {
            if let Some(next) = self.unentered.checked_add(1_usize) {
                self.unentered = next;
            }
        }
        self.structs.push(role);
        captured
    }

    fn end(&mut self, text: &[u8]) -> bool {
        match self.structs.pop() {
            Some(Role::Dimension { place, from }) => {
                if let Some(next) = self.unentered.checked_sub(1_usize) {
                    self.unentered = next;
                }
                if let Some(found) = dimension(&text[from..]) {
                    self.found.insert(place, found);
                }
                true
            }
            Some(Role::Unentered) => {
                if let Some(next) = self.unentered.checked_sub(1_usize) {
                    self.unentered = next;
                }
                true
            }
            Some(Role::Entered) | None => false,
        }
    }
}

fn dimension(text: &[u8]) -> Option<Found> {
    let Value::Object(mut members) = parse_value(text)? else {
        return None;
    };
    let Some(Value::String(arm)) = members.remove("kind") else {
        return None;
    };
    if !matches!(arm.as_str(), "literal" | "parameter" | "negated") {
        return None;
    }
    let value = members.remove("value")?;
    Some(Found { arm, value })
}

#[cfg(test)]
mod tests;
