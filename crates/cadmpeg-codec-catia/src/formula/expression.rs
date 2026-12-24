// SPDX-License-Identifier: Apache-2.0
//! Reading of relation expression text as a neutral tree (`catia.md` §7.3).

use std::collections::HashMap;

use cadmpeg_ir::bounds::MAX_EXPRESSION_DEPTH;
use cadmpeg_ir::design::dimension::ParameterRef;
use cadmpeg_ir::design::expr::{AddOp, BinaryOp, Constant, Function, MulOp, Node, UnaryOp};
use cadmpeg_ir::design::units::{Quantity, UnitSymbol, ValueKind};
use cadmpeg_ir::scalar::NonNegativeReal;

use super::value::unit;
use crate::native::comment_length;

/// Nesting depth of an expression.
// resource-cap: MAX_NESTING_DEPTH = 2
const MAX_NESTING_DEPTH: usize = 128;

/// Arguments of one call.
// resource-cap: MAX_CALL_ARGUMENTS = 2
const MAX_CALL_ARGUMENTS: usize = 128;

/// Depth of an operand that an identity can repeat. The result of each
/// identity is deeper, so nested identities do not multiply the tree.
const REPEATED_OPERAND_DEPTH: usize = 3;

type Tree = Node<ParameterRef>;

/// What a relation symbol names.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Operand {
    Parameter(ParameterRef, ValueKind),
    /// An entity whose value is not read, such as measured geometry.
    Unread,
}

/// An expression whose complete text the grammar covers.
#[derive(Debug, PartialEq)]
pub(super) enum Reading {
    Tree {
        tree: Tree,
        /// The tree states every construct under the source's semantics, at
        /// a depth that a document can hold.
        exact: bool,
    },
    /// The text holds an operand or a function without a neutral form.
    Opaque,
}

/// The reading of `text` as a value of the kind `result`. `None` where the
/// grammar does not cover the text or an operand has another type than its
/// operator takes.
pub(super) fn read(
    text: &str,
    operands: &HashMap<&str, &Operand>,
    result: &ValueKind,
) -> Option<Reading> {
    let mut reader = Reader::new(text, operands);
    let reading = reader.value(result)?;
    reader.is_at_end().then_some(reading)
}

/// `term` as a value of the kind `result`.
fn typed(term: Term, result: &ValueKind) -> Option<Reading> {
    let (tree, exact) = match (result, term) {
        (_, Term::Opaque) => return Some(Reading::Opaque),
        (ValueKind::Quantity(quantity), Term::Number(number)) => {
            (number.into_quantity(*quantity)?.tree, true)
        }
        (ValueKind::Integer, Term::Number(number)) => {
            let number = number.into_quantity(Quantity::REAL)?;
            (number.tree, number.whole)
        }
        (ValueKind::Boolean, Term::Boolean(tree)) | (ValueKind::Text, Term::Text(tree)) => {
            (tree, true)
        }
        _ => return None,
    };
    let exact = exact && tree.depth() <= MAX_EXPRESSION_DEPTH;
    Some(Reading::Tree { tree, exact })
}

/// A typed subexpression.
enum Term {
    Number(Number),
    Boolean(Tree),
    Text(Tree),
    /// A valid subexpression without a neutral form.
    Opaque,
}

impl Term {
    fn number(tree: Tree, quantity: Quantity, whole: bool) -> Self {
        Self::Number(Number {
            tree,
            quantity,
            whole,
        })
    }

    fn real(tree: Tree) -> Self {
        Self::number(tree, Quantity::REAL, false)
    }
}

struct Number {
    tree: Tree,
    quantity: Quantity,
    /// Its type admits only whole values.
    whole: bool,
}

impl Number {
    /// The number as a value of `quantity`. The source uses an angle as its
    /// number of radians, and a dimensionless number as an angle.
    fn into_quantity(self, quantity: Quantity) -> Option<Self> {
        if self.quantity == quantity {
            return Some(self);
        }
        let without_angle = |of: Quantity| Quantity { angle: 0, ..of };
        if without_angle(self.quantity) != without_angle(quantity) {
            return None;
        }
        let power = quantity.angle.checked_sub(self.quantity.angle)?;
        let op = if power > 0 {
            MulOp::Multiply
        } else {
            MulOp::Divide
        };
        let radians = literal(1.0, &[(UnitSymbol::Rad, power.checked_abs()?)])?;
        Some(Self {
            tree: Node::mul(self.tree, op, radians),
            quantity,
            whole: false,
        })
    }
}

/// Numbers that one operator takes as values of one quantity: the first that
/// has an angle, or the first.
fn alike(numbers: Vec<Number>) -> Option<Vec<Number>> {
    let quantity = numbers
        .iter()
        .find(|number| number.quantity.angle != 0)
        .or(numbers.first())?
        .quantity;
    numbers
        .into_iter()
        .map(|number| number.into_quantity(quantity))
        .collect()
}

fn pair(left: Number, right: Number) -> Option<(Number, Number)> {
    let mut numbers = alike(vec![left, right])?.into_iter();
    Some((numbers.next()?, numbers.next()?))
}

fn scaled(quantity: Quantity, by: i8) -> Option<Quantity> {
    Some(Quantity::of(
        quantity.length.checked_mul(by)?,
        quantity.mass.checked_mul(by)?,
        quantity.angle.checked_mul(by)?,
        quantity.time.checked_mul(by)?,
    ))
}

fn product(left: Quantity, right: Quantity) -> Option<Quantity> {
    Some(Quantity::of(
        left.length.checked_add(right.length)?,
        left.mass.checked_add(right.mass)?,
        left.angle.checked_add(right.angle)?,
        left.time.checked_add(right.time)?,
    ))
}

fn square_root(quantity: Quantity) -> Option<Quantity> {
    let root = Quantity::of(
        quantity.length / 2,
        quantity.mass / 2,
        quantity.angle / 2,
        quantity.time / 2,
    );
    (scaled(root, 2)? == quantity).then_some(root)
}

fn literal(value: f64, factors: &[(UnitSymbol, i8)]) -> Option<Tree> {
    Some(Node::Number {
        value: NonNegativeReal::new(value)?,
        unit: unit(factors),
    })
}

fn call(function: Function, argument: Tree) -> Tree {
    Node::Call {
        function,
        args: vec![argument],
    }
}

fn negated(tree: Tree) -> Tree {
    Node::Unary {
        op: UnaryOp::Negate,
        operand: Box::new(tree),
    }
}

/// The exponent that `tree` states as a whole literal.
fn whole_exponent(tree: &Tree) -> Option<i8> {
    let (sign, tree) = match tree {
        Node::Unary {
            op: UnaryOp::Negate,
            operand,
        } => (-1.0, operand.as_ref()),
        tree => (1.0, tree),
    };
    let Node::Number { value, unit } = tree else {
        return None;
    };
    let value = sign * value.get();
    (unit.0.is_empty() && value.fract() == 0.0)
        .then(|| cadmpeg_core::convert::truncate_f64_to_i32(value))
        .flatten()
        .and_then(|value| i8::try_from(value).ok())
}

fn power(base: Number, exponent: Number) -> Option<Term> {
    let exponent = exponent.into_quantity(Quantity::REAL)?;
    let raise = |base: Tree, exponent: Tree| Node::binary(BinaryOp::Power, base, exponent);
    if base.quantity == Quantity::REAL {
        return Some(Term::real(raise(base.tree, exponent.tree)));
    }
    if let Some(by) = whole_exponent(&exponent.tree) {
        let quantity = scaled(base.quantity, by)?;
        return Some(Term::number(
            raise(base.tree, exponent.tree),
            quantity,
            false,
        ));
    }
    let base = base.into_quantity(Quantity::REAL)?;
    Some(Term::real(raise(base.tree, exponent.tree)))
}

fn sum(left: Term, op: AddOp, right: Term) -> Option<Term> {
    match (left, right) {
        (Term::Number(left), Term::Number(right)) => {
            let (left, right) = pair(left, right)?;
            Some(Term::number(
                Node::add(left.tree, op, right.tree),
                left.quantity,
                left.whole && right.whole,
            ))
        }
        // `+` joins two texts, and `-` removes the second from the first.
        (Term::Text(_), Term::Text(_) | Term::Opaque)
        | (Term::Opaque, Term::Text(_) | Term::Number(_) | Term::Opaque)
        | (Term::Number(_), Term::Opaque) => Some(Term::Opaque),
        _ => None,
    }
}

fn multiplied(left: Term, op: MulOp, right: Term) -> Option<Term> {
    match (left, right) {
        (Term::Number(left), Term::Number(right)) => {
            let divisor = if op == MulOp::Divide { -1 } else { 1 };
            let quantity = product(left.quantity, scaled(right.quantity, divisor)?)?;
            Some(Term::number(
                Node::mul(left.tree, op, right.tree),
                quantity,
                op == MulOp::Multiply && left.whole && right.whole,
            ))
        }
        (Term::Opaque | Term::Number(_), Term::Opaque) | (Term::Opaque, Term::Number(_)) => {
            Some(Term::Opaque)
        }
        _ => None,
    }
}

fn compared(op: BinaryOp, left: Term, right: Term) -> Option<Term> {
    let equality = matches!(op, BinaryOp::Equal | BinaryOp::NotEqual);
    match (left, right) {
        (Term::Number(left), Term::Number(right)) => {
            let (left, right) = pair(left, right)?;
            Some(Term::Boolean(Node::binary(op, left.tree, right.tree)))
        }
        (Term::Text(left), Term::Text(right)) if equality => {
            Some(Term::Boolean(Node::binary(op, left, right)))
        }
        (Term::Boolean(left), Term::Boolean(right)) if equality => {
            if right.depth() > REPEATED_OPERAND_DEPTH {
                return Some(Term::Opaque);
            }
            let inverse = Node::Unary {
                op: UnaryOp::Not,
                operand: Box::new(right.clone()),
            };
            Some(Term::Boolean(if op == BinaryOp::Equal {
                Node::branch(left, right, inverse)
            } else {
                Node::branch(left, inverse, right)
            }))
        }
        (Term::Opaque, _) | (_, Term::Opaque) => Some(Term::Opaque),
        _ => None,
    }
}

fn joined(left: Term, right: Term, join: fn(Tree, Tree) -> Tree) -> Option<Term> {
    match (left, right) {
        (Term::Boolean(left), Term::Boolean(right)) => Some(Term::Boolean(join(left, right))),
        (Term::Opaque, Term::Boolean(_) | Term::Opaque) | (Term::Boolean(_), Term::Opaque) => {
            Some(Term::Opaque)
        }
        _ => None,
    }
}

fn branched(predicate: Term, then: Term, otherwise: Term) -> Option<Term> {
    let predicate = match predicate {
        Term::Boolean(predicate) => Some(predicate),
        Term::Opaque => None,
        Term::Number(_) | Term::Text(_) => return None,
    };
    let branch = |then: Tree, otherwise: Tree, term: &dyn Fn(Tree) -> Term| {
        predicate.map_or(Term::Opaque, |predicate| {
            term(Node::branch(predicate, then, otherwise))
        })
    };
    match (then, otherwise) {
        (Term::Number(then), Term::Number(otherwise)) => {
            let (then, otherwise) = pair(then, otherwise)?;
            let (quantity, whole) = (then.quantity, then.whole && otherwise.whole);
            Some(branch(then.tree, otherwise.tree, &|tree| {
                Term::number(tree, quantity, whole)
            }))
        }
        (Term::Boolean(then), Term::Boolean(otherwise)) => {
            Some(branch(then, otherwise, &Term::Boolean))
        }
        (Term::Text(then), Term::Text(otherwise)) => Some(branch(then, otherwise, &Term::Text)),
        (Term::Opaque, _) | (_, Term::Opaque) => Some(Term::Opaque),
        _ => None,
    }
}

/// The value of the call `name(arguments)`.
fn called(name: &str, arguments: Vec<Term>) -> Option<Term> {
    let mut numbers = Vec::with_capacity(arguments.len());
    for argument in arguments {
        match argument {
            Term::Number(number) => numbers.push(number),
            Term::Opaque => return Some(Term::Opaque),
            Term::Boolean(_) | Term::Text(_) if is_numeric_function(name) => return None,
            Term::Boolean(_) | Term::Text(_) => return Some(Term::Opaque),
        }
    }
    match name {
        "min" => return extremum(Function::Min, numbers),
        "max" => return extremum(Function::Max, numbers),
        "mod" => {
            let [dividend, divisor] = <[Number; 2]>::try_from(numbers).ok()?;
            let dividend = dividend.into_quantity(Quantity::REAL)?;
            let divisor = divisor.into_quantity(Quantity::REAL)?;
            return Some(Term::number(
                Node::Call {
                    function: Function::Mod,
                    args: vec![call(Function::Trunc, dividend.tree), divisor.tree],
                },
                Quantity::REAL,
                divisor.whole,
            ));
        }
        "LinearInterpolation" | "CubicInterpolation" => {
            let [start, end, fraction] = <[Number; 3]>::try_from(numbers).ok()?;
            return interpolation(start, end, fraction, name == "CubicInterpolation");
        }
        _ if !is_numeric_function(name) => return Some(Term::Opaque),
        _ => {}
    }
    let [argument] = <[Number; 1]>::try_from(numbers).ok()?;
    let real = |function: Function, argument: Number| {
        Some(call(function, argument.into_quantity(Quantity::REAL)?.tree))
    };
    Some(match name {
        "abs" => Term::number(
            call(Function::Abs, argument.tree),
            argument.quantity,
            argument.whole,
        ),
        "sqrt" => {
            let argument = if argument.quantity.angle % 2 == 0 {
                argument
            } else {
                let quantity = Quantity {
                    angle: 0,
                    ..argument.quantity
                };
                argument.into_quantity(quantity)?
            };
            let quantity = square_root(argument.quantity)?;
            Term::number(call(Function::Sqrt, argument.tree), quantity, false)
        }
        "sin" | "cos" | "tan" => {
            let function = match name {
                "sin" => Function::Sin,
                "cos" => Function::Cos,
                _ => Function::Tan,
            };
            let angle = argument.into_quantity(Quantity::ANGLE)?;
            Term::real(call(function, angle.tree))
        }
        "asin" => Term::number(real(Function::Asin, argument)?, Quantity::ANGLE, false),
        "acos" => Term::number(real(Function::Acos, argument)?, Quantity::ANGLE, false),
        "atan" => Term::number(real(Function::Atan, argument)?, Quantity::ANGLE, false),
        "log" => Term::real(real(Function::Log10, argument)?),
        "ln" => Term::real(real(Function::Ln, argument)?),
        "exp" => Term::real(real(Function::Exp, argument)?),
        "ceil" => Term::number(real(Function::Ceil, argument)?, Quantity::REAL, true),
        "floor" => Term::number(real(Function::Floor, argument)?, Quantity::REAL, true),
        "int" => Term::number(real(Function::Trunc, argument)?, Quantity::REAL, true),
        _ => {
            let argument = argument.into_quantity(Quantity::REAL)?.tree;
            if argument.depth() > REPEATED_OPERAND_DEPTH {
                Term::Opaque
            } else {
                Term::real(hyperbolic(name, argument)?)
            }
        }
    })
}

/// Whether `name` is a function of numbers that a tree can state.
fn is_numeric_function(name: &str) -> bool {
    matches!(
        name,
        "min"
            | "max"
            | "mod"
            | "LinearInterpolation"
            | "CubicInterpolation"
            | "abs"
            | "sqrt"
            | "sin"
            | "cos"
            | "tan"
            | "asin"
            | "acos"
            | "atan"
            | "log"
            | "ln"
            | "exp"
            | "ceil"
            | "floor"
            | "int"
            | "sinh"
            | "cosh"
            | "tanh"
            | "asinh"
            | "acosh"
            | "atanh"
    )
}

fn extremum(function: Function, numbers: Vec<Number>) -> Option<Term> {
    let mut numbers = alike(numbers)?;
    if numbers.len() == 1 {
        return numbers.pop().map(Term::Number);
    }
    let quantity = numbers.first()?.quantity;
    let whole = numbers.iter().all(|number| number.whole);
    let args = numbers.into_iter().map(|number| number.tree).collect();
    Some(Term::number(Node::Call { function, args }, quantity, whole))
}

/// `start + (end - start) * w`, where `w` is the fraction `f`, or
/// `f^2 * (3 - 2 * f)` for the cubic form.
fn interpolation(start: Number, end: Number, fraction: Number, cubic: bool) -> Option<Term> {
    let (start, end) = pair(start, end)?;
    let fraction = fraction.into_quantity(Quantity::REAL)?.tree;
    if start.tree.depth() > REPEATED_OPERAND_DEPTH
        || cubic && fraction.depth() > REPEATED_OPERAND_DEPTH
    {
        return Some(Term::Opaque);
    }
    let width = Node::add(end.tree, AddOp::Subtract, start.tree.clone());
    let weighted = if cubic {
        let square = Node::binary(BinaryOp::Power, fraction.clone(), literal(2.0, &[])?);
        let twice = Node::mul(literal(2.0, &[])?, MulOp::Multiply, fraction);
        Node::mul(
            Node::mul(width, MulOp::Multiply, square),
            MulOp::Multiply,
            Node::add(literal(3.0, &[])?, AddOp::Subtract, twice),
        )
    } else {
        Node::mul(width, MulOp::Multiply, fraction)
    };
    Some(Term::number(
        Node::add(start.tree, AddOp::Add, weighted),
        start.quantity,
        false,
    ))
}

/// A hyperbolic function by its exponential or logarithmic identity.
fn hyperbolic(name: &str, x: Tree) -> Option<Tree> {
    let exponentials = |x: Tree, op: AddOp| {
        Node::add(
            call(Function::Exp, x.clone()),
            op,
            call(Function::Exp, negated(x)),
        )
    };
    let one = literal(1.0, &[])?;
    let two = literal(2.0, &[])?;
    let inverse = |x: Tree, op: AddOp| {
        let square = Node::binary(BinaryOp::Power, x.clone(), two.clone());
        let root = call(Function::Sqrt, Node::add(square, op, one.clone()));
        call(Function::Ln, Node::add(x, AddOp::Add, root))
    };
    Some(match name {
        "sinh" => Node::mul(exponentials(x, AddOp::Subtract), MulOp::Divide, two),
        "cosh" => Node::mul(exponentials(x, AddOp::Add), MulOp::Divide, two),
        "tanh" => Node::mul(
            exponentials(x.clone(), AddOp::Subtract),
            MulOp::Divide,
            exponentials(x, AddOp::Add),
        ),
        "asinh" => inverse(x, AddOp::Add),
        "acosh" => inverse(x, AddOp::Subtract),
        "atanh" => {
            let sum = Node::add(one.clone(), AddOp::Add, x.clone());
            let ratio = Node::mul(sum, MulOp::Divide, Node::add(one, AddOp::Subtract, x));
            Node::mul(call(Function::Ln, ratio), MulOp::Divide, two)
        }
        _ => return None,
    })
}

/// The length or angle unit that the word `word` names.
fn unit_symbol(word: &str) -> Option<UnitSymbol> {
    Some(match word.to_ascii_lowercase().as_str() {
        "micron" => UnitSymbol::Um,
        "mm" => UnitSymbol::Mm,
        "cm" => UnitSymbol::Cm,
        "m" => UnitSymbol::M,
        "km" => UnitSymbol::Km,
        "in" => UnitSymbol::In,
        "ft" => UnitSymbol::Ft,
        "yard" => UnitSymbol::Yd,
        "mile" => UnitSymbol::Mi,
        "rad" => UnitSymbol::Rad,
        "grad" => UnitSymbol::Grad,
        "deg" => UnitSymbol::Deg,
        _ => return None,
    })
}

/// A reader of one text from its start.
pub(super) struct Reader<'a> {
    text: &'a str,
    at: usize,
    operands: &'a HashMap<&'a str, &'a Operand>,
}

impl<'a> Reader<'a> {
    pub(super) fn new(text: &'a str, operands: &'a HashMap<&'a str, &'a Operand>) -> Self {
        Self {
            text,
            at: 0,
            operands,
        }
    }

    /// The next expression, as a value of the kind `result`.
    pub(super) fn value(&mut self, result: &ValueKind) -> Option<Reading> {
        typed(self.conditional(0)?, result)
    }

    /// Takes the next expression, of any kind.
    pub(super) fn skip_value(&mut self) -> Option<()> {
        self.conditional(0).map(|_| ())
    }

    /// Whether only whitespace and comments are left.
    pub(super) fn is_at_end(&mut self) -> bool {
        self.skip_whitespace();
        self.at == self.text.len()
    }

    fn rest(&self) -> &'a str {
        self.text.get(self.at..).unwrap_or_default()
    }

    /// Steps over whitespace and comments.
    fn skip_whitespace(&mut self) {
        loop {
            self.take_while(|character| character.is_ascii_whitespace());
            let Some(length) = comment_length(self.rest()) else {
                return;
            };
            self.at += length;
        }
    }

    /// Takes `token` after optional whitespace.
    pub(super) fn take(&mut self, token: &str) -> bool {
        self.skip_whitespace();
        let found = self.rest().starts_with(token);
        if found {
            self.at += token.len();
        }
        found
    }

    /// Takes the longest prefix of the rest whose characters satisfy `part`.
    fn take_while(&mut self, part: impl Fn(char) -> bool) -> &'a str {
        let rest = self.rest();
        let end = rest
            .find(|character: char| !part(character))
            .unwrap_or(rest.len());
        self.at += end;
        rest.get(..end).unwrap_or_default()
    }

    /// The name at the reading position, not taken.
    pub(super) fn name(&self) -> &'a str {
        let rest = self.rest();
        let end = rest
            .find(|character: char| !(character.is_ascii_alphanumeric() || character == '_'))
            .unwrap_or(rest.len());
        rest.get(..end)
            .filter(|name| !name.starts_with(|first: char| first.is_ascii_digit()))
            .unwrap_or_default()
    }

    fn take_keyword(&mut self, keyword: &str) -> bool {
        self.take_name(|name| name == keyword).is_some()
    }

    /// Takes the next name after optional whitespace, where it satisfies
    /// `admits`.
    pub(super) fn take_name(&mut self, admits: impl Fn(&str) -> bool) -> Option<&'a str> {
        self.skip_whitespace();
        let name = self.name();
        (!name.is_empty() && admits(name)).then(|| {
            self.at += name.len();
            name
        })
    }

    fn nested(&mut self, depth: usize, read: fn(&mut Self, usize) -> Option<Term>) -> Option<Term> {
        (depth < MAX_NESTING_DEPTH).then(|| read(self, depth + 1))?
    }

    fn conditional(&mut self, depth: usize) -> Option<Term> {
        let predicate = self.disjunction(depth)?;
        if !self.take("?") {
            return Some(predicate);
        }
        let then = self.nested(depth, Self::conditional)?;
        self.take(";").then_some(())?;
        let otherwise = self.nested(depth, Self::conditional)?;
        branched(predicate, then, otherwise)
    }

    fn disjunction(&mut self, depth: usize) -> Option<Term> {
        let mut value = self.conjunction(depth)?;
        while self.take_keyword("or") {
            value = joined(value, self.conjunction(depth)?, Node::or)?;
        }
        Some(value)
    }

    fn conjunction(&mut self, depth: usize) -> Option<Term> {
        let mut value = self.comparison(depth)?;
        while self.take_keyword("and") {
            value = joined(value, self.comparison(depth)?, Node::and)?;
        }
        Some(value)
    }

    fn comparison(&mut self, depth: usize) -> Option<Term> {
        let left = self.sum(depth)?;
        let operator = [
            ("==", BinaryOp::Equal),
            ("<>", BinaryOp::NotEqual),
            (">=", BinaryOp::GreaterEqual),
            ("<=", BinaryOp::LessEqual),
            (">", BinaryOp::Greater),
            ("<", BinaryOp::Less),
        ]
        .into_iter()
        .find(|(token, _)| self.take(token));
        match operator {
            Some((_, op)) => compared(op, left, self.sum(depth)?),
            None => Some(left),
        }
    }

    /// Takes a minus sign: the ASCII hyphen or U+2212.
    fn take_minus(&mut self) -> bool {
        self.take("-") || self.take("\u{2212}")
    }

    fn sum(&mut self, depth: usize) -> Option<Term> {
        let mut value = self.product(depth)?;
        loop {
            let op = if self.take("+") {
                AddOp::Add
            } else if self.take_minus() {
                AddOp::Subtract
            } else {
                return Some(value);
            };
            value = sum(value, op, self.product(depth)?)?;
        }
    }

    fn product(&mut self, depth: usize) -> Option<Term> {
        let mut value = self.unary(depth)?;
        loop {
            let op = if self.take("*") {
                MulOp::Multiply
            } else if self.take("/") {
                MulOp::Divide
            } else {
                return Some(value);
            };
            value = multiplied(value, op, self.unary(depth)?)?;
        }
    }

    fn unary(&mut self, depth: usize) -> Option<Term> {
        if self.take("+") {
            return match self.nested(depth, Self::unary)? {
                value @ (Term::Number(_) | Term::Opaque) => Some(value),
                Term::Boolean(_) | Term::Text(_) => None,
            };
        }
        if self.take_minus() {
            return match self.nested(depth, Self::unary)? {
                Term::Number(number) => Some(Term::Number(Number {
                    tree: negated(number.tree),
                    ..number
                })),
                Term::Opaque => Some(Term::Opaque),
                Term::Boolean(_) | Term::Text(_) => None,
            };
        }
        if self.take_keyword("not") {
            return match self.nested(depth, Self::unary)? {
                Term::Boolean(value) => Some(Term::Boolean(Node::Unary {
                    op: UnaryOp::Not,
                    operand: Box::new(value),
                })),
                Term::Opaque => Some(Term::Opaque),
                Term::Number(_) | Term::Text(_) => None,
            };
        }
        self.power(depth)
    }

    fn power(&mut self, depth: usize) -> Option<Term> {
        let base = self.postfix(depth)?;
        if !self.take("**") {
            return Some(base);
        }
        match (base, self.nested(depth, Self::unary)?) {
            (Term::Number(base), Term::Number(exponent)) => power(base, exponent),
            (Term::Opaque, Term::Number(_) | Term::Opaque) | (Term::Number(_), Term::Opaque) => {
                Some(Term::Opaque)
            }
            _ => None,
        }
    }

    /// A primary value and the methods that the text calls on it.
    fn postfix(&mut self, depth: usize) -> Option<Term> {
        let mut value = self.primary(depth)?;
        while self.take(".") || self.take("->") {
            let name = self.name();
            (!name.is_empty()).then_some(())?;
            self.at += name.len();
            self.take("(").then_some(())?;
            self.arguments(depth)?;
            value = Term::Opaque;
        }
        Some(value)
    }

    fn primary(&mut self, depth: usize) -> Option<Term> {
        self.skip_whitespace();
        match self.rest().chars().next()? {
            '(' => {
                self.at += 1;
                let value = self.nested(depth, Self::conditional)?;
                self.take(")").then_some(value)
            }
            '#' => self.symbol(),
            '"' => self.string(),
            '0'..='9' | '.' => self.number(),
            _ => self.named(depth),
        }
    }

    /// Takes the symbol `#<digits>_` after optional whitespace.
    pub(super) fn take_symbol(&mut self) -> Option<&'a str> {
        self.skip_whitespace();
        let start = self.at;
        self.rest().starts_with('#').then_some(())?;
        self.at += 1;
        self.take_while(|character| character.is_ascii_digit());
        self.rest().starts_with('_').then_some(())?;
        self.at += 1;
        self.text.get(start..self.at)
    }

    fn symbol(&mut self) -> Option<Term> {
        let Operand::Parameter(reference, kind) = self.operands.get(self.take_symbol()?)? else {
            return Some(Term::Opaque);
        };
        let tree = Node::Reference(reference.clone());
        Some(match kind {
            ValueKind::Quantity(quantity) => Term::number(tree, *quantity, false),
            ValueKind::Integer => Term::number(tree, Quantity::REAL, true),
            ValueKind::Boolean => Term::Boolean(tree),
            ValueKind::Text => Term::Text(tree),
            ValueKind::Native(_) => Term::Opaque,
        })
    }

    fn string(&mut self) -> Option<Term> {
        self.at += 1;
        let text = self.take_while(|character| character != '"');
        self.rest().starts_with('"').then_some(())?;
        self.at += 1;
        text.chars()
            .all(|character| character != '\\' && !character.is_control())
            .then(|| Term::Text(Node::Text(text.to_owned())))
    }

    /// A number and its optional unit word.
    fn number(&mut self) -> Option<Term> {
        let start = self.at;
        let digits = |reader: &mut Self| {
            reader
                .take_while(|character| character.is_ascii_digit())
                .len()
        };
        let mut count = digits(self);
        if self.rest().starts_with('.') {
            self.at += 1;
            count += digits(self);
        }
        (count > 0).then_some(())?;
        if self.rest().starts_with(['e', 'E']) {
            let mantissa_end = self.at;
            self.at += 1;
            self.at += usize::from(self.rest().starts_with(['+', '-']));
            if digits(self) == 0 {
                self.at = mantissa_end;
            }
        }
        let value = self.text.get(start..self.at)?.parse::<f64>().ok()?;
        self.skip_whitespace();
        let word = self.name();
        let symbol = unit_symbol(word);
        if symbol.is_some() {
            self.at += word.len();
        }
        let factors = symbol.map(|symbol| (symbol, 1));
        Some(Term::number(
            literal(value, factors.as_slice())?,
            symbol.map_or(Quantity::REAL, |symbol| symbol.canonical().1),
            symbol.is_none() && value.fract() == 0.0,
        ))
    }

    /// A constant, or a function call.
    fn named(&mut self, depth: usize) -> Option<Term> {
        let name = self.name();
        (!name.is_empty()).then_some(())?;
        self.at += name.len();
        if self.take("(") {
            return called(name, self.arguments(depth)?);
        }
        Some(match name {
            "PI" => Term::real(Node::Constant(Constant::Pi)),
            "E" => Term::real(Node::Constant(Constant::E)),
            "true" | "True" | "TRUE" => Term::Boolean(Node::Boolean(true)),
            "false" | "False" | "FALSE" => Term::Boolean(Node::Boolean(false)),
            _ => return None,
        })
    }

    /// Takes a call of `name` that is no value.
    pub(super) fn take_call(&mut self, name: &str) -> Option<()> {
        self.take_name(|stated| stated == name)?;
        self.take("(").then_some(())?;
        self.arguments(0).map(|_| ())
    }

    /// The arguments of a call, after its opening parenthesis.
    fn arguments(&mut self, depth: usize) -> Option<Vec<Term>> {
        let mut arguments = Vec::new();
        if self.take(")") {
            return Some(arguments);
        }
        loop {
            (arguments.len() < MAX_CALL_ARGUMENTS).then_some(())?;
            arguments.push(self.nested(depth, Self::conditional)?);
            if self.take(")") {
                return Some(arguments);
            }
            self.take(",").then_some(())?;
        }
    }
}

#[cfg(test)]
mod tests;
