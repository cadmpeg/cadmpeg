// SPDX-License-Identifier: Apache-2.0
//! A design parameter's tolerance (§5.12, §8.1): shared scalar tolerance and
//! `decimals` checks live in [`crate::validate::tolerances`]; this module also
//! checks definition-level `general_tolerance` tables.

use std::collections::BTreeMap;

use crate::validate::tolerances::{
    check_tolerance, GeneralLookup, ToleranceRules, ToleranceSubject,
};
use cadmpeg_ir::design::parameter::{DesignParameter, Deviations, ParameterValue, Tolerance};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::pmi::PmiQuantity;
use cadmpeg_ir::products::{AngularGeneral, GeneralTolerance, LinearGeneral};
use cadmpeg_ir::queries::design::DesignRecords;
use cadmpeg_ir::report::check::{Check, Finding, RuleName};

const PARAM_TOLERANCE_QTY: RuleName =
    cadmpeg_ir::rule_name!("design.parameter-states-tolerance-kind-no-quantity");
const PARAM_FIT_QTY: RuleName =
    cadmpeg_ir::rule_name!("design.parameter-states-fit-kind-no-length");
const PARAM_MATE_ZONE: RuleName =
    cadmpeg_ir::rule_name!("design.parameter-fit-mate-state-same-zone");
const PARAM_DESIG_CAPS: RuleName =
    cadmpeg_ir::rule_name!("design.parameter-designation-not-capital-letters-only");
const PARAM_DEV_ORDER: RuleName =
    cadmpeg_ir::rule_name!("design.parameter-lower-deviation-not-below-upper");
const PARAM_SINGLE_LIMIT: RuleName =
    cadmpeg_ir::rule_name!("design.single-limit-tolerance-without-value");
const PARAM_DECIMALS_QTY: RuleName =
    cadmpeg_ir::rule_name!("design.parameter-states-decimals-no-length");
const PARAM_GENERAL_ENTRY: RuleName =
    cadmpeg_ir::rule_name!("design.parameter-tolerance-general-general-tolerance-states");
const PARAM_GENERAL_RULE: RuleName =
    cadmpeg_ir::rule_name!("design.parameter-tolerance-general-states-no-general");

const PARAMETER_RULES: ToleranceRules = ToleranceRules {
    tolerance_quantity: &PARAM_TOLERANCE_QTY,
    tolerance_quantity_reason: "its kind is no quantity",
    fit_quantity: &PARAM_FIT_QTY,
    mate_zone: &PARAM_MATE_ZONE,
    designation_caps: &PARAM_DESIG_CAPS,
    deviations_order: &PARAM_DEV_ORDER,
    single_limit_no_value: &PARAM_SINGLE_LIMIT,
    single_limit_noun: "value",
    decimals_quantity: &PARAM_DECIMALS_QTY,
    general_no_entry: &PARAM_GENERAL_ENTRY,
    general_no_rule: &PARAM_GENERAL_RULE,
};

pub(super) fn check_tolerances(index: &DesignRecords<'_>, findings: &mut Vec<Finding>) {
    for parameter in &index.ir.design.parameters {
        let general = matches!(parameter.tolerance, Some(Tolerance::General))
            .then(|| general_lookup(index, parameter));
        let quantity = match parameter.kind {
            Some(ValueKind::Quantity(Quantity::LENGTH)) => Some(PmiQuantity::Length),
            Some(ValueKind::Quantity(Quantity::ANGLE)) => Some(PmiQuantity::Angle),
            _ => None,
        };
        check_tolerance(
            ToleranceSubject {
                check: Check::Design,
                entity: parameter.id.as_str(),
                noun: "parameter",
                quantity,
                tolerance_allowed: matches!(parameter.kind, Some(ValueKind::Quantity(_))),
                fit_allowed: matches!(parameter.kind, Some(ValueKind::Quantity(Quantity::LENGTH))),
                has_value: parameter.value.is_some(),
                tolerance: parameter.tolerance.as_ref(),
                decimals: parameter.decimals,
                general,
            },
            &PARAMETER_RULES,
            findings,
        );
    }
    check_definition_general_tolerances(index.ir, findings);
}

fn general_lookup<'a>(
    index: &DesignRecords<'a>,
    parameter: &'a DesignParameter,
) -> GeneralLookup<'a> {
    let definition = parameter.scope.as_str();
    let general = index
        .definitions
        .get(definition)
        .and_then(|record| record.general_tolerance.as_ref());
    let size = match &parameter.value {
        Some(ParameterValue::Number(size)) => Some(size.get()),
        _ => None,
    };
    GeneralLookup {
        definition,
        general,
        size,
    }
}

pub(super) fn check_definition_general_tolerances(
    ir: &cadmpeg_ir::document::CadIr,
    findings: &mut Vec<Finding>,
) {
    for definition in &ir.model.product_definitions {
        if let Some(general) = &definition.general_tolerance {
            check_general_rule(definition.id.as_str(), general, findings);
        }
    }
}

fn check_general_rule(entity: &str, general: &GeneralTolerance, findings: &mut Vec<Finding>) {
    if general.linear.is_none() && general.angular.is_none() {
        super::error(
            findings,
            entity,
            cadmpeg_ir::rule!(
                "design.general-tolerance-states-neither-linear-nor",
                "general tolerance states neither a linear nor an angular rule"
            ),
        );
    }
    let linear = match &general.linear {
        Some(LinearGeneral::ByDecimals(entries)) => Some(Entries::ByDecimals(entries)),
        Some(LinearGeneral::Uniform(entry)) => Some(Entries::Uniform(entry)),
        Some(LinearGeneral::Iso2768(_)) | None => None,
    };
    let angular = match &general.angular {
        Some(AngularGeneral::ByDecimals(entries)) => Some(Entries::ByDecimals(entries)),
        Some(AngularGeneral::Uniform(entry)) => Some(Entries::Uniform(entry)),
        None => None,
    };
    for (rule, entries) in [("linear", linear), ("angular", angular)] {
        let deviations: Vec<&Deviations> = match entries {
            Some(Entries::ByDecimals(entries)) => {
                if entries.is_empty() {
                    super::error(
                        findings,
                        entity,
                        cadmpeg_ir::rule!(
                            "design.general-tolerance-decimals-rule-holds-no",
                            "general tolerance's {rule} `by_decimals` rule holds no entry"
                        ),
                    );
                }
                entries.values().collect()
            }
            Some(Entries::Uniform(entry)) => vec![entry],
            None => Vec::new(),
        };
        for entry in deviations {
            if !entry.is_ordered() {
                super::error(
                    findings,
                    entity,
                    cadmpeg_ir::rule!(
                        "design.general-tolerance-lower-deviation-not-below",
                        "general tolerance's {rule} lower deviation {} is not below its upper deviation {}",
                        entry.lower.get(),
                        entry.upper.get()
                    ),
                );
            }
        }
    }
}

enum Entries<'a> {
    ByDecimals(&'a BTreeMap<u8, Deviations>),
    Uniform(&'a Deviations),
}
