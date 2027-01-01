// SPDX-License-Identifier: Apache-2.0
//! D16 (§5.11): in a `FeatureStateOverride.definition`, of a configuration or
//! an arrangement, every `Dimension` at a place the base feature's definition
//! also has equals the base's; a dimension difference is a parameter
//! override.
//!
//! A place is the path of field names, variant names, map keys, and list
//! indices from the definition to the dimension, as
//! [`cadmpeg_ir::queries::design::dimensions`] gives it. Each literal real is
//! compared with its own tolerance: linear for lengths, angular for angles,
//! and relative for dimensionless reals.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use serde_json::Value;

use cadmpeg_ir::design::configuration::Overrides;
use cadmpeg_ir::design::feature::FeatureDefinition;
use cadmpeg_ir::queries::design::dimensions::{definition_dimensions, DefinitionDimension};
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
        let own = definition_dimensions(definition);
        let base = definition_dimensions(&base.definition);
        for (place, dimension) in &own {
            let Some(stated) = base.get(place) else {
                continue;
            };
            if !equals(dimension, stated, tolerances) {
                super::error(findings, holder, cadmpeg_ir::rule!("design.definition-override-states-another-dimension-base",
                    "definition override of {} states another dimension at {} than the base definition; a dimension difference is a parameter override",
                    feature.as_str(),
                    place.join(".")
                ));
            }
        }
    }
}

/// Whether two dimensions at one place are the same: the same arm, and
/// values within the tolerance of what the literal measures.
fn equals(own: &DefinitionDimension, base: &DefinitionDimension, tolerances: &Tolerances) -> bool {
    let tolerance = match own.class {
        "Dimension:length" => tolerances.linear.get(),
        "Dimension:angle" => tolerances.angular.get(),
        _ => 0.0,
    };
    own.arm == base.arm && close(&own.value, &base.value, tolerance)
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

#[cfg(test)]
mod tests;
