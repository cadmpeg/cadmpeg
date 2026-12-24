// SPDX-License-Identifier: Apache-2.0
//! Bind resolved Fusion B-rep picks to the entities of their stored entering
//! states (§5.8).
//!
//! Feature projection runs before the stored-state walk, so B-rep body, face,
//! and edge operands initially emit `PickTarget::Native` with `resolved: None`
//! even when the decoder already resolved their ASM historical slots. After
//! `states::project` adds the scope's evaluations, this pass resolves each
//! pick's ASM slot against the live entity set of its anchored state and
//! populates `Picked.resolved` with derived or inferred exactness annotations.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::{Arc, OnceLock};

use crate::history_records::fast_map::FastMap;
use cadmpeg_core::CodecError;

type FastSet<T> = HashSet<T, cadmpeg_ir::index::FastBuildHasher>;
use cadmpeg_ir::design::construction::{Construction, ConstructionKind, InputReference};
use cadmpeg_ir::design::container::{Container, Rollback};
use cadmpeg_ir::design::evaluation::StateBase;
use cadmpeg_ir::design::feature::{FeatureOperation, StoredOrigin};
use cadmpeg_ir::design::ids::{ConfigurationId, ContainerId, FeatureId};
use cadmpeg_ir::design::names::{NameKind, NativeNameValue, TopoName};
use cadmpeg_ir::design::ops::body::{
    Kept, PatternSeeds, PieceForm, SplitMode, SplitTool, TransformStep,
};
use cadmpeg_ir::design::ops::datum::DatumElement;
use cadmpeg_ir::design::ops::dressup::{FilletSet, HolePositions, RoundSide};
use cadmpeg_ir::design::ops::shared::{Limit, Locus, PatternLayout, Span};
use cadmpeg_ir::design::ops::sheet_metal::{FlangeHeight, SheetMetalKind};
use cadmpeg_ir::design::ops::surface::{
    CircleMode, FaceReference, ImplicitSection, LineMode, PatchBounds, PatchEdge,
};
use cadmpeg_ir::design::ops::swept::{
    ExtrudeOrigin, HelicalSection, HelixStart, PointCondition, PointSection, Seam, Section,
    SectionForm, Spine, SpineLimits, SweepControls, SweepOrientation, SweepSection,
};
use cadmpeg_ir::design::options::{
    Boolean, NativeOption, NativeOptions, ProfileRef, SolidOutput, Targets,
};
use cadmpeg_ir::design::refs::{EntityRef, Evaluated, Member, Position, RecordRef};
use cadmpeg_ir::design::selection::{
    Anchor, Keyed, MemberOrder, Members, Ordered, PickResolution, PickTarget, Picked, Picks,
    Selection, SelectionRule, UnresolvedPick, UnresolvedPickReason, Witness,
};
use cadmpeg_ir::document::{CadIr, Topology};
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::{
    parallel, InlineCurve, InlineSurface, SolvedCurveGeometry, SolvedSurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PointId, ProductDefinitionId, SurfaceId,
    VertexId,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::{FaceLoops, LoopBoundary, Sense};
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};
use cadmpeg_ir::Exactness;

use self::tail_slots::{TailBodies, TailSlot};
use super::exactness::{self, Mark, MarkOwner};
use super::records::Records;
use super::unresolved_reason;
use crate::design::decode::body_reference_tails::TailBodyNodes;
use crate::history::face_resolution::historical_brep_source;
use crate::ids::native_stream;
use crate::loss::F3dLossCode;
use crate::records::feature::datum_input::{DesignDatumEntity, DesignDatumEntityKind};
use crate::records::topology::construction::{
    DesignConstructionOperandGroup, DesignGroupEntity, DesignMemberEvidence,
    DesignUnresolvedMember, DesignUnresolvedMemberReason,
};
use cadmpeg_core::collections::unique_values;

mod body_identity;
mod consumed_slots;
mod tail_slots;

/// What the picks of a scope read beside its records.
#[derive(Clone, Copy)]
pub(crate) struct Inputs<'a> {
    /// The ASM history of each parameter scope that binds one, by scope id.
    pub(crate) scope_histories: &'a HashMap<String, String>,
    /// The body browser nodes of the whole-body reference tails.
    pub(crate) body_tails: &'a [TailBodyNodes],
    /// The Move Face features whose faces the history binding selects.
    pub(crate) bound_move_faces: &'a BTreeSet<FeatureId>,
}

/// Shared geometry and reachability index reused across scopes when `ir.geometry` is static.
pub(crate) struct SharedBaseGeometry {
    base: OwnedBaseTopo,
    reach: OwnedReach,
}

impl SharedBaseGeometry {
    pub(crate) fn new(geometry: &Topology) -> Self {
        if cadmpeg_core::parallelism() > 1 && geometry.faces.len() + geometry.edges.len() >= 1024 {
            let (base, reach) = crate::scoped::join(
                true,
                || OwnedBaseTopo::from_topology(geometry),
                || OwnedReach::from_topology(geometry),
            );
            return Self { base, reach };
        }
        Self {
            base: OwnedBaseTopo::from_topology(geometry),
            reach: OwnedReach::from_topology(geometry),
        }
    }
}

/// Populate `Picked.resolved` on features of `scope_definition` whose picks
/// anchor in a stored state of `ir` and whose ASM slots are already resolved in
/// `records`. Returns the features whose picks the resolution changed and
/// whose operation then states no operand field in native terms alone.
#[cfg(test)]
pub(crate) fn resolve(
    ir: &mut CadIr,
    records: &Records,
    scope_definition: &ProductDefinitionId,
    inputs: &Inputs<'_>,
    marks: &mut Vec<Mark>,
    losses: &mut Vec<LossNote>,
) -> Result<BTreeSet<FeatureId>, CodecError> {
    resolve_inner(
        ir,
        None,
        records,
        scope_definition,
        (inputs, &BTreeMap::new()),
        marks,
        losses,
    )
}

/// [`resolve`] with `(blob_name, asm_body_key)` mappings resolved from
/// history heads.
pub(crate) fn resolve_with_head_consumed(
    ir: &mut CadIr,
    records: &Records,
    scope_definition: &ProductDefinitionId,
    inputs: &Inputs<'_>,
    head_consumed: &BTreeMap<(String, u64), BodyId>,
    marks: &mut Vec<Mark>,
    losses: &mut Vec<LossNote>,
) -> Result<BTreeSet<FeatureId>, CodecError> {
    resolve_inner(
        ir,
        None,
        records,
        scope_definition,
        (inputs, head_consumed),
        marks,
        losses,
    )
}

/// [`resolve`] reusing a caller-owned [`SharedBaseGeometry`] built once from
/// `ir.geometry`.
#[cfg(test)]
pub(crate) fn resolve_with_base(
    ir: &mut CadIr,
    base: &SharedBaseGeometry,
    records: &Records,
    scope_definition: &ProductDefinitionId,
    inputs: &Inputs<'_>,
    marks: &mut Vec<Mark>,
    losses: &mut Vec<LossNote>,
) -> Result<BTreeSet<FeatureId>, CodecError> {
    resolve_inner(
        ir,
        Some(base),
        records,
        scope_definition,
        (inputs, &BTreeMap::new()),
        marks,
        losses,
    )
}

/// [`resolve_with_head_consumed`] reusing a caller-owned [`SharedBaseGeometry`]
/// built once from `ir.geometry`.
pub(crate) fn resolve_with_base_and_head_consumed(
    ir: &mut CadIr,
    base: &SharedBaseGeometry,
    records: &Records,
    scope_definition: &ProductDefinitionId,
    inputs: (&Inputs<'_>, &BTreeMap<(String, u64), BodyId>),
    marks: &mut Vec<Mark>,
    losses: &mut Vec<LossNote>,
) -> Result<BTreeSet<FeatureId>, CodecError> {
    resolve_inner(
        ir,
        Some(base),
        records,
        scope_definition,
        inputs,
        marks,
        losses,
    )
}

type ScopeWalkData = Option<(
    Vec<Mark>,
    Vec<LossNote>,
    Vec<(FeatureId, exactness::Selected)>,
    Vec<FeatureId>,
    Vec<FeatureId>,
    bool,
)>;

type BatchSlot = Result<ScopeWalkData, CodecError>;

/// One scope's pick-resolution inputs for [`resolve_batch_with_base`].
pub(crate) struct ScopePickRequest<'a> {
    pub(crate) scope_definition: &'a ProductDefinitionId,
    pub(crate) inputs: Inputs<'a>,
    pub(crate) head_consumed: &'a BTreeMap<(String, u64), BodyId>,
}

/// One scope's parallel walk result produced by [`walk_batch_with_base`] and
/// applied in request order by [`apply_scope_outcome`].
pub(crate) struct ScopePickOutcome {
    data: ScopeWalkData,
}

/// Walk disjoint scopes in parallel against a single shared base geometry
/// snapshot without mutating shared `marks` or `losses`. Returns `None` when
/// the batch should run serially (fewer than two scopes, one thread, or
/// overlapping feature ownership).
pub(crate) fn walk_batch_with_base(
    ir: &mut CadIr,
    base: &SharedBaseGeometry,
    records: &Records,
    requests: &[ScopePickRequest<'_>],
) -> Result<Option<Vec<ScopePickOutcome>>, CodecError> {
    let helpers = cadmpeg_core::parallelism::available_helpers();
    if requests.len() < 2 || helpers == 0 {
        return Ok(None);
    }
    let scopes_by_id: FastMap<&str, (&str, u32)> = records
        .design_parameter_scopes
        .iter()
        .filter_map(|scope| {
            Some((
                scope.id.as_str(),
                (native_stream(&scope.id)?, scope.record_index),
            ))
        })
        .collect();
    let groups_by_scope = groups_by_scope(records);
    let metas: Vec<Option<ScopeMeta>> = requests
        .iter()
        .map(|request| ScopeMeta::collect(ir, request.scope_definition))
        .collect();
    let mut feature_owner: HashMap<&FeatureId, usize> = HashMap::new();
    for (scope_idx, meta) in metas.iter().enumerate() {
        let Some(meta) = meta else { continue };
        for fid in &meta.owned_features {
            if feature_owner.insert(fid, scope_idx).is_some() {
                return Ok(None);
            }
        }
    }

    let geometry = &ir.geometry;
    let design_scopes = &ir.design.scopes;
    let design_evaluations = &ir.design.evaluations;
    let linear_tolerance = ir.tolerances.linear.get();
    let angular_tolerance = ir.tolerances.angular.get();

    let mut buckets: Vec<Vec<(&mut cadmpeg_ir::design::feature::Feature, &str, u32)>> =
        (0..requests.len()).map(|_| Vec::new()).collect();
    for feature in &mut ir.design.features {
        let Some(&scope_idx) = feature_owner.get(&feature.id) else {
            continue;
        };
        let Some(native_ref) = feature
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str)
        else {
            continue;
        };
        let Some(&(stream, scope_record_index)) = scopes_by_id.get(native_ref) else {
            continue;
        };
        buckets[scope_idx].push((feature, stream, scope_record_index));
    }

    let mut out_slots: Vec<Option<BatchSlot>> = (0..requests.len()).map(|_| None).collect();
    let tasks: Vec<_> = requests
        .iter()
        .zip(metas)
        .zip(buckets)
        .zip(out_slots.iter_mut())
        .map(|(((request, meta), owned), slot)| {
            std::sync::Mutex::new(Some((request, meta, owned, slot)))
        })
        .collect();
    let next_task = std::sync::atomic::AtomicUsize::new(0);
    let run_worker = || loop {
        let idx = next_task.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let Some(cell) = tasks.get(idx) else {
            break;
        };
        let Some((request, meta, owned, slot)) = cell
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        else {
            continue;
        };
        let Some(meta) = meta else {
            *slot = Some(Ok(None));
            continue;
        };
        let Some(states) = ScopeStates::build(
            geometry,
            design_scopes,
            design_evaluations,
            request.scope_definition,
            meta,
            Some(base),
        ) else {
            *slot = Some(Ok(None));
            continue;
        };
        let mut local_marks = Vec::new();
        let mut local_losses = Vec::new();
        let consumed_slots = consumed_slots::ConsumedSlots::new(
            &states,
            request.head_consumed,
            std::iter::once(geometry)
                .chain(
                    design_evaluations
                        .iter()
                        .filter(|evaluation| evaluation.scope == *request.scope_definition)
                        .filter_map(|evaluation| evaluation.content.as_ref())
                        .map(|content| &content.delta.records),
                )
                .collect(),
        );
        let slots = OperandSlots::new(records, request.inputs.scope_histories, &mut local_losses);
        let prefix = history_prefix(request.scope_definition.as_str());
        let tails = TailBodies::new(
            records,
            request.inputs.scope_histories,
            &prefix,
            request.inputs.body_tails,
            request.head_consumed,
        );
        let identities =
            body_identity::collect(records, request.inputs.body_tails, request.head_consumed);
        let identity_creators = body_identity::creators(
            records,
            request.inputs.body_tails,
            &identities,
            request.inputs.scope_histories,
            request.head_consumed,
        );
        let copy_sources = body_identity::copy_sources(records, request.head_consumed);
        let needs_sketch_derivation = slots.names_derivation_source();
        let walk_env = ScopeWalkEnv {
            states: &states,
            slots: &slots,
            tails: &tails,
            identities: &identities,
            identity_creators: &identity_creators,
            copy_sources: &copy_sources,
            consumed_slots: &consumed_slots,
            prefix: &prefix,
            scope_histories: request.inputs.scope_histories,
            bound_move_faces: request.inputs.bound_move_faces,
            groups_by_scope: &groups_by_scope,
            linear_tolerance,
            angular_tolerance,
        };
        let mut local_refreshed = Vec::new();
        let mut local_offset_parents = Vec::new();
        let mut local_proven_midway = Vec::new();
        let mut err = None;
        for (feature, stream, scope_record_index) in owned {
            match walk_feature_in_scope(
                feature,
                stream,
                scope_record_index,
                &walk_env,
                &mut local_marks,
                &mut local_losses,
                &mut local_proven_midway,
            ) {
                Ok(Some((feature_id, selected, resolved_offset_parent))) => {
                    if resolved_offset_parent {
                        local_offset_parents.push(feature_id.clone());
                    }
                    local_refreshed.push((feature_id, selected));
                }
                Ok(None) => {}
                Err(error) => {
                    err = Some(error);
                    break;
                }
            }
        }
        *slot = Some(match err {
            Some(error) => Err(error),
            None => Ok(Some((
                local_marks,
                local_losses,
                local_refreshed,
                local_offset_parents,
                local_proven_midway,
                needs_sketch_derivation,
            ))),
        });
    };
    cadmpeg_core::parallelism::join_pool(helpers.min(tasks.len() - 1), &run_worker, run_worker);

    let mut outcomes = Vec::with_capacity(requests.len());
    for slot in out_slots {
        let data =
            slot.ok_or_else(|| CodecError::malformed("parallel scope pick walk skipped a scope"))??;
        outcomes.push(ScopePickOutcome { data });
    }
    Ok(Some(outcomes))
}

/// Apply one [`ScopePickOutcome`] onto `marks` and `losses` in exact request
/// order, returning the features whose native operands were fully cleared.
pub(crate) fn apply_scope_outcome(
    ir: &mut CadIr,
    base: &SharedBaseGeometry,
    records: &Records,
    request: &ScopePickRequest<'_>,
    outcome: ScopePickOutcome,
    marks: &mut Vec<Mark>,
    losses: &mut Vec<LossNote>,
) -> BTreeSet<FeatureId> {
    let Some((
        local_marks,
        local_losses,
        refreshed,
        resolved_offset_parents,
        proven_midway,
        needs_sketch_derivation,
    )) = outcome.data
    else {
        return BTreeSet::new();
    };
    marks.extend(local_marks);
    losses.extend(local_losses);
    drop_proven_roles(losses, &proven_midway);
    if !resolved_offset_parents.is_empty() {
        let resolved_set: BTreeSet<&FeatureId> = resolved_offset_parents.iter().collect();
        let kind = F3dLossCode::WorkPlaneOffsetParentInferred.kind();
        let prefixes: BTreeSet<String> = resolved_set
            .iter()
            .map(|id| format!("feature {id}: "))
            .collect();
        losses.retain(|loss| {
            !(loss.code == kind
                && prefixes
                    .iter()
                    .any(|prefix| loss.message.starts_with(prefix)))
        });
        marks.retain(|mark| {
            !(matches!(&mark.owner, MarkOwner::Feature(id) if resolved_set.contains(id))
                && mark.exactness == Exactness::Inferred
                && mark.field
                    == "value.element.value.inputs.0.reference.value.picks.value.0.witness")
        });
    }
    let mut cleared = BTreeSet::new();
    for (feature_id, selected) in refreshed {
        refresh_native_loss(losses, &feature_id, &selected.native);
        if selected.native.is_empty() {
            cleared.insert(feature_id);
        }
    }
    if needs_sketch_derivation {
        let scopes_by_id: FastMap<&str, (&str, u32)> = records
            .design_parameter_scopes
            .iter()
            .filter_map(|scope| {
                Some((
                    scope.id.as_str(),
                    (native_stream(&scope.id)?, scope.record_index),
                ))
            })
            .collect();
        if let Some(meta) = ScopeMeta::collect(ir, request.scope_definition) {
            if let Some(states) = ScopeStates::build(
                &ir.geometry,
                &ir.design.scopes,
                &ir.design.evaluations,
                request.scope_definition,
                meta,
                Some(base),
            ) {
                let mut ignored_losses = Vec::new();
                let slots =
                    OperandSlots::new(records, request.inputs.scope_histories, &mut ignored_losses);
                let prefix = history_prefix(request.scope_definition.as_str());
                let occurrence_breps = if slots.names_derivation_occurrence() {
                    build_occurrence_brep_sources(&ir.model, &records.design_component_occurrences)
                } else {
                    HashMap::new()
                };
                resolve_sketch_derivation_picks(
                    &mut ir.design,
                    &occurrence_breps,
                    &states,
                    &slots,
                    &prefix,
                    &scopes_by_id,
                    (marks, losses),
                );
            }
        }
    }
    cleared
}

/// Drop the loss of the unchecked input roles of each feature of `proven`,
/// whose roles the walk checks.
fn drop_proven_roles(losses: &mut Vec<LossNote>, proven: &[FeatureId]) {
    if proven.is_empty() {
        return;
    }
    let kind = F3dLossCode::WorkPlaneInputRolesUnchecked.kind();
    let proven = proven
        .iter()
        .map(FeatureId::as_str)
        .collect::<BTreeSet<_>>();
    losses.retain(|loss| {
        loss.code != kind
            || !loss
                .message
                .strip_prefix("feature ")
                .and_then(|text| text.split_once(": "))
                .is_some_and(|(id, _)| proven.contains(id))
    });
}

struct ScopeWalkEnv<'a, 'b> {
    states: &'a ScopeStates<'b>,
    slots: &'a OperandSlots<'a>,
    tails: &'a TailBodies<'a>,
    identities: &'a body_identity::Bodies,
    identity_creators: &'a body_identity::Creators,
    copy_sources: &'a body_identity::CopySources<'a>,
    consumed_slots: &'a consumed_slots::ConsumedSlots<'b>,
    prefix: &'a str,
    scope_histories: &'a HashMap<String, String>,
    bound_move_faces: &'a BTreeSet<FeatureId>,
    groups_by_scope: &'a FastMap<(&'a str, u32), Vec<&'a DesignConstructionOperandGroup>>,
    linear_tolerance: f64,
    angular_tolerance: f64,
}

fn walk_feature_in_scope(
    feature: &mut cadmpeg_ir::design::feature::Feature,
    stream: &str,
    scope_record_index: u32,
    env: &ScopeWalkEnv<'_, '_>,
    marks: &mut Vec<Mark>,
    losses: &mut Vec<LossNote>,
    proven_midway: &mut Vec<FeatureId>,
) -> Result<Option<(FeatureId, exactness::Selected, bool)>, CodecError> {
    let native_ref = feature
        .native_ref
        .as_ref()
        .map(cadmpeg_ir::ids::Identity::as_str)
        .unwrap_or_default();
    let brep_source = env
        .scope_histories
        .get(native_ref)
        .and_then(|history| historical_brep_source(history));
    let mut walker = FeatureWalker {
        states: env.states,
        slots: env.slots,
        tails: env.tails,
        identities: matches!(
            feature.definition.operation,
            FeatureOperation::Extrude(_) | FeatureOperation::Revolve(_)
        )
        .then_some(env.identities),
        identity_creators: env.identity_creators,
        copy_sources: env.copy_sources.get(native_ref),
        consumed_slots: env.consumed_slots,
        assumed_consumed: std::cell::RefCell::default(),
        assumed_identity: std::cell::Cell::new(false),
        assumed_tail: std::cell::Cell::new(false),
        assumed_body: std::cell::Cell::new(false),
        target_bodies: Vec::new(),
        prefix: env.prefix,
        brep_source,
        feature: &feature.id,
        stream,
        scope_record_index,
        asm_move_face_slots: env.bound_move_faces.contains(&feature.id),
        datum_element: false,
        assumed_datum: std::cell::Cell::new(false),
        assumed_datum_face: std::cell::Cell::new(false),
        assumed_datum_input: std::cell::Cell::new(false),
        ranked_datum_input: std::cell::Cell::new(false),
        offset_parent: OffsetParentState::Unchanged,
        midway: None,
        linear_tolerance: env.linear_tolerance,
        angular_tolerance: env.angular_tolerance,
        changed: false,
        unstored: 0,
        marks,
        unresolved: Vec::new(),
        loft_losses: Vec::new(),
    };
    walker.operation(&mut feature.definition.operation);
    for (code, reason) in std::mem::take(&mut walker.unresolved) {
        losses.push(code.note(format!("feature {}: {reason}.", feature.id)));
    }
    for (code, reason) in std::mem::take(&mut walker.loft_losses) {
        losses.push(code.note(format!("feature {}: {reason}.", feature.id)));
    }
    if walker.assumed_datum_face.get() {
        losses.push(F3dLossCode::FeatureDatumReferencedFaceAssumed.note(format!(
            "feature {}: its simple datum face recipe is assumed to select the one explicitly referenced face candidate that is unique in every stored input state",
            feature.id
        )));
    }
    if walker.assumed_datum.get() {
        losses.push(F3dLossCode::FeatureDatumRecipeAssumed.note(format!(
            "feature {}: its datum element reference is assumed to select the one entity that its decoded topology recipe names in every stored input state",
            feature.id
        )));
    }
    walker.note_datum_inputs(losses);
    if walker.unstored > 0 {
        losses.push(F3dLossCode::FeaturePickStateUnstored.note(format!(
            "feature {}: {} picks resolve to entities of a state that the document does not store at the anchor of their selection; the picks keep their native references and state no resolved entities",
            feature.id, walker.unstored
        )));
    }
    if walker.assumed_tail.get() {
        losses.push(F3dLossCode::FeatureBodyTailSlotAssumed.note(format!(
            "feature {}: a body browser node of its whole-body reference tail is assumed to name the one body that the transition into the state of its creating scope inserts; when the consuming state is unavailable or belongs to a new component, the pick is assumed to read that body after its creating scope",
            feature.id
        )));
    }
    let assumed_consumed = walker.assumed_consumed.take();
    if !assumed_consumed.is_empty() {
        let slots = assumed_consumed
            .iter()
            .map(i64::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        losses.push(F3dLossCode::FeatureConsumedBodySlotAssumed.note(format!(
            "feature {}: the input state omits the slots {slots} of its operands; they are assumed to belong to a body that an earlier item consumed, and the picks name the entities of the other slots",
            feature.id
        )));
    }
    if walker.assumed_identity.get() {
        losses.push(F3dLossCode::FeatureBodyDesignLinkAssumed.note(format!(
            "feature {}: its stored Design link, body browser node or source body suffix is assumed to select the unique body of the body map of its Design stream as its input body; cached resolutions require membership in every stored input state, and an unstored input names the single body made by its preceding creator",
            feature.id
        )));
    }
    if walker.assumed_body.get() {
        losses.push(F3dLossCode::FeatureBodyDesignLinkAssumed.note(format!(
            "feature {}: the design link and the face clauses of a body operand name two different bodies; the pick is assumed to select one of them, and no body browser node names that body",
            feature.id
        )));
    }
    let unbound = unbound_tail_nodes(
        &feature.definition.operation,
        env.tails,
        (stream, scope_record_index),
    );
    if unbound > 0 {
        losses.push(F3dLossCode::FeatureBodyTailUnbound.note(format!(
            "feature {}: {unbound} body browser nodes of its whole-body reference tail bind no body",
            feature.id
        )));
    }
    if let Some(bases) = walker.midway {
        proven_midway.push(feature.id.clone());
        for (input, basis) in ["first", "second"].into_iter().zip(bases) {
            match basis {
                FaceBasis::Selected => {}
                FaceBasis::Several => {
                    losses.push(F3dLossCode::FeatureDatumRecipeAssumed.note(format!(
                        "feature {}: the recipe of the {input} input of the midway plane names several faces, which lie in one plane; the input is assumed to be that plane",
                        feature.id
                    )));
                }
                FaceBasis::Candidates => {
                    losses.push(F3dLossCode::FeatureDatumReferencedFaceAssumed.note(format!(
                        "feature {}: the simple datum face recipe of the {input} input of the midway plane selects no face; it is assumed to select its referenced face candidates that the input state holds, which lie in one plane",
                        feature.id
                    )));
                }
            }
        }
    }
    if walker.changed {
        let groups = env
            .groups_by_scope
            .get(&(stream, scope_record_index))
            .map_or(&[][..], Vec::as_slice);
        Ok(Some((
            feature.id.clone(),
            exactness::selected(&feature.definition.operation, groups)?,
            walker.offset_parent == OffsetParentState::Resolved,
        )))
    } else {
        Ok(None)
    }
}

type WalkChunkResult = Result<
    (
        Vec<Mark>,
        Vec<LossNote>,
        Vec<(FeatureId, exactness::Selected)>,
        Vec<FeatureId>,
        Vec<FeatureId>,
    ),
    CodecError,
>;

fn resolve_inner(
    ir: &mut CadIr,
    shared_base: Option<&SharedBaseGeometry>,
    records: &Records,
    scope_definition: &ProductDefinitionId,
    (inputs, head_consumed): (&Inputs<'_>, &BTreeMap<(String, u64), BodyId>),
    marks: &mut Vec<Mark>,
    losses: &mut Vec<LossNote>,
) -> Result<BTreeSet<FeatureId>, CodecError> {
    let Inputs {
        scope_histories,
        body_tails,
        bound_move_faces,
    } = *inputs;
    let Some(meta) = ScopeMeta::collect(ir, scope_definition) else {
        return Ok(BTreeSet::new());
    };
    let Some(states) = ScopeStates::build(
        &ir.geometry,
        &ir.design.scopes,
        &ir.design.evaluations,
        scope_definition,
        meta,
        shared_base,
    ) else {
        return Ok(BTreeSet::new());
    };
    let consumed_slots = consumed_slots::ConsumedSlots::new(
        &states,
        head_consumed,
        std::iter::once(&ir.geometry)
            .chain(
                ir.design
                    .evaluations
                    .iter()
                    .filter(|evaluation| evaluation.scope == *scope_definition)
                    .filter_map(|evaluation| evaluation.content.as_ref())
                    .map(|content| &content.delta.records),
            )
            .collect(),
    );
    let slots = OperandSlots::new(records, scope_histories, losses);
    let prefix = history_prefix(scope_definition.as_str());
    let tails = TailBodies::new(records, scope_histories, &prefix, body_tails, head_consumed);
    let identities = body_identity::collect(records, body_tails, head_consumed);
    let identity_creators = body_identity::creators(
        records,
        body_tails,
        &identities,
        scope_histories,
        head_consumed,
    );
    let copy_sources = body_identity::copy_sources(records, head_consumed);
    let scopes_by_id: FastMap<&str, (&str, u32)> = records
        .design_parameter_scopes
        .iter()
        .filter_map(|scope| {
            Some((
                scope.id.as_str(),
                (native_stream(&scope.id)?, scope.record_index),
            ))
        })
        .collect();
    let groups_by_scope = groups_by_scope(records);

    let walk_env = ScopeWalkEnv {
        states: &states,
        slots: &slots,
        tails: &tails,
        identities: &identities,
        identity_creators: &identity_creators,
        copy_sources: &copy_sources,
        consumed_slots: &consumed_slots,
        prefix: &prefix,
        scope_histories,
        bound_move_faces,
        groups_by_scope: &groups_by_scope,
        linear_tolerance: ir.tolerances.linear.get(),
        angular_tolerance: ir.tolerances.angular.get(),
    };

    let mut owned = Vec::new();
    for feature in &mut ir.design.features {
        if !states.owns_feature(&feature.id) {
            continue;
        }
        let Some(native_ref) = feature
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str)
        else {
            continue;
        };
        let Some(&(stream, scope_record_index)) = scopes_by_id.get(native_ref) else {
            continue;
        };
        owned.push((feature, stream, scope_record_index));
    }

    let mut refreshed = Vec::new();
    let mut resolved_offset_parents = Vec::new();
    let mut proven_midway = Vec::new();
    let helpers = cadmpeg_core::parallelism::available_helpers();
    if owned.len() >= 32 && helpers >= 1 {
        let workers = (helpers + 1).min(owned.len());
        let chunk_len = owned.len().div_ceil(workers);
        let mut chunks = Vec::with_capacity(workers);
        let mut rest = owned.as_mut_slice();
        while !rest.is_empty() {
            let take = chunk_len.min(rest.len());
            let (head, tail) = rest.split_at_mut(take);
            chunks.push(head);
            rest = tail;
        }
        let next_chunk = std::sync::atomic::AtomicUsize::new(0);
        let mut out_slots: Vec<Option<WalkChunkResult>> = (0..chunks.len()).map(|_| None).collect();
        let tasks: Vec<_> = chunks
            .into_iter()
            .zip(out_slots.iter_mut())
            .map(|(chunk, slot)| std::sync::Mutex::new(Some((chunk, slot))))
            .collect();
        let run_worker = || loop {
            let idx = next_chunk.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let Some(cell) = tasks.get(idx) else {
                break;
            };
            let Some((chunk, slot)) = cell
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take()
            else {
                continue;
            };
            let mut local_marks = Vec::new();
            let mut local_losses = Vec::new();
            let mut local_refreshed = Vec::new();
            let mut local_offset_parents = Vec::new();
            let mut local_proven_midway = Vec::new();
            let mut err = None;
            for (feature, stream, scope_record_index) in chunk.iter_mut() {
                match walk_feature_in_scope(
                    feature,
                    stream,
                    *scope_record_index,
                    &walk_env,
                    &mut local_marks,
                    &mut local_losses,
                    &mut local_proven_midway,
                ) {
                    Ok(Some((feature_id, selected, resolved_offset_parent))) => {
                        if resolved_offset_parent {
                            local_offset_parents.push(feature_id.clone());
                        }
                        local_refreshed.push((feature_id, selected));
                    }
                    Ok(None) => {}
                    Err(error) => {
                        err = Some(error);
                        break;
                    }
                }
            }
            *slot = Some(match err {
                Some(error) => Err(error),
                None => Ok((
                    local_marks,
                    local_losses,
                    local_refreshed,
                    local_offset_parents,
                    local_proven_midway,
                )),
            });
        };
        cadmpeg_core::parallelism::join_pool(helpers.min(tasks.len() - 1), &run_worker, run_worker);
        for slot in out_slots {
            let (
                local_marks,
                local_losses,
                local_refreshed,
                local_offset_parents,
                local_proven_midway,
            ) = slot
                .ok_or_else(|| CodecError::malformed("parallel feature walk skipped a chunk"))??;
            marks.extend(local_marks);
            losses.extend(local_losses);
            refreshed.extend(local_refreshed);
            resolved_offset_parents.extend(local_offset_parents);
            proven_midway.extend(local_proven_midway);
        }
    } else {
        for (feature, stream, scope_record_index) in owned {
            if let Some((feature_id, selected, resolved_offset_parent)) = walk_feature_in_scope(
                feature,
                stream,
                scope_record_index,
                &walk_env,
                marks,
                losses,
                &mut proven_midway,
            )? {
                if resolved_offset_parent {
                    resolved_offset_parents.push(feature_id.clone());
                }
                refreshed.push((feature_id, selected));
            }
        }
    }

    drop_proven_roles(losses, &proven_midway);
    if !resolved_offset_parents.is_empty() {
        let resolved_set: BTreeSet<&FeatureId> = resolved_offset_parents.iter().collect();
        let kind = F3dLossCode::WorkPlaneOffsetParentInferred.kind();
        let prefixes: BTreeSet<String> = resolved_set
            .iter()
            .map(|id| format!("feature {id}: "))
            .collect();
        losses.retain(|loss| {
            !(loss.code == kind
                && prefixes
                    .iter()
                    .any(|prefix| loss.message.starts_with(prefix)))
        });
        marks.retain(|mark| {
            !(matches!(&mark.owner, MarkOwner::Feature(id) if resolved_set.contains(id))
                && mark.exactness == Exactness::Inferred
                && mark.field
                    == "value.element.value.inputs.0.reference.value.picks.value.0.witness")
        });
    }

    let mut cleared = BTreeSet::new();
    for (feature_id, selected) in refreshed {
        refresh_native_loss(losses, &feature_id, &selected.native);
        if selected.native.is_empty() {
            cleared.insert(feature_id);
        }
    }
    let occurrence_breps = if slots.names_derivation_occurrence() {
        build_occurrence_brep_sources(&ir.model, &records.design_component_occurrences)
    } else {
        HashMap::new()
    };
    drop(consumed_slots);
    resolve_sketch_derivation_picks(
        &mut ir.design,
        &occurrence_breps,
        &states,
        &slots,
        &prefix,
        &scopes_by_id,
        (marks, losses),
    );
    Ok(cleared)
}

fn build_occurrence_brep_sources<'a>(
    model: &'a cadmpeg_ir::document::Model,
    local_occurrences: &'a [crate::records::feature::assembly_features::DesignComponentOccurrence],
) -> HashMap<(&'a str, u32), Option<HashSet<&'a str>>> {
    let mut occ_records: HashMap<&str, (&str, u32)> = HashMap::new();
    for occ in local_occurrences {
        if let Some(stream) = native_stream(&occ.id) {
            occ_records.insert(occ.id.as_str(), (stream, occ.record_index));
        }
    }
    let mut def_breps: HashMap<&str, HashSet<&str>> = HashMap::new();
    for def in &model.product_definitions {
        let mut sources = HashSet::new();
        for body in &def.bodies {
            if let Some(source) = body_brep_source(body.as_str()) {
                sources.insert(source);
            }
        }
        if !sources.is_empty() {
            def_breps.insert(def.id.as_str(), sources);
        }
    }
    let mut out: HashMap<(&str, u32), Option<HashSet<&str>>> = HashMap::new();
    for occ in &model.occurrences {
        let Some(ref_id) = occ
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str)
        else {
            continue;
        };
        let Some(&key) = occ_records.get(ref_id) else {
            continue;
        };
        if !is_identity_transform(occ.transform) {
            out.insert(key, None);
            continue;
        }
        let Some(sources) = def_breps.get(occ.prototype.as_str()) else {
            continue;
        };
        out.entry(key)
            .and_modify(|slot| {
                if let Some(existing) = slot {
                    existing.extend(sources.iter().copied());
                }
            })
            .or_insert_with(|| Some(sources.clone()));
    }
    out
}

fn body_brep_source(body_id: &str) -> Option<&str> {
    body_id
        .split_once("brep/")?
        .1
        .split_once('/')
        .map(|(s, _)| s)
}

const IDENTITY_TRANSFORM_TOLERANCE: f64 = 1e-9;

fn is_identity_transform(transform: Option<cadmpeg_ir::transform::Transform>) -> bool {
    let Some(transform) = transform else {
        return true;
    };
    let rows = transform.affine_rows();
    let expected = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ];
    rows.iter().zip(expected.iter()).all(|(r, e)| {
        r.iter()
            .zip(e.iter())
            .all(|(a, b)| (a - b).abs() <= IDENTITY_TRANSFORM_TOLERANCE)
    })
}

/// The path of the picks of a derived sketch entity.
const DERIVATION_PICKS: &str = "definition.value.form.value.source.picks.value";

/// Bind the sources of the derived sketch entities, and give the losses of the
/// assumed ones.
fn resolve_sketch_derivation_picks(
    design: &mut cadmpeg_ir::document::Design,
    occurrence_breps: &HashMap<(&str, u32), Option<HashSet<&str>>>,
    states: &ScopeStates<'_>,
    slots: &OperandSlots<'_>,
    prefix: &str,
    scopes_by_id: &FastMap<&str, (&str, u32)>,
    (marks, losses): (&mut Vec<Mark>, &mut Vec<LossNote>),
) {
    if !slots.names_derivation_source() {
        return;
    }
    let mut planar_owners: HashMap<String, (FeatureId, &str, u32)> = HashMap::new();
    let mut spatial_owners: HashMap<String, (FeatureId, &str, u32)> = HashMap::new();
    let mut sketch_owner_feature: HashMap<&str, &FeatureId> = HashMap::new();
    for feature in &design.features {
        if !states.owns_feature(&feature.id) {
            continue;
        }
        match &feature.definition.operation {
            FeatureOperation::Sketch(id) => {
                sketch_owner_feature.insert(id.as_str(), &feature.id);
            }
            FeatureOperation::SpatialSketch(id) => {
                sketch_owner_feature.insert(id.as_str(), &feature.id);
            }
            _ => {}
        }
        let Some(native_ref) = feature
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str)
        else {
            continue;
        };
        let Some(&(stream, scope_record_index)) = scopes_by_id.get(native_ref) else {
            continue;
        };
        match &feature.definition.operation {
            FeatureOperation::Sketch(id) => {
                planar_owners.insert(
                    id.as_str().to_owned(),
                    (feature.id.clone(), stream, scope_record_index),
                );
            }
            FeatureOperation::SpatialSketch(id) => {
                spatial_owners.insert(
                    id.as_str().to_owned(),
                    (feature.id.clone(), stream, scope_record_index),
                );
            }
            _ => {}
        }
    }
    let mut planar_by_native: HashMap<
        String,
        Option<(cadmpeg_ir::design::ids::SketchEntityId, String)>,
    > = HashMap::new();
    let mut spatial_by_native: HashMap<
        String,
        Option<(cadmpeg_ir::design::ids::SpatialSketchEntityId, String)>,
    > = HashMap::new();
    let order = (!slots.sketch_derivation_entities.is_empty()).then(|| {
        for entity in &design.sketch_entities {
            if let Some(native_ref) = entity.native_ref.as_ref() {
                let entry = (entity.id.clone(), entity.sketch.as_str().to_owned());
                planar_by_native
                    .entry(native_ref.as_str().to_owned())
                    .and_modify(|slot| *slot = None)
                    .or_insert(Some(entry));
            }
        }
        for entity in &design.spatial_sketch_entities {
            if let Some(native_ref) = entity.native_ref.as_ref() {
                let entry = (entity.id.clone(), entity.sketch.as_str().to_owned());
                spatial_by_native
                    .entry(native_ref.as_str().to_owned())
                    .and_modify(|slot| *slot = None)
                    .or_insert(Some(entry));
            }
        }
        OrderedFeaturePaths::build(&design.containers)
    });
    let mut assumed_sources = BTreeSet::new();
    let mut resolve_source = |feature_id: &FeatureId,
                              stream: &str,
                              scope_record_index: u32,
                              owner: &MarkOwner,
                              source: &mut cadmpeg_ir::design::selection::OrderedSelection,
                              marks: &mut Vec<Mark>|
     -> bool {
        let Picks::Named(members) = &mut source.picks else {
            return false;
        };
        let stored = states.anchored_states(feature_id, &source.at);
        let mut picks = members.as_slice().to_vec();
        let mut changed = false;
        let mut assumed = false;
        for (index, pick) in picks.iter_mut().enumerate() {
            if pick.resolved.is_some()
                || pick.context.is_some()
                || pick.target != (PickTarget::Native { within: None })
            {
                continue;
            }
            let Some(NativeNameValue::Integers(values)) =
                pick.native.as_ref().map(|native| &native.value)
            else {
                continue;
            };
            let &[value] = values.as_slice() else {
                continue;
            };
            let Ok(record) = u32::try_from(value) else {
                continue;
            };
            if let Some(&DerivationSlot {
                brep_source,
                entity_kind,
                slot,
                history_assumed,
            }) = slots
                .sketch_derivations
                .get(&(stream, scope_record_index, record))
            {
                if stored.is_empty() {
                    continue;
                }
                if states.slot_entities(&stored, prefix, brep_source, entity_kind, slot) != 1 {
                    continue;
                }
                let Some(entity) =
                    states.match_slot(&stored, prefix, brep_source, entity_kind, slot)
                else {
                    continue;
                };
                pick.resolved = Some(vec![entity]);
                changed = true;
                assumed |= history_assumed;
                marks.push(Mark {
                    owner: owner.clone(),
                    field: format!("{DERIVATION_PICKS}.{index}.resolved"),
                    exactness: derivation_exactness(history_assumed),
                });
                continue;
            }
            if let Some(Some(assumed)) =
                slots
                    .sketch_derivation_assumed
                    .get(&(stream, scope_record_index, record))
            {
                let DerivationSlot {
                    brep_source,
                    entity_kind,
                    slot,
                    ..
                } = assumed.slot;
                let in_place = assumed.occurrences.iter().all(|occurrence| {
                    occurrence_breps
                        .get(&(stream, *occurrence))
                        .and_then(Option::as_ref)
                        .is_some_and(|breps| brep_source.is_some_and(|brep| breps.contains(brep)))
                });
                if stored.is_empty()
                    || !in_place
                    || states.slot_entities(&stored, prefix, brep_source, entity_kind, slot) != 1
                {
                    continue;
                }
                let Some(entity) =
                    states.match_slot(&stored, prefix, brep_source, entity_kind, slot)
                else {
                    continue;
                };
                pick.resolved = Some(vec![entity]);
                changed = true;
                assumed_sources.insert(assumed.derivation);
                marks.push(Mark {
                    owner: owner.clone(),
                    field: format!("{DERIVATION_PICKS}.{index}.resolved"),
                    exactness: Exactness::Inferred,
                });
                continue;
            }
            if let Some((candidates, occurrence_records)) = slots
                .sketch_derivation_candidates
                .get(&(stream, scope_record_index, record))
            {
                if stored.is_empty() {
                    continue;
                }
                let allowed_breps: Option<HashSet<&str>> = if occurrence_records.is_empty() {
                    None
                } else {
                    let mut owned = HashSet::new();
                    let mut has_non_identity = false;
                    for &occ_rec in *occurrence_records {
                        match occurrence_breps.get(&(stream, occ_rec)) {
                            Some(Some(sources)) => owned.extend(sources.iter().copied()),
                            Some(None) => has_non_identity = true,
                            None => {}
                        }
                    }
                    if !owned.is_empty() {
                        Some(owned)
                    } else if has_non_identity {
                        continue;
                    } else {
                        None
                    }
                };
                let mut live = None;
                let mut ambiguous = false;
                for &DerivationSlot {
                    brep_source,
                    entity_kind,
                    slot,
                    history_assumed,
                } in candidates
                {
                    if let Some(allowed) = &allowed_breps {
                        if !brep_source.is_some_and(|src| allowed.contains(src)) {
                            continue;
                        }
                    }
                    let count =
                        states.slot_entities(&stored, prefix, brep_source, entity_kind, slot);
                    if count == 0 {
                        continue;
                    }
                    if count != 1 || live.is_some() {
                        ambiguous = true;
                        break;
                    }
                    let Some(entity) =
                        states.match_slot(&stored, prefix, brep_source, entity_kind, slot)
                    else {
                        ambiguous = true;
                        break;
                    };
                    live = Some((entity, history_assumed));
                }
                if !ambiguous {
                    if let Some((entity, history_assumed)) = live {
                        pick.resolved = Some(vec![entity]);
                        changed = true;
                        assumed |= history_assumed;
                        marks.push(Mark {
                            owner: owner.clone(),
                            field: format!("{DERIVATION_PICKS}.{index}.resolved"),
                            exactness: derivation_exactness(history_assumed),
                        });
                        continue;
                    }
                }
            }
            if let (Some(order), Some(record_id)) = (
                order.as_ref(),
                slots
                    .sketch_derivation_entities
                    .get(&(stream, scope_record_index, record)),
            ) {
                let target = match (
                    planar_by_native.get(*record_id).and_then(Option::as_ref),
                    spatial_by_native.get(*record_id).and_then(Option::as_ref),
                ) {
                    (Some((id, sketch)), None) => {
                        let Some(&target_owner) = sketch_owner_feature.get(sketch.as_str()) else {
                            continue;
                        };
                        if !order.strictly_precedes(target_owner, feature_id) {
                            continue;
                        }
                        PickTarget::SketchEntity(id.clone())
                    }
                    (None, Some((id, sketch))) => {
                        let Some(&target_owner) = sketch_owner_feature.get(sketch.as_str()) else {
                            continue;
                        };
                        if !order.strictly_precedes(target_owner, feature_id) {
                            continue;
                        }
                        PickTarget::SpatialSketchEntity(id.clone())
                    }
                    _ => continue,
                };
                pick.target = target;
                changed = true;
                marks.push(Mark {
                    owner: owner.clone(),
                    field: format!("{DERIVATION_PICKS}.{index}.target"),
                    exactness: Exactness::Derived,
                });
            }
        }
        if changed {
            if let Ok(rebuilt) = Members::new(picks) {
                *members = rebuilt;
            }
        }
        assumed
    };
    // The number of entities with an assumed source and the first of them, for
    // each sketch.
    let mut assumed = BTreeMap::<String, (usize, String)>::new();
    let mut note_assumed = |sketch: &str, entity: &str| {
        assumed
            .entry(sketch.to_owned())
            .or_insert_with(|| (0, entity.to_owned()))
            .0 += 1;
    };
    for entity in &mut design.sketch_entities {
        let Some((feature_id, stream, scope_record_index)) =
            planar_owners.get(entity.sketch.as_str())
        else {
            continue;
        };
        if let cadmpeg_ir::design::ops::sketch::EntityDefinition::Defined { form, .. } =
            &mut entity.definition
        {
            if let cadmpeg_ir::design::ops::sketch::EntityForm::Derived(derivation) = form.as_mut()
            {
                if resolve_source(
                    feature_id,
                    stream,
                    *scope_record_index,
                    &MarkOwner::SketchEntity((&entity.id).into()),
                    &mut derivation.source,
                    marks,
                ) {
                    note_assumed(entity.sketch.as_str(), entity.id.as_str());
                }
            }
        }
    }
    for entity in &mut design.spatial_sketch_entities {
        let Some((feature_id, stream, scope_record_index)) =
            spatial_owners.get(entity.sketch.as_str())
        else {
            continue;
        };
        if let cadmpeg_ir::design::ops::sketch::EntityDefinition::Defined { form, .. } =
            &mut entity.definition
        {
            if let cadmpeg_ir::design::ops::sketch::EntityForm::Derived(derivation) = form.as_mut()
            {
                if resolve_source(
                    feature_id,
                    stream,
                    *scope_record_index,
                    &MarkOwner::SketchEntity((&entity.id).into()),
                    &mut derivation.source,
                    marks,
                ) {
                    note_assumed(entity.sketch.as_str(), entity.id.as_str());
                }
            }
        }
    }
    for (sketch, (count, first)) in assumed {
        losses.push(F3dLossCode::DesignSketchDerivationHistoryAssumed.note(format!(
            "sketch {sketch}: the source of {count} derived entities, first {first}, is the match of a recipe in a B-rep history that the selection record does not settle; the match is assumed to be the picked entity"
        )));
    }
    losses.extend(assumed_source_losses(&assumed_sources));
}

/// The most notes that name a derivation whose source is assumed; one further
/// note counts the rest.
const ASSUMED_SOURCE_NOTES: usize = 16;

/// The losses of the derivations that state an entity which only their solved
/// results select.
fn assumed_source_losses(derivations: &BTreeSet<&str>) -> Vec<LossNote> {
    let code = F3dLossCode::DesignSketchDerivationSourceAssumed;
    let mut losses = derivations
        .iter()
        .take(ASSUMED_SOURCE_NOTES)
        .map(|derivation| {
            code.note(format!(
                "The selection record of sketch derivation {derivation} does not name one model entity; its source is assumed to be the one entity that the record admits and whose compared points and directions agree with the solved results."
            ))
        })
        .collect::<Vec<_>>();
    let rest = derivations.iter().skip(ASSUMED_SOURCE_NOTES).count();
    if rest != 0 {
        losses.push(code.note(format!(
            "{rest} further sketch derivation(s) take their source from their solved results in the same way."
        )));
    }
    losses
}

/// The exactness of a derivation source whose history is assumed or confirmed.
const fn derivation_exactness(history_assumed: bool) -> Exactness {
    if history_assumed {
        Exactness::Inferred
    } else {
        Exactness::Derived
    }
}

fn groups_by_scope(
    records: &Records,
) -> FastMap<(&str, u32), Vec<&DesignConstructionOperandGroup>> {
    let mut map = FastMap::<_, Vec<_>>::default();
    for group in &records.design_construction_operand_groups {
        if let Some(stream) = native_stream(&group.id) {
            map.entry((stream, group.scope_record_index))
                .or_default()
                .push(group);
        }
    }
    map
}

pub(super) fn refresh_native_loss(
    losses: &mut Vec<LossNote>,
    feature: &FeatureId,
    remaining: &BTreeSet<String>,
) {
    let kind = F3dLossCode::FeatureDesignOperandNative.kind();
    let prefix = format!("feature {feature}: the design operation states all or part of ");
    let suffix = " in the terms of the source alone.";
    let mut updated = Vec::with_capacity(losses.len());
    for loss in std::mem::take(losses) {
        if loss.code == kind {
            if let Some(middle) = loss
                .message
                .strip_prefix(&prefix)
                .and_then(|rest| rest.strip_suffix(suffix))
            {
                let kept: Vec<&str> = middle
                    .split(", ")
                    .filter(|field| remaining.contains(*field))
                    .collect();
                if !kept.is_empty() {
                    updated.push(
                        F3dLossCode::FeatureDesignOperandNative
                            .note(format!("{prefix}{}{suffix}", kept.join(", "))),
                    );
                }
                continue;
            }
        }
        updated.push(loss);
    }
    *losses = updated;
}

/// The number of browser nodes of the whole-body reference tails of the scope
/// `(stream, scope_record_index)` that the body picks of `operation` leave
/// without a resolved body.
fn unbound_tail_nodes(
    operation: &FeatureOperation,
    tails: &TailBodies<'_>,
    (stream, scope_record_index): (&str, u32),
) -> usize {
    let selection = match operation {
        FeatureOperation::DeleteBodies(delete) => &delete.bodies,
        FeatureOperation::Pattern(pattern) => match &pattern.seeds {
            PatternSeeds::Bodies { bodies, .. } => bodies,
            _ => return 0,
        },
        _ => return 0,
    };
    let Picks::Named(members) = &selection.picks else {
        return 0;
    };
    members
        .as_slice()
        .iter()
        .filter(|pick| {
            let Some(NativeNameValue::Integers(values)) =
                pick.native.as_ref().map(|native| &native.value)
            else {
                return false;
            };
            let &[value] = values.as_slice() else {
                return false;
            };
            let named = u32::try_from(value)
                .is_ok_and(|record| tails.nodes.contains(&(stream, scope_record_index, record)));
            named && pick.resolved.is_none()
        })
        .count()
}

fn history_prefix(definition: &str) -> String {
    match crate::ids::member_definition_key(definition) {
        Some(key) => format!("{key}@"),
        None => crate::ids::document_prefix(definition).to_owned(),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ExpectedKind {
    Body,
    Face,
    Edge,
    /// The face of a face operand, else the body of a whole-body operand.
    FaceOrBody,
    Any,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EntityKind {
    Body,
    Face,
    Edge,
    Vertex,
}

impl EntityKind {
    const fn index(self) -> usize {
        match self {
            Self::Body => 0,
            Self::Face => 1,
            Self::Edge => 2,
            Self::Vertex => 3,
        }
    }
}

type OperandKey<'a> = (&'a str, u32, u32);

struct GroupSelected {
    entity: DesignGroupEntity,
    slots: Vec<i64>,
    inferred: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct BodyRecipeSlots {
    body: Option<i64>,
    face: Option<i64>,
}

/// A derivation source that only the solved results select.
struct AssumedDerivationSlot<'a> {
    derivation: &'a str,
    slot: DerivationSlot<'a>,
    occurrences: &'a [u32],
}

/// The B-rep entity that a derivation source names.
#[derive(Clone, Copy)]
struct DerivationSlot<'a> {
    brep_source: Option<&'a str>,
    entity_kind: EntityKind,
    slot: i64,
    history_assumed: bool,
}

impl<'a> DerivationSlot<'a> {
    fn new(source: &'a crate::records::sketch_geometry::SketchDerivationResolvedSource) -> Self {
        use crate::records::sketch_geometry::SketchDerivationEntityKind;
        Self {
            brep_source: source.brep_source.as_deref(),
            entity_kind: match source.entity_kind {
                SketchDerivationEntityKind::Body => EntityKind::Body,
                SketchDerivationEntityKind::Face => EntityKind::Face,
                SketchDerivationEntityKind::Edge => EntityKind::Edge,
                SketchDerivationEntityKind::Vertex => EntityKind::Vertex,
            },
            slot: source.slot,
            history_assumed: source.history_assumed,
        }
    }
}

type SiblingDerivationCandidates<'a> = (Vec<DerivationSlot<'a>>, &'a [u32]);

/// Resolved ASM historical slots indexed by `(stream, scope_record, operand_record)`.
struct OperandSlots<'a> {
    /// The entity that each datum input names in agreement with the stored
    /// geometry of its datum.
    datum_inputs: HashMap<OperandKey<'a>, &'a DesignDatumEntity>,
    datum_face_candidates: HashMap<OperandKey<'a>, Option<Vec<i64>>>,
    bodies: HashMap<OperandKey<'a>, Option<BodyRecipeSlots>>,
    /// Every body operand whose design link and agreeing face clauses name two
    /// bodies.
    disputed_bodies: HashSet<OperandKey<'a>>,
    /// The BREP stream and the body slot of each `Combine` tool of another
    /// component.
    component_bodies: HashMap<OperandKey<'a>, Option<(&'a str, i64)>>,
    faces: HashMap<OperandKey<'a>, Option<(Vec<i64>, bool)>>,
    edges: HashMap<OperandKey<'a>, Option<(Vec<i64>, bool)>>,
    edge_sources: HashMap<OperandKey<'a>, Option<&'a str>>,
    vertices: HashMap<OperandKey<'a>, Option<(Vec<i64>, bool)>>,
    group_selected: HashMap<OperandKey<'a>, GroupSelected>,
    changed_reference_candidates: HashMap<OperandKey<'a>, Option<Vec<i64>>>,
    member_aliases: HashSet<OperandKey<'a>>,
    member_unresolved: HashMap<OperandKey<'a>, DesignUnresolvedMember>,
    /// Every face operand, with the complete face boundaries that its recipe
    /// binds where it selects no face.
    face_operands: HashMap<OperandKey<'a>, Option<&'a [i64]>>,
    /// Every vertex-recipe operand record.
    vertex_operands: HashSet<OperandKey<'a>>,
    /// Every edge, entity-selection, or vertex operand record, every body
    /// operand record that does not name only a face, every record of several
    /// face operands, and every member of an operand group.
    other_operands: HashSet<OperandKey<'a>>,
    /// Resolved sketch derivation recipe or body sources keyed by `(stream, sketch_ref, member_record)`.
    sketch_derivations: HashMap<OperandKey<'a>, DerivationSlot<'a>>,
    /// Sketch derivation sources that only the solved results select, by the
    /// same key; `None` where two derivations share it.
    sketch_derivation_assumed: HashMap<OperandKey<'a>, Option<AssumedDerivationSlot<'a>>>,
    /// Multi-history candidate sketch derivation sources and any single-level
    /// occurrence placement records read from compact `2E3AC990` locators,
    /// keyed by `(stream, sketch_ref, member_record)`.
    sketch_derivation_candidates: HashMap<OperandKey<'a>, SiblingDerivationCandidates<'a>>,
    /// Resolved direct sketch-entity derivation sources keyed by `(stream, sketch_ref, member_record)`.
    sketch_derivation_entities: HashMap<OperandKey<'a>, &'a str>,
}

/// Ordered-container path lookup for proving one feature strictly precedes
/// another in the document's ordered timeline tree.
struct OrderedFeaturePaths<'a> {
    paths: HashMap<&'a str, Vec<(&'a str, usize)>>,
}

impl<'a> OrderedFeaturePaths<'a> {
    fn build(containers: &'a [Container]) -> Self {
        let by_id: HashMap<&'a str, &'a Container> = containers
            .iter()
            .map(|container| (container.id().as_str(), container))
            .collect();
        let mut child_ids = HashSet::new();
        for container in containers {
            match container {
                Container::Ordered { members, .. } => {
                    for member in members {
                        if let Member::Container(child) = member {
                            child_ids.insert(child.as_str());
                        }
                    }
                }
                Container::Unordered { members, .. } => {
                    for member in members {
                        if let Member::Container(child) = member {
                            child_ids.insert(child.as_str());
                        }
                    }
                }
                Container::Unstated { .. } => {}
            }
        }
        let mut paths: HashMap<&'a str, Vec<(&'a str, usize)>> = HashMap::new();
        let mut visited = HashSet::new();
        for container in containers {
            if child_ids.contains(container.id().as_str()) {
                continue;
            }
            if matches!(container, Container::Ordered { .. }) {
                let mut stack = vec![(container.id().as_str(), Vec::<(&'a str, usize)>::new())];
                while let Some((cid, prefix)) = stack.pop() {
                    if !visited.insert(cid) {
                        continue;
                    }
                    let Some(Container::Ordered { members, .. }) = by_id.get(cid).copied() else {
                        continue;
                    };
                    for (index, member) in members.iter().enumerate() {
                        let mut path = prefix.clone();
                        path.push((cid, index));
                        match member {
                            Member::Feature(feature_id) => {
                                paths.entry(feature_id.as_str()).or_insert(path);
                            }
                            Member::Container(child) => {
                                stack.push((child.as_str(), path));
                            }
                        }
                    }
                }
            }
        }
        Self { paths }
    }

    fn strictly_precedes(&self, earlier: &FeatureId, later: &FeatureId) -> bool {
        let (Some(a), Some(b)) = (
            self.paths.get(earlier.as_str()),
            self.paths.get(later.as_str()),
        ) else {
            return false;
        };
        for ((ca, ia), (cb, ib)) in a.iter().zip(b.iter()) {
            if ca != cb {
                return false;
            }
            if ia != ib {
                return ia < ib;
            }
        }
        false
    }
}

impl<'a> OperandSlots<'a> {
    /// Whether a sketch derivation has a source that can bind to an entity.
    fn names_derivation_source(&self) -> bool {
        !(self.sketch_derivations.is_empty()
            && self.sketch_derivation_assumed.is_empty()
            && self.sketch_derivation_candidates.is_empty()
            && self.sketch_derivation_entities.is_empty())
    }

    /// Whether the source of a sketch derivation names an occurrence.
    fn names_derivation_occurrence(&self) -> bool {
        self.sketch_derivation_candidates
            .values()
            .any(|(_, occurrences)| !occurrences.is_empty())
            || self
                .sketch_derivation_assumed
                .values()
                .flatten()
                .any(|assumed| !assumed.occurrences.is_empty())
    }

    fn new(
        records: &'a Records,
        scope_histories: &HashMap<String, String>,
        losses: &mut Vec<LossNote>,
    ) -> Self {
        let bodies = unique_values(records.design_body_recipe_operands.iter().filter_map(
            |operand| {
                let stream = native_stream(&operand.id)?;
                if operand.resolved_body_slot.is_none() && operand.resolved_face_slot.is_none() {
                    return None;
                }
                Some((
                    (stream, operand.scope_record_index, operand.record_index()),
                    BodyRecipeSlots {
                        body: operand.resolved_body_slot,
                        face: operand.resolved_face_slot,
                    },
                ))
            },
        ));

        let disputed_bodies = records
            .design_body_recipe_operands
            .iter()
            .filter(|operand| operand.disputed_body_slot.is_some())
            .filter_map(|operand| {
                let stream = native_stream(&operand.id)?;
                Some((stream, operand.scope_record_index, operand.record_index()))
            })
            .collect();

        let component_bodies = unique_values(
            records
                .design_body_recipe_operands
                .iter()
                .filter_map(|operand| {
                    let stream = native_stream(&operand.id)?;
                    let body = operand.component_body.as_ref()?;
                    Some((
                        (stream, operand.scope_record_index, operand.record_index()),
                        (body.brep_source.as_str(), body.slot),
                    ))
                }),
        );

        let mut faces: HashMap<OperandKey<'a>, Option<(Vec<i64>, bool)>> =
            unique_values(records.design_face_operands.iter().filter_map(|operand| {
                let stream = native_stream(&operand.id)?;
                (!operand.resolved_face_slots.is_empty()).then_some((
                    (stream, operand.scope_record_index, operand.record_index()),
                    (operand.resolved_face_slots.clone(), false),
                ))
            }));

        let datum_scopes = records
            .design_parameter_scopes
            .iter()
            .filter(|scope| {
                matches!(
                    scope.kind(),
                    crate::records::feature::scope::DesignFeatureKind::WorkPlane
                        | crate::records::feature::scope::DesignFeatureKind::WorkAxis
                )
            })
            .filter_map(|scope| Some((native_stream(&scope.id)?, scope.record_index)))
            .collect::<HashSet<_>>();
        let mut datum_face_candidates: HashMap<OperandKey<'a>, Option<Vec<i64>>> = HashMap::new();
        for operand in &records.design_face_operands {
            let Some(stream) = native_stream(&operand.id) else {
                continue;
            };
            if !datum_scopes.contains(&(stream, operand.scope_record_index))
                || operand.recipe_kind != crate::records::recipes::ConstructionRecipeKind::Face
                || !operand.historical_support_contexts.is_empty()
                || operand.group_record_index().is_some()
            {
                continue;
            }
            let key = (stream, operand.scope_record_index, operand.record_index());
            if faces.contains_key(&key) {
                continue;
            }
            if let Some(slots) = crate::history::face_resolution::datum_referenced_face_slots(
                &operand.recipe_program,
                &operand.candidate_faces,
                &operand.unreferenced_candidate_faces,
                &operand.alternate_selector_candidate_faces,
            ) {
                datum_face_candidates
                    .entry(key)
                    .and_modify(|held| {
                        if held.as_ref() != Some(&slots) {
                            *held = None;
                        }
                    })
                    .or_insert(Some(slots));
            }
        }

        for scope in &records.design_parameter_scopes {
            let (Some(stream), Some(selection)) = (
                native_stream(&scope.id),
                scope
                    .hole_construction()
                    .and_then(|construction| construction.face_selection.as_ref()),
            ) else {
                continue;
            };
            if let Some((slot, assumed)) =
                crate::history::input_states::hole_start_face(scope, scope_histories)
            {
                faces
                    .entry((stream, scope.record_index, selection.record_index))
                    .or_insert(Some((vec![slot], assumed)));
            }
        }

        for scope in &records.design_parameter_scopes {
            if let (Some(stream), Some((record, slot))) = (
                native_stream(&scope.id),
                crate::history::input_states::direct_hole_start_face(
                    scope,
                    &records.design_face_operands,
                ),
            ) {
                faces
                    .entry((stream, scope.record_index, record))
                    .or_insert(Some((vec![slot], true)));
            }
        }

        for operation in &records.design_surface_trim_operations {
            let Some(stream) = native_stream(&operation.id) else {
                continue;
            };
            for piece in &operation.removed_pieces {
                if let Some(partition) = piece.partition {
                    let key = (stream, operation.scope_record_index, piece.record_index);
                    faces
                        .entry(key)
                        .or_insert(Some((vec![partition.face_slot], false)));
                }
            }
        }

        let mut group_faces: HashMap<OperandKey<'a>, Option<(Vec<i64>, bool)>> = HashMap::new();
        let mut group_edges: HashMap<OperandKey<'a>, Option<(Vec<i64>, bool)>> = HashMap::new();
        let mut group_selected: HashMap<OperandKey<'a>, GroupSelected> = HashMap::new();
        let mut member_aliases: HashSet<OperandKey<'a>> = HashSet::new();
        let mut member_unresolved: HashMap<OperandKey<'a>, DesignUnresolvedMember> = HashMap::new();
        for group in &records.design_construction_operand_groups {
            let Some(selected) = &group.selected else {
                continue;
            };
            let Some(stream) = native_stream(&group.id) else {
                continue;
            };
            if let Some(first) = group.members().first() {
                let key = (stream, group.scope_record_index, first.value);
                group_selected.entry(key).or_insert_with(|| GroupSelected {
                    entity: selected.entity,
                    slots: selected.slots.clone(),
                    inferred: selected.inferred,
                });
            }
            for (ordinal, (member, slot)) in group
                .members()
                .iter()
                .zip(&selected.member_slots)
                .enumerate()
            {
                let key = (stream, group.scope_record_index, member.value);
                if let Some(evidence) = selected
                    .member_evidence
                    .get(ordinal)
                    .and_then(Option::as_ref)
                {
                    match evidence {
                        DesignMemberEvidence::Alias => {
                            member_aliases.insert(key);
                        }
                        DesignMemberEvidence::Unresolved(unresolved) => {
                            member_unresolved
                                .entry(key)
                                .or_insert_with(|| unresolved.clone());
                        }
                    }
                }
                let Some(slot) = *slot else {
                    continue;
                };
                let key = (stream, group.scope_record_index, member.value);
                let target = match selected.entity {
                    DesignGroupEntity::Face => &mut group_faces,
                    DesignGroupEntity::Edge => &mut group_edges,
                };
                let candidate = (vec![slot], selected.inferred);
                target
                    .entry(key)
                    .and_modify(|held| {
                        if held.as_ref() != Some(&candidate) {
                            *held = None;
                        }
                    })
                    .or_insert(Some(candidate));
            }
        }

        // Merge group-selected faces and propagate inferred flags onto face operands.
        for (key, group_value) in group_faces {
            match faces.get_mut(&key) {
                Some(Some((_, inferred))) => {
                    if let Some((_, true)) = group_value {
                        *inferred = true;
                    }
                }
                Some(None) => {}
                None => {
                    faces.insert(key, group_value);
                }
            }
        }

        let mut edges = group_edges;
        for (key, slots) in unique_values(records.design_edge_identity_operands.iter().filter_map(
            |operand| {
                let stream = native_stream(&operand.id)?;
                let slots = match operand.resolved_edge_slot {
                    Some(slot) => vec![slot],
                    None if !operand.resolved_edge_slots.is_empty() => {
                        operand.resolved_edge_slots.clone()
                    }
                    None => return None,
                };
                Some((
                    (stream, operand.scope_record_index, operand.record_index()),
                    slots,
                ))
            },
        )) {
            edges
                .entry(key)
                .or_insert(slots.map(|slots| (slots, false)));
        }
        let mut assumptions = std::collections::HashMap::new();
        for operand in &records.design_edge_operands {
            if let Some(stream) = native_stream(&operand.id)
                .filter(|_| crate::design::edge_resolve::side_neighbor_assumed(operand))
            {
                assumptions
                    .entry((stream, operand.scope_record_index, operand.record_index()))
                    .or_insert_with(Vec::new)
                    .push(operand);
            }
        }
        for (key, slot) in
            unique_values(records.design_edge_operands.iter().filter_map(|operand| {
                let stream = native_stream(&operand.id)?;
                let key = (stream, operand.scope_record_index, operand.record_index());
                if matches!(
                    member_unresolved.get(&key).map(|entry| entry.reason),
                    Some(DesignUnresolvedMemberReason::ConflictingIdentities)
                ) {
                    return None;
                }
                Some((
                    key,
                    (
                        crate::design::edge_resolve::resolved_edge_operand(operand)?,
                        crate::design::edge_resolve::side_neighbor_assumed(operand),
                    ),
                ))
            }))
        {
            if let Some((_, true)) = slot {
                for operand in assumptions.get(&key).into_iter().flatten() {
                    crate::design::edge_resolve::note_side_neighbor_assumption(operand, losses);
                }
            }
            edges
                .entry(key)
                .and_modify(|entry| {
                    if let (Some((_, inferred)), Some((_, assumed))) = (entry, slot) {
                        *inferred |= assumed;
                    }
                })
                .or_insert(slot.map(|(slot, inferred)| (vec![slot], inferred)));
        }
        let mut edge_sources = HashMap::new();
        for (key, source) in
            unique_values(records.design_edge_operands.iter().filter_map(|operand| {
                let stream = native_stream(&operand.id)?;
                let key = (stream, operand.scope_record_index, operand.record_index());
                if matches!(
                    member_unresolved.get(&key).map(|entry| entry.reason),
                    Some(DesignUnresolvedMemberReason::ConflictingIdentities)
                ) {
                    return None;
                }
                crate::design::edge_resolve::resolved_edge_operand(operand)?;
                Some((key, operand.resolved_edge_source.as_deref()?))
            }))
        {
            edge_sources.insert(key, source);
        }
        for (key, slot) in unique_values(
            records
                .design_entity_selection_operands
                .iter()
                .filter_map(|operand| {
                    let stream = native_stream(&operand.id)?;
                    Some((
                        (stream, operand.scope_record_index, operand.record_index()),
                        operand.resolved_edge_slot?,
                    ))
                }),
        ) {
            edges
                .entry(key)
                .or_insert(slot.map(|slot| (vec![slot], false)));
        }

        let face_operands = records
            .design_face_operands
            .iter()
            .filter_map(|operand| {
                let stream = native_stream(&operand.id)?;
                Some((
                    (stream, operand.scope_record_index, operand.record_index()),
                    operand.recipe_face_bindings.as_deref(),
                ))
            })
            .collect();

        let mut vertex_entries: Vec<(OperandKey<'a>, (Vec<i64>, bool))> = records
            .design_edge_treatment_vertex_operands
            .iter()
            .filter_map(|operand| {
                let stream = native_stream(&operand.id)?;
                let resolution = operand.recipe.resolution?;
                Some((
                    (
                        stream,
                        operand.scope_record_index,
                        operand.recipe.record_index(),
                    ),
                    (vec![resolution.vertex_slot()], false),
                ))
            })
            .collect();
        for scope in &records.design_parameter_scopes {
            let Some(stream) = native_stream(&scope.id) else {
                continue;
            };
            if let Some(construction) = scope.work_plane_construction() {
                for recipe in construction.inputs() {
                    if let Some(resolution) = recipe.resolution {
                        vertex_entries.push((
                            (stream, scope.record_index, recipe.record_index()),
                            (vec![resolution.vertex_slot()], false),
                        ));
                    }
                }
            }
            if let Some(construction) = scope.work_point_construction() {
                for input in construction.rule.inputs() {
                    if let Some(
                        crate::records::feature::work_geometry::DesignWorkPointInputCarrier::VertexRecipe {
                            recipe,
                        },
                    ) = input.carrier()
                    {
                        if let Some(resolution) = recipe.resolution {
                            vertex_entries.push((
                                (stream, scope.record_index, recipe.record_index()),
                                (vec![resolution.vertex_slot()], false),
                            ));
                        }
                    }
                }
            }
        }
        let vertices = unique_values(vertex_entries);
        let vertex_operands = records
            .design_edge_treatment_vertex_operands
            .iter()
            .filter_map(|operand| {
                let stream = native_stream(&operand.id)?;
                Some((
                    stream,
                    operand.scope_record_index,
                    operand.recipe.record_index(),
                ))
            })
            .collect();

        let edge_keys = records.design_edge_operands.iter().map(|operand| {
            (
                &operand.id,
                operand.scope_record_index,
                operand.record_index(),
            )
        });
        let edge_identity_keys = records.design_edge_identity_operands.iter().map(|operand| {
            (
                &operand.id,
                operand.scope_record_index,
                operand.record_index(),
            )
        });
        let entity_keys = records
            .design_entity_selection_operands
            .iter()
            .map(|operand| {
                (
                    &operand.id,
                    operand.scope_record_index,
                    operand.record_index(),
                )
            });
        let vertex_keys = records
            .design_edge_treatment_vertex_operands
            .iter()
            .map(|operand| {
                (
                    &operand.id,
                    operand.scope_record_index,
                    operand.recipe.record_index(),
                )
            });
        let body_keys = records
            .design_body_recipe_operands
            .iter()
            .filter(|operand| {
                operand.resolved_body_slot.is_some() || operand.resolved_face_slot.is_none()
            })
            .map(|operand| {
                (
                    &operand.id,
                    operand.scope_record_index,
                    operand.record_index(),
                )
            });
        let mut face_records = HashSet::new();
        let face_keys = records
            .design_face_operands
            .iter()
            .map(|operand| {
                (
                    &operand.id,
                    operand.scope_record_index,
                    operand.record_index(),
                )
            })
            .filter(|&(id, scope, record)| {
                !face_records.insert((native_stream(id), scope, record))
            });
        let member_keys = records
            .design_construction_operand_groups
            .iter()
            .flat_map(|group| {
                let scope = group.scope_record_index;
                group
                    .members()
                    .iter()
                    .map(move |member| (&group.id, scope, member.value))
            });
        let other_operands = edge_keys
            .chain(edge_identity_keys)
            .chain(entity_keys)
            .chain(vertex_keys)
            .chain(body_keys)
            .chain(face_keys)
            .chain(member_keys)
            .filter_map(|(id, scope, record)| Some((native_stream(id)?, scope, record)))
            .collect();

        let changed_reference_candidates =
            unique_values(records.design_edge_operands.iter().filter_map(|operand| {
                Some((
                    (
                        native_stream(&operand.id)?,
                        operand.scope_record_index,
                        operand.record_index(),
                    ),
                    crate::design::edge_resolve::primary_side_changed_reference_pair_evidence(
                        operand,
                    )?,
                ))
            }));
        let datum_inputs = records
            .design_parameter_scopes
            .iter()
            .filter_map(|scope| Some((native_stream(&scope.id)?, scope)))
            .flat_map(|(stream, scope)| {
                scope.datum_inputs.iter().filter_map(move |input| {
                    Some((
                        (stream, scope.record_index, input.record_index),
                        input.entity.as_ref()?,
                    ))
                })
            })
            .collect();
        Self {
            datum_inputs,
            datum_face_candidates,
            bodies,
            disputed_bodies,
            component_bodies,
            faces,
            edges,
            edge_sources,
            vertices,
            group_selected,
            changed_reference_candidates,
            member_aliases,
            member_unresolved,
            face_operands,
            vertex_operands,
            other_operands,
            sketch_derivations: records
                .sketch_derivations
                .iter()
                .filter_map(|derivation| {
                    let resolved = derivation.resolved_source.as_ref()?;
                    let stream = native_stream(&derivation.id)?;
                    Some((
                        (
                            stream,
                            derivation.sketch_reference,
                            resolved.member_record_index,
                        ),
                        DerivationSlot::new(resolved),
                    ))
                })
                .collect(),
            sketch_derivation_assumed: unique_values(records.sketch_derivations.iter().filter_map(
                |derivation| {
                    let assumed = derivation.assumed_source.as_ref()?;
                    Some((
                        (
                            native_stream(&derivation.id)?,
                            derivation.sketch_reference,
                            derivation.source_reference,
                        ),
                        AssumedDerivationSlot {
                            derivation: &derivation.id,
                            slot: DerivationSlot::new(&assumed.source),
                            occurrences: &assumed.occurrence_records,
                        },
                    ))
                },
            )),
            sketch_derivation_candidates: records
                .sketch_derivations
                .iter()
                .filter_map(|derivation| {
                    let first = derivation.sibling_candidates.first()?;
                    let stream = native_stream(&derivation.id)?;
                    let entries = derivation
                        .sibling_candidates
                        .iter()
                        .map(DerivationSlot::new)
                        .collect();
                    Some((
                        (
                            stream,
                            derivation.sketch_reference,
                            first.member_record_index,
                        ),
                        (entries, derivation.sibling_occurrence_records.as_slice()),
                    ))
                })
                .collect(),
            sketch_derivation_entities: records
                .sketch_derivations
                .iter()
                .filter_map(|derivation| {
                    let resolved = derivation.resolved_sketch_source.as_ref()?;
                    let stream = native_stream(&derivation.id)?;
                    Some((
                        (
                            stream,
                            derivation.sketch_reference,
                            resolved.member_record_index,
                        ),
                        resolved.record_id.as_str(),
                    ))
                })
                .collect(),
        }
    }

    fn resolve_datum(&self, key: OperandKey<'_>) -> Option<(EntityKind, Vec<i64>, bool)> {
        if [&self.faces, &self.edges, &self.vertices]
            .iter()
            .any(|map| map.get(&key).is_some_and(Option::is_none))
            || self.bodies.get(&key).is_some_and(Option::is_none)
            || self
                .datum_face_candidates
                .get(&key)
                .is_some_and(Option::is_none)
        {
            return None;
        }
        let vertex = self.vertices.get(&key).and_then(|value| {
            value
                .as_ref()
                .map(|(slots, inferred)| (EntityKind::Vertex, slots.clone(), *inferred))
        });
        let mut found = None;
        for candidate in [
            self.resolve(key, ExpectedKind::Face).or_else(|| {
                self.datum_face_candidates
                    .get(&key)?
                    .as_ref()
                    .map(|slots| (EntityKind::Face, slots.clone(), true))
            }),
            self.resolve(key, ExpectedKind::Edge),
            self.resolve(key, ExpectedKind::Body),
            vertex,
        ]
        .into_iter()
        .flatten()
        {
            if (candidate.1.len() != 1 && !self.datum_face_candidates.contains_key(&key))
                || found.is_some()
            {
                return None;
            }
            found = Some(candidate);
        }
        found
    }

    /// The face slots that the one face operand of a record names, and whether
    /// they are the referenced candidates of a recipe that selects no face.
    /// `None` where the record has no face operand or also has another
    /// operand, its body recipe names a face that is not the only one of
    /// them, or its faces are inferred.
    fn sole_faces(&self, key: OperandKey<'_>) -> Option<(Vec<i64>, bool)> {
        if self.other_operands.contains(&key)
            || self.edges.contains_key(&key)
            || self.vertices.contains_key(&key)
        {
            return None;
        }
        let body_face = match self.bodies.get(&key) {
            None => None,
            Some(Some(BodyRecipeSlots {
                body: None,
                face: Some(face),
            })) => Some(*face),
            Some(_) => return None,
        };
        let (slots, candidates) = match self.faces.get(&key) {
            Some(Some((slots, false))) => (slots, false),
            Some(_) => return None,
            None => (self.datum_face_candidates.get(&key)?.as_ref()?, true),
        };
        body_face
            .is_none_or(|face| slots.as_slice() == [face])
            .then(|| (slots.clone(), candidates))
    }

    fn resolve(
        &self,
        key: OperandKey<'_>,
        expected: ExpectedKind,
    ) -> Option<(EntityKind, Vec<i64>, bool)> {
        match expected {
            ExpectedKind::Body => {
                let BodyRecipeSlots {
                    body: Some(body_slot),
                    ..
                } = (*self.bodies.get(&key)?)?
                else {
                    return None;
                };
                Some((EntityKind::Body, vec![body_slot], false))
            }
            ExpectedKind::Face => {
                if let Some(Some((slots, inferred))) = self.faces.get(&key) {
                    return Some((EntityKind::Face, slots.clone(), *inferred));
                }
                if let Some(Some(BodyRecipeSlots {
                    face: Some(face_slot),
                    ..
                })) = self.bodies.get(&key)
                {
                    return Some((EntityKind::Face, vec![*face_slot], false));
                }
                None
            }
            ExpectedKind::Edge => {
                let (slots, inferred) = self.edges.get(&key)?.as_ref()?;
                Some((EntityKind::Edge, slots.clone(), *inferred))
            }
            ExpectedKind::FaceOrBody => self
                .resolve(key, ExpectedKind::Face)
                .or_else(|| self.resolve(key, ExpectedKind::Body)),
            ExpectedKind::Any => {
                if let Some(Some((slots, inferred))) = self.faces.get(&key) {
                    return Some((EntityKind::Face, slots.clone(), *inferred));
                }
                if let Some(Some((slots, inferred))) = self.edges.get(&key) {
                    return Some((EntityKind::Edge, slots.clone(), *inferred));
                }
                if let Some(Some((slots, inferred))) = self.vertices.get(&key) {
                    return Some((EntityKind::Vertex, slots.clone(), *inferred));
                }
                if let Some(Some(BodyRecipeSlots { body, face })) = self.bodies.get(&key) {
                    if let (None, Some(face_slot)) = (body, face) {
                        return Some((EntityKind::Face, vec![*face_slot], false));
                    }
                    if let Some(body_slot) = body {
                        return Some((EntityKind::Body, vec![*body_slot], false));
                    }
                }
                None
            }
        }
    }
}

/// Canonical position key within a scope.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum PosKey {
    Start(ContainerId),
    AfterFeature(FeatureId),
    AfterContainer(ContainerId),
}

impl PosKey {
    fn of(position: &Position) -> Self {
        match position {
            Position::Start(id) => Self::Start(id.clone()),
            Position::After(Member::Feature(id)) => Self::AfterFeature(id.clone()),
            Position::After(Member::Container(id)) => Self::AfterContainer(id.clone()),
        }
    }
}

const PAGE_WORDS: usize = 64;
const PAGE_BITS: usize = PAGE_WORDS * 64;

/// Copy-on-write two-level bitset indexed by interned entity ids.
#[derive(Clone, Default)]
struct PagedBits {
    pages: Vec<Option<Arc<[u64; PAGE_WORDS]>>>,
    len: usize,
}

impl PagedBits {
    fn is_empty(&self) -> bool {
        self.len == 0
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.len
    }

    fn contains(&self, idx: usize) -> bool {
        let page_idx = idx / PAGE_BITS;
        let in_page = idx % PAGE_BITS;
        let word_idx = in_page / 64;
        let bit = 1u64 << (in_page % 64);
        self.pages
            .get(page_idx)
            .and_then(Option::as_ref)
            .is_some_and(|page| page[word_idx] & bit != 0)
    }

    fn insert(&mut self, idx: usize) -> bool {
        let page_idx = idx / PAGE_BITS;
        let in_page = idx % PAGE_BITS;
        let word_idx = in_page / 64;
        let bit = 1u64 << (in_page % 64);
        if self
            .pages
            .get(page_idx)
            .and_then(Option::as_ref)
            .is_some_and(|page| page[word_idx] & bit != 0)
        {
            return false;
        }
        if page_idx >= self.pages.len() {
            self.pages.resize(page_idx + 1, None);
        }
        if let Some(page) = &mut self.pages[page_idx] {
            Arc::make_mut(page)[word_idx] |= bit;
        } else {
            let mut words = [0u64; PAGE_WORDS];
            words[word_idx] = bit;
            self.pages[page_idx] = Some(Arc::new(words));
        }
        self.len += 1;
        true
    }

    fn remove(&mut self, idx: usize) -> bool {
        let page_idx = idx / PAGE_BITS;
        let Some(Some(page)) = self.pages.get_mut(page_idx) else {
            return false;
        };
        let in_page = idx % PAGE_BITS;
        let word_idx = in_page / 64;
        let bit = 1u64 << (in_page % 64);
        if page[word_idx] & bit == 0 {
            return false;
        }
        let words = Arc::make_mut(page);
        words[word_idx] &= !bit;
        self.len -= 1;
        if words.iter().all(|&word| word == 0) {
            self.pages[page_idx] = None;
        }
        true
    }

    fn union_with(&mut self, other: &Self) {
        if other.is_empty() {
            return;
        }
        if self.pages.len() < other.pages.len() {
            self.pages.resize(other.pages.len(), None);
        }
        for (dst, src) in self.pages.iter_mut().zip(other.pages.iter()) {
            let Some(src_page) = src else {
                continue;
            };
            match dst {
                None => {
                    let added: usize = src_page
                        .iter()
                        .map(|word| usize::try_from(word.count_ones()).unwrap_or(0))
                        .sum();
                    self.len += added;
                    *dst = Some(Arc::clone(src_page));
                }
                Some(dst_page) => {
                    if Arc::ptr_eq(dst_page, src_page) {
                        continue;
                    }
                    let added: usize = dst_page
                        .iter()
                        .zip(src_page.iter())
                        .map(|(&dw, &sw)| usize::try_from((!dw & sw).count_ones()).unwrap_or(0))
                        .sum();
                    if added > 0 {
                        let words = Arc::make_mut(dst_page);
                        for (dw, &sw) in words.iter_mut().zip(src_page.iter()) {
                            *dw |= sw;
                        }
                        self.len += added;
                    }
                }
            }
        }
    }

    #[cfg(test)]
    fn iter(&self) -> PagedBitsIter<'_> {
        PagedBitsIter {
            pages: &self.pages,
            page_idx: 0,
            word_idx: 0,
            word: 0,
            word_base: 0,
        }
    }
}

#[cfg(test)]
struct PagedBitsIter<'a> {
    pages: &'a [Option<Arc<[u64; PAGE_WORDS]>>],
    page_idx: usize,
    word_idx: usize,
    word: u64,
    word_base: usize,
}

#[cfg(test)]
impl Iterator for PagedBitsIter<'_> {
    type Item = usize;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if self.word != 0 {
                let tz = usize::try_from(self.word.trailing_zeros()).unwrap_or(0);
                self.word &= self.word - 1;
                return Some(self.word_base + tz);
            }
            let page = self.pages.get(self.page_idx)?;
            let Some(words) = page.as_deref() else {
                self.page_idx += 1;
                self.word_idx = 0;
                continue;
            };
            while self.word_idx < PAGE_WORDS {
                let word = words[self.word_idx];
                let idx = self.word_idx;
                self.word_idx += 1;
                if word != 0 {
                    self.word = word;
                    self.word_base = self.page_idx * PAGE_BITS + idx * 64;
                    break;
                }
            }
            if self.word == 0 {
                self.page_idx += 1;
                self.word_idx = 0;
            }
        }
    }
}

/// Live entity sets of a single resolved state, indexed by interned entity ids.
#[derive(Clone, Default)]
struct LiveState {
    bodies: Arc<PagedBits>,
    faces: Arc<PagedBits>,
    edges: Arc<PagedBits>,
    vertices: Arc<PagedBits>,
}

impl LiveState {
    fn set(&self, kind: EntityKind) -> &PagedBits {
        match kind {
            EntityKind::Body => &self.bodies,
            EntityKind::Face => &self.faces,
            EntityKind::Edge => &self.edges,
            EntityKind::Vertex => &self.vertices,
        }
    }
}

/// Interned pool of body, face, edge, and vertex ids for one scope's states.
#[derive(Default)]
struct EntityPool {
    bodies: Vec<BodyId>,
    body_index: FastMap<BodyId, usize>,
    faces: Vec<FaceId>,
    face_index: FastMap<FaceId, usize>,
    edges: Vec<EdgeId>,
    edge_index: FastMap<EdgeId, usize>,
    vertices: Vec<VertexId>,
    vertex_index: FastMap<VertexId, usize>,
    by_slot: [FastMap<i64, Vec<usize>>; 4],
}

impl EntityPool {
    fn record_slot(&mut self, kind: EntityKind, id: &str, idx: usize) {
        if let Some(slot) = parse_entity_slot(id) {
            self.by_slot[kind.index()]
                .entry(slot)
                .or_default()
                .push(idx);
        }
    }

    fn slot_candidates(&self, kind: EntityKind, slot: i64) -> Option<&[usize]> {
        self.by_slot[kind.index()].get(&slot).map(Vec::as_slice)
    }

    fn entity_str(&self, kind: EntityKind, idx: usize) -> &str {
        match kind {
            EntityKind::Body => self.bodies[idx].as_str(),
            EntityKind::Face => self.faces[idx].as_str(),
            EntityKind::Edge => self.edges[idx].as_str(),
            EntityKind::Vertex => self.vertices[idx].as_str(),
        }
    }

    fn entity_ref(&self, kind: EntityKind, idx: usize) -> EntityRef {
        match kind {
            EntityKind::Body => EntityRef::Body(self.bodies[idx].clone()),
            EntityKind::Face => EntityRef::Face(self.faces[idx].clone()),
            EntityKind::Edge => EntityRef::Edge(self.edges[idx].clone()),
            EntityKind::Vertex => EntityRef::Vertex(self.vertices[idx].clone()),
        }
    }

    fn intern_body(&mut self, id: &BodyId) -> usize {
        if let Some(&idx) = self.body_index.get(id) {
            return idx;
        }
        let idx = self.bodies.len();
        self.bodies.push(id.clone());
        self.body_index.insert(id.clone(), idx);
        self.record_slot(EntityKind::Body, id.as_str(), idx);
        idx
    }

    fn intern_face(&mut self, id: &FaceId) -> usize {
        if let Some(&idx) = self.face_index.get(id) {
            return idx;
        }
        let idx = self.faces.len();
        self.faces.push(id.clone());
        self.face_index.insert(id.clone(), idx);
        self.record_slot(EntityKind::Face, id.as_str(), idx);
        idx
    }

    fn intern_edge(&mut self, id: &EdgeId) -> usize {
        if let Some(&idx) = self.edge_index.get(id) {
            return idx;
        }
        let idx = self.edges.len();
        self.edges.push(id.clone());
        self.edge_index.insert(id.clone(), idx);
        self.record_slot(EntityKind::Edge, id.as_str(), idx);
        idx
    }

    fn intern_vertex(&mut self, id: &VertexId) -> usize {
        if let Some(&idx) = self.vertex_index.get(id) {
            return idx;
        }
        let idx = self.vertices.len();
        self.vertices.push(id.clone());
        self.vertex_index.insert(id.clone(), idx);
        self.record_slot(EntityKind::Vertex, id.as_str(), idx);
        idx
    }
}

#[derive(Clone)]
struct EdgeTopo {
    curve: Option<CurveId>,
    ends: Option<[VertexId; 2]>,
}

#[derive(Clone)]
struct FaceTopo {
    surface: SurfaceId,
    sense: Sense,
    loops: Vec<LoopId>,
    partial: bool,
}

#[derive(Default)]
struct OverlayTopoLayer {
    points: FastMap<String, FinitePoint3>,
    vertex_points: FastMap<String, PointId>,
    curves: FastMap<String, InlineCurve>,
    surfaces: FastMap<String, InlineSurface>,
    edges: FastMap<String, EdgeTopo>,
    coedges: FastMap<String, (EdgeId, Sense, Option<CurveId>)>,
    loops: FastMap<String, Vec<CoedgeId>>,
    faces: FastMap<String, FaceTopo>,
}

impl OverlayTopoLayer {
    fn record_topology(&mut self, topology: &Topology) {
        for point in &topology.points {
            self.points
                .insert(point.id.as_str().to_owned(), point.position());
        }
        for vertex in &topology.vertices {
            self.vertex_points
                .insert(vertex.id.as_str().to_owned(), vertex.point.clone());
        }
        for curve in &topology.curves {
            if let Some(inline) = curve.geometry.solved().and_then(InlineCurve::from_solved) {
                self.curves.insert(curve.id.as_str().to_owned(), inline);
            }
        }
        for surface in &topology.surfaces {
            if let Some(inline) = surface
                .geometry
                .solved()
                .and_then(InlineSurface::from_solved)
            {
                self.surfaces.insert(surface.id.as_str().to_owned(), inline);
            }
        }
        for edge in &topology.edges {
            self.edges.insert(
                edge.id.as_str().to_owned(),
                EdgeTopo {
                    curve: edge.carrier.curve().cloned(),
                    ends: edge
                        .ends
                        .as_ref()
                        .map(|ends| [ends.start.clone(), ends.end.clone()]),
                },
            );
        }
        for coedge in &topology.coedges {
            let local_curve = coedge
                .use_curve
                .as_ref()
                .map(|use_curve| use_curve.curve.clone());
            self.coedges.insert(
                coedge.id.as_str().to_owned(),
                (coedge.edge.clone(), coedge.sense, local_curve),
            );
        }
        for loop_rec in &topology.loops {
            if let LoopBoundary::Ring(ring) = &loop_rec.boundary {
                self.loops
                    .insert(loop_rec.id.as_str().to_owned(), ring.coedges().to_vec());
            }
        }
        for face in &topology.faces {
            self.faces
                .insert(face.id.as_str().to_owned(), face_topo_from(face));
        }
    }
}

fn face_topo_from(face: &cadmpeg_ir::topology::Face) -> FaceTopo {
    let (loops, partial) = match &face.loops {
        FaceLoops::Unspecified { loops } => (loops.clone(), false),
        FaceLoops::Classified { outer, inner } => (
            std::iter::once(outer.clone())
                .chain(inner.iter().cloned())
                .collect(),
            false,
        ),
        FaceLoops::PartialUnspecified { loops } => (loops.clone(), true),
        FaceLoops::PartialClassified { outer, inner } => (
            outer.iter().cloned().chain(inner.iter().cloned()).collect(),
            true,
        ),
    };
    FaceTopo {
        surface: face.surface.clone(),
        sense: face.sense,
        loops,
        partial,
    }
}

struct OwnedBaseTopo {
    points: FastMap<String, FinitePoint3>,
    vertex_points: FastMap<String, PointId>,
    curves: FastMap<String, (SolvedCurveGeometry, OnceLock<Option<InlineCurve>>)>,
    surfaces: FastMap<String, (SolvedSurfaceGeometry, OnceLock<Option<InlineSurface>>)>,
    /// The surfaces without a solved geometry.
    unsolved_surfaces: HashSet<String>,
    edges: FastMap<String, EdgeTopo>,
    coedges: FastMap<String, (EdgeId, Sense, Option<CurveId>)>,
    loops: FastMap<String, Vec<CoedgeId>>,
    faces: FastMap<String, FaceTopo>,
}

impl OwnedBaseTopo {
    fn from_topology(topology: &Topology) -> Self {
        let mut points = FastMap::with_capacity_and_hasher(
            topology.points.len(),
            std::hash::BuildHasherDefault::default(),
        );
        for point in &topology.points {
            points.insert(point.id.as_str().to_owned(), point.position());
        }
        let mut vertex_points = FastMap::with_capacity_and_hasher(
            topology.vertices.len(),
            std::hash::BuildHasherDefault::default(),
        );
        for vertex in &topology.vertices {
            vertex_points.insert(vertex.id.as_str().to_owned(), vertex.point.clone());
        }
        let mut curves = FastMap::with_capacity_and_hasher(
            topology.curves.len(),
            std::hash::BuildHasherDefault::default(),
        );
        for curve in &topology.curves {
            if let Some(solved) = curve.geometry.solved() {
                curves.insert(
                    curve.id.as_str().to_owned(),
                    (solved.clone(), OnceLock::new()),
                );
            }
        }
        let mut surfaces = FastMap::with_capacity_and_hasher(
            topology.surfaces.len(),
            std::hash::BuildHasherDefault::default(),
        );
        let mut unsolved_surfaces = HashSet::new();
        for surface in &topology.surfaces {
            if let Some(solved) = surface.geometry.solved() {
                surfaces.insert(
                    surface.id.as_str().to_owned(),
                    (solved.clone(), OnceLock::new()),
                );
            } else {
                unsolved_surfaces.insert(surface.id.as_str().to_owned());
            }
        }
        let mut edges = FastMap::with_capacity_and_hasher(
            topology.edges.len(),
            std::hash::BuildHasherDefault::default(),
        );
        for edge in &topology.edges {
            edges.insert(
                edge.id.as_str().to_owned(),
                EdgeTopo {
                    curve: edge.carrier.curve().cloned(),
                    ends: edge
                        .ends
                        .as_ref()
                        .map(|ends| [ends.start.clone(), ends.end.clone()]),
                },
            );
        }
        let mut coedges = FastMap::with_capacity_and_hasher(
            topology.coedges.len(),
            std::hash::BuildHasherDefault::default(),
        );
        for coedge in &topology.coedges {
            let local_curve = coedge
                .use_curve
                .as_ref()
                .map(|use_curve| use_curve.curve.clone());
            coedges.insert(
                coedge.id.as_str().to_owned(),
                (coedge.edge.clone(), coedge.sense, local_curve),
            );
        }
        let mut loops = FastMap::with_capacity_and_hasher(
            topology.loops.len(),
            std::hash::BuildHasherDefault::default(),
        );
        for loop_rec in &topology.loops {
            if let LoopBoundary::Ring(ring) = &loop_rec.boundary {
                loops.insert(loop_rec.id.as_str().to_owned(), ring.coedges().to_vec());
            }
        }
        let mut faces = FastMap::with_capacity_and_hasher(
            topology.faces.len(),
            std::hash::BuildHasherDefault::default(),
        );
        for face in &topology.faces {
            faces.insert(face.id.as_str().to_owned(), face_topo_from(face));
        }
        Self {
            points,
            vertex_points,
            curves,
            surfaces,
            unsolved_surfaces,
            edges,
            coedges,
            loops,
            faces,
        }
    }
}

struct BorrowedBaseTopo<'a> {
    points: FastMap<&'a str, FinitePoint3>,
    vertex_points: FastMap<&'a str, &'a PointId>,
    curves: FastMap<&'a str, (&'a SolvedCurveGeometry, OnceLock<Option<InlineCurve>>)>,
    surfaces: FastMap<&'a str, (&'a SolvedSurfaceGeometry, OnceLock<Option<InlineSurface>>)>,
    /// The surfaces without a solved geometry.
    unsolved_surfaces: HashSet<&'a str>,
    edges: FastMap<&'a str, EdgeTopo>,
    coedges: FastMap<&'a str, (&'a EdgeId, Sense, Option<&'a CurveId>)>,
    loops: FastMap<&'a str, &'a [CoedgeId]>,
    faces: FastMap<&'a str, &'a cadmpeg_ir::topology::Face>,
}

impl<'a> BorrowedBaseTopo<'a> {
    fn from_topology(topology: &'a Topology) -> Self {
        let mut points = FastMap::with_capacity_and_hasher(
            topology.points.len(),
            std::hash::BuildHasherDefault::default(),
        );
        for point in &topology.points {
            points.insert(point.id.as_str(), point.position());
        }
        let mut vertex_points = FastMap::with_capacity_and_hasher(
            topology.vertices.len(),
            std::hash::BuildHasherDefault::default(),
        );
        for vertex in &topology.vertices {
            vertex_points.insert(vertex.id.as_str(), &vertex.point);
        }
        let mut curves = FastMap::with_capacity_and_hasher(
            topology.curves.len(),
            std::hash::BuildHasherDefault::default(),
        );
        for curve in &topology.curves {
            if let Some(solved) = curve.geometry.solved() {
                curves.insert(curve.id.as_str(), (solved, OnceLock::new()));
            }
        }
        let mut surfaces = FastMap::with_capacity_and_hasher(
            topology.surfaces.len(),
            std::hash::BuildHasherDefault::default(),
        );
        let mut unsolved_surfaces = HashSet::new();
        for surface in &topology.surfaces {
            if let Some(solved) = surface.geometry.solved() {
                surfaces.insert(surface.id.as_str(), (solved, OnceLock::new()));
            } else {
                unsolved_surfaces.insert(surface.id.as_str());
            }
        }
        let mut edges = FastMap::with_capacity_and_hasher(
            topology.edges.len(),
            std::hash::BuildHasherDefault::default(),
        );
        for edge in &topology.edges {
            edges.insert(
                edge.id.as_str(),
                EdgeTopo {
                    curve: edge.carrier.curve().cloned(),
                    ends: edge
                        .ends
                        .as_ref()
                        .map(|ends| [ends.start.clone(), ends.end.clone()]),
                },
            );
        }
        let mut coedges = FastMap::with_capacity_and_hasher(
            topology.coedges.len(),
            std::hash::BuildHasherDefault::default(),
        );
        for coedge in &topology.coedges {
            let local_curve = coedge.use_curve.as_ref().map(|use_curve| &use_curve.curve);
            coedges.insert(
                coedge.id.as_str(),
                (&coedge.edge, coedge.sense, local_curve),
            );
        }
        let mut loops = FastMap::with_capacity_and_hasher(
            topology.loops.len(),
            std::hash::BuildHasherDefault::default(),
        );
        for loop_rec in &topology.loops {
            if let LoopBoundary::Ring(ring) = &loop_rec.boundary {
                loops.insert(loop_rec.id.as_str(), ring.coedges());
            }
        }
        let mut faces = FastMap::with_capacity_and_hasher(
            topology.faces.len(),
            std::hash::BuildHasherDefault::default(),
        );
        for face in &topology.faces {
            faces.insert(face.id.as_str(), face);
        }
        Self {
            points,
            vertex_points,
            curves,
            surfaces,
            unsolved_surfaces,
            edges,
            coedges,
            loops,
            faces,
        }
    }
}

enum BaseTopoLayer<'a> {
    Borrowed(Box<BorrowedBaseTopo<'a>>),
    Shared(&'a OwnedBaseTopo),
}

struct TopoIndex<'a> {
    base: BaseTopoLayer<'a>,
    overlay: OverlayTopoLayer,
    /// Every plane, or `None` for another geometry, of each surface that two
    /// states store differently or that a state stores without a readable
    /// geometry.
    restated_planes: FastMap<String, Vec<Option<PlaneSurface>>>,
    /// Every surface of each face that two states store on different surfaces.
    restated_surfaces: FastMap<String, BTreeSet<SurfaceId>>,
}

impl<'a> TopoIndex<'a> {
    fn new(geometry: &'a Topology, shared: Option<&'a SharedBaseGeometry>) -> Self {
        let base = match shared {
            Some(shared) => BaseTopoLayer::Shared(&shared.base),
            None => BaseTopoLayer::Borrowed(Box::new(BorrowedBaseTopo::from_topology(geometry))),
        };
        Self {
            base,
            overlay: OverlayTopoLayer::default(),
            restated_planes: FastMap::default(),
            restated_surfaces: FastMap::default(),
        }
    }

    fn record_topology(&mut self, topology: &Topology) {
        for surface in &topology.surfaces {
            let id = surface.id.as_str();
            let Some(held) = self.surface_plane(id) else {
                continue;
            };
            let plane = surface.geometry.solved().and_then(solved_plane);
            if held != plane {
                let planes = self
                    .restated_planes
                    .entry(id.to_owned())
                    .or_insert_with(|| vec![held]);
                if !planes.contains(&plane) {
                    planes.push(plane);
                }
            }
        }
        for face in &topology.faces {
            let Some(held) = self
                .face_surface(face.id.as_str())
                .filter(|held| **held != face.surface)
                .cloned()
            else {
                continue;
            };
            self.restated_surfaces
                .entry(face.id.as_str().to_owned())
                .or_default()
                .extend([held, face.surface.clone()]);
        }
        self.overlay.record_topology(topology);
        for surface in &topology.surfaces {
            let id = surface.id.as_str();
            if self.surface_plane(id).is_none() {
                self.restated_planes
                    .entry(id.to_owned())
                    .or_insert_with(|| vec![None]);
            }
        }
    }

    /// The plane of the stored surface `surface`, or an inner `None` where it
    /// has another geometry or none that is solved.
    fn surface_plane(&self, surface: &str) -> Option<Option<PlaneSurface>> {
        if let Some(inline) = self.overlay.surfaces.get(surface) {
            return Some(match inline {
                InlineSurface::Plane(plane) => Some(*plane),
                _ => None,
            });
        }
        match &self.base {
            BaseTopoLayer::Borrowed(b) => b
                .surfaces
                .get(surface)
                .map(|(s, _)| solved_plane(s))
                .or_else(|| b.unsolved_surfaces.contains(surface).then_some(None)),
            BaseTopoLayer::Shared(b) => b
                .surfaces
                .get(surface)
                .map(|(s, _)| solved_plane(s))
                .or_else(|| b.unsolved_surfaces.contains(surface).then_some(None)),
        }
    }

    fn face_surface(&self, face: &str) -> Option<&SurfaceId> {
        if let Some(topo) = self.overlay.faces.get(face) {
            return Some(&topo.surface);
        }
        match &self.base {
            BaseTopoLayer::Borrowed(b) => b.faces.get(face).map(|face| &face.surface),
            BaseTopoLayer::Shared(s) => s.faces.get(face).map(|face| &face.surface),
        }
    }

    /// The origin and unit normal of the plane of `face` in every state that
    /// stores the face or its surface. `None` where one of them is no plane.
    fn face_planes(&self, face: &FaceId) -> Option<Vec<(cadmpeg_ir::math::Point3, UnitVector3)>> {
        let surfaces = match self.restated_surfaces.get(face.as_str()) {
            Some(surfaces) => surfaces.iter().collect(),
            None => vec![self.face_surface(face.as_str())?],
        };
        let mut planes = Vec::new();
        for surface in surfaces {
            match self.restated_planes.get(surface.as_str()) {
                Some(restated) => planes.extend(restated.iter().copied()),
                None => planes.push(self.surface_plane(surface.as_str())?),
            }
        }
        planes
            .into_iter()
            .map(|plane| {
                let plane = plane?;
                Some((plane.origin().get(), *plane.frame().axis()))
            })
            .collect()
    }

    fn point_pos(&self, point: &str) -> Option<FinitePoint3> {
        self.overlay
            .points
            .get(point)
            .copied()
            .or_else(|| match &self.base {
                BaseTopoLayer::Borrowed(b) => b.points.get(point).copied(),
                BaseTopoLayer::Shared(s) => s.points.get(point).copied(),
            })
    }

    fn vertex_position(&self, vertex: &VertexId) -> Option<FinitePoint3> {
        let point_id = self
            .overlay
            .vertex_points
            .get(vertex.as_str())
            .or_else(|| match &self.base {
                BaseTopoLayer::Borrowed(b) => b.vertex_points.get(vertex.as_str()).copied(),
                BaseTopoLayer::Shared(s) => s.vertex_points.get(vertex.as_str()),
            })?;
        self.point_pos(point_id.as_str())
    }

    fn edge_ends(&self, edge: &EdgeId) -> Option<&[VertexId; 2]> {
        self.overlay
            .edges
            .get(edge.as_str())
            .or_else(|| match &self.base {
                BaseTopoLayer::Borrowed(b) => b.edges.get(edge.as_str()),
                BaseTopoLayer::Shared(s) => s.edges.get(edge.as_str()),
            })?
            .ends
            .as_ref()
    }

    fn inline_curve(&self, curve_id: &str) -> Option<InlineCurve> {
        if let Some(curve) = self.overlay.curves.get(curve_id) {
            return Some(curve.clone());
        }
        match &self.base {
            BaseTopoLayer::Borrowed(b) => {
                let (solved, cell) = b.curves.get(curve_id)?;
                cell.get_or_init(|| InlineCurve::from_solved(solved))
                    .clone()
            }
            BaseTopoLayer::Shared(s) => {
                let (solved, cell) = s.curves.get(curve_id)?;
                cell.get_or_init(|| InlineCurve::from_solved(solved))
                    .clone()
            }
        }
    }

    fn inline_surface(&self, surface_id: &str) -> Option<InlineSurface> {
        if let Some(surface) = self.overlay.surfaces.get(surface_id) {
            return Some(surface.clone());
        }
        match &self.base {
            BaseTopoLayer::Borrowed(b) => {
                let (solved, cell) = b.surfaces.get(surface_id)?;
                cell.get_or_init(|| InlineSurface::from_solved(solved))
                    .clone()
            }
            BaseTopoLayer::Shared(s) => {
                let (solved, cell) = s.surfaces.get(surface_id)?;
                cell.get_or_init(|| InlineSurface::from_solved(solved))
                    .clone()
            }
        }
    }

    fn edge_inline_curve(&self, edge: &EdgeId, forward: bool) -> Option<InlineCurve> {
        let topo = self
            .overlay
            .edges
            .get(edge.as_str())
            .or_else(|| match &self.base {
                BaseTopoLayer::Borrowed(b) => b.edges.get(edge.as_str()),
                BaseTopoLayer::Shared(s) => s.edges.get(edge.as_str()),
            })?;
        let mut curve = self.inline_curve(topo.curve.as_ref()?.as_str())?;
        if !forward {
            curve.reverse_parameterization()?;
        }
        Some(curve)
    }

    fn edge_endpoints(&self, edge: &EdgeId, forward: bool) -> Option<[FinitePoint3; 2]> {
        let [start, end] = self.edge_ends(edge)?;
        let start = self.vertex_position(start)?;
        let end = self.vertex_position(end)?;
        Some(if forward { [start, end] } else { [end, start] })
    }

    fn edge_direction(&self, edge: &EdgeId, forward: bool) -> Option<UnitVector3> {
        if let Some([p0, p1]) = self.edge_endpoints(edge, forward) {
            let a = p0.get();
            let b = p1.get();
            if let Some(dir) = UnitVector3::normalized(cadmpeg_ir::math::Vector3::new(
                b.x - a.x,
                b.y - a.y,
                b.z - a.z,
            )) {
                if matches!(
                    self.edge_inline_curve(edge, forward),
                    Some(InlineCurve::Line(_))
                ) {
                    return Some(dir);
                }
            }
        }
        None
    }

    fn single_loop_face_boundary(
        &self,
        face: &FaceId,
    ) -> Option<(Option<InlineSurface>, Vec<InlineCurve>)> {
        let (surface_id, loop_id): (&SurfaceId, &LoopId) =
            if let Some(topo) = self.overlay.faces.get(face.as_str()) {
                let [loop_id] = topo.loops.as_slice() else {
                    return None;
                };
                (&topo.surface, loop_id)
            } else {
                match &self.base {
                    BaseTopoLayer::Borrowed(b) => {
                        let face_rec = b.faces.get(face.as_str())?;
                        let loop_id = match &face_rec.loops {
                            FaceLoops::Unspecified { loops }
                            | FaceLoops::PartialUnspecified { loops } => match loops.as_slice() {
                                [only] => only,
                                _ => return None,
                            },
                            FaceLoops::Classified { outer, inner } => {
                                if !inner.is_empty() {
                                    return None;
                                }
                                outer
                            }
                            FaceLoops::PartialClassified { outer, inner } => {
                                match (outer.as_ref(), inner.as_slice()) {
                                    (Some(only), []) => only,
                                    (None, [only]) => only,
                                    _ => return None,
                                }
                            }
                        };
                        (&face_rec.surface, loop_id)
                    }
                    BaseTopoLayer::Shared(s) => {
                        let topo = s.faces.get(face.as_str())?;
                        let [loop_id] = topo.loops.as_slice() else {
                            return None;
                        };
                        (&topo.surface, loop_id)
                    }
                }
            };
        let surface = self.inline_surface(surface_id.as_str());
        let coedges: &[CoedgeId] = if let Some(list) = self.overlay.loops.get(loop_id.as_str()) {
            list.as_slice()
        } else {
            match &self.base {
                BaseTopoLayer::Borrowed(b) => b.loops.get(loop_id.as_str()).copied()?,
                BaseTopoLayer::Shared(s) => s.loops.get(loop_id.as_str()).map(Vec::as_slice)?,
            }
        };
        let mut curves = Vec::with_capacity(coedges.len());
        for coedge_id in coedges {
            let (edge_id, forward, local_curve): (&EdgeId, bool, Option<&str>) =
                if let Some((edge_id, sense, local_curve)) =
                    self.overlay.coedges.get(coedge_id.as_str())
                {
                    (
                        edge_id,
                        *sense == Sense::Forward,
                        local_curve.as_ref().map(cadmpeg_ir::ids::CurveId::as_str),
                    )
                } else {
                    match &self.base {
                        BaseTopoLayer::Borrowed(b) => {
                            let (edge_id, sense, local_curve) =
                                b.coedges.get(coedge_id.as_str())?;
                            (
                                *edge_id,
                                *sense == Sense::Forward,
                                local_curve.map(cadmpeg_ir::ids::CurveId::as_str),
                            )
                        }
                        BaseTopoLayer::Shared(s) => {
                            let (edge_id, sense, local_curve) =
                                s.coedges.get(coedge_id.as_str())?;
                            (
                                edge_id,
                                *sense == Sense::Forward,
                                local_curve.as_ref().map(cadmpeg_ir::ids::CurveId::as_str),
                            )
                        }
                    }
                };
            let curve = local_curve
                .and_then(|curve_id| self.inline_curve(curve_id))
                .and_then(|mut curve| {
                    if !forward {
                        curve.reverse_parameterization()?;
                    }
                    Some(curve)
                })
                .or_else(|| self.edge_inline_curve(edge_id, forward));
            if let Some(curve) = curve {
                curves.push(curve);
            }
        }
        Some((surface, curves))
    }

    /// The origin and outward unit normal of a planar face, oriented by the
    /// face's `sense`.
    fn face_oriented_plane(
        &self,
        face: &FaceId,
    ) -> Option<(cadmpeg_ir::math::Point3, cadmpeg_ir::math::Vector3)> {
        let (surface_id, sense) = if let Some(topo) = self.overlay.faces.get(face.as_str()) {
            (&topo.surface, topo.sense)
        } else {
            match &self.base {
                BaseTopoLayer::Borrowed(b) => {
                    let face_rec = b.faces.get(face.as_str())?;
                    (&face_rec.surface, face_rec.sense)
                }
                BaseTopoLayer::Shared(s) => {
                    let topo = s.faces.get(face.as_str())?;
                    (&topo.surface, topo.sense)
                }
            }
        };
        let InlineSurface::Plane(plane) = self.inline_surface(surface_id.as_str())? else {
            return None;
        };
        let normal = cadmpeg_ir::math::Vector3::from(*plane.frame().axis());
        let outward = if sense == Sense::Forward {
            normal
        } else {
            cadmpeg_ir::math::Vector3::new(-normal.x, -normal.y, -normal.z)
        };
        Some((plane.origin().get(), outward))
    }

    fn face_loop_info(&self, face: &FaceId) -> Option<(bool, usize)> {
        if let Some(topo) = self.overlay.faces.get(face.as_str()) {
            return Some((topo.partial, topo.loops.len()));
        }
        match &self.base {
            BaseTopoLayer::Borrowed(b) => {
                let face_rec = b.faces.get(face.as_str())?;
                Some(match &face_rec.loops {
                    FaceLoops::Unspecified { loops } => (false, loops.len()),
                    FaceLoops::Classified { inner, .. } => (false, 1 + inner.len()),
                    FaceLoops::PartialUnspecified { loops } => (true, loops.len()),
                    FaceLoops::PartialClassified { outer, inner } => {
                        (true, usize::from(outer.is_some()) + inner.len())
                    }
                })
            }
            BaseTopoLayer::Shared(s) => {
                let topo = s.faces.get(face.as_str())?;
                Some((topo.partial, topo.loops.len()))
            }
        }
    }
}

/// Resolved live states and ordered-container topology for one scope.
struct ScopeStates<'a> {
    pool: EntityPool,
    topo: TopoIndex<'a>,
    /// Features belonging to containers reachable from this scope.
    owned_features: FastSet<FeatureId>,
    /// Entering position of each feature in an ordered container of this scope.
    entering: FastMap<FeatureId, PosKey>,
    /// Rollback position of each ordered container in this scope.
    rollbacks: FastMap<ContainerId, PosKey>,
    /// Ordering of features across the scope's containers.
    order: super::read::FeatureOrder,
    /// Configurations of this scope (`vec![None]` if unconfigured).
    configurations: Vec<Option<ConfigurationId>>,
    active_configuration: Option<ConfigurationId>,
    /// Precomputed statelessness `(feature, config_index) -> bool`.
    stateless: FastMap<(FeatureId, usize), bool>,
    /// Stored current-state extents keyed by `CurrentState.at`.
    extents: FastMap<PosKey, LiveState>,
    /// Union of all current-state extents + unproduced bodies (for `Anchor::Current`).
    current_union: Option<LiveState>,
    /// Stored evaluations keyed by `(Position, configuration)`.
    evaluations: FastMap<(PosKey, Option<ConfigurationId>), Vec<LiveState>>,
}

struct ScopeMeta {
    owned_features: FastSet<FeatureId>,
    entering: FastMap<FeatureId, PosKey>,
    rollbacks: FastMap<ContainerId, PosKey>,
    order: super::read::FeatureOrder,
    configurations: Vec<Option<ConfigurationId>>,
    active_configuration: Option<ConfigurationId>,
    stateless: FastMap<(FeatureId, usize), bool>,
}

impl ScopeMeta {
    fn collect(ir: &CadIr, scope_def: &ProductDefinitionId) -> Option<Self> {
        let scope = ir
            .design
            .scopes
            .iter()
            .find(|scope| &scope.definition == scope_def)?;

        // Collect all containers and features reachable from `scope.roots`.
        let containers_by_id: FastMap<&ContainerId, &Container> = ir
            .design
            .containers
            .iter()
            .map(|container| (container.id(), container))
            .collect();
        let mut owned_features = FastSet::default();
        let mut entering = FastMap::default();
        let mut rollbacks = FastMap::default();
        let mut stack: Vec<&ContainerId> = scope.roots.iter().collect();
        let mut visited_containers = FastSet::default();
        while let Some(cid) = stack.pop() {
            if !visited_containers.insert(cid) {
                continue;
            }
            let Some(&container) = containers_by_id.get(cid) else {
                continue;
            };
            match container {
                Container::Ordered {
                    id,
                    members,
                    rollback,
                    ..
                } => {
                    if let Some(pos) = container_rollback_position(id, members, rollback.as_ref()) {
                        rollbacks.insert(id.clone(), pos);
                    }
                    let mut prev_pos = PosKey::Start(id.clone());
                    for member in members {
                        match member {
                            Member::Feature(fid) => {
                                owned_features.insert(fid.clone());
                                entering.insert(fid.clone(), prev_pos);
                                prev_pos = PosKey::AfterFeature(fid.clone());
                            }
                            Member::Container(child) => {
                                stack.push(child);
                                prev_pos = PosKey::AfterContainer(child.clone());
                            }
                        }
                    }
                }
                Container::Unordered { members, .. } => {
                    for member in members {
                        match member {
                            Member::Feature(fid) => {
                                owned_features.insert(fid.clone());
                            }
                            Member::Container(child) => stack.push(child),
                        }
                    }
                }
                Container::Unstated { .. } => {}
            }
        }

        let scope_configs: Vec<Option<ConfigurationId>> = {
            let configs: Vec<Option<ConfigurationId>> = ir
                .design
                .configurations
                .iter()
                .filter(|config| &config.scope == scope_def)
                .map(|config| Some(config.id.clone()))
                .collect();
            if configs.is_empty() {
                vec![None]
            } else {
                configs
            }
        };
        let active_configuration = scope.active_configuration.clone();

        let mut stateless = FastMap::default();
        for fid in &owned_features {
            for (cidx, config) in scope_configs.iter().enumerate() {
                if ir.is_stateless(fid, config.as_ref()) == Ok(true) {
                    stateless.insert((fid.clone(), cidx), true);
                }
            }
        }

        Some(Self {
            owned_features,
            entering,
            rollbacks,
            order: super::read::FeatureOrder::new(&ir.design.containers),
            configurations: scope_configs,
            active_configuration,
            stateless,
        })
    }
}

impl<'a> ScopeStates<'a> {
    fn build(
        geometry: &'a Topology,
        scopes: &[cadmpeg_ir::design::scope::DesignScope],
        evals: &[cadmpeg_ir::design::evaluation::Evaluation],
        scope_def: &ProductDefinitionId,
        meta: ScopeMeta,
        shared_base: Option<&'a SharedBaseGeometry>,
    ) -> Option<Self> {
        let scope = scopes.iter().find(|scope| &scope.definition == scope_def)?;
        let scope_evals: Vec<&cadmpeg_ir::design::evaluation::Evaluation> = evals
            .iter()
            .filter(|eval| &eval.scope == scope_def && eval.content.is_some())
            .collect();
        if scope.current.is_empty() && scope.unproduced.is_empty() && scope_evals.is_empty() {
            return None;
        }

        let mut pool = EntityPool::default();
        let mut topo = TopoIndex::new(geometry, shared_base);
        let reach = match shared_base {
            Some(shared) => GeometryReach::Shared(&shared.reach),
            None => GeometryReach::Borrowed(Box::new(BorrowedReach::from_topology(geometry))),
        };
        let mut extents = FastMap::default();
        let mut current_union = LiveState::default();
        let mut has_current = false;
        for state in &scope.current {
            let live = reach.extent(&state.bodies, &mut pool);
            merge_live(&mut current_union, &live);
            has_current = true;
            extents.insert(PosKey::of(&state.at), live);
        }
        if !scope.unproduced.is_empty() {
            let live = reach.extent(&scope.unproduced, &mut pool);
            merge_live(&mut current_union, &live);
            has_current = true;
        }

        // Resolve only the evaluations of `scope_def` needed by `Evaluated::State` targets,
        // moving single-use non-output intermediates instead of cloning their live state.
        for eval in &scope_evals {
            if let Some(content) = &eval.content {
                topo.record_topology(&content.delta.records);
            }
        }

        let eval_by_id: FastMap<&str, usize> = scope_evals
            .iter()
            .enumerate()
            .map(|(idx, eval)| (eval.id.as_str(), idx))
            .collect();
        let parent: Vec<Option<usize>> = scope_evals
            .iter()
            .map(|eval| {
                eval.content
                    .as_ref()
                    .and_then(|content| match &content.base {
                        StateBase::Evaluation(base_id) => eval_by_id.get(base_id.as_str()).copied(),
                        _ => None,
                    })
            })
            .collect();
        let mut visit_state = vec![0u8; scope_evals.len()];
        let mut resolvable = vec![false; scope_evals.len()];
        let mut order = Vec::with_capacity(scope_evals.len());
        let mut stack = Vec::new();
        for start in 0..scope_evals.len() {
            if !matches!(scope_evals[start].of, Evaluated::State(_)) || visit_state[start] != 0 {
                continue;
            }
            stack.push((start, false));
            while let Some((idx, expanded)) = stack.pop() {
                if expanded {
                    if visit_state[idx] == 1 {
                        let can_resolve = match &scope_evals[idx].content {
                            Some(content) => match &content.base {
                                StateBase::Empty | StateBase::Current(_) => true,
                                StateBase::Evaluation(_) => {
                                    parent[idx].is_some_and(|p| resolvable[p])
                                }
                            },
                            None => false,
                        };
                        resolvable[idx] = can_resolve;
                        visit_state[idx] = 2;
                        if can_resolve {
                            order.push(idx);
                        }
                    }
                    continue;
                }
                if visit_state[idx] != 0 {
                    continue;
                }
                visit_state[idx] = 1;
                stack.push((idx, true));
                if let Some(p) = parent[idx] {
                    if visit_state[p] == 0 {
                        stack.push((p, false));
                    }
                }
            }
        }
        let mut remaining_uses = vec![0usize; scope_evals.len()];
        for &idx in &order {
            if let Some(p) = parent[idx] {
                remaining_uses[p] += 1;
            }
        }
        let mut resolved_evals: Vec<Option<LiveState>> = vec![None; scope_evals.len()];
        for idx in order {
            let Some(content) = &scope_evals[idx].content else {
                continue;
            };
            let base_state = match &content.base {
                StateBase::Empty => Some(LiveState::default()),
                StateBase::Current(pos) => extents.get(&PosKey::of(pos)).cloned(),
                StateBase::Evaluation(_) => parent[idx].and_then(|bidx| {
                    remaining_uses[bidx] -= 1;
                    let want_output = matches!(scope_evals[bidx].of, Evaluated::State(_));
                    if remaining_uses[bidx] == 0 && !want_output {
                        resolved_evals[bidx].take()
                    } else {
                        resolved_evals[bidx].clone()
                    }
                }),
            };
            let Some(mut live) = base_state else {
                continue;
            };
            apply_delta(
                &mut live,
                &content.delta.records,
                &content.delta.removed,
                &mut pool,
            );
            resolved_evals[idx] = Some(live);
        }

        let mut evaluations: FastMap<(PosKey, Option<ConfigurationId>), Vec<LiveState>> =
            FastMap::default();
        for (eval, live) in scope_evals.into_iter().zip(resolved_evals) {
            let Some(live) = live else {
                continue;
            };
            if let Evaluated::State(pos) = &eval.of {
                evaluations
                    .entry((PosKey::of(pos), eval.configuration.clone()))
                    .or_default()
                    .push(live);
            }
        }

        Some(Self {
            pool,
            topo,
            owned_features: meta.owned_features,
            entering: meta.entering,
            rollbacks: meta.rollbacks,
            order: meta.order,
            configurations: meta.configurations,
            active_configuration: meta.active_configuration,
            stateless: meta.stateless,
            extents,
            current_union: has_current.then_some(current_union),
            evaluations,
        })
    }

    fn owns_feature(&self, feature: &FeatureId) -> bool {
        self.owned_features.contains(feature)
    }

    fn precedes(&self, target: &FeatureId, holder: &FeatureId) -> bool {
        self.order.precedes(target, holder)
    }

    fn rollback_position(&self, mut pos: PosKey) -> PosKey {
        for _ in 0..=self.rollbacks.len() {
            let PosKey::AfterContainer(ref cid) = pos else {
                return pos;
            };
            let Some(at) = self.rollbacks.get(cid) else {
                return pos;
            };
            if *at == pos {
                return pos;
            }
            pos = at.clone();
        }
        pos
    }

    fn effective_position(&self, mut pos: PosKey, config_index: usize) -> PosKey {
        for _ in 0..=self.owned_features.len() {
            pos = self.rollback_position(pos);
            let PosKey::AfterFeature(ref fid) = pos else {
                return pos;
            };
            if !self
                .stateless
                .get(&(fid.clone(), config_index))
                .copied()
                .unwrap_or(false)
            {
                return pos;
            }
            let Some(entering) = self.entering.get(fid) else {
                return pos;
            };
            pos = entering.clone();
        }
        pos
    }

    /// Whether `anchor` of a selection of `feature` names a state of the scope
    /// that the document does not store where `anchored_states` finds none,
    /// matching `cadmpeg-ir`'s `names_unstored_state` rule (§5.8).
    fn names_unstored(&self, feature: &FeatureId, anchor: &Anchor) -> bool {
        match anchor {
            Anchor::Native(_) => false,
            Anchor::Current => self.current_union.is_none(),
            Anchor::Pinned(_) => true,
            Anchor::Input => self.entering.contains_key(feature),
        }
    }

    /// All stored states at `anchor` for `feature`, matching `cadmpeg-ir`'s
    /// `anchored_states` rule (§5.4, §5.8).
    fn anchored_states(&self, feature: &FeatureId, anchor: &Anchor) -> Vec<&LiveState> {
        let raw_position = match anchor {
            Anchor::Current => return self.current_union.as_ref().into_iter().collect(),
            Anchor::Native(_) => return Vec::new(),
            Anchor::Pinned(position) => PosKey::of(position),
            Anchor::Input => match self.entering.get(feature) {
                Some(pos) => pos.clone(),
                None => return Vec::new(),
            },
        };
        let position = self.rollback_position(raw_position);
        if let Some(extent) = self.extents.get(&position) {
            return vec![extent];
        }
        let mut stored = Vec::new();
        let mut seen_extent = false;
        for (cidx, config) in self.configurations.iter().enumerate() {
            let effective = self.effective_position(position.clone(), cidx);
            if *config == self.active_configuration {
                let matched_extent = self.extents.get(&effective).or_else(|| {
                    self.extents.iter().find_map(|(at, live)| {
                        (self.effective_position(at.clone(), cidx) == effective).then_some(live)
                    })
                });
                if let Some(extent) = matched_extent {
                    if !seen_extent {
                        seen_extent = true;
                        stored.push(extent);
                    }
                    continue;
                }
            }
            if let Some(evals) = self.evaluations.get(&(effective, config.clone())) {
                stored.extend(evals.iter());
            }
        }
        stored
    }

    /// The number of distinct entities of `kind` at `slot` in the states `stored`.
    fn slot_entities(
        &self,
        stored: &[&LiveState],
        prefix: &str,
        brep_source: Option<&str>,
        kind: EntityKind,
        slot: i64,
    ) -> usize {
        if stored.is_empty() {
            return 0;
        }
        let Some(candidates) = self.pool.slot_candidates(kind, slot) else {
            return 0;
        };
        candidates
            .iter()
            .copied()
            .filter(|&idx| {
                entity_matches_slot(self.pool.entity_str(kind, idx), prefix, brep_source, slot)
                    && stored.iter().any(|state| state.set(kind).contains(idx))
            })
            .count()
    }

    fn slot_in_other_state(
        &self,
        excluded: &[&LiveState],
        prefix: &str,
        brep_source: Option<&str>,
        kind: EntityKind,
        slot: i64,
    ) -> bool {
        let Some(candidates) = self.pool.slot_candidates(kind, slot) else {
            return false;
        };
        let matching: Vec<usize> = candidates
            .iter()
            .copied()
            .filter(|&idx| {
                entity_matches_slot(self.pool.entity_str(kind, idx), prefix, brep_source, slot)
            })
            .collect();
        if matching.is_empty() {
            return false;
        }
        let excluded_ptrs: FastSet<*const LiveState> = excluded
            .iter()
            .map(|state| std::ptr::from_ref::<LiveState>(*state))
            .collect();
        self.current_union
            .iter()
            .chain(self.extents.values())
            .chain(self.evaluations.values().flatten())
            .filter(|state| !excluded_ptrs.contains(&std::ptr::from_ref::<LiveState>(*state)))
            .any(|state| {
                let held = state.set(kind);
                matching.iter().any(|&idx| held.contains(idx))
            })
    }

    /// Resolve `(kind, slot)` uniquely across every state in `stored`.
    fn match_slot(
        &self,
        stored: &[&LiveState],
        prefix: &str,
        brep_source: Option<&str>,
        kind: EntityKind,
        slot: i64,
    ) -> Option<EntityRef> {
        let (&first, rest) = stored.split_first()?;
        let candidates = self.pool.slot_candidates(kind, slot)?;
        let first_set = first.set(kind);
        let mut matched = candidates.iter().copied().filter(|&idx| {
            first_set.contains(idx)
                && entity_matches_slot(self.pool.entity_str(kind, idx), prefix, brep_source, slot)
        });
        let only = matched.next()?;
        if matched.next().is_some() {
            return None;
        }
        if !rest.iter().all(|state| state.set(kind).contains(only)) {
            return None;
        }
        Some(self.pool.entity_ref(kind, only))
    }

    fn edge_slot_candidates(
        &self,
        stored: &[&LiveState],
        prefix: &str,
        brep_source: Option<&str>,
        slot: i64,
    ) -> Vec<EntityRef> {
        let Some((&first, rest)) = stored.split_first() else {
            return Vec::new();
        };
        let Some(candidates) = self.pool.slot_candidates(EntityKind::Edge, slot) else {
            return Vec::new();
        };
        let mut out = candidates
            .iter()
            .copied()
            .filter(|&idx| {
                first.edges.contains(idx)
                    && entity_matches_slot(self.pool.edges[idx].as_str(), prefix, brep_source, slot)
                    && rest.iter().all(|state| state.edges.contains(idx))
            })
            .map(|idx| EntityRef::Edge(self.pool.edges[idx].clone()))
            .collect::<Vec<_>>();
        out.sort();
        out.dedup();
        out
    }

    fn edge_slot_in_other_state(
        &self,
        stored: &[&LiveState],
        prefix: &str,
        brep_source: Option<&str>,
        slot: i64,
    ) -> bool {
        let Some(candidates) = self.pool.slot_candidates(EntityKind::Edge, slot) else {
            return false;
        };
        candidates.iter().copied().any(|idx| {
            entity_matches_slot(self.pool.edges[idx].as_str(), prefix, brep_source, slot)
                && !stored.iter().any(|state| state.edges.contains(idx))
        })
    }
}

fn integer_native_record(pick: &Picked) -> Option<u32> {
    let NativeNameValue::Integers(values) = &pick.native.as_ref()?.value else {
        return None;
    };
    let &[value] = values.as_slice() else {
        return None;
    };
    u32::try_from(value).ok()
}

/// Clears the resolved entities of `picks`. Where the picks that a rule
/// resolves to are no longer distinct without them, the rule states no such
/// picks. Returns the number of picks that stated resolved entities.
fn clear_resolved<O: MemberOrder>(picks: &mut Picks<O>) -> usize {
    match picks {
        Picks::Unread => 0,
        Picks::Named(members) => clear_members(members),
        Picks::Rule {
            terms,
            excluded,
            resolved,
        } => {
            let together = match resolved {
                Some(members) => {
                    let stated = members
                        .as_slice()
                        .iter()
                        .filter(|pick| pick.resolved.is_some())
                        .count();
                    if clear_members(members) < stated {
                        *resolved = None;
                    }
                    stated
                }
                None => 0,
            };
            terms
                .iter_mut()
                .chain(excluded.iter_mut())
                .map(|term| clear_members(&mut term.seeds))
                .sum::<usize>()
                + together
        }
    }
}

fn clear_members<O: MemberOrder>(members: &mut Members<Picked, O>) -> usize {
    let mut picks = members.as_slice().to_vec();
    let mut cleared = 0usize;
    let mut changed = false;
    for pick in picks.iter_mut().filter(|pick| pick.context.is_none()) {
        if pick.resolved.take().is_some() {
            cleared += 1;
            changed = true;
        }
        match &mut pick.resolution {
            Some(PickResolution::Alias) => {
                pick.resolution = None;
                changed = true;
            }
            Some(PickResolution::Unresolved(unresolved)) if unresolved.candidates.is_some() => {
                unresolved.candidates = None;
                changed = true;
            }
            _ => {}
        }
    }
    if !changed {
        return 0;
    }
    match Members::new(picks) {
        Ok(rebuilt) => {
            *members = rebuilt;
            cleared
        }
        Err(_) => 0,
    }
}

fn container_rollback_position(
    id: &ContainerId,
    members: &[Member],
    rollback: Option<&Rollback>,
) -> Option<PosKey> {
    let prefix = match rollback {
        None => return None,
        Some(Rollback::End) => members,
        Some(Rollback::Before(marker)) => {
            let at = members.iter().position(|member| member == marker)?;
            &members[..at]
        }
    };
    Some(
        prefix
            .iter()
            .rev()
            .find_map(|member| match member {
                Member::Feature(fid) => Some(PosKey::AfterFeature(fid.clone())),
                Member::Container(_) => None,
            })
            .unwrap_or_else(|| PosKey::Start(id.clone())),
    )
}

fn parse_entity_slot(id: &str) -> Option<i64> {
    let (_, slot_text) = id.rsplit_once(":entity#")?;
    slot_text.parse::<i64>().ok()
}

/// The entities that the named picks of `selection` resolve to.
fn named_entities<O: MemberOrder>(selection: &Selection<O>) -> Vec<EntityRef> {
    let Picks::Named(members) = &selection.picks else {
        return Vec::new();
    };
    members
        .as_slice()
        .iter()
        .filter_map(|pick| pick.resolved.as_ref())
        .flatten()
        .cloned()
        .collect()
}

/// Whether an entity id names the BREP stream `source`. The id of an entity of
/// the only model BREP can name no stream.
fn id_names_brep(id: &str, source: &str) -> bool {
    id.split_once(":entity#")
        .and_then(|(namespace, _)| namespace.strip_suffix("/brep"))
        .and_then(|namespace| namespace.strip_suffix(source))
        .is_some_and(|namespace| namespace.ends_with("brep/"))
}

fn entity_matches_slot(id: &str, prefix: &str, brep_source: Option<&str>, slot: i64) -> bool {
    let Some(rest) = id.strip_prefix("f3d:") else {
        return false;
    };
    let local = if prefix.is_empty() {
        if rest.contains('@') {
            return false;
        }
        rest
    } else {
        let Some(local) = rest.strip_prefix(prefix) else {
            return false;
        };
        local
    };
    let Some((ns, slot_text)) = local.split_once(":entity#") else {
        return false;
    };
    if slot_text.parse::<i64>().ok() != Some(slot) {
        return false;
    }
    if ns == "brep" {
        return true;
    }
    let Some(source) = ns
        .strip_prefix("brep/")
        .and_then(|s| s.strip_suffix("/brep"))
    else {
        return false;
    };
    brep_source.is_none_or(|expected| source == expected)
}

fn merge_bits(target: &mut Arc<PagedBits>, source: &Arc<PagedBits>) {
    if source.is_empty() || Arc::ptr_eq(target, source) {
        return;
    }
    if target.is_empty() {
        *target = Arc::clone(source);
        return;
    }
    Arc::make_mut(target).union_with(source);
}

fn merge_live(target: &mut LiveState, source: &LiveState) {
    merge_bits(&mut target.bodies, &source.bodies);
    merge_bits(&mut target.faces, &source.faces);
    merge_bits(&mut target.edges, &source.edges);
    merge_bits(&mut target.vertices, &source.vertices);
}

fn apply_delta(
    live: &mut LiveState,
    records: &Topology,
    removed: &[RecordRef],
    pool: &mut EntityPool,
) {
    for record in removed {
        match record {
            RecordRef::Body(id) => {
                if let Some(&idx) = pool.body_index.get(id) {
                    if live.bodies.contains(idx) {
                        Arc::make_mut(&mut live.bodies).remove(idx);
                    }
                }
            }
            RecordRef::Face(id) => {
                if let Some(&idx) = pool.face_index.get(id) {
                    if live.faces.contains(idx) {
                        Arc::make_mut(&mut live.faces).remove(idx);
                    }
                }
            }
            RecordRef::Edge(id) => {
                if let Some(&idx) = pool.edge_index.get(id) {
                    if live.edges.contains(idx) {
                        Arc::make_mut(&mut live.edges).remove(idx);
                    }
                }
            }
            RecordRef::Vertex(id) => {
                if let Some(&idx) = pool.vertex_index.get(id) {
                    if live.vertices.contains(idx) {
                        Arc::make_mut(&mut live.vertices).remove(idx);
                    }
                }
            }
            _ => {}
        }
    }
    for body in &records.bodies {
        let idx = pool.intern_body(&body.id);
        if !live.bodies.contains(idx) {
            Arc::make_mut(&mut live.bodies).insert(idx);
        }
    }
    for face in &records.faces {
        let idx = pool.intern_face(&face.id);
        if !live.faces.contains(idx) {
            Arc::make_mut(&mut live.faces).insert(idx);
        }
    }
    for edge in &records.edges {
        let idx = pool.intern_edge(&edge.id);
        if !live.edges.contains(idx) {
            Arc::make_mut(&mut live.edges).insert(idx);
        }
    }
    for vertex in &records.vertices {
        let idx = pool.intern_vertex(&vertex.id);
        if !live.vertices.contains(idx) {
            Arc::make_mut(&mut live.vertices).insert(idx);
        }
    }
}

/// Reachability graph over a topology for extracting current-state extents. `N`
/// names a record; `V`, `E` and `F` hold vertex, edge and face ids.
struct Reach<N, V, E, F> {
    body_regions: FastMap<N, Vec<N>>,
    region_shells: FastMap<N, Vec<N>>,
    shell_faces: FastMap<N, Vec<F>>,
    shell_edges: FastMap<N, Vec<E>>,
    shell_vertices: FastMap<N, Vec<V>>,
    face_loops: FastMap<N, Vec<N>>,
    loop_edges: FastMap<N, Vec<E>>,
    loop_vertices: FastMap<N, Vec<V>>,
    edge_vertices: FastMap<N, Vec<V>>,
    body_set: FastSet<N>,
}

/// Owns its ids, so that it outlives edits of `ir`.
type OwnedReach = Reach<String, VertexId, EdgeId, FaceId>;
type BorrowedReach<'a> = Reach<&'a str, &'a VertexId, &'a EdgeId, &'a FaceId>;

impl OwnedReach {
    fn from_topology(geometry: &Topology) -> Self {
        Self::index(
            geometry,
            str::to_owned,
            VertexId::clone,
            EdgeId::clone,
            FaceId::clone,
        )
    }
}

impl<'a> BorrowedReach<'a> {
    fn from_topology(geometry: &'a Topology) -> Self {
        Self::index(
            geometry,
            |name| name,
            |vertex| vertex,
            |edge| edge,
            |face| face,
        )
    }
}

impl<N: Eq + std::hash::Hash, V, E, F> Reach<N, V, E, F> {
    fn index<'t>(
        geometry: &'t Topology,
        name: impl Fn(&'t str) -> N,
        vertex_id: impl Fn(&'t VertexId) -> V,
        edge_id: impl Fn(&'t EdgeId) -> E,
        face_id: impl Fn(&'t FaceId) -> F,
    ) -> Self {
        let mut body_regions = FastMap::<N, Vec<N>>::default();
        for region in &geometry.regions {
            body_regions
                .entry(name(region.body.as_str()))
                .or_default()
                .push(name(region.id.as_str()));
        }
        let edge_by_id: FastMap<&str, &EdgeId> = geometry
            .edges
            .iter()
            .map(|edge| (edge.id.as_str(), &edge.id))
            .collect();
        let mut edge_vertices = FastMap::<N, Vec<V>>::default();
        for edge in &geometry.edges {
            let vertices: Vec<V> = edge.vertices().map(&vertex_id).collect();
            if !vertices.is_empty() {
                edge_vertices.insert(name(edge.id.as_str()), vertices);
            }
        }
        let mut region_shells = FastMap::<N, Vec<N>>::default();
        let mut shell_edges = FastMap::<N, Vec<E>>::default();
        let mut shell_vertices = FastMap::<N, Vec<V>>::default();
        for shell in &geometry.shells {
            region_shells
                .entry(name(shell.region.as_str()))
                .or_default()
                .push(name(shell.id.as_str()));
            for member in &shell.members {
                if let Some(&edge) = edge_by_id.get(member.as_str()) {
                    shell_edges
                        .entry(name(shell.id.as_str()))
                        .or_default()
                        .push(edge_id(edge));
                }
            }
            let free: Vec<V> = shell.free_vertices().map(&vertex_id).collect();
            if !free.is_empty() {
                shell_vertices.insert(name(shell.id.as_str()), free);
            }
        }
        let mut shell_faces = FastMap::<N, Vec<F>>::default();
        for face in &geometry.faces {
            shell_faces
                .entry(name(face.shell.as_str()))
                .or_default()
                .push(face_id(&face.id));
        }
        let mut face_loops = FastMap::<N, Vec<N>>::default();
        let mut loop_vertices = FastMap::<N, Vec<V>>::default();
        for loop_rec in &geometry.loops {
            face_loops
                .entry(name(loop_rec.face.as_str()))
                .or_default()
                .push(name(loop_rec.id.as_str()));
            let verts: Vec<V> = loop_rec.vertices().map(&vertex_id).collect();
            if !verts.is_empty() {
                loop_vertices.insert(name(loop_rec.id.as_str()), verts);
            }
        }
        let mut loop_edges = FastMap::<N, Vec<E>>::default();
        for coedge in &geometry.coedges {
            if let Some(&edge) = edge_by_id.get(coedge.edge.as_str()) {
                loop_edges
                    .entry(name(coedge.owner_loop.as_str()))
                    .or_default()
                    .push(edge_id(edge));
            }
        }
        let body_set = geometry
            .bodies
            .iter()
            .map(|body| name(body.id.as_str()))
            .collect();
        Self {
            body_regions,
            region_shells,
            shell_faces,
            shell_edges,
            shell_vertices,
            face_loops,
            loop_edges,
            loop_vertices,
            edge_vertices,
            body_set,
        }
    }
}

trait ReachData {
    fn has_body(&self, body: &str) -> bool;
    fn for_body_regions(&self, body: &str, f: &mut dyn FnMut(&str));
    fn for_region_shells(&self, region: &str, f: &mut dyn FnMut(&str));
    fn for_shell_vertices(&self, shell: &str, f: &mut dyn FnMut(&VertexId));
    fn for_shell_edges(&self, shell: &str, f: &mut dyn FnMut(&EdgeId));
    fn for_shell_faces(&self, shell: &str, f: &mut dyn FnMut(&FaceId));
    fn for_face_loops(&self, face: &str, f: &mut dyn FnMut(&str));
    fn for_loop_vertices(&self, loop_id: &str, f: &mut dyn FnMut(&VertexId));
    fn for_loop_edges(&self, loop_id: &str, f: &mut dyn FnMut(&EdgeId));
    fn for_edge_vertices(&self, edge: &str, f: &mut dyn FnMut(&VertexId));
}

impl<N, V, E, F> ReachData for Reach<N, V, E, F>
where
    N: std::borrow::Borrow<str> + Eq + std::hash::Hash,
    V: std::borrow::Borrow<VertexId>,
    E: std::borrow::Borrow<EdgeId>,
    F: std::borrow::Borrow<FaceId>,
{
    fn has_body(&self, body: &str) -> bool {
        self.body_set.contains(body)
    }
    fn for_body_regions(&self, body: &str, f: &mut dyn FnMut(&str)) {
        for_listed(&self.body_regions, body, f);
    }
    fn for_region_shells(&self, region: &str, f: &mut dyn FnMut(&str)) {
        for_listed(&self.region_shells, region, f);
    }
    fn for_shell_vertices(&self, shell: &str, f: &mut dyn FnMut(&VertexId)) {
        for_listed(&self.shell_vertices, shell, f);
    }
    fn for_shell_edges(&self, shell: &str, f: &mut dyn FnMut(&EdgeId)) {
        for_listed(&self.shell_edges, shell, f);
    }
    fn for_shell_faces(&self, shell: &str, f: &mut dyn FnMut(&FaceId)) {
        for_listed(&self.shell_faces, shell, f);
    }
    fn for_face_loops(&self, face: &str, f: &mut dyn FnMut(&str)) {
        for_listed(&self.face_loops, face, f);
    }
    fn for_loop_vertices(&self, loop_id: &str, f: &mut dyn FnMut(&VertexId)) {
        for_listed(&self.loop_vertices, loop_id, f);
    }
    fn for_loop_edges(&self, loop_id: &str, f: &mut dyn FnMut(&EdgeId)) {
        for_listed(&self.loop_edges, loop_id, f);
    }
    fn for_edge_vertices(&self, edge: &str, f: &mut dyn FnMut(&VertexId)) {
        for_listed(&self.edge_vertices, edge, f);
    }
}

fn for_listed<N, V, T>(map: &FastMap<N, Vec<V>>, key: &str, f: &mut dyn FnMut(&T))
where
    N: std::borrow::Borrow<str> + Eq + std::hash::Hash,
    V: std::borrow::Borrow<T>,
    T: ?Sized,
{
    for item in map.get(key).into_iter().flatten() {
        f(item.borrow());
    }
}

enum GeometryReach<'a> {
    Borrowed(Box<BorrowedReach<'a>>),
    Shared(&'a OwnedReach),
}

impl GeometryReach<'_> {
    fn data(&self) -> &dyn ReachData {
        match self {
            Self::Borrowed(reach) => &**reach,
            Self::Shared(reach) => *reach,
        }
    }

    fn extent<'b>(
        &self,
        bodies: impl IntoIterator<Item = &'b BodyId>,
        pool: &mut EntityPool,
    ) -> LiveState {
        let data = self.data();
        let mut bodies_bits = PagedBits::default();
        let mut faces_bits = PagedBits::default();
        let mut edges_bits = PagedBits::default();
        let mut vertices_bits = PagedBits::default();
        for body in bodies {
            if !data.has_body(body.as_str()) {
                continue;
            }
            bodies_bits.insert(pool.intern_body(body));
            data.for_body_regions(body.as_str(), &mut |region| {
                data.for_region_shells(region, &mut |shell| {
                    data.for_shell_vertices(shell, &mut |vertex| {
                        vertices_bits.insert(pool.intern_vertex(vertex));
                    });
                    data.for_shell_edges(shell, &mut |edge| {
                        edges_bits.insert(pool.intern_edge(edge));
                        data.for_edge_vertices(edge.as_str(), &mut |vertex| {
                            vertices_bits.insert(pool.intern_vertex(vertex));
                        });
                    });
                    data.for_shell_faces(shell, &mut |face| {
                        faces_bits.insert(pool.intern_face(face));
                        data.for_face_loops(face.as_str(), &mut |loop_id| {
                            data.for_loop_vertices(loop_id, &mut |vertex| {
                                vertices_bits.insert(pool.intern_vertex(vertex));
                            });
                            data.for_loop_edges(loop_id, &mut |edge| {
                                edges_bits.insert(pool.intern_edge(edge));
                                data.for_edge_vertices(edge.as_str(), &mut |vertex| {
                                    vertices_bits.insert(pool.intern_vertex(vertex));
                                });
                            });
                        });
                    });
                });
            });
        }
        LiveState {
            bodies: Arc::new(bodies_bits),
            faces: Arc::new(faces_bits),
            edges: Arc::new(edges_bits),
            vertices: Arc::new(vertices_bits),
        }
    }
}

/// Whether `try_resolve_offset_plane_parent` verified and resolved an offset
/// plane's planar-face parent.
#[derive(Clone, Copy, PartialEq, Eq)]
enum OffsetParentState {
    Unchanged,
    Resolved,
}

/// What makes the faces that prove one input of a midway plane the faces of
/// that input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FaceBasis {
    /// The pick resolves to them, or its recipe names one.
    Selected,
    /// The recipe names several faces, which lie in one plane.
    Several,
    /// The recipe selects no face; they are its referenced candidates.
    Candidates,
}

struct FeatureWalker<'a, 'b> {
    states: &'a ScopeStates<'b>,
    slots: &'a OperandSlots<'a>,
    tails: &'a TailBodies<'a>,
    identities: Option<&'a body_identity::Bodies>,
    identity_creators: &'a body_identity::Creators,
    /// The bodies that the source suffixes of a body paste name.
    copy_sources: Option<&'a BTreeMap<u64, BodyId>>,
    consumed_slots: &'a consumed_slots::ConsumedSlots<'b>,
    /// The slots that a pick leaves out because they are assumed to belong to
    /// a consumed body.
    assumed_consumed: std::cell::RefCell<BTreeSet<i64>>,
    assumed_identity: std::cell::Cell<bool>,
    /// Whether a tail node bound through an assumed slot.
    assumed_tail: std::cell::Cell<bool>,
    /// Whether a pick took one of the two bodies that the design link and the
    /// face clauses of its operand name, with no browser node that names it.
    assumed_body: std::cell::Cell<bool>,
    /// The bodies that the target of a `Combine` selects, while its tools
    /// resolve.
    target_bodies: Vec<EntityRef>,
    prefix: &'a str,
    brep_source: Option<&'a str>,
    feature: &'a FeatureId,
    stream: &'a str,
    scope_record_index: u32,
    asm_move_face_slots: bool,
    datum_element: bool,
    assumed_datum: std::cell::Cell<bool>,
    assumed_datum_face: std::cell::Cell<bool>,
    assumed_datum_input: std::cell::Cell<bool>,
    ranked_datum_input: std::cell::Cell<bool>,
    offset_parent: OffsetParentState,
    midway: Option<[FaceBasis; 2]>,
    linear_tolerance: f64,
    angular_tolerance: f64,
    changed: bool,
    /// The picks whose resolved entities a selection anchored at an unstored
    /// state gives up.
    unstored: usize,
    marks: &'a mut Vec<Mark>,
    /// Why each Extrude extent or Shell removed-face pick keeps its native identity.
    unresolved: Vec<(F3dLossCode, String)>,
    /// Loft-specific section/point ambiguity and unresolved state losses.
    loft_losses: Vec<(F3dLossCode, String)>,
}

impl FeatureWalker<'_, '_> {
    /// Record why each native pick of `selection` keeps its native identity
    /// instead of resolving to an entity of its anchored state.
    fn unresolved_picks<O: MemberOrder>(
        &mut self,
        code: F3dLossCode,
        role: &str,
        expected: ExpectedKind,
        selection: &Selection<O>,
    ) {
        let stored = self.states.anchored_states(self.feature, &selection.at);
        let mut seen = HashSet::new();
        let record_pick = |pick: &Picked,
                           seen: &mut HashSet<u32>,
                           out: &mut Vec<(F3dLossCode, String)>| {
            if pick.resolved.is_some()
                || pick.context.is_some()
                || pick.target != (PickTarget::Native { within: None })
            {
                return;
            }
            let Some(NativeNameValue::Integers(values)) =
                pick.native.as_ref().map(|native| &native.value)
            else {
                return;
            };
            let Some(record) = (match values.as_slice() {
                &[value] => u32::try_from(value).ok(),
                _ => None,
            }) else {
                return;
            };
            if !seen.insert(record) {
                return;
            }
            let key = (self.stream, self.scope_record_index, record);
            let reason = if code == F3dLossCode::FeatureDatumElementUnresolved
                && !stored.is_empty()
                && self.slots.resolve_datum(key).is_none()
                && self
                    .slots
                    .resolve(key, expected)
                    .is_some_and(|(_, slots, _)| slots.len() == 1)
            {
                "its decoded operands do not identify one unambiguous entity kind and slot of the input state".to_owned()
            } else {
                self.unresolved_reason(&stored, record, expected)
            };
            out.push((
                code,
                format!("its {role} pick {record} keeps its native identity: {reason}"),
            ));
        };
        let mut out = Vec::new();
        match &selection.picks {
            Picks::Unread => {}
            Picks::Named(members) => {
                for pick in members.as_slice() {
                    record_pick(pick, &mut seen, &mut out);
                }
            }
            Picks::Rule {
                terms, resolved, ..
            } => {
                for pick in terms.iter().flat_map(|term| term.seeds.as_slice()) {
                    record_pick(pick, &mut seen, &mut out);
                }
                for pick in resolved.iter().flat_map(Members::as_slice) {
                    record_pick(pick, &mut seen, &mut out);
                }
            }
        }
        self.unresolved.extend(out);
    }

    fn unresolved_reason(
        &self,
        stored: &[&LiveState],
        record: u32,
        expected: ExpectedKind,
    ) -> String {
        if stored.is_empty() {
            return "the decoded design holds no input state for the feature".to_owned();
        }
        let key = (self.stream, self.scope_record_index, record);
        let edge_source = if expected == ExpectedKind::Edge || expected == ExpectedKind::Any {
            self.slots
                .edge_sources
                .get(&key)
                .copied()
                .flatten()
                .or(self.brep_source)
        } else {
            self.brep_source
        };
        if let Some((kind, slots, _)) = self.slots.resolve(key, expected).or_else(|| {
            self.slots
                .datum_face_candidates
                .get(&key)?
                .as_ref()
                .map(|slots| (EntityKind::Face, slots.clone(), true))
        }) {
            let source = if kind == EntityKind::Edge {
                edge_source
            } else {
                self.brep_source
            };
            let entity = match kind {
                EntityKind::Body => "body",
                EntityKind::Face => "face",
                EntityKind::Edge => "edge",
                EntityKind::Vertex => "vertex",
            };
            if slots.len() > 1 {
                return format!(
                    "{entity} slots {slots:?} select multiple {entity}s rather than one {entity} of the input state"
                );
            }
            for &slot in &slots {
                let count = self
                    .states
                    .slot_entities(stored, self.prefix, source, kind, slot);
                if count != 1 {
                    return format!(
                        "{entity} slot {slot} matches {count} {entity}s of the input state"
                    );
                }
            }
            return format!(
                "{entity} slots {slots:?} do not each match one {entity} of every stored input state"
            );
        }
        match self.slots.face_operands.get(&key) {
            Some(Some([])) => {
                "its bounded-face recipe binds no face of the state before the feature".to_owned()
            }
            Some(Some(faces)) => format!(
                "its bounded-face recipe binds {} faces of the state before the feature, slots {faces:?}",
                faces.len()
            ),
            Some(None) => {
                "its face operand selects no face slot of the state before the feature".to_owned()
            }
            None if self.slots.vertex_operands.contains(&key) => {
                "its vertex recipe selects no vertex of the state before the feature".to_owned()
            }
            None => "its native record has no decoded operand-slot binding".to_owned(),
        }
    }

    fn resolve_pick_entity(
        &self,
        stored: &[&LiveState],
        pick: &Picked,
        expected: ExpectedKind,
        asm_slot_direct: bool,
    ) -> Option<(Vec<EntityRef>, Exactness)> {
        if let Some(found) = self
            .datum_element
            .then(|| self.resolve_datum_input(stored, pick, false))
            .flatten()
        {
            return Some(found);
        }
        if let Some(found) = self.resolve_pick_entity_slots(stored, pick, expected, asm_slot_direct)
        {
            return Some(found);
        }
        if self.datum_element {
            return self.resolve_datum_input(stored, pick, true);
        }
        if expected != ExpectedKind::Body
            || asm_slot_direct
            || pick.resolved.is_some()
            || pick.context.is_some()
            || pick.target != (PickTarget::Native { within: None })
        {
            return None;
        }
        let NativeNameValue::Integers(values) = &pick.native.as_ref()?.value else {
            return None;
        };
        let &[value] = values.as_slice() else {
            return None;
        };
        let body = self
            .identities?
            .get(&(self.stream.to_owned(), u32::try_from(value).ok()?))?
            .as_ref()?;
        let body_identity::StoredBody::Held(body) = body else {
            return None;
        };
        let body = body_identity::bound(body, &self.states.pool, stored)?;
        self.assumed_identity.set(true);
        Some((vec![EntityRef::Body(body)], Exactness::Inferred))
    }

    /// The entity that the datum input of `pick` names in agreement with the
    /// stored geometry of its datum, where every stored input state holds it
    /// and `ranked` states whether other named entities agree or cannot be
    /// compared with that geometry.
    fn resolve_datum_input(
        &self,
        stored: &[&LiveState],
        pick: &Picked,
        ranked: bool,
    ) -> Option<(Vec<EntityRef>, Exactness)> {
        if pick.resolved.is_some()
            || pick.context.is_some()
            || pick.target != (PickTarget::Native { within: None })
        {
            return None;
        }
        let NativeNameValue::Integers(values) = &pick.native.as_ref()?.value else {
            return None;
        };
        let &[value] = values.as_slice() else {
            return None;
        };
        let record = u32::try_from(value).ok()?;
        let held = self
            .slots
            .datum_inputs
            .get(&(self.stream, self.scope_record_index, record))
            .filter(|held| held.ranked == ranked)?;
        let entity = self.states.match_slot(
            stored,
            self.prefix,
            held.brep_source.as_deref(),
            match held.kind {
                DesignDatumEntityKind::Edge => EntityKind::Edge,
                DesignDatumEntityKind::Face => EntityKind::Face,
                DesignDatumEntityKind::Vertex => EntityKind::Vertex,
            },
            held.slot,
        )?;
        if ranked {
            self.ranked_datum_input.set(true);
        } else {
            self.assumed_datum_input.set(true);
        }
        Some((vec![entity], Exactness::Inferred))
    }

    /// Charges the readings of datum inputs that agree with the stored
    /// geometry of the datum.
    fn note_datum_inputs(&self, losses: &mut Vec<LossNote>) {
        for (read, reading) in [
            (
                &self.assumed_datum_input,
                "a datum input is assumed to select the one entity of the input state that carries the names of its topology recipe and agrees with the stored geometry of the datum",
            ),
            (
                &self.ranked_datum_input,
                "several entities of the input state carry the names of the topology recipe of a datum input and agree with the stored geometry of the datum or cannot be compared with it; the input is assumed to select the one that agrees and whose neighbours carry the most names of the recipe",
            ),
        ] {
            if read.get() {
                losses.push(
                    F3dLossCode::FeatureDatumRecipeAssumed
                        .note(format!("feature {}: {reading}", self.feature)),
                );
            }
        }
    }

    fn resolve_pick_entity_slots(
        &self,
        stored: &[&LiveState],
        pick: &Picked,
        expected: ExpectedKind,
        asm_slot_direct: bool,
    ) -> Option<(Vec<EntityRef>, Exactness)> {
        let NativeNameValue::Integers(values) = &pick.native.as_ref()?.value else {
            return None;
        };
        let &[value] = values.as_slice() else {
            return None;
        };
        let tail_key = if asm_slot_direct
            || !matches!(
                expected,
                ExpectedKind::Body | ExpectedKind::FaceOrBody | ExpectedKind::Any
            ) {
            None
        } else {
            u32::try_from(value)
                .ok()
                .map(|record| (self.stream, self.scope_record_index, record))
        };
        let tail = tail_key.and_then(|key| self.tails.slots.get(&key));
        let multi_tail = tail_key.and_then(|key| self.tails.multi_slots.get(&key));
        let owned = matches!(pick.target, PickTarget::Native { .. });
        if pick.resolved.is_some()
            || pick.context.is_some()
            || !(pick.target == (PickTarget::Native { within: None })
                || ((tail.is_some() || multi_tail.is_some()) && owned))
        {
            return None;
        }
        let slot_resolution = if asm_slot_direct {
            Some((EntityKind::Face, vec![value], false))
        } else {
            u32::try_from(value).ok().and_then(|record| {
                let key = (self.stream, self.scope_record_index, record);
                if self.datum_element {
                    self.slots.resolve_datum(key)
                } else {
                    self.slots.resolve(key, expected)
                }
            })
        };
        if let Some(tail) = tail.filter(|tail| !tail.assumed || slot_resolution.is_none()) {
            if let Some(found) = self.resolve_tail(stored, tail) {
                if tail.assumed {
                    self.assumed_tail.set(true);
                }
                return Some(found);
            }
        }
        if let Some(multi) = multi_tail
            .filter(|multi| multi.iter().all(|tail| !tail.assumed) || slot_resolution.is_none())
        {
            if let Some(found) = self.resolve_multi_tail(stored, multi) {
                if multi.iter().any(|tail| tail.assumed) {
                    self.assumed_tail.set(true);
                }
                return Some(found);
            }
        }
        if slot_resolution.is_none() {
            if let Some(&Some((source, slot))) =
                tail_key.and_then(|key| self.slots.component_bodies.get(&key))
            {
                let body = self.states.match_slot(
                    stored,
                    self.prefix,
                    Some(source),
                    EntityKind::Body,
                    slot,
                )?;
                return id_names_brep(body.id(), source).then(|| (vec![body], Exactness::Derived));
            }
        }
        let (kind, slots, inferred) = slot_resolution?;
        let source = if kind == EntityKind::Edge && !asm_slot_direct {
            u32::try_from(value)
                .ok()
                .and_then(|record| {
                    self.slots
                        .edge_sources
                        .get(&(self.stream, self.scope_record_index, record))
                        .copied()
                        .flatten()
                })
                .or(self.brep_source)
        } else {
            self.brep_source
        };
        let datum_candidates = self.datum_element
            && u32::try_from(value).ok().is_some_and(|record| {
                self.slots.datum_face_candidates.contains_key(&(
                    self.stream,
                    self.scope_record_index,
                    record,
                ))
            });
        if self.datum_element && !datum_candidates && slots.len() != 1 {
            return None;
        }
        let several = slots.len() > 1;
        let mut resolved = Vec::with_capacity(slots.len());
        let mut assumed_consumed = Vec::new();
        for slot in slots {
            if several && !self.datum_element {
                match self.consumed_slots.holds(
                    self.states,
                    stored,
                    (self.prefix, source),
                    (kind, slot),
                ) {
                    Some(Exactness::Inferred) => {
                        assumed_consumed.push(slot);
                        continue;
                    }
                    Some(_) => continue,
                    None => {}
                }
            }
            if self.datum_element {
                match self
                    .states
                    .slot_entities(stored, self.prefix, source, kind, slot)
                {
                    0 if datum_candidates => continue,
                    1 => {}
                    _ => return None,
                }
            }
            let entity = self
                .states
                .match_slot(stored, self.prefix, source, kind, slot)?;
            if !resolved.contains(&entity) {
                resolved.push(entity);
            }
        }
        if resolved.is_empty() || (self.datum_element && resolved.len() != 1) {
            return None;
        }
        if self.datum_element {
            if u32::try_from(value).ok().is_some_and(|record| {
                self.slots.datum_face_candidates.contains_key(&(
                    self.stream,
                    self.scope_record_index,
                    record,
                ))
            }) {
                self.assumed_datum_face.set(true);
            } else {
                self.assumed_datum.set(true);
            }
        }
        let body_confirmed = tail.zip(tail_key).is_some_and(|(tail, key)| {
            historical_brep_source(&tail.history) == self.brep_source
                && self
                    .slots
                    .bodies
                    .get(&key)
                    .and_then(Option::as_ref)
                    .is_some_and(|recipe| recipe.body == Some(tail.slot))
        });
        let body_assumed = kind == EntityKind::Body
            && !body_confirmed
            && tail_key.is_some_and(|key| self.slots.disputed_bodies.contains(&key));
        if body_assumed {
            self.assumed_body.set(true);
        }
        let exactness =
            if inferred || body_assumed || self.datum_element || !assumed_consumed.is_empty() {
                Exactness::Inferred
            } else {
                Exactness::Derived
            };
        self.assumed_consumed.borrow_mut().extend(assumed_consumed);
        Some((resolved, exactness))
    }

    /// The body of `tail` in the state that holds it. When `stored` is
    /// non-empty and the tail binds through a creating feature's post-state,
    /// the same body entity must also be uniquely held at `tail.slot` in every
    /// stored state of the selection's anchor.
    fn resolve_multi_tail(
        &self,
        stored: &[&LiveState],
        tails: &[TailSlot],
    ) -> Option<(Vec<EntityRef>, Exactness)> {
        let mut resolved = Vec::with_capacity(tails.len());
        let mut exactness = Exactness::Derived;
        for tail in tails {
            let (mut entities, tail_exactness) = self.resolve_tail(stored, tail)?;
            let entity = entities.pop()?;
            if !entities.is_empty() || resolved.contains(&entity) {
                return None;
            }
            if tail_exactness == Exactness::Inferred {
                exactness = Exactness::Inferred;
            }
            resolved.push(entity);
        }
        (!resolved.is_empty()).then_some((resolved, exactness))
    }

    fn resolve_tail(
        &self,
        stored: &[&LiveState],
        tail: &TailSlot,
    ) -> Option<(Vec<EntityRef>, Exactness)> {
        let source = crate::history::face_resolution::historical_brep_source(&tail.history);
        let after = tail.after.as_ref().map(|feature| {
            self.states.anchored_states(
                self.feature,
                &Anchor::Pinned(Position::After(Member::Feature(feature.clone()))),
            )
        });
        let body = self.states.match_slot(
            after.as_deref().unwrap_or(stored),
            self.prefix,
            source,
            EntityKind::Body,
            tail.slot,
        )?;
        if !stored.is_empty()
            && after.is_some()
            && self
                .states
                .match_slot(stored, self.prefix, source, EntityKind::Body, tail.slot)
                .as_ref()
                != Some(&body)
        {
            return None;
        }
        let exactness = if tail.assumed {
            Exactness::Inferred
        } else {
            Exactness::Derived
        };
        Some((vec![body], exactness))
    }

    fn resolve_members<O: MemberOrder>(
        &mut self,
        stored: &[&LiveState],
        path_prefix: &str,
        members: &mut Members<Picked, O>,
        expected: ExpectedKind,
        asm_slot_direct: bool,
    ) {
        let mut picks = members.as_slice().to_vec();
        let mut any = false;
        let mut new_marks = Vec::new();
        let mut marked = Vec::new();
        for (index, pick) in picks.iter_mut().enumerate() {
            if stored.is_empty()
                && expected == ExpectedKind::Body
                && !asm_slot_direct
                && self.identities.is_some()
                && pick.resolved.is_none()
                && pick.context.is_none()
                && pick.target == (PickTarget::Native { within: None })
            {
                let creator = integer_native_record(pick)
                    .and_then(|record| {
                        self.identity_creators
                            .get(&(self.stream.to_owned(), record))
                    })
                    .filter(|creator| self.states.precedes(&creator.feature, self.feature));
                if let Some(creator) = creator {
                    pick.target = PickTarget::Entity(TopoName::Generated {
                        kind: NameKind::Body,
                        feature: creator.feature.clone(),
                        role: None,
                        generator: None,
                        index: None,
                    });
                    pick.resolution = None;
                    let exactness = if creator.confirmed {
                        Exactness::Derived
                    } else {
                        self.assumed_identity.set(true);
                        Exactness::Inferred
                    };
                    new_marks.push(Mark {
                        owner: MarkOwner::Feature(self.feature.clone()),
                        field: format!("{path_prefix}.{index}.target"),
                        exactness,
                    });
                    marked.push(index);
                    any = true;
                    continue;
                }
            }
            if let Some((entities, exactness)) = self
                .resolve_pick_entity(stored, pick, expected, asm_slot_direct)
                .filter(|(entities, _)| {
                    entities
                        .iter()
                        .all(|entity| !self.target_bodies.contains(entity))
                })
            {
                pick.resolved = Some(entities);
                if matches!(pick.resolution, Some(PickResolution::Unresolved(_))) {
                    pick.resolution = None;
                }
                any = true;
                new_marks.push(Mark {
                    owner: MarkOwner::Feature(self.feature.clone()),
                    field: format!("{path_prefix}.{index}.resolved"),
                    exactness,
                });
                marked.push(index);
                continue;
            }
            if let Some(resolution) =
                self.unresolved_pick_resolution(stored, pick, expected, asm_slot_direct)
            {
                if pick.resolution.as_ref() != Some(&resolution) {
                    pick.resolution = Some(resolution);
                    any = true;
                }
            }
        }
        for index in 0..picks.len() {
            let Some(record) = integer_native_record(&picks[index]) else {
                continue;
            };
            if !self
                .slots
                .member_aliases
                .contains(&(self.stream, self.scope_record_index, record))
            {
                continue;
            }
            let Some(resolved) = picks[index].resolved.as_ref().filter(|ids| !ids.is_empty())
            else {
                continue;
            };
            let has_canonical = picks.iter().enumerate().any(|(other_index, other)| {
                let valid_position = if O::SORTED {
                    other_index != index
                } else {
                    other_index < index
                };
                valid_position
                    && !matches!(&other.resolution, Some(PickResolution::Alias))
                    && other.resolved.as_ref() == Some(resolved)
            });
            if has_canonical && !matches!(picks[index].resolution, Some(PickResolution::Alias)) {
                picks[index].resolution = Some(PickResolution::Alias);
                any = true;
            }
        }
        if any {
            let places = member_places::<O>(&picks);
            for (mark, index) in new_marks.iter_mut().zip(marked) {
                if let Some(name) = mark.field.strip_prefix(&format!("{path_prefix}.{index}.")) {
                    mark.field = format!("{path_prefix}.{}.{name}", places[index]);
                }
            }
            if let Ok(rebuilt) = Members::new(picks) {
                *members = rebuilt;
                self.changed = true;
                self.marks.extend(new_marks);
            }
        }
    }

    fn unresolved_pick_resolution(
        &self,
        stored: &[&LiveState],
        pick: &Picked,
        expected: ExpectedKind,
        asm_slot_direct: bool,
    ) -> Option<PickResolution> {
        if asm_slot_direct
            || pick.resolved.is_some()
            || pick.context.is_some()
            || !matches!(pick.target, PickTarget::Native { within: None })
        {
            return None;
        }
        let record = integer_native_record(pick)?;
        let key = (self.stream, self.scope_record_index, record);
        if matches!(expected, ExpectedKind::Edge) {
            if let Some(Some(slots)) = self.slots.changed_reference_candidates.get(&key) {
                let mut candidates = slots
                    .iter()
                    .flat_map(|&slot| {
                        self.states.edge_slot_candidates(
                            stored,
                            self.prefix,
                            self.brep_source,
                            slot,
                        )
                    })
                    .collect::<Vec<_>>();
                candidates.sort();
                candidates.dedup();
                if candidates.len() >= 2 {
                    candidates.truncate(16);
                    return Some(PickResolution::Unresolved(UnresolvedPick {
                        reason: UnresolvedPickReason::MultipleCandidates,
                        candidates: Some(candidates),
                    }));
                }
            }
        }
        if let Some(unresolved) = self.slots.member_unresolved.get(&key) {
            let mut candidates = Vec::new();
            for &slot in &unresolved.candidate_slots {
                if let Some(entity) = self.states.match_slot(
                    stored,
                    self.prefix,
                    self.brep_source,
                    EntityKind::Edge,
                    slot,
                ) {
                    if !candidates.contains(&entity) {
                        candidates.push(entity);
                    }
                }
            }
            return Some(PickResolution::Unresolved(UnresolvedPick {
                reason: unresolved_reason(unresolved.reason),
                candidates: (!candidates.is_empty()).then_some(candidates),
            }));
        }
        let (EntityKind::Edge, slots, _) = self.slots.resolve(key, expected)? else {
            return None;
        };
        if stored.is_empty() {
            return None;
        }
        let source = self
            .slots
            .edge_sources
            .get(&key)
            .copied()
            .flatten()
            .or(self.brep_source);
        let candidates = self
            .states
            .edge_slot_candidates(stored, self.prefix, source, slots[0]);
        if candidates.len() > 1 {
            return Some(PickResolution::Unresolved(UnresolvedPick {
                reason: UnresolvedPickReason::MultipleCandidates,
                candidates: Some(candidates),
            }));
        }
        if candidates.is_empty()
            && self
                .states
                .edge_slot_in_other_state(stored, self.prefix, source, slots[0])
        {
            return Some(PickResolution::Unresolved(UnresolvedPick {
                reason: UnresolvedPickReason::DifferentEvaluation,
                candidates: None,
            }));
        }
        Some(PickResolution::Unresolved(UnresolvedPick {
            reason: UnresolvedPickReason::NotFound,
            candidates: None,
        }))
    }

    fn resolve_together<O: MemberOrder>(
        &mut self,
        stored: &[&LiveState],
        path_prefix: &str,
        first_seed_record: Option<u32>,
        members: &mut Members<Picked, O>,
        expected: ExpectedKind,
    ) {
        let group = first_seed_record.and_then(|record| {
            self.slots
                .group_selected
                .get(&(self.stream, self.scope_record_index, record))
        });
        let mut picks = members.as_slice().to_vec();
        let picks_len = picks.len();
        let mut any = false;
        let mut new_marks = Vec::new();
        for (index, pick) in picks.iter_mut().enumerate() {
            if let Some((entities, exactness)) =
                self.resolve_pick_entity(stored, pick, expected, false)
            {
                pick.resolved = Some(entities);
                any = true;
                new_marks.push(Mark {
                    owner: MarkOwner::Feature(self.feature.clone()),
                    field: format!("{path_prefix}.{index}.resolved"),
                    exactness,
                });
                continue;
            }
            if pick.resolved.is_some()
                || pick.context.is_some()
                || pick.target != (PickTarget::Native { within: None })
                || pick.native.is_some()
            {
                continue;
            }
            let Some(group) = group.filter(|group| group.slots.len() == picks_len) else {
                continue;
            };
            let kind = match group.entity {
                DesignGroupEntity::Face => EntityKind::Face,
                DesignGroupEntity::Edge => EntityKind::Edge,
            };
            let compatible = matches!(
                (expected, kind),
                (ExpectedKind::Any, _)
                    | (
                        ExpectedKind::Face | ExpectedKind::FaceOrBody,
                        EntityKind::Face
                    )
                    | (ExpectedKind::Edge, EntityKind::Edge)
            );
            if !compatible {
                continue;
            }
            let Some(entity) = self.states.match_slot(
                stored,
                self.prefix,
                self.brep_source,
                kind,
                group.slots[index],
            ) else {
                continue;
            };
            pick.resolved = Some(vec![entity]);
            any = true;
            new_marks.push(Mark {
                owner: MarkOwner::Feature(self.feature.clone()),
                field: format!("{path_prefix}.{index}.resolved"),
                exactness: if group.inferred {
                    Exactness::Inferred
                } else {
                    Exactness::Derived
                },
            });
        }
        if any {
            if let Ok(rebuilt) = Members::new(picks) {
                *members = rebuilt;
                self.changed = true;
                self.marks.extend(new_marks);
            }
        }
    }

    fn selection<O: MemberOrder>(
        &mut self,
        at: &str,
        selection: &mut Selection<O>,
        expected: ExpectedKind,
    ) {
        self.selection_with_mode(at, selection, expected, false);
    }

    fn selection_with_mode<O: MemberOrder>(
        &mut self,
        at: &str,
        selection: &mut Selection<O>,
        expected: ExpectedKind,
        asm_slot_direct: bool,
    ) {
        let stored = self.states.anchored_states(self.feature, &selection.at);
        if stored.is_empty() && self.states.names_unstored(self.feature, &selection.at) {
            self.unstored_selection(at, selection);
            if expected == ExpectedKind::Body && self.identities.is_some() && !asm_slot_direct {
                if let Picks::Named(members) = &mut selection.picks {
                    self.resolve_members(
                        &stored,
                        &format!("value.{at}.picks.value"),
                        members,
                        expected,
                        false,
                    );
                }
            }
            return;
        }
        if stored.is_empty()
            && self.identities.is_none()
            && !self.tails.names_nodes(self.stream, self.scope_record_index)
        {
            return;
        }
        match &mut selection.picks {
            Picks::Unread => {}
            Picks::Named(members) => {
                self.resolve_members(
                    &stored,
                    &format!("value.{at}.picks.value"),
                    members,
                    expected,
                    asm_slot_direct,
                );
            }
            Picks::Rule {
                terms,
                excluded,
                resolved,
            } => {
                let first_seed_record = terms.first().and_then(|term| {
                    let pick = term.seeds.as_slice().first()?;
                    let NativeNameValue::Integers(values) = &pick.native.as_ref()?.value else {
                        return None;
                    };
                    let &[value] = values.as_slice() else {
                        return None;
                    };
                    u32::try_from(value).ok()
                });
                for (t, term) in terms.iter_mut().enumerate() {
                    let seed_kind = match term.rule {
                        SelectionRule::Of {
                            kind: NameKind::Edge,
                        } => ExpectedKind::Face,
                        _ => expected,
                    };
                    self.resolve_members(
                        &stored,
                        &format!("value.{at}.picks.value.terms.{t}.seeds"),
                        &mut term.seeds,
                        seed_kind,
                        asm_slot_direct,
                    );
                }
                for (t, term) in excluded.iter_mut().enumerate() {
                    let seed_kind = match term.rule {
                        SelectionRule::Of {
                            kind: NameKind::Edge,
                        } => ExpectedKind::Face,
                        _ => expected,
                    };
                    self.resolve_members(
                        &stored,
                        &format!("value.{at}.picks.value.excluded.{t}.seeds"),
                        &mut term.seeds,
                        seed_kind,
                        asm_slot_direct,
                    );
                }
                if let Some(members) = resolved {
                    self.resolve_together(
                        &stored,
                        &format!("value.{at}.picks.value.resolved"),
                        first_seed_record,
                        members,
                        expected,
                    );
                }
            }
        }
    }

    /// Resolves the picks of a body paste, which name body entity suffixes and
    /// no operand records, to the bodies that every stored input state holds.
    fn copied_bodies<O: MemberOrder>(&mut self, at: &str, selection: &mut Selection<O>) {
        let (Some(sources), Picks::Named(members)) = (self.copy_sources, &mut selection.picks)
        else {
            return;
        };
        let stored = self.states.anchored_states(self.feature, &selection.at);
        let mut picks = members.as_slice().to_vec();
        let mut new_marks = Vec::new();
        for (index, pick) in picks.iter_mut().enumerate() {
            let body = integer_native_record(pick)
                .and_then(|suffix| sources.get(&u64::from(suffix)))
                .and_then(|body| body_identity::bound(body, &self.states.pool, &stored));
            let Some(body) = body else {
                continue;
            };
            pick.resolved = Some(vec![EntityRef::Body(body)]);
            new_marks.push(Mark {
                owner: MarkOwner::Feature(self.feature.clone()),
                field: format!("value.{at}.picks.value.{index}.resolved"),
                exactness: Exactness::Inferred,
            });
        }
        if new_marks.is_empty() {
            return;
        }
        if let Ok(rebuilt) = Members::new(picks) {
            *members = rebuilt;
            self.changed = true;
            self.assumed_identity.set(true);
            self.marks.extend(new_marks);
        }
    }

    /// Settles a selection whose anchor names a state that the document does
    /// not store. Where each pick is a body browser node that binds its body
    /// in the state after one creating feature, the selection is pinned to
    /// that state and its picks resolve there. Any other selection states no
    /// resolved entity.
    fn unstored_selection<O: MemberOrder>(&mut self, at: &str, selection: &mut Selection<O>) {
        if let Picks::Named(members) = &mut selection.picks {
            if let Some(creator) = self.tail_creator(members.as_slice()) {
                selection.at = Anchor::Pinned(Position::After(Member::Feature(creator)));
                let stored = self.states.anchored_states(self.feature, &selection.at);
                self.resolve_members(
                    &stored,
                    &format!("value.{at}.picks.value"),
                    members,
                    ExpectedKind::Body,
                    false,
                );
                return;
            }
        }
        let cleared = clear_resolved(&mut selection.picks);
        if cleared == 0 {
            return;
        }
        self.unstored += cleared;
        self.changed = true;
        let prefix = format!("value.{at}.picks.");
        let list = format!("value.{at}.picks.value.resolved");
        let kept = matches!(
            selection.picks,
            Picks::Rule {
                resolved: Some(_),
                ..
            }
        );
        self.marks.retain(|mark| {
            let field = mark.field.as_str();
            let dangling = if kept {
                field.ends_with(".resolved") && field != list
            } else {
                field.ends_with(".resolved") || field.starts_with(&format!("{list}."))
            };
            !matches!(&mark.owner, MarkOwner::Feature(id) if id == self.feature)
                || !field.starts_with(&prefix)
                || !dangling
        });
    }

    /// The one feature after which a body browser node binds the body of each
    /// of `picks`, where every pick is such a node that states no resolved
    /// entity.
    fn tail_creator(&self, picks: &[Picked]) -> Option<FeatureId> {
        let mut creator = None::<&FeatureId>;
        for pick in picks {
            if pick.resolved.is_some()
                || pick.context.is_some()
                || !matches!(pick.target, PickTarget::Native { .. })
            {
                return None;
            }
            let Some(NativeNameValue::Integers(values)) =
                pick.native.as_ref().map(|native| &native.value)
            else {
                return None;
            };
            let &[value] = values.as_slice() else {
                return None;
            };
            let tail = self.tails.slots.get(&(
                self.stream,
                self.scope_record_index,
                u32::try_from(value).ok()?,
            ))?;
            let after = tail.after.as_ref()?;
            if !self.states.precedes(after, self.feature) {
                return None;
            }
            if creator.is_some_and(|creator| creator != after) {
                return None;
            }
            self.resolve_tail(&[], tail)?;
            creator = Some(after);
        }
        creator.cloned()
    }

    /// Resolve a candidate `5662F619` planar-face parent of an offset
    /// `WorkPlane` when its recipe resolves to a unique planar face in every
    /// stored entering state and that face's oriented plane matches the
    /// expected parent plane stored in the pick witness. Returns `true` when
    /// the plane matched the offset-parent-candidate shape (whether resolved
    /// or cleanly reverted to an unnamed inferred witness).
    fn try_resolve_offset_plane_parent(
        &mut self,
        plane: &mut cadmpeg_ir::design::construction::Construction<
            cadmpeg_ir::design::construction::kinds::Plane,
        >,
    ) -> bool {
        use cadmpeg_ir::design::construction::{
            InputReference, Relation, ScalarDimension, Subject,
        };
        use cadmpeg_ir::design::dimension::Dimension;
        use cadmpeg_ir::math::portable::Portable;
        use cadmpeg_ir::math::Vector3;

        if plane.resolved.is_none() || plane.inputs.len() != 1 {
            return false;
        }
        let input = &mut plane.inputs[0];
        if !matches!(
            input.role,
            Some(ref role) if role.subject == Subject::Whole && role.relation == Relation::Offset
        ) || !matches!(
            input.value,
            Some(ScalarDimension::Length(Dimension::Parameter(_)))
        ) {
            return false;
        }
        let Some(InputReference::Picks(picks)) = &mut input.reference else {
            return false;
        };
        let Picks::Named(members) = &mut picks.picks else {
            return false;
        };
        if members.as_slice().len() != 1 {
            return false;
        }
        let pick = &members.as_slice()[0];
        if pick.resolved.is_some()
            || pick.context.is_some()
            || pick.target != (PickTarget::Native { within: None })
        {
            return false;
        }
        let Some(record) = integer_native_record(pick) else {
            return false;
        };
        let Some(InlineSurface::Plane(expected_parent)) = pick
            .witness
            .as_ref()
            .and_then(|witness| witness.surface.as_ref())
        else {
            return false;
        };

        let expected_origin = expected_parent.origin().get();
        let expected_normal = Vector3::from(*expected_parent.frame().axis());
        let sin_angular = self.angular_tolerance.portable_sin();
        let stored = self.states.anchored_states(self.feature, &picks.at);
        let key = (self.stream, self.scope_record_index, record);
        let matched_entity = if stored.is_empty() {
            None
        } else {
            self.slots.resolve_datum(key).and_then(|(kind, slots, _)| {
                if kind != EntityKind::Face {
                    return None;
                }
                let datum_candidates = self.slots.datum_face_candidates.contains_key(&key);
                if !datum_candidates && slots.len() != 1 {
                    return None;
                }
                let mut resolved: Option<EntityRef> = None;
                for slot in slots {
                    match self.states.slot_entities(
                        &stored,
                        self.prefix,
                        self.brep_source,
                        EntityKind::Face,
                        slot,
                    ) {
                        0 if datum_candidates => continue,
                        1 => {}
                        _ => return None,
                    }
                    let entity = self.states.match_slot(
                        &stored,
                        self.prefix,
                        self.brep_source,
                        EntityKind::Face,
                        slot,
                    )?;
                    if resolved.as_ref().is_some_and(|prev| *prev != entity) {
                        return None;
                    }
                    resolved = Some(entity);
                }
                let entity = resolved?;
                let EntityRef::Face(ref face_id) = entity else {
                    return None;
                };
                let (face_origin, face_normal) = self.states.topo.face_oriented_plane(face_id)?;
                let delta = Vector3::new(
                    expected_origin.x - face_origin.x,
                    expected_origin.y - face_origin.y,
                    expected_origin.z - face_origin.z,
                );
                (face_normal.dot(expected_normal) > 0.0
                    && face_normal.cross(expected_normal).norm() <= sin_angular
                    && delta.dot(face_normal).abs() <= self.linear_tolerance)
                    .then_some(entity)
            })
        };

        let mut updated = members.as_slice().to_vec();
        if let Some(entity) = matched_entity {
            updated[0].resolved = Some(vec![entity]);
            self.marks.push(Mark {
                owner: MarkOwner::Feature(self.feature.clone()),
                field: "value.element.value.inputs.0.reference.value.picks.value.0.resolved"
                    .to_owned(),
                exactness: Exactness::Derived,
            });
            self.offset_parent = OffsetParentState::Resolved;
            self.changed = true;
        } else {
            updated[0].native = None;
        }
        if let Ok(rebuilt) = Members::new(updated) {
            *members = rebuilt;
        }
        true
    }

    /// What proves each of the two inputs of `plane`, where its solved frame
    /// lies midway between them: the faces that each pick of its one `Midway`
    /// input selects in the input state lie in one plane, the planes of the two
    /// picks are parallel and differ, and each is the mirror image of the other
    /// in the solved plane, within the document tolerances.
    fn midway(
        &self,
        plane: &Construction<cadmpeg_ir::design::construction::kinds::Plane>,
    ) -> Option<[FaceBasis; 2]> {
        use cadmpeg_ir::design::construction::{InputReference, Relation, Subject};
        use cadmpeg_ir::math::portable::Portable;

        let (Some(solved), [input]) = (&plane.resolved, plane.inputs.as_slice()) else {
            return None;
        };
        let role = input.role.as_ref()?;
        if role.subject != Subject::Whole || role.relation != Relation::Midway {
            return None;
        }
        let Some(InputReference::Picks(selection)) = &input.reference else {
            return None;
        };
        let Picks::Named(members) = &selection.picks else {
            return None;
        };
        let [first, second] = members.as_slice() else {
            return None;
        };
        let stored = self.states.anchored_states(self.feature, &selection.at);
        let (first, first_basis) = self.selected_plane(&stored, first)?;
        let (second, second_basis) = self.selected_plane(&stored, second)?;
        parallel::directions(first.1, second.1, self.angular_tolerance.portable_sin())?;
        let (origin, normal) = (solved.origin.get(), *solved.normal.as_raw());
        let across = first.0.vector_from(origin).dot(normal);
        let direction = *first.1.as_raw();
        let mirrored = (
            first.0.translated(normal, -2.0 * across),
            UnitVector3::normalized(direction - normal.scale(2.0 * direction.dot(normal)))?,
        );
        (!self.same_plane(first, second) && self.same_plane(mirrored, second))
            .then_some([first_basis, second_basis])
    }

    /// Whether two planes, each a point and a unit normal, are one plane
    /// within the document tolerances, with either direction of the normals.
    fn same_plane(
        &self,
        plane: (cadmpeg_ir::math::Point3, UnitVector3),
        other: (cadmpeg_ir::math::Point3, UnitVector3),
    ) -> bool {
        use cadmpeg_ir::math::portable::Portable;
        parallel::planes(plane, other, self.angular_tolerance.portable_sin())
            .is_some_and(|(_, distance)| distance.abs() <= self.linear_tolerance)
    }

    /// The one plane, as a point and a unit normal, that holds every face
    /// which `pick` selects in the states `stored`, and what makes them the
    /// faces of the pick. A candidate that no state holds is not counted.
    /// `None` where a selected slot names no face or more than one face of a
    /// state, a face is not planar in every state that stores it, or
    /// `OperandSlots::sole_faces` refuses the record that the pick names.
    fn selected_plane(
        &self,
        stored: &[&LiveState],
        pick: &Picked,
    ) -> Option<((cadmpeg_ir::math::Point3, UnitVector3), FaceBasis)> {
        let mut faces = Vec::new();
        let mut basis = FaceBasis::Selected;
        let (slots, candidates) = self.slots.sole_faces((
            self.stream,
            self.scope_record_index,
            integer_native_record(pick)?,
        ))?;
        if let Some(resolved) = &pick.resolved {
            for entity in resolved {
                let EntityRef::Face(face) = entity else {
                    return None;
                };
                faces.push(face.clone());
            }
        } else {
            if pick.context.is_some() || pick.target != (PickTarget::Native { within: None }) {
                return None;
            }
            if candidates {
                basis = FaceBasis::Candidates;
            } else if slots.len() > 1 {
                basis = FaceBasis::Several;
            }
            for slot in slots {
                match self.states.slot_entities(
                    stored,
                    self.prefix,
                    self.brep_source,
                    EntityKind::Face,
                    slot,
                ) {
                    0 if candidates => continue,
                    1 => {}
                    _ => return None,
                }
                let EntityRef::Face(face) = self.states.match_slot(
                    stored,
                    self.prefix,
                    self.brep_source,
                    EntityKind::Face,
                    slot,
                )?
                else {
                    return None;
                };
                faces.push(face);
            }
        }
        let mut planes = Vec::new();
        for face in &faces {
            planes.extend(self.states.topo.face_planes(face)?);
        }
        let (&plane, rest) = planes.split_first()?;
        rest.iter()
            .all(|&other| self.same_plane(plane, other))
            .then_some((plane, basis))
    }

    fn construction<K: ConstructionKind>(
        &mut self,
        at: &str,
        construction: &mut Construction<K>,
        expected: ExpectedKind,
    ) {
        for (index, input) in construction.inputs.iter_mut().enumerate() {
            if let Some(InputReference::Picks(picks)) = &mut input.reference {
                let is_datum = at == "element.value" || at.starts_with("element.value.");
                self.datum_element = is_datum;
                self.selection(
                    &format!("{at}.inputs.{index}.reference.value"),
                    picks,
                    expected,
                );
                self.datum_element = false;
                if is_datum {
                    self.unresolved_picks(
                        F3dLossCode::FeatureDatumElementUnresolved,
                        &format!("{at}.inputs.{index}"),
                        expected,
                        picks,
                    );
                }
            }
        }
    }

    fn solid_output(&mut self, at: &str, output: &mut SolidOutput) {
        if let Some(boolean) = &mut output.boolean {
            self.boolean(&format!("{at}.boolean"), boolean);
        }
    }

    fn boolean(&mut self, at: &str, boolean: &mut Boolean) {
        if let Boolean::Apply {
            targets: Some(targets),
            ..
        } = boolean
        {
            self.targets(&format!("{at}.targets"), targets);
        }
    }

    fn targets(&mut self, at: &str, targets: &mut Targets) {
        if let Targets::Selected(selection) = targets {
            self.selection(at, selection, ExpectedKind::Body);
        }
    }

    fn profile(&mut self, at: &str, profile: &mut ProfileRef, expected: ExpectedKind) {
        self.selection(at, profile, expected);
    }

    fn limit<Q>(&mut self, at: &str, limit: &mut Limit<Q>) {
        if let Limit::ToGeometry { target, .. } = limit {
            self.selection(
                &format!("{at}.value.target"),
                target,
                ExpectedKind::FaceOrBody,
            );
        }
    }

    fn span<Q>(&mut self, at: &str, span: &mut Span<Q>) {
        if let Span::Between { start, end } = span {
            self.limit(&format!("{at}.start"), start);
            self.limit(&format!("{at}.end"), end);
        }
    }

    fn native_options(&mut self, options: &mut NativeOptions) {
        for (key, option) in options.iter_mut() {
            let at = format!("native_options.{}.value", key.as_str());
            self.native_option(&at, option);
        }
    }

    fn native_option(&mut self, at: &str, option: &mut NativeOption) {
        match option {
            NativeOption::Selection(selection) => {
                self.selection(at, selection, ExpectedKind::Any);
            }
            NativeOption::OrderedSelection(selection) => {
                self.selection(at, selection, ExpectedKind::Any);
            }
            NativeOption::List(items) => {
                for (index, item) in items.iter_mut().enumerate() {
                    self.native_option(&format!("{at}.{index}.value"), item);
                }
            }
            _ => {}
        }
    }

    fn sweep_controls(&mut self, at: &str, controls: &mut SweepControls) {
        if let Some(orientation) = &mut controls.orientation {
            match orientation {
                SweepOrientation::Direction(direction) => {
                    self.construction(
                        &format!("{at}.orientation.value"),
                        direction,
                        ExpectedKind::Any,
                    );
                }
                SweepOrientation::Surface(faces) => {
                    self.selection(
                        &format!("{at}.orientation.value"),
                        faces,
                        ExpectedKind::Face,
                    );
                }
                SweepOrientation::Point(point) => {
                    self.construction(&format!("{at}.orientation.value"), point, ExpectedKind::Any);
                }
                SweepOrientation::Curve { path, .. } => {
                    self.selection(
                        &format!("{at}.orientation.value.path"),
                        path,
                        ExpectedKind::Any,
                    );
                }
                _ => {}
            }
        }
    }

    fn spine_limits(&mut self, at: &str, limits: &mut SpineLimits) {
        if let Some(start) = &mut limits.start {
            self.selection(&format!("{at}.start"), start, ExpectedKind::Any);
        }
        if let Some(end) = &mut limits.end {
            self.selection(&format!("{at}.end"), end, ExpectedKind::Any);
        }
    }

    fn implicit_section(&mut self, at: &str, section: &mut ImplicitSection) {
        match section {
            ImplicitSection::Line { mode, .. } => match mode {
                LineMode::TwoGuides { first, second } => {
                    self.selection(&format!("{at}.mode.value.first"), first, ExpectedKind::Any);
                    self.selection(
                        &format!("{at}.mode.value.second"),
                        second,
                        ExpectedKind::Any,
                    );
                }
                LineMode::Middle { guide, middle } => {
                    self.selection(&format!("{at}.mode.value.guide"), guide, ExpectedKind::Any);
                    self.selection(
                        &format!("{at}.mode.value.middle"),
                        middle,
                        ExpectedKind::Any,
                    );
                }
                LineMode::Surface {
                    guide, reference, ..
                } => {
                    self.selection(&format!("{at}.mode.value.guide"), guide, ExpectedKind::Any);
                    if let FaceReference::Faces(faces) = reference {
                        self.selection(
                            &format!("{at}.mode.value.reference"),
                            faces,
                            ExpectedKind::Face,
                        );
                    }
                }
                LineMode::Direction {
                    guide, direction, ..
                } => {
                    self.selection(&format!("{at}.mode.value.guide"), guide, ExpectedKind::Any);
                    self.construction(
                        &format!("{at}.mode.value.direction"),
                        direction,
                        ExpectedKind::Any,
                    );
                }
                LineMode::TangentTo { guide, surface } => {
                    self.selection(&format!("{at}.mode.value.guide"), guide, ExpectedKind::Any);
                    self.selection(
                        &format!("{at}.mode.value.surface"),
                        surface,
                        ExpectedKind::Face,
                    );
                }
                LineMode::TwoTangents { first, second } => {
                    self.selection(&format!("{at}.mode.value.first"), first, ExpectedKind::Face);
                    self.selection(
                        &format!("{at}.mode.value.second"),
                        second,
                        ExpectedKind::Face,
                    );
                }
                _ => {}
            },
            ImplicitSection::Circle(circle) => match circle {
                CircleMode::ThreeGuides { guides } => {
                    for (index, guide) in guides.iter_mut().enumerate() {
                        self.selection(
                            &format!("{at}.value.guides.{index}"),
                            guide,
                            ExpectedKind::Any,
                        );
                    }
                }
                CircleMode::TwoGuidesRadius { guides, .. } => {
                    for (index, guide) in guides.iter_mut().enumerate() {
                        self.selection(
                            &format!("{at}.value.guides.{index}"),
                            guide,
                            ExpectedKind::Any,
                        );
                    }
                }
                CircleMode::CenterAngles {
                    center, reference, ..
                } => {
                    self.selection(&format!("{at}.value.center"), center, ExpectedKind::Any);
                    self.selection(
                        &format!("{at}.value.reference"),
                        reference,
                        ExpectedKind::Any,
                    );
                }
                CircleMode::CenterRadius { center, .. } => {
                    self.selection(&format!("{at}.value.center"), center, ExpectedKind::Any);
                }
                CircleMode::TangentTwoGuides {
                    passing,
                    limit,
                    surface,
                } => {
                    self.selection(&format!("{at}.value.passing"), passing, ExpectedKind::Any);
                    self.selection(&format!("{at}.value.limit"), limit, ExpectedKind::Any);
                    self.selection(&format!("{at}.value.surface"), surface, ExpectedKind::Face);
                }
                CircleMode::TangentGuideRadius {
                    passing, surface, ..
                } => {
                    self.selection(&format!("{at}.value.passing"), passing, ExpectedKind::Any);
                    self.selection(&format!("{at}.value.surface"), surface, ExpectedKind::Face);
                }
                CircleMode::TangentLimitRadius { limit, surface, .. } => {
                    self.selection(&format!("{at}.value.limit"), limit, ExpectedKind::Any);
                    self.selection(&format!("{at}.value.surface"), surface, ExpectedKind::Face);
                }
                CircleMode::Native(_) => {}
            },
            ImplicitSection::Conic { guides, .. } => {
                for (index, guide) in guides.iter_mut().enumerate() {
                    self.selection(&format!("{at}.guides.{index}"), guide, ExpectedKind::Any);
                }
            }
            ImplicitSection::Native(_) => {}
        }
    }

    fn patch_edge(&mut self, at: &str, edge: &mut PatchEdge) {
        self.selection(&format!("{at}.curve"), &mut edge.curve, ExpectedKind::Edge);
    }

    fn operation(&mut self, operation: &mut FeatureOperation) {
        match operation {
            FeatureOperation::Native { native_options, .. }
            | FeatureOperation::Unresolved { native_options, .. } => {
                self.native_options(native_options);
            }
            FeatureOperation::Extrude(extrude) => {
                self.profile("profile", &mut extrude.profile, ExpectedKind::Face);
                if let Some(origin) = &mut extrude.origin {
                    match origin {
                        ExtrudeOrigin::Faces { faces, .. } => {
                            self.selection("origin.value.faces", faces, ExpectedKind::Face);
                        }
                        ExtrudeOrigin::Plane(plane) => {
                            self.construction("origin.value", plane, ExpectedKind::Face);
                        }
                        ExtrudeOrigin::Point(point) => {
                            self.construction("origin.value", point, ExpectedKind::Any);
                        }
                        ExtrudeOrigin::ProfilePlane | ExtrudeOrigin::Offset(_) => {}
                    }
                }
                if let Some(span) = &mut extrude.span {
                    self.span("span", span);
                }
                if let Some(ExtrudeOrigin::Faces { faces, .. }) = &extrude.origin {
                    self.unresolved_picks(
                        F3dLossCode::FeatureExtrudeLimitFaceUnresolved,
                        "start face",
                        ExpectedKind::FaceOrBody,
                        faces,
                    );
                }
                if let Some(Span::Between { start, end }) = &extrude.span {
                    for (name, limit) in [("span start", start), ("span end", end)] {
                        if let Limit::ToGeometry { target, .. } = limit.as_ref() {
                            self.unresolved_picks(
                                F3dLossCode::FeatureExtrudeLimitFaceUnresolved,
                                name,
                                ExpectedKind::FaceOrBody,
                                target,
                            );
                        }
                    }
                }
                self.solid_output("output", &mut extrude.output);
                self.native_options(&mut extrude.native_options);
            }
            FeatureOperation::Revolve(revolve) => {
                self.profile("profile", &mut revolve.profile, ExpectedKind::Face);
                if let Some(axis) = &mut revolve.axis {
                    self.construction("axis", axis, ExpectedKind::Any);
                }
                if let Some(span) = &mut revolve.span {
                    self.span("span", span);
                }
                self.solid_output("output", &mut revolve.output);
                self.native_options(&mut revolve.native_options);
            }
            FeatureOperation::Sweep(sweep) => {
                if let SweepSection::Profile(profile) = &mut sweep.section {
                    self.profile("section", profile, ExpectedKind::Face);
                }
                self.selection("path", &mut sweep.path, ExpectedKind::Any);
                self.sweep_controls("controls", &mut sweep.controls);
                for (index, guide) in sweep.guides.iter_mut().enumerate() {
                    self.selection(
                        &format!("guides.{index}.path"),
                        &mut guide.path,
                        ExpectedKind::Any,
                    );
                }
                self.spine_limits("limits", &mut sweep.limits);
                self.solid_output("output", &mut sweep.output);
                self.native_options(&mut sweep.native_options);
            }
            FeatureOperation::HelicalSweep(sweep) => {
                if let HelicalSection::Profile(profile) = &mut sweep.section {
                    self.profile("section", profile, ExpectedKind::Face);
                }
                self.construction(
                    "helix.placement",
                    &mut sweep.helix.placement,
                    ExpectedKind::Any,
                );
                match &mut sweep.helix.start {
                    Some(HelixStart::Point(point)) => {
                        self.construction("helix.start", point, ExpectedKind::Any);
                    }
                    Some(HelixStart::Circle(circle)) => {
                        self.selection("helix.start", circle, ExpectedKind::Edge);
                    }
                    _ => {}
                }
                self.solid_output("output", &mut sweep.output);
                self.native_options(&mut sweep.native_options);
            }
            FeatureOperation::Loft(loft) => {
                if let Some(start) = &mut loft.start {
                    self.loft_point_section("start", start);
                }
                for (index, section) in loft.sections.iter_mut().enumerate() {
                    self.loft_section(&format!("sections.{index}"), section);
                }
                if let Some(end) = &mut loft.end {
                    self.loft_point_section("end", end);
                }
                for (index, section) in loft.cross.iter_mut().enumerate() {
                    self.loft_section(&format!("cross.{index}"), section);
                }
                if let Some(spine) = &mut loft.spine {
                    match spine {
                        Spine::Path { path, controls } => {
                            self.selection("spine.path", path, ExpectedKind::Any);
                            self.sweep_controls("spine.controls", controls);
                        }
                        Spine::Centerline { path, .. } => {
                            self.selection("spine.path", path, ExpectedKind::Any);
                        }
                        Spine::Computed => {}
                    }
                }
                for (index, guide) in loft.guides.iter_mut().enumerate() {
                    self.selection(
                        &format!("guides.{index}.path"),
                        &mut guide.path,
                        ExpectedKind::Edge,
                    );
                }
                self.solid_output("output", &mut loft.output);
                self.native_options(&mut loft.native_options);
            }
            FeatureOperation::Primitive(primitive) => {
                if let Some(placement) = &mut primitive.placement {
                    self.construction("placement", placement, ExpectedKind::Any);
                }
                self.solid_output("output", &mut primitive.output);
                self.native_options(&mut primitive.native_options);
            }
            FeatureOperation::Fillet(fillet) => {
                for (index, set) in fillet.sets.iter_mut().enumerate() {
                    match set {
                        FilletSet::Edges {
                            edges, spine, hold, ..
                        } => {
                            self.selection(
                                &format!("sets.{index}.edges"),
                                edges,
                                ExpectedKind::Edge,
                            );
                            if let Some(spine) = spine {
                                self.selection(
                                    &format!("sets.{index}.spine"),
                                    spine,
                                    ExpectedKind::Any,
                                );
                            }
                            for (h, selection) in hold.iter_mut().enumerate() {
                                if let Some(selection) = selection {
                                    self.selection(
                                        &format!("sets.{index}.hold.{h}"),
                                        selection,
                                        ExpectedKind::Any,
                                    );
                                }
                            }
                        }
                        FilletSet::Faces {
                            first,
                            second,
                            spine,
                            ..
                        } => {
                            self.selection(
                                &format!("sets.{index}.first.faces"),
                                &mut first.faces,
                                ExpectedKind::Face,
                            );
                            if let Some(hold) = &mut first.hold {
                                self.selection(
                                    &format!("sets.{index}.first.hold"),
                                    hold,
                                    ExpectedKind::Any,
                                );
                            }
                            self.selection(
                                &format!("sets.{index}.second.faces"),
                                &mut second.faces,
                                ExpectedKind::Face,
                            );
                            if let Some(hold) = &mut second.hold {
                                self.selection(
                                    &format!("sets.{index}.second.hold"),
                                    hold,
                                    ExpectedKind::Any,
                                );
                            }
                            if let Some(spine) = spine {
                                self.selection(
                                    &format!("sets.{index}.spine"),
                                    spine,
                                    ExpectedKind::Any,
                                );
                            }
                        }
                        FilletSet::FullRound {
                            first,
                            center,
                            second,
                        } => {
                            self.selection(
                                &format!("sets.{index}.center"),
                                center,
                                ExpectedKind::Face,
                            );
                            for (name, side) in [("first", first), ("second", second)] {
                                if let RoundSide::Faces(faces) = side {
                                    self.selection(
                                        &format!("sets.{index}.{name}"),
                                        faces,
                                        ExpectedKind::Face,
                                    );
                                }
                            }
                        }
                    }
                }
                self.native_options(&mut fillet.native_options);
            }
            FeatureOperation::Chamfer(chamfer) => {
                for (index, set) in chamfer.sets.iter_mut().enumerate() {
                    self.selection(
                        &format!("sets.{index}.edges"),
                        &mut set.edges,
                        ExpectedKind::Edge,
                    );
                    if let Some(reference) = &mut set.reference {
                        self.selection(
                            &format!("sets.{index}.reference"),
                            reference,
                            ExpectedKind::Face,
                        );
                    }
                }
                self.native_options(&mut chamfer.native_options);
            }
            FeatureOperation::Hole(hole) => {
                match &mut hole.positions {
                    HolePositions::Points { points, .. } => {
                        self.selection("positions.value.points", points, ExpectedKind::Any);
                    }
                    HolePositions::Placed(placed) => {
                        for (index, point) in placed.iter_mut().enumerate() {
                            self.construction(
                                &format!("positions.value.{index}"),
                                point,
                                ExpectedKind::Any,
                            );
                        }
                    }
                    HolePositions::PointsAndPlaced { points, placed, .. } => {
                        self.selection("positions.value.points", points, ExpectedKind::Any);
                        for (index, point) in placed.iter_mut().enumerate() {
                            self.construction(
                                &format!("positions.value.placed.{index}"),
                                point,
                                ExpectedKind::Any,
                            );
                        }
                    }
                }
                if let Some(start) = &mut hole.start {
                    self.selection("start", start, ExpectedKind::Face);
                }
                if let Some(direction) = &mut hole.direction {
                    self.construction("direction", direction, ExpectedKind::Any);
                }
                if let Some(extent) = &mut hole.extent {
                    self.limit("extent", extent);
                }
                if let Some(targets) = &mut hole.targets {
                    self.targets("targets", targets);
                }
                self.native_options(&mut hole.native_options);
            }
            FeatureOperation::Thread(thread) => {
                self.selection("face", &mut thread.face, ExpectedKind::Face);
                if let Some(start) = &mut thread.start {
                    self.selection("start", start, ExpectedKind::Any);
                }
                self.native_options(&mut thread.native_options);
            }
            FeatureOperation::Shell(shell) => {
                if let Some(bodies) = &mut shell.bodies {
                    self.selection("bodies", bodies, ExpectedKind::Body);
                }
                self.selection("removed", &mut shell.removed, ExpectedKind::Face);
                self.unresolved_picks(
                    F3dLossCode::FeatureShellRemovedFaceUnresolved,
                    "removed face",
                    ExpectedKind::Face,
                    &shell.removed,
                );
                self.native_options(&mut shell.native_options);
            }
            FeatureOperation::Draft(draft) => {
                for (index, set) in draft.sets.iter_mut().enumerate() {
                    if let Some(faces) = &mut set.faces {
                        self.selection(&format!("sets.{index}.faces"), faces, ExpectedKind::Face);
                    }
                    if let Some(fixed) = &mut set.fixed {
                        self.selection(&format!("sets.{index}.fixed"), fixed, ExpectedKind::Edge);
                    }
                }
                if let Some(neutral) = &mut draft.neutral {
                    self.construction("neutral", neutral, ExpectedKind::Face);
                }
                if let Some(parting) = &mut draft.parting {
                    self.selection("parting", parting, ExpectedKind::Any);
                }
                if let Some(pull) = &mut draft.pull {
                    self.construction("pull", pull, ExpectedKind::Any);
                }
                self.native_options(&mut draft.native_options);
            }
            FeatureOperation::Thicken(thicken) => {
                self.selection("faces", &mut thicken.faces, ExpectedKind::Face);
                if let Some(boolean) = &mut thicken.boolean {
                    self.boolean("boolean", boolean);
                }
                self.native_options(&mut thicken.native_options);
            }
            FeatureOperation::Rib(rib) => {
                self.profile("profile", &mut rib.profile, ExpectedKind::Face);
                if let Some(boolean) = &mut rib.boolean {
                    self.boolean("boolean", boolean);
                }
                self.native_options(&mut rib.native_options);
            }
            FeatureOperation::Emboss(emboss) => {
                self.profile("profile", &mut emboss.profile, ExpectedKind::Face);
                if let Some(face) = &mut emboss.face {
                    self.selection("face", face, ExpectedKind::Face);
                }
                self.native_options(&mut emboss.native_options);
            }
            FeatureOperation::Decal(decal) => {
                self.selection("faces", &mut decal.faces, ExpectedKind::Face);
                self.native_options(&mut decal.native_options);
            }
            FeatureOperation::Combine(combine) => {
                if let Some(target) = &mut combine.target {
                    self.selection("target", target, ExpectedKind::Body);
                }
                self.target_bodies = combine
                    .target
                    .as_ref()
                    .map_or_else(Vec::new, named_entities);
                self.selection("tools", &mut combine.tools, ExpectedKind::Body);
                self.target_bodies.clear();
                self.native_options(&mut combine.native_options);
            }
            FeatureOperation::Split(split) => {
                match &mut split.mode {
                    SplitMode::ByTools {
                        targets,
                        tools,
                        kept,
                        ..
                    } => {
                        let target_kind = match kept {
                            Some(Kept::All {
                                form: Some(PieceForm::Faces),
                            }) => ExpectedKind::Face,
                            _ => ExpectedKind::Body,
                        };
                        if let Some(targets) = targets {
                            self.selection("mode.targets", targets, target_kind);
                        }
                        match tools {
                            SplitTool::Geometry { tools, .. } => {
                                self.selection("mode.tools.tools", tools, ExpectedKind::Any);
                            }
                            SplitTool::Plane(plane) => {
                                self.construction("mode.tools", plane, ExpectedKind::Face);
                            }
                            SplitTool::Silhouette(direction) => {
                                self.construction("mode.tools", direction, ExpectedKind::Any);
                            }
                        }
                        if let Some(Kept::Pieces { keep, remove }) = kept {
                            if let Some(keep) = keep {
                                self.selection("mode.kept.value.keep", keep, ExpectedKind::Any);
                            }
                            if let Some(remove) = remove {
                                self.selection("mode.kept.value.remove", remove, ExpectedKind::Any);
                            }
                        }
                    }
                    SplitMode::Mutual { elements, .. } => {
                        self.selection("mode.elements", elements, ExpectedKind::Any);
                    }
                }
                self.native_options(&mut split.native_options);
            }
            FeatureOperation::DeleteBodies(delete) => {
                self.selection("bodies", &mut delete.bodies, ExpectedKind::Body);
                self.native_options(&mut delete.native_options);
            }
            FeatureOperation::ReverseBodies(reverse) => {
                self.selection("bodies", &mut reverse.bodies, ExpectedKind::Body);
                self.native_options(&mut reverse.native_options);
            }
            FeatureOperation::DeleteFaces(delete) => {
                self.selection("faces", &mut delete.faces, ExpectedKind::Face);
                self.native_options(&mut delete.native_options);
            }
            FeatureOperation::MoveFaces(moved) => {
                let direct = self.asm_move_face_slots;
                self.selection_with_mode("faces", &mut moved.faces, ExpectedKind::Face, direct);
                self.native_options(&mut moved.native_options);
            }
            FeatureOperation::TransformBodies(moved) => {
                self.selection("bodies", &mut moved.bodies, ExpectedKind::Body);
                for (index, step) in moved.transformation.steps.iter_mut().enumerate() {
                    match step {
                        TransformStep::Translate { direction, .. } => {
                            self.construction(
                                &format!("transformation.steps.{index}.value.direction"),
                                direction,
                                ExpectedKind::Any,
                            );
                        }
                        TransformStep::Rotate { axis, .. } => {
                            self.construction(
                                &format!("transformation.steps.{index}.value.axis"),
                                axis,
                                ExpectedKind::Any,
                            );
                        }
                        TransformStep::Scale {
                            center: Some(Locus::Point(point)),
                            ..
                        } => {
                            self.construction(
                                &format!("transformation.steps.{index}.value.center"),
                                point,
                                ExpectedKind::Any,
                            );
                        }
                        _ => {}
                    }
                }
                self.native_options(&mut moved.native_options);
            }
            FeatureOperation::Offset(offset) => {
                let direct = self.asm_move_face_slots;
                for (index, set) in offset.sets.iter_mut().enumerate() {
                    self.selection_with_mode(
                        &format!("sets.{index}.faces"),
                        &mut set.faces,
                        ExpectedKind::Face,
                        direct,
                    );
                }
                self.native_options(&mut offset.native_options);
            }
            FeatureOperation::ReplaceFaces(replace) => {
                self.selection("faces", &mut replace.faces, ExpectedKind::Face);
                self.selection("replacement", &mut replace.replacement, ExpectedKind::Face);
                self.native_options(&mut replace.native_options);
            }
            FeatureOperation::Pattern(pattern) => {
                match &mut pattern.seeds {
                    PatternSeeds::Bodies { bodies, .. } => {
                        self.selection("seeds.bodies", bodies, ExpectedKind::Body);
                    }
                    PatternSeeds::Faces(faces) => {
                        self.selection("seeds", faces, ExpectedKind::Face);
                    }
                    PatternSeeds::Features { .. } => {}
                }
                match &mut pattern.layout {
                    PatternLayout::Linear(linear) => {
                        self.construction(
                            "layout.value.first.direction",
                            &mut linear.first.direction,
                            ExpectedKind::Any,
                        );
                        if let Some(second) = &mut linear.second {
                            self.construction(
                                "layout.value.second.direction",
                                &mut second.direction,
                                ExpectedKind::Any,
                            );
                        }
                    }
                    PatternLayout::Circular(circular) => {
                        self.construction(
                            "layout.value.axis",
                            &mut circular.axis,
                            ExpectedKind::Any,
                        );
                    }
                    PatternLayout::Mirror(mirror) => {
                        self.construction(
                            "layout.value.plane",
                            &mut mirror.plane,
                            ExpectedKind::Face,
                        );
                    }
                    PatternLayout::Path { path, .. } => {
                        self.selection("layout.value.path", path, ExpectedKind::Any);
                    }
                    PatternLayout::Points { points, .. } => {
                        self.selection("layout.value.points", points, ExpectedKind::Any);
                    }
                    _ => {}
                }
                self.native_options(&mut pattern.native_options);
            }
            FeatureOperation::Patch(patch) => {
                match &mut patch.bounds {
                    PatchBounds::Profile(profile) => {
                        self.profile("bounds", profile, ExpectedKind::Face);
                    }
                    PatchBounds::Loops { outer, inner } => {
                        for (index, edge) in outer.iter_mut().enumerate() {
                            self.patch_edge(&format!("bounds.outer.{index}"), edge);
                        }
                        for (l, inner_loop) in inner.iter_mut().enumerate() {
                            for (index, edge) in inner_loop.iter_mut().enumerate() {
                                self.patch_edge(&format!("bounds.inner.{l}.{index}"), edge);
                            }
                        }
                    }
                }
                if let Some(passing) = &mut patch.passing {
                    self.selection("passing", passing, ExpectedKind::Any);
                }
                self.native_options(&mut patch.native_options);
            }
            FeatureOperation::Knit(knit) => {
                self.selection("elements", &mut knit.elements, ExpectedKind::Any);
                self.native_options(&mut knit.native_options);
            }
            FeatureOperation::UnsewFaces(unsew) => {
                self.selection("faces", &mut unsew.faces, ExpectedKind::Face);
                self.native_options(&mut unsew.native_options);
            }
            FeatureOperation::Extend(extend) => {
                self.selection("edges", &mut extend.edges, ExpectedKind::Edge);
                self.native_options(&mut extend.native_options);
            }
            FeatureOperation::ImplicitSweep(sweep) => {
                self.implicit_section("section.value", &mut sweep.section);
                if let Some(spine) = &mut sweep.spine {
                    self.selection("spine", spine, ExpectedKind::Any);
                }
                self.spine_limits("limits", &mut sweep.limits);
                self.native_options(&mut sweep.native_options);
            }
            FeatureOperation::Stored {
                origin: StoredOrigin::Linked(link),
                ..
            } => {
                if let Some(source) = &mut link.source {
                    self.copied_bodies("origin.source", source);
                }
            }
            FeatureOperation::Extract(extract) => {
                self.copied_bodies("source", &mut extract.source);
                self.native_options(&mut extract.native_options);
            }
            FeatureOperation::BoundaryFill(fill) => {
                self.selection("tools", &mut fill.tools, ExpectedKind::Any);
                for (index, cell) in fill.cells.iter_mut().enumerate() {
                    self.selection(&format!("cells.{index}"), cell, ExpectedKind::Body);
                }
                if let Some(boolean) = &mut fill.boolean {
                    self.boolean("boolean", boolean);
                }
                self.native_options(&mut fill.native_options);
            }
            FeatureOperation::Datum(datum) => {
                match &mut datum.element {
                    DatumElement::Plane(plane) => {
                        if !self.try_resolve_offset_plane_parent(plane) {
                            self.construction("element.value", plane, ExpectedKind::Any);
                        }
                        self.midway = self.midway(plane);
                    }
                    DatumElement::Axis(axis) => {
                        self.construction("element.value", axis, ExpectedKind::Any);
                    }
                    DatumElement::Frame(frame) => {
                        self.construction("element.value", frame, ExpectedKind::Any);
                    }
                    DatumElement::Points(points) => {
                        for (index, point) in points.iter_mut().enumerate() {
                            self.construction(
                                &format!("element.value.{index}"),
                                point,
                                ExpectedKind::Any,
                            );
                        }
                    }
                }
                self.native_options(&mut datum.native_options);
            }
            FeatureOperation::SheetMetal(sheet) => {
                match &mut sheet.kind {
                    SheetMetalKind::ApplyRule {
                        bodies: Some(bodies),
                        ..
                    } => self.selection("kind.value.bodies", bodies, ExpectedKind::Body),
                    SheetMetalKind::Wall { profile, .. } => {
                        self.profile("kind.value.profile", profile, ExpectedKind::Face);
                    }
                    SheetMetalKind::Flange(flange) => {
                        self.selection("kind.value.edges", &mut flange.edges, ExpectedKind::Edge);
                        if let Some(FlangeHeight::UpTo { target, .. }) = &mut flange.height {
                            self.selection(
                                "kind.value.height.value.target",
                                target,
                                ExpectedKind::Any,
                            );
                        }
                    }
                    SheetMetalKind::Hem(hem) => {
                        self.selection("kind.value.edges", &mut hem.edges, ExpectedKind::Edge);
                    }
                    SheetMetalKind::Bend { line, .. } => {
                        self.selection("kind.value.line", line, ExpectedKind::Edge);
                    }
                    SheetMetalKind::Unfold {
                        fixed: Some(fixed), ..
                    } => {
                        self.selection("kind.value.fixed", fixed, ExpectedKind::Face);
                    }
                    SheetMetalKind::Convert(convert) => {
                        self.selection("kind.value.body", &mut convert.body, ExpectedKind::Body);
                        self.selection("kind.value.fixed", &mut convert.fixed, ExpectedKind::Face);
                    }
                    _ => {}
                }
                self.native_options(&mut sheet.native_options);
            }
            _ => {}
        }
    }

    fn loft_point_section(&mut self, at: &str, section: &mut PointSection) {
        self.construction(
            &format!("{at}.point"),
            &mut section.point,
            ExpectedKind::Any,
        );
        if let Some(PointCondition::TangentToPlane { plane, .. }) = &mut section.condition {
            self.construction(&format!("{at}.condition.plane"), plane, ExpectedKind::Face);
        }
        if section.point.resolved.is_some() {
            return;
        }
        for input in &mut section.point.inputs {
            let Some(InputReference::Picks(selection)) = &mut input.reference else {
                continue;
            };
            let Picks::Named(members) = &mut selection.picks else {
                continue;
            };
            let mut picks = members.as_slice().to_vec();
            let mut updated = false;
            for pick in &mut picks {
                if let Some(pt) = pick.resolved.as_deref().and_then(|refs| match refs {
                    [EntityRef::Vertex(vertex)] => self.states.topo.vertex_position(vertex),
                    _ => None,
                }) {
                    let witness = pick.witness.get_or_insert_with(Witness::default);
                    if witness.point.is_none() {
                        witness.point = Some(pt);
                        updated = true;
                    }
                    section.point.resolved = Some(pt);
                    self.changed = true;
                    self.marks.push(Mark {
                        owner: MarkOwner::Feature(self.feature.clone()),
                        field: format!("value.{at}.point.resolved"),
                        exactness: Exactness::Derived,
                    });
                    break;
                }
                if let Some(pt) = pick.witness.as_ref().and_then(|witness| witness.point) {
                    section.point.resolved = Some(pt);
                    self.changed = true;
                    self.marks.push(Mark {
                        owner: MarkOwner::Feature(self.feature.clone()),
                        field: format!("value.{at}.point.resolved"),
                        exactness: Exactness::Derived,
                    });
                    break;
                }
            }
            if updated {
                if let Ok(rebuilt) = Members::new(picks) {
                    selection.picks = Picks::Named(rebuilt);
                    self.changed = true;
                }
            }
            if section.point.resolved.is_some() {
                return;
            }
        }
        self.loft_losses.push((
            F3dLossCode::FeatureLoftPointUnresolved,
            format!("its {at} point section keeps no resolved coordinate or input-state vertex"),
        ));
    }

    fn loft_section(&mut self, at: &str, section: &mut Section) {
        match &mut section.form {
            SectionForm::Profile(selection) => {
                self.loft_profile_selection(&format!("{at}.form"), selection);
            }
            SectionForm::Placed { profile, placement } => {
                self.loft_profile_selection(&format!("{at}.form.profile"), profile);
                self.construction(
                    &format!("{at}.form.placement"),
                    placement,
                    ExpectedKind::Any,
                );
            }
        }
        if let Some(Seam::Vertex(seam)) = &mut section.seam {
            self.selection(&format!("{at}.seam.value"), seam, ExpectedKind::Any);
        }
        if let Some(spine_point) = &mut section.spine_point {
            self.construction(&format!("{at}.spine_point"), spine_point, ExpectedKind::Any);
        }
    }

    fn loft_profile_selection(&mut self, at: &str, selection: &mut Selection<Ordered>) {
        let has_unscoped_native = |pick: &Picked| {
            pick.resolved.is_none()
                && pick.context.is_none()
                && pick.target == (PickTarget::Native { within: None })
        };
        let has_native = match &selection.picks {
            Picks::Unread => return,
            Picks::Named(members) => members.as_slice().iter().any(has_unscoped_native),
            Picks::Rule { .. } => true,
        };
        if !has_native {
            return;
        }
        if !matches!(selection.at, Anchor::Input) {
            self.loft_losses.push((
                F3dLossCode::FeatureLoftSectionUnresolved,
                format!(
                    "its {at} section keeps its native references because it anchors at a non-input state rather than the feature's input state"
                ),
            ));
            return;
        }
        let stored = self.states.anchored_states(self.feature, &selection.at);
        if stored.is_empty() {
            if self.states.names_unstored(self.feature, &selection.at) {
                self.unstored_selection(at, selection);
            } else {
                self.loft_losses.push((
                    F3dLossCode::FeatureLoftSectionUnresolved,
                    format!(
                        "its {at} section keeps its native references because no input state is stored for the feature"
                    ),
                ));
            }
            return;
        }
        let Picks::Named(members) = &mut selection.picks else {
            self.selection(at, selection, ExpectedKind::Any);
            return;
        };
        let mut picks = members.as_slice().to_vec();
        let mut any_resolved = false;
        let mut tentative_marks: Vec<(usize, Exactness)> = Vec::new();
        let mut face_indices = Vec::new();
        let mut edge_indices = Vec::new();
        let mut unresolved = Vec::new();
        for (index, pick) in picks.iter_mut().enumerate() {
            if !has_unscoped_native(pick) {
                match pick.resolved.as_deref() {
                    Some([EntityRef::Face(_)]) => face_indices.push(index),
                    Some([EntityRef::Edge(_)]) => edge_indices.push(index),
                    _ => {}
                }
                continue;
            }
            let Some((entities, exactness)) =
                self.resolve_pick_entity(&stored, pick, ExpectedKind::Any, false)
            else {
                let reason = self.loft_unresolved_pick_reason(&stored, pick);
                unresolved.push((index, reason));
                continue;
            };
            if entities
                .iter()
                .any(|entity| matches!(entity, EntityRef::Body(_)))
            {
                unresolved.push((
                    index,
                    "resolves to a whole body rather than a face or edge loop".to_owned(),
                ));
                continue;
            }
            match entities.as_slice() {
                [EntityRef::Face(_)] => {
                    pick.resolved = Some(entities);
                    any_resolved = true;
                    tentative_marks.push((index, exactness));
                    face_indices.push(index);
                }
                [EntityRef::Edge(_)] => {
                    pick.resolved = Some(entities);
                    any_resolved = true;
                    tentative_marks.push((index, exactness));
                    edge_indices.push(index);
                }
                _ => unresolved.push((index, "unsupported resolved entity kind".to_owned())),
            }
        }
        if !unresolved.is_empty() || (!face_indices.is_empty() && !edge_indices.is_empty()) {
            for (_, reason) in unresolved {
                self.loft_losses.push((
                    F3dLossCode::FeatureLoftSectionUnresolved,
                    format!("its {at} section keeps a native reference: {reason}"),
                ));
            }
            if !face_indices.is_empty() && !edge_indices.is_empty() {
                for pick in &mut picks {
                    pick.resolved = None;
                }
                self.loft_losses.push((
                    F3dLossCode::FeatureLoftSectionAmbiguous,
                    format!("its {at} section mixes face and edge operands and stays native"),
                ));
                return;
            }
            if any_resolved {
                if let Ok(rebuilt) = Members::new(picks) {
                    *members = rebuilt;
                    self.changed = true;
                    for (index, exactness) in tentative_marks {
                        self.marks.push(Mark {
                            owner: MarkOwner::Feature(self.feature.clone()),
                            field: format!("value.{at}.picks.value.{index}.resolved"),
                            exactness,
                        });
                    }
                }
            }
            return;
        }
        if !face_indices.is_empty() {
            for &index in &face_indices {
                let Some(EntityRef::Face(face_id)) = picks[index]
                    .resolved
                    .as_deref()
                    .and_then(<[EntityRef]>::first)
                    .cloned()
                else {
                    continue;
                };
                if let Some((partial, loop_count)) = self.states.topo.face_loop_info(&face_id) {
                    if partial || loop_count != 1 {
                        for pick in &mut picks {
                            pick.resolved = None;
                        }
                        self.loft_losses.push((
                            F3dLossCode::FeatureLoftSectionAmbiguous,
                            format!(
                                "its {at} section stays native: face {face_id} has {loop_count} boundary loops in its input state rather than a single unambiguous loop",
                            ),
                        ));
                        return;
                    }
                    if let Some((surface, curves)) =
                        self.states.topo.single_loop_face_boundary(&face_id)
                    {
                        let witness = picks[index].witness.get_or_insert_with(Witness::default);
                        if witness.surface.is_none() {
                            witness.surface = surface;
                        }
                        if witness.curves.is_empty() {
                            witness.curves = curves;
                        }
                    }
                }
            }
            if let Ok(rebuilt) = Members::new(picks) {
                *members = rebuilt;
                self.changed = true;
                for (index, exactness) in tentative_marks {
                    self.marks.push(Mark {
                        owner: MarkOwner::Feature(self.feature.clone()),
                        field: format!("value.{at}.picks.value.{index}.resolved"),
                        exactness,
                    });
                }
            }
            return;
        }
        if !edge_indices.is_empty() {
            match order_loft_edge_picks(&mut picks, &mut tentative_marks, &self.states.topo) {
                Ok(()) => {
                    if let Ok(rebuilt) = Members::new(picks) {
                        *members = rebuilt;
                        self.changed = true;
                        for (index, exactness) in tentative_marks {
                            self.marks.push(Mark {
                                owner: MarkOwner::Feature(self.feature.clone()),
                                field: format!("value.{at}.picks.value.{index}.resolved"),
                                exactness,
                            });
                        }
                    }
                }
                Err(reason) => {
                    for pick in &mut picks {
                        pick.resolved = None;
                    }
                    self.loft_losses.push((
                        F3dLossCode::FeatureLoftSectionAmbiguous,
                        format!("its {at} section stays native: {reason}"),
                    ));
                }
            }
        }
    }

    fn loft_unresolved_pick_reason(&self, stored: &[&LiveState], pick: &Picked) -> String {
        let Some(NativeNameValue::Integers(values)) =
            pick.native.as_ref().map(|native| &native.value)
        else {
            return "the pick has no native record index".to_owned();
        };
        let &[value] = values.as_slice() else {
            return "the pick has no single native record index".to_owned();
        };
        let Ok(record) = u32::try_from(value) else {
            return "the pick record index is negative".to_owned();
        };
        let key = (self.stream, self.scope_record_index, record);
        if let Some((kind, slots, _)) = self.slots.resolve(key, ExpectedKind::Any) {
            if slots.iter().any(|&slot| {
                self.states
                    .slot_in_other_state(stored, self.prefix, self.brep_source, kind, slot)
            }) {
                return format!(
                    "pick {record} resolves to geometry in a later model state that is absent from the feature's input state"
                );
            }
        }
        self.unresolved_reason(stored, record, ExpectedKind::Any)
    }
}

/// The position of each of `picks` in the member list that they make.
fn member_places<O: MemberOrder>(picks: &[Picked]) -> Vec<usize> {
    let mut order = (0..picks.len()).collect::<Vec<_>>();
    if O::SORTED {
        order.sort_by_key(|&index| picks[index].key());
    }
    let mut places = order.clone();
    for (place, index) in order.into_iter().enumerate() {
        places[index] = place;
    }
    places
}

/// The first vertex in pick order with more than two of the selected edges, and
/// the number of its edges.
fn first_branch<'a>(
    ends: &'a [[VertexId; 2]],
    adjacency: &HashMap<&VertexId, Vec<usize>>,
) -> Option<(&'a VertexId, usize)> {
    ends.iter()
        .flatten()
        .map(|vertex| (vertex, adjacency[vertex].len()))
        .find(|(_, incident)| *incident > 2)
}

fn order_loft_edge_picks(
    picks: &mut Vec<Picked>,
    marks: &mut [(usize, Exactness)],
    topo: &TopoIndex<'_>,
) -> Result<(), String> {
    if picks.is_empty() {
        return Ok(());
    }
    if picks.len() == 1 {
        if let Some(EntityRef::Edge(edge_id)) = picks[0]
            .resolved
            .as_deref()
            .and_then(<[EntityRef]>::first)
            .cloned()
        {
            populate_edge_witness(&mut picks[0], &edge_id, true, topo);
        }
        return Ok(());
    }
    let mut edge_ids = Vec::with_capacity(picks.len());
    let mut seen_edges = FastSet::default();
    for pick in picks.iter() {
        let Some(EntityRef::Edge(edge_id)) =
            pick.resolved.as_deref().and_then(<[EntityRef]>::first)
        else {
            return Err("section contains a non-edge operand".to_owned());
        };
        if !seen_edges.insert(edge_id.clone()) {
            return Err(format!(
                "edge {edge_id} appears more than once in the section"
            ));
        }
        edge_ids.push(edge_id.clone());
    }
    let mut ends = Vec::with_capacity(edge_ids.len());
    for edge_id in &edge_ids {
        let Some(edge_ends) = topo.edge_ends(edge_id) else {
            return Err(format!(
                "edge {edge_id} has no bounding vertices to order a multi-edge loop"
            ));
        };
        if edge_ends[0] == edge_ends[1] {
            return Err(format!(
                "closed self-loop edge {edge_id} cannot join other edges in a single loop"
            ));
        }
        ends.push(edge_ends.clone());
    }
    let mut adjacency: HashMap<&VertexId, Vec<usize>> = HashMap::new();
    for (idx, [start, end]) in ends.iter().enumerate() {
        adjacency.entry(start).or_default().push(idx);
        adjacency.entry(end).or_default().push(idx);
    }
    if let Some((vertex, incident)) = first_branch(&ends, &adjacency) {
        return Err(format!(
            "selected edges branch at vertex {vertex} ({incident} incident edges) rather than forming a single loop"
        ));
    }
    let mut visited = vec![false; picks.len()];
    let mut stack = vec![0usize];
    visited[0] = true;
    while let Some(cur) = stack.pop() {
        for vertex in &ends[cur] {
            for &next in &adjacency[vertex] {
                if !visited[next] {
                    visited[next] = true;
                    stack.push(next);
                }
            }
        }
    }
    if visited.iter().any(|seen| !seen) {
        return Err(
            "selected edges form multiple disconnected loops or chains in the input state"
                .to_owned(),
        );
    }
    let leaves: Vec<(usize, &VertexId)> = adjacency
        .iter()
        .filter(|(_, list)| list.len() == 1)
        .map(|(&vertex, list)| (list[0], vertex))
        .collect();
    let (start_idx, mut cur_vertex, mut forward) = match leaves.as_slice() {
        [] => (0, &ends[0][1], true),
        [(a_idx, a_v), (b_idx, b_v)] => {
            let (idx, vertex) = if a_idx <= b_idx {
                (*a_idx, *a_v)
            } else {
                (*b_idx, *b_v)
            };
            let forward = &ends[idx][0] == vertex;
            let next_v = if forward {
                &ends[idx][1]
            } else {
                &ends[idx][0]
            };
            (idx, next_v, forward)
        }
        _ => {
            return Err("selected edges do not form a single closed loop or open chain".to_owned());
        }
    };
    let mut order = Vec::with_capacity(picks.len());
    let mut used = vec![false; picks.len()];
    let mut cur_idx = start_idx;
    loop {
        used[cur_idx] = true;
        order.push((cur_idx, forward));
        if order.len() == picks.len() {
            break;
        }
        let next_idx = adjacency[cur_vertex]
            .iter()
            .copied()
            .find(|&candidate| !used[candidate])
            .ok_or_else(|| "selected edges break before completing one loop".to_owned())?;
        forward = &ends[next_idx][0] == cur_vertex;
        cur_vertex = if forward {
            &ends[next_idx][1]
        } else {
            &ends[next_idx][0]
        };
        cur_idx = next_idx;
    }
    let mut index_remap = HashMap::with_capacity(order.len());
    let mut old_picks = std::mem::take(picks);
    for (new_idx, &(old_idx, fwd)) in order.iter().enumerate() {
        index_remap.insert(old_idx, new_idx);
        let mut pick = std::mem::replace(&mut old_picks[old_idx], Picked::native_placeholder());
        populate_edge_witness(&mut pick, &edge_ids[old_idx], fwd, topo);
        picks.push(pick);
    }
    for (idx, _) in marks.iter_mut() {
        if let Some(&new_idx) = index_remap.get(idx) {
            *idx = new_idx;
        }
    }
    Ok(())
}

trait NativePlaceholder {
    fn native_placeholder() -> Self;
}

impl NativePlaceholder for Picked {
    fn native_placeholder() -> Self {
        Self {
            target: PickTarget::Native { within: None },
            context: None,
            native: None,
            domain: None,
            witness: None,
            resolved: None,
            resolution: None,
        }
    }
}

fn populate_edge_witness(pick: &mut Picked, edge: &EdgeId, forward: bool, topo: &TopoIndex<'_>) {
    let endpoints = topo.edge_endpoints(edge, forward);
    let inline_curve = topo.edge_inline_curve(edge, forward);
    let direction = topo.edge_direction(edge, forward);
    let witness = pick.witness.get_or_insert_with(Witness::default);
    if !forward {
        if let Some(existing_dir) = witness.direction {
            witness.direction = Some(existing_dir.reversed());
        }
        if let Some([a, b]) = witness.endpoints {
            witness.endpoints = Some([b, a]);
        }
        witness
            .curves
            .retain_mut(|curve| curve.reverse_parameterization().is_some());
    }
    if let Some(endpoints) = endpoints {
        witness.endpoints = Some(endpoints);
    }
    if witness.direction.is_none() {
        witness.direction = direction;
    }
    if witness.curves.is_empty() {
        if let Some(curve) = inline_curve {
            witness.curves.push(curve);
        }
    }
}

fn solved_plane(surface: &SolvedSurfaceGeometry) -> Option<PlaneSurface> {
    match surface {
        SolvedSurfaceGeometry::Plane(plane) => Some(*plane),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
