// SPDX-License-Identifier: Apache-2.0
//! NX expressions as the part's user parameters.
//!
//! An NX expression declares its unit in its header and stores its formula
//! text. A formula that is one number is a literal in the declared unit. A
//! formula of references becomes a neutral tree where every construct
//! translates under NX's semantics and the tree has the declared quantity;
//! every other formula keeps its text, with each name it resolves as a
//! reference.

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroI8;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::{Dimension, ParameterRef, RefTarget};
use cadmpeg_ir::design::edit::parameter_expression_matches;
use cadmpeg_ir::design::expr::{self, Expression, ExpressionDialect, Neutral, Node};
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::parameter::{
    DesignParameter, ParameterDefinition, ParameterOwner, ParameterValue,
};
use cadmpeg_ir::design::units::{Quantity, Unit, UnitFactor, UnitSymbol, ValueKind};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::native::NativeConvertError;
use cadmpeg_ir::native::{native_record_id, NativeToken};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;

use crate::formula::{tokens, Token};
use crate::loss::NxLossCode;
use crate::native::operation::Operation;

/// One expression the design states, with the parameter id its record mints.
struct Row {
    id: ParameterId,
    native_ref: String,
    owner_record: Option<String>,
    name: String,
    unit: String,
    text: String,
    table: String,
    cached_value: Option<FiniteReal>,
}

/// The parameters of a scope.
pub(super) struct Parameters {
    pub(super) stated: Vec<DesignParameter>,
    /// The parameters whose unit, or a name of whose formula, is unread.
    pub(super) unread: Vec<ParameterId>,
}

/// The parameters of the scope of `definition`, one per expression record,
/// each placed by the record order of the one expression table that holds
/// them. The owner is the record the expression names, and only when that
/// record is a history feature; every other expression is a user parameter
/// of the scope.
pub(super) fn state(
    token: NativeToken,
    ir: &CadIr,
    operations: &[Operation],
    definition: &ProductDefinitionId,
    losses: &mut Vec<LossNote>,
) -> Result<Parameters, NativeConvertError> {
    let places = match ir.native.own(token) {
        Some(namespace) => crate::native::om::expression_places(namespace)?,
        None => BTreeMap::new(),
    };
    let expressions = match ir.native.own(token) {
        Some(namespace) => crate::native::om::stated_expressions(namespace)?,
        None => Vec::new(),
    };
    let history = operations
        .iter()
        .map(|operation| &operation.id)
        .collect::<BTreeSet<_>>();
    let mut rows = Vec::with_capacity(expressions.len());
    for expression in expressions {
        let Some(id) = crate::native::expression_parameter_id(&expression.id) else {
            continue;
        };
        rows.push(Row {
            id,
            native_ref: expression.id,
            owner_record: expression.owner_record,
            name: expression.name,
            unit: expression.unit,
            text: expression.text,
            table: expression.table,
            cached_value: expression.cached_value,
        });
    }
    let mut tables = BTreeMap::<&str, BTreeMap<&str, Vec<usize>>>::new();
    for (index, row) in rows.iter().enumerate() {
        tables
            .entry(row.table.as_str())
            .or_default()
            .entry(row.name.as_str())
            .or_default()
            .push(index);
    }
    let mut parameters = Vec::with_capacity(rows.len());
    let mut unread = Vec::new();
    for index in 0..rows.len() {
        let id = rows[index].id.clone();
        let native_ref = rows[index].native_ref.clone();
        let owner_record = rows[index].owner_record.clone();
        let unit = rows[index].unit.clone();
        let text = rows[index].text.clone();
        let table = rows[index].table.clone();
        let Some(name) = NonBlankString::new(rows[index].name.clone()) else {
            losses.push(NxLossCode::ParameterUnnamed.note(format!(
                "NX expression {id} stores a blank name and has no design record."
            )));
            continue;
        };
        let declared = declared(&unit);
        let resolve = |name: &str| {
            let named = tables.get(table.as_str())?.get(name)?;
            let index = match named.as_slice() {
                [index] => *index,
                several => {
                    let mut of_unit = several.iter().filter(|index| rows[**index].unit == unit);
                    let (Some(index), None) = (of_unit.next(), of_unit.next()) else {
                        return None;
                    };
                    *index
                }
            };
            let row = &rows[index];
            Some((row.id.clone(), row.unit.clone()))
        };
        if matches!(declared.kind, ValueKind::Native(_)) || !reads_names(&text, &resolve) {
            unread.push(id.clone());
        }
        let definition_expression = expression(&text, &declared, &resolve);
        // The decoder states no value that it evaluates from a formula.
        let value = rows[index]
            .cached_value
            .map(FiniteReal::get)
            .or_else(|| literal(&text))
            .and_then(|value| stored_value(value, &declared));
        let owner = owner_record.as_deref().and_then(|record| {
            let feature = FeatureId::mint(record).ok()?;
            history
                .contains(&feature)
                .then_some(ParameterOwner::Feature(feature))
        });
        parameters.push(DesignParameter {
            id,
            scope: definition.clone(),
            owner,
            position: places.get(&native_ref).copied(),
            name: Some(name),
            kind: Some(declared.kind),
            unit: declared.unit,
            definition: ParameterDefinition::Expression(definition_expression),
            value,
            display: None,
            tolerance: None,
            decimals: None,
            comment: None,
            native_options: BTreeMap::from([(
                cadmpeg_ir::codec_name!("nx:expression-table-marker"),
                NativeOption::Text(Dimension::Literal(cadmpeg_core::nonblank_literal!(
                    "hostglobalvariables"
                ))),
            )]),
            source_settings: BTreeMap::default(),
            native_ref: native_record_id(native_ref),
        });
    }
    Ok(Parameters {
        stated: parameters,
        unread,
    })
}

/// A parameter's declared quantity and unit, from its expression header.
struct Declared {
    kind: ValueKind,
    unit: Option<Unit>,
}

/// The declared quantity of a unit token whose symbols are unit symbols, the
/// newton, or the hertz; every other token is a native kind.
fn declared(token: &str) -> Declared {
    let token = match token {
        "millimeter" => "mm",
        "inch" => "in",
        "degree" => "degrees",
        token => token,
    };
    let quantity = declared_unit(token).and_then(|unit| {
        let (_, quantity) = unit.canonical()?;
        Some((quantity, unit))
    });
    match quantity {
        Some((quantity, unit)) => Declared {
            kind: ValueKind::Quantity(quantity),
            unit: Some(unit),
        },
        None => Declared {
            kind: ValueKind::Native(cadmpeg_core::nonblank_literal!("nx:{token}")),
            unit: None,
        },
    }
}

/// An NX unit token as a product of unit symbols: factors joined by `*`, a
/// denominator after each `/`, a power after `^`, and an optional display
/// label in parentheses.
fn declared_unit(token: &str) -> Option<Unit> {
    let token = match token.split_once('(') {
        Some((head, label)) if label.ends_with(')') => head,
        _ => token,
    };
    let mut factors = Vec::<UnitFactor>::new();
    for (index, part) in token.split('/').enumerate() {
        let sign: i8 = if index == 0 { 1 } else { -1 };
        if index == 0 && part == "1" {
            continue;
        }
        for factor in part.split('*') {
            let (name, power) = match factor.split_once('^') {
                Some((name, power)) => (name, power.parse::<i8>().ok()?),
                None => (factor, 1),
            };
            let expansion: Vec<(UnitSymbol, i8)> = match name {
                "N" => vec![(UnitSymbol::Kg, 1), (UnitSymbol::M, 1), (UnitSymbol::S, -2)],
                "Hz" => vec![(UnitSymbol::S, -1)],
                "degrees" => vec![(UnitSymbol::Deg, 1)],
                name => vec![(
                    *UnitSymbol::ALL
                        .iter()
                        .find(|symbol| symbol.name() == name)?,
                    1,
                )],
            };
            for (symbol, base) in expansion {
                let power = base.checked_mul(power)?.checked_mul(sign)?;
                match factors.iter_mut().find(|known| known.symbol == symbol) {
                    Some(known) => {
                        known.power = NonZeroI8::new(known.power.get().checked_add(power)?)?;
                    }
                    None => factors.push(UnitFactor {
                        symbol,
                        power: NonZeroI8::new(power)?,
                    }),
                }
            }
        }
    }
    (!factors.is_empty()).then_some(Unit(factors))
}

/// The value of a formula that is one number, with its sign.
fn literal(text: &str) -> Option<f64> {
    let text = text.trim();
    let digits = text.strip_prefix('-').map_or(text, str::trim_start);
    if !digits.starts_with(|c: char| c.is_ascii_digit() || c == '.') {
        return None;
    }
    let number = digits.parse::<f64>().ok()?;
    Some(if digits.len() == text.len() {
        number
    } else {
        -number
    })
}

/// A number in the declared unit as the canonical value of the parameter.
fn stored_value(value: f64, declared: &Declared) -> Option<ParameterValue> {
    let (factor, _) = declared.unit.as_ref()?.canonical()?;
    FiniteReal::new(value * factor).map(ParameterValue::Number)
}

/// Whether each name of a formula that is not the name of a function resolves.
fn reads_names(text: &str, resolve: &impl Fn(&str) -> Option<(ParameterId, String)>) -> bool {
    let Some(lexed) = tokens(text) else {
        return false;
    };
    let mut tokens = lexed.into_iter().map(|(_, token)| token).peekable();
    while let Some(token) = tokens.next() {
        let Token::Name(name) = token else {
            continue;
        };
        if tokens.peek() != Some(&Token::Mark('(')) && resolve(name).is_none() {
            return false;
        }
    }
    true
}

/// The expression of a formula: the neutral tree where it translates, else
/// the source text with each resolved name as a reference.
///
/// A formula that is one number is in the unit the expression declares
/// (§5.13: a literal that is the whole expression of a parameter whose unit
/// the source declares is in that unit by the source's own statement).
fn expression(
    text: &str,
    declared: &Declared,
    resolve: &impl Fn(&str) -> Option<(ParameterId, String)>,
) -> Expression {
    let tree = literal(text)
        .and_then(|number| Node::literal(number, declared.unit.clone()?))
        .or_else(|| neutral(text, &declared.kind, resolve));
    if let Some(tree) = tree {
        return Expression::Neutral(Neutral(tree));
    }
    let placed = tokens(text)
        .into_iter()
        .flatten()
        .filter_map(|(start, token)| {
            let Token::Name(name) = token else {
                return None;
            };
            let (id, _) = resolve(name)?;
            Some((start..start + name.len(), reference(&id)))
        });
    Expression::source(ExpressionDialect::Nx, text, placed, [])
}

/// What a closing parenthesis ends in the canonical text.
#[derive(Clone, Copy)]
enum Group {
    Plain,
    /// NX `deg(x)` returns the number `x · 180 / π`.
    Degrees,
    /// The argument of `sin` or `cos`, from its place in the canonical text.
    /// NX reads a dimensionless argument in degrees.
    Angle(usize),
}

/// The neutral tree of a formula with no number that translates exactly and
/// has the declared quantity. A formula that holds a number among other
/// terms is read under Rule H1. NX stores a cached value, but the reading of
/// such terms remains open (§5.13), so it keeps its source text.
fn neutral(
    text: &str,
    kind: &ValueKind,
    resolve: &impl Fn(&str) -> Option<(ParameterId, String)>,
) -> Option<Node<ParameterRef>> {
    let mut canonical = String::new();
    let mut refs = Vec::<ParameterRef>::new();
    let mut kinds = Vec::<ValueKind>::new();
    let mut groups = Vec::new();
    let mut tokens = tokens(text)?.into_iter().map(|(_, token)| token).peekable();
    while let Some(token) = tokens.next() {
        match token {
            Token::Number(_) => return None,
            Token::Name(name) if tokens.peek() == Some(&Token::Mark('(')) => {
                tokens.next();
                match name {
                    "pi" => {
                        (tokens.next() == Some(Token::Mark(')'))).then_some(())?;
                        canonical.push_str("pi");
                        continue;
                    }
                    "deg" => {
                        canonical.push_str("((");
                        groups.push(Group::Degrees);
                        continue;
                    }
                    "sin" | "cos" | "sqrt" | "abs" | "min" | "max" => canonical.push_str(name),
                    _ => return None,
                }
                canonical.push('(');
                groups.push(match name {
                    "sin" | "cos" => Group::Angle(canonical.len()),
                    _ => Group::Plain,
                });
            }
            Token::Name(name) => {
                let (id, unit) = resolve(name)?;
                let reference = reference(&id);
                let index = match refs.iter().position(|known| *known == reference) {
                    Some(index) => index,
                    None => {
                        refs.push(reference);
                        kinds.push(declared(&unit).kind);
                        refs.len() - 1
                    }
                };
                canonical.push('$');
                canonical.push_str(&index.to_string());
            }
            Token::Mark('(') => {
                canonical.push('(');
                groups.push(Group::Plain);
            }
            Token::Mark(')') => match groups.pop()? {
                Group::Plain => canonical.push(')'),
                Group::Angle(start) => {
                    let argument = expr::parse(&canonical[start..], &refs, &[]).ok()?;
                    let number = ValueKind::Quantity(Quantity::REAL);
                    if parameter_expression_matches(&argument, &number, &kind_of(&refs, &kinds)) {
                        canonical.insert(start, '(');
                        canonical.push_str(") * 1[deg]");
                    }
                    canonical.push(')');
                }
                Group::Degrees => canonical.push_str(") * 1[rad] / 1[deg])"),
            },
            Token::Mark(mark) => {
                canonical.push(' ');
                canonical.push(mark);
                canonical.push(' ');
            }
        }
    }
    groups.is_empty().then_some(())?;
    let tree = expr::parse(&canonical, &refs, &[]).ok()?;
    let agrees = parameter_expression_matches(&tree, kind, &kind_of(&refs, &kinds));
    agrees.then_some(tree)
}

/// The declared kind of a reference: the one of `kinds` at its place in
/// `refs`.
fn kind_of<'a>(
    refs: &'a [ParameterRef],
    kinds: &'a [ValueKind],
) -> impl Fn(&ParameterRef) -> Option<&'a ValueKind> {
    move |reference| {
        let place = refs.iter().position(|known| known == reference)?;
        kinds.get(place)
    }
}

fn reference(id: &ParameterId) -> ParameterRef {
    ParameterRef {
        target: RefTarget::Parameter(id.clone()),
        through: None,
    }
}

#[cfg(test)]
mod tests;
