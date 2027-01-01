// SPDX-License-Identifier: Apache-2.0
//! The value of a parameter's equation, and its arithmetic.

use crate::design_read::parameters::ParameterValue;
use crate::equation::{self, Function, Tree};
use crate::history::literals::{parse_dimension_display_length, parse_parameter_literal};
use crate::sole::sole;
use cadmpeg_core::convert::{f64_from_i64, truncate_f64_to_i64, truncate_f64_to_u32};
use cadmpeg_core::decode::{DecodeContext, ResourceDimension};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::expr::{AddOp, MulOp};
use cadmpeg_ir::design::units::{Quantity, UnitSymbol};
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};
use std::borrow::Cow;

pub(super) enum Equation<'a> {
    Literal(ParameterValue),
    Tree(Tree<'a, Cow<'a, str>>),
    Unread,
}

impl<'a> Equation<'a> {
    pub(super) fn read(text: &'a str) -> Self {
        let text = text.trim_start();
        let text = text.strip_prefix('=').unwrap_or(text);
        if let Some(value) = parse_parameter_literal(text) {
            return Self::Literal(value);
        }
        equation::parse(equation::tokens(text).map(|token| Some(token?.1)))
            .map_or(Self::Unread, Self::Tree)
    }

    pub(super) fn value<'v>(
        &self,
        ctx: &DecodeContext<'_>,
        length_unit: Option<UnitSymbol>,
        read: impl Fn(&str) -> Option<&'v ParameterValue>,
    ) -> Result<Option<ParameterValue>, CodecError> {
        match self {
            Self::Literal(value) => Ok(Some(value.clone())),
            Self::Tree(tree) => {
                let outcome = ctx.run_part(|| match evaluate(ctx, tree, length_unit, &read) {
                    Ok(value) => Ok(Some(value)),
                    Err(Failure::NoValue) => Ok(None),
                    Err(Failure::Resource(error)) => Err(error),
                })?;
                match outcome {
                    // A tree past the recursion limit has no value; the limit is no fault of
                    // the other equations.
                    Err(CodecError::ResourceLimit(limit))
                        if limit.dimension == ResourceDimension::RecursionDepth =>
                    {
                        Ok(None)
                    }
                    outcome => outcome,
                }
            }
            Self::Unread => Ok(None),
        }
    }
}

enum Failure {
    NoValue,
    Resource(CodecError),
}

impl From<CodecError> for Failure {
    fn from(error: CodecError) -> Self {
        Self::Resource(error)
    }
}

fn evaluate<'v>(
    ctx: &DecodeContext<'_>,
    tree: &Tree<'_, Cow<'_, str>>,
    length_unit: Option<UnitSymbol>,
    read: &impl Fn(&str) -> Option<&'v ParameterValue>,
) -> Result<ParameterValue, Failure> {
    let _depth = ctx.enter_nested("evaluate SLDPRT parameter expression")?;
    let evaluate = |tree| evaluate(ctx, tree, length_unit, read);
    match tree {
        Tree::Name(name) => read(name).cloned(),
        Tree::Word(word) if word.eq_ignore_ascii_case("pi") => {
            FiniteReal::new(std::f64::consts::PI).map(ParameterValue::Real)
        }
        Tree::Word(word) => parse_parameter_literal(word).or_else(|| read(word).cloned()),
        Tree::Display(number) => parse_dimension_display_length(number).map(ParameterValue::Length),
        Tree::Negate(operand) => negate_parameter_value(&evaluate(operand)?),
        Tree::Sum(first, rest) => {
            let mut sum = evaluate(first)?;
            for (operator, operand) in rest {
                let subtract = *operator == AddOp::Subtract;
                sum = add_parameter_values(sum, evaluate(operand)?, subtract, length_unit)
                    .ok_or(Failure::NoValue)?;
            }
            Some(sum)
        }
        Tree::Product(first, rest) => {
            let mut product = evaluate(first)?;
            for (operator, operand) in rest {
                let divide = *operator == MulOp::Divide;
                product = multiply_parameter_values(product, evaluate(operand)?, divide)
                    .ok_or(Failure::NoValue)?;
            }
            Some(product)
        }
        Tree::Power(operands) => {
            let [base, exponent] = &**operands;
            exponentiate_parameter_value(&evaluate(base)?, &evaluate(exponent)?)
        }
        Tree::Comparison(operands, operator) => {
            let [left, right] = &**operands;
            compare_parameter_values(&evaluate(left)?, &evaluate(right)?, operator)
                .map(ParameterValue::Boolean)
        }
        Tree::Call(function, arguments) => function.apply(
            arguments
                .iter()
                .map(evaluate)
                .collect::<Result<Vec<_>, _>>()?,
        ),
    }
    .ok_or(Failure::NoValue)
}

fn negate_parameter_value(value: &ParameterValue) -> Option<ParameterValue> {
    Some(match value {
        ParameterValue::Length(value) => ParameterValue::Length(value.negated()),
        ParameterValue::Angle(value) => ParameterValue::Angle(value.negated()),
        ParameterValue::Real(value) => ParameterValue::Real(value.negated()),
        ParameterValue::Integer(value) => ParameterValue::Integer(value.checked_neg()?),
        ParameterValue::Boolean(_) | ParameterValue::String(_) => return None,
    })
}

/// The unit that a bare number adopts beside `quantity` in a `SolidWorks`
/// unit-blind equation (`docs/formats/sldprt.md` §5.13): the document's
/// `length_unit` for lengths, degrees for angles, and `None` otherwise.
pub(crate) fn blind_unit(
    quantity: Quantity,
    length_unit: Option<UnitSymbol>,
) -> Option<UnitSymbol> {
    match quantity {
        Quantity::LENGTH => length_unit,
        Quantity::ANGLE => Some(UnitSymbol::Deg),
        _ => None,
    }
}

fn blind_value(
    value: &ParameterValue,
    quantity: Quantity,
    length_unit: Option<UnitSymbol>,
) -> Option<f64> {
    let bare = real_parameter_value(value)?;
    let (scale, stated) = blind_unit(quantity, length_unit)?.canonical();
    (stated == quantity).then_some(bare * scale)
}

fn add_parameter_values(
    left: ParameterValue,
    right: ParameterValue,
    subtract: bool,
    length_unit: Option<UnitSymbol>,
) -> Option<ParameterValue> {
    let sign = if subtract { -1.0 } else { 1.0 };
    Some(match (left, right) {
        (ParameterValue::Length(left), ParameterValue::Length(right)) => {
            ParameterValue::Length(Length::new(left.get() + sign * right.get())?)
        }
        (ParameterValue::Length(left), right) => {
            let right = blind_value(&right, Quantity::LENGTH, length_unit)?;
            ParameterValue::Length(Length::new(left.get() + sign * right)?)
        }
        (left, ParameterValue::Length(right)) => {
            let left = blind_value(&left, Quantity::LENGTH, length_unit)?;
            ParameterValue::Length(Length::new(left + sign * right.get())?)
        }
        (ParameterValue::Angle(left), ParameterValue::Angle(right)) => {
            ParameterValue::Angle(Angle::new(left.get() + sign * right.get())?)
        }
        (ParameterValue::Angle(left), right) => {
            let right = blind_value(&right, Quantity::ANGLE, length_unit)?;
            ParameterValue::Angle(Angle::new(left.get() + sign * right)?)
        }
        (left, ParameterValue::Angle(right)) => {
            let left = blind_value(&left, Quantity::ANGLE, length_unit)?;
            ParameterValue::Angle(Angle::new(left + sign * right.get())?)
        }
        (ParameterValue::Integer(left), ParameterValue::Integer(right)) => {
            let right = if subtract {
                right.checked_neg()?
            } else {
                right
            };
            ParameterValue::Integer(left.checked_add(right)?)
        }
        (left, right) => ParameterValue::Real(FiniteReal::new(
            real_parameter_value(&left)? + sign * real_parameter_value(&right)?,
        )?),
    })
}

pub(super) fn compare_parameter_values(
    left: &ParameterValue,
    right: &ParameterValue,
    operator: &str,
) -> Option<bool> {
    if matches!(
        (left, right),
        (ParameterValue::Boolean(_), ParameterValue::Boolean(_))
    ) && !matches!(operator, "=" | "<>")
    {
        return None;
    }
    let ordering = match (left, right) {
        (ParameterValue::Length(left), ParameterValue::Length(right)) => left.partial_cmp(right)?,
        (ParameterValue::Angle(left), ParameterValue::Angle(right)) => left.partial_cmp(right)?,
        (ParameterValue::Real(left), ParameterValue::Real(right)) => left.partial_cmp(right)?,
        (ParameterValue::Integer(left), ParameterValue::Integer(right)) => left.cmp(right),
        (ParameterValue::Real(left), ParameterValue::Integer(right)) => {
            compare_integer_real(*right, left.get())?.reverse()
        }
        (ParameterValue::Integer(left), ParameterValue::Real(right)) => {
            compare_integer_real(*left, right.get())?
        }
        (ParameterValue::Boolean(left), ParameterValue::Boolean(right)) => left.cmp(right),
        (ParameterValue::String(left), ParameterValue::String(right)) => left.cmp(right),
        _ => return None,
    };
    Some(match operator {
        "=" => ordering.is_eq(),
        "<>" => !ordering.is_eq(),
        "<" => ordering.is_lt(),
        ">" => ordering.is_gt(),
        "<=" => !ordering.is_gt(),
        ">=" => !ordering.is_lt(),
        _ => return None,
    })
}

fn compare_integer_real(integer: i64, real: f64) -> Option<std::cmp::Ordering> {
    if real.is_nan() {
        return None;
    }
    let Some(truncated) = truncate_f64_to_i64(real) else {
        return Some(if real < 0.0 {
            std::cmp::Ordering::Greater
        } else {
            std::cmp::Ordering::Less
        });
    };
    match integer.cmp(&truncated) {
        std::cmp::Ordering::Equal => 0.0f64.partial_cmp(&real.fract()),
        ordering => Some(ordering),
    }
}

fn conditional_parameter_value(
    condition: &ParameterValue,
    when_true: ParameterValue,
    when_false: ParameterValue,
) -> Option<ParameterValue> {
    let ParameterValue::Boolean(condition) = condition else {
        return None;
    };
    match (&when_true, &when_false) {
        (ParameterValue::Length(_), ParameterValue::Length(_))
        | (ParameterValue::Angle(_), ParameterValue::Angle(_))
        | (ParameterValue::Real(_), ParameterValue::Real(_))
        | (ParameterValue::Integer(_), ParameterValue::Integer(_))
        | (ParameterValue::Boolean(_), ParameterValue::Boolean(_))
        | (ParameterValue::String(_), ParameterValue::String(_)) => {
            Some(if *condition { when_true } else { when_false })
        }
        (ParameterValue::Real(_), ParameterValue::Integer(_))
        | (ParameterValue::Integer(_), ParameterValue::Real(_)) => {
            Some(ParameterValue::Real(FiniteReal::new(
                real_parameter_value(if *condition { &when_true } else { &when_false })?,
            )?))
        }
        _ => None,
    }
}

fn multiply_parameter_values(
    left: ParameterValue,
    right: ParameterValue,
    divide: bool,
) -> Option<ParameterValue> {
    if divide && parameter_numeric_value(&right)? == 0.0 {
        return None;
    }
    match (left, right) {
        (ParameterValue::Length(left), ParameterValue::Length(right)) if divide => Some(
            ParameterValue::Real(FiniteReal::new(left.get() / right.get())?),
        ),
        (ParameterValue::Angle(left), ParameterValue::Angle(right)) if divide => Some(
            ParameterValue::Real(FiniteReal::new(left.get() / right.get())?),
        ),
        (ParameterValue::Length(left), right) => {
            Some(ParameterValue::Length(Length::new(if divide {
                left.get() / real_parameter_value(&right)?
            } else {
                left.get() * real_parameter_value(&right)?
            })?))
        }
        (ParameterValue::Angle(left), right) => {
            Some(ParameterValue::Angle(Angle::new(if divide {
                left.get() / real_parameter_value(&right)?
            } else {
                left.get() * real_parameter_value(&right)?
            })?))
        }
        (left, ParameterValue::Length(right)) if !divide => Some(ParameterValue::Length(
            Length::new(real_parameter_value(&left)? * right.get())?,
        )),
        (left, ParameterValue::Angle(right)) if !divide => Some(ParameterValue::Angle(Angle::new(
            real_parameter_value(&left)? * right.get(),
        )?)),
        (ParameterValue::Integer(left), ParameterValue::Integer(right)) if !divide => {
            Some(ParameterValue::Integer(left.checked_mul(right)?))
        }
        (left, right) => Some(ParameterValue::Real(FiniteReal::new(if divide {
            real_parameter_value(&left)? / real_parameter_value(&right)?
        } else {
            real_parameter_value(&left)? * real_parameter_value(&right)?
        })?)),
    }
}

pub(super) fn exponentiate_parameter_value(
    base: &ParameterValue,
    exponent: &ParameterValue,
) -> Option<ParameterValue> {
    if let (ParameterValue::Integer(base), ParameterValue::Integer(exponent)) = (base, exponent) {
        if let Ok(exponent) = u32::try_from(*exponent) {
            return base.checked_pow(exponent).map(ParameterValue::Integer);
        }
        if *exponent >= 0 {
            return match base {
                0 => Some(ParameterValue::Integer(0)),
                1 => Some(ParameterValue::Integer(1)),
                -1 => Some(ParameterValue::Integer(if (*exponent & 1) == 0 {
                    1
                } else {
                    -1
                })),
                _ => None,
            };
        }
        return Some(ParameterValue::Real(FiniteReal::new(integer_power_real(
            *base, *exponent,
        )?)?));
    }

    let exponent = real_parameter_value(exponent)?;
    Some(match base {
        ParameterValue::Length(value) if exponent == 1.0 => ParameterValue::Length(*value),
        ParameterValue::Angle(value) if exponent == 1.0 => ParameterValue::Angle(*value),
        ParameterValue::Length(_) | ParameterValue::Angle(_) if exponent == 0.0 => {
            ParameterValue::Real(FiniteReal::ONE)
        }
        ParameterValue::Real(base) => {
            ParameterValue::Real(FiniteReal::new(base.get().powf(exponent))?)
        }
        ParameterValue::Integer(base) => {
            let integer_exponent = if exponent.fract() == 0.0 {
                truncate_f64_to_u32(exponent)
            } else {
                None
            };
            if let Some(power) = integer_exponent {
                ParameterValue::Integer(base.checked_pow(power)?)
            } else {
                ParameterValue::Real(FiniteReal::new(exact_integer_f64(*base)?.powf(exponent))?)
            }
        }
        ParameterValue::Length(_)
        | ParameterValue::Angle(_)
        | ParameterValue::Boolean(_)
        | ParameterValue::String(_) => {
            return None;
        }
    })
}

fn integer_power_real(base: i64, exponent: i64) -> Option<f64> {
    let mut exponent = exponent.unsigned_abs();
    let mut factor = exact_integer_f64(base)?;
    let mut value = 1.0;
    while exponent != 0 {
        if exponent & 1 != 0 {
            value *= factor;
        }
        exponent = exponent.checked_shr(1)?;
        factor *= factor;
    }
    Some(value.recip())
}

impl Function {
    pub(super) fn apply(self, arguments: Vec<ParameterValue>) -> Option<ParameterValue> {
        if let Self::Iif = self {
            let [condition, when_true, when_false]: [ParameterValue; 3] =
                arguments.try_into().ok()?;
            return conditional_parameter_value(&condition, when_true, when_false);
        }
        let arguments = arguments.as_slice();
        let unary = || sole(arguments);
        let angle = || {
            let ParameterValue::Angle(value) = unary()? else {
                return None;
            };
            Some(value.get())
        };
        Some(match self {
            Self::Iif => return None,
            Self::Abs => match unary()? {
                ParameterValue::Length(value) => ParameterValue::Length(value.abs()),
                ParameterValue::Angle(value) => ParameterValue::Angle(value.abs()),
                ParameterValue::Real(value) => ParameterValue::Real(value.abs()),
                ParameterValue::Integer(value) => ParameterValue::Integer(value.checked_abs()?),
                ParameterValue::Boolean(_) | ParameterValue::String(_) => return None,
            },
            Self::Sin => ParameterValue::Real(FiniteReal::new(angle()?.sin())?),
            Self::Cos => ParameterValue::Real(FiniteReal::new(angle()?.cos())?),
            Self::Tan => ParameterValue::Real(FiniteReal::new(angle()?.tan())?),
            Self::Sec => ParameterValue::Real(FiniteReal::new(angle()?.cos().recip())?),
            Self::Cosec => ParameterValue::Real(FiniteReal::new(angle()?.sin().recip())?),
            Self::Cotan => ParameterValue::Real(FiniteReal::new(angle()?.tan().recip())?),
            Self::Arcsin => {
                ParameterValue::Angle(Angle::new(real_parameter_value(unary()?)?.asin())?)
            }
            Self::Arccos => {
                ParameterValue::Angle(Angle::new(real_parameter_value(unary()?)?.acos())?)
            }
            Self::Atn => ParameterValue::Angle(Angle::new(real_parameter_value(unary()?)?.atan())?),
            Self::Arcsec => {
                ParameterValue::Angle(Angle::new(real_parameter_value(unary()?)?.recip().acos())?)
            }
            Self::Arccosec => {
                ParameterValue::Angle(Angle::new(real_parameter_value(unary()?)?.recip().asin())?)
            }
            Self::Arccotan => {
                ParameterValue::Angle(Angle::new(real_parameter_value(unary()?)?.recip().atan())?)
            }
            Self::Exp => {
                ParameterValue::Real(FiniteReal::new(real_parameter_value(unary()?)?.exp())?)
            }
            Self::Log => {
                ParameterValue::Real(FiniteReal::new(real_parameter_value(unary()?)?.ln())?)
            }
            Self::Sqr => {
                ParameterValue::Real(FiniteReal::new(real_parameter_value(unary()?)?.sqrt())?)
            }
            Self::Int => match unary()? {
                ParameterValue::Integer(value) => ParameterValue::Integer(*value),
                ParameterValue::Real(value) => {
                    let value = value.get().trunc();
                    ParameterValue::Integer(truncate_f64_to_i64(value)?)
                }
                ParameterValue::Length(_)
                | ParameterValue::Angle(_)
                | ParameterValue::Boolean(_)
                | ParameterValue::String(_) => {
                    return None;
                }
            },
            Self::Sgn => {
                let value = parameter_numeric_value(unary()?)?;
                ParameterValue::Integer(match value.partial_cmp(&0.0)? {
                    std::cmp::Ordering::Less => -1,
                    std::cmp::Ordering::Equal => 0,
                    std::cmp::Ordering::Greater => 1,
                })
            }
        })
    }
}

fn real_parameter_value(value: &ParameterValue) -> Option<f64> {
    match value {
        ParameterValue::Real(value) => Some(value.get()),
        ParameterValue::Integer(value) => exact_integer_f64(*value),
        _ => None,
    }
}

fn parameter_numeric_value(value: &ParameterValue) -> Option<f64> {
    match value {
        ParameterValue::Length(value) => Some(value.get()),
        ParameterValue::Angle(value) => Some(value.get()),
        ParameterValue::Real(value) => Some(value.get()),
        ParameterValue::Integer(value) => exact_integer_f64(*value),
        ParameterValue::Boolean(_) | ParameterValue::String(_) => None,
    }
}

pub(crate) fn exact_integer_f64(value: i64) -> Option<f64> {
    f64_from_i64(value)
}

#[cfg(test)]
mod tests {
    use super::{add_parameter_values, exponentiate_parameter_value, multiply_parameter_values};
    use crate::design_read::parameters::ParameterValue;
    use crate::equation::Function;
    use cadmpeg_ir::design::units::UnitSymbol;
    use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};

    #[test]
    fn real_arithmetic_rejects_non_finite_results_at_construction() {
        let largest = ParameterValue::Real(FiniteReal::new(f64::MAX).unwrap());
        let two = ParameterValue::Integer(2);
        assert!(add_parameter_values(largest.clone(), largest.clone(), false, None).is_none());
        assert!(multiply_parameter_values(largest.clone(), two.clone(), false).is_none());
        assert!(exponentiate_parameter_value(&largest, &two).is_none());
        assert!(Function::Exp.apply(vec![largest]).is_none());
        let negative = ParameterValue::Real(FiniteReal::new(-1.0).unwrap());
        assert!(Function::Log.apply(vec![negative.clone()]).is_none());
        assert!(Function::Sqr.apply(vec![negative]).is_none());
    }

    #[test]
    fn length_plus_bare_number_uses_document_length_unit() {
        let ten = ParameterValue::Length(Length::new(10.0).unwrap());
        let two = ParameterValue::Integer(2);
        assert_eq!(
            add_parameter_values(ten.clone(), two.clone(), false, Some(UnitSymbol::Mm)),
            Some(ParameterValue::Length(Length::new(12.0).unwrap()))
        );
        assert_eq!(
            add_parameter_values(ten.clone(), two.clone(), false, Some(UnitSymbol::In)),
            Some(ParameterValue::Length(Length::new(60.8).unwrap()))
        );
        assert_eq!(
            add_parameter_values(two.clone(), ten.clone(), false, Some(UnitSymbol::In)),
            Some(ParameterValue::Length(Length::new(60.8).unwrap()))
        );
        assert_eq!(add_parameter_values(ten, two, false, None), None);
    }

    #[test]
    fn an_angle_plus_a_bare_number_adds_degrees() {
        let right_angle = ParameterValue::Angle(Angle::new(std::f64::consts::FRAC_PI_2).unwrap());
        let ninety = ParameterValue::Integer(90);
        for unit in [None, Some(UnitSymbol::In)] {
            let Some(ParameterValue::Angle(sum)) =
                add_parameter_values(right_angle.clone(), ninety.clone(), false, unit)
            else {
                panic!("an angle and a bare number make an angle");
            };
            assert!((sum.get() - std::f64::consts::PI).abs() < 1.0e-12);
        }
    }

    #[test]
    fn a_formula_past_the_recursion_limit_has_no_value_and_costs_no_other() {
        let mut policy = cadmpeg_core::decode::DecodePolicy::desktop();
        policy.limits.max_recursion_depth = 2;
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _root) =
            cadmpeg_core::decode::DecodeContext::from_root_bytes(&[0], &arena, &policy)
                .expect("context");
        let deep = super::Equation::read("=- - - - 1").value(&ctx, None, |_| None);
        assert_eq!(deep.expect("no refusal"), None);
        let plain = super::Equation::read("=1 + 1").value(&ctx, None, |_| None);
        assert!(plain.expect("the session goes on").is_some());
    }
}
