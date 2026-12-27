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
    use cadmpeg_ir::design::configuration_rules::RuleEffect;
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
