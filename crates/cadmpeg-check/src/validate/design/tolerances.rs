// SPDX-License-Identifier: Apache-2.0
//! A design parameter's tolerance (§5.12, §8.1): shared scalar tolerance and
//! `decimals` checks live in [`crate::validate::tolerances`]; this module also
//! checks definition-level `general_tolerance` tables.

use std::collections::BTreeMap;

use crate::validate::tolerances::{check_tolerance, ToleranceIssue, ToleranceSubject};
use cadmpeg_ir::design::parameter::{DesignParameter, Deviations, ParameterValue, Tolerance};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::pmi::PmiQuantity;
use cadmpeg_ir::products::{AngularGeneral, GeneralTolerance, LinearGeneral};
use cadmpeg_ir::queries::design::DesignRecords;
use cadmpeg_ir::report::check::{Check, Finding};
use cadmpeg_ir::rule_name;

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
                entity: parameter.id.as_str(),
                quantity,
                tolerance_allowed: matches!(parameter.kind, Some(ValueKind::Quantity(_))),
                fit_allowed: matches!(parameter.kind, Some(ValueKind::Quantity(Quantity::LENGTH))),
                has_value: parameter.value.is_some(),
                tolerance: parameter.tolerance.as_ref(),
                decimals: parameter.decimals,
                general,
            },
            "parameter",
            "its kind is no quantity",
            "value",
            parameter_rule,
            findings,
        );
    }
    check_definition_general_tolerances(index.ir, findings);
}

fn parameter_rule(issue: ToleranceIssue) -> (Check, cadmpeg_ir::report::check::RuleName) {
    use ToleranceIssue::{Caps, Dec, Fit, Limit, Mate, NoEntry, NoRule, Order, Qty};
    match issue {
        Qty => (
            Check::Design,
            rule_name!("design.parameter-states-tolerance-kind-no-quantity"),
        ),
        Fit => (
            Check::Design,
            rule_name!("design.parameter-states-fit-kind-no-length"),
        ),
        Mate => (
            Check::Design,
            rule_name!("design.parameter-fit-mate-state-same-zone"),
        ),
        Caps => (
            Check::Design,
            rule_name!("design.parameter-designation-not-capital-letters-only"),
        ),
        Order => (
            Check::Design,
            rule_name!("design.parameter-lower-deviation-not-below-upper"),
        ),
        Limit => (
            Check::Design,
            rule_name!("design.single-limit-tolerance-without-value"),
        ),
        Dec => (
            Check::Design,
            rule_name!("design.parameter-states-decimals-no-length"),
        ),
        NoEntry => (
            Check::Design,
            rule_name!("design.parameter-tolerance-general-general-tolerance-states"),
        ),
        NoRule => (
            Check::Design,
            rule_name!("design.parameter-tolerance-general-states-no-general"),
        ),
    }
}

fn general_lookup<'a>(
    index: &DesignRecords<'a>,
    parameter: &'a DesignParameter,
) -> (&'a str, Option<&'a GeneralTolerance>, Option<f64>) {
    let definition = parameter.scope.as_str();
    let general = index
        .definitions
        .get(definition)
        .and_then(|record| record.general_tolerance.as_ref());
    let size = match &parameter.value {
        Some(ParameterValue::Number(size)) => Some(size.get()),
        _ => None,
    };
    (definition, general, size)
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
