// SPDX-License-Identifier: Apache-2.0
//! Translation of neutral expressions to `SolidCraft` expressions.

use std::collections::BTreeMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::{Dimension, ParameterRef, RefTarget};
use cadmpeg_ir::design::expr::{
    AddOp, BinaryOp, Constant, Expression, ExpressionToken, MulOp, Node, UnaryOp, WriterExpression,
};
use cadmpeg_ir::design::expr_eval::{evaluate, Value};
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::units::{Quantity, UnitSymbol};

use crate::history::is_full_turn;

pub(super) type Names = BTreeMap<ParameterId, String>;

pub(super) struct Rendered {
    pub text: String,
    pub flattened_measure: bool,
}

pub(super) fn literal(value: &Value, declared: Option<UnitSymbol>) -> Option<String> {
    let Value::Number { value, quantity } = value else {
        return None;
    };
    let unit = match (declared, *quantity) {
        (Some(unit), q) if unit.canonical().1 == q => unit,
        (None, Quantity::LENGTH) => UnitSymbol::Mm,
        (None, Quantity::ANGLE) => UnitSymbol::Rad,
        (None, Quantity::REAL) => return Some(value.get().to_string()),
        _ => return None,
    };
    let magnitude = value.get() / unit.canonical().0;
    (magnitude.is_finite() && (magnitude != 0.0 || value.get() == 0.0))
        .then(|| format!("{magnitude} {}", unit.name()))
}

struct Renderer<'a> {
    names: &'a Names,
    allow_measure: bool,
    flattened_measure: bool,
}

pub(super) fn translate(
    expression: &Expression,
    names: &Names,
    original_names: &Names,
    allow_measure: bool,
) -> Result<Rendered, String> {
    let mut renderer = Renderer {
        names,
        allow_measure,
        flattened_measure: false,
    };
    let text = match expression.for_design_writer(crate::dialect::FORMAT) {
        WriterExpression::Neutral(root) => renderer.node(root)?,
        WriterExpression::Own {
            tokens,
            unplaced: [],
        } => {
            let mut out = String::new();
            for token in tokens {
                match token {
                    ExpressionToken::Text(text) => out.push_str(text),
                    ExpressionToken::Reference(value) => out.push_str(renderer.reference(value)?),
                }
            }
            if out.trim().is_empty() {
                return Err("empty expression".into());
            }
            out
        }
        WriterExpression::Own {
            tokens: [ExpressionToken::Text(text)],
            unplaced: [target],
        } if matches!(&target.target, RefTarget::Parameter(id) if original_names.get(id) == Some(text)) => {
            renderer.reference(target)?.to_owned()
        }
        WriterExpression::Own { .. } => return Err("unplaced references".into()),
        WriterExpression::Opaque => return Err("opaque expression".into()),
    };
    Ok(Rendered {
        text,
        flattened_measure: renderer.flattened_measure,
    })
}

impl<'a> Renderer<'a> {
    fn reference(&self, reference: &ParameterRef) -> Result<&'a str, String> {
        if reference.through.is_some() {
            return Err("occurrence path".into());
        }
        let RefTarget::Parameter(id) = &reference.target else {
            return Err("external reference".into());
        };
        self.names
            .get(id)
            .map(String::as_str)
            .ok_or_else(|| format!("reads unavailable parameter {id}"))
    }

    fn operand(&mut self, node: &Node<ParameterRef>, product: bool) -> Result<String, String> {
        let text = self.node(node)?;
        if matches!(node, Node::Sum { .. }) || (product && matches!(node, Node::Product { .. })) {
            Ok(format!("({text})"))
        } else {
            Ok(text)
        }
    }

    fn node(&mut self, node: &Node<ParameterRef>) -> Result<String, String> {
        Ok(match node {
            Node::Number { value, unit } if unit.0.is_empty() => value.get().to_string(),
            Node::Number { value, unit } => match super::single_unit(unit) {
                Some(unit) => format!("{} {}", value.get(), unit.name()),
                None => canonical_literal(node)?,
            },
            Node::Measure(_) if self.allow_measure => {
                self.flattened_measure = true;
                canonical_literal(node)?
            }
            Node::Constant(Constant::Pi) => "pi".into(),
            Node::Constant(Constant::E) => "exp(1)".into(),
            Node::Reference(value) => self.reference(value)?.to_owned(),
            Node::Unary {
                op: UnaryOp::Negate,
                operand,
            } => format!("-({})", self.node(operand)?),
            Node::Binary {
                op: BinaryOp::Power,
                left,
                right,
            } => {
                format!("({}) ^ ({})", self.node(left)?, self.node(right)?)
            }
            Node::Sum { first, rest } => {
                let mut result = self.node(first)?;
                for (op, term) in rest {
                    result.push_str(match op {
                        AddOp::Add => " + ",
                        AddOp::Subtract => " - ",
                    });
                    result.push_str(&self.operand(term, false)?);
                }
                result
            }
            Node::Product { first, rest } => {
                let mut result = self.operand(first, true)?;
                for (op, term) in rest {
                    result.push_str(match op {
                        MulOp::Multiply => " * ",
                        MulOp::Divide => " / ",
                    });
                    result.push_str(&self.operand(term, true)?);
                }
                result
            }
            Node::Call { function, args } => {
                let args = args
                    .iter()
                    .map(|arg| self.node(arg))
                    .collect::<Result<Vec<_>, _>>()?;
                format!("{}({})", function.name(), args.join("; "))
            }
            _ => return Err("unsupported neutral operation".into()),
        })
    }
}

fn canonical_literal(node: &Node<ParameterRef>) -> Result<String, String> {
    evaluate(node, &mut |_| None)
        .ok()
        .and_then(|value| literal(&value, None))
        .ok_or_else(|| "no representable literal".into())
}

// Degrees. SolidCraft rejects zero angular spans up to this limit.
const MIN_SPAN_DEG: f64 = 1.0e-9;
// Degrees. SolidCraft divides a full turn by the count instead of count minus one.
// Tighter than history::FULL_TURN_ROUNDING (1e-9 rad) so bound angles near TAU stay parameterized; literal and bound spans match in sketch and body patterns.
const FULL_TURN_BAND_DEG: f64 = 1.0e-9;
// SolidCraft rejects a pattern step from this length on.
const STEP_BOUND_MM: f64 = 1.0e9;

/// The degrees of `angle`, in radians, over which a circular pattern spreads
/// its copies: 360 or -360 for a full turn. `None` for no turn and for more
/// than one. `SolidCraft` evaluates a bound angle itself, so a full turn that is
/// only near is not made exact here.
pub(super) fn turn_degrees(angle: f64) -> Option<f64> {
    let degrees = angle.to_degrees();
    if cadmpeg_ir::scalar::is_full_turn(angle, FULL_TURN_BAND_DEG.to_radians()) {
        return Some(360.0_f64.copysign(degrees));
    }
    (degrees.abs() > MIN_SPAN_DEG && degrees.abs() < 360.0).then_some(degrees)
}

/// Whether a linear pattern of `count` copies `step` millimetres apart, or
/// over `step`, puts its copies on places of their own.
pub(super) fn parts_copies(count: Option<u32>, step: f64) -> bool {
    (step != 0.0 || count == Some(1)) && step.abs() < STEP_BOUND_MM
}

/// The extent of a linear pattern of `value` millimetres, written along the
/// direction in which it is positive: the caller turns its direction where
/// `value` is negative.
pub(super) fn positive_extent(value: f64, parameter: Option<String>) -> String {
    match parameter {
        Some(text) if value < 0.0 => format!("-({text})"),
        Some(text) => text,
        None => format!("{} mm", value.abs()),
    }
}

/// The total angle, in radians, that the record of a circular pattern states
/// for `count` copies `pitch` apart, and its expression where a parameter gives
/// the count or the pitch. Each comes as its value and its expression.
///
/// `SolidCraft` divides a full turn by the count and any other angle by the
/// count minus one. So `None` is a pitch that puts the last copy on the seed,
/// which no record states, and literal copies that close the circle state a
/// full turn.
pub(super) fn pitch_total(
    count: (u32, Option<&str>),
    pitch: (f64, Option<String>),
) -> Option<(f64, Option<String>)> {
    let last = pitch.0 * f64::from(count.0.checked_sub(1)?);
    if is_full_turn(last) {
        return None;
    }
    if count.1.is_none() && pitch.1.is_none() {
        let turn = last + pitch.0;
        return Some((if is_full_turn(turn) { turn } else { last }, None));
    }
    let step = pitch.1.unwrap_or_else(|| format!("{} rad", pitch.0));
    let count = count.1.map_or_else(|| count.0.to_string(), str::to_owned);
    Some((last, Some(format!("({step}) * ({count} - 1)"))))
}

pub(super) fn dimension<T: Copy>(
    value: Option<&Dimension<T>>,
    names: &Names,
    literal: impl Fn(T) -> f64,
    unit: &str,
) -> Result<String, CodecError> {
    match value {
        Some(Dimension::Literal(value)) => Ok(format!("{}{}", literal(*value), unit)),
        Some(Dimension::Parameter(id) | Dimension::Negated(id)) => {
            let name = names.get(id).ok_or_else(|| {
                CodecError::NotImplemented(format!(
                    "SolidCraft dimension binds unavailable parameter {id}"
                ))
            })?;
            Ok(if matches!(value, Some(Dimension::Negated(_))) {
                format!("-{name}")
            } else {
                name.clone()
            })
        }
        None => Err(CodecError::NotImplemented(
            "SolidCraft expression has a missing dimension".into(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::rounded_turn;
    use cadmpeg_core::text::NonBlankString;
    use cadmpeg_ir::design::expr::{parse, ExpressionDialect, Neutral};
    use std::f64::consts::TAU;

    #[test]
    fn a_literal_near_a_full_turn_is_one_and_a_bound_angle_there_is_not() {
        let near = TAU - 2.0e-10;
        assert_eq!(turn_degrees(rounded_turn(near)), Some(360.0));
        assert_eq!(turn_degrees(rounded_turn(-near)), Some(-360.0));
        assert!(turn_degrees(near).unwrap() < 360.0);
        assert_eq!(turn_degrees(rounded_turn(7.0)), None);
    }

    #[test]
    fn a_pitch_becomes_the_total_that_the_record_divides() {
        use std::f64::consts::FRAC_PI_2;
        // Three steps to the last of four copies, of which a fourth would
        // close the circle.
        assert_eq!(pitch_total((4, None), (FRAC_PI_2, None)), Some((TAU, None)));
        assert_eq!(pitch_total((3, None), (0.5, None)), Some((1.0, None)));
        // The last of five copies stands on the seed.
        assert_eq!(pitch_total((5, None), (FRAC_PI_2, None)), None);
        assert_eq!(pitch_total((0, None), (0.5, None)), None);
        assert_eq!(
            pitch_total((3, Some("n")), (0.5, None)),
            Some((1.0, Some("(0.5 rad) * (n - 1)".to_owned())))
        );
        assert_eq!(
            pitch_total((3, None), (0.5, Some("-step".to_owned()))),
            Some((1.0, Some("(-step) * (3 - 1)".to_owned())))
        );
    }

    fn render(text: &str) -> Result<String, String> {
        let tree = parse::<ParameterRef>(text, &[], &[]).unwrap();
        translate(
            &Expression::Neutral(Neutral(tree)),
            &Names::new(),
            &Names::new(),
            false,
        )
        .map(|rendered| rendered.text)
    }

    #[test]
    fn translates_arithmetic_and_calls() {
        assert_eq!(
            render("max(2[mm] * 3, -4[mm])").unwrap(),
            "max(2 mm * 3; -(4 mm))"
        );
        assert_eq!(render("2 * 3 + 5").unwrap(), "2 * 3 + 5");
        assert_eq!(render("1 - (2 + 3)").unwrap(), "1 - (2 + 3)");
        assert_eq!(render("(1 + 2) / (3 * 4)").unwrap(), "(1 + 2) / (3 * 4)");
        assert_eq!(render("-2^2").unwrap(), "-((2) ^ (2))");
        assert_eq!(render("2[yd]").unwrap(), "1828.8 mm");
        assert_eq!(render("2[mi]").unwrap(), "3218688 mm");
        assert_eq!(
            render("1[rev]").unwrap(),
            format!("{} rad", std::f64::consts::TAU)
        );
        assert_eq!(render("2[cm*mm/m]").unwrap(), "0.02 mm");
        assert!(render("3[kg]").is_err());
    }

    #[test]
    fn renames_a_bare_source_reference() {
        let id: ParameterId = "test:lower:parameter#1".try_into().unwrap();
        let reference = ParameterRef::new(RefTarget::Parameter(id.clone()));
        let expression = Expression::Source {
            dialect: ExpressionDialect::Native(NonBlankString::new("solidcraft").unwrap()),
            tokens: vec![ExpressionToken::Text("D1".into())],
            unplaced: vec![reference],
        };
        let names = Names::from([(id.clone(), "D1_2".into())]);
        let original = Names::from([(id, "D1".into())]);
        assert_eq!(
            translate(&expression, &names, &original, false)
                .unwrap()
                .text,
            "D1_2"
        );
    }

    #[test]
    fn own_tokens_follow_target_names_but_unplaced_dependencies_do_not() {
        let id: ParameterId = "test:lower:parameter#1".try_into().unwrap();
        let reference = ParameterRef::new(RefTarget::Parameter(id.clone()));
        let original = Names::from([(id.clone(), "width".into())]);
        let names = Names::from([(id, "width_2".into())]);
        let source = |tokens, unplaced| Expression::Source {
            dialect: ExpressionDialect::Native(NonBlankString::new("solidcraft").unwrap()),
            tokens,
            unplaced,
        };
        let placed = source(
            vec![
                ExpressionToken::Text("=2 * ".into()),
                ExpressionToken::Reference(reference.clone()),
            ],
            Vec::new(),
        );
        let result = translate(&placed, &names, &original, false).unwrap();
        assert_eq!(result.text, "=2 * width_2");
        let unplaced = source(
            vec![ExpressionToken::Text("2 * width".into())],
            vec![reference],
        );
        assert!(translate(&unplaced, &names, &original, false).is_err());
    }

    #[test]
    fn foreign_tokens_and_names_are_not_a_formula() {
        let id: ParameterId = "test:lower:parameter#1".try_into().unwrap();
        let names = Names::from([(id.clone(), "w".into())]);
        let reference = ParameterRef::new(RefTarget::Parameter(id));
        for token in [
            ExpressionToken::Text("w".into()),
            ExpressionToken::Reference(reference),
        ] {
            let expression = Expression::Source {
                dialect: ExpressionDialect::Native(NonBlankString::new("other").unwrap()),
                tokens: vec![token],
                unplaced: Vec::new(),
            };
            assert!(matches!(
                expression.for_design_writer("solidcraft"),
                WriterExpression::Opaque
            ));
            assert!(translate(&expression, &names, &names, false).is_err());
        }
    }
}
