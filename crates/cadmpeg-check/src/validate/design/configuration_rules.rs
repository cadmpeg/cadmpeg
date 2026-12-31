// SPDX-License-Identifier: Apache-2.0
//! The conditional rules of a scope's configurations.

use std::collections::BTreeSet;

use super::{error, warning};
use cadmpeg_ir::design::configuration_rules::RuleEffect;
use cadmpeg_ir::queries::design::{DesignRecords, MemberKey};
use cadmpeg_ir::report::check::Finding;

pub(super) fn check(index: &DesignRecords<'_>, findings: &mut Vec<Finding>) {
    let mut scopes = BTreeSet::new();
    for list in &index.ir.design.configuration_rules {
        let id = list.id.as_str();
        let scope = list.scope.as_str();
        if !scopes.insert(scope) {
            error(
                findings,
                id,
                cadmpeg_ir::rule!(
                    "design.configuration-rules-repeat-scope",
                    "{scope} has more than one list of configuration rules"
                ),
            );
        }
        for rule in &list.rules {
            match &rule.effect {
                RuleEffect::Range {
                    minimum: None,
                    maximum: None,
                    ..
                } => warning(
                    findings,
                    id,
                    cadmpeg_ir::rule!(
                        "design.configuration-rule-range-no-bound",
                        "a configuration rule's range states no bound"
                    ),
                ),
                RuleEffect::Allowed { values, .. } if values.is_empty() => error(
                    findings,
                    id,
                    cadmpeg_ir::rule!(
                        "design.configuration-rule-allows-no-value",
                        "a configuration rule allows no value"
                    ),
                ),
                _ => {}
            }
            for parameter in rule.parameters() {
                let held = index.parameters.get(parameter.as_str());
                if held.is_some_and(|held| held.scope.as_str() != scope) {
                    error(
                        findings,
                        id,
                        cadmpeg_ir::rule!(
                            "design.configuration-rule-parameter-other-scope",
                            "a configuration rule names parameter {}, which another scope holds",
                            parameter.as_str()
                        ),
                    );
                }
            }
            for feature in rule.features() {
                let owner = index.scope_of(MemberKey::Feature(feature.as_str()));
                if owner.is_some_and(|owner| owner != scope) {
                    error(
                        findings,
                        id,
                        cadmpeg_ir::rule!(
                            "design.configuration-rule-feature-other-scope",
                            "a configuration rule names feature {}, which another scope holds",
                            feature.as_str()
                        ),
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::validate::design::fixture::{
        assert_finding, assert_no_finding, assert_warning, with_scope_records,
    };
    use cadmpeg_ir::design::configuration_rules::{Comparison, RuleCondition, RuleEffect};
    use cadmpeg_ir::test_support::design::id;

    #[test]
    fn a_range_states_a_bound_and_a_list_a_value() {
        let mut ir = with_scope_records();
        assert_no_finding(&ir, "design.configuration-rule-range-no-bound");
        let rule = &mut ir.design.configuration_rules[0].rules[0];
        let RuleEffect::Range {
            parameter, minimum, ..
        } = &mut rule.effect
        else {
            panic!("the fixture states a range")
        };
        *minimum = None;
        let parameter = parameter.clone();
        assert_warning(&ir, "design.configuration-rule-range-no-bound");
        ir.design.configuration_rules[0].rules[0].effect = RuleEffect::Allowed {
            parameter,
            values: Vec::new(),
        };
        assert_finding(&ir, "design.configuration-rule-allows-no-value");
    }

    /// Part 10: a rule names parameters of its scope, also where its effect
    /// states no value.
    #[test]
    fn a_rule_names_parameters_of_its_scope() {
        const RULE: &str = "design.configuration-rule-parameter-other-scope";
        let ir = with_scope_records();
        assert_no_finding(&ir, RULE);
        let own = ir.design.configuration_rules[0].rules[0].parameters()[0].clone();
        let mut other = ir.clone();
        let mut foreign = (ir.design.parameters.iter())
            .find(|parameter| parameter.id == own)
            .expect("the rule names a parameter")
            .clone();
        foreign.id = id("parameter", "foreign");
        foreign.scope = id("definition", "other");
        let foreign_id = foreign.id.clone();
        other.design.parameters.push(foreign);
        assert_no_finding(&other, RULE);
        let value = ir.design.configuration_rules[0].rules[0].values()[0]
            .1
            .clone();
        for effect in [
            RuleEffect::SetParameter {
                parameter: foreign_id.clone(),
                value: value.clone(),
            },
            RuleEffect::Range {
                parameter: foreign_id.clone(),
                minimum: None,
                maximum: None,
            },
        ] {
            let mut changed = other.clone();
            changed.design.configuration_rules[0].rules[0].effect = effect;
            assert_finding(&changed, RULE);
        }
        let mut compared = other;
        compared.design.configuration_rules[0].rules[0].condition = RuleCondition::Compare {
            parameter: foreign_id,
            operator: Comparison::Equal,
            value,
        };
        assert_finding(&compared, RULE);
    }

    #[test]
    fn a_scope_has_one_list_of_rules_on_its_own_features() {
        let mut ir = with_scope_records();
        assert_no_finding(&ir, "design.configuration-rules-repeat-scope");
        assert_no_finding(&ir, "design.configuration-rule-feature-other-scope");
        let mut second = ir.design.configuration_rules[0].clone();
        second.id = id("configuration-rules", "second");
        ir.design.configuration_rules.push(second);
        assert_finding(&ir, "design.configuration-rules-repeat-scope");
        ir.design.configuration_rules[1].scope = id("definition", "other");
        assert_no_finding(&ir, "design.configuration-rules-repeat-scope");
        assert_finding(&ir, "design.configuration-rule-feature-other-scope");
    }
}
