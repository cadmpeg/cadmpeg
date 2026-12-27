// SPDX-License-Identifier: Apache-2.0
//! A PMI dimension's tolerance (part 10, §5.12, §8): shared scalar tolerance
//! and `decimals` checks live in [`crate::validate::tolerances`]; this module
//! also resolves the annotation's context definition and warns on restated
//! bound-parameter tolerances or decimals (D60, D61).

use super::context::{Agreement, Context};
use super::error;
use super::nominals::{nominal_quantity, BoundParameters};
use crate::validate::tolerances::{
    check_tolerance, GeneralLookup, ToleranceRules, ToleranceSubject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::parameter::{
    Deviations, FitDeviations, LimitSide, ParameterValue, Tolerance,
};
use cadmpeg_ir::pmi::{PmiAnnotation, PmiDimension, PmiQuantity};
use cadmpeg_ir::report::check::{Check, Finding, RuleName, Ruled};
use cadmpeg_ir::scalar::FiniteReal;

const DIM_TOLERANCE_QTY: RuleName =
    cadmpeg_ir::rule_name!("pmi.dimension-states-tolerance-quantity-no-length");
const DIM_FIT_QTY: RuleName = cadmpeg_ir::rule_name!("pmi.dimension-states-fit-quantity-no-length");
const DIM_MATE_ZONE: RuleName = cadmpeg_ir::rule_name!("pmi.dimension-fit-mate-state-same-zone");
const DIM_DESIG_CAPS: RuleName =
    cadmpeg_ir::rule_name!("pmi.dimension-designation-not-capital-letters-only");
const DIM_DEV_ORDER: RuleName =
    cadmpeg_ir::rule_name!("pmi.dimension-lower-deviation-not-below-upper");
const DIM_SINGLE_LIMIT: RuleName =
    cadmpeg_ir::rule_name!("pmi.single-limit-tolerance-without-nominal");
const DIM_DECIMALS_QTY: RuleName =
    cadmpeg_ir::rule_name!("pmi.dimension-states-decimals-no-nominal-length");
const DIM_GENERAL_ENTRY: RuleName =
    cadmpeg_ir::rule_name!("pmi.dimension-tolerance-general-general-tolerance-states");
const DIM_GENERAL_RULE: RuleName =
    cadmpeg_ir::rule_name!("pmi.dimension-tolerance-general-states-no-general");

const DIMENSION_RULES: ToleranceRules = ToleranceRules {
    tolerance_quantity: &DIM_TOLERANCE_QTY,
    tolerance_quantity_reason: "its quantity is a ratio",
    fit_quantity: &DIM_FIT_QTY,
    mate_zone: &DIM_MATE_ZONE,
    designation_caps: &DIM_DESIG_CAPS,
    deviations_order: &DIM_DEV_ORDER,
    single_limit_no_value: &DIM_SINGLE_LIMIT,
    single_limit_noun: "nominal",
    decimals_quantity: &DIM_DECIMALS_QTY,
    general_no_entry: &DIM_GENERAL_ENTRY,
    general_no_rule: &DIM_GENERAL_RULE,
};

pub(super) fn check_dimension_statements(
    context: Option<&Context<'_>>,
    parameters: &BoundParameters<'_>,
    annotation: &PmiAnnotation,
    dimension: &PmiDimension,
    findings: &mut Vec<Finding>,
) {
    let record = annotation;
    let annotation = record.id.as_str();
    let nominal = nominal_quantity(parameters, dimension);
    let quantity = dimension.dimension.quantity().or(nominal);
    let general = if matches!(dimension.tolerance, Some(Tolerance::General)) {
        general_lookup(context, parameters, record, dimension, findings)
    } else {
        None
    };
    check_tolerance(
        ToleranceSubject {
            check: Check::Pmi,
            entity: annotation,
            noun: "dimension",
            quantity,
            tolerance_allowed: quantity != Some(PmiQuantity::Ratio),
            fit_allowed: quantity.is_none_or(|quantity| quantity == PmiQuantity::Length),
            has_value: dimension.nominal.is_some(),
            tolerance: dimension.tolerance.as_ref(),
            decimals: dimension.decimals,
            general,
        },
        &DIMENSION_RULES,
        findings,
    );
    let bound = match &dimension.nominal {
        Some(Dimension::Parameter(id)) => parameters.design(id.as_str()).map(|p| (p, false)),
        Some(Dimension::Negated(id)) => parameters.design(id.as_str()).map(|p| (p, true)),
        Some(Dimension::Literal(_)) | None => None,
    };
    if let Some((parameter, negated)) = bound {
        let in_dimension_sign = if negated {
            parameter.tolerance.as_ref().and_then(mirrored)
        } else {
            parameter.tolerance.clone()
        };
        if in_dimension_sign.is_some() && dimension.tolerance == in_dimension_sign {
            warning(
                findings,
                annotation,
                cadmpeg_ir::rule!(
                    "pmi.dimension-restates-tolerance-parameter-nominal-binds",
                    "dimension restates the tolerance of the parameter its nominal binds, {} (D61)",
                    parameter.id.as_str()
                ),
            );
        }
        if parameter.decimals.is_some() && dimension.decimals == parameter.decimals {
            warning(
                findings,
                annotation,
                cadmpeg_ir::rule!(
                    "pmi.dimension-restates-decimals-parameter-nominal-binds",
                    "dimension restates the decimals of the parameter its nominal binds, {} (D60)",
                    parameter.id.as_str()
                ),
            );
        }
    }
}

fn general_lookup<'a>(
    context: Option<&'a Context<'_>>,
    parameters: &BoundParameters<'_>,
    record: &PmiAnnotation,
    dimension: &PmiDimension,
    findings: &mut Vec<Finding>,
) -> Option<GeneralLookup<'a>> {
    let annotation = record.id.as_str();
    let context = context?;
    let definition = match context.of_dimension(record, dimension) {
        Agreement::One(definition) => definition,
        Agreement::None => {
            error(
                findings,
                annotation,
                cadmpeg_ir::rule!(
                    "pmi.dimension-tolerance-general-targets-name-no-context",
                    "dimension's tolerance is `general`, but its targets name no context definition"
                ),
            );
            return None;
        }
        Agreement::Several => {
            error(
                findings,
                annotation,
                cadmpeg_ir::rule!(
                    "pmi.dimension-tolerance-general-targets-name-more-than-one",
                    "dimension's tolerance is `general`, but its targets name more than one context definition"
                ),
            );
            return None;
        }
    };
    let general = context
        .definition(definition)
        .and_then(|definition| definition.general_tolerance.as_ref());
    Some(GeneralLookup {
        definition,
        general,
        size: nominal_number(parameters, dimension),
    })
}

fn nominal_number(parameters: &BoundParameters<'_>, dimension: &PmiDimension) -> Option<f64> {
    match dimension.nominal.as_ref()? {
        Dimension::Literal(value) => Some(value.value.get()),
        Dimension::Parameter(id) | Dimension::Negated(id) => match parameters
            .design(id.as_str())
            .and_then(|parameter| parameter.value.as_ref())
        {
            Some(ParameterValue::Number(size)) => Some(size.get()),
            _ => None,
        },
    }
}

fn mirrored(tolerance: &Tolerance) -> Option<Tolerance> {
    let flip = |deviations: &Deviations| {
        Some(Deviations {
            lower: FiniteReal::new(-deviations.upper.get())?,
            upper: FiniteReal::new(-deviations.lower.get())?,
        })
    };
    Some(match tolerance {
        Tolerance::Deviations(deviations) => Tolerance::Deviations(flip(deviations)?),
        Tolerance::Fit {
            fit,
            mate,
            deviations,
        } => Tolerance::Fit {
            fit: fit.clone(),
            mate: mate.clone(),
            deviations: match deviations {
                Some(FitDeviations::Cell(stated)) => Some(FitDeviations::Cell(flip(stated)?)),
                Some(FitDeviations::Own(stated)) => Some(FitDeviations::Own(flip(stated)?)),
                Some(FitDeviations::Unchecked(stated)) => {
                    Some(FitDeviations::Unchecked(flip(stated)?))
                }
                None => None,
            },
        },
        Tolerance::SingleLimit(LimitSide::Minimum) => Tolerance::SingleLimit(LimitSide::Maximum),
        Tolerance::SingleLimit(LimitSide::Maximum) => Tolerance::SingleLimit(LimitSide::Minimum),
        Tolerance::Basic | Tolerance::General => tolerance.clone(),
    })
}

fn warning(findings: &mut Vec<Finding>, annotation: &str, message: Ruled<'_>) {
    crate::validate::record_finding(
        findings,
        cadmpeg_ir::report::check::Check::Pmi,
        cadmpeg_ir::report::Severity::Warning,
        Some(annotation),
        message,
    );
}
