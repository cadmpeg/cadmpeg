// SPDX-License-Identifier: Apache-2.0
//! A `FreeCAD` formula in neutral expression syntax (§5.13): its operators,
//! comparisons, conditionals, and functions, each with the quantity its
//! operands and its result take.

use cadmpeg_ir::bounds::MAX_EXPRESSION_DEPTH;
use cadmpeg_ir::design::dimension::ParameterRef;
use cadmpeg_ir::design::expr as ir;
use cadmpeg_ir::design::units::{Quantity, ValueKind};

use super::formula::{
    numeric, power, scaled, unit_kind, Argument, Comparison, Kind, Node, Operator, Path, Python,
    Scope,
};
use crate::design::v11::parameters::neutral_text;

/// The longest neutral text, in bytes. An identity repeats its operand, so
/// nested calls can multiply the length of the formula.
// resource-cap: MAX_NEUTRAL_TEXT = 2
const MAX_NEUTRAL_TEXT: usize = 65_536;

const REAL: Kind = Kind::Quantity(Quantity::REAL);
const ANGLE: Kind = Kind::Quantity(Quantity::ANGLE);

/// How tight the outermost operator of a text binds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Level {
    /// A run of `+` and `-`.
    Sum,
    /// A run of `*` and `/`.
    Product,
    Atom,
}

/// A subexpression as neutral text, with the kind of its value.
struct Stated {
    text: String,
    kind: Kind,
    level: Level,
}

impl Stated {
    /// `text` with a level, where it is within the length limit.
    fn new(text: String, kind: Kind, level: Level) -> Option<Self> {
        (text.len() <= MAX_NEUTRAL_TEXT).then_some(Self { text, kind, level })
    }

    /// A literal, a reference, a call, or a text in parentheses.
    fn atom(text: String, kind: Kind) -> Option<Self> {
        Self::new(text, kind, Level::Atom)
    }

    /// The text as an operand of an operator that binds at `level`.
    fn at(&self, level: Level) -> String {
        if self.level >= level {
            self.text.clone()
        } else {
            format!("({})", self.text)
        }
    }

    /// The value as a number, with its quantity: a Boolean is 1 or 0.
    fn number(self) -> Option<(Self, Quantity)> {
        let quantity = numeric(self.kind)?;
        if self.kind == Kind::Boolean {
            let number = Self::atom(format!("if({}, 1, 0)", self.text), REAL)?;
            return Some((number, quantity));
        }
        Some((self, quantity))
    }

    /// The value as a dimensionless number.
    fn real(self) -> Option<Self> {
        self.number()
            .and_then(|(number, quantity)| (quantity == Quantity::REAL).then_some(number))
    }

    /// The value as a condition: a Boolean, or a dimensionless number that is
    /// not 0.
    fn condition(self) -> Option<String> {
        if self.kind == Kind::Boolean {
            return Some(self.text);
        }
        Some(format!("{} != 0", self.real()?.at(Level::Sum)))
    }
}

/// The neutral text of `node`, each path as `reference` spells it. `None`
/// where a construct has no neutral form, or none whose value the file
/// decides: `%` and `mod`, ranges, `count`, `stddev`, `str`, vectors, and an
/// operator of two different quantities.
pub(crate) fn text(
    node: &Node<'_>,
    scope: &mut dyn Scope,
    reference: &mut dyn FnMut(&Path) -> Option<String>,
) -> Option<String> {
    Some(Writer { scope, reference }.node(node)?.text)
}

/// The tree whose value `FreeCAD` assigns where its formula gives the value
/// of `tree`, of kind `stated`, to a target that takes no quantity: a cell or
/// a target of kind `Boolean` or `Text`, with a number other than 0 as true,
/// and an integer target of a formula whose Python type `python` is `int`.
pub(crate) fn unquantified(
    tree: &ir::Node<ParameterRef>,
    stated: Kind,
    python: impl FnOnce() -> Python,
    target: Option<&ValueKind>,
) -> Option<ir::Node<ParameterRef>> {
    match (stated, target) {
        (Kind::Boolean, None | Some(ValueKind::Boolean))
        | (Kind::Text, None | Some(ValueKind::Text)) => Some(tree.clone()),
        (REAL, Some(ValueKind::Integer)) if python() == Python::Int => Some(tree.clone()),
        (REAL, Some(ValueKind::Boolean)) => {
            let zero = ir::parse("0", &[], &[]).ok()?;
            let tree = ir::Node::binary(ir::BinaryOp::NotEqual, tree.clone(), zero);
            (tree.depth() <= MAX_EXPRESSION_DEPTH).then_some(tree)
        }
        _ => None,
    }
}

/// 1 in `FreeCAD`'s internal unit of a quantity other than a dimensionless
/// one: a product of millimetres, kilograms, degrees, and seconds.
fn internal(quantity: Quantity) -> Option<String> {
    let factors = [
        ("mm", quantity.length),
        ("kg", quantity.mass),
        ("deg", quantity.angle),
        ("s", quantity.time),
    ]
    .into_iter()
    .filter(|(_, power)| *power != 0)
    .map(|(symbol, power)| match power {
        1 => symbol.to_owned(),
        _ => format!("{symbol}^{power}"),
    })
    .collect::<Vec<_>>();
    (!factors.is_empty()).then(|| format!("1[{}]", factors.join("*")))
}

/// What joins an operand to the operands on its left.
enum Join {
    Operator(Operator),
    Comparison(Comparison),
}

struct Writer<'w> {
    scope: &'w mut dyn Scope,
    reference: &'w mut dyn FnMut(&Path) -> Option<String>,
}

impl Writer<'_> {
    fn node(&mut self, node: &Node<'_>) -> Option<Stated> {
        match node {
            Node::Number { unit, .. } => {
                let kind = unit.as_ref().map_or(REAL, unit_kind);
                Stated::atom(neutral_text(node, self.reference)?, kind)
            }
            Node::Unit(unit) => Stated::atom(format!("1[{}]", unit.spelling()?), unit_kind(unit)),
            Node::Constant {
                name: name @ ("True" | "true" | "False" | "false"),
                unit,
                ..
            } => {
                let truth = matches!(*name, "True" | "true");
                match unit {
                    None => Stated::atom(truth.to_string(), Kind::Boolean),
                    Some(unit) => {
                        let number = u8::from(truth);
                        Stated::atom(format!("{number}[{}]", unit.spelling()?), unit_kind(unit))
                    }
                }
            }
            Node::Constant { unit, .. } => {
                let kind = unit.as_ref().map_or(REAL, unit_kind);
                Stated::atom(neutral_text(node, self.reference)?, kind)
            }
            Node::Text(quoted) => {
                let inner = quoted.strip_prefix("<<")?.strip_suffix(">>")?;
                if inner.contains('\\') {
                    return None;
                }
                Stated::atom(format!("\"{}\"", inner.replace('"', "\\\"")), Kind::Text)
            }
            Node::Path(path) => {
                let kind = self.scope.path(path).kind;
                Stated::atom((self.reference)(path)?, kind)
            }
            Node::Negate(operand) => {
                let (operand, quantity) = self.node(operand)?.number()?;
                Stated::atom(
                    format!("(-{})", operand.at(Level::Atom)),
                    Kind::Quantity(quantity),
                )
            }
            Node::Plus(operand) => Some(self.node(operand)?.number()?.0),
            Node::Group(inner) => self.node(inner),
            Node::Binary { .. } | Node::Compare { .. } => self.chain(node),
            Node::Conditional {
                condition,
                then,
                otherwise,
            } => {
                let condition = self.node(condition)?.condition()?;
                let (then, otherwise) = (self.node(then)?, self.node(otherwise)?);
                if then.kind != otherwise.kind || then.kind == Kind::Unknown {
                    return None;
                }
                Stated::atom(
                    format!("if({condition}, {}, {})", then.text, otherwise.text),
                    then.kind,
                )
            }
            Node::Call { name, args } => self.call(name, args),
        }
    }

    /// The operators of the left spine of `node`, from its first operand. A
    /// long sum is as deep on the left as it has terms.
    fn chain(&mut self, node: &Node<'_>) -> Option<Stated> {
        let mut first = node;
        let mut joins = Vec::new();
        loop {
            first = match first {
                Node::Binary { op, left, right } => {
                    joins.push((Join::Operator(*op), right.as_ref()));
                    left
                }
                Node::Compare {
                    comparison,
                    left,
                    right,
                } => {
                    joins.push((Join::Comparison(*comparison), right.as_ref()));
                    left
                }
                _ => break,
            };
        }
        let mut stated = self.node(first)?;
        for (join, right) in joins.into_iter().rev() {
            stated = match join {
                Join::Operator(Operator::Power) => self.power(stated, right)?,
                Join::Operator(op) => self.binary(op, stated, right)?,
                Join::Comparison(comparison) => self.compare(comparison, stated, right)?,
            };
        }
        Some(stated)
    }

    fn binary(&mut self, op: Operator, left: Stated, right: &Node<'_>) -> Option<Stated> {
        let (left, a) = left.number()?;
        let (right, b) = self.node(right)?.number()?;
        let (symbol, quantity, level, tighter) = match op {
            Operator::Add if a == b => ("+", a, Level::Sum, Level::Product),
            Operator::Subtract if a == b => ("-", a, Level::Sum, Level::Product),
            Operator::Multiply => ("*", a.combined(b, 1)?, Level::Product, Level::Atom),
            Operator::Divide => ("/", a.combined(b, -1)?, Level::Product, Level::Atom),
            _ => return None,
        };
        let text = format!("{} {symbol} {}", left.at(level), right.at(tighter));
        Stated::new(text, Kind::Quantity(quantity), level)
    }

    /// `base ^ exponent`. A base with a unit takes the constant value of its
    /// exponent as a literal.
    fn power(&mut self, base: Stated, exponent: &Node<'_>) -> Option<Stated> {
        let constant = exponent.constant();
        let (base, quantity) = base.number()?;
        let exponent = self.node(exponent)?.real()?;
        let kind = power(quantity, Quantity::REAL, constant);
        if kind == Kind::Unknown {
            return None;
        }
        let exponent = if quantity == Quantity::REAL {
            exponent.at(Level::Atom)
        } else {
            let value = constant?;
            let whole = |power: i8| (f64::from(power) * value).fract() == 0.0;
            let powers = [
                quantity.length,
                quantity.mass,
                quantity.angle,
                quantity.time,
            ];
            if !powers.into_iter().all(whole) {
                return None;
            }
            format!("({value})")
        };
        Stated::atom(format!("({} ^ {exponent})", base.at(Level::Atom)), kind)
    }

    /// A comparison of two texts by `==` or `!=`, or of two numbers of one
    /// quantity.
    fn compare(
        &mut self,
        comparison: Comparison,
        left: Stated,
        right: &Node<'_>,
    ) -> Option<Stated> {
        let right = self.node(right)?;
        let (left, right) = if (left.kind, right.kind) == (Kind::Text, Kind::Text) {
            if !matches!(comparison, Comparison::Equal | Comparison::NotEqual) {
                return None;
            }
            (left, right)
        } else {
            let ((left, a), (right, b)) = (left.number()?, right.number()?);
            if a != b {
                return None;
            }
            (left, right)
        };
        let symbol = comparison.symbol();
        let text = format!(
            "({} {symbol} {})",
            left.at(Level::Sum),
            right.at(Level::Sum)
        );
        Stated::atom(text, Kind::Boolean)
    }

    /// The arguments, each a value. `None` where one is a range.
    fn values(&mut self, args: &[Argument<'_>]) -> Option<Vec<Stated>> {
        args.iter()
            .map(|arg| match arg {
                Argument::Value(node) => self.node(node),
                Argument::Range(_) => None,
            })
            .collect()
    }

    /// The arguments as numbers of one quantity.
    fn numbers(&mut self, args: &[Argument<'_>]) -> Option<(Vec<Stated>, Quantity)> {
        let mut found = None;
        let numbers = self
            .values(args)?
            .into_iter()
            .map(|value| {
                let (number, quantity) = value.number()?;
                (*found.get_or_insert(quantity) == quantity).then_some(number)
            })
            .collect::<Option<Vec<_>>>()?;
        Some((numbers, found?))
    }

    fn call(&mut self, name: &str, args: &[Argument<'_>]) -> Option<Stated> {
        match (name, args) {
            ("pow", [Argument::Value(base), Argument::Value(exponent)]) => {
                let base = self.node(base)?;
                self.power(base, exponent)
            }
            ("href" | "hiddenref", [Argument::Value(node)]) => self.node(node),
            ("and" | "or", [_, ..]) => {
                let conditions = self
                    .values(args)?
                    .into_iter()
                    .map(Stated::condition)
                    .collect::<Option<Vec<_>>>()?;
                let conditions = conditions
                    .iter()
                    .map(|condition| format!("({condition})"))
                    .collect::<Vec<_>>()
                    .join(&format!(" {name} "));
                Stated::atom(format!("if({conditions}, 1, 0)"), REAL)
            }
            ("not", [Argument::Value(node)]) => {
                let condition = self.node(node)?.condition()?;
                Stated::atom(format!("if({condition}, 0, 1)"), REAL)
            }
            ("min" | "max" | "sum" | "average", [_, ..]) => {
                let (numbers, quantity) = self.numbers(args)?;
                aggregate(name, numbers, Kind::Quantity(quantity))
            }
            ("atan2", [_, _]) => {
                let (numbers, _) = self.numbers(args)?;
                let [y, x] = numbers.as_slice() else {
                    return None;
                };
                Stated::atom(format!("atan2({}, {})", y.text, x.text), ANGLE)
            }
            ("hypot" | "cath", [_, _] | [_, _, _]) => {
                let (numbers, quantity) = self.numbers(args)?;
                let sign = if name == "hypot" { " + " } else { " - " };
                let squares = numbers
                    .iter()
                    .map(|number| format!("{}^2", number.at(Level::Atom)))
                    .collect::<Vec<_>>()
                    .join(sign);
                quantity.combined(quantity, 1)?;
                Stated::atom(format!("sqrt({squares})"), Kind::Quantity(quantity))
            }
            (_, [Argument::Value(node)]) => {
                let (operand, quantity) = self.node(node)?.number()?;
                unary(name, &operand, quantity)
            }
            _ => None,
        }
    }
}

/// `min`, `max`, `sum`, or `average` of `numbers`, whose kind is `kind`.
fn aggregate(name: &str, numbers: Vec<Stated>, kind: Kind) -> Option<Stated> {
    if numbers.len() == 1 {
        return numbers.into_iter().next();
    }
    let joined = |separator: &str, level: Level| {
        numbers
            .iter()
            .map(|number| number.at(level))
            .collect::<Vec<_>>()
            .join(separator)
    };
    match name {
        "min" | "max" => Stated::atom(format!("{name}({})", joined(", ", Level::Sum)), kind),
        "sum" => Stated::new(joined(" + ", Level::Product), kind, Level::Sum),
        "average" => Stated::new(
            format!("({}) / {}", joined(" + ", Level::Product), numbers.len()),
            kind,
            Level::Product,
        ),
        _ => None,
    }
}

/// A function of one number of quantity `quantity`. A bare number is an
/// angle in degrees to `sin`, `cos`, and `tan`, and a rounding of a quantity
/// rounds its number in the internal unit.
fn unary(name: &str, operand: &Stated, quantity: Quantity) -> Option<Stated> {
    let kind = Kind::Quantity(quantity);
    let real = quantity == Quantity::REAL;
    let x = operand.text.as_str();
    let tight = operand.at(Level::Atom);
    match name {
        "sin" | "cos" | "tan" => match quantity {
            Quantity::ANGLE => Stated::atom(format!("{name}({x})"), REAL),
            Quantity::REAL => Stated::atom(format!("{name}({tight} * 1[deg])"), REAL),
            _ => None,
        },
        "asin" | "acos" | "atan" if real => Stated::atom(format!("{name}({x})"), ANGLE),
        "exp" | "log10" if real => Stated::atom(format!("{name}({x})"), REAL),
        "log" if real => Stated::atom(format!("ln({x})"), REAL),
        "sinh" if real => Stated::atom(format!("((exp({x}) - exp(-{tight})) / 2)"), REAL),
        "cosh" if real => Stated::atom(format!("((exp({x}) + exp(-{tight})) / 2)"), REAL),
        "tanh" if real => Stated::atom(
            format!("((exp({x}) - exp(-{tight})) / (exp({x}) + exp(-{tight})))"),
            REAL,
        ),
        "cbrt" if real => Stated::atom(
            format!("if({x} >= 0, {tight}^(1 / 3), -(-{tight})^(1 / 3))"),
            REAL,
        ),
        "sqrt" => {
            let root = scaled(quantity, 0.5)?;
            Stated::atom(format!("sqrt({x})"), Kind::Quantity(root))
        }
        "abs" => Stated::atom(format!("abs({x})"), kind),
        "round" | "trunc" | "ceil" | "floor" if real => {
            Stated::atom(format!("{name}({x})"), REAL)
        }
        "round" | "trunc" | "ceil" | "floor" => {
            let unit = internal(quantity)?;
            Stated::new(
                format!("{name}({} / {unit}) * {unit}", operand.at(Level::Product)),
                kind,
                Level::Product,
            )
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;
