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
            dialect: ExpressionDialect::Fusion,
            tokens,
            unplaced,
        } if unplaced.is_empty() => fusion(tokens, names, original_names),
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

#[derive(Debug, PartialEq)]
enum FusionToken {
    Number(String),
    Word(String),
    Reference(String),
    Symbol(char),
}

enum FusionExpr {
    Atom(String),
    Negate(Box<Self>),
    Binary(char, Box<Self>, Box<Self>),
    Group(Box<Self>),
    Call(String, Vec<Self>),
}

impl FusionExpr {
    fn render(&self) -> String {
        match self {
            Self::Atom(value) => value.clone(),
            Self::Negate(value) => format!("-({})", value.render()),
            Self::Binary(op, left, right) => {
                format!("({}) {op} ({})", left.render(), right.render())
            }
            Self::Group(value) => format!("({})", value.render()),
            Self::Call(name, args) => format!(
                "{name}({})",
                args.iter().map(Self::render).collect::<Vec<_>>().join(", ")
            ),
        }
    }
}

fn is_function(word: &str) -> bool {
    matches!(
        word,
        "abs"
            | "sqrt"
            | "sin"
            | "cos"
            | "tan"
            | "asin"
            | "acos"
            | "atan"
            | "min"
            | "max"
            | "floor"
            | "ceil"
            | "round"
    )
}

fn is_unit(word: &str) -> bool {
    matches!(word, "mm" | "cm" | "m" | "in" | "ft" | "deg" | "rad")
}

/// `true` while the open parenthesis is a function-call argument list.
#[derive(Clone, Copy)]
enum Paren {
    Call,
    Group,
}

fn fusion(
    tokens: &[ExpressionToken<ParameterRef>],
    names: &Names,
    original_names: &Names,
) -> Result<String, CodecError> {
    let mut lexed = Vec::new();
    let mut depth = Vec::new();
    let mut pending_call = false;
    for token in tokens {
        match token {
            ExpressionToken::Reference(value) => {
                pending_call = false;
                lexed.push(FusionToken::Reference(reference(value, names)?));
            }
            ExpressionToken::Text(text) => {
                lex_fusion_text(text, &mut lexed, &mut depth, &mut pending_call)?;
            }
        }
    }
    let mut parser = FusionParser {
        tokens: &lexed,
        pos: 0,
        names,
        original_names,
    };
    let result = parser.sum()?;
    if parser.pos != lexed.len() {
        return Err(refuse("has trailing tokens"));
    }
    Ok(result.render())
}

fn lex_fusion_text(
    text: &str,
    lexed: &mut Vec<FusionToken>,
    depth: &mut Vec<Paren>,
    pending_call: &mut bool,
) -> Result<(), CodecError> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let start = i;
        match bytes[i] {
            b' ' | b'\t' | b'\r' | b'\n' => i += 1,
            b'0'..=b'9' | b'.' => {
                let mut number = String::new();
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    number.push(char::from(bytes[i]));
                    i += 1;
                }
                if i < bytes.len() && bytes[i] == b'.' {
                    number.push('.');
                    i += 1;
                    while i < bytes.len() && bytes[i].is_ascii_digit() {
                        number.push(char::from(bytes[i]));
                        i += 1;
                    }
                } else if !number.is_empty()
                    && i + 1 < bytes.len()
                    && bytes[i] == b','
                    && bytes[i + 1].is_ascii_digit()
                {
                    if matches!(depth.last(), Some(Paren::Call)) {
                        return Err(refuse("has an ambiguous decimal comma"));
                    }
                    number.push('.');
                    i += 1;
                    while i < bytes.len() && bytes[i].is_ascii_digit() {
                        number.push(char::from(bytes[i]));
                        i += 1;
                    }
                }
                if i < bytes.len() && matches!(bytes[i], b'e' | b'E') {
                    number.push(char::from(bytes[i]));
                    i += 1;
                    if i < bytes.len() && matches!(bytes[i], b'+' | b'-') {
                        number.push(char::from(bytes[i]));
                        i += 1;
                    }
                    let exponent = i;
                    while i < bytes.len() && bytes[i].is_ascii_digit() {
                        number.push(char::from(bytes[i]));
                        i += 1;
                    }
                    if i == exponent {
                        return Err(refuse("has an invalid number"));
                    }
                }
                if !number.parse::<f64>().is_ok_and(f64::is_finite) {
                    return Err(refuse("has an invalid number"));
                }
                *pending_call = false;
                lexed.push(FusionToken::Number(number));
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                i += 1;
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                let word = text[start..i].to_owned();
                *pending_call = is_function(&word);
                lexed.push(FusionToken::Word(word));
            }
            b'+' | b'-' | b'*' | b'/' | b'^' | b'(' | b')' | b',' => {
                let symbol = char::from(bytes[i]);
                match symbol {
                    '(' => {
                        depth.push(if *pending_call {
                            Paren::Call
                        } else {
                            Paren::Group
                        });
                        *pending_call = false;
                    }
                    ')' => {
                        depth.pop();
                        *pending_call = false;
                    }
                    _ => *pending_call = false,
                }
                lexed.push(FusionToken::Symbol(symbol));
                i += 1;
            }
            _ => return Err(refuse("has an invalid token")),
        }
    }
    Ok(())
}

struct FusionParser<'a> {
    tokens: &'a [FusionToken],
    pos: usize,
    names: &'a Names,
    original_names: &'a Names,
}

impl FusionParser<'_> {
    fn symbol(&mut self, symbol: char) -> bool {
        if self.tokens.get(self.pos) == Some(&FusionToken::Symbol(symbol)) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn sum(&mut self) -> Result<FusionExpr, CodecError> {
        let mut left = self.product()?;
        loop {
            let op = if self.symbol('+') {
                '+'
            } else if self.symbol('-') {
                '-'
            } else {
                break;
            };
            left = FusionExpr::Binary(op, Box::new(left), Box::new(self.product()?));
        }
        Ok(left)
    }

    fn product(&mut self) -> Result<FusionExpr, CodecError> {
        let mut left = self.unary()?;
        loop {
            let op = if self.symbol('*') {
                '*'
            } else if self.symbol('/') {
                '/'
            } else if matches!(
                self.tokens.get(self.pos),
                Some(
                    FusionToken::Reference(_)
                        | FusionToken::Number(_)
                        | FusionToken::Word(_)
                        | FusionToken::Symbol('(')
                )
            ) {
                '*'
            } else {
                break;
            };
            left = FusionExpr::Binary(op, Box::new(left), Box::new(self.unary()?));
        }
        Ok(left)
    }

    fn unary(&mut self) -> Result<FusionExpr, CodecError> {
        if self.symbol('-') {
            Ok(FusionExpr::Negate(Box::new(self.unary()?)))
        } else if self.symbol('+') {
            self.unary()
        } else {
            self.power()
        }
    }

    fn power(&mut self) -> Result<FusionExpr, CodecError> {
        let left = self.primary()?;
        if self.symbol('^') {
            Ok(FusionExpr::Binary(
                '^',
                Box::new(left),
                Box::new(self.unary()?),
            ))
        } else {
            Ok(left)
        }
    }

    fn primary(&mut self) -> Result<FusionExpr, CodecError> {
        let token = self
            .tokens
            .get(self.pos)
            .ok_or_else(|| refuse("has a missing operand"))?;
        self.pos += 1;
        match token {
            FusionToken::Number(number) => {
                let mut result = number.clone();
                if let Some(FusionToken::Word(unit)) = self.tokens.get(self.pos) {
                    if is_unit(unit) {
                        result.push(' ');
                        result.push_str(unit);
                        self.pos += 1;
                    }
                }
                Ok(FusionExpr::Atom(result))
            }
            FusionToken::Reference(name) => Ok(FusionExpr::Atom(name.clone())),
            FusionToken::Word(word) if word == "PI" || word == "pi" => {
                Ok(FusionExpr::Atom("pi".into()))
            }
            FusionToken::Word(word) if is_function(word) => {
                if !self.symbol('(') {
                    return Err(refuse("has an invalid function call"));
                }
                let mut args = vec![self.sum()?];
                while self.symbol(',') {
                    args.push(self.sum()?);
                }
                if !self.symbol(')') {
                    return Err(refuse("has an unclosed function call"));
                }
                let valid_arity = if matches!(word.as_str(), "min" | "max") {
                    !args.is_empty()
                } else {
                    args.len() == 1
                };
                if !valid_arity {
                    return Err(refuse("has an invalid function arity"));
                }
                Ok(FusionExpr::Call(word.clone(), args))
            }
            FusionToken::Symbol('(') => {
                let value = self.sum()?;
                if !self.symbol(')') {
                    return Err(refuse("has an unclosed parenthesis"));
                }
                Ok(FusionExpr::Group(Box::new(value)))
            }
            FusionToken::Word(word) if is_unit(word) => Err(refuse("has an unknown operand")),
            FusionToken::Word(word) => Ok(FusionExpr::Atom(self.parameter_name(word)?)),
            FusionToken::Symbol(_) => Err(refuse("has an unknown operand")),
        }
    }

    fn parameter_name(&self, word: &str) -> Result<String, CodecError> {
        let mut found = self
            .original_names
            .iter()
            .filter(|(id, name)| *name == word && self.names.contains_key(*id));
        let Some((id, _)) = found.next() else {
            return Err(refuse("has an unknown operand"));
        };
        if found.next().is_some() {
            return Err(refuse("has an ambiguous parameter name"));
        }
        Ok(self.names[id].clone())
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
    fn translates_fusion_source() {
        let expression = Expression::Source {
            dialect: ExpressionDialect::Fusion,
            tokens: vec![ExpressionToken::Text("20 mm".into())],
            unplaced: Vec::new(),
        };
        assert_eq!(
            translate(&expression, &Names::new(), &Names::new()).unwrap(),
            "20 mm"
        );
    }

    #[test]
    fn fusion_expressions_are_strict() {
        let id: ParameterId = "test:lower:parameter#1".try_into().unwrap();
        let reference = ParameterRef {
            target: RefTarget::Parameter(id.clone()),
            through: None,
        };
        let names = Names::from([(id, "w".into())]);
        let source = |tokens, unplaced| Expression::Source {
            dialect: ExpressionDialect::Fusion,
            tokens,
            unplaced,
        };
        let text = |s: &str| ExpressionToken::Text(s.into());
        let expression = source(
            vec![
                text("2 * "),
                ExpressionToken::Reference(reference.clone()),
                text(" + 5mm"),
            ],
            vec![],
        );
        assert_eq!(
            translate(&expression, &names, &Names::new()).unwrap(),
            "((2) * (w)) + (5 mm)"
        );
        for (input, expected) in [
            ("-2^2", "-((2) ^ (2))"),
            ("(1 + 2) * PI", "(((1) + (2))) * (pi)"),
            ("sqrt(4)", "sqrt(4)"),
            ("2^3^2", "(2) ^ ((3) ^ (2))"),
        ] {
            assert_eq!(
                translate(&source(vec![text(input)], vec![]), &names, &Names::new()).unwrap(),
                expected
            );
        }
        let implicit = source(
            vec![text("2"), ExpressionToken::Reference(reference.clone())],
            vec![],
        );
        assert_eq!(
            translate(&implicit, &names, &Names::new()).unwrap(),
            "(2) * (w)"
        );
        for input in ["foo(1)", "2 furlong", "1 ? 2 : 3", "1e+", "sin(1, 2)"] {
            assert!(matches!(
                translate(&source(vec![text(input)], vec![]), &names, &Names::new()),
                Err(CodecError::NotImplemented(_))
            ));
        }
        assert!(matches!(
            translate(
                &source(vec![text("1")], vec![reference]),
                &names,
                &Names::new()
            ),
            Err(CodecError::NotImplemented(_))
        ));
    }

    fn fusion_source(tokens: Vec<ExpressionToken<ParameterRef>>) -> Expression {
        Expression::Source {
            dialect: ExpressionDialect::Fusion,
            tokens,
            unplaced: Vec::new(),
        }
    }

    #[test]
    fn fusion_decimal_commas_stay_outside_function_calls() {
        let text = |value: &str| fusion_source(vec![ExpressionToken::Text(value.into())]);
        let render = |value: &str| translate(&text(value), &Names::new(), &Names::new()).unwrap();
        assert_eq!(render("0,50 mm"), "0.50 mm");
        assert_eq!(render("6,2 mm"), "6.2 mm");
        assert_eq!(render("(0,5 + 1,25) * 2 mm"), "(((0.5) + (1.25))) * (2 mm)");
        assert_eq!(render("min(1, 2)"), "min(1, 2)");
        assert_eq!(render("min((0,5), 2)"), "min((0.5), 2)");
        assert_eq!(render("min(1, 2) + 0,5"), "(min(1, 2)) + (0.5)");
        assert_eq!(render("1,5e-2 mm"), "1.5e-2 mm");
        assert_eq!(
            translate(
                &fusion_source(vec![
                    ExpressionToken::Text("min(".into()),
                    ExpressionToken::Text("1, 2)".into()),
                ]),
                &Names::new(),
                &Names::new(),
            )
            .unwrap(),
            "min(1, 2)"
        );
        for input in ["min(1,2)", "max(0,50 mm, 1,00 mm)", "sqrt(0,5)"] {
            let Err(CodecError::NotImplemented(message)) =
                translate(&text(input), &Names::new(), &Names::new())
            else {
                panic!("{input} was accepted");
            };
            assert!(
                message.contains("ambiguous decimal comma"),
                "{input}: {message}"
            );
        }
    }

    #[test]
    fn a_fusion_word_uses_one_parameter_original_name() {
        let module_id: ParameterId = "test:expr:parameter#1".try_into().unwrap();
        let teeth_id: ParameterId = "test:expr:parameter#2".try_into().unwrap();
        let names = Names::from([
            (module_id.clone(), "mod_1".into()),
            (teeth_id.clone(), "teeth_1".into()),
        ]);
        let original = Names::from([
            (module_id.clone(), "Module".into()),
            (teeth_id.clone(), "Teeth".into()),
        ]);
        let text = fusion_source(vec![ExpressionToken::Text(
            "( Module * Teeth ) * 1 mm".into(),
        )]);
        assert_eq!(
            translate(&text, &names, &original).unwrap(),
            "(((mod_1) * (teeth_1))) * (1 mm)"
        );
        let ambiguous = Names::from([
            (module_id.clone(), "Module".into()),
            (teeth_id, "Module".into()),
        ]);
        let word = fusion_source(vec![ExpressionToken::Text("Module".into())]);
        assert!(matches!(
            translate(&word, &names, &ambiguous),
            Err(CodecError::NotImplemented(_))
        ));
        assert!(matches!(
            translate(&word, &Names::new(), &original),
            Err(CodecError::NotImplemented(_))
        ));
    }
}
