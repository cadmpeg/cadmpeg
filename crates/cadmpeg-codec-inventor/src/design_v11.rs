// SPDX-License-Identifier: Apache-2.0
//! The v11 history of an Inventor part.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{Construction, ConstructionInput};
use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback, UnorderedKind};
use cadmpeg_ir::design::dimension::Dimension;
#[cfg(test)]
use cadmpeg_ir::design::evaluation::Evaluation;
use cadmpeg_ir::design::evaluation::{CurrentState, EvaluationStatus};
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::ops::datum::{Datum, DatumElement};
use cadmpeg_ir::design::ops::sheet_metal::{SheetMetal, SheetMetalKind};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::units::Tolerances;
use cadmpeg_ir::CadIr;

use crate::feature::history::WorkGeometryHolder;
use crate::feature::node::{Node, NodeKind, Nodes};
use crate::feature::operation::Operation;
use crate::loss::InventorLossCode;

const AXES_REFUSED: &str =
    "has axes that are not orthonormal within the angular tolerance of the document";

pub(crate) mod assembly;
pub(crate) mod body_producers;
pub(crate) mod evaluations;
pub(crate) mod feature_options;
mod loft;
pub(crate) mod omissions;
mod operations;
pub(crate) mod outputs;
mod parameters;
mod partial_operands;
pub(crate) mod sheet_metal;
mod sketches;
pub(crate) mod step_effects;
mod sweep;

#[derive(Clone, Copy, Default)]
pub(crate) struct ParameterRecords<'a> {
    pub(crate) parameters: &'a [crate::design::PmDcParameter],
    pub(crate) tables: &'a [crate::design::scope::PmDcParameterTable],
}

#[derive(Clone, Copy)]
pub(crate) struct Reads<'a> {
    pub(crate) parameters: &'a [crate::design::ReadParameter],
    pub(crate) sketches: &'a crate::sketch::read::SketchReads,
    pub(crate) nodes: Nodes<'a>,
}

impl Reads<'static> {
    pub(crate) const EMPTY: Self = Self {
        parameters: &[],
        sketches: &crate::sketch::read::SketchReads::EMPTY,
        nodes: Nodes::EMPTY,
    };
}

#[derive(Clone, Copy)]
pub(crate) struct Inventories<'a> {
    pub(crate) features: &'a crate::feature::FeatureInventory,
    pub(crate) spatial: &'a crate::sketch::spatial::Inventory,
}

pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    inventories: Inventories<'_>,
    records: ParameterRecords<'_>,
    reads: Reads<'_>,
    selection_reads: &std::collections::BTreeMap<
        String,
        crate::feature::loft_sweep::ResolvedSelection,
    >,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<(), CodecError> {
    let Inventories { features, spatial } = inventories;
    let parameters = records.parameters;
    let has_rules = !features.sheet_metal_styles.is_empty();
    project_history(ctx, ir, reads, has_rules, losses)?;
    parameters::project(
        ctx,
        ir,
        reads.parameters,
        records,
        &parameters::count_parameters(reads.nodes),
        losses,
    )?;
    losses.extend(sketches::project(ctx, ir, reads)?);
    sketches::spatial::project(ctx, ir, spatial, features, reads.nodes, losses)?;
    finish(
        ctx,
        ir,
        features,
        parameters,
        reads,
        selection_reads,
        losses,
    )
}

pub(in crate::design_v11) struct FinishIndex<'a> {
    pub(in crate::design_v11) sources: HashMap<String, Option<&'a crate::feature::PmDcFeature>>,
    pub(in crate::design_v11) features_by_key:
        HashMap<(&'a str, u32), Option<&'a crate::feature::PmDcFeature>>,
    pub(in crate::design_v11) patterns:
        HashMap<String, Option<&'a crate::feature::PmDcPatternFeature>>,
    pub(in crate::design_v11) properties:
        HashMap<(&'a str, u32), Option<&'a crate::feature::PmDcFeatureProperty>>,
    pub(in crate::design_v11) parameters: crate::design::ParameterIndex<'a>,
    pub(in crate::design_v11) sketches: operations::selections::SketchData<'a>,
}

impl<'a> FinishIndex<'a> {
    pub(in crate::design_v11) fn new(
        features: &'a crate::feature::FeatureInventory,
        parameters: &'a [crate::design::PmDcParameter],
        read_parameters: &'a [crate::design::ReadParameter],
        sketches: operations::selections::SketchData<'a>,
    ) -> Self {
        Self {
            sources: crate::record_identity::records_by_id(&features.features),
            features_by_key: crate::record_identity::record_index(&features.features),
            patterns: crate::record_identity::records_by_id(&features.pattern_features),
            properties: crate::record_identity::record_index(&features.properties),
            parameters: crate::design::ParameterIndex::new(parameters, read_parameters),
            sketches,
        }
    }
}

fn finish(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    features: &crate::feature::FeatureInventory,
    parameters: &[crate::design::PmDcParameter],
    reads: Reads<'_>,
    selection_reads: &std::collections::BTreeMap<
        String,
        crate::feature::loft_sweep::ResolvedSelection,
    >,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<(), CodecError> {
    let arrangements = cadmpeg_ir::design::regions::Arrangements::default();
    let curves = reads.sketches.curve_entities();
    let index = FinishIndex::new(
        features,
        parameters,
        reads.parameters,
        operations::selections::SketchData {
            sketches: &reads.sketches.sketches,
            entities: curves.as_ref(),
            arrangements: Some(&arrangements),
        },
    );
    sheet_metal::project(ctx, ir, features, parameters, &index, losses)?;
    operations::project(ctx, ir, &features.properties, reads.nodes, &index, losses)?;
    loft::project(ctx, ir, features, &index, selection_reads, losses)?;
    sweep::project(ctx, ir, &index, selection_reads, losses)?;
    sheet_metal::attachments::project(ir, features, &index)?;
    losses.extend(sheet_metal::feature_reliefs(ir, features, &index));
    place_current_bodies(ir);
    Ok(())
}

pub(crate) fn unproduced_bodies(ir: &CadIr) -> usize {
    ir.design
        .scopes
        .iter()
        .map(|scope| scope.unproduced.len())
        .sum()
}

fn members_before_rollback<'a>(
    members: &'a [Member],
    rollback: Option<&Rollback>,
) -> Result<&'a [Member], CodecError> {
    rollback
        .map_or(Some(members), |rollback| rollback.built(members))
        .ok_or_else(|| CodecError::malformed("Inventor v11 rollback names no member"))
}

#[cfg(test)]
pub(crate) fn validate_states(
    ir: &CadIr,
    limits: &cadmpeg_core::decode::ResourceLimits,
) -> Vec<cadmpeg_ir::report::check::Finding> {
    let mut findings = Vec::new();
    let mut fail = |message: String, entity: Option<String>| {
        findings.push(cadmpeg_ir::report::check::Finding {
            entity,
            ..cadmpeg_ir::report::check::Finding::new(
                cadmpeg_ir::report::check::Check::NativeLinks,
                cadmpeg_ir::rule_name!("inventor/design_v11.state-admission"),
                cadmpeg_ir::report::Severity::Error,
                message,
            )
        });
    };
    for scope in &ir.design.scopes {
        for current in &scope.current {
            let state = match ir.resolved_current_state(&scope.definition, &current.at) {
                Ok(state) => state,
                Err(error) => {
                    fail(
                        format!("Inventor v11 current state does not resolve: {error}"),
                        Some(scope.definition.as_str().to_owned()),
                    );
                    continue;
                }
            };
            if state
                .owners()
                .values()
                .any(|owner| owner != &scope.definition)
            {
                fail(
                    "Inventor v11 current state holds a body the part does not own".into(),
                    Some(scope.definition.as_str().to_owned()),
                );
            }
        }
    }
    let scoped = |evaluation: &Evaluation| {
        ir.design
            .scopes
            .iter()
            .any(|scope| scope.definition == evaluation.scope)
    };
    ir.evaluation_resolver()
        .resolve_each(limits, scoped, |index, result| {
            if let Err(error) = result {
                fail(
                    format!("Inventor v11 evaluation does not resolve: {error}"),
                    Some(ir.design.evaluations[index].id.as_str().to_owned()),
                );
            }
        });
    findings
}

fn project_history(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    reads: Reads<'_>,
    has_rules: bool,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<(), CodecError> {
    if reads.nodes.nodes.is_empty() && reads.parameters.is_empty() && !has_rules {
        return Ok(());
    }
    let Some(part) = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
    else {
        return Ok(());
    };
    let definition = part.id.clone();
    let mut ordered = reads.nodes.nodes.iter().collect::<Vec<_>>();
    ordered.sort_by_key(|node| (node.ordinal, &node.id));
    let mut roots = Vec::new();
    let mut current = Vec::new();
    for (flat, key) in [(false, "root"), (true, "flat-pattern")] {
        let history = ordered
            .iter()
            .copied()
            .filter(|node| node.flat_pattern == flat && !unplaced_sketch(node))
            .collect::<Vec<_>>();
        if flat && history.is_empty() {
            continue;
        }
        ctx.charge_entities(1, "project Inventor v11 timeline")?;
        let id = ContainerId::mint(format!("inventor:document:timeline#{key}"))
            .map_err(CodecError::malformed)?;
        let members = history
            .iter()
            .map(|node| Member::Feature(node.id.clone()))
            .collect::<Vec<_>>();
        let before = history.iter().position(|node| node.below_end);
        let built = before.unwrap_or(members.len());
        let (rollback, at) = Rollback::built_through(&id, &members, Some(built));
        if !flat {
            current.push(CurrentState::new(at, EvaluationStatus::Current));
        }
        roots.push(id.clone());
        ir.design.containers.push(Container::Ordered {
            name: None,
            id,
            kind: OrderedKind::Timeline,
            members,
            folders: Vec::new(),
            rollback,
            placement: None,
        });
    }
    let unplaced = ordered
        .iter()
        .copied()
        .filter(|node| unplaced_sketch(node))
        .map(|node| Member::Feature(node.id.clone()))
        .collect::<BTreeSet<_>>();
    if !unplaced.is_empty() {
        ctx.charge_entities(1, "project Inventor v11 unplaced sketch group")?;
        let id = ContainerId::mint("inventor:document:group#unplaced-sketches")
            .map_err(CodecError::malformed)?;
        roots.push(id.clone());
        ir.design.containers.push(Container::Unordered {
            name: None,
            id,
            kind: UnorderedKind::Group,
            members: unplaced,
        });
    }
    let mut folders = BTreeMap::<_, BTreeSet<_>>::new();
    for block in &reads.sketches.blocks {
        let Some(folder) = &block.folder else {
            continue;
        };
        ctx.charge_entities(1, "project Inventor v11 sketch block feature")?;
        folders
            .entry(folder)
            .or_default()
            .insert(Member::Feature(block.owner.clone()));
        ir.design.features.push(Feature {
            name: block.name.clone(),
            native_ref: native_record_id(block.native_ref.clone()),
            ..Feature::new(
                block.owner.clone(),
                FeatureDefinition::new(FeatureOperation::Sketch(block.id.clone())),
            )
        });
    }
    for (folder, members) in folders {
        ctx.charge_entities(1, "project Inventor v11 sketch block folder")?;
        let id = ContainerId::mint(format!("inventor:document:group#{}", folder.key))
            .map_err(CodecError::malformed)?;
        roots.push(id.clone());
        ir.design.containers.push(Container::Unordered {
            name: folder.name.clone(),
            id,
            kind: UnorderedKind::Group,
            members,
        });
    }
    for node in ordered {
        ctx.charge_entities(1, "project Inventor v11 feature")?;
        if matches!(&node.kind, NodeKind::WorkPlane(Some(plane)) if !plane.is_orthonormal(&ir.tolerances))
        {
            losses.push(InventorLossCode::FeatureWorkPlaneFrameNative.note(format!(
                "Work plane {} {AXES_REFUSED}; it states no plane.",
                node.id
            )));
        }
        if matches!(&node.kind, NodeKind::WorkFrame(Some(frame)) if !frame.is_orthonormal(&ir.tolerances))
        {
            losses.push(InventorLossCode::FeatureWorkFrameAxesNative.note(format!(
                "User coordinate system {} {AXES_REFUSED}; it states no frame.",
                node.id
            )));
        }
        if matches!(node.kind, NodeKind::FlatPattern) {
            losses.push(
                InventorLossCode::FeatureFlatPatternFixedFaceUnstated.note(format!(
                    "Flat pattern {} has no decoded fixed-face reference; fixed is unstated.",
                    node.id
                )),
            );
        }
        if matches!(&node.kind, NodeKind::Feature(family) if family == crate::feature::FLAT_PATTERN_DEFINITION_KIND)
        {
            losses.push(InventorLossCode::FeatureFlatPatternDefinitionAssumed.note(format!(
                "Flat-pattern definition {} reads as a flat-pattern operation: decoded references do not establish whether it is a settings record or a separate step, and neither reading changes the folded part.",
                node.id
            )));
        }
        let operation = node_operation(node, reads.nodes, &ir.tolerances)?;
        ir.design.features.push(Feature {
            name: node.name.clone(),
            suppressed: node.suppressed.map(Dimension::Literal),
            native_ref: native_record_id(node.record.clone()),
            ..Feature::new(node.id.clone(), FeatureDefinition::new(operation))
        });
    }
    ctx.charge_entities(1, "project Inventor v11 scope")?;
    ir.design.features.sort_by(|a, b| a.id.cmp(&b.id));
    ir.design.containers.sort_by(|a, b| a.id().cmp(b.id()));
    let mut scope = DesignScope {
        roots,
        current,
        ..DesignScope::new(definition)
    };
    scope.unproduced = ir.unproduced_bodies(&scope);
    ir.design.scopes.push(scope);
    Ok(())
}

fn unplaced_sketch(node: &Node) -> bool {
    matches!(node.kind, NodeKind::Sketch) && !node.placed
}

/// Gives each part scope's bodies to its root current state where the
/// history can have made them (§5.5). Runs after the last operation stage,
/// because the history is judged by the final operations.
fn place_current_bodies(ir: &mut CadIr) {
    for scope in &mut ir.design.scopes {
        if let Some(state) = scope.current.first_mut() {
            state.bodies.extend(std::mem::take(&mut scope.unproduced));
        }
    }
    ir.separate_unproduced_bodies();
}

fn timeline_of<'ir>(ir: &'ir CadIr, at: &Position) -> Option<&'ir Container> {
    match at {
        Position::Start(id) => ir.design.containers.iter().find(|c| c.id() == id),
        Position::After(member) => {
            ir.design.containers.iter().find(
                |c| matches!(c, Container::Ordered { members, .. } if members.contains(member)),
            )
        }
    }
}

fn native(kind: &str) -> Result<FeatureOperation, CodecError> {
    Ok(FeatureOperation::native(
        cadmpeg_ir::design::names::CodecName::new(&cadmpeg_ir::codec_id!("inventor"), kind)
            .ok_or_else(|| CodecError::malformed("Inventor v11 operation kind is blank"))?,
    ))
}

fn holder_options(holder: WorkGeometryHolder, shown: Option<bool>) -> NativeOptions {
    let mut options = match holder {
        WorkGeometryHolder::User => BTreeMap::new(),
        WorkGeometryHolder::OriginFolder => BTreeMap::from([(
            cadmpeg_ir::codec_name!("inventor:origin_folder"),
            NativeOption::Bool(Dimension::Literal(true)),
        )]),
        WorkGeometryHolder::CoordinateSystem => BTreeMap::from([(
            cadmpeg_ir::codec_name!("inventor:coordinate_system"),
            NativeOption::Bool(Dimension::Literal(true)),
        )]),
    };
    if let Some(shown) = shown {
        options.insert(
            cadmpeg_ir::codec_name!("inventor:work_item_shown"),
            NativeOption::Bool(Dimension::Literal(shown)),
        );
    }
    options
}

fn work_inputs(
    ids: &[cadmpeg_ir::design::ids::FeatureId],
) -> Result<Vec<ConstructionInput>, CodecError> {
    ids.iter()
        .map(|id| operations::datum_feature(id).map_err(CodecError::malformed))
        .collect()
}

fn stored_datum(
    element: DatumElement,
    holder: WorkGeometryHolder,
    shown: Option<bool>,
) -> FeatureOperation {
    FeatureOperation::Datum(Box::new(Datum {
        native_options: holder_options(holder, shown),
        ..Datum::new(element)
    }))
}

fn node_operation(
    node: &Node,
    nodes: Nodes<'_>,
    tolerances: &Tolerances,
) -> Result<FeatureOperation, CodecError> {
    let recorded = node.operation(nodes.operations);
    if let Some(family) = recorded.and_then(Operation::family) {
        return Ok(FeatureOperation::unresolved(family));
    }
    match &node.kind {
        NodeKind::Sketch => Ok(FeatureOperation::unresolved(OperationFamily::Sketch)),
        NodeKind::WorkPlane(Some(plane)) if plane.is_orthonormal(tolerances) => Ok(stored_datum(
            DatumElement::Plane(Construction {
                inputs: work_inputs(&node.inputs)?,
                after: Vec::new(),
                solution: None,
                mode: None,
                resolved: Some(plane.clone()),
                resolved_in: BTreeMap::default(),
            }),
            node.holder,
            node.shown,
        )),
        NodeKind::WorkPlane(_) => Ok(FeatureOperation::unresolved(OperationFamily::Datum)),
        NodeKind::WorkAxis(Some(axis)) => Ok(stored_datum(
            DatumElement::Axis(Construction {
                inputs: work_inputs(&node.inputs)?,
                after: Vec::new(),
                solution: None,
                mode: None,
                resolved: Some(axis.clone()),
                resolved_in: BTreeMap::default(),
            }),
            node.holder,
            node.shown,
        )),
        NodeKind::WorkAxis(None) => Ok(FeatureOperation::unresolved(OperationFamily::Datum)),
        NodeKind::WorkPoint(Some(point)) => Ok(stored_datum(
            DatumElement::Points(vec![Construction {
                inputs: work_inputs(&node.inputs)?,
                after: Vec::new(),
                solution: None,
                mode: None,
                resolved: Some(*point),
                resolved_in: BTreeMap::default(),
            }]),
            node.holder,
            node.shown,
        )),
        NodeKind::WorkPoint(None) => Ok(FeatureOperation::unresolved(OperationFamily::Datum)),
        NodeKind::WorkFrame(Some(frame)) if frame.is_orthonormal(tolerances) => Ok(stored_datum(
            DatumElement::Frame(Construction {
                inputs: Vec::new(),
                after: Vec::new(),
                solution: None,
                mode: None,
                resolved: Some(frame.clone()),
                resolved_in: BTreeMap::default(),
            }),
            node.holder,
            None,
        )),
        NodeKind::WorkFrame(_) => Ok(FeatureOperation::unresolved(OperationFamily::Datum)),
        NodeKind::Feature(family) if family == crate::feature::face_draft::KIND => {
            Ok(FeatureOperation::unresolved(OperationFamily::Draft))
        }
        NodeKind::Feature(family) if family != crate::feature::FLAT_PATTERN_DEFINITION_KIND => {
            native(family)
        }
        NodeKind::Feature(_) | NodeKind::FlatPattern => Ok(FeatureOperation::SheetMetal(Box::new(
            SheetMetal::new(SheetMetalKind::FlatPattern { fixed: None }),
        ))),
    }
}

#[cfg(test)]
mod tests;
