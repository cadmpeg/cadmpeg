// SPDX-License-Identifier: Apache-2.0
//! The conditional rules of the configurations.

use cadmpeg_core::json;
use cadmpeg_ir::design::configuration_rules::{
    ConfigurationRule, RuleCondition, RuleEffect, RuleEnforcement,
};
use cadmpeg_ir::design::expr::Expression;
use serde_json::Value;

use super::records::{restore, Left, Record, Written};
use crate::spelling;

fn condition(written: &Written<'_>, stated: &RuleCondition) -> Result<Value, String> {
    let all = |kind: &str, conditions: &[RuleCondition]| {
        let conditions = conditions
            .iter()
            .map(|stated| condition(written, stated))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(json!({"type": kind, "conditions": conditions}))
    };
    Ok(match stated {
        RuleCondition::Always => json!({"type": "always"}),
        RuleCondition::All { conditions } => return all("all", conditions),
        RuleCondition::Any { conditions } => return all("any", conditions),
        RuleCondition::Not { condition: stated } => {
            json!({"type": "not", "condition": condition(written, stated)?})
        }
        RuleCondition::Compare {
            parameter,
            operator,
            value,
        } => json!({
            "type": "parameter", "parameter": written.parameter(parameter)?,
            "operator": spelling::name(spelling::COMPARISONS, operator)
                .ok_or("compares by an operator that has no record")?,
            "expression": written.expression(value)?,
        }),
        RuleCondition::Suppression {
            feature,
            suppressed,
        } => json!({
            "type": "suppression", "feature": written.feature(feature)?, "value": suppressed,
        }),
    })
}

fn effect(written: &Written<'_>, stated: &RuleEffect) -> Result<Value, String> {
    let end = |value: &Option<Expression>| {
        let value = value.as_ref().ok_or("has a range with one end")?;
        written.expression(value)
    };
    Ok(match stated {
        RuleEffect::SetParameter { parameter, value } => json!({
            "type": "drive_parameter", "parameter": written.parameter(parameter)?,
            "expression": written.expression(value)?,
        }),
        RuleEffect::SetSuppression {
            feature,
            suppressed,
        } => json!({
            "type": "drive_suppression", "feature": written.feature(feature)?,
            "value": suppressed,
        }),
        RuleEffect::Range {
            parameter,
            minimum,
            maximum,
        } => json!({
            "type": "parameter_range", "parameter": written.parameter(parameter)?,
            "minimum": end(minimum)?, "maximum": end(maximum)?,
        }),
        RuleEffect::Allowed { parameter, values } => json!({
            "type": "allow_parameter_values", "parameter": written.parameter(parameter)?,
            "expressions": values
                .iter()
                .map(|value| written.expression(value))
                .collect::<Result<Vec<_>, _>>()?,
        }),
    })
}

fn rule(written: &Written<'_>, stated: &ConfigurationRule, number: usize) -> Record {
    let name = stated.name.as_ref().map(|name| name.as_str().to_owned());
    let mut record = json!({
        "name": name.unwrap_or_else(|| format!("Rule{number}")), "enabled": stated.active,
        "enforce_on_edit": stated.enforcement == RuleEnforcement::Edit,
        "condition": condition(written, &stated.condition)?,
        "effect": effect(written, &stated.effect)?,
    });
    let mut left = Vec::new();
    restore(&stated.native_options, &mut record, |_| true, &mut left);
    if record.get("id").is_none() {
        record["id"] = json!(format!("rule-{number}"));
    }
    Ok((record, left))
}

pub(super) fn write(written: &Written<'_>, document: &mut Value, left: &mut Left) {
    let mut records = Vec::new();
    for rules in &written.ir.design.configuration_rules {
        if let Err(reason) = written.of_root(&rules.scope) {
            left.keep(rules.id.as_str(), Err(reason));
            continue;
        }
        for (stated, number) in rules.rules.iter().zip(1_usize..) {
            let id = format!("{} rule {number}", rules.id);
            records.extend(left.keep(&id, rule(written, stated, number)));
        }
    }
    if !records.is_empty() {
        document["configs"] = json!({"columns": [], "rows": [], "rules": records});
    }
}
