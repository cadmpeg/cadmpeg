// SPDX-License-Identifier: Apache-2.0
//! Parameters of measured profile dimensions (§5.5, §17).

use cadmpeg_ir::design::options::NativeOption;

use super::{
    bound_parameters, build_formula_expression, build_literal_expression, constraint_member,
    features_in_scope, formula_parameter, parameter_id, parse_assoc_relation, single_port,
    sketch_profiles_in_scope, BoundParam, FormulaRecords, ReadValue, ASSOC_AFTER_SIG_LEN,
    ASSOC_RELATION_CLASS,
};
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::expr::ExpressionDialect;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::sketch::SketchRelation;
use cadmpeg_ir::design::parameter::{
    DesignParameter, ParameterDefinition, ParameterOwner, ParameterValue,
};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;
use std::collections::{BTreeMap, BTreeSet};

use crate::layout::{assoc_relation_header, assoc_relation_port};
use crate::loss::SolidEdgeLossCode;
use crate::psm::{Cluster, TypeTable};

struct Measured {
    value: f64,
    quantity: Quantity,
    driven: bool,
    owner: FeatureId,
}

pub(super) fn project(
    ctx: &DecodeContext<'_>,
    cluster: &Cluster<'_>,
    types: &TypeTable,
    definition: &ProductDefinitionId,
    records: &FormulaRecords,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let features = features_in_scope(ir, definition);
    let scope = sketch_profiles_in_scope(ir, &features);
    let mut measured = BTreeMap::new();
    for constraint in &ir.design.sketch_constraints {
        let Some(member) = constraint_member(constraint, &scope) else {
            continue;
        };
        let Some(NativeOption::Bool(Dimension::Literal(driven))) =
            constraint.native_options.get("solidedge:dimension-driven")
        else {
            continue;
        };
        let value = match &constraint.relation {
            SketchRelation::Distance { value, .. } | SketchRelation::Radial { value, .. } => ir
                .dimension_value(value)
                .ok()
                .flatten()
                .map(|value| (value.get(), Quantity::LENGTH)),
            SketchRelation::Angle { value, .. } => ir
                .dimension_value(value)
                .ok()
                .flatten()
                .map(|value| (value.get(), Quantity::ANGLE)),
            _ => None,
        };
        let Some((value, quantity)) = value else {
            continue;
        };
        let Some(sketch) = ir
            .design
            .sketches
            .iter()
            .find(|sketch| sketch.id == constraint.sketch)
        else {
            continue;
        };
        measured.entry(member).or_insert(Measured {
            value,
            quantity,
            driven: *driven,
            owner: sketch.owner.clone(),
        });
    }
    if measured.is_empty() {
        return Ok(());
    }
    let FormulaRecords {
        formulas,
        external_links: external,
    } = records;
    for object in cluster
        .objects()
        .filter(|object| types.class_name(object.form, object.flags) == Some(ASSOC_RELATION_CLASS))
    {
        if parse_assoc_relation(ctx, object.bytes).is_ok() {
            continue;
        }
        let output = View::u32_le_at(object.bytes, assoc_relation_header::SIG_LEN)
            .and_then(|length| usize::try_from(length).ok())
            .and_then(|length| assoc_relation_header::LEN.checked_add(length))
            .and_then(|end| end.checked_add(ASSOC_AFTER_SIG_LEN))
            .and_then(|port| {
                View::u32_le_at(
                    object.bytes,
                    port.checked_add(assoc_relation_port::OBJECT_ID)?,
                )
            });
        if output.is_some_and(|output| measured.contains_key(&output)) {
            losses.push(
                SolidEdgeLossCode::SketchDimensionFormulaUnread
                    .note("a sketch dimension formula record does not read"),
            );
        }
    }
    let mut by_oid = bound_parameters(ir, definition);
    for (member, measurement) in &measured {
        if let Some(parameter) = by_oid.get_mut(member) {
            if parameter.kind.is_none() || parameter.value.is_none() || measurement.driven {
                parameter.kind = Some(ValueKind::Quantity(measurement.quantity));
                parameter.value = Some(measurement.value);
            }
        }
    }
    let aliases: BTreeSet<u32> = measured
        .iter()
        .filter(|(member, value)| {
            !value.driven
                && !by_oid.contains_key(*member)
                && formulas.get(*member).is_some_and(|formula| {
                    single_port(&formula.text)
                        .and_then(|port| formula.inputs.get(port))
                        .is_some_and(|input| by_oid.contains_key(input))
                })
        })
        .map(|(member, _)| *member)
        .collect();
    let alias_parameters: Vec<_> = aliases
        .iter()
        .filter_map(|member| {
            let measurement = measured.get(member)?;
            let parameter = formula_parameter(
                formulas.get(member)?,
                &by_oid,
                measurement.value,
                measurement.quantity,
            )?;
            Some((
                *member,
                BoundParam {
                    id: parameter.id.clone(),
                    kind: parameter.kind.clone(),
                    value: parameter.value,
                },
            ))
        })
        .collect();
    by_oid.extend(alias_parameters);
    let mut required: BTreeSet<u32> = measured
        .iter()
        .filter(|(member, value)| {
            !aliases.contains(*member)
                && (value.driven
                    || formulas.contains_key(*member)
                    || external.contains_key(*member)
                    || by_oid.contains_key(*member))
        })
        .map(|(member, _)| *member)
        .collect();
    let mut pending: Vec<u32> = required
        .iter()
        .copied()
        .chain(by_oid.keys().copied())
        .collect();
    let mut visited = BTreeSet::new();
    while let Some(member) = pending.pop() {
        if !visited.insert(member) {
            continue;
        }
        if let Some(formula) = formulas.get(&member) {
            for input in &formula.inputs {
                if measured.contains_key(input)
                    && !aliases.contains(input)
                    && required.insert(*input)
                {
                    pending.push(*input);
                }
            }
        }
    }
    for member in &required {
        let Some(value) = measured.get(member) else {
            continue;
        };
        by_oid.entry(*member).or_insert_with(|| BoundParam {
            id: parameter_id(*member),
            kind: Some(ValueKind::Quantity(value.quantity)),
            value: Some(value.value),
        });
    }
    let Some(dialect) = NonBlankString::new("solidedge").map(ExpressionDialect::Native) else {
        return Ok(());
    };
    for parameter in &mut ir.design.parameters {
        if parameter.scope != *definition {
            continue;
        }
        let formula = formulas.values().find(|formula| {
            parameter.id == parameter_id(formula.output)
                && !measured.contains_key(&formula.output)
                && formula
                    .inputs
                    .iter()
                    .any(|input| required.contains(input) || aliases.contains(input))
        });
        let Some(formula) = formula else {
            continue;
        };
        if formula
            .inputs
            .iter()
            .all(|input| by_oid.contains_key(input))
        {
            let mut formula_losses = Vec::new();
            parameter.definition = ParameterDefinition::Expression(build_formula_expression(
                formula,
                &by_oid,
                parameter.kind.as_ref(),
                &dialect,
                &mut formula_losses,
            ));
            if formula_losses.is_empty() {
                continue;
            }
        }
        losses.push(
            SolidEdgeLossCode::SketchDimensionFormulaUnread.note(format!(
            "the formula of variable {:#x} reads a sketch dimension and is not fully transferred",
            formula.output,
        )),
        );
    }
    for member in &required {
        let Some(measured) = measured.get(member) else {
            continue;
        };
        let id = parameter_id(*member);
        let read = ReadValue {
            kind: Some(ValueKind::Quantity(measured.quantity)),
            value: measured.value,
            comment: None,
        };
        let mut expression = build_literal_expression(Some(&read), None, &dialect);
        let mut unread = external.contains_key(member);
        if !measured.driven {
            if let Some(formula) = formulas.get(member) {
                if formula
                    .inputs
                    .iter()
                    .all(|input| by_oid.contains_key(input))
                {
                    let mut formula_losses = Vec::new();
                    expression = build_formula_expression(
                        formula,
                        &by_oid,
                        read.kind.as_ref(),
                        &dialect,
                        &mut formula_losses,
                    );
                    unread |= !formula_losses.is_empty();
                } else {
                    unread = true;
                }
            }
        }
        if unread {
            losses.push(
                SolidEdgeLossCode::SketchDimensionFormulaUnread.note(format!(
                    "the formula of sketch dimension {member:#x} is not fully transferred; \
                 its stored value is kept"
                )),
            );
        }
        if let Some(parameter) = ir
            .design
            .parameters
            .iter_mut()
            .find(|parameter| parameter.scope == *definition && parameter.id == id)
        {
            parameter.owner = Some(ParameterOwner::Feature(measured.owner.clone()));
            if measured.driven {
                parameter.definition = ParameterDefinition::Driven;
                parameter.kind = read.kind;
                parameter.value = FiniteReal::new(measured.value).map(ParameterValue::Number);
            } else if parameter.value.is_none() || parameter.kind.is_none() {
                parameter.kind = read.kind;
                parameter.value = FiniteReal::new(measured.value).map(ParameterValue::Number);
                if !formulas.contains_key(member)
                    || formulas.get(member).is_some_and(|formula| {
                        formula
                            .inputs
                            .iter()
                            .all(|input| by_oid.contains_key(input))
                    })
                {
                    parameter.definition = ParameterDefinition::Expression(expression);
                }
            } else if formulas.get(member).is_some_and(|formula| {
                formula
                    .inputs
                    .iter()
                    .all(|input| by_oid.contains_key(input))
            }) {
                parameter.definition = ParameterDefinition::Expression(expression);
            }
            continue;
        }
        ctx.charge_entities(1, "project Solid Edge sketch dimension parameter")?;
        ir.design.parameters.push(DesignParameter {
            owner: Some(ParameterOwner::Feature(measured.owner.clone())),
            kind: read.kind,
            value: FiniteReal::new(measured.value).map(ParameterValue::Number),
            ..DesignParameter::new(
                id,
                definition.clone(),
                if measured.driven {
                    ParameterDefinition::Driven
                } else {
                    ParameterDefinition::Expression(expression)
                },
            )
        });
    }

    ir.design.parameters.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(())
}
