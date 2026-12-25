// SPDX-License-Identifier: Apache-2.0
//! Part parameters and their stored expressions.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::{unique_index, DecodeContext};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::bounds::MAX_EXPRESSION_DEPTH;
use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
use cadmpeg_ir::design::edit::parameter_expression_matches;
use cadmpeg_ir::design::expr::{Expression, ExpressionDialect, Neutral};
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::parameter::{
    DesignParameter, ParameterDefinition, ParameterOwner, ParameterValue,
};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use crate::design::scope::PmDcParameterTable;
use crate::design::{neutral_unit, Formula, PmDcUnitDimension, ReadParameter};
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
    let kinds = admitted
        .iter()
        .map(|parameter| (parameter.id.clone(), kind_of(parameter.dimension)))
        .collect::<BTreeMap<_, _>>();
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
        let mut named = BTreeSet::new();
        let missing = parameter
            .formula
            .references
            .iter()
            .filter(|(_, id)| !kinds.contains_key(id) && named.insert(id))
            .map(|(_, id)| id.to_string())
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
            ParameterDefinition::Expression(expression(&parameter.formula, &kinds, &quantity));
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
                parameter.symbol.as_deref().and_then(neutral_unit),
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

/// The parameters that drive the instance counts of the patterns of `nodes`.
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
            Operation::Pattern {
                law:
                    PatternLaw::Circular {
                        count_parameter, ..
                    },
                ..
            } => Some([count_parameter.as_ref(), None]),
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

/// The neutral tree of a formula whose parameters are all in `kinds`, whose
/// result is of `kind` and which nests within the bound of an expression, or
/// else its source text.
fn expression(
    formula: &Formula,
    kinds: &BTreeMap<ParameterId, ValueKind>,
    kind: &ValueKind,
) -> Expression {
    let kind_of = |reference: &ParameterRef| match &reference.target {
        RefTarget::Parameter(id) => kinds.get(id),
        RefTarget::External { .. } => None,
    };
    let tree = formula.tree.as_ref().filter(|tree| {
        tree.depth() <= MAX_EXPRESSION_DEPTH && parameter_expression_matches(tree, kind, &kind_of)
    });
    if let Some(tree) = tree {
        return Expression::Neutral(Neutral(tree.clone()));
    }
    let placed = formula
        .references
        .iter()
        .filter(|(_, id)| kinds.contains_key(id))
        .map(|(range, id)| {
            let reference = ParameterRef {
                target: RefTarget::Parameter(id.clone()),
                through: None,
            };
            (range.clone(), reference)
        });
    Expression::source(ExpressionDialect::Inventor, &formula.text, placed, [])
}

#[cfg(test)]
mod tests;
