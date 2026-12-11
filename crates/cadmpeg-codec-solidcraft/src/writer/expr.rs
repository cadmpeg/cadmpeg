// SPDX-License-Identifier: Apache-2.0
//! Translation of neutral expressions to `SolidCraft` expressions.

use std::collections::BTreeMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::{Dimension, ParameterRef, RefTarget};
use cadmpeg_ir::design::expr::{
    AddOp, BinaryOp, Constant, Expression, ExpressionDialect, ExpressionToken, MulOp, Node, UnaryOp,
};
use cadmpeg_ir::design::ids::ParameterId;

pub(super) type Names = BTreeMap<ParameterId, String>;

fn refuse(reason: &str) -> CodecError {
    CodecError::NotImplemented(format!("SolidCraft expression {reason}"))
}

fn reference(reference: &ParameterRef, names: &Names) -> Result<String, CodecError> {
    if reference.through.is_some() {
        return Err(refuse("uses an occurrence path"));
    }
    let RefTarget::Parameter(id) = &reference.target else {
        return Err(refuse("refers outside the design"));
    };
    names
        .get(id)
        .cloned()
        .ok_or_else(|| refuse("refers to an unavailable parameter"))
}

pub(super) fn translate(
    expression: &Expression,
    names: &Names,
    original_names: &Names,
) -> Result<String, CodecError> {
    match expression {
        Expression::Neutral(neutral) => node(&neutral.0, names),
        Expression::Source {
            dialect: ExpressionDialect::Native(dialect),
            tokens,
            unplaced,
        } if dialect.as_str() == "solidcraft" && unplaced.is_empty() => {
            let mut out = String::new();
            for token in tokens {
                match token {
                    ExpressionToken::Text(text) => out.push_str(text),
                    ExpressionToken::Reference(value) => out.push_str(&reference(value, names)?),
                }
            }
            Ok(out)
        }
        Expression::Source {
            dialect: ExpressionDialect::Native(dialect),
            tokens,
            unplaced,
        } if dialect.as_str() == "solidcraft" => match (tokens.as_slice(), unplaced.as_slice()) {
            ([ExpressionToken::Text(text)], [target])
                if *text == reference(target, original_names)? =>
            {
                reference(target, names)
            }
            _ => Err(refuse("has unplaced references")),
        },
        Expression::Source { .. } => Err(refuse(
            "has an unsupported source dialect or unplaced references",
        )),
    }
}

fn node(value: &Node<ParameterRef>, names: &Names) -> Result<String, CodecError> {
    Ok(match value {
        Node::Number { value, unit } if unit.0.is_empty() => value.get().to_string(),
        Node::Number { value, unit } => format!(
            "{} {}",
            value.get(),
            super::single_unit(unit).ok_or_else(|| refuse("has an unsupported unit"))?
        ),
        Node::Constant(Constant::Pi) => "pi".into(),
        Node::Constant(Constant::E) => "exp(1)".into(),
        Node::Reference(value) => reference(value, names)?,
        Node::Unary {
            op: UnaryOp::Negate,
            operand,
        } => format!("-({})", node(operand, names)?),
        Node::Binary {
            op: BinaryOp::Power,
            left,
            right,
        } => format!("({}) ^ ({})", node(left, names)?, node(right, names)?),
        Node::Sum { first, rest } => {
            let mut result = node(first, names)?;
            for (op, term) in rest {
                let op = match op {
                    AddOp::Add => "+",
                    AddOp::Subtract => "-",
                };
                result = format!("({result}) {op} ({})", node(term, names)?);
            }
            result
        }
        Node::Product { first, rest } => {
            let mut result = node(first, names)?;
            for (op, term) in rest {
                let op = match op {
                    MulOp::Multiply => "*",
                    MulOp::Divide => "/",
                };
                result = format!("({result}) {op} ({})", node(term, names)?);
            }
            result
        }
        Node::Call { function, args } => {
            let args = args
                .iter()
                .map(|arg| node(arg, names))
                .collect::<Result<Vec<_>, _>>()?;
            format!("{}({})", function.name(), args.join(", "))
        }
        _ => return Err(refuse("uses an unsupported neutral operation")),
    })
}

pub(super) fn dimension<T: Copy>(
    value: Option<&Dimension<T>>,
    names: &Names,
    literal: impl Fn(T) -> f64,
    unit: &str,
) -> Result<String, CodecError> {
    match value {
        Some(Dimension::Literal(value)) => Ok(format!("{}{}", literal(*value), unit)),
        Some(Dimension::Parameter(id)) => names
            .get(id)
            .cloned()
            .ok_or_else(|| refuse("binds an unavailable parameter")),
        Some(Dimension::Negated(id)) => names
            .get(id)
            .map(|name| format!("-{name}"))
            .ok_or_else(|| refuse("binds an unavailable parameter")),
        None => Err(refuse("has a missing dimension")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::design::expr::{parse, Neutral};

    #[test]
    fn translates_arithmetic_and_calls() {
        let tree = parse::<ParameterRef>("max(2[mm] * 3, -4[mm])", &[], &[]).unwrap();
        let text = translate(
            &Expression::Neutral(Neutral(tree)),
            &Names::new(),
            &Names::new(),
        )
        .unwrap();
        assert_eq!(text, "max((2 mm) * (3), -(4 mm))");
    }

    #[test]
    fn renames_a_bare_source_reference() {
        let id: ParameterId = "test:lower:parameter#1".try_into().unwrap();
        let reference = ParameterRef {
            target: RefTarget::Parameter(id.clone()),
            through: None,
        };
        let expression = Expression::Source {
            dialect: ExpressionDialect::Native(
                cadmpeg_core::text::NonBlankString::new("solidcraft").unwrap(),
            ),
            tokens: vec![ExpressionToken::Text("D1".into())],
            unplaced: vec![reference],
        };
        let names = Names::from([(id.clone(), "D1_2".into())]);
        let original = Names::from([(id, "D1".into())]);
        assert_eq!(translate(&expression, &names, &original).unwrap(), "D1_2");
    }

    #[test]
    fn rejects_foreign_source() {
        let expression = Expression::Source {
            dialect: ExpressionDialect::Fusion,
            tokens: vec![ExpressionToken::Text("20 mm".into())],
            unplaced: Vec::new(),
        };
        assert!(matches!(
            translate(&expression, &Names::new(), &Names::new()),
            Err(CodecError::NotImplemented(_))
        ));
    }
}
