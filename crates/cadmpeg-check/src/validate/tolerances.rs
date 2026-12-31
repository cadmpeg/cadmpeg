// SPDX-License-Identifier: Apache-2.0
//! Shared tolerance and `decimals` validation for design parameters and PMI
//! dimensions (§5.12, §8, §8.1).

use cadmpeg_ir::design::parameter::Tolerance;
use cadmpeg_ir::pmi::PmiQuantity;
use cadmpeg_ir::products::GeneralTolerance;
use cadmpeg_ir::report::check::{Check, Finding, RuleName, Ruled};
use cadmpeg_ir::report::Severity;

#[derive(Clone, Copy)]
pub(super) enum ToleranceIssue {
    Qty,
    Fit,
    Mate,
    Caps,
    Order,
    Limit,
    Dec,
    NoEntry,
    NoRule,
}

#[derive(Clone, Copy)]
pub(super) struct ToleranceSubject<'a> {
    pub(super) entity: &'a str,
    pub(super) quantity: Option<PmiQuantity>,
    pub(super) tolerance_allowed: bool,
    pub(super) fit_allowed: bool,
    pub(super) has_value: bool,
    pub(super) tolerance: Option<&'a Tolerance>,
    pub(super) decimals: Option<u8>,
    pub(super) general: Option<(&'a str, Option<&'a GeneralTolerance>, Option<f64>)>,
}

pub(super) fn check_tolerance(
    subject: ToleranceSubject<'_>,
    noun: &'static str,
    qty_reason: &'static str,
    value_noun: &'static str,
    rule_of: impl Fn(ToleranceIssue) -> (Check, RuleName),
    findings: &mut Vec<Finding>,
) {
    let entity = subject.entity;
    let mut emit = |issue: ToleranceIssue, message: std::fmt::Arguments<'_>| {
        let (check, rule) = rule_of(issue);
        super::record_finding(
            findings,
            check,
            Severity::Error,
            Some(entity),
            Ruled {
                rule: &rule,
                message,
            },
        );
    };
    if let Some(tolerance) = subject.tolerance {
        if !subject.tolerance_allowed {
            emit(
                ToleranceIssue::Qty,
                format_args!("{noun} states a tolerance, but {qty_reason}"),
            );
        }
        if let Some(d) = tolerance.deviations().filter(|d| !d.is_ordered()) {
            emit(
                ToleranceIssue::Order,
                format_args!(
                    "{noun}'s lower deviation {} is not below its upper deviation {}",
                    d.lower.get(),
                    d.upper.get()
                ),
            );
        }
        match tolerance {
            Tolerance::Fit { fit, mate, .. } => {
                if mate.as_ref().is_some_and(|mate| mate.zone == fit.zone) {
                    emit(
                        ToleranceIssue::Mate,
                        format_args!("{noun}'s fit and its mate state the same zone"),
                    );
                }
                if !subject.fit_allowed {
                    emit(
                        ToleranceIssue::Fit,
                        format_args!("{noun} states a fit, but its quantity is no length"),
                    );
                }
                for (what, designation) in
                    std::iter::once(("fit", fit)).chain(mate.iter().map(|mate| ("mate", mate)))
                {
                    if !designation.is_in_capitals() {
                        emit(
                            ToleranceIssue::Caps,
                            format_args!(
                                "{noun}'s {what} designation {:?} is not capital letters only",
                                designation.form_variance
                            ),
                        );
                    }
                }
            }
            Tolerance::SingleLimit(_) if !subject.has_value => emit(
                ToleranceIssue::Limit,
                format_args!("{noun} states a single-limit tolerance and no {value_noun}"),
            ),
            Tolerance::General => {
                if let Some((definition, general, size)) = subject.general {
                    match subject
                        .quantity
                        .zip(general)
                        .and_then(|(q, g)| g.has_entry(q, subject.decimals, size))
                    {
                        Some(true) => {}
                        Some(false) => emit(
                            ToleranceIssue::NoEntry,
                            format_args!("{noun}'s tolerance is `general`, but the general tolerance of {definition} states no entry for it"),
                        ),
                        None => emit(
                            ToleranceIssue::NoRule,
                            format_args!("{noun}'s tolerance is `general`, but {definition} states no general tolerance rule for its quantity"),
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
            ToleranceIssue::Dec,
            format_args!("{noun} states `decimals` for a quantity that is no length or angle"),
        );
    }
}
