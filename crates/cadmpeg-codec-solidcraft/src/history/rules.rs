// SPDX-License-Identifier: Apache-2.0
//! The conditional rules of the configurations.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::design::configuration_rules::{
    ConfigurationRule, ConfigurationRules, RuleCondition, RuleEffect, RuleEnforcement,
};
use cadmpeg_ir::design::expr::Expression;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use serde_json::{Map, Value};

use super::expr::Kind;
use super::fields::Fields;
use super::make;
use super::records::{Decoded, Records};
use crate::spelling;

const SECTION: &str = "configs";
/// A rule nests its conditions no deeper than this.
const MOST_DEPTH: usize = 64;

/// Reads the parts of one rule.
struct Reader<'a> {
    records: &'a Records<'a>,
    /// Whether a length without a unit is in a unit other than millimetres.
    other_unit: bool,
}

impl Reader<'_> {
    fn expression(&self, text: &str, kind: Kind) -> Expression {
        if self.other_unit && kind == Kind::Length {
            self.records.source(text)
        } else {
            self.records.expression(text, kind)
        }
    }
}

fn suppression(records: &Records<'_>, record: &Value) -> Option<(FeatureId, bool)> {
    let feature = records.feature(record.get("feature")?.as_u64()?)?;
    Some((feature, record.get("value")?.as_bool()?))
}

fn parameter(records: &Records<'_>, record: &Value) -> Option<(ParameterId, Kind)> {
    records.parameter(record.get("parameter")?)
}

fn condition(reader: &Reader<'_>, record: &Value, depth: usize) -> Option<RuleCondition> {
    if depth > MOST_DEPTH {
        return None;
    }
    let next_depth = depth.checked_add(1)?;
    let conditions = || {
        record
            .get("conditions")?
            .as_array()?
            .iter()
            .map(|record| condition(reader, record, next_depth))
            .collect::<Option<Vec<_>>>()
    };
    Some(match record.get("type")?.as_str()? {
        "always" => RuleCondition::Always,
        "all" => RuleCondition::All {
            conditions: conditions()?,
        },
        "any" => RuleCondition::Any {
            conditions: conditions()?,
        },
        "not" => RuleCondition::Not {
            condition: Box::new(condition(reader, record.get("condition")?, next_depth)?),
        },
        "parameter" => {
            let (parameter, kind) = parameter(reader.records, record)?;
            RuleCondition::Compare {
                parameter,
                operator: spelling::value(
                    spelling::COMPARISONS,
                    record.get("operator")?.as_str()?,
                )?,
                value: reader.expression(record.get("expression")?.as_str()?, kind),
            }
        }
        "suppression" => {
            let (feature, suppressed) = suppression(reader.records, record)?;
            RuleCondition::Suppression {
                feature,
                suppressed,
            }
        }
        _ => return None,
    })
}

fn effect(reader: &Reader<'_>, record: &Value) -> Option<RuleEffect> {
    let kind = record.get("type")?.as_str()?;
    if kind == "drive_suppression" {
        let (feature, suppressed) = suppression(reader.records, record)?;
        return Some(RuleEffect::SetSuppression {
            feature,
            suppressed,
        });
    }
    let (parameter, unit) = parameter(reader.records, record)?;
    let value = |key: &str| Some(reader.expression(record.get(key)?.as_str()?, unit));
    Some(match kind {
        "drive_parameter" => RuleEffect::SetParameter {
            parameter,
            value: value("expression")?,
        },
        "parameter_range" => RuleEffect::Range {
            parameter,
            minimum: Some(value("minimum")?),
            maximum: Some(value("maximum")?),
        },
        "allow_parameter_values" => RuleEffect::Allowed {
            parameter,
            values: record
                .get("expressions")?
                .as_array()?
                .iter()
                .map(|value| Some(reader.expression(value.as_str()?, unit)))
                .collect::<Option<Vec<_>>>()
                .filter(|values| !values.is_empty())?,
        },
        _ => return None,
    })
}

fn rule(records: &Records<'_>, record: &Value) -> Option<(ConfigurationRule, Vec<String>)> {
    let fields = &mut Fields::of(record);
    let reader = &Reader {
        records,
        other_unit: fields
            .get("length_unit")
            .is_some_and(|unit| unit.as_str() != Some("mm")),
    };
    let enforcement = if fields.flag("enforce_on_edit") {
        RuleEnforcement::Edit
    } else {
        RuleEnforcement::Activation
    };
    let mut rule = ConfigurationRule::new(
        fields.take("enabled", Value::as_bool) != Some(false),
        enforcement,
        fields.take("condition", |record| condition(reader, record, 0))?,
        fields.take("effect", |record| effect(reader, record))?,
    );
    rule.name = fields.text("name");
    let make::Stated { options, omitted } = fields.rest();
    rule.native_options = options;
    Some((rule, omitted))
}

/// The rules of `document`, and the members of its `configs` section that
/// state no rule.
pub(super) fn decode(
    records: &Records<'_>,
    document: &Map<String, Value>,
) -> (Option<ConfigurationRules>, Decoded<()>) {
    let mut decoded = Decoded::default();
    let Some(section) = document.get(SECTION).filter(|section| !section.is_null()) else {
        return (None, decoded);
    };
    let Some(section) = section.as_object() else {
        decoded.unread(SECTION, "the section, which is no object");
        return (None, decoded);
    };
    let mut rules = Vec::new();
    for (key, value) in section {
        match value.as_array() {
            Some(listed) if key == "rules" => {
                for (record, index) in listed.iter().zip(0_usize..) {
                    match rule(records, record) {
                        Some((rule, omitted)) => {
                            if !omitted.is_empty() {
                                decoded.records.push(((), omitted));
                                decoded.unread_sections.insert(SECTION);
                            }
                            rules.push(rule);
                        }
                        None => decoded.unread(SECTION, format!("rule {index}")),
                    }
                }
            }
            Some(listed) if listed.is_empty() => {}
            _ if value.is_null() => {}
            _ => decoded.unread(SECTION, format!("the configuration member {key}")),
        }
    }
    if rules.is_empty() {
        return (None, decoded);
    }
    let mut stated = ConfigurationRules::new(make::rules_id("0"), records.root.clone());
    stated.rules = rules;
    (Some(stated), decoded)
}
