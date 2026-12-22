// SPDX-License-Identifier: Apache-2.0
//! The v11 history of an Inventor part.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{Construction, ConstructionInput};
use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback, UnorderedKind};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::edit::state_view::{ResolvedState, StateResolutionError};
use cadmpeg_ir::design::evaluation::{CurrentState, EvaluationStatus, StateBase};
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

/// Why a resolved plane or frame is left out.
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
pub(crate) mod sheet_metal;
mod sketches;
pub(crate) mod step_effects;
mod sweep;

/// The native records the parameters of a part project from.
#[derive(Clone, Copy, Default)]
pub(crate) struct ParameterRecords<'a> {
    pub(crate) parameters: &'a [crate::design::PmDcParameter],
    pub(crate) tables: &'a [crate::design::scope::PmDcParameterTable],
}

/// Parameters, sketches, history nodes, and operations just read from the
/// part's records.
#[derive(Clone, Copy)]
pub(crate) struct Reads<'a> {
    pub(crate) parameters: &'a [crate::design::ReadParameter],
    pub(crate) sketches: &'a crate::sketch::read::SketchReads,
    /// The history nodes, and the operation records keyed by their record id.
    pub(crate) nodes: Nodes<'a>,
}

impl Reads<'static> {
    /// Nothing read. A test that builds nothing passes this.
    pub(crate) const EMPTY: Self = Self {
        parameters: &[],
        sketches: &crate::sketch::read::SketchReads::EMPTY,
        nodes: Nodes::EMPTY,
    };
}

/// The feature and spatial-sketch inventories of one design segment.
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
    parameters::project(ctx, ir, reads.parameters, records)?;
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
    sheet_metal::project(ctx, ir, features, parameters, reads.parameters, losses)?;
    operations::project(
        ctx,
        ir,
        operations::Records {
            features: &features.features,
            patterns: &features.pattern_features,
            properties: &features.properties,
        },
        parameters,
        reads,
        losses,
    )?;
    loft::project(
        ctx,
        ir,
        features,
        parameters,
        reads,
        selection_reads,
        losses,
    )?;
    sweep::project(
        ctx,
        ir,
        features,
        parameters,
        reads,
        selection_reads,
        losses,
    )?;
    sheet_metal::attachments::project(ir, features, reads.nodes.operations)?;
    losses.extend(sheet_metal::feature_reliefs(
        ir,
        features,
        parameters,
        reads.parameters,
    ));
    place_current_bodies(ir)
}

pub(crate) fn unproduced_bodies(ir: &CadIr) -> usize {
    ir.design
        .scopes
        .iter()
        .map(|scope| scope.unproduced.len())
        .sum()
}

/// The members of an ordered container before its rollback.
fn members_before_rollback<'a>(
    members: &'a [Member],
    rollback: Option<&Rollback>,
) -> Result<&'a [Member], CodecError> {
    let end = match rollback {
        None | Some(Rollback::End) => members.len(),
        Some(Rollback::Before(member)) => members
            .iter()
            .position(|candidate| candidate == member)
            .ok_or_else(|| CodecError::malformed("Inventor v11 rollback names no member"))?,
    };
    Ok(&members[..end])
}

/// Whether a member before the rollback of `timeline` can change a state
/// (§5.4), so that the member produces the timeline's current bodies (§5.5).
pub(crate) fn timeline_produces(ir: &CadIr, timeline: &Container) -> Result<bool, CodecError> {
    let Container::Ordered {
        members, rollback, ..
    } = timeline
    else {
        return Ok(false);
    };
    for member in members_before_rollback(members, rollback.as_ref())? {
        let Member::Feature(id) = member else {
            continue;
        };
        if !ir
            .is_stateless(id, None)
            .map_err(|error| CodecError::malformed(error.to_string()))?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Resolve every evaluation once, walking each chain from its base outward.
///
/// [`CadIr::resolved_evaluation_state`](cadmpeg_ir::CadIr::resolved_evaluation_state)
/// builds a session with no retained parent, so each call replays the chain
/// from the current state. A history of length `n` then applies `O(n²)`
/// deltas. One session keeps the parent, and resolving a state only after
/// its base applies that state's own delta.
pub(crate) fn for_each_resolved_evaluation(
    ir: &CadIr,
    limits: &cadmpeg_core::decode::ResourceLimits,
    mut visit: impl FnMut(usize, Result<ResolvedState, StateResolutionError>),
) {
    let mut resolver = ir.evaluation_resolver();
    let count = ir.design.evaluations.len();
    let mut id_at = HashMap::with_capacity(count);
    for (index, evaluation) in ir.design.evaluations.iter().enumerate() {
        id_at.entry(evaluation.id.as_str()).or_insert(index);
    }
    let bases = ir
        .design
        .evaluations
        .iter()
        .map(
            |evaluation| match evaluation.content.as_ref().map(|content| &content.base) {
                Some(StateBase::Evaluation(base)) => id_at
                    .get(base.as_str())
                    .map_or(Base::Unresolved, |&index| Base::Evaluation(index)),
                _ => Base::Root,
            },
        )
        .collect::<Vec<_>>();
    let passes = resolution_passes(&bases);
    let mut order: Vec<usize> = (0..count).collect();
    order.sort_by_key(|&index| (passes[index], index));
    for index in order {
        visit(
            index,
            resolver.resolve(&ir.design.evaluations[index].id, limits),
        );
    }
}

/// What the state of an evaluation builds on.
#[derive(Clone, Copy)]
enum Base {
    /// No other evaluation.
    Root,
    /// The evaluation at this index.
    Evaluation(usize),
    /// An evaluation the document does not hold.
    Unresolved,
}

/// The pass over the evaluations, in index order, that finds the base of each
/// one resolved. A base later in the arena resolves one pass earlier than its
/// dependents. An evaluation whose chain has no root takes [`usize::MAX`].
fn resolution_passes(bases: &[Base]) -> Vec<usize> {
    const ROOTLESS: usize = usize::MAX;
    let mut passes = vec![None; bases.len()];
    let mut chain = Vec::new();
    for start in 0..bases.len() {
        let mut index = start;
        let mut pass = loop {
            if let Some(pass) = passes[index] {
                break pass;
            }
            // An open chain that meets itself is a cycle.
            passes[index] = Some(ROOTLESS);
            chain.push(index);
            match bases[index] {
                Base::Root => break 0,
                Base::Evaluation(base) => index = base,
                Base::Unresolved => break ROOTLESS,
            }
        };
        while let Some(index) = chain.pop() {
            if let Base::Evaluation(base) = bases[index] {
                if pass != ROOTLESS && base > index {
                    pass += 1;
                }
            }
            passes[index] = Some(pass);
        }
    }
    passes
        .into_iter()
        .map(|pass| pass.unwrap_or(ROOTLESS))
        .collect()
}

/// Checks each part scope's states through the IR's checked state resolver:
/// every current state and evaluation resolves, and the part owns every
/// body of a current state's extent.
pub(crate) fn validate_states(
    ir: &CadIr,
    limits: &cadmpeg_core::decode::ResourceLimits,
) -> Vec<cadmpeg_ir::report::check::Finding> {
    let mut findings = Vec::new();
    let mut fail = |message: String, entity: Option<String>| {
        findings.push(cadmpeg_ir::report::check::Finding {
            check: cadmpeg_ir::report::check::Check::NativeLinks,
            rule: cadmpeg_ir::rule_name!("inventor/design_v11.state-admission"),
            severity: cadmpeg_ir::report::Severity::Error,
            message,
            entity,
            related: Vec::new(),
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
    for_each_resolved_evaluation(ir, limits, |index, result| {
        let Err(error) = result else {
            return;
        };
        let evaluation = &ir.design.evaluations[index];
        if ir
            .design
            .scopes
            .iter()
            .all(|scope| scope.definition != evaluation.scope)
        {
            return;
        }
        fail(
            format!("Inventor v11 evaluation does not resolve: {error}"),
            Some(evaluation.id.as_str().to_owned()),
        );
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
    // A part without features, parameters, or sheet-metal rules has no
    // design history, so it gets no scope or timeline.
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
    let owned_bodies = part.bodies.iter().collect::<BTreeSet<_>>();
    let mut ordered = reads.nodes.nodes.iter().collect::<Vec<_>>();
    ordered.sort_by_key(|node| (node.ordinal, &node.id));
    let mut owned = ir
        .geometry
        .bodies
        .iter()
        .filter(|body| owned_bodies.contains(&body.id))
        .map(|body| body.id.clone())
        .collect::<Vec<_>>();
    owned.sort();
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
        let rollback = before.map_or(Rollback::End, |index| {
            Rollback::Before(members[index].clone())
        });
        if !flat {
            let count = before.unwrap_or(members.len());
            let at = count.checked_sub(1).map_or_else(
                || Position::Start(id.clone()),
                |index| Position::After(members[index].clone()),
            );
            current.push(CurrentState {
                at,
                bodies: Vec::new(),
                poses: BTreeMap::default(),
                status: EvaluationStatus::Current,
                native_ref: None,
            });
        }
        roots.push(id.clone());
        ir.design.containers.push(Container::Ordered {
            name: None,
            id,
            kind: OrderedKind::Timeline,
            members,
            folders: Vec::new(),
            rollback: Some(rollback),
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
            unstated: None,
            id: node.id.clone(),
            name: node.name.clone(),
            suppressed: node.suppressed.map(Dimension::Literal),
            definition: FeatureDefinition {
                operation,
                assembly: None,
                refine: None,
                fuzzy_tolerance: None,
            },
            placement: None,
            component: None,
            driven_by: None,
            native_ref: native_record_id(node.record.clone()),
        });
    }
    ctx.charge_entities(1, "project Inventor v11 scope")?;
    ir.design.features.sort_by(|a, b| a.id.cmp(&b.id));
    ir.design.containers.sort_by(|a, b| a.id().cmp(b.id()));
    let unproduced = owned.into_iter().collect();
    ir.design.scopes.push(DesignScope {
        definition,
        roots,
        active_configuration: None,
        active_arrangements: BTreeSet::default(),
        occurrences: BTreeMap::default(),
        current,
        unproduced,
        unstated: None,
    });
    Ok(())
}

/// A sketch without a stored history position belongs to an unordered group.
fn unplaced_sketch(node: &Node) -> bool {
    matches!(node.kind, NodeKind::Sketch) && !node.placed
}

/// Moves each part scope's bodies from `unproduced` to its root current
/// state when a member of the root timeline before its rollback can change a
/// state (§5.5). Runs after the last operation stage, because the predicate
/// reads the final operations.
fn place_current_bodies(ir: &mut CadIr) -> Result<(), CodecError> {
    for index in 0..ir.design.scopes.len() {
        let Some(at) = ir.design.scopes[index]
            .current
            .first()
            .map(|state| state.at.clone())
        else {
            continue;
        };
        let produces = match timeline_of(ir, &at) {
            Some(timeline) => timeline_produces(ir, timeline)?,
            None => false,
        };
        if produces {
            let scope = &mut ir.design.scopes[index];
            let bodies = std::mem::take(&mut scope.unproduced);
            if let Some(state) = scope.current.first_mut() {
                state.bodies = bodies.into_iter().collect();
            }
        }
    }
    Ok(())
}

/// The ordered container that holds the position `at`.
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
    Ok(FeatureOperation::Native {
        kind: cadmpeg_ir::design::names::CodecName::new(&cadmpeg_ir::codec_id!("inventor"), kind)
            .ok_or_else(|| CodecError::malformed("Inventor v11 operation kind is blank"))?,
        marker: None,
        native_options: BTreeMap::default(),
        source_settings: BTreeMap::default(),
    })
}

/// The native options that state the folder holding a work-geometry datum
/// and its shown state.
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

/// The construction inputs of a work item: a pick on each datum feature its
/// label lists as the work geometry it is built from, with no determined role.
fn work_inputs(
    ids: &[cadmpeg_ir::design::ids::FeatureId],
) -> Result<Vec<ConstructionInput>, CodecError> {
    ids.iter()
        .map(|id| operations::datum_feature(id).map_err(CodecError::malformed))
        .collect()
}

/// A datum feature whose construction states its stored value, the work
/// geometry its label lists as inputs, and its shown state.
fn stored_datum(
    element: DatumElement,
    holder: WorkGeometryHolder,
    shown: Option<bool>,
) -> FeatureOperation {
    FeatureOperation::Datum(Box::new(Datum {
        element,
        link: None,
        native_options: holder_options(holder, shown),
        source_settings: BTreeMap::default(),
    }))
}

/// The operation of a history node that its own record states: a work plane,
/// work axis, work point, or user coordinate system, or the native family of
/// a record without read operands. A sketch takes its statement from the
/// sketch read, and a feature with an operation record from that record.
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
        NodeKind::Feature(_) | NodeKind::FlatPattern => {
            Ok(FeatureOperation::SheetMetal(Box::new(SheetMetal {
                kind: SheetMetalKind::FlatPattern { fixed: None },
                native_options: BTreeMap::default(),
                source_settings: BTreeMap::default(),
            })))
        }
    }
}

#[cfg(test)]
mod tests;
