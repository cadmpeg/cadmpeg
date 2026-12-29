// SPDX-License-Identifier: Apache-2.0
//! The walk over the configuration rules records.

use crate::design::configuration_rules::{
    ConfigurationRule, ConfigurationRules, RuleCondition, RuleEffect,
};

walk_fields! {
    struct ConfigurationRules, scoped { id: _, scope: _, rules, native_ref: _ }
    struct ConfigurationRule { name: _, active: _, enforcement: _, condition, effect, native_options }
    enum RuleCondition, nested { Always, All { conditions }, Any { conditions }, Not { condition }, Compare { parameter, operator: _, value }, Suppression { feature, suppressed: _ } }
    enum RuleEffect { SetParameter { parameter, value }, SetSuppression { feature, suppressed: _ }, Range { parameter, minimum, maximum }, Allowed { parameter, values } }
}
