// SPDX-License-Identifier: Apache-2.0
//! A PMI dimension's tolerance (part 10, §5.12, §8): a `Deviations` has its
//! `lower` below its `upper`, in `Tolerance::Deviations` and in a fit's
//! `deviations`, a fit's `mate` has the other `zone` than its `fit`, and
//! what the dimension states goes with its quantity and nominal.

use super::context::{Agreement, Context};
use super::error;
use super::nominals::{nominal_quantity, BoundParameters};
use crate::design::dimension::Dimension;
use crate::design::parameter::{Deviations, FitDeviations, LimitSide, ParameterValue, Tolerance};
use crate::pmi::{LimitsAndFits, PmiAnnotation, PmiDimension, PmiQuantity};
use crate::products::{AngularGeneral, LinearGeneral};
use crate::report::check::Finding;
use crate::report::check::Ruled;
use crate::scalar::FiniteReal;

pub(super) fn check_dimension_tolerance(
    annotation: &str,
    dimension: &PmiDimension,
    findings: &mut Vec<Finding>,
) {
    let Some(tolerance) = &dimension.tolerance else {
        return;
    };
    let deviations = match tolerance {
        Tolerance::Deviations(deviations) => Some(deviations),
        Tolerance::Fit {
            fit,
            mate,
            deviations,
        } => {
            if mate.as_ref().is_some_and(|mate| mate.zone == fit.zone) {
                error(
                    findings,
                    annotation,
                    crate::rule!(
                        "pmi.dimension-fit-mate-state-same-zone",
                        "dimension's fit and its mate state the same zone"
                    ),
                );
            }
            deviations.as_ref().map(|deviations| match deviations {
                FitDeviations::Cell(deviations)
                | FitDeviations::Own(deviations)
                | FitDeviations::Unchecked(deviations) => deviations,
            })
        }
        Tolerance::Basic | Tolerance::General | Tolerance::SingleLimit(_) => None,
    };
    if let Some(Deviations { lower, upper }) = deviations {
        if lower.get() >= upper.get() {
            error(
                findings,
                annotation,
                crate::rule!(
                    "pmi.dimension-lower-deviation-not-below-upper",
                    "dimension's lower deviation {} is not below its upper deviation {}",
                    lower.get(),
                    upper.get()
                ),
            );
        }
    }
}

/// What a PMI dimension states beside its nominal (part 10, §8): a fit's
/// designations are capital letters and a grade; a tolerance goes with a
/// length or angle, and a fit with a length; `SingleLimit` goes with a
/// stated nominal, and `decimals` with a length or angle; `General` takes
/// the annotation's one context definition and an entry of its rule; and a
/// tolerance, compared in the dimension's sign, or `decimals` equal to the
/// bound parameter's is a second spelling of it (D60, D61).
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
    if let Some(tolerance) = &dimension.tolerance {
        if quantity.is_some_and(|quantity| quantity == PmiQuantity::Ratio) {
            error(
                findings,
                annotation,
                crate::rule!(
                    "pmi.dimension-states-tolerance-quantity-no-length",
                    "dimension states a tolerance, but its quantity is no length or angle"
                ),
            );
        }
        match tolerance {
            Tolerance::Fit { fit, mate, .. } => {
                if quantity.is_some_and(|quantity| quantity != PmiQuantity::Length) {
                    error(
                        findings,
                        annotation,
                        crate::rule!(
                            "pmi.dimension-states-fit-quantity-no-length",
                            "dimension states a fit, but its quantity is no length"
                        ),
                    );
                }
                for (what, designation) in
                    std::iter::once(("fit", fit)).chain(mate.iter().map(|mate| ("mate", mate)))
                {
                    check_designation(annotation, what, designation, findings);
                }
            }
            Tolerance::SingleLimit(_) if dimension.nominal.is_none() => error(
                findings,
                annotation,
                crate::rule!(
                    "pmi.single-limit-tolerance-without-nominal",
                    "dimension states a single-limit tolerance and no nominal"
                ),
            ),
            Tolerance::General => {
                check_general(context, parameters, record, dimension, quantity, findings);
            }
            Tolerance::Deviations(_) | Tolerance::Basic | Tolerance::SingleLimit(_) => {}
        }
    }
    if dimension.decimals.is_some()
        && !matches!(quantity, Some(PmiQuantity::Length | PmiQuantity::Angle))
    {
        error(
            findings,
            annotation,
            crate::rule!(
                "pmi.dimension-states-decimals-no-nominal-length",
                "dimension states `decimals` for a quantity that is no length or angle"
            ),
        );
    }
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
                crate::rule!(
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
                crate::rule!(
                    "pmi.dimension-restates-decimals-parameter-nominal-binds",
                    "dimension restates the decimals of the parameter its nominal binds, {} (D60)",
                    parameter.id.as_str()
                ),
            );
        }
    }
}

/// `Tolerance::General` occurs only where the annotation's targets name one
/// context definition, whose general tolerance states the rule for the
/// dimension's quantity, and that rule states an entry for it.
fn check_general(
    context: Option<&Context<'_>>,
    parameters: &BoundParameters<'_>,
    record: &PmiAnnotation,
    dimension: &PmiDimension,
    quantity: Option<PmiQuantity>,
    findings: &mut Vec<Finding>,
) {
    let annotation = record.id.as_str();
    let Some(context) = context else {
        return;
    };
    let definition = match context.of_dimension(record, dimension) {
        Agreement::One(definition) => definition,
        Agreement::None => {
            error(
                findings,
                annotation,
                crate::rule!(
                    "pmi.dimension-tolerance-general-targets-name-no-context",
                    "dimension's tolerance is `general`, but its targets name no context definition"
                ),
            );
            return;
        }
        Agreement::Several => {
            error(
                findings,
                annotation,
                crate::rule!(
                    "pmi.dimension-tolerance-general-targets-name-more-than-one",
                    "dimension's tolerance is `general`, but its targets name more than one context definition"
                ),
            );
            return;
        }
    };
    let general = context
        .definition(definition)
        .and_then(|definition| definition.general_tolerance.as_ref());
    let at_decimals = |map: &std::collections::BTreeMap<u8, Deviations>| {
        dimension.decimals.is_some_and(|key| map.contains_key(&key))
    };
    let entry = match (quantity, general) {
        (Some(PmiQuantity::Length), Some(general)) => {
            general.linear.as_ref().map(|linear| match linear {
                LinearGeneral::Iso2768(class) => {
                    nominal_number(parameters, dimension).is_some_and(|size| {
                        crate::validate::design::tolerances::iso2768_holds(*class, size)
                    })
                }
                LinearGeneral::ByDecimals(map) => at_decimals(map),
                LinearGeneral::Uniform(_) => true,
            })
        }
        (Some(PmiQuantity::Angle), Some(general)) => {
            general.angular.as_ref().map(|angular| match angular {
                AngularGeneral::ByDecimals(map) => at_decimals(map),
                AngularGeneral::Uniform(_) => true,
            })
        }
        _ => None,
    };
    match entry {
        Some(true) => {}
        Some(false) => error(
            findings,
            annotation,
            crate::rule!(
                "pmi.dimension-tolerance-general-general-tolerance-states",
                "dimension's tolerance is `general`, but the general tolerance of {definition} states no entry for it"
            ),
        ),
        None => error(
            findings,
            annotation,
            crate::rule!(
                "pmi.dimension-tolerance-general-states-no-general",
                "dimension's tolerance is `general`, but {definition} states no general tolerance rule for its quantity"
            ),
        ),
    }
}

/// The absolute value `Iso2768` looks up: a literal nominal, or the `Number`
/// value of the parameter a bound nominal names. A missing number is no entry.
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

/// A tolerance in the opposite sign: its lower and upper exchanged and
/// negated (part 10, D61). A fit keeps its designations.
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

/// A designation's `form_variance` holds capital letters only.
fn check_designation(
    annotation: &str,
    what: &str,
    designation: &LimitsAndFits,
    findings: &mut Vec<Finding>,
) {
    let letters = &designation.form_variance;
    if !letters
        .as_str()
        .chars()
        .all(|letter| letter.is_ascii_uppercase())
    {
        error(
            findings,
            annotation,
            crate::rule!(
                "pmi.dimension-designation-not-capital-letters-only",
                "dimension's {what} designation {letters:?} is not capital letters only"
            ),
        );
    }
}

fn warning(findings: &mut Vec<Finding>, annotation: &str, message: Ruled<'_>) {
    crate::validate::record_finding(
        findings,
        crate::report::check::Check::Pmi,
        crate::report::Severity::Warning,
        Some(annotation),
        message,
    );
}
