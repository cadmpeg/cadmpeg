// SPDX-License-Identifier: Apache-2.0
//! Conditional configuration rules, ranges, and allowed values.

use cadmpeg_core::text::NonBlankString;
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::expr::Expression;
use super::ids::{ConfigurationRulesId, FeatureId, ParameterId};
use super::options::NativeOptions;
use crate::ids::{Identity, ProductDefinitionId};

/// The conditional rules of a scope. Where a configuration is put in force,
/// its rules apply in order after its own values.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct ConfigurationRules {
    /// The identity of the list.
    pub id: ConfigurationRulesId,
    /// The product definition whose scope holds the rules.
    pub scope: ProductDefinitionId,
    /// The rules, in the order they apply.
    pub rules: Vec<ConfigurationRule>,
    /// The source's own reference to the record.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_native_ref"
    )]
    pub native_ref: Option<Identity>,
}

arena_record!(ConfigurationRules, DesignConfigurationRules, id);

/// One conditional rule.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct ConfigurationRule {
    /// The rule's name.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_name"
    )]
    pub name: Option<NonBlankString>,
    /// Whether the source applies the rule.
    pub active: bool,
    /// When a restriction is checked.
    pub enforcement: RuleEnforcement,
    /// When the rule has its effect.
    pub condition: RuleCondition,
    /// The effect.
    pub effect: RuleEffect,
    /// Source options whose effect is not established.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub native_options: NativeOptions,
}

impl ConfigurationRule {
    /// Each expression of the rule, with the parameter it gives a value to or
    /// compares with.
    #[must_use]
    pub fn values(&self) -> Vec<(&ParameterId, &Expression)> {
        let mut found = Vec::new();
        let mut pending = vec![&self.condition];
        while let Some(condition) = pending.pop() {
            match condition {
                RuleCondition::Always | RuleCondition::Suppression { .. } => {}
                RuleCondition::All { conditions } | RuleCondition::Any { conditions } => {
                    pending.extend(conditions.iter().rev());
                }
                RuleCondition::Not { condition } => pending.push(condition),
                RuleCondition::Compare {
                    parameter, value, ..
                } => found.push((parameter, value)),
            }
        }
        match &self.effect {
            RuleEffect::SetParameter { parameter, value } => found.push((parameter, value)),
            RuleEffect::SetSuppression { .. } => {}
            RuleEffect::Range {
                parameter,
                minimum,
                maximum,
            } => found.extend(
                minimum
                    .iter()
                    .chain(maximum)
                    .map(|value| (parameter, value)),
            ),
            RuleEffect::Allowed { parameter, values } => {
                found.extend(values.iter().map(|value| (parameter, value)));
            }
        }
        found
    }

    /// The parameters that the rule compares, sets, or restricts.
    #[must_use]
    pub fn parameters(&self) -> Vec<&ParameterId> {
        let mut found: Vec<_> = self.values().into_iter().map(|(id, _)| id).collect();
        match &self.effect {
            RuleEffect::SetParameter { parameter, .. }
            | RuleEffect::Range { parameter, .. }
            | RuleEffect::Allowed { parameter, .. } => found.push(parameter),
            RuleEffect::SetSuppression { .. } => {}
        }
        found.sort_unstable();
        found.dedup();
        found
    }

    /// The features whose suppression the rule reads or sets.
    #[must_use]
    pub fn features(&self) -> Vec<&FeatureId> {
        let mut found = Vec::new();
        let mut pending = vec![&self.condition];
        while let Some(condition) = pending.pop() {
            match condition {
                RuleCondition::Always | RuleCondition::Compare { .. } => {}
                RuleCondition::All { conditions } | RuleCondition::Any { conditions } => {
                    pending.extend(conditions.iter().rev());
                }
                RuleCondition::Not { condition } => pending.push(condition),
                RuleCondition::Suppression { feature, .. } => found.push(feature),
            }
        }
        if let RuleEffect::SetSuppression { feature, .. } = &self.effect {
            found.push(feature);
        }
        found
    }
}

/// When a rule that restricts a parameter is checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub enum RuleEnforcement {
    /// Where a configuration is put in force.
    Activation,
    /// There, and at each edit of a parameter.
    Edit,
}

/// A condition over the parameters and features of a scope.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub enum RuleCondition {
    /// Always holds.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    Always,
    /// Holds where every condition does.
    All {
        /// The conditions.
        conditions: Vec<RuleCondition>,
    },
    /// Holds where one condition does.
    Any {
        /// The conditions.
        conditions: Vec<RuleCondition>,
    },
    /// Holds where the condition does not.
    Not {
        /// The condition.
        condition: Box<RuleCondition>,
    },
    /// Holds where a parameter compares with a value.
    Compare {
        /// The parameter.
        parameter: ParameterId,
        /// The comparison.
        operator: Comparison,
        /// The value.
        value: Expression,
    },
    /// Holds where a feature is suppressed, or is not.
    Suppression {
        /// The feature.
        feature: FeatureId,
        /// The suppression that the condition asks for.
        suppressed: bool,
    },
}

/// A comparison of a parameter on the left with a value on the right.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub enum Comparison {
    /// Equal, within the source's own tolerance.
    Equal,
    /// Not equal, within the source's own tolerance.
    NotEqual,
    /// Less.
    Less,
    /// Less or equal.
    LessEqual,
    /// Greater.
    Greater,
    /// Greater or equal.
    GreaterEqual,
}

/// What a rule does where its condition holds.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub enum RuleEffect {
    /// Gives a parameter a value.
    SetParameter {
        /// The parameter.
        parameter: ParameterId,
        /// The value.
        value: Expression,
    },
    /// Suppresses a feature, or takes its suppression away.
    SetSuppression {
        /// The feature.
        feature: FeatureId,
        /// The suppression.
        suppressed: bool,
    },
    /// Restricts a parameter to a closed range.
    Range {
        /// The parameter.
        parameter: ParameterId,
        /// The least value.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_minimum"
        )]
        minimum: Option<Expression>,
        /// The greatest value.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_maximum"
        )]
        maximum: Option<Expression>,
    },
    /// Restricts a parameter to listed values.
    Allowed {
        /// The parameter.
        parameter: ParameterId,
        /// The values.
        values: Vec<Expression>,
    },
}

cadmpeg_core::named_optional_field!(deserialize_maximum<T>, T, "maximum");
cadmpeg_core::named_optional_field!(deserialize_minimum<T>, T, "minimum");
cadmpeg_core::named_optional_field!(deserialize_name<T>, T, "name");
cadmpeg_core::named_optional_field!(deserialize_native_ref<T>, T, "native_ref");
