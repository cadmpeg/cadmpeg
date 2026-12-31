// SPDX-License-Identifier: Apache-2.0
//! The text of a `SolidWorks` equation (`docs/formats/sldprt.md`): its
//! tokens, its syntax tree, and the parameters that its names reach.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::borrow::Cow;
use std::collections::hash_map::Entry;
use std::collections::HashMap;
use std::ops::Range;

use cadmpeg_core::text::is_decimal_digits;
use cadmpeg_ir::design::expr::{AddOp, MulOp};
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};

// resource-cap: MAX_DEPTH = 2
const MAX_DEPTH: usize = 64;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Token<'a, N> {
    Name(N),
    Word(&'a str),
    Symbol(Symbol),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Symbol {
    Display,
    Comparison(&'static str),
    Sum(AddOp),
    Product(MulOp),
    Power,
    Open,
    Close,
    Comma,
}

/// A `SolidWorks` modifier mark that precedes a decimal number in rendered text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mark {
    Diameter,
    Radius,
    SphericalDiameter,
    Depth,
}

impl Mark {
    pub(crate) const fn tokens(self) -> [&'static str; 2] {
        match self {
            Self::Diameter => ["<MOD-DIAM>", "&lt;MOD-DIAM&gt;"],
            Self::Radius => ["<MOD-RHO>", "&lt;MOD-RHO&gt;"],
            Self::SphericalDiameter => ["<MOD-SPHDIA>", "&lt;MOD-SPHDIA&gt;"],
            Self::Depth => ["<HOLE-DEPTH>", "&lt;HOLE-DEPTH&gt;"],
        }
    }

    pub(crate) fn strip(self, text: &str) -> Option<&str> {
        let [raw, escaped] = self.tokens();
        text.strip_prefix(raw)
            .or_else(|| text.strip_prefix(escaped))
    }
}

const DIAMETER: [&str; 2] = Mark::Diameter.tokens();
const RADIUS: [&str; 2] = Mark::Radius.tokens();

const SYMBOLS: [(&str, Symbol); 20] = [
    (DIAMETER[0], Symbol::Display),
    (DIAMETER[1], Symbol::Display),
    (RADIUS[0], Symbol::Display),
    (RADIUS[1], Symbol::Display),
    ("\u{2300}", Symbol::Display),
    ("\u{00d8}", Symbol::Display),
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
    pub(crate) fn resolved<M>(self, resolve: impl FnOnce(N) -> Option<M>) -> Option<Token<'a, M>> {
        Some(match self {
            Self::Name(name) => Token::Name(resolve(name)?),
            Self::Word(word) => Token::Word(word),
            Self::Symbol(symbol) => Token::Symbol(symbol),
        })
    }
}

pub(crate) fn tokens(
    text: &str,
) -> impl Iterator<Item = Option<(Range<usize>, Token<'_, Cow<'_, str>>)>> {
    let mut at = 0;
    std::iter::from_fn(move || {
        let rest = text[at..].trim_start();
        if rest.is_empty() {
            return None;
        }
        let start = text.len().checked_sub(rest.len())?;
        let symbol = SYMBOLS.iter().find(|(symbol, _)| rest.starts_with(symbol));
        let (token, length) = if let Some((text, symbol)) = symbol {
            (Token::Symbol(*symbol), text.len())
        } else if rest.starts_with('"') {
            let Some((name, after)) = quoted_name(rest) else {
                at = text.len();
                return Some(None);
            };
            (Token::Name(name), rest.len().checked_sub(after.len())?)
        } else {
            let length = word_length(rest);
            (Token::Word(&rest[..length]), length)
        };
        at = start.checked_add(length)?;
        Some(Some((start..at, token)))
    })
}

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

pub(crate) fn quoted_name(text: &str) -> Option<(Cow<'_, str>, &str)> {
    let body = text.strip_prefix('"')?;
    let mut end = 0_usize;
    loop {
        end = end.checked_add(body.get(end..)?.find('"')?)?;
        let after_quote = end.checked_add(1)?;
        if !body.get(after_quote..)?.starts_with('"') {
            break;
        }
        end = end.checked_add(2)?;
    }
    let name = &body[..end];
    let name = if name.contains('"') {
        Cow::Owned(name.replace("\"\"", "\""))
    } else {
        Cow::Borrowed(name)
    };
    let after_quote = end.checked_add(1)?;
    Some((name, body.get(after_quote..)?))
}

pub(crate) fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Name<'a> {
    pub(crate) text: Cow<'a, str>,
    pub(crate) at: Range<usize>,
    pub(crate) quoted: bool,
}

impl Name<'_> {
    pub(crate) fn is_definite(&self) -> bool {
        self.quoted
            || self.text.contains('@')
            || self.text.strip_prefix('D').is_some_and(is_decimal_digits)
    }
}

/// Whether `word` is a constant of the equation language, and so no name.
pub(crate) fn is_constant(word: &str) -> bool {
    ["pi", "true", "false"]
        .iter()
        .any(|constant| word.eq_ignore_ascii_case(constant))
}

pub(crate) fn names(text: &str) -> Option<Vec<Name<'_>>> {
    let mut names = Vec::new();
    for token in tokens(text) {
        let (at, token) = token?;
        let (name, quoted) = match token {
            Token::Name(name) => (name, true),
            Token::Word(word) => {
                let calls = || text[at.end..].trim_start().starts_with('(');
                let syntax = opens_number(word)
                    || is_constant(word)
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

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Tree<'a, N> {
    Name(N),
    Word(&'a str),
    Display(&'a str),
    Negate(Box<Self>),
    Sum(Box<Self>, Vec<(AddOp, Self)>),
    Product(Box<Self>, Vec<(MulOp, Self)>),
    /// A base and its exponent.
    Power(Box<[Self; 2]>),
    Comparison(Box<[Self; 2]>, &'static str),
    Call(Function, Vec<Self>),
}

pub(crate) fn parse<'a, N>(
    tokens: impl IntoIterator<Item = Option<Token<'a, N>>>,
) -> Option<Tree<'a, N>> {
    let mut parser = Parser(tokens.into_iter().peekable());
    let tree = parser.comparison(0)?;
    parser.0.next().is_none().then_some(tree)
}

struct Parser<I: Iterator>(std::iter::Peekable<I>);

/// The node of a first operand and the operators and operands after it.
type Join<'a, N, Op> = fn(Box<Tree<'a, N>>, Vec<(Op, Tree<'a, N>)>) -> Tree<'a, N>;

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
        self.chain(depth, Self::product, Tree::Sum, |symbol| match symbol {
            Symbol::Sum(operator) => Some(operator),
            _ => None,
        })
    }

    fn product(&mut self, depth: usize) -> Option<Tree<'a, N>> {
        self.chain(depth, Self::unary, Tree::Product, |symbol| match symbol {
            Symbol::Product(operator) => Some(operator),
            _ => None,
        })
    }

    /// A run of operands joined by operators of one rank.
    fn chain<Op>(
        &mut self,
        depth: usize,
        operand: fn(&mut Self, usize) -> Option<Tree<'a, N>>,
        build: Join<'a, N, Op>,
        operator: fn(Symbol) -> Option<Op>,
    ) -> Option<Tree<'a, N>> {
        let first = operand(self, depth)?;
        let mut rest = Vec::new();
        while let Some(operator) = self.symbol().and_then(operator) {
            self.0.next();
            rest.push((operator, operand(self, depth)?));
        }
        Some(if rest.is_empty() {
            first
        } else {
            build(Box::new(first), rest)
        })
    }

    fn unary(&mut self, depth: usize) -> Option<Tree<'a, N>> {
        if depth >= MAX_DEPTH {
            return None;
        }
        let next_depth = depth.checked_add(1)?;
        while self.take(Symbol::Sum(AddOp::Add)) {}
        if self.take(Symbol::Sum(AddOp::Subtract)) {
            return Some(Tree::Negate(Box::new(self.unary(next_depth)?)));
        }
        let base = self.primary(depth)?;
        Some(if self.take(Symbol::Power) {
            Tree::Power(Box::new([base, self.unary(next_depth)?]))
        } else {
            base
        })
    }

    fn primary(&mut self, depth: usize) -> Option<Tree<'a, N>> {
        let next_depth = depth.checked_add(1)?;
        match self.0.next()?? {
            Token::Name(name) => Some(Tree::Name(name)),
            Token::Word(word) => {
                if !self.take(Symbol::Open) {
                    return Some(Tree::Word(word));
                }
                let function = Function::parse(word)?;
                let mut arguments = vec![self.comparison(next_depth)?];
                while self.take(Symbol::Comma) {
                    arguments.push(self.comparison(next_depth)?);
                }
                self.take(Symbol::Close)
                    .then_some(Tree::Call(function, arguments))
            }
            Token::Symbol(Symbol::Open) => {
                let tree = self.comparison(next_depth)?;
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

/// The values of `SolidWorks` names. A name reaches its value by its own
/// letters, else without regard to letter case. A name that two values claim
/// reaches none.
#[derive(Debug)]
pub(crate) struct NameMap<T> {
    exact: HashMap<String, Option<T>>,
    folded: HashMap<String, Option<T>>,
}

impl<T> Default for NameMap<T> {
    fn default() -> Self {
        Self {
            exact: HashMap::new(),
            folded: HashMap::new(),
        }
    }
}

impl<T: Clone + PartialEq> NameMap<T> {
    pub(crate) fn insert(&mut self, name: &str, value: T) {
        self.insert_where(name, value, T::eq);
    }

    /// As [`Self::insert`], where `same` says whether two values agree.
    pub(crate) fn insert_where(&mut self, name: &str, value: T, same: impl Fn(&T, &T) -> bool) {
        merge(&mut self.folded, name.to_lowercase(), value.clone(), &same);
        merge(&mut self.exact, name.to_owned(), value, &same);
    }

    pub(crate) fn exact(&self, name: &str) -> Option<&Option<T>> {
        self.exact.get(name)
    }

    pub(crate) fn folded(&self, name: &str) -> Option<&Option<T>> {
        self.folded.get(&name.to_lowercase())
    }

    /// The value of the exact name, or of the folded one where no exact name
    /// is stated; `None` where the name that answers holds two values.
    pub(crate) fn resolve(&self, name: &str) -> Option<&T> {
        self.exact(name).or_else(|| self.folded(name))?.as_ref()
    }
}

/// Keeps `value` for `key` while each value stated for the key agrees.
fn merge<T>(
    held: &mut HashMap<String, Option<T>>,
    key: String,
    value: T,
    same: impl Fn(&T, &T) -> bool,
) {
    match held.entry(key) {
        Entry::Occupied(mut entry) => {
            if !entry.get().as_ref().is_some_and(|held| same(held, &value)) {
                *entry.get_mut() = None;
            }
        }
        Entry::Vacant(entry) => {
            entry.insert(Some(value));
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct ParameterNames {
    qualified: NameMap<ParameterId>,
    local: HashMap<FeatureId, NameMap<ParameterId>>,
    global: NameMap<ParameterId>,
}

pub(crate) struct Naming<'a> {
    pub(crate) name: &'a str,
    pub(crate) equation_id: Option<&'a str>,
    pub(crate) feature: Option<&'a FeatureId>,
    pub(crate) feature_name: Option<&'a str>,
    pub(crate) global: bool,
}

impl ParameterNames {
    pub(crate) fn insert(&mut self, id: &ParameterId, naming: &Naming<'_>) {
        let (stated, equation_id) = match naming.equation_id {
            Some(stated) if stated.contains('@') => (Some(stated), None),
            bare => (None, bare),
        };
        if let Some(stated) = stated {
            self.qualified.insert(stated, id.clone());
        }
        for name in std::iter::once(naming.name).chain(equation_id) {
            if let Some(feature) = naming.feature_name {
                let qualified = format!("{name}@{feature}");
                self.qualified.insert(&qualified, id.clone());
            }
            if let Some(feature) = naming.feature {
                if !self.local.contains_key(feature) {
                    self.local.insert(feature.clone(), NameMap::default());
                }
                if let Some(local) = self.local.get_mut(feature) {
                    local.insert(name, id.clone());
                }
            }
            if naming.global {
                self.global.insert(name, id.clone());
            }
        }
    }

    pub(crate) fn resolve(&self, name: &str, feature: Option<&FeatureId>) -> Option<&ParameterId> {
        let local = feature.and_then(|feature| self.local.get(feature));
        let scopes = [Some(&self.qualified), local, Some(&self.global)]
            .into_iter()
            .flatten();
        for names in scopes.clone() {
            if let Some(stated) = names.exact(name) {
                return stated.as_ref();
            }
        }
        for names in scopes {
            if let Some(stated) = names.folded(name) {
                return stated.as_ref();
            }
        }
        None
    }
}

/// Reads a relation token's UTF-16LE text byte range, lead word, and end offset after
/// `equation_token_words`.
pub(crate) fn token_body_at(payload: &[u8], at: usize) -> Option<(Range<usize>, u32, usize)> {
    let range = cadmpeg_core::mfc_string::text_range(payload, at)?;
    let lead = cadmpeg_core::decode::View::u32_le_at(payload, range.end)?;
    let after = range
        .end
        .checked_add(crate::layout::equation_token_words::LEN)?;
    (after <= payload.len()).then_some((range, lead, after))
}

#[cfg(test)]
mod tests;
