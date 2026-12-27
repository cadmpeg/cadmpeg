// SPDX-License-Identifier: Apache-2.0
//! Shared tolerance and `decimals` validation for design parameters and PMI
//! dimensions (§5.12, §8, §8.1).

use cadmpeg_ir::design::parameter::Tolerance;
use cadmpeg_ir::pmi::PmiQuantity;
use cadmpeg_ir::products::GeneralTolerance;
use cadmpeg_ir::report::check::{Check, Finding, RuleName, Ruled};
use cadmpeg_ir::report::Severity;

pub(super) struct GeneralLookup<'a> {
    pub(super) definition: &'a str,
    pub(super) general: Option<&'a GeneralTolerance>,
    pub(super) size: Option<f64>,
}

pub(super) struct ToleranceSubject<'a> {
    pub(super) check: Check,
    pub(super) entity: &'a str,
    pub(super) noun: &'static str,
    pub(super) quantity: Option<PmiQuantity>,
    pub(super) tolerance_allowed: bool,
    pub(super) fit_allowed: bool,
    pub(super) has_value: bool,
    pub(super) tolerance: Option<&'a Tolerance>,
    pub(super) decimals: Option<u8>,
    pub(super) general: Option<GeneralLookup<'a>>,
}

pub(super) struct ToleranceRules {
    pub(super) tolerance_quantity: &'static RuleName,
    pub(super) tolerance_quantity_reason: &'static str,
    pub(super) fit_quantity: &'static RuleName,
    pub(super) mate_zone: &'static RuleName,
    pub(super) designation_caps: &'static RuleName,
    pub(super) deviations_order: &'static RuleName,
    pub(super) single_limit_no_value: &'static RuleName,
    pub(super) single_limit_noun: &'static str,
    pub(super) decimals_quantity: &'static RuleName,
    pub(super) general_no_entry: &'static RuleName,
    pub(super) general_no_rule: &'static RuleName,
}

pub(super) fn check_tolerance(
    subject: ToleranceSubject<'_>,
    rules: &ToleranceRules,
    findings: &mut Vec<Finding>,
) {
    fn emit(
        findings: &mut Vec<Finding>,
        check: Check,
        entity: &str,
        rule: &'static RuleName,
        message: std::fmt::Arguments<'_>,
    ) {
        super::record_finding(
            findings,
            check,
            Severity::Error,
            Some(entity),
            Ruled { rule, message },
        );
    }
    let (check, entity, noun) = (subject.check, subject.entity, subject.noun);
    if let Some(tolerance) = subject.tolerance {
        if !subject.tolerance_allowed {
            emit(
                findings,
                check,
                entity,
                rules.tolerance_quantity,
                format_args!(
                    "{noun} states a tolerance, but {}",
                    rules.tolerance_quantity_reason
                ),
            );
        }
        if let Some(deviations) = tolerance.deviations() {
            if !deviations.is_ordered() {
                emit(
                    findings,
                    check,
                    entity,
                    rules.deviations_order,
                    format_args!(
                        "{noun}'s lower deviation {} is not below its upper deviation {}",
                        deviations.lower.get(),
                        deviations.upper.get()
                    ),
                );
            }
        }
        match tolerance {
            Tolerance::Fit { fit, mate, .. } => {
                if mate.as_ref().is_some_and(|mate| mate.zone == fit.zone) {
                    emit(
                        findings,
                        check,
                        entity,
                        rules.mate_zone,
                        format_args!("{noun}'s fit and its mate state the same zone"),
                    );
                }
                if !subject.fit_allowed {
                    emit(
                        findings,
                        check,
                        entity,
                        rules.fit_quantity,
                        format_args!("{noun} states a fit, but its quantity is no length"),
                    );
                }
                for (what, designation) in
                    std::iter::once(("fit", fit)).chain(mate.iter().map(|mate| ("mate", mate)))
                {
                    if !designation.is_in_capitals() {
                        emit(
                            findings,
                            check,
                            entity,
                            rules.designation_caps,
                            format_args!(
                                "{noun}'s {what} designation {:?} is not capital letters only",
                                designation.form_variance
                            ),
                        );
                    }
                }
            }
            Tolerance::SingleLimit(_) if !subject.has_value => {
                emit(
                    findings,
                    check,
                    entity,
                    rules.single_limit_no_value,
                    format_args!(
                        "{noun} states a single-limit tolerance and no {}",
                        rules.single_limit_noun
                    ),
                );
            }
            Tolerance::General => {
                if let Some(lookup) = subject.general {
                    let entry = subject
                        .quantity
                        .zip(lookup.general)
                        .and_then(|(q, g)| g.has_entry(q, subject.decimals, lookup.size));
                    let definition = lookup.definition;
                    match entry {
                        Some(true) => {}
                        Some(false) => emit(
                            findings,
                            check,
                            entity,
                            rules.general_no_entry,
                            format_args!(
                                "{noun}'s tolerance is `general`, but the general tolerance of {definition} states no entry for it"
                            ),
                        ),
                        None => emit(
                            findings,
                            check,
                            entity,
                            rules.general_no_rule,
                            format_args!(
                                "{noun}'s tolerance is `general`, but {definition} states no general tolerance rule for its quantity"
                            ),
                        ),
                    }
                }
            }
            Tolerance::Deviations(_) | Tolerance::Basic | Tolerance::SingleLimit(_) => {}
        }
    }
    if subject.decimals.is_some()
        && !matches!(
            subject.quantity,
            Some(PmiQuantity::Length | PmiQuantity::Angle)
        )
    {
        emit(
            findings,
            check,
            entity,
            rules.decimals_quantity,
            format_args!("{noun} states `decimals` for a quantity that is no length or angle"),
        );
    }
}
