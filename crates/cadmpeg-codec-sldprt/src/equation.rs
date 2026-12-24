// SPDX-License-Identifier: Apache-2.0
//! The text of a `SolidWorks` equation (`docs/formats/sldprt.md`): its
//! tokens, its syntax tree, and the parameters that its names reach.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;

use cadmpeg_core::collections::insert_consistent;
use cadmpeg_core::text::is_decimal_digits;
use cadmpeg_ir::design::expr::{AddOp, MulOp};
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};

/// The deepest nesting of parentheses, function arguments, exponents and
/// unary minus that [`parse`] reads.
// resource-cap: MAX_DEPTH = 2
const MAX_DEPTH: usize = 64;

/// One token. `N` is the text of a quoted name, or what the name resolves to.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Token<'a, N> {
    /// A name in double quotes.
    Name(N),
    /// An unquoted run: a number and its unit, a function, or a name.
    Word(&'a str),
    Symbol(Symbol),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Symbol {
    /// The mark of a displayed diameter or radius, before its number.
    Display,
    Comparison(&'static str),
    Sum(AddOp),
    Product(MulOp),
    Power,
    Open,
    Close,
    Comma,
}

/// Each symbol and its text. A text comes before each text that begins it.
const SYMBOLS: [(&str, Symbol); 18] = [
    ("<MOD-DIAM>", Symbol::Display),
    ("&lt;MOD-DIAM&gt;", Symbol::Display),
    ("<MOD-RHO>", Symbol::Display),
    ("&lt;MOD-RHO&gt;", Symbol::Display),
    ("<=", Symbol::Comparison("<=")),
    (">=", Symbol::Comparison(">=")),
    ("<>", Symbol::Comparison("<>")),
    ("=", Symbol::Comparison("=")),
    ("<", Symbol::Comparison("<")),
    (">", Symbol::Comparison(">")),
    ("+", Symbol::Sum(AddOp::Add)),
    ("-", Symbol::Sum(AddOp::Subtract)),
    ("*", Symbol::Product(MulOp::Multiply)),
    ("/", Symbol::Product(MulOp::Divide)),
    ("^", Symbol::Power),
    ("(", Symbol::Open),
    (")", Symbol::Close),
    (",", Symbol::Comma),
];

impl<'a, N> Token<'a, N> {
    /// The token whose name is what `resolve` gives for it.
    pub(crate) fn resolved<M>(self, resolve: impl FnOnce(N) -> Option<M>) -> Option<Token<'a, M>> {
        Some(match self {
            Self::Name(name) => Token::Name(resolve(name)?),
            Self::Word(word) => Token::Word(word),
            Self::Symbol(symbol) => Token::Symbol(symbol),
        })
    }
}

/// The tokens of `text` with their byte ranges. A quote that is not closed is
/// `None`, and ends them.
pub(crate) fn tokens(
    text: &str,
) -> impl Iterator<Item = Option<(Range<usize>, Token<'_, Cow<'_, str>>)>> {
    let mut at = 0;
    std::iter::from_fn(move || {
        let rest = text[at..].trim_start();
        if rest.is_empty() {
            return None;
        }
        let start = text.len() - rest.len();
        let symbol = SYMBOLS.iter().find(|(symbol, _)| rest.starts_with(symbol));
        let (token, length) = if let Some((text, symbol)) = symbol {
            (Token::Symbol(*symbol), text.len())
        } else if rest.starts_with('"') {
            let Some((name, after)) = quoted_name(rest) else {
                at = text.len();
                return Some(None);
            };
            (Token::Name(name), rest.len() - after.len())
        } else {
            let length = word_length(rest);
            (Token::Word(&rest[..length]), length)
        };
        at = start + length;
        Some(Some((start..at, token)))
    })
}

/// The length of the word that opens `text`. A sign that follows the `e` of a
/// number's exponent is part of the word.
fn word_length(text: &str) -> usize {
    let numeric = opens_number(text);
    text.char_indices()
        .find(|&(at, character)| {
            let sign =
                numeric && matches!(character, '+' | '-') && text[..at].ends_with(['e', 'E']);
            character.is_whitespace() || (!sign && "\"+-*/^(),=<>".contains(character))
        })
        .map_or(text.len(), |(at, _)| at)
}

fn opens_number(text: &str) -> bool {
    text.starts_with(|character: char| character.is_ascii_digit() || character == '.')
}

/// The name in double quotes that opens `text`, with each doubled quote as
/// one, and the text after it.
pub(crate) fn quoted_name(text: &str) -> Option<(Cow<'_, str>, &str)> {
    let body = text.strip_prefix('"')?;
    let mut end = 0;
    loop {
        end += body[end..].find('"')?;
        if !body[end + 1..].starts_with('"') {
            break;
        }
        end += 2;
    }
    let name = &body[..end];
    let name = if name.contains('"') {
        Cow::Owned(name.replace("\"\"", "\""))
    } else {
        Cow::Borrowed(name)
    };
    Some((name, &body[end + 1..]))
}

/// `name` as an equation quotes it.
pub(crate) fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// A name that an equation holds.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Name<'a> {
    /// The name without its quotes.
    pub(crate) text: Cow<'a, str>,
    /// Its place in the equation, with its quotes.
    pub(crate) at: Range<usize>,
    pub(crate) quoted: bool,
}

impl Name<'_> {
    /// Whether the spelling alone states a parameter: a quoted name, a name
    /// with `@`, or `D` and a number.
    pub(crate) fn is_definite(&self) -> bool {
        self.quoted
            || self.text.contains('@')
            || self.text.strip_prefix('D').is_some_and(is_decimal_digits)
    }
}

/// The names of `text` in order, or `None` where a quote is not closed. A
/// number, a constant, a function before its arguments, and an empty name are
/// none.
pub(crate) fn names(text: &str) -> Option<Vec<Name<'_>>> {
    let mut names = Vec::new();
    for token in tokens(text) {
        let (at, token) = token?;
        let (name, quoted) = match token {
            Token::Name(name) => (name, true),
            Token::Word(word) => {
                let calls = || text[at.end..].trim_start().starts_with('(');
                let syntax = opens_number(word)
                    || ["pi", "true", "false"]
                        .iter()
                        .any(|constant| word.eq_ignore_ascii_case(constant))
                    || (Function::parse(word).is_some() && calls());
                if syntax {
                    continue;
                }
                (Cow::Borrowed(word), false)
            }
            Token::Symbol(_) => continue,
        };
        if !name.is_empty() {
            names.push(Name {
                text: name,
                at,
                quoted,
            });
        }
    }
    Some(names)
}

/// The syntax of an equation. A run of `+` and `-`, or of `*` and `/`, is one
/// node, which reads from left to right.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Tree<'a, N> {
    Name(N),
    Word(&'a str),
    /// The number after the mark of a displayed diameter or radius.
    Display(&'a str),
    Negate(Box<Self>),
    Sum(Box<Self>, Vec<(AddOp, Self)>),
    Product(Box<Self>, Vec<(MulOp, Self)>),
    /// A base and its exponent.
    Power(Box<[Self; 2]>),
    Comparison(Box<[Self; 2]>, &'static str),
    Call(Function, Vec<Self>),
}

/// The syntax tree of `tokens`, or `None` where they hold a `None` or are no
/// equation.
pub(crate) fn parse<'a, N>(
    tokens: impl IntoIterator<Item = Option<Token<'a, N>>>,
) -> Option<Tree<'a, N>> {
    let mut parser = Parser(tokens.into_iter().peekable());
    let tree = parser.comparison(0)?;
    parser.0.next().is_none().then_some(tree)
}

struct Parser<I: Iterator>(std::iter::Peekable<I>);

impl<'a, N, I: Iterator<Item = Option<Token<'a, N>>>> Parser<I> {
    fn symbol(&mut self) -> Option<Symbol> {
        match self.0.peek() {
            Some(Some(Token::Symbol(symbol))) => Some(*symbol),
            _ => None,
        }
    }

    fn take(&mut self, symbol: Symbol) -> bool {
        let next = self.symbol() == Some(symbol);
        if next {
            self.0.next();
        }
        next
    }

    fn comparison(&mut self, depth: usize) -> Option<Tree<'a, N>> {
        let left = self.sum(depth)?;
        let Some(Symbol::Comparison(operator)) = self.symbol() else {
            return Some(left);
        };
        self.0.next();
        Some(Tree::Comparison(
            Box::new([left, self.sum(depth)?]),
            operator,
        ))
    }

    fn sum(&mut self, depth: usize) -> Option<Tree<'a, N>> {
        let first = self.product(depth)?;
        let mut rest = Vec::new();
        while let Some(Symbol::Sum(operator)) = self.symbol() {
            self.0.next();
            rest.push((operator, self.product(depth)?));
        }
        Some(if rest.is_empty() {
            first
        } else {
            Tree::Sum(Box::new(first), rest)
        })
    }

    fn product(&mut self, depth: usize) -> Option<Tree<'a, N>> {
        let first = self.unary(depth)?;
        let mut rest = Vec::new();
        while let Some(Symbol::Product(operator)) = self.symbol() {
            self.0.next();
            rest.push((operator, self.unary(depth)?));
        }
        Some(if rest.is_empty() {
            first
        } else {
            Tree::Product(Box::new(first), rest)
        })
    }

    fn unary(&mut self, depth: usize) -> Option<Tree<'a, N>> {
        if depth >= MAX_DEPTH {
            return None;
        }
        while self.take(Symbol::Sum(AddOp::Add)) {}
        if self.take(Symbol::Sum(AddOp::Subtract)) {
            return Some(Tree::Negate(Box::new(self.unary(depth + 1)?)));
        }
        let base = self.primary(depth)?;
        Some(if self.take(Symbol::Power) {
            Tree::Power(Box::new([base, self.unary(depth + 1)?]))
        } else {
            base
        })
    }

    fn primary(&mut self, depth: usize) -> Option<Tree<'a, N>> {
        match self.0.next()?? {
            Token::Name(name) => Some(Tree::Name(name)),
            Token::Word(word) => {
                if !self.take(Symbol::Open) {
                    return Some(Tree::Word(word));
                }
                let function = Function::parse(word)?;
                let mut arguments = vec![self.comparison(depth + 1)?];
                while self.take(Symbol::Comma) {
                    arguments.push(self.comparison(depth + 1)?);
                }
                self.take(Symbol::Close)
                    .then_some(Tree::Call(function, arguments))
            }
            Token::Symbol(Symbol::Open) => {
                let tree = self.comparison(depth + 1)?;
                self.take(Symbol::Close).then_some(tree)
            }
            Token::Symbol(Symbol::Display) => match self.0.next()?? {
                Token::Word(number) => Some(Tree::Display(number)),
                Token::Name(_) | Token::Symbol(_) => None,
            },
            Token::Symbol(_) => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Function {
    Iif,
    Abs,
    Sin,
    Cos,
    Tan,
    Sec,
    Cosec,
    Cotan,
    Arcsin,
    Arccos,
    Atn,
    Arcsec,
    Arccosec,
    Arccotan,
    Exp,
    Log,
    Sqr,
    Int,
    Sgn,
}

impl Function {
    fn parse(name: &str) -> Option<Self> {
        [
            ("iif", Self::Iif),
            ("abs", Self::Abs),
            ("sin", Self::Sin),
            ("cos", Self::Cos),
            ("tan", Self::Tan),
            ("sec", Self::Sec),
            ("cosec", Self::Cosec),
            ("cotan", Self::Cotan),
            ("arcsin", Self::Arcsin),
            ("arccos", Self::Arccos),
            ("atn", Self::Atn),
            ("arcsec", Self::Arcsec),
            ("arccosec", Self::Arccosec),
            ("arccotan", Self::Arccotan),
            ("exp", Self::Exp),
            ("log", Self::Log),
            ("sqr", Self::Sqr),
            ("int", Self::Int),
            ("sgn", Self::Sgn),
        ]
        .into_iter()
        .find_map(|(word, function)| name.eq_ignore_ascii_case(word).then_some(function))
    }
}

/// The parameters that the names of the `Keywords` texts reach: `name@feature`
/// anywhere, a bare name within the feature that owns the parameter, and a
/// global variable's name anywhere. A name that two parameters bear reaches
/// none.
#[derive(Debug, Default)]
pub(crate) struct ParameterNames {
    qualified: HashMap<String, Option<ParameterId>>,
    local: HashMap<FeatureId, HashMap<String, Option<ParameterId>>>,
    global: HashMap<String, Option<ParameterId>>,
}

/// What a parameter is called.
pub(crate) struct Naming<'a> {
    pub(crate) name: &'a str,
    /// The `EquationId` of its dimension, which can hold the feature's name.
    pub(crate) equation_id: Option<&'a str>,
    pub(crate) feature: Option<&'a FeatureId>,
    pub(crate) feature_name: Option<&'a str>,
    /// Whether each feature reaches it by its bare name.
    pub(crate) global: bool,
}

impl ParameterNames {
    pub(crate) fn insert(&mut self, id: &ParameterId, naming: &Naming<'_>) {
        let (stated, equation_id) = match naming.equation_id {
            Some(stated) if stated.contains('@') => (Some(stated), None),
            bare => (None, bare),
        };
        if let Some(stated) = stated {
            insert_consistent(&mut self.qualified, stated.to_owned(), id.clone());
        }
        for name in std::iter::once(naming.name).chain(equation_id) {
            if let Some(feature) = naming.feature_name {
                let qualified = format!("{name}@{feature}");
                insert_consistent(&mut self.qualified, qualified, id.clone());
            }
            if let Some(feature) = naming.feature {
                let local = self.local.entry(feature.clone()).or_default();
                insert_consistent(local, name.to_owned(), id.clone());
            }
            if naming.global {
                insert_consistent(&mut self.global, name.to_owned(), id.clone());
            }
        }
    }

    /// The parameter that `name` reaches from the text of a parameter of
    /// `feature`.
    pub(crate) fn resolve(&self, name: &str, feature: Option<&FeatureId>) -> Option<&ParameterId> {
        let local = feature.and_then(|feature| self.local.get(feature));
        [Some(&self.qualified), local, Some(&self.global)]
            .into_iter()
            .flatten()
            .find_map(|names| names.get(name))?
            .as_ref()
    }
}

#[cfg(test)]
mod tests;
