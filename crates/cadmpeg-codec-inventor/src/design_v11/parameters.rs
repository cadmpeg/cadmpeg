// SPDX-License-Identifier: Apache-2.0
//! Part parameters and their stored expressions.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::{unique_index, DecodeContext};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
use cadmpeg_ir::design::expr::{
    self, Expression, ExpressionDialect, ExpressionToken, Neutral, Node,
};
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::parameter::{
    DesignParameter, ParameterDefinition, ParameterOwner, ParameterValue,
};
use cadmpeg_ir::design::units::{Quantity, Unit, ValueKind};
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::CadIr;

use crate::design::scope::PmDcParameterTable;
use crate::design::{PmDcUnitDimension, ReadParameter};
use crate::record_identity::{Located, RecordPayload};

/// States the part's parameters from `admitted`, each read from its
/// `PmDc` parameter, table, and unit records. Each takes its place in the
/// member list of the one parameter table of `records` that names it, where
/// the parameters of its owner come from one table. A parameter of `counts`
/// drives an instance count and is an integer.
pub(super) fn project(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    admitted: &[ReadParameter],
    records: super::ParameterRecords<'_>,
    counts: &BTreeSet<&ParameterId>,
) -> Result<(), CodecError> {
    let super::ParameterRecords { parameters, tables } = records;
    let Some(part) = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
    else {
        return Ok(());
    };
    let raw = unique_index(
        parameters
            .iter()
            .map(|parameter| (parameter.id(), parameter)),
    );
    let by_id = admitted
        .iter()
        .map(|parameter| (parameter.id.clone(), parameter))
        .collect::<BTreeMap<_, _>>();
    let kinds = admitted
        .iter()
        .map(|parameter| (parameter.id.clone(), kind_of(parameter.dimension)))
        .collect();
    let placed_reads = admitted
        .iter()
        .map(|parameter| Placed {
            id: &parameter.id,
            native_ref: &parameter.native_ref,
            owner: parameter.owner.as_ref(),
        })
        .collect::<Vec<_>>();
    let places = positions(&placed_reads, &raw, tables);
    for parameter in admitted {
        ctx.charge_entities(1, "project Inventor v11 parameter")?;
        let quantity = kind_of(parameter.dimension);
        let definition =
            ParameterDefinition::Expression(expression(parameter, &by_id, &kinds, &quantity));
        let count = counts
            .contains(&parameter.id)
            .then(|| whole(parameter))
            .flatten();
        let (kind, unit, value) = match count {
            Some(count) => (
                ValueKind::Integer,
                None,
                Some(ParameterValue::Integer(count)),
            ),
            None => (
                quantity,
                parameter.symbol.as_deref().and_then(unit),
                parameter.number.map(ParameterValue::Number),
            ),
        };
        ir.design.parameters.push(DesignParameter {
            id: parameter.id.clone(),
            scope: part.id.clone(),
            owner: parameter.owner.clone().map(ParameterOwner::Feature),
            position: places.get(&parameter.id).copied(),
            name: NonBlankString::new(parameter.name.clone()),
            kind: Some(kind),
            unit,
            definition,
            value,
            display: None,
            tolerance: None,
            decimals: None,
            comment: None,
            native_options: BTreeMap::default(),
            source_settings: BTreeMap::default(),
            native_ref: native_record_id(parameter.native_ref.clone()),
        });
    }
    ir.design.parameters.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(())
}

fn kind_of(dimension: PmDcUnitDimension) -> ValueKind {
    ValueKind::Quantity(match dimension {
        PmDcUnitDimension::Length => Quantity::LENGTH,
        PmDcUnitDimension::Angle => Quantity::ANGLE,
        PmDcUnitDimension::Dimensionless => Quantity::REAL,
    })
}

/// The parameters that drive the instance counts of the linear patterns of
/// `nodes`.
pub(super) fn count_parameters(nodes: crate::feature::node::Nodes<'_>) -> BTreeSet<&ParameterId> {
    use crate::feature::operation::{Operation, PatternLaw};
    nodes
        .stated()
        .filter_map(|(_, operation)| match operation {
            Operation::Pattern {
                law:
                    PatternLaw::Linear {
                        count_parameter,
                        second,
                        ..
                    },
                ..
            } => Some([
                count_parameter.as_ref(),
                second
                    .as_ref()
                    .and_then(|axis| axis.count_parameter.as_ref()),
            ]),
            _ => None,
        })
        .flatten()
        .flatten()
        .collect()
}

/// The value of a dimensionless parameter whose value is a whole number.
fn whole(parameter: &ReadParameter) -> Option<i64> {
    let number = parameter.number?.get();
    if parameter.dimension != PmDcUnitDimension::Dimensionless || number.fract() != 0.0 {
        return None;
    }
    cadmpeg_core::convert::truncate_f64_to_i64(number)
}

/// A read parameter's identity for its place in a parameter table.
struct Placed<'a> {
    id: &'a ParameterId,
    native_ref: &'a str,
    owner: Option<&'a FeatureId>,
}

/// The place of each of `reads` in the member list of the one table of
/// `tables` that names its record, where the parameters of its owner come
/// from one table.
fn positions<'a, T: RecordPayload>(
    reads: &[Placed<'a>],
    raw: &HashMap<String, Option<&Located<T>>>,
    tables: &[PmDcParameterTable],
) -> BTreeMap<&'a ParameterId, u32> {
    let members = unique_index(tables.iter().enumerate().flat_map(|(table, record)| {
        let token = record.identity.segment_token.as_str();
        (0_u32..)
            .zip(record.members.references())
            .filter_map(move |(place, member)| {
                Some(((token, member.record_ordinal()?), (table, place)))
            })
    }));
    let placed = reads
        .iter()
        .filter_map(|parameter| {
            let record = (*raw.get(parameter.native_ref)?)?;
            let key = (
                record.identity.segment_token.as_str(),
                record.identity.record_ordinal,
            );
            Some((parameter, (*members.get(&key)?)?))
        })
        .collect::<Vec<_>>();
    let mut sources = BTreeMap::<Option<&FeatureId>, BTreeSet<usize>>::new();
    for (parameter, (table, _)) in &placed {
        sources.entry(parameter.owner).or_default().insert(*table);
    }
    placed
        .into_iter()
        .filter(|(parameter, _)| sources[&parameter.owner].len() == 1)
        .map(|(parameter, (_, place))| (parameter.id, place))
        .collect()
}

fn unit(symbol: &str) -> Option<Unit> {
    if symbol.is_empty() || symbol == "ul" {
        return Some(Unit::default());
    }
    match expr::parse::<ParameterRef>(&format!("1[{symbol}]"), &[], &[]).ok()? {
        Node::Number { ref unit, .. } => Some(unit.clone()),
        _ => None,
    }
}

fn expression(
    parameter: &ReadParameter,
    parameters: &BTreeMap<ParameterId, &ReadParameter>,
    kinds: &BTreeMap<ParameterId, ValueKind>,
    kind: &ValueKind,
) -> Expression {
    let names = unique_index(
        parameter
            .dependencies
            .iter()
            .filter_map(|id| parameters.get(id))
            .map(|target| (target.name.as_str(), *target)),
    );
    let text = parameter.expression.as_str();
    let mut tokens = Vec::new();
    let mut neutral = String::new();
    let mut refs = Vec::new();
    let mut cursor = 0;
    let mut text_start = 0;
    let mut previous_number = false;
    while cursor < text.len() {
        let start = cursor;
        let Some(ch) = text[cursor..].chars().next() else {
            break;
        };
        cursor += ch.len_utf8();
        if ch.is_ascii_digit() || ch == '.' {
            while cursor < text.len()
                && (text.as_bytes()[cursor].is_ascii_digit() || text.as_bytes()[cursor] == b'.')
            {
                cursor += 1;
            }
            if matches!(text.as_bytes().get(cursor), Some(b'e' | b'E')) {
                cursor += 1;
                if matches!(text.as_bytes().get(cursor), Some(b'+' | b'-')) {
                    cursor += 1;
                }
                while text.as_bytes().get(cursor).is_some_and(u8::is_ascii_digit) {
                    cursor += 1;
                }
            }
            neutral.push_str(&text[start..cursor]);
            previous_number = true;
        } else if ch.is_alphabetic() || ch == '_' {
            while cursor < text.len() {
                let Some(ch) = text[cursor..].chars().next() else {
                    break;
                };
                if !ch.is_alphanumeric() && ch != '_' {
                    break;
                }
                cursor += ch.len_utf8();
            }
            let word = &text[start..cursor];
            if let Some(Some(target)) = names.get(word) {
                let reference = ParameterRef {
                    target: RefTarget::Parameter(target.id.clone()),
                    through: None,
                };
                if start > text_start {
                    tokens.push(ExpressionToken::Text(text[text_start..start].into()));
                }
                tokens.push(ExpressionToken::Reference(reference.clone()));
                text_start = cursor;
                neutral.push('$');
                neutral.push_str(&refs.len().to_string());
                refs.push(reference);
            } else if previous_number && unit(word).is_some() {
                if word != "ul" {
                    neutral.push('[');
                    neutral.push_str(word);
                    neutral.push(']');
                }
            } else {
                neutral.push_str(word);
            }
            previous_number = false;
        } else {
            neutral.push(ch);
            if !ch.is_whitespace() {
                previous_number = false;
            }
        }
    }
    if text_start < text.len() {
        tokens.push(ExpressionToken::Text(text[text_start..].into()));
    }
    if parameter
        .dependencies
        .iter()
        .all(|id| parameters.contains_key(id))
    {
        if let Ok(mut tree) = expr::parse(&neutral, &refs, &[]) {
            if normalize(&mut tree, kinds).as_ref() == Some(kind) {
                return Expression::Neutral(Neutral(tree));
            }
        }
    }
    if let [ExpressionToken::Reference(reference)] = tokens.as_slice() {
        return Expression::Source {
            dialect: ExpressionDialect::Inventor,
            tokens: vec![ExpressionToken::Text(text.to_owned())],
            unplaced: vec![reference.clone()],
        };
    }
    Expression::Source {
        dialect: ExpressionDialect::Inventor,
        tokens,
        unplaced: Vec::new(),
    }
}

fn normalize(
    tree: &mut Node<ParameterRef>,
    kinds: &BTreeMap<cadmpeg_ir::design::ids::ParameterId, ValueKind>,
) -> Option<ValueKind> {
    use cadmpeg_ir::design::expr::{BinaryOp, Function, MulOp, UnaryOp};
    match tree {
        Node::Number { unit, .. } => {
            let mut quantity = Quantity::REAL;
            for factor in &unit.0 {
                let slot = match factor.symbol.name() {
                    "rad" | "deg" | "grad" | "arcmin" | "arcsec" | "rev" => &mut quantity.angle,
                    "s" | "min" | "h" => &mut quantity.time,
                    "g" | "kg" | "lb" => &mut quantity.mass,
                    _ => &mut quantity.length,
                };
                *slot = slot.checked_add(factor.power.get())?;
            }
            Some(ValueKind::Quantity(quantity))
        }
        Node::Reference(ParameterRef {
            target: RefTarget::Parameter(id),
            ..
        }) => kinds.get(id).cloned(),
        Node::Constant(_) => Some(ValueKind::Quantity(Quantity::REAL)),
        Node::Unary {
            op: UnaryOp::Negate,
            operand,
        } => normalize(operand, kinds),
        Node::Binary { op, left, right } => {
            let ValueKind::Quantity(a) = normalize(left, kinds)? else {
                return None;
            };
            let ValueKind::Quantity(b) = normalize(right, kinds)? else {
                return None;
            };
            let quantity = match op {
                BinaryOp::Power if a == Quantity::REAL && b == Quantity::REAL => Quantity::REAL,
                BinaryOp::Power if b == Quantity::REAL => {
                    let exponent = literal_number(right)?;
                    let scale = |power: i8| {
                        let scaled = f64::from(power) * exponent;
                        if scaled.fract() != 0.0 {
                            return None;
                        }
                        i8::try_from(cadmpeg_core::convert::truncate_f64_to_i32(scaled)?).ok()
                    };
                    Quantity {
                        length: scale(a.length)?,
                        mass: scale(a.mass)?,
                        angle: scale(a.angle)?,
                        time: scale(a.time)?,
                    }
                }
                _ => return None,
            };
            Some(ValueKind::Quantity(quantity))
        }
        Node::Sum { first, rest } => {
            let ValueKind::Quantity(a) = normalize(first, kinds)? else {
                return None;
            };
            for (_, operand) in rest.iter_mut() {
                let ValueKind::Quantity(b) = normalize(operand, kinds)? else {
                    return None;
                };
                (a == b).then_some(())?;
            }
            Some(ValueKind::Quantity(a))
        }
        Node::Product { first, rest } => {
            let ValueKind::Quantity(mut held) = normalize(first, kinds)? else {
                return None;
            };
            for (op, operand) in rest.iter_mut() {
                let ValueKind::Quantity(b) = normalize(operand, kinds)? else {
                    return None;
                };
                let combine = |a: i8, b: i8| match op {
                    MulOp::Multiply => a.checked_add(b),
                    MulOp::Divide => a.checked_sub(b),
                };
                held = Quantity {
                    length: combine(held.length, b.length)?,
                    mass: combine(held.mass, b.mass)?,
                    angle: combine(held.angle, b.angle)?,
                    time: combine(held.time, b.time)?,
                };
            }
            Some(ValueKind::Quantity(held))
        }
        Node::Call {
            function: Function::Sin | Function::Cos | Function::Tan,
            args,
        } => {
            let [argument] = args.as_mut_slice() else {
                return None;
            };
            let quantity = normalize(argument, kinds)?;
            if quantity != ValueKind::Quantity(Quantity::ANGLE) {
                return None;
            }
            Some(ValueKind::Quantity(Quantity::REAL))
        }
        _ => None,
    }
}

fn literal_number(tree: &Node<ParameterRef>) -> Option<f64> {
    match tree {
        Node::Number { value, unit } if unit.0.is_empty() => Some(value.get()),
        Node::Unary {
            op: expr::UnaryOp::Negate,
            operand,
        } => literal_number(operand).map(|value| -value),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
