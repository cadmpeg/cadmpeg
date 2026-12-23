// SPDX-License-Identifier: Apache-2.0
//! The permitted values of a parameter (`catia.md` §7.3): its list and its
//! range, which no neutral record holds.

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::scalar::{Angle, Length};

use super::value::ValueType;
use super::{native_flag, native_option, text_value};
use crate::native::named_value::StoredValue;
use crate::native::properties::Properties;

/// The mark of a bound that the value cannot equal.
const EXCLUDED: f64 = 2.0;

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
    if let Some([lower, lower_mark, upper, upper_mark]) = properties
        .reals("Range")
        .and_then(|reals| <[f64; 4]>::try_from(reals).ok())
    {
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
    }
    options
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
