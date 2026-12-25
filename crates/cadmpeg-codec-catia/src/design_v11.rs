// SPDX-License-Identifier: Apache-2.0
//! The v11 design layer of a CATIA part, projected from the decoded records:
//! its feature tree (§5.2), its features and sketches (§6.1, §6.2), and its
//! parameters.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::AnnotationBuilder;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::expr::{Expression, Neutral, Node, UnaryOp};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::ops::sketch::SketchRelation;
use cadmpeg_ir::design::parameter::{
    DesignParameter, ParameterDefinition, ParameterOwner, ParameterValue,
};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::products::ExternalDocument;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use crate::appearance::SelectedFaces;
use crate::container::scene_tree::Symbol;
use crate::decode::ModelingGraphScope;
use crate::families::stored_elements::StoredElement;
use crate::formula::record::{Parameter, Program, Table};
use crate::ids::neutral_history_id;
use crate::loss::{identity_statement, CatiaLossCode};
use crate::naming_report::NamingReports;
use crate::native::named_records::NamedRecords;
use crate::native::CatiaNative;
use crate::operation::Record as OperationRecord;
use crate::sketch::record::ConstraintRecord;

mod binding;
pub(crate) mod classes;
pub(crate) mod current;
mod datums;
mod definitions;
pub(crate) mod dimensions;
pub(crate) mod history;
mod names;
mod operands;
mod operations;
mod parameters;
pub(crate) mod placements;
pub(crate) mod producers;
mod selections;
mod sketches;
mod tree;
mod unbuilt;

/// The codec records a part's design layer is built from.
pub(crate) struct Records<'a, 'n> {
    pub(crate) named: &'a NamedRecords<'n>,
    pub(crate) reports: &'a NamingReports,
    /// The elements that the reports tag, by the entity of the result.
    pub(crate) elements: &'a BTreeMap<u32, Vec<StoredElement>>,
    /// The display symbol of each entity of the part.
    pub(crate) symbols: &'a BTreeMap<u32, Symbol>,
    pub(crate) parameters: &'a [Parameter],
    /// The rules and the laws that set parameters.
    pub(crate) programs: &'a [Program],
    /// The design table whose rows configure the part.
    pub(crate) table: Option<&'a Table>,
    pub(crate) constraints: &'a [ConstraintRecord],
    pub(crate) operations: &'a [OperationRecord],
}

/// Project the decoded design records of `ir` into its v11 design layer, and
/// add to `losses` what the projection drops. Returns the faces that the
/// part's selection records name.
///
/// A part whose decode reads no feature tree and transfers no feature or
/// parameter states no design record. The scope's bodies are stated
/// unproduced once the root lists them ([`state_unproduced`]).
pub(crate) fn project<'n>(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    native: &'n CatiaNative,
    scope: &ModelingGraphScope,
    records: &Records<'_, 'n>,
    losses: &mut Vec<LossNote>,
) -> Result<SelectedFaces, CodecError> {
    let mut tree = tree::read(native, scope).unwrap_or_else(|reason| {
        losses.push(CatiaLossCode::DesignTreeRecordsUnstated.note(format!(
            "the part's feature tree is not read ({reason}); its bodies, sets, and their members are not stated"
        )));
        None
    });
    if tree.is_none() && records.operations.is_empty() && records.parameters.is_empty() {
        return Ok(SelectedFaces::new());
    }
    if let Some(tree) = &mut tree {
        tree.expand_templates(records.named);
        let operations = records
            .operations
            .iter()
            .map(|record| &record.id)
            .collect::<BTreeSet<_>>();
        let graph_offset = tree.graph_offset;
        tree.nest(records.named, |entity_id| {
            dimensions::feature_id(graph_offset, entity_id)
                .is_ok_and(|feature| operations.contains(&feature))
        });
    }
    let definition = ir
        .root_definition(ctx, root_definition_id(), ExternalDocument::default())?
        .id
        .clone();
    parameters::project(ctx, ir, records.parameters, &definition)?;
    parameters::programs(ctx, ir, records.programs, &definition)?;
    let active_configuration = match records.table {
        Some(table) => parameters::configurations(ctx, ir, table, &definition)?,
        None => None,
    };
    let mut selected = SelectedFaces::new();
    let (mut facts, owners) = match tree.as_ref() {
        Some(tree) => {
            let read = dimensions::read(
                ctx,
                records,
                native,
                &ir.geometry,
                tree,
                &definition,
                losses,
            )?;
            let count = read.names.entries().len();
            ctx.charge_entities(u64_from_index(count), "name the faces of a CATIA part")?;
            ir.design.names = read.names;
            selected = read.selected;
            (read.facts, read.owners)
        }
        None => (BTreeMap::new(), BTreeMap::new()),
    };
    let roots = history::project(ctx, ir, tree.as_ref(), records, &facts, losses)?;
    let mut rules = ir
        .design
        .features
        .iter()
        .filter_map(|feature| Some(*facts.get_mut(&feature.id)?.operands.rule.take()?))
        .collect::<Vec<_>>();
    ctx.charge_entities(
        u64_from_index(rules.len()),
        "state the sheet-metal rules of a CATIA part",
    )?;
    rules.sort_by(|a, b| a.id.cmp(&b.id));
    ir.design.sheet_metal_rules = rules;
    state_owned(
        &mut ir.design.parameters,
        &records
            .parameters
            .iter()
            .filter(|parameter| parameter.user)
            .map(|parameter| &parameter.id)
            .collect(),
        facts.into_values().flat_map(|fact| fact.parameters),
        owners,
    );
    parameters::own(&mut ir.design, records.parameters);
    bind_constraint_parameters(&mut ir.design, records.constraints, &definition);
    let tolerance_option = cadmpeg_ir::design::names::CodecName::new(
        &cadmpeg_ir::codec_id!("catia"),
        crate::formula::domain::TOLERANCE_OPTION,
    );
    let native_tolerances = tolerance_option.as_ref().map_or(0, |name| {
        ir.design
            .parameters
            .iter()
            .filter(|parameter| parameter.native_options.contains_key(name))
            .count()
    });
    if native_tolerances != 0 {
        losses.push(
            CatiaLossCode::HistoryParameterToleranceNative
                .note(format!(
                    "{native_tolerances} parameter(s) hold a Tolerance property that cannot be \
                     stated as neutral lower-below-upper deviations on a quantity parameter, so \
                     it stays native under catia:tolerance (DI-18)."
                ))
                .with_count(cadmpeg_core::decode::u64_from_index(native_tolerances)),
        );
    }
    if roots.is_empty() && ir.design.parameters.is_empty() {
        return Ok(selected);
    }
    ctx.charge_entities(1, "project the CATIA v11 scope")?;
    ir.design.scopes.push(DesignScope {
        roots,
        active_configuration,
        ..DesignScope::new(definition)
    });
    Ok(selected)
}

/// Relative tolerance when matching a constraint dimension's canonical value to
/// its emitted parameter.
const CONSTRAINT_VALUE_REL_TOL: f64 = 1e-12;

fn bind_constraint_parameters(
    design: &mut cadmpeg_ir::document::Design,
    records: &[ConstraintRecord],
    scope: &ProductDefinitionId,
) {
    let by_id = records
        .iter()
        .filter_map(|record| {
            let value_ref = record.value_ref.as_deref()?;
            Some((record.id.as_str(), (value_ref, record.driven)))
        })
        .collect::<BTreeMap<_, _>>();
    let param_index = design
        .parameters
        .iter()
        .enumerate()
        .map(|(index, parameter)| (parameter.id.clone(), index))
        .collect::<BTreeMap<_, _>>();
    for constraint in &mut design.sketch_constraints {
        let Some(&(value_ref, driven)) = by_id.get(constraint.id.as_str()) else {
            continue;
        };
        let Ok(param_id) =
            neutral_history_id(value_ref, &cadmpeg_ir::identity_component!("parameter"))
        else {
            continue;
        };
        let param_id = ParameterId::from(param_id);
        let Some(&index) = param_index.get(&param_id) else {
            continue;
        };
        let Some(parameter) = design.parameters.get_mut(index) else {
            continue;
        };
        if parameter.scope != *scope {
            continue;
        }
        let Some(ParameterValue::Number(stored)) = parameter.value else {
            continue;
        };
        let matches = |expected_kind: Quantity, lit: f64| {
            parameter.kind.as_ref() == Some(&ValueKind::Quantity(expected_kind))
                && (stored.get() - lit).abs() <= CONSTRAINT_VALUE_REL_TOL * lit.abs().max(1.0)
        };
        let bound = match &mut constraint.relation {
            SketchRelation::Distance { value, .. }
            | SketchRelation::Length { value, .. }
            | SketchRelation::Radial { value, .. } => match value {
                Dimension::Literal(lit) if matches(Quantity::LENGTH, lit.get()) => {
                    *value = Dimension::Parameter(param_id);
                    true
                }
                _ => false,
            },
            SketchRelation::Angle { value, .. } => match value {
                Dimension::Literal(lit) if matches(Quantity::ANGLE, lit.get()) => {
                    *value = Dimension::Parameter(param_id);
                    true
                }
                _ => false,
            },
            _ => false,
        };
        if bound && driven && is_literal_expression(&parameter.definition) {
            parameter.definition = ParameterDefinition::Driven;
        }
    }
}

fn is_literal_expression(definition: &ParameterDefinition) -> bool {
    match definition {
        ParameterDefinition::Expression(Expression::Neutral(Neutral(node))) => match node {
            Node::Number { .. } => true,
            Node::Unary {
                op: UnaryOp::Negate,
                operand,
            } => matches!(**operand, Node::Number { .. }),
            _ => false,
        },
        _ => false,
    }
}

/// Add the parameters that features own to the document's `parameters`. A
/// parameter that a relation reads or drives is in both: it keeps its
/// definition and takes the place that its first owner gives it. `owners` holds
/// the features of the values that no feature lists. A `user` parameter has no
/// owner. The parameters without an owner keep their order.
fn state_owned(
    parameters: &mut Vec<DesignParameter>,
    user: &BTreeSet<&ParameterId>,
    owned: impl Iterator<Item = DesignParameter>,
    mut owners: BTreeMap<ParameterId, FeatureId>,
) {
    let mut stated = std::mem::take(parameters)
        .into_iter()
        .map(|parameter| (parameter.id.clone(), parameter))
        .collect::<BTreeMap<_, _>>();
    for parameter in owned.filter(|parameter| !user.contains(&parameter.id)) {
        match stated.entry(parameter.id.clone()) {
            Entry::Vacant(entry) => {
                entry.insert(parameter);
            }
            Entry::Occupied(mut entry) if entry.get().owner.is_none() => {
                let stated = entry.get_mut();
                stated.owner = parameter.owner;
                stated.position = parameter.position;
                stated.name = parameter.name;
            }
            Entry::Occupied(_) => {}
        }
    }
    for parameter in stated.values_mut().filter(|it| it.owner.is_none()) {
        if let Some(feature) = owners.remove(&parameter.id) {
            parameter.owner = Some(ParameterOwner::Feature(feature));
            parameter.position = None;
        }
    }
    let mut unowned = stated
        .values_mut()
        .filter(|parameter| parameter.owner.is_none())
        .filter_map(|parameter| parameter.position.as_mut())
        .collect::<Vec<_>>();
    unowned.sort_unstable();
    for (position, stated) in (0..).zip(unowned) {
        *stated = position;
    }
    parameters.extend(stated.into_values());
}

/// Mark each stated parameter's definition, kind and stored value derived.
///
/// # Errors
///
/// A resource refusal while the overrides are stated.
pub(crate) fn mark_parameter_exactness(
    ir: &CadIr,
    annotations: &mut AnnotationBuilder,
) -> Result<(), CodecError> {
    for parameter in &ir.design.parameters {
        let key = &parameter.id;
        if parameter.kind.is_some() {
            annotations.field_exactness(key, "kind", cadmpeg_ir::Exactness::Derived)?;
        }
        annotations.field_exactness(key, "definition", cadmpeg_ir::Exactness::Derived)?;
        if parameter.value.is_some() {
            annotations.field_exactness(key, "value", cadmpeg_ir::Exactness::Derived)?;
        }
    }
    Ok(())
}

/// Marks the Boolean the projection infers for a body's first solid feature.
///
/// # Errors
///
/// A resource refusal while the overrides are stated.
pub(crate) fn mark_inferred_booleans(
    ir: &CadIr,
    annotations: &mut AnnotationBuilder,
) -> Result<(), CodecError> {
    for feature in &ir.design.features {
        if let Some(field) = operations::inferred_boolean(&feature.definition.operation) {
            annotations.field_exactness(&feature.id, field, cadmpeg_ir::Exactness::Inferred)?;
        }
    }
    Ok(())
}

/// State the current state of each body whose stored result the decoder
/// reads, then list as unproduced each body of a definition the scope spans
/// that no current state holds (§5.5). Returns the losses that name the
/// unread results and the unstated face names.
pub(crate) fn state_unproduced(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    token: cadmpeg_ir::native::NativeToken,
    origins: current::Origins<'_>,
) -> Result<Vec<LossNote>, CodecError> {
    let assigned = current::assign(ir, token, origins);
    let mut losses = Vec::from_iter(unbuilt::settle(ctx, ir)?);
    losses.extend(names::settle(ir)?);
    losses.extend(stored_losses(ir, &assigned.by_count));
    let Some(scope) = ir.design.scopes.first() else {
        return Ok(losses);
    };
    let unproduced = ir.unproduced_bodies(scope);
    if unproduced.is_empty() {
        return Ok(losses);
    }
    let count = unproduced.len();
    ir.design.scopes[0].unproduced = unproduced;
    losses.push(CatiaLossCode::HistoryFeaturesUnread.note(format!(
        "no feature result of the part is read; {count} body(ies) of its scope are unproduced"
    )));
    Ok(losses)
}

/// The losses of the stored results: those whose body follows from the count of
/// solids, `by_count`, and those that name no body.
fn stored_losses(ir: &CadIr, by_count: &[FeatureId]) -> Vec<LossNote> {
    let by_count = by_count
        .iter()
        .map(|feature| feature.as_str().to_owned())
        .collect::<Vec<_>>();
    let unlinked = ir
        .design
        .features
        .iter()
        .filter(|feature| {
            matches!(
                feature.definition.operation,
                FeatureOperation::Stored { bodies: None, .. }
            )
        })
        .map(|feature| feature.id.as_str().to_owned())
        .collect::<Vec<_>>();
    [
        (
            by_count,
            CatiaLossCode::DesignStoredResultAssumed,
            "stored result(s) are stated as the one solid of the part, which no record joins to them",
        ),
        (
            unlinked,
            CatiaLossCode::DesignStoredResultUnlinked,
            "stored result(s) name no body: the part transfers no body of the state right after them",
        ),
    ]
    .into_iter()
    .filter(|(features, _, _)| !features.is_empty())
    .map(|(features, code, statement)| {
        code.note(format!(
            "{} {statement}: {}",
            features.len(),
            identity_statement(&features),
        ))
    })
    .collect()
}

/// The id of the document's root definition.
pub(crate) fn root_definition_id() -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("catia", "model", "product-definition"),
        cadmpeg_ir::identity_key!("root"),
    )
}

#[cfg(test)]
mod tests;
