// SPDX-License-Identifier: Apache-2.0
//! The permitted values and tolerance of a parameter (`catia.md` §7.3).

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::parameter::{Deviations, ParameterValue, Tolerance};
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};

use super::value::ValueType;
use super::{native_flag, native_option, native_text, text_value};
use crate::native::named_value::StoredValue;
use crate::native::properties::Properties;
use crate::operation::ScalarKind;

/// The mark of a bound that the value cannot equal.
const EXCLUDED: f64 = 2.0;

/// Option name holding an unstated `Tolerance` property (`catia.md` §7.3, DI-18).
pub(crate) const TOLERANCE_OPTION: &str = "tolerance";

/// Option name holding a `Range` property whose length is not four.
const RANGE_OPTION: &str = "range";

/// The neutral tolerance and any native fallback option read from `Tolerance`.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct ToleranceReading {
    pub(crate) tolerance: Option<Tolerance>,
    pub(crate) option: Option<(CodecName, NativeOption)>,
}

/// The `Tolerance` property of a feature-owned scalar of `kind`, in canonical
/// units.
pub(crate) fn scalar_tolerance(properties: &Properties<'_>, kind: ScalarKind) -> ToleranceReading {
    let value_type = match kind {
        ScalarKind::Length => ValueType::Length,
        ScalarKind::Angle => ValueType::Angle,
        ScalarKind::Real => ValueType::Real,
        ScalarKind::Integer => ValueType::Integer,
    };
    tolerance(properties, value_type)
}

/// The `Tolerance` property of a parameter of `value_type`, in canonical units.
///
/// An absent, null, empty, or `[0.0, 0.0]` property states no tolerance. Two
/// finite reals `[lower, upper]` with `lower < upper` on a quantity parameter
/// state `Tolerance::Deviations`. Any other nonempty value stays native under
/// `catia:tolerance` (DI-18).
pub(super) fn tolerance(properties: &Properties<'_>, value_type: ValueType) -> ToleranceReading {
    if properties.is_unset("Tolerance") || properties.has_empty_list("Tolerance") {
        return ToleranceReading::default();
    }
    let Some(reals) = properties.reals("Tolerance") else {
        return ToleranceReading {
            tolerance: None,
            option: native_text(TOLERANCE_OPTION, "unread"),
        };
    };
    if let [first, second] = reals.as_slice() {
        if *first == 0.0 && *second == 0.0 {
            return ToleranceReading::default();
        }
        if value_type.is_quantity() {
            if let (Some(lower), Some(upper)) = (
                canonical_real(value_type, *first),
                canonical_real(value_type, *second),
            ) {
                if lower.get() < upper.get() {
                    return ToleranceReading {
                        tolerance: Some(Tolerance::Deviations(Deviations { lower, upper })),
                        option: None,
                    };
                }
            }
        }
    }
    ToleranceReading {
        tolerance: None,
        option: raw_list(TOLERANCE_OPTION, value_type, &reals),
    }
}

/// Keep a previously read neutral tolerance as a native option when the
/// parameter's kind falls back to a native kind.
pub(super) fn tolerance_native(tolerance: Tolerance) -> Option<(CodecName, NativeOption)> {
    let Tolerance::Deviations(deviations) = tolerance else {
        return None;
    };
    native_option(
        TOLERANCE_OPTION,
        NativeOption::List(vec![
            NativeOption::Real(Dimension::Literal(deviations.lower)),
            NativeOption::Real(Dimension::Literal(deviations.upper)),
        ]),
    )
}

/// The `ListOfValues` and `Range` properties of a parameter of `value_type`.
pub(super) fn options(properties: &Properties<'_>, value_type: ValueType) -> NativeOptions {
    let mut options = NativeOptions::new();
    let list = if value_type == ValueType::Text {
        properties
            .texts("ListOfValues")
            .and_then(|texts| texts.into_iter().map(text_value).collect())
    } else {
        properties.reals("ListOfValues").and_then(|reals| {
            reals
                .into_iter()
                .map(|real| number(value_type, real))
                .collect()
        })
    };
    if let Some(list) = list {
        options.extend(native_option("permitted_values", NativeOption::List(list)));
    }
    if let Some(reals) = properties.reals("Range") {
        if let Ok([lower, lower_mark, upper, upper_mark]) = <[f64; 4]>::try_from(reals.as_slice()) {
            for (name, excluded, bound, mark) in [
                ("minimum", "minimum_excluded", lower, lower_mark),
                ("maximum", "maximum_excluded", upper, upper_mark),
            ] {
                let bound = (mark != 0.0).then(|| number(value_type, bound)).flatten();
                if let Some(bound) = bound {
                    options.extend(native_option(name, bound));
                    if mark == EXCLUDED {
                        options.extend(native_flag(excluded));
                    }
                }
            }
        } else {
            options.extend(raw_list(RANGE_OPTION, value_type, &reals));
        }
    }
    options
}

fn canonical_real(value_type: ValueType, real: f64) -> Option<FiniteReal> {
    let (_, value) = value_type.literal(StoredValue::Real(real))?;
    match value {
        ParameterValue::Number(value) => Some(value),
        _ => None,
    }
}

fn raw_list(name: &str, value_type: ValueType, reals: &[f64]) -> Option<(CodecName, NativeOption)> {
    let items = reals
        .iter()
        .map(|&real| {
            number(value_type, real).or_else(|| {
                FiniteReal::new(real).map(|v| NativeOption::Real(Dimension::Literal(v)))
            })
        })
        .collect::<Option<Vec<_>>>();
    match items {
        Some(items) => native_option(name, NativeOption::List(items)),
        None => native_text(name, "non_finite"),
    }
}

/// The stored number `real` of a parameter of `value_type`.
fn number(value_type: ValueType, real: f64) -> Option<NativeOption> {
    let (_, value) = value_type.literal(StoredValue::Real(real))?;
    Some(match (value_type, value) {
        (ValueType::Length, ParameterValue::Number(value)) => {
            NativeOption::Length(Dimension::Literal(Length::new(value.get())?))
        }
        (ValueType::Angle, ParameterValue::Number(value)) => {
            NativeOption::Angle(Dimension::Literal(Angle::new(value.get())?))
        }
        (_, ParameterValue::Number(value)) => NativeOption::Real(Dimension::Literal(value)),
        (_, ParameterValue::Integer(value)) => NativeOption::Integer(Dimension::Literal(value)),
        _ => return None,
    })
}

#[cfg(test)]
mod tests;
