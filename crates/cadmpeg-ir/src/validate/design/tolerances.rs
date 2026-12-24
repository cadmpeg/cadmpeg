// SPDX-License-Identifier: Apache-2.0
//! A design parameter's tolerance (§5.12, §8.1): the limits-and-fits
//! designations of a fit, and the general tolerance a `General` tolerance
//! takes from its definition.

use std::collections::BTreeMap;

use super::records::DesignRecords;
use crate::design::parameter::{DesignParameter, Deviations, ParameterValue, Tolerance};
use crate::design::units::{Quantity, ValueKind};
use crate::pmi::{LimitsAndFits, PmiQuantity};
use crate::products::{AngularGeneral, GeneralTolerance, LinearGeneral};
use crate::report::check::Finding;

pub(super) fn check_tolerances(index: &DesignRecords<'_>, findings: &mut Vec<Finding>) {
    for parameter in &index.ir.design.parameters {
        let id = parameter.id.as_str();
        match &parameter.tolerance {
            Some(Tolerance::Fit { fit, mate, .. }) => {
                check_designation(id, "fit", fit, findings);
                if let Some(mate) = mate {
                    check_designation(id, "mate", mate, findings);
                }
            }
            Some(Tolerance::General) => check_general(index, parameter, findings),
            Some(Tolerance::Deviations(_) | Tolerance::Basic | Tolerance::SingleLimit(_))
            | None => {}
        }
    }
    check_definition_general_tolerances(index.ir, findings);
}

pub(super) fn check_definition_general_tolerances(
    ir: &crate::document::CadIr,
    findings: &mut Vec<Finding>,
) {
    for definition in &ir.model.product_definitions {
        if let Some(general) = &definition.general_tolerance {
            check_general_rule(definition.id.as_str(), general, findings);
        }
    }
}

/// A definition's general tolerance states `linear` or `angular`, a
/// `ByDecimals` map is not empty, and each of its `Deviations` has `lower`
/// below `upper`.
fn check_general_rule(entity: &str, general: &GeneralTolerance, findings: &mut Vec<Finding>) {
    if general.linear.is_none() && general.angular.is_none() {
        super::error(
            findings,
            entity,
            crate::rule!(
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
                        crate::rule!(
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
                    crate::rule!(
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

/// The deviations a general rule states.
enum Entries<'a> {
    ByDecimals(&'a BTreeMap<u8, Deviations>),
    Uniform(&'a Deviations),
}

/// A designation's `form_variance` holds capital letters only.
fn check_designation(
    entity: &str,
    what: &str,
    designation: &LimitsAndFits,
    findings: &mut Vec<Finding>,
) {
    if !designation.is_in_capitals() {
        let letters = &designation.form_variance;
        super::error(
            findings,
            entity,
            crate::rule!(
                "design.parameter-designation-not-capital-letters-only",
                "parameter's {what} designation {letters:?} is not capital letters only"
            ),
        );
    }
}

/// `Tolerance::General` occurs only where the parameter's definition states
/// a general tolerance with the rule for its quantity, `linear` for a length
/// and `angular` for an angle, and that rule states an entry for it: under
/// `ByDecimals` one at its `decimals`, under `Iso2768` a class range that
/// holds the absolute value of its `Number` value.
fn check_general(
    index: &DesignRecords<'_>,
    parameter: &DesignParameter,
    findings: &mut Vec<Finding>,
) {
    let id = parameter.id.as_str();
    let scope = parameter.scope.as_str();
    let general = index
        .definitions
        .get(scope)
        .and_then(|definition| definition.general_tolerance.as_ref());
    let quantity = match parameter.kind {
        Some(ValueKind::Quantity(Quantity::LENGTH)) => Some(PmiQuantity::Length),
        Some(ValueKind::Quantity(Quantity::ANGLE)) => Some(PmiQuantity::Angle),
        _ => None,
    };
    let size = match &parameter.value {
        Some(ParameterValue::Number(size)) => Some(size.get()),
        _ => None,
    };
    let entry = quantity
        .zip(general)
        .and_then(|(quantity, general)| general.has_entry(quantity, parameter.decimals, size));
    match entry {
        Some(true) => {}
        Some(false) => super::error(
            findings,
            id,
            crate::rule!(
                "design.parameter-tolerance-general-general-tolerance-states",
                "parameter's tolerance is `general`, but the general tolerance of {scope} states no entry for it"
            ),
        ),
        None => super::error(
            findings,
            id,
            crate::rule!(
                "design.parameter-tolerance-general-states-no-general",
                "parameter's tolerance is `general`, but {scope} states no general tolerance rule for its quantity"
            ),
        ),
    }
}
