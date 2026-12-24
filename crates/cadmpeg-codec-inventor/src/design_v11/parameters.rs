// SPDX-License-Identifier: Apache-2.0
//! Part parameters and their stored expressions.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::{unique_index, DecodeContext};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
use cadmpeg_ir::design::edit::parameter_expression_matches;
use cadmpeg_ir::design::expr::{self, Expression, ExpressionDialect, Neutral};
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::parameter::{
    DesignParameter, ParameterDefinition, ParameterOwner, ParameterValue,
};
use cadmpeg_ir::design::units::{Quantity, Unit, ValueKind};
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use crate::design::scope::PmDcParameterTable;
use crate::design::{PmDcUnitDimension, ReadParameter};
use crate::loss::InventorLossCode;
use crate::record_identity::{Located, RecordPayload};

/// States the part's parameters from `admitted`, each read from its
/// `PmDc` parameter, table, and unit records. Each takes its place in the
/// member list of the one parameter table of `records` that names it, where
/// the parameters of its owner come from one table. A parameter of `counts`
/// drives an instance count and is an integer. A parameter with a dependency
/// outside `admitted` holds its text, which reports that dependency.
pub(super) fn project(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    admitted: &[ReadParameter],
    records: super::ParameterRecords<'_>,
    counts: &BTreeSet<&ParameterId>,
    losses: &mut Vec<LossNote>,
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
        let missing = parameter
            .dependencies
            .iter()
            .filter(|id| !by_id.contains_key(id))
            .map(ToString::to_string)
            .collect::<Vec<_>>();
        if !missing.is_empty() {
            losses.push(InventorLossCode::ParameterGraphOpen.note(format!(
                "Parameter {} retains its source expression, but its dependencies {} have no design parameters.",
                parameter.id,
                missing.join(", ")
            )));
        }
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
    let one = expr::parse::<ParameterRef>(&format!("1[{symbol}]"), &[], &[]).ok()?;
    one.as_literal().map(|(_, unit)| unit.clone())
}

fn expression(
    parameter: &ReadParameter,
    parameters: &BTreeMap<ParameterId, &ReadParameter>,
    kinds: &BTreeMap<ParameterId, ValueKind>,
    kind: &ValueKind,
) -> Expression {
    let reference = |id: &ParameterId| ParameterRef {
        target: RefTarget::Parameter(id.clone()),
        through: None,
    };
    let read = parameter
        .dependencies
        .iter()
        .filter_map(|id| parameters.get(id));
    let names = unique_index(
        read.clone()
            .map(|target| (target.name.as_str(), &target.id)),
    );
    let text = parameter.expression.as_str();
    let mut placed = Vec::new();
    let mut neutral = String::new();
    let mut cursor = 0;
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
                neutral.push('$');
                neutral.push_str(&placed.len().to_string());
                placed.push((start..cursor, reference(target)));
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
    if parameter
        .dependencies
        .iter()
        .all(|id| parameters.contains_key(id))
    {
        let refs = placed
            .iter()
            .map(|(_, reference)| reference.clone())
            .collect::<Vec<_>>();
        let kind_of = |reference: &ParameterRef| match &reference.target {
            RefTarget::Parameter(id) => kinds.get(id),
            RefTarget::External { .. } => None,
        };
        let tree = expr::parse(&neutral, &refs, &[])
            .ok()
            .filter(|tree| parameter_expression_matches(tree, kind, &kind_of));
        if let Some(tree) = tree {
            return Expression::Neutral(Neutral(tree));
        }
    }
    let dependencies = read.map(|target| reference(&target.id));
    Expression::source(ExpressionDialect::Inventor, text, placed, dependencies)
}

#[cfg(test)]
mod tests;
