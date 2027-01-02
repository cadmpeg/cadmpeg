// SPDX-License-Identifier: Apache-2.0
//! The v11 design layer of a CATIA part, projected from the decoded records:
//! its feature tree (§5.2), its features and sketches (§6.1, §6.2), and its
//! parameters.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::text::NamedCount;
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::AnnotationBuilder;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::expr::{Expression, Neutral, Node, UnaryOp};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::{ContainerId, FeatureId, ParameterId};
use cadmpeg_ir::design::ops::sketch::SketchRelation;
use cadmpeg_ir::design::parameter::{
    DesignParameter, ParameterDefinition, ParameterOwner, ParameterValue,
};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::ids::{FaceId, ProductDefinitionId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;
use cadmpeg_ir::ExternalDocument;

use crate::classes;
use crate::container::scene_tree::Symbol;
use crate::families::stored_elements::StoredElement;
use crate::formula::record::{Parameter, Program, Table};
use crate::ids::{neutral_container_id, neutral_parameter_id};
use crate::loss::CatiaLossCode;
use crate::naming_report::NamingReports;
use crate::native::feature_tree::{feature_container_id, BODY_CLASSES};
use crate::native::named_records::{NamedRecord, NamedRecords};
use crate::native::named_value::{named_value, StoredValue};
use crate::native::CatiaNative;
use crate::object_graph::ModelingGraphScope;
use crate::operation::Record as OperationRecord;
use crate::pmi::geometric_tolerance::aspect::SelectedTargets;
use crate::sketch_record::ConstraintRecord;

mod binding;
pub(crate) mod current;
mod datums;
mod definitions;
pub(crate) mod dimensions;
pub(crate) mod history;
mod names;
mod operands;
mod operations;
mod parameters;
mod pattern_runs;
pub(crate) mod placements;
pub(crate) mod producers;
mod selections;
mod sketches;
mod tree;
mod unbuilt;

pub(crate) type SelectedFaces = BTreeMap<String, Vec<FaceId>>;

pub(crate) struct Records<'a, 'n> {
    pub(crate) named: &'a NamedRecords<'n>,
    pub(crate) reports: &'a NamingReports,
    pub(crate) elements: &'a BTreeMap<u32, Vec<StoredElement>>,
    pub(crate) symbols: &'a BTreeMap<u32, Symbol>,
    pub(crate) parameters: &'a [Parameter],
    pub(crate) programs: &'a [Program],
    pub(crate) table: Option<&'a Table>,
    pub(crate) constraints: &'a [ConstraintRecord],
    pub(crate) operations: &'a [OperationRecord],
    pub(crate) stale: &'a StaleRecords,
}

/// The current geometry that the stored selections of the part name, by the
/// record key of the selection.
#[derive(Default)]
pub(crate) struct Selections {
    pub(crate) faces: SelectedFaces,
    pub(crate) targets: SelectedTargets,
}

pub(crate) fn project<'n>(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    native: &'n CatiaNative,
    scope: &ModelingGraphScope,
    records: &Records<'_, 'n>,
    losses: &mut Vec<LossNote>,
) -> Result<Selections, CodecError> {
    let mut tree = tree::read(native, scope).unwrap_or_else(|reason| {
        losses.push(CatiaLossCode::DesignTreeRecordsUnstated.note(format!(
            "the part's feature tree is not read ({reason}); its bodies, sets, and their members are not stated"
        )));
        None
    });
    if tree.is_none() && records.operations.is_empty() && records.parameters.is_empty() {
        return Ok(Selections::default());
    }
    if let Some(tree) = &mut tree {
        tree.expand_templates(records.named);
        let operations = records
            .operations
            .iter()
            .map(|record| &record.id)
            .collect::<BTreeSet<_>>();
        let sketch_ops = records
            .operations
            .iter()
            .filter(|record| matches!(record.operation, crate::operation::Operation::Sketch(_)))
            .map(|record| &record.id)
            .collect::<BTreeSet<_>>();
        let graph_offset = tree.graph_offset;
        tree.nest(
            records.named,
            |entity_id| {
                crate::native::member_feature_id(graph_offset, entity_id)
                    .is_ok_and(|feature| operations.contains(&feature))
            },
            |entity_id| {
                crate::native::member_feature_id(graph_offset, entity_id)
                    .is_ok_and(|feature| sketch_ops.contains(&feature))
            },
        );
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
    let mut selections = Selections::default();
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
            selections = read.selections;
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
    losses.extend(
        cadmpeg_ir::design::ops::sheet_metal::refuse_k_factors_outside_sheet(
            &mut ir.design.sheet_metal_rules,
            &ir.design.parameters,
        )
        .into_iter()
        .map(|refused| CatiaLossCode::DesignSheetMetalReadingAssumed.note(refused)),
    );
    bind_constraint_parameters(&mut ir.design, records.constraints, &definition);
    // A tolerance that no parameter holds is its list, or the pair of an
    // equal one.
    let tolerance_options =
        [crate::formula::domain::TOLERANCE_OPTION, "lower_deviation"].map(|name| {
            cadmpeg_ir::design::names::CodecName::new(&cadmpeg_ir::codec_id!("catia"), name)
        });
    let native_tolerances = ir
        .design
        .parameters
        .iter()
        .filter(|parameter| {
            tolerance_options
                .iter()
                .flatten()
                .any(|name| parameter.native_options.contains_key(name))
        })
        .count();
    if native_tolerances != 0 {
        losses.push(
            CatiaLossCode::HistoryParameterToleranceNative
                .note(format!(
                    "{native_tolerances} parameter(s) hold a Tolerance property that cannot be \
                     stated as neutral lower-below-upper deviations on a quantity parameter, so \
                     it stays native (DI-18): a pair of two numbers under \
                     catia:lower_deviation and catia:upper_deviation, any other under \
                     catia:tolerance."
                ))
                .with_count(cadmpeg_core::decode::u64_from_index(native_tolerances)),
        );
    }
    if roots.is_empty() && ir.design.parameters.is_empty() {
        return Ok(selections);
    }
    ctx.charge_entities(1, "project the CATIA v11 scope")?;
    ir.design.scopes.push(DesignScope {
        roots,
        active_configuration,
        ..DesignScope::new(definition)
    });
    Ok(selections)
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
        let Ok(param_id) = neutral_parameter_id(value_ref) else {
            continue;
        };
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
            SketchRelation::Distance { value, .. } | SketchRelation::Radial { value, .. } => {
                match value {
                    Dimension::Literal(lit) if matches(Quantity::LENGTH, lit.get()) => {
                        *value = Dimension::Parameter(param_id);
                        true
                    }
                    _ => false,
                }
            }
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

/// Stale modeling records whose compact `7C06` prefix sets the update-pending
/// flag `0x04`.
#[derive(Default)]
pub(crate) struct StaleRecords {
    /// Stale `MechanicalTool`, `HybridBody`, `GSMTool`, and `Open_body` containers.
    pub(crate) containers: BTreeSet<ContainerId>,
    /// Stale non-`Solid` body-producing feature records that are not inactive
    /// bypasses.
    pub(crate) solid_features: BTreeSet<String>,
    /// Stale `PRTSketch` and `Sketch` records (both object-record and
    /// design-object IDs, since sketch `native_ref` prefers the design object).
    pub(crate) sketches: BTreeSet<String>,
}

/// Collect the update-pending containers, active solid features, and sketches
/// of `scope`. Bookkeeping, property, `MechanicalPart`, `Solid`, and sketch
/// primitive records are excluded.
pub(crate) fn stale_records(named: &NamedRecords<'_>, scope: &ModelingGraphScope) -> StaleRecords {
    let mut stale = StaleRecords::default();
    for graph in named.graphs().iter().filter(|g| scope.contains(g.id)) {
        for record in named.records(graph) {
            if !record.entity.is_stale() {
                continue;
            }
            let Some(class) = record.entity.compact_class.as_ref() else {
                continue;
            };
            let name = class.name.as_str();
            if BODY_CLASSES.contains(&name) {
                if let Ok(id) = neutral_container_id(&feature_container_id(
                    graph.byte_offset,
                    record.entity.entity_id,
                )) {
                    stale.containers.insert(id);
                }
            } else if classes::is_sketch(name) {
                stale.sketches.insert(record.object.id.clone());
                stale.sketches.insert(crate::native::design_object_id(
                    graph.byte_offset,
                    record.entity.entity_id,
                ));
            } else if current::is_solid_feature(name) && !is_inactive_bypass(named, record) {
                stale.solid_features.insert(record.object.id.clone());
            }
        }
    }
    stale
}

/// Whether `record` is a solid feature whose `Activity` record stores `false`
/// and whose `ResultOUT` field passes `ResultIN` through (DI-23).
pub(super) fn is_inactive_bypass(named: &NamedRecords<'_>, record: &NamedRecord<'_>) -> bool {
    let Some(class) = record.entity.compact_class.as_ref() else {
        return false;
    };
    if !current::is_solid_feature(&class.name) {
        return false;
    }
    if record.fields().field_of("ResultOUT", "ResultIN") != Some(record.entity.entity_id) {
        return false;
    }
    named.target(record, "Activity").is_some_and(|activity| {
        named_value(activity.entity, activity.catalog)
            .is_some_and(|value| value.value == StoredValue::Boolean(false))
    })
}

/// State the current state of each body whose stored result the decoder
/// reads, then list as unproduced each body of a definition the scope spans
/// that no current state holds (§5.5). Returns the losses that name the
/// unread results, the unstated face names, and the stale features, bodies, or
/// sketches.
pub(crate) fn state_unproduced(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    token: cadmpeg_ir::native::NativeToken,
    origins: current::Origins<'_>,
    stale: &StaleRecords,
) -> Result<Vec<LossNote>, CodecError> {
    let assigned = current::assign(ir, token, origins, stale);
    let mut losses = Vec::from_iter(unbuilt::settle(ctx, ir, stale)?);
    losses.extend(names::settle(ctx, ir)?);
    losses.extend(stored_losses(ir, &assigned.by_count));
    losses.extend(stale_loss(ir, stale));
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

fn stale_loss(ir: &CadIr, stale: &StaleRecords) -> Option<LossNote> {
    let mut items = BTreeSet::new();
    let mut stale_feature_ids = BTreeSet::new();
    for feature in &ir.design.features {
        if current::is_stale_feature(feature, stale) {
            stale_feature_ids.insert(&feature.id);
            items.insert(feature.id.as_str().to_owned());
        }
    }
    for sketch in &ir.design.sketches {
        if sketch.solve.status == EvaluationStatus::Stale {
            items.insert(sketch.id.as_str().to_owned());
        }
    }
    for container in &ir.design.containers {
        let id = container.id();
        if stale.containers.contains(id)
            && !current::has_stale_feature(container, |feature| stale_feature_ids.contains(feature))
        {
            items.insert(id.as_str().to_owned());
        }
    }
    if items.is_empty() {
        return None;
    }
    let items = items.into_iter().collect::<Vec<_>>();
    Some(
        CatiaLossCode::DesignStateStale
            .note(format!(
                "{} feature(s), body(ies), or sketch(es) wait for an update (stored geometry may differ from parameters): {}",
                items.len(),
                NamedCount::of(&items),
            ))
            .with_count(u64_from_index(items.len())),
    )
}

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
            NamedCount::of(&features),
        ))
    })
    .collect()
}

pub(crate) fn root_definition_id() -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("catia", "model", "product-definition"),
        cadmpeg_ir::identity_key!("root"),
    )
}

#[cfg(test)]
mod tests;
