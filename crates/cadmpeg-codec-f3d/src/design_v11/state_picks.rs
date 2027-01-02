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

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use self::consumed_slots::OmittedBody;
use self::tail_slots::{TailBodies, TailSlot};
use self::topo::{BaseGeometry, TopoIndex, TopoLayer};
use super::exactness::{self, Mark, MarkOwner};
use super::read::{held_entity, unheld_face_edges};
use super::records::Records;
use super::unresolved_reason;
use crate::design::decode::body_reference_tails::TailBodyNodes;
use crate::design::scope_histories::ScopeHistories;
use crate::design::scope_members::ScopeGroups;
use crate::history::brep_source::{
    entity_brep_source, entity_in_brep_source, entity_slot, historical_brep_source,
    is_blob_of_source,
};
use crate::loss::F3dLossCode;
use cadmpeg_core::collections::insert_consistent;
use cadmpeg_core::decode::unique_index;
use cadmpeg_core::decode::ResourceLimits;
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_f3d_native::ids::{document_prefix, native_stream};
use cadmpeg_f3d_native::records::feature::datum_input::{
    DesignDatumEntity, DesignDatumEntityKind, DesignDatumInput,
};
use cadmpeg_f3d_native::records::feature::hole::StartFaceEvidence;
use cadmpeg_f3d_native::records::feature::input_state::DesignInputEntity;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::sketch_geometry::SketchDerivationPlaces;
use cadmpeg_f3d_native::records::topology::body_recipe::DesignComponentBody;
use cadmpeg_f3d_native::records::topology::construction::{
    DesignGroupEntity, DesignMemberEvidence, DesignUnresolvedMember, DesignUnresolvedMemberReason,
};
use cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::design::anchored::AnchoredStates;
use cadmpeg_ir::design::construction::{
    kinds, Construction, ConstructionKind, InputReference, PlaneValue,
};
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::feature::{FeatureOperation, StoredOrigin};
use cadmpeg_ir::design::ids::{ConfigurationId, ContainerId, FeatureId, ParameterId};
use cadmpeg_ir::design::names::{NameKind, NativeNameValue, TopoName};
use cadmpeg_ir::design::ops::body::{
    Kept, PatternSeeds, PieceForm, SplitMode, SplitTool, TransformStep,
};
use cadmpeg_ir::design::ops::datum::DatumElement;
use cadmpeg_ir::design::ops::dressup::{FilletSet, HolePositions, RoundSide};
use cadmpeg_ir::design::ops::shared::{Limit, Locus, PatternLayout, Span};
use cadmpeg_ir::design::ops::sheet_metal::{BendSet, FlangeHeight, Rip, RipPath, SheetMetalKind};
use cadmpeg_ir::design::ops::sketch::{Planar, Spatial};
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
use cadmpeg_ir::design::regions::chains::{chains, Chain};
use cadmpeg_ir::design::selection::{
    Anchor, Keyed, MemberOrder, Members, Ordered, PickResolution, PickTarget, Picked, Picks,
    Selection, SelectionRule, UnresolvedPick, UnresolvedPickReason, Witness,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::InlineSurface;
use cadmpeg_ir::ids::{BodyId, EdgeId, FaceId, ProductDefinitionId, VertexId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::Exactness;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

pub(super) mod body_identity;
mod consumed_slots;
mod datum_faces;
mod rolled_back;
mod tail_slots;
mod tool_entities;
mod topo;

#[derive(Clone, Copy)]
pub(crate) struct Inputs<'a> {
    pub(crate) scope_histories: &'a ScopeHistories,
    pub(crate) body_tails: &'a [TailBodyNodes],
    pub(crate) bound_move_faces: &'a BTreeSet<FeatureId>,
}

#[derive(Clone, Copy)]
pub(crate) struct ScopePickRequest<'a> {
    pub(crate) scope_definition: &'a ProductDefinitionId,
    pub(crate) inputs: Inputs<'a>,
    pub(crate) head_consumed: &'a BTreeMap<(String, u64), BodyId>,
    /// The working bodies of the kernel that the states omit.
    pub(crate) head_working: &'a BTreeSet<BodyId>,
    /// The sketch derivations whose picks state where the source is, or that it
    /// is in the component of the Sketch.
    pub(crate) placed_sources: &'a BTreeSet<String>,
}

pub(crate) fn resolve(
    ir: &mut CadIr,
    records: &Records,
    request: &ScopePickRequest<'_>,
    limits: &ResourceLimits,
    marks: &mut Vec<Mark>,
    losses: &mut Vec<LossNote>,
) -> Result<BTreeSet<FeatureId>, CodecError> {
    let mut cleared = BTreeSet::new();
    for picks in resolve_scopes(ir, records, std::slice::from_ref(request), limits)? {
        cleared.extend(picks.settle(marks, losses));
    }
    Ok(cleared)
}

pub(crate) fn resolve_scopes(
    ir: &mut CadIr,
    records: &Records,
    requests: &[ScopePickRequest<'_>],
    limits: &ResourceLimits,
) -> Result<Vec<ScopePicks>, CodecError> {
    let metas: Vec<Option<ScopeMeta>> = requests
        .iter()
        .map(|request| ScopeMeta::collect(ir, request.scope_definition))
        .collect();
    let mut owned = FastSet::<&FeatureId>::default();
    let disjoint = metas
        .iter()
        .flatten()
        .flat_map(|meta| &meta.owned_features)
        .all(|feature| owned.insert(feature));

    let derivations = DerivationSources::new(records);
    let document = DocumentTables {
        limits,
        geometry: &ir.geometry,
        base: requests
            .iter()
            .any(|request| {
                !stores_no_state(
                    &ir.design.scopes,
                    &ir.design.evaluations,
                    request.scope_definition,
                )
            })
            .then(|| BaseGeometry::new(&ir.geometry)),
        records,
        scopes_by_id: records
            .design_parameter_scopes
            .iter()
            .filter_map(|scope| {
                Some((
                    scope.id.as_str(),
                    (native_stream(&scope.id)?, scope.record_index),
                ))
            })
            .collect(),
        groups_by_scope: ScopeGroups::of(&records.design_construction_operand_groups),
        occurrence_breps: if derivations.names_occurrence() {
            build_occurrence_brep_sources(&ir.model, &records.design_component_occurrences)
        } else {
            FastMap::default()
        },
        derivations,
        input_planes: records
            .design_parameter_scopes
            .iter()
            .filter_map(|scope| {
                scope.work_plane_frame()?.work_plane_component_transform?;
                let plane = super::datum::work_plane(scope, &ir.tolerances)?;
                Some(((native_stream(&scope.id)?, scope.record_index), plane))
            })
            .collect(),
        linear_tolerance: ir.tolerances.linear.get(),
        angular_tolerance: ir.tolerances.angular.get(),
    };
    if disjoint {
        return resolve_disjoint(&mut ir.design, &document, requests, metas);
    }
    let mut resolved = Vec::with_capacity(requests.len());
    for (request, meta) in requests.iter().zip(metas) {
        let request = std::slice::from_ref(request);
        resolved.extend(resolve_disjoint(
            &mut ir.design,
            &document,
            request,
            vec![meta],
        )?);
    }
    Ok(resolved)
}

fn resolve_disjoint(
    design: &mut cadmpeg_ir::document::Design,
    document: &DocumentTables<'_>,
    requests: &[ScopePickRequest<'_>],
    metas: Vec<Option<ScopeMeta>>,
) -> Result<Vec<ScopePicks>, CodecError> {
    let mut owners = FastMap::<&FeatureId, usize>::default();
    for (scope, meta) in metas.iter().enumerate() {
        for feature in meta.iter().flat_map(|meta| &meta.owned_features) {
            owners.insert(feature, scope);
        }
    }
    let mut owned: Vec<Vec<OwnedFeature<'_>>> = requests.iter().map(|_| Vec::new()).collect();
    for feature in &mut design.features {
        let Some(&scope) = owners.get(&feature.id) else {
            continue;
        };
        let Some(&(stream, scope_record_index)) = feature
            .native_ref
            .as_ref()
            .and_then(|native_ref| document.scopes_by_id.get(native_ref.as_str()))
        else {
            continue;
        };
        owned[scope].push((feature, stream, scope_record_index));
    }

    let (scopes, evaluations) = (&design.scopes, &design.evaluations);
    let parameters = datum_faces::evaluated(&design.parameters);
    let tasks = requests.iter().zip(metas).zip(owned).collect();
    let workers = cadmpeg_core::parallelism::available_helpers()
        .checked_add(1_usize)
        .unwrap_or(1_usize);
    let single_scope = requests.len() == 1;
    let walks = Schedule::at_once(workers).map_owned(tasks, |((request, meta), owned)| {
        let mut walked = Walked::default();
        let states = meta.zip(document.base.as_ref()).and_then(|(meta, base)| {
            let definition = request.scope_definition;
            ScopeStates::build(base, scopes, evaluations, definition, meta, document.limits)
        });
        let Some(states) = states else {
            if stores_no_state(scopes, evaluations, request.scope_definition) {
                charge_loft_sections_without_states(
                    owned.iter().map(|(feature, _, _)| &**feature),
                    &mut walked.losses,
                );
            }
            return Ok::<_, CodecError>((walked, None));
        };
        let derives = owned
            .iter()
            .any(|(_, stream, record)| document.derivations.names_sketch(stream, *record));
        let walk = ScopeWalk::new(
            document,
            request,
            states,
            (evaluations, &parameters),
            &mut walked.losses,
        );
        walk.walk(owned, single_scope, &mut walked)?;
        Ok((walked, derives.then_some((walk.states, walk.prefix))))
    });

    let mut resolved = Vec::with_capacity(requests.len());
    for (walk, request) in walks.into_iter().zip(requests) {
        let (walked, deriving) = walk?;
        let mut derived = (Vec::new(), Vec::new());
        if let Some((states, prefix)) = deriving {
            resolve_sketch_derivation_picks(
                DerivedSketches {
                    features: &design.features,
                    containers: &design.containers,
                    planar: &mut design.sketch_entities,
                    spatial: &mut design.spatial_sketch_entities,
                },
                &document.occurrence_breps,
                &states,
                (&document.derivations, request.placed_sources),
                &prefix,
                &document.scopes_by_id,
                (&mut derived.0, &mut derived.1),
            );
        }
        resolved.push(ScopePicks { walked, derived });
    }
    Ok(resolved)
}

pub(crate) struct ScopePicks {
    walked: Walked,
    derived: (Vec<Mark>, Vec<LossNote>),
}

impl ScopePicks {
    pub(crate) fn settle(
        self,
        marks: &mut Vec<Mark>,
        losses: &mut Vec<LossNote>,
    ) -> BTreeSet<FeatureId> {
        let Walked {
            marks: walked_marks,
            losses: walked_losses,
            refreshed,
            offset_parents,
            proven_roles,
            given_up,
        } = self.walked;
        if !given_up.is_empty() {
            let mut by_feature = FastMap::<&FeatureId, Vec<&GivenUp>>::default();
            for selection in &given_up {
                by_feature
                    .entry(&selection.feature)
                    .or_default()
                    .push(selection);
            }
            marks.retain(|mark| {
                let MarkOwner::Feature(feature) = &mark.owner else {
                    return true;
                };
                !by_feature
                    .get(feature)
                    .is_some_and(|selections| selections.iter().any(|one| one.holds(&mark.field)))
            });
        }
        marks.extend(walked_marks);
        losses.extend(walked_losses);
        withdraw(
            losses,
            F3dLossCode::WorkPlaneInputRolesUnchecked,
            &proven_roles,
        );
        if !offset_parents.is_empty() {
            withdraw(
                losses,
                F3dLossCode::WorkPlaneOffsetParentInferred,
                &offset_parents,
            );
            marks.retain(|mark| {
                !(matches!(&mark.owner, MarkOwner::Feature(id) if offset_parents.contains(id))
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
        marks.extend(self.derived.0);
        losses.extend(self.derived.1);
        cleared
    }
}

/// Remove the losses `code` of `features`.
fn withdraw(losses: &mut Vec<LossNote>, code: F3dLossCode, features: &BTreeSet<FeatureId>) {
    if features.is_empty() {
        return;
    }
    let kind = code.kind();
    losses.retain(|loss| loss.code != kind || !features.iter().any(|id| loss.is_about(id)));
}

#[derive(Default)]
struct Walked {
    marks: Vec<Mark>,
    losses: Vec<LossNote>,
    refreshed: Vec<(FeatureId, exactness::Selected)>,
    offset_parents: BTreeSet<FeatureId>,
    /// The work planes whose solved frame agrees with the roles of their inputs.
    proven_roles: BTreeSet<FeatureId>,
    given_up: Vec<GivenUp>,
}

impl Walked {
    fn append(&mut self, later: Self) {
        self.marks.extend(later.marks);
        self.losses.extend(later.losses);
        self.refreshed.extend(later.refreshed);
        self.offset_parents.extend(later.offset_parents);
        self.proven_roles.extend(later.proven_roles);
        self.given_up.extend(later.given_up);
    }
}

struct GivenUp {
    feature: FeatureId,
    at: String,
    keeps_list: bool,
}

impl GivenUp {
    fn holds(&self, field: &str) -> bool {
        let Some(picks) = field
            .strip_prefix("value.")
            .and_then(|field| field.strip_prefix(self.at.as_str()))
            .and_then(|field| field.strip_prefix(".picks."))
        else {
            return false;
        };
        if self.keeps_list {
            picks.ends_with(".resolved") && picks != "value.resolved"
        } else {
            picks.ends_with(".resolved") || picks.starts_with("value.resolved.")
        }
    }
}

struct DocumentTables<'a> {
    limits: &'a ResourceLimits,
    geometry: &'a Topology,
    base: Option<BaseGeometry<'a>>,
    records: &'a Records,
    scopes_by_id: FastMap<&'a str, (&'a str, u32)>,
    groups_by_scope: ScopeGroups<'a>,
    derivations: DerivationSources<'a>,
    occurrence_breps: OccurrenceBreps<'a>,
    /// The planes of the `WorkPlane` scopes whose inputs are in another
    /// component, in that component.
    input_planes: FastMap<(&'a str, u32), PlaneValue>,
    linear_tolerance: f64,
    angular_tolerance: f64,
}

type OwnedFeature<'a> = (&'a mut cadmpeg_ir::design::feature::Feature, &'a str, u32);

const SHARED_WALK_FEATURES: usize = 32;
const SINGLE_SCOPE_WALK_FEATURES: usize = 16;

fn partition_size(len: usize, workers: usize) -> usize {
    if len == 0 {
        return 1_usize;
    }
    if workers <= 1 {
        return len;
    }
    len.checked_sub(1_usize)
        .and_then(|adjusted| adjusted.checked_div(workers))
        .and_then(|quotient| quotient.checked_add(1_usize))
        .unwrap_or(len)
}

struct ScopeWalk<'a, 'b> {
    document: &'b DocumentTables<'a>,
    inputs: Inputs<'b>,
    states: ScopeStates<'b>,
    slots: OperandSlots<'a>,
    tails: TailBodies<'a>,
    identities: body_identity::Bodies,
    identity_creators: body_identity::Creators,
    copy_sources: body_identity::CopySources<'a>,
    consumed_slots: consumed_slots::ConsumedSlots<'b>,
    parameters: &'b HashMap<&'b ParameterId, f64>,
    prefix: String,
}

impl<'a: 'b, 'b> ScopeWalk<'a, 'b> {
    fn new(
        document: &'b DocumentTables<'a>,
        request: &ScopePickRequest<'b>,
        states: ScopeStates<'b>,
        (evaluations, parameters): (
            &'b [cadmpeg_ir::design::evaluation::Evaluation],
            &'b HashMap<&'b ParameterId, f64>,
        ),
        losses: &mut Vec<LossNote>,
    ) -> Self {
        let records = document.records;
        let head_consumed = request.head_consumed;
        let Inputs {
            scope_histories,
            body_tails,
            ..
        } = request.inputs;
        let prefix = cadmpeg_f3d_native::ids::history_prefix(request.scope_definition.as_str());
        let identities = body_identity::collect(records, body_tails, head_consumed);
        Self {
            document,
            inputs: request.inputs,
            consumed_slots: consumed_slots::ConsumedSlots::new(
                &states,
                (head_consumed, request.head_working),
                std::iter::once(document.geometry)
                    .chain(
                        evaluations
                            .iter()
                            .filter(|evaluation| evaluation.scope == *request.scope_definition)
                            .filter_map(|evaluation| evaluation.content.as_ref())
                            .map(|content| &content.delta.records),
                    )
                    .collect(),
            ),
            states,
            slots: OperandSlots::new(records, scope_histories, losses),
            tails: TailBodies::new(records, scope_histories, &prefix, body_tails, head_consumed),
            identity_creators: body_identity::creators(
                records,
                body_tails,
                &identities,
                scope_histories,
                head_consumed,
            ),
            identities,
            copy_sources: body_identity::copy_sources(records, head_consumed),
            parameters,
            prefix,
        }
    }

    fn walk(
        &self,
        mut owned: Vec<OwnedFeature<'_>>,
        single_scope: bool,
        walked: &mut Walked,
    ) -> Result<(), CodecError> {
        let min_features = if single_scope {
            SINGLE_SCOPE_WALK_FEATURES
        } else {
            SHARED_WALK_FEATURES
        };
        let available = cadmpeg_core::parallelism::available_helpers()
            .checked_add(1_usize)
            .unwrap_or(1_usize);
        let workers = if owned.len() < min_features || available <= 1 {
            1
        } else {
            available
        };
        let chunk_len = if single_scope {
            workers
                .checked_mul(4_usize)
                .and_then(|d| owned.len().checked_div(d))
                .unwrap_or(1_usize)
                .clamp(1_usize, 8_usize)
        } else {
            partition_size(owned.len(), workers)
        };
        let chunks =
            Schedule::at_once(workers).map_owned(owned.chunks_mut(chunk_len).collect(), |chunk| {
                let mut walked = Walked::default();
                for (feature, stream, scope_record_index) in chunk {
                    walk_feature_in_scope(feature, stream, *scope_record_index, self, &mut walked)?;
                }
                Ok::<_, CodecError>(walked)
            });
        for chunk in chunks {
            walked.append(chunk?);
        }
        Ok(())
    }
}

fn walk_feature_in_scope(
    feature: &mut cadmpeg_ir::design::feature::Feature,
    stream: &str,
    scope_record_index: u32,
    env: &ScopeWalk<'_, '_>,
    walked: &mut Walked,
) -> Result<(), CodecError> {
    let native_ref = feature
        .native_ref
        .as_ref()
        .map(cadmpeg_ir::ids::Identity::as_str)
        .unwrap_or_default();
    let brep_source = env
        .inputs
        .scope_histories
        .of(native_ref)
        .and_then(|history| historical_brep_source(history));
    let mut walker = FeatureWalker {
        states: &env.states,
        slots: &env.slots,
        tails: &env.tails,
        identities: matches!(
            feature.definition.operation,
            FeatureOperation::Extrude(_) | FeatureOperation::Revolve(_)
        )
        .then_some(&env.identities),
        identity_creators: &env.identity_creators,
        copy_sources: env.copy_sources.get(native_ref),
        consumed_slots: &env.consumed_slots,
        assumed_consumed: std::cell::RefCell::default(),
        assumed_working: std::cell::RefCell::default(),
        assumed_identity: std::cell::Cell::new(false),
        assumed_tail: std::cell::Cell::new(false),
        assumed_body: std::cell::Cell::new(false),
        assumed_node: std::cell::Cell::new(false),
        assumed_chain: std::cell::Cell::new(false),
        target_bodies: Vec::new(),
        prefix: &env.prefix,
        brep_source,
        feature: &feature.id,
        stream,
        scope_record_index,
        asm_move_face_slots: env.inputs.bound_move_faces.contains(&feature.id),
        is_datum: matches!(feature.definition.operation, FeatureOperation::Datum(_)),
        datum_picks: DatumPicks::Other,
        datum_face_normal: None,
        assumed_datum: std::cell::Cell::new(false),
        assumed_datum_face: std::cell::Cell::new(false),
        assumed_target_names: std::cell::Cell::new(false),
        assumed_datum_input: std::cell::Cell::new(false),
        ranked_datum_input: std::cell::Cell::new(false),
        assumed_decal_target: std::cell::Cell::new(false),
        ranked_decal_target: std::cell::Cell::new(false),
        offset_parent: OffsetParentState::Unchanged,
        input_plane: env.document.input_planes.get(&(stream, scope_record_index)),
        linear_tolerance: env.document.linear_tolerance,
        angular_tolerance: env.document.angular_tolerance,
        parameters: env.parameters,
        changed: false,
        unstored: 0,
        absent_operands: std::cell::RefCell::default(),
        marks: &mut walked.marks,
        proven_roles: &mut walked.proven_roles,
        given_up: &mut walked.given_up,
        unresolved: Vec::new(),
        loft_losses: Vec::new(),
        unbound_tools: std::cell::RefCell::default(),
    };
    walker.operation(&mut feature.definition.operation);
    let losses = &mut walked.losses;
    for (code, role, reason) in std::mem::take(&mut walker.unresolved) {
        let note = code
            .note(format!("feature {}: {reason}.", feature.id))
            .with_entity(feature.id.as_str())
            .with_fields([role]);
        losses.push(note);
    }
    for (code, reason) in std::mem::take(&mut walker.loft_losses) {
        losses.push(
            code.note(format!("feature {}: {reason}.", feature.id))
                .with_entity(feature.id.as_str()),
        );
    }
    if walker.assumed_datum_face.get() {
        losses.push(F3dLossCode::FeatureDatumReferencedFaceAssumed.note(format!(
            "feature {}: its simple datum face recipe is assumed to select the one explicitly referenced face candidate that is unique in every stored input state",
            feature.id
        )).with_entity(feature.id.as_str()));
    }
    if walker.assumed_target_names.get() {
        losses.push(F3dLossCode::FeatureFaceRecipeOwnNameAssumed.note(format!(
            "feature {}: the feature stands behind the rollback marker and the design stores no state for it; a side of its extent is assumed to end at the face of the current model that the first prefix operand of its target recipe names (DR-335)",
            feature.id
        )).with_entity(feature.id.as_str()));
    }
    if walker.assumed_datum.get() {
        losses.push(F3dLossCode::FeatureDatumRecipeAssumed.note(format!(
            "feature {}: its datum element reference is assumed to select the one entity that its decoded topology recipe names in every stored input state",
            feature.id
        )).with_entity(feature.id.as_str()));
    }
    walker.note_datum_inputs(losses);
    if walker.unstored > 0 {
        losses.push(F3dLossCode::FeaturePickStateUnstored.note(format!(
            "feature {}: {} picks resolve to entities of a state that the document does not store at the anchor of their selection; the picks keep their native references and state no resolved entities",
            feature.id, walker.unstored
        )).with_entity(feature.id.as_str()));
    }
    for record in walker.absent_operands.take() {
        losses.push(F3dLossCode::FeaturePickStateUnstored.note(format!(
            "feature {}: the pick {record} selects an entity of its own BREP stream, and the input state of the feature omits that entity; the pick keeps its native reference",
            feature.id
        )).with_entity(feature.id.as_str()));
    }
    if walker.assumed_tail.get() {
        losses.push(F3dLossCode::FeatureBodyTailSlotAssumed.note(format!(
            "feature {}: a body browser node of its whole-body reference tail is assumed to name the one body that the transition into the state of its creating scope inserts; when the consuming state is unavailable or belongs to a new component, the pick is assumed to read that body after its creating scope",
            feature.id
        )).with_entity(feature.id.as_str()));
    }
    for (code, assumed, owner) in [
        (
            F3dLossCode::FeatureConsumedBodySlotAssumed,
            walker.assumed_consumed.take(),
            "a consumed body",
        ),
        (
            F3dLossCode::FeatureWorkingBodySlotAssumed,
            walker.assumed_working.take(),
            "a working body of the modeling kernel",
        ),
    ] {
        if assumed.is_empty() {
            continue;
        }
        let slots = assumed
            .iter()
            .map(i64::to_string)
            .collect::<crate::loss::named_records::NamedRecords>();
        losses.push(code.note(format!(
            "feature {}: the input state omits the slots {slots} of its operands; they are assumed to belong to {owner} that the input state omits too, and the picks name the entities of the other slots",
            feature.id
        )).with_entity(feature.id.as_str()));
    }
    if walker.assumed_identity.get() {
        losses.push(F3dLossCode::FeatureBodyDesignLinkAssumed.note(format!(
            "feature {}: its stored Design link, body browser node or source body suffix is assumed to select the unique body of the body map of its Design stream as its input body; cached resolutions require membership in every stored input state, and an unstored input names the single body made by its preceding creator",
            feature.id
        )).with_entity(feature.id.as_str()));
    }
    if walker.assumed_body.get() {
        losses.push(F3dLossCode::FeatureBodyDesignLinkAssumed.note(format!(
            "feature {}: the design link and the face clauses of a body operand name two different bodies; the pick is assumed to select one of them, and no body browser node names that body",
            feature.id
        )).with_entity(feature.id.as_str()));
    }
    if walker.assumed_node.get() {
        losses.push(F3dLossCode::FeatureBodyDesignLinkAssumed.note(format!(
            "feature {}: the recipe of a Combine tool of another component names no body of that component; the tool is assumed to be the current body that its body browser node names (DR-5449)",
            feature.id
        )).with_entity(feature.id.as_str()));
    }
    if walker.assumed_chain.get() {
        losses.push(F3dLossCode::FeatureBodyDesignLinkAssumed.note(format!(
            "feature {}: the last Design link in the recipe of a body tool of another component names no single body of that component; the tool is assumed to be the body whose links agree best with all links of the recipe (DR-5449)",
            feature.id
        )).with_entity(feature.id.as_str()));
    }
    let unbound = unbound_tail_nodes(
        &feature.definition.operation,
        &env.tails,
        (stream, scope_record_index),
    );
    if unbound > 0 {
        losses.push(F3dLossCode::FeatureBodyTailUnbound.note(format!(
            "feature {}: {unbound} body browser nodes of its whole-body reference tail bind no body",
            feature.id
        )));
    }
    for (record, reason) in walker.unbound_tools.take() {
        losses.push(F3dLossCode::FeatureCombineToolEntityUnbound.note(format!(
            "feature {}: the tool {record} stores the entity of its body, and {reason}; the tool stays native",
            feature.id
        )));
    }
    if walker.changed {
        let groups = env
            .document
            .groups_by_scope
            .at(Some(stream), scope_record_index);
        if walker.offset_parent == OffsetParentState::Resolved {
            walked.offset_parents.insert(feature.id.clone());
        }
        walked.refreshed.push((
            feature.id.clone(),
            exactness::selected(&feature.definition.operation, groups)?,
        ));
    }
    Ok(())
}

type OccurrenceBreps<'a> = FastMap<(&'a str, u32), Option<FastSet<&'a str>>>;

fn build_occurrence_brep_sources<'a>(
    model: &'a cadmpeg_ir::document::Model,
    local_occurrences: &'a [cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentOccurrence],
) -> OccurrenceBreps<'a> {
    let mut occ_records: FastMap<&str, (&str, u32)> = FastMap::default();
    for occ in local_occurrences {
        if let Some(stream) = native_stream(&occ.id) {
            occ_records.insert(occ.id.as_str(), (stream, occ.record_index));
        }
    }
    let mut def_breps: FastMap<&str, FastSet<&str>> = FastMap::default();
    for def in &model.product_definitions {
        let mut sources = FastSet::default();
        for body in &def.bodies {
            if let Some(source) = entity_brep_source(body.as_str()) {
                sources.insert(source);
            }
        }
        if !sources.is_empty() {
            def_breps.insert(def.id.as_str(), sources);
        }
    }
    let mut out: FastMap<(&str, u32), Option<FastSet<&str>>> = FastMap::default();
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

fn in_any_brep<'a>(
    (kind, slots, inferred): (EntityKind, Vec<i64>, bool),
) -> (EntityKind, Vec<DatumSlot<'a>>, bool) {
    let slots = slots.into_iter().map(|slot| (slot, None)).collect();
    (kind, slots, inferred)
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

pub(super) const DERIVATION_PICKS: &str = "definition.value.form.value.source.picks.value";

struct DerivedSketches<'a> {
    features: &'a [cadmpeg_ir::design::feature::Feature],
    containers: &'a [Container],
    planar: &'a mut [cadmpeg_ir::design::ops::sketch::SketchEntity<Planar>],
    spatial: &'a mut [cadmpeg_ir::design::ops::sketch::SketchEntity<Spatial>],
}

fn resolve_derived_entity<S: cadmpeg_ir::design::ops::sketch::SketchSpace>(
    (sketch, id, owner): (&str, &str, &MarkOwner),
    definition: &mut cadmpeg_ir::design::ops::sketch::EntityDefinition<S>,
    owners: &FastMap<String, (FeatureId, &str, u32)>,
    resolve_source: &mut impl FnMut(
        &FeatureId,
        &str,
        u32,
        &MarkOwner,
        &mut cadmpeg_ir::design::selection::OrderedSelection,
        &mut Vec<Mark>,
    ) -> bool,
    marks: &mut Vec<Mark>,
    note_assumed: &mut impl FnMut(&str, &str),
) {
    let Some((feature_id, stream, scope_record_index)) = owners.get(sketch) else {
        return;
    };
    if let cadmpeg_ir::design::ops::sketch::EntityDefinition::Defined { form, .. } = definition {
        if let cadmpeg_ir::design::ops::sketch::EntityForm::Derived(derivation) = form.as_mut() {
            if resolve_source(
                feature_id,
                stream,
                *scope_record_index,
                owner,
                &mut derivation.source,
                marks,
            ) {
                note_assumed(sketch, id);
            }
        }
    }
}

fn resolve_sketch_derivation_picks(
    design: DerivedSketches<'_>,
    occurrence_breps: &OccurrenceBreps<'_>,
    states: &ScopeStates<'_>,
    (sources, placed_sources): (&DerivationSources<'_>, &BTreeSet<String>),
    prefix: &str,
    scopes_by_id: &FastMap<&str, (&str, u32)>,
    (marks, losses): (&mut Vec<Mark>, &mut Vec<LossNote>),
) {
    let mut planar_owners: FastMap<String, (FeatureId, &str, u32)> = FastMap::default();
    let mut spatial_owners: FastMap<String, (FeatureId, &str, u32)> = FastMap::default();
    let mut sketch_owner_feature: FastMap<&str, &FeatureId> = FastMap::default();
    for feature in design.features {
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
    let mut planar_by_native: FastMap<
        String,
        Option<(cadmpeg_ir::design::ids::SketchEntityId, String)>,
    > = FastMap::default();
    let mut spatial_by_native: FastMap<
        String,
        Option<(cadmpeg_ir::design::ids::SpatialSketchEntityId, String)>,
    > = FastMap::default();
    let order = (!sources.entities.is_empty()).then(|| {
        for entity in &*design.planar {
            if let Some(native_ref) = entity.native_ref.as_ref() {
                let entry = (entity.id.clone(), entity.sketch.as_str().to_owned());
                cadmpeg_core::decode::insert_unique(
                    &mut planar_by_native,
                    native_ref.as_str().to_owned(),
                    entry,
                );
            }
        }
        for entity in &*design.spatial {
            if let Some(native_ref) = entity.native_ref.as_ref() {
                let entry = (entity.id.clone(), entity.sketch.as_str().to_owned());
                cadmpeg_core::decode::insert_unique(
                    &mut spatial_by_native,
                    native_ref.as_str().to_owned(),
                    entry,
                );
            }
        }
        super::read::FeatureOrder::new(design.containers)
    });
    let mut assumed_sources = BTreeSet::new();
    let mut every_name_sources = BTreeSet::new();
    let mut first_operand_sources = BTreeSet::new();
    let mut component_sources = BTreeSet::new();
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
        let stored = states.of_feature(feature_id).anchored(&source.at);
        let mut picks = members.as_slice().to_vec();
        let mut changed = false;
        let mut assumed = false;
        for (index, pick) in picks.iter_mut().enumerate() {
            if pick.resolved.is_some() || pick.target != (PickTarget::Native { within: None }) {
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
            if let Some(source) = sources.resolved.get(&(stream, scope_record_index, record)) {
                let &DerivationSlot {
                    brep_source,
                    entity_kind,
                    slot,
                    ..
                } = source;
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
                assumed |= source.history_assumed;
                every_name_sources.extend(source.every_name);
                marks.push(Mark {
                    owner: owner.clone(),
                    field: format!("{DERIVATION_PICKS}.{index}.resolved"),
                    exactness: source.exactness(),
                });
                continue;
            }
            if let Some(Some(assumed)) = sources.assumed.get(&(stream, scope_record_index, record))
            {
                let DerivationSlot {
                    brep_source,
                    entity_kind,
                    slot,
                    ..
                } = assumed.slot;
                let owned = assumed.occurrences.iter().all(|occurrence| {
                    occurrence_breps
                        .get(&(stream, *occurrence))
                        .and_then(Option::as_ref)
                        .is_some_and(|breps| brep_source.is_some_and(|brep| breps.contains(brep)))
                });
                let elsewhere = assumed
                    .places
                    .is_some_and(|places| !places.own.is_same_occurrence(&places.source));
                let placed = if elsewhere {
                    placed_sources.contains(assumed.derivation)
                        || (!assumed.occurrences.is_empty() && owned)
                } else {
                    pick.context.is_none() && (assumed.places.is_some() || owned)
                };
                if stored.is_empty()
                    || !placed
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
                if assumed.of_first_operand {
                    first_operand_sources.insert(assumed.derivation);
                } else {
                    assumed_sources.insert(assumed.derivation);
                }
                // The projection notes the component of a pick with a context.
                if assumed.places.is_some_and(|places| places.assumed) && pick.context.is_none() {
                    component_sources.insert(assumed.derivation);
                }
                marks.push(Mark {
                    owner: owner.clone(),
                    field: format!("{DERIVATION_PICKS}.{index}.resolved"),
                    exactness: Exactness::Inferred,
                });
                continue;
            }
            if let Some((candidates, occurrence_records)) =
                sources
                    .candidates
                    .get(&(stream, scope_record_index, record))
            {
                if stored.is_empty() {
                    continue;
                }
                let allowed_breps: Option<FastSet<&str>> = if occurrence_records.is_empty() {
                    None
                } else {
                    let mut owned = FastSet::default();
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
                for source in candidates {
                    let &DerivationSlot {
                        brep_source,
                        entity_kind,
                        slot,
                        ..
                    } = source;
                    if let Some(allowed) = &allowed_breps {
                        if brep_source.is_none_or(|src| !allowed.contains(src)) {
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
                    live = Some((entity, source));
                }
                if !ambiguous {
                    if let Some((entity, source)) = live {
                        pick.resolved = Some(vec![entity]);
                        changed = true;
                        assumed |= source.history_assumed;
                        every_name_sources.extend(source.every_name);
                        marks.push(Mark {
                            owner: owner.clone(),
                            field: format!("{DERIVATION_PICKS}.{index}.resolved"),
                            exactness: source.exactness(),
                        });
                        continue;
                    }
                }
            }
            if let (Some(order), Some(record_id)) = (
                order.as_ref(),
                sources.entities.get(&(stream, scope_record_index, record)),
            ) {
                let target = match (
                    planar_by_native.get(*record_id).and_then(Option::as_ref),
                    spatial_by_native.get(*record_id).and_then(Option::as_ref),
                ) {
                    (Some((id, sketch)), None) => {
                        let Some(&target_owner) = sketch_owner_feature.get(sketch.as_str()) else {
                            continue;
                        };
                        if order.before(target_owner, feature_id) != Some(true) {
                            continue;
                        }
                        PickTarget::SketchEntity(id.clone())
                    }
                    (None, Some((id, sketch))) => {
                        let Some(&target_owner) = sketch_owner_feature.get(sketch.as_str()) else {
                            continue;
                        };
                        if order.before(target_owner, feature_id) != Some(true) {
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
    let mut assumed = BTreeMap::<String, (usize, String)>::new();
    let mut note_assumed = |sketch: &str, entity: &str| {
        let entry = assumed
            .entry(sketch.to_owned())
            .or_insert_with(|| (0_usize, entity.to_owned()));
        if let Some(next) = entry.0.checked_add(1_usize) {
            entry.0 = next;
        }
    };
    for entity in design.planar {
        resolve_derived_entity(
            (
                entity.sketch.as_str(),
                entity.id.as_str(),
                &MarkOwner::SketchEntity((&entity.id).into()),
            ),
            &mut entity.definition,
            &planar_owners,
            &mut resolve_source,
            marks,
            &mut note_assumed,
        );
    }
    for entity in design.spatial {
        resolve_derived_entity(
            (
                entity.sketch.as_str(),
                entity.id.as_str(),
                &MarkOwner::SketchEntity((&entity.id).into()),
            ),
            &mut entity.definition,
            &spatial_owners,
            &mut resolve_source,
            marks,
            &mut note_assumed,
        );
    }
    for (sketch, (count, first)) in assumed {
        losses.push(F3dLossCode::DesignSketchDerivationHistoryAssumed.note(format!(
            "sketch {sketch}: the source of {count} derived entities, first {first}, is the match of a recipe in a B-rep history that the selection record does not settle; the match is assumed to be the picked entity"
        )));
    }
    losses.extend(assumed_source_losses(
        F3dLossCode::DesignSketchDerivationSourceAssumed,
        &assumed_sources,
        "that the record admits and whose compared points and directions agree with the solved results; each edge of a face is assumed to give one result at most",
        "their solved results",
    ));
    losses.extend(assumed_source_losses(
        F3dLossCode::DesignSketchDerivationOperandAssumed,
        &first_operand_sources,
        "of the first operand of its recipe whose boundary agrees with the solved results, where each edge is assumed to give one result at most; the solved results do not rule out a face that another operand names",
        "the first operands of their recipes",
    ));
    losses.extend(assumed_source_losses(
        F3dLossCode::DesignSketchDerivationSourceAssumed,
        &every_name_sources,
        "of those that its recipe binds whose bound faces carry every persistent name of the recipe (DR-4065L)",
        "the persistent names of their recipes",
    ));
    losses.extend(super::sketch::source_picks::component_losses(
        &component_sources,
    ));
}

const ASSUMED_SOURCE_NOTES: usize = 16;

fn assumed_source_losses(
    code: F3dLossCode,
    derivations: &BTreeSet<&str>,
    rule: &str,
    evidence: &str,
) -> Vec<LossNote> {
    derivation_losses(
        code,
        derivations,
        &format!(
            "does not name one model entity; its source is assumed to be the one entity {rule}"
        ),
        evidence,
    )
}

/// One note of `code` for each of the first `derivations`, which says that its
/// selection record `states` something, and one note for the rest.
pub(super) fn derivation_losses(
    code: F3dLossCode,
    derivations: &BTreeSet<&str>,
    states: &str,
    evidence: &str,
) -> Vec<LossNote> {
    let mut losses = derivations
        .iter()
        .take(ASSUMED_SOURCE_NOTES)
        .map(|derivation| {
            code.note(format!(
                "The selection record of sketch derivation {derivation} {states}."
            ))
        })
        .collect::<Vec<_>>();
    let rest = derivations.iter().skip(ASSUMED_SOURCE_NOTES).count();
    if rest != 0 {
        losses.push(code.note(format!(
            "{rest} further sketch derivation(s) take their source from {evidence} in the same way."
        )));
    }
    losses
}

pub(super) fn native_operand_loss(feature: &FeatureId, fields: &BTreeSet<String>) -> LossNote {
    let joined = fields
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    F3dLossCode::FeatureDesignOperandNative
        .note(format!(
            "feature {feature}: the design operation states all or part of {joined} in the terms of the source alone."
        ))
        .with_entity(feature.as_str())
        .with_fields(fields)
}

pub(super) fn refresh_native_loss(
    losses: &mut Vec<LossNote>,
    feature: &FeatureId,
    remaining: &BTreeSet<String>,
) {
    let kind = F3dLossCode::FeatureDesignOperandNative.kind();
    let mut kept = BTreeSet::new();
    losses.retain(|loss| {
        if loss.code == kind && loss.is_about(feature) {
            if let Some(fields) = loss.fields() {
                kept.extend(
                    fields
                        .iter()
                        .filter(|f| remaining.contains(f.as_ref()))
                        .map(|f| f.as_ref().to_owned()),
                );
                return false;
            }
        }
        true
    });
    if !kept.is_empty() {
        losses.push(native_operand_loss(feature, &kept));
    }
}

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

#[derive(Clone, Copy, PartialEq, Eq)]
enum ExpectedKind {
    Body,
    Face,
    Edge,
    FaceOrBody,
    /// A face, or every face of a selected whole body.
    FaceOrBodyFaces,
    Any,
}

impl ExpectedKind {
    fn of_seeds(self, rule: &SelectionRule) -> Self {
        let of_faces = matches!(
            rule,
            SelectionRule::Of {
                kind: NameKind::Edge | NameKind::Body,
            }
        );
        if of_faces || *rule == unheld_face_edges() {
            Self::Face
        } else {
            self
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, cadmpeg_derive::WireCode)]
#[wire(repr = usize, start = 0, method = index)]
enum EntityKind {
    Body,
    Face,
    Edge,
    Vertex,
}

fn extrude_point_limits(scope: &DesignParameterScope) -> impl Iterator<Item = &DesignDatumInput> {
    let extrude = scope.extrude_prologue().is_some();
    scope.datum_inputs.iter().filter(move |_| extrude)
}

type OperandKey<'a> = (&'a str, u32, u32);

struct GroupSelected {
    entity: DesignGroupEntity,
    slots: Vec<i64>,
    inferred: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct BodyRecipeSlots<'a> {
    body: Option<i64>,
    face: Option<i64>,
    /// The faces of `body` in the input state.
    body_faces: &'a [i64],
}

struct AssumedDerivationSlot<'a> {
    derivation: &'a str,
    slot: DerivationSlot<'a>,
    occurrences: &'a [u32],
    /// The places of the Sketch and of the component that holds the source,
    /// where two locators name them.
    places: Option<&'a SketchDerivationPlaces>,
    of_first_operand: bool,
}

#[derive(Clone, Copy)]
struct DerivationSlot<'a> {
    brep_source: Option<&'a str>,
    entity_kind: EntityKind,
    slot: i64,
    history_assumed: bool,
    every_name: Option<&'a str>,
}

impl DerivationSlot<'_> {
    const fn exactness(&self) -> Exactness {
        if self.history_assumed || self.every_name.is_some() {
            Exactness::Inferred
        } else {
            Exactness::Derived
        }
    }
}

impl<'a> DerivationSlot<'a> {
    fn new(
        derivation: &'a str,
        source: &'a cadmpeg_f3d_native::records::sketch_geometry::SketchDerivationResolvedSource,
    ) -> Self {
        use cadmpeg_f3d_native::records::sketch_geometry::SketchDerivationEntityKind;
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
            every_name: source.every_name.then_some(derivation),
        }
    }
}

type DatumSlot<'a> = (i64, Option<&'a str>);

type SiblingDerivationCandidates<'a> = (Vec<DerivationSlot<'a>>, &'a [u32]);

struct DerivationSources<'a> {
    resolved: FastMap<OperandKey<'a>, DerivationSlot<'a>>,
    assumed: FastMap<OperandKey<'a>, Option<AssumedDerivationSlot<'a>>>,
    /// Multi-history candidate sources and any single-level occurrence
    /// placement records read from compact `2E3AC990` locators.
    candidates: FastMap<OperandKey<'a>, SiblingDerivationCandidates<'a>>,
    entities: FastMap<OperandKey<'a>, &'a str>,
    sketches: FastSet<(&'a str, u32)>,
}

impl<'a> DerivationSources<'a> {
    fn new(records: &'a Records) -> Self {
        let mut sources = Self {
            resolved: FastMap::default(),
            assumed: FastMap::default(),
            candidates: FastMap::default(),
            entities: FastMap::default(),
            sketches: FastSet::default(),
        };
        for derivation in &records.sketch_derivations {
            let Some(stream) = native_stream(&derivation.id) else {
                continue;
            };
            let key = |member: u32| (stream, derivation.sketch_reference, member);
            if let Some(source) = &derivation.resolved_source {
                sources.resolved.insert(
                    key(source.member_record_index),
                    DerivationSlot::new(&derivation.id, source),
                );
            }
            if let Some(source) = &derivation.assumed_source {
                cadmpeg_core::decode::insert_unique(
                    &mut sources.assumed,
                    key(derivation.source_reference),
                    AssumedDerivationSlot {
                        derivation: &derivation.id,
                        slot: DerivationSlot::new(&derivation.id, &source.source),
                        occurrences: &source.occurrence_records,
                        of_first_operand: source.of_first_operand,
                        places: derivation.source_places.as_ref(),
                    },
                );
            }
            if let Some(first) = derivation.sibling_candidates.first() {
                sources.candidates.insert(
                    key(first.member_record_index),
                    (
                        derivation
                            .sibling_candidates
                            .iter()
                            .map(|source| DerivationSlot::new(&derivation.id, source))
                            .collect(),
                        derivation.sibling_occurrence_records.as_slice(),
                    ),
                );
            }
            if let Some(source) = &derivation.resolved_sketch_source {
                sources
                    .entities
                    .insert(key(source.member_record_index), source.record_id.as_str());
            }
        }
        sources.sketches = sources
            .resolved
            .keys()
            .chain(sources.assumed.keys())
            .chain(sources.candidates.keys())
            .chain(sources.entities.keys())
            .map(|&(stream, sketch, _)| (stream, sketch))
            .collect();
        sources
    }

    fn names_sketch(&self, stream: &str, record: u32) -> bool {
        self.sketches.contains(&(stream, record))
    }

    fn names_occurrence(&self) -> bool {
        self.candidates
            .values()
            .any(|(_, occurrences)| !occurrences.is_empty())
            || self
                .assumed
                .values()
                .flatten()
                .any(|assumed| !assumed.occurrences.is_empty())
    }
}

struct OperandSlots<'a> {
    datum_inputs: HashMap<OperandKey<'a>, &'a DesignDatumEntity>,
    datum_face_candidates: FastMap<OperandKey<'a>, Option<Vec<DatumSlot<'a>>>>,
    bodies: HashMap<OperandKey<'a>, Option<BodyRecipeSlots<'a>>>,
    disputed_bodies: FastSet<OperandKey<'a>>,
    component_bodies: HashMap<OperandKey<'a>, Option<&'a DesignComponentBody>>,
    component_faces: HashMap<OperandKey<'a>, (&'a str, &'a DesignInputEntity)>,
    faces: HashMap<OperandKey<'a>, Option<(Vec<i64>, bool)>>,
    partly_named_faces: FastSet<OperandKey<'a>>,
    /// The targets of Extrudes behind the rollback marker whose faces are those
    /// of the current model.
    rolled_back_targets: FastSet<OperandKey<'a>>,
    /// The lost targets whose plane the end face of their Extrude shows.
    shown_ends: FastSet<OperandKey<'a>>,
    edges: HashMap<OperandKey<'a>, Option<(Vec<i64>, bool)>>,
    edge_sources: FastMap<OperandKey<'a>, Option<&'a str>>,
    body_sources: FastMap<OperandKey<'a>, Option<&'a str>>,
    /// The model blob of each document whose entity ids carry no blob name.
    unnamed_blobs: FastMap<&'a str, &'a str>,
    vertices: HashMap<OperandKey<'a>, Option<(Vec<i64>, bool)>>,
    /// What each operand group of a scope selects, keyed by `(stream,
    /// scope_record_index)`.
    group_selected: FastMap<(&'a str, u32), Vec<GroupSelected>>,
    changed_reference_candidates: HashMap<OperandKey<'a>, Option<Vec<i64>>>,
    member_aliases: FastSet<OperandKey<'a>>,
    member_unresolved: FastMap<OperandKey<'a>, (EntityKind, DesignUnresolvedMember)>,
    face_operands: HashMap<OperandKey<'a>, Option<&'a [i64]>>,
    vertex_operands: FastSet<OperandKey<'a>>,
    tool_bodies: tool_entities::ToolBodies<'a>,
    edge_operands: HashMap<OperandKey<'a>, Option<&'a DesignEdgeOperand>>,
}

impl<'a> OperandSlots<'a> {
    fn new(
        records: &'a Records,
        scope_histories: &ScopeHistories,
        losses: &mut Vec<LossNote>,
    ) -> Self {
        let mut bodies = unique_index(records.design_body_recipe_operands.iter().filter_map(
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
                        body_faces: &operand.resolved_body_face_slots,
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

        let body_sources = unique_index(records.design_body_recipe_operands.iter().filter_map(
            |operand| {
                let stream = native_stream(&operand.id)?;
                let source = operand.resolved_brep_source.as_deref()?;
                Some((
                    (stream, operand.scope_record_index, operand.record_index()),
                    source,
                ))
            },
        ))
        .into_iter()
        .collect();

        let unnamed_blobs = records
            .design_body_bindings
            .iter()
            .filter_map(|binding| {
                let body = binding.body.as_ref()?.as_str();
                entity_brep_source(body)
                    .is_none()
                    .then(|| (document_prefix(body), binding.blob_name()))
            })
            .collect();

        let component_bodies = unique_index(records.design_body_recipe_operands.iter().filter_map(
            |operand| {
                let stream = native_stream(&operand.id)?;
                let body = operand.component_body.as_ref()?;
                Some((
                    (stream, operand.scope_record_index, operand.record_index()),
                    body,
                ))
            },
        ));

        let component_faces = records
            .design_parameter_scopes
            .iter()
            .filter_map(|scope| Some((native_stream(&scope.id)?, scope)))
            .flat_map(|(stream, scope)| {
                let faces = scope.extrude_limit_faces().iter();
                faces
                    .chain(scope.extrude_profile_faces())
                    .map(move |limit| {
                        (
                            (stream, scope.record_index, limit.record_index),
                            (limit.brep_source.as_str(), &limit.face),
                        )
                    })
            })
            .collect();

        let mut faces: HashMap<OperandKey<'a>, Option<(Vec<i64>, bool)>> =
            unique_index(records.design_face_operands.iter().filter_map(|operand| {
                let stream = native_stream(&operand.id)?;
                (!operand.resolved_face_slots.is_empty()).then_some((
                    (stream, operand.scope_record_index, operand.record_index()),
                    (operand.resolved_face_slots.clone(), false),
                ))
            }));
        let partly_named_faces = records
            .design_face_operands
            .iter()
            .filter(|operand| crate::history::face_operand_history::is_partly_named(operand))
            .filter_map(|operand| {
                let stream = native_stream(&operand.id)?;
                Some((stream, operand.scope_record_index, operand.record_index()))
            })
            .collect();

        let mut rolled_back_targets = FastSet::default();
        for (key, slot) in rolled_back::targets(records) {
            faces.entry(key).or_insert_with(|| {
                rolled_back_targets.insert(key);
                Some((vec![slot], true))
            });
        }

        let shown_ends = records
            .design_parameter_scopes
            .iter()
            .filter_map(|scope| {
                let end = scope.extrude_shown_end()?;
                Some((
                    native_stream(&scope.id)?,
                    scope.record_index,
                    end.record_index,
                ))
            })
            .collect();

        let datum_scopes = records
            .design_parameter_scopes
            .iter()
            .filter(|scope| {
                matches!(
                    scope.kind(),
                    cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::WorkPlane
                        | cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::WorkAxis
                )
            })
            .filter_map(|scope| Some((native_stream(&scope.id)?, scope.record_index)))
            .collect::<FastSet<_>>();
        let mut datum_face_candidates: FastMap<OperandKey<'a>, Option<Vec<DatumSlot<'a>>>> =
            FastMap::default();
        for operand in &records.design_face_operands {
            let Some(stream) = native_stream(&operand.id) else {
                continue;
            };
            if !datum_scopes.contains(&(stream, operand.scope_record_index))
                || operand.recipe_kind
                    != cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind::Face
                || !operand.historical_support_contexts.is_empty()
                || operand.group_record_index().is_some()
            {
                continue;
            }
            let key = (stream, operand.scope_record_index, operand.record_index());
            if faces.contains_key(&key) {
                continue;
            }
            if let Some(faces) = crate::history::face_resolution::datum_referenced_faces(
                &operand.recipe_program,
                &operand.candidate_faces,
                &operand.unreferenced_candidate_faces,
                &operand.alternate_selector_candidate_faces,
                &operand.past_candidate_faces,
            ) {
                let named = faces
                    .into_iter()
                    .map(|(slot, face)| (slot, entity_brep_source(face)))
                    .collect::<Vec<_>>();
                insert_consistent(&mut datum_face_candidates, key, named);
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
            if let Some((slot, evidence)) =
                crate::history::input_states::hole_start_face(scope, scope_histories)
            {
                faces
                    .entry((stream, scope.record_index, selection.record_index))
                    .or_insert(Some((vec![slot], evidence != StartFaceEvidence::Stated)));
            }
        }

        for scope in &records.design_parameter_scopes {
            if let (Some(stream), Some((record, slot, evidence))) = (
                native_stream(&scope.id),
                crate::history::input_states::direct_hole_start_face(
                    scope,
                    &records.design_face_operands,
                ),
            ) {
                faces
                    .entry((stream, scope.record_index, record))
                    .or_insert(Some((vec![slot], evidence != StartFaceEvidence::Stated)));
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
        let mut group_selected: FastMap<(&'a str, u32), Vec<GroupSelected>> = FastMap::default();
        let mut member_aliases: FastSet<OperandKey<'a>> = FastSet::default();
        let mut member_unresolved: FastMap<OperandKey<'a>, (EntityKind, DesignUnresolvedMember)> =
            FastMap::default();
        for group in &records.design_construction_operand_groups {
            let Some(selected) = &group.selected else {
                continue;
            };
            let Some(stream) = native_stream(&group.id) else {
                continue;
            };
            group_selected
                .entry((stream, group.scope_record_index))
                .or_default()
                .push(GroupSelected {
                    entity: selected.entity,
                    slots: selected.slots.clone(),
                    inferred: selected.inferred,
                });
            // No member slots: the members name a body of several faces. A
            // body recipe member selects every face of that body, so one
            // candidate face of the recipe does not state where a limit ends.
            if selected.member_slots.is_empty() {
                for member in group.members() {
                    let key = (stream, group.scope_record_index, member.value);
                    if let Some(Some(recipe)) = bodies.get_mut(&key) {
                        if recipe.body.is_some() {
                            recipe.face = None;
                        }
                    }
                }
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
                            let kind = match selected.entity {
                                DesignGroupEntity::Face => EntityKind::Face,
                                DesignGroupEntity::Edge => EntityKind::Edge,
                            };
                            member_unresolved
                                .entry(key)
                                .or_insert_with(|| (kind, unresolved.clone()));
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
                insert_consistent(target, key, candidate);
            }
        }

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
        for (key, slots) in unique_index(records.design_edge_identity_operands.iter().filter_map(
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
        let mut assumptions = FastMap::default();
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
        for (key, slot) in unique_index(records.design_edge_operands.iter().filter_map(|operand| {
            let stream = native_stream(&operand.id)?;
            let key = (stream, operand.scope_record_index, operand.record_index());
            if matches!(
                member_unresolved.get(&key).map(|(_, entry)| entry.reason),
                Some(DesignUnresolvedMemberReason::ConflictingIdentities)
            ) {
                return None;
            }
            Some((
                key,
                (
                    crate::design::edge_resolve::resolved_edge_operand(operand)?,
                    crate::design::edge_resolve::side_neighbor_assumed(operand)
                        || operand.two_clause_edge_slot.0.is_some(),
                ),
            ))
        })) {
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
        let mut edge_sources = FastMap::default();
        for (key, source) in
            unique_index(records.design_edge_operands.iter().filter_map(|operand| {
                let stream = native_stream(&operand.id)?;
                let key = (stream, operand.scope_record_index, operand.record_index());
                if matches!(
                    member_unresolved.get(&key).map(|(_, entry)| entry.reason),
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
        for (key, slot) in unique_index(records.design_entity_selection_operands.iter().filter_map(
            |operand| {
                let stream = native_stream(&operand.id)?;
                Some((
                    (stream, operand.scope_record_index, operand.record_index()),
                    operand.resolved_edge_slot?,
                ))
            },
        )) {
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
            for input in extrude_point_limits(scope) {
                if let Some(vertex) = &input.entity {
                    vertex_entries.push((
                        (stream, scope.record_index, input.record_index),
                        (vec![vertex.slot], false),
                    ));
                }
            }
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
                        cadmpeg_f3d_native::records::feature::work_geometry::DesignWorkPointInputCarrier::VertexRecipe {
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
        let vertices = unique_index(vertex_entries);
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
            .chain(records.design_parameter_scopes.iter().flat_map(|scope| {
                let stream = native_stream(&scope.id);
                extrude_point_limits(scope).filter_map(move |input| {
                    let read = input.entity.is_some() || input.point_native_id.is_some();
                    (!read).then_some((stream?, scope.record_index, input.record_index))
                })
            }))
            .collect();

        let edge_operands =
            unique_index(records.design_edge_operands.iter().filter_map(|operand| {
                Some((
                    (
                        native_stream(&operand.id)?,
                        operand.scope_record_index,
                        operand.record_index(),
                    ),
                    operand,
                ))
            }));

        let changed_reference_candidates =
            unique_index(records.design_edge_operands.iter().filter_map(|operand| {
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
            component_faces,
            faces,
            partly_named_faces,
            rolled_back_targets,
            shown_ends,
            edges,
            edge_sources,
            body_sources,
            unnamed_blobs,
            vertices,
            group_selected,
            changed_reference_candidates,
            member_aliases,
            member_unresolved,
            face_operands,
            vertex_operands,
            tool_bodies: tool_entities::bodies(records),
            edge_operands,
        }
    }

    /// The BREP stream that holds the slots of `kind` that [`Self::resolve`]
    /// reads for `key`, where the operand states one of its own.
    fn source(&self, key: OperandKey<'_>, kind: EntityKind) -> Option<&'a str> {
        let sources = match kind {
            EntityKind::Edge => &self.edge_sources,
            EntityKind::Body => &self.body_sources,
            EntityKind::Face if !matches!(self.faces.get(&key), Some(Some(_))) => {
                &self.body_sources
            }
            EntityKind::Face | EntityKind::Vertex => return None,
        };
        sources.get(&key).copied().flatten()
    }

    /// Whether the BREP stream `source` holds `entity`. `unnamed` is the answer
    /// where neither the id nor the body map names the stream of the entity.
    fn in_source(&self, entity: &str, source: &str, unnamed: bool) -> bool {
        if entity_brep_source(entity).is_some() {
            return entity_in_brep_source(entity, source);
        }
        self.unnamed_blobs
            .get(document_prefix(entity))
            .map_or(unnamed, |blob| is_blob_of_source(blob, source))
    }

    fn resolve_datum(&self, key: OperandKey<'_>) -> Option<(EntityKind, Vec<DatumSlot<'a>>, bool)> {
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
            self.resolve(key, ExpectedKind::Face)
                .map(in_any_brep)
                .or_else(|| self.datum_faces(key)),
            self.resolve(key, ExpectedKind::Edge).map(in_any_brep),
            self.resolve(key, ExpectedKind::Body).map(in_any_brep),
            vertex.map(in_any_brep),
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

    fn datum_faces(&self, key: OperandKey<'_>) -> Option<(EntityKind, Vec<DatumSlot<'a>>, bool)> {
        let faces = self.datum_face_candidates.get(&key)?.as_ref()?;
        Some((EntityKind::Face, faces.clone(), true))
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
            ExpectedKind::FaceOrBodyFaces => {
                if let Some(found) = self.resolve(key, ExpectedKind::Face) {
                    return Some(found);
                }
                if let Some(Some(BodyRecipeSlots {
                    body: Some(_),
                    body_faces,
                    ..
                })) = self.bodies.get(&key)
                {
                    return (!body_faces.is_empty() && !self.disputed_bodies.contains(&key))
                        .then(|| (EntityKind::Face, body_faces.to_vec(), false));
                }
                None
            }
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
                if let Some(Some(BodyRecipeSlots { body, face, .. })) = self.bodies.get(&key) {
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

impl From<&Position> for PosKey {
    fn from(position: &Position) -> Self {
        Self::of(position)
    }
}

const PAGE_WORDS: usize = 64;
const PAGE_BITS: usize = PAGE_WORDS * 64;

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

    fn page_location(idx: usize) -> Option<(usize, usize, u64)> {
        let page_idx = idx.checked_div(PAGE_BITS)?;
        let in_page = idx.checked_rem(PAGE_BITS)?;
        let word_idx = in_page.checked_div(64_usize)?;
        let shift = u32::try_from(in_page.checked_rem(64_usize)?).ok()?;
        let bit = 1_u64.checked_shl(shift)?;
        Some((page_idx, word_idx, bit))
    }

    fn contains(&self, idx: usize) -> bool {
        let Some((page_idx, word_idx, bit)) = Self::page_location(idx) else {
            return false;
        };
        self.pages
            .get(page_idx)
            .and_then(Option::as_ref)
            .is_some_and(|page| page[word_idx] & bit != 0)
    }

    fn insert(&mut self, idx: usize) -> bool {
        let Some((page_idx, word_idx, bit)) = Self::page_location(idx) else {
            return false;
        };
        if self
            .pages
            .get(page_idx)
            .and_then(Option::as_ref)
            .is_some_and(|page| page[word_idx] & bit != 0)
        {
            return false;
        }
        let (Some(needed_pages), Some(next_len)) =
            (page_idx.checked_add(1_usize), self.len.checked_add(1_usize))
        else {
            return false;
        };
        if page_idx >= self.pages.len() {
            self.pages.resize(needed_pages, None);
        }
        if let Some(page) = &mut self.pages[page_idx] {
            Arc::make_mut(page)[word_idx] |= bit;
        } else {
            let mut words = [0_u64; PAGE_WORDS];
            words[word_idx] = bit;
            self.pages[page_idx] = Some(Arc::new(words));
        }
        self.len = next_len;
        true
    }

    fn remove(&mut self, idx: usize) -> bool {
        let Some((page_idx, word_idx, bit)) = Self::page_location(idx) else {
            return false;
        };
        let Some(Some(page)) = self.pages.get_mut(page_idx) else {
            return false;
        };
        if page[word_idx] & bit == 0 {
            return false;
        }
        let Some(next_len) = self.len.checked_sub(1_usize) else {
            return false;
        };
        let words = Arc::make_mut(page);
        words[word_idx] &= !bit;
        self.len = next_len;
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
                    let Some(added) = src_page.iter().try_fold(0_usize, |acc, word| {
                        acc.checked_add(usize::try_from(word.count_ones()).ok()?)
                    }) else {
                        continue;
                    };
                    let Some(next_len) = self.len.checked_add(added) else {
                        continue;
                    };
                    self.len = next_len;
                    *dst = Some(Arc::clone(src_page));
                }
                Some(dst_page) => {
                    if Arc::ptr_eq(dst_page, src_page) {
                        continue;
                    }
                    let Some(added) = dst_page.iter().zip(src_page.iter()).try_fold(
                        0_usize,
                        |acc, (&dw, &sw)| {
                            acc.checked_add(usize::try_from((!dw & sw).count_ones()).ok()?)
                        },
                    ) else {
                        continue;
                    };
                    if added > 0 {
                        let Some(next_len) = self.len.checked_add(added) else {
                            continue;
                        };
                        let words = Arc::make_mut(dst_page);
                        for (dw, &sw) in words.iter_mut().zip(src_page.iter()) {
                            *dw |= sw;
                        }
                        self.len = next_len;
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
        if let Some(slot) = entity_slot(id) {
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

struct ScopeStates<'a> {
    pool: EntityPool,
    topo: TopoIndex<'a>,
    owned_features: FastSet<FeatureId>,
    entering: FastMap<FeatureId, PosKey>,
    rollbacks: FastMap<ContainerId, Option<PosKey>>,
    order: super::read::FeatureOrder,
    configurations: Vec<Option<ConfigurationId>>,
    active_configuration: Option<ConfigurationId>,
    stateless: FastSet<(FeatureId, usize)>,
    extents: FastMap<PosKey, LiveState>,
    current_union: Option<LiveState>,
    evaluations: FastMap<(PosKey, Option<ConfigurationId>), Vec<LiveState>>,
}

fn stores_no_state(
    scopes: &[cadmpeg_ir::design::scope::DesignScope],
    evaluations: &[cadmpeg_ir::design::evaluation::Evaluation],
    definition: &ProductDefinitionId,
) -> bool {
    scopes
        .iter()
        .find(|scope| &scope.definition == definition)
        .is_none_or(|scope| scope.current.is_empty() && scope.unproduced.is_empty())
        && !evaluations
            .iter()
            .any(|evaluation| &evaluation.scope == definition && evaluation.content.is_some())
}

fn is_unscoped_native(pick: &Picked) -> bool {
    pick.resolved.is_none()
        && pick.context.is_none()
        && pick.target == (PickTarget::Native { within: None })
}

fn unstored_loft_section(at: &str) -> (F3dLossCode, String) {
    (
        F3dLossCode::FeatureLoftSectionUnresolved,
        format!(
            "its {at} section keeps its native references because the document does not store the input state of the feature"
        ),
    )
}

fn charge_loft_sections_without_states<'a>(
    features: impl Iterator<Item = &'a cadmpeg_ir::design::feature::Feature>,
    losses: &mut Vec<LossNote>,
) {
    for feature in features {
        let FeatureOperation::Loft(loft) = &feature.definition.operation else {
            continue;
        };
        for (list, sections) in [("sections", &loft.sections), ("cross", &loft.cross)] {
            for (index, section) in sections.iter().enumerate() {
                let (field, profile) = match &section.form {
                    SectionForm::Profile(profile) => ("form", profile),
                    SectionForm::Placed { profile, .. } => ("form.profile", profile),
                };
                let native = matches!(
                    &profile.picks,
                    Picks::Named(members) if members.as_slice().iter().any(is_unscoped_native)
                );
                if native && matches!(profile.at, Anchor::Input) {
                    let (code, reason) = unstored_loft_section(&format!("{list}.{index}.{field}"));
                    losses.push(
                        code.note(format!("feature {}: {reason}.", feature.id))
                            .with_entity(feature.id.as_str()),
                    );
                }
            }
        }
    }
}

struct ScopeMeta {
    owned_features: FastSet<FeatureId>,
    entering: FastMap<FeatureId, PosKey>,
    rollbacks: FastMap<ContainerId, Option<PosKey>>,
    order: super::read::FeatureOrder,
    configurations: Vec<Option<ConfigurationId>>,
    active_configuration: Option<ConfigurationId>,
    stateless: FastSet<(FeatureId, usize)>,
}

impl ScopeMeta {
    fn collect(ir: &CadIr, scope_def: &ProductDefinitionId) -> Option<Self> {
        let scope = ir
            .design
            .scopes
            .iter()
            .find(|scope| &scope.definition == scope_def)?;

        let mut containers_by_id: FastMap<&ContainerId, &Container> = FastMap::default();
        for container in &ir.design.containers {
            containers_by_id.entry(container.id()).or_insert(container);
        }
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
                    if rollback.is_some() {
                        let at = container.rollback_position().as_ref().map(PosKey::of);
                        rollbacks.insert(id.clone(), at);
                    }
                    let mut before = PosKey::Start(id.clone());
                    for member in members {
                        match member {
                            Member::Feature(fid) => {
                                owned_features.insert(fid.clone());
                                entering.entry(fid.clone()).or_insert(before);
                                before = PosKey::AfterFeature(fid.clone());
                            }
                            Member::Container(child) => stack.push(child),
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

        let mut stateless = FastSet::default();
        for fid in &owned_features {
            for (cidx, config) in scope_configs.iter().enumerate() {
                if ir.is_stateless(fid, config.as_ref()) == Ok(true) {
                    stateless.insert((fid.clone(), cidx));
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
        base: &'a BaseGeometry<'_>,
        scopes: &[cadmpeg_ir::design::scope::DesignScope],
        evals: &'a [cadmpeg_ir::design::evaluation::Evaluation],
        scope_def: &ProductDefinitionId,
        meta: ScopeMeta,
        limits: &ResourceLimits,
    ) -> Option<Self> {
        Self::build_with_workers(
            base,
            scopes,
            evals,
            scope_def,
            meta,
            limits,
            cadmpeg_core::parallelism(),
        )
    }

    fn build_with_workers(
        base: &'a BaseGeometry<'_>,
        scopes: &[cadmpeg_ir::design::scope::DesignScope],
        evals: &'a [cadmpeg_ir::design::evaluation::Evaluation],
        scope_def: &ProductDefinitionId,
        meta: ScopeMeta,
        limits: &ResourceLimits,
        workers: usize,
    ) -> Option<Self> {
        if stores_no_state(scopes, evals, scope_def) {
            return None;
        }
        let scope = scopes.iter().find(|scope| &scope.definition == scope_def)?;
        let scope_evals: Vec<&'a cadmpeg_ir::design::evaluation::Evaluation> = evals
            .iter()
            .filter(|eval| &eval.scope == scope_def && eval.content.is_some())
            .collect();

        let mut pool = EntityPool::default();
        let mut topo = TopoIndex::new(&base.layer);
        let reach = &base.reach;
        let mut extents = FastMap::default();
        let mut current_union = LiveState::default();
        let mut has_current = false;
        // Of two current states at one position, a pick reads neither.
        let mut twice = Vec::new();
        for state in &scope.current {
            let live = reach.extent(&state.bodies, &mut pool);
            merge_live(&mut current_union, &live);
            has_current = true;
            if extents.insert(PosKey::of(&state.at), live).is_some() {
                twice.push(PosKey::of(&state.at));
            }
        }
        for at in &twice {
            extents.remove(at);
        }
        if !scope.unproduced.is_empty() {
            let live = reach.extent(&scope.unproduced, &mut pool);
            merge_live(&mut current_union, &live);
            has_current = true;
        }

        let eval_workers = if scope_evals.len() >= 32 {
            workers.max(1)
        } else {
            1
        };
        if eval_workers > 1 {
            let chunk_len = partition_size(scope_evals.len(), eval_workers);
            let chunks: Vec<&[&'a cadmpeg_ir::design::evaluation::Evaluation]> =
                scope_evals.chunks(chunk_len).collect();
            let overlays = Schedule::at_once(eval_workers).map_owned(chunks, |chunk| {
                let mut layer = TopoLayer::default();
                for eval in chunk {
                    if let Some(content) = &eval.content {
                        layer.record(&content.delta.records);
                    }
                }
                layer
            });
            for layer in overlays {
                topo.changed.merge(layer);
            }
        } else {
            for eval in &scope_evals {
                if let Some(content) = &eval.content {
                    topo.changed.record(&content.delta.records);
                }
            }
        }

        topo.stored.push(base.geometry);
        let contents = scope_evals.iter().filter_map(|eval| eval.content.as_ref());
        topo.stored
            .extend(contents.map(|content| &content.delta.records));

        let mut chains = cadmpeg_ir::queries::state_view::StateChains::new(
            scope_evals.iter().copied(),
            scope
                .current
                .iter()
                .map(|state| (&scope.definition, &state.at, &state.at)),
        );
        let starts = scope_evals
            .iter()
            .enumerate()
            .filter_map(|(idx, eval)| matches!(eval.of, Evaluated::State(_)).then_some(idx));
        let order = chains.bottom_up(starts, limits);
        let mut remaining_uses = vec![0_usize; scope_evals.len()];
        for &(_, base, _) in &order {
            if let Some(p) = base {
                remaining_uses[p] = remaining_uses[p].checked_add(1_usize)?;
            }
        }
        let mut resolved_evals: Vec<Option<LiveState>> = vec![None; scope_evals.len()];
        for (idx, base, root) in order {
            let Some(content) = &scope_evals[idx].content else {
                continue;
            };
            let base_state = match base {
                Some(bidx) => {
                    remaining_uses[bidx] = remaining_uses[bidx].checked_sub(1_usize)?;
                    let want_output = matches!(scope_evals[bidx].of, Evaluated::State(_));
                    if remaining_uses[bidx] == 0 && !want_output {
                        resolved_evals[bidx].take()
                    } else {
                        resolved_evals[bidx].clone()
                    }
                }
                None => match root {
                    Some(at) => extents.get(&PosKey::of(at)).cloned(),
                    None => Some(LiveState::default()),
                },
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

    fn of_feature<'s>(&'s self, feature: &'s FeatureId) -> FeatureStates<'s, 'a> {
        FeatureStates {
            states: self,
            feature,
        }
    }

    fn slot_matching_indices<'s>(
        &'s self,
        prefix: &'s str,
        brep_source: Option<&'s str>,
        kind: EntityKind,
        slot: i64,
    ) -> impl Iterator<Item = usize> + 's {
        self.pool
            .slot_candidates(kind, slot)
            .into_iter()
            .flatten()
            .copied()
            .filter(move |&idx| {
                entity_matches_slot(self.pool.entity_str(kind, idx), prefix, brep_source, slot)
            })
    }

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
        self.slot_matching_indices(prefix, brep_source, kind, slot)
            .filter(|&idx| stored.iter().any(|state| state.set(kind).contains(idx)))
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
        let matching: Vec<usize> = self
            .slot_matching_indices(prefix, brep_source, kind, slot)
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

    fn match_slot(
        &self,
        stored: &[&LiveState],
        prefix: &str,
        brep_source: Option<&str>,
        kind: EntityKind,
        slot: i64,
    ) -> Option<EntityRef> {
        let (&first, rest) = stored.split_first()?;
        let first_set = first.set(kind);
        let mut matched = self
            .slot_matching_indices(prefix, brep_source, kind, slot)
            .filter(|&idx| first_set.contains(idx));
        let only = matched.next()?;
        if matched.next().is_some() {
            return None;
        }
        if !rest.iter().all(|state| state.set(kind).contains(only)) {
            return None;
        }
        Some(self.pool.entity_ref(kind, only))
    }

    fn slot_candidates(
        &self,
        stored: &[&LiveState],
        prefix: &str,
        brep_source: Option<&str>,
        kind: EntityKind,
        slot: i64,
    ) -> Vec<EntityRef> {
        let Some((&first, rest)) = stored.split_first() else {
            return Vec::new();
        };
        let first_set = first.set(kind);
        let mut out = self
            .slot_matching_indices(prefix, brep_source, kind, slot)
            .filter(|&idx| {
                first_set.contains(idx) && rest.iter().all(|state| state.set(kind).contains(idx))
            })
            .map(|idx| self.pool.entity_ref(kind, idx))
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
        self.slot_matching_indices(prefix, brep_source, EntityKind::Edge, slot)
            .any(|idx| !stored.iter().any(|state| state.edges.contains(idx)))
    }
}

fn unread_edge_recipe(operand: &DesignEdgeOperand) -> String {
    if operand.recipe_structure.is_none() {
        return "the decoder reads no endpoint clauses from the program of its edge recipe"
            .to_owned();
    }
    let names_edge = operand.recipe_program.first() == Some(&0);
    let absent = operand
        .recipe_reference_contexts
        .iter()
        .filter(|context| context.preceding_faces.is_empty())
        .map(|context| context.reference_ordinal)
        .filter(|ordinal| !names_edge || *ordinal != 0)
        .collect::<Vec<_>>();
    if absent.is_empty() {
        "its edge recipe binds no single edge of the state before the feature".to_owned()
    } else {
        format!(
            "operands {absent:?} of its edge recipe name no face of the state before the feature"
        )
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
                None => 0_usize,
            };
            let mut total = together;
            for term in terms.iter_mut().chain(excluded.iter_mut()) {
                if let Some(next) = total.checked_add(clear_members(&mut term.seeds)) {
                    total = next;
                }
            }
            total
        }
    }
}

fn clear_members<O: MemberOrder>(members: &mut Members<Picked, O>) -> usize {
    let mut picks = members.as_slice().to_vec();
    let mut cleared = 0_usize;
    let mut changed = false;
    for pick in picks.iter_mut().filter(|pick| pick.context.is_none()) {
        if pick.resolved.take().is_some() {
            if let Some(next) = cleared.checked_add(1_usize) {
                cleared = next;
            }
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

struct FeatureStates<'s, 'a> {
    states: &'s ScopeStates<'a>,
    feature: &'s FeatureId,
}

impl<'s> AnchoredStates<'_> for FeatureStates<'s, '_> {
    type Position = PosKey;
    type Configuration = usize;
    type State = &'s LiveState;

    fn entering(&self) -> Option<PosKey> {
        self.states.entering.get(self.feature).cloned()
    }

    fn rollback_position(&self, position: PosKey) -> Option<PosKey> {
        let PosKey::AfterContainer(id) = &position else {
            return Some(position);
        };
        match self.states.rollbacks.get(id) {
            Some(at) => at.clone(),
            None => Some(position),
        }
    }

    fn before_stateless(&self, position: &PosKey, configuration: usize) -> Option<PosKey> {
        let PosKey::AfterFeature(id) = position else {
            return None;
        };
        self.states.stateless.get(&(id.clone(), configuration))?;
        self.states.entering.get(id).cloned()
    }

    fn configurations(&self) -> impl Iterator<Item = usize> {
        0..self.states.configurations.len()
    }

    fn is_active(&self, configuration: usize) -> bool {
        self.states.configurations[configuration] == self.states.active_configuration
    }

    fn has_current_geometry(&self) -> bool {
        self.states.current_union.is_some()
    }

    fn current_geometry(&self) -> Option<&'s LiveState> {
        self.states.current_union.as_ref()
    }

    fn current_at(&self, position: &PosKey) -> Option<&'s LiveState> {
        self.states.extents.get(position)
    }

    fn current_states(&self) -> impl Iterator<Item = (PosKey, &'s LiveState)> {
        self.states
            .extents
            .iter()
            .map(|(at, state)| (at.clone(), state))
    }

    fn evaluations(
        &self,
        position: &PosKey,
        configuration: usize,
    ) -> impl Iterator<Item = &'s LiveState> {
        let configuration = self.states.configurations[configuration].clone();
        self.states
            .evaluations
            .get(&(position.clone(), configuration))
            .into_iter()
            .flatten()
    }
}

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
    brep_source.is_none_or(|expected| {
        source == expected || cadmpeg_core::text::percent_decodes_to(expected, source)
    })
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum OffsetParentState {
    Unchanged,
    Resolved,
}

/// What the members of a selection take from the document.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Resolving {
    /// The entities of the states at the anchor. `asm_slot_direct` reads the
    /// native integer of a pick as the slot of its face.
    Entities { asm_slot_direct: bool },
    /// The features that create the bodies. The anchor names a state that the
    /// document does not store, so the picks state no entity.
    CreatorsAlone,
}

/// What the picks of the present selection place.
#[derive(Clone, Copy, PartialEq, Eq)]
enum DatumPicks {
    Other,
    Element,
    DecalTarget,
}

/// The witness plane of `parent`, which stands relative to `input` as the
/// result stands relative to `own`.
fn own_parent(parent: &Picked, input: &PlaneValue, own: &PlaneValue) -> Option<Witness> {
    let Some(InlineSurface::Plane(surface)) = &parent.witness.as_ref()?.surface else {
        return None;
    };
    let distance = input
        .origin
        .get()
        .vector_from(surface.origin().get())
        .dot(*input.normal.as_raw());
    super::datum::offset_parent_witness(own, distance)
}

struct FeatureWalker<'a, 'b> {
    states: &'a ScopeStates<'b>,
    slots: &'a OperandSlots<'a>,
    tails: &'a TailBodies<'a>,
    identities: Option<&'a body_identity::Bodies>,
    identity_creators: &'a body_identity::Creators,
    copy_sources: Option<&'a BTreeMap<u64, BodyId>>,
    consumed_slots: &'a consumed_slots::ConsumedSlots<'b>,
    assumed_consumed: std::cell::RefCell<BTreeSet<i64>>,
    assumed_working: std::cell::RefCell<BTreeSet<i64>>,
    assumed_identity: std::cell::Cell<bool>,
    assumed_tail: std::cell::Cell<bool>,
    assumed_body: std::cell::Cell<bool>,
    assumed_node: std::cell::Cell<bool>,
    assumed_chain: std::cell::Cell<bool>,
    target_bodies: Vec<EntityRef>,
    prefix: &'a str,
    brep_source: Option<&'a str>,
    feature: &'a FeatureId,
    stream: &'a str,
    scope_record_index: u32,
    asm_move_face_slots: bool,
    is_datum: bool,
    datum_picks: DatumPicks,
    /// The direction of the solved axis that the face of the input is normal
    /// to.
    datum_face_normal: Option<UnitVector3>,
    assumed_datum: std::cell::Cell<bool>,
    assumed_datum_face: std::cell::Cell<bool>,
    assumed_target_names: std::cell::Cell<bool>,
    assumed_datum_input: std::cell::Cell<bool>,
    ranked_datum_input: std::cell::Cell<bool>,
    assumed_decal_target: std::cell::Cell<bool>,
    ranked_decal_target: std::cell::Cell<bool>,
    offset_parent: OffsetParentState,
    /// The plane of a `WorkPlane` in the component of its inputs, where that
    /// is another component.
    input_plane: Option<&'a PlaneValue>,
    linear_tolerance: f64,
    angular_tolerance: f64,
    parameters: &'a HashMap<&'a ParameterId, f64>,
    changed: bool,
    unstored: usize,
    absent_operands: std::cell::RefCell<BTreeSet<i64>>,
    marks: &'a mut Vec<Mark>,
    proven_roles: &'a mut BTreeSet<FeatureId>,
    given_up: &'a mut Vec<GivenUp>,
    unresolved: Vec<(F3dLossCode, String, String)>,
    loft_losses: Vec<(F3dLossCode, String)>,
    unbound_tools: std::cell::RefCell<BTreeMap<u32, &'static str>>,
}

impl FeatureWalker<'_, '_> {
    /// Whether `pick` selects in another component by a context that replaces the
    /// readings of its record. An input of a datum states the component that
    /// those readings give.
    fn is_elsewhere(&self, pick: &Picked) -> bool {
        pick.context.is_some() && !self.is_datum
    }

    fn datum_element(&self) -> bool {
        self.datum_picks == DatumPicks::Element
    }

    fn unresolved_picks<O: MemberOrder>(
        &mut self,
        code: F3dLossCode,
        role: &str,
        expected: ExpectedKind,
        selection: &Selection<O>,
    ) {
        let stored = self.states.of_feature(self.feature).anchored(&selection.at);
        let mut seen = FastSet::default();
        let record_pick = |pick: &Picked,
                           seen: &mut FastSet<u32>,
                           out: &mut Vec<(F3dLossCode, String, String)>| {
            if pick.resolved.is_some()
                || self.is_elsewhere(pick)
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
                role.to_owned(),
                format!("its {role} pick {record} keeps its native identity: {reason}"),
            ));
        };
        let mut out: Vec<(F3dLossCode, String, String)> = Vec::new();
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
                let unbound = resolved
                    .iter()
                    .flat_map(Members::as_slice)
                    .filter(|pick| {
                        (pick.native.is_none() || held_entity(pick).is_some())
                            && pick.resolved.is_none()
                            && pick.context.is_none()
                            && pick.target == (PickTarget::Native { within: None })
                    })
                    .count();
                if terms.is_empty() && unbound > 0 {
                    out.push((
                        code,
                        role.to_owned(),
                        format!("{unbound} of the picks that its {role} group selects together name no entity of the state before the feature"),
                    ));
                }
            }
        }
        self.unresolved.extend(out);
    }

    fn withdraw_absent_face_witnesses<O: MemberOrder>(
        &mut self,
        role: &str,
        selection: &mut Selection<O>,
    ) {
        let stored = self.states.of_feature(self.feature).anchored(&selection.at);
        let selected = match &mut selection.picks {
            Picks::Named(members) => vec![members],
            Picks::Rule {
                terms,
                resolved: None,
                ..
            } => terms.iter_mut().map(|term| &mut term.seeds).collect(),
            _ => return,
        };
        if stored.is_empty() {
            return;
        }
        let withdrawn = |pick: &Picked| {
            pick.witness.is_some()
                && pick.resolved.is_none()
                && pick.context.is_none()
                && pick.target == (PickTarget::Native { within: None })
                && self.names_absent_faces(&stored, pick)
        };
        let mut charged = Vec::new();
        for members in selected {
            let mut picks = members.as_slice().to_vec();
            let mut records = Vec::new();
            for pick in &mut picks {
                if withdrawn(pick) {
                    pick.witness = None;
                    records.extend(integer_native_record(pick));
                }
            }
            if records.is_empty() {
                continue;
            }
            if let Ok(rebuilt) = Members::new(picks) {
                *members = rebuilt;
                charged.append(&mut records);
            }
        }
        self.unresolved.extend(charged.into_iter().map(|record| {
            (
                F3dLossCode::FeatureExtrudeLimitFaceUnresolved,
                role.to_owned(),
                format!("its {role} pick {record} states no witness geometry: its face is outside the input state and lacks a name of its recipe"),
            )
        }));
    }

    fn names_absent_faces(&self, stored: &[&LiveState], pick: &Picked) -> bool {
        let Some(record) = integer_native_record(pick) else {
            return false;
        };
        let key = (self.stream, self.scope_record_index, record);
        self.slots.partly_named_faces.contains(&key)
            && self
                .slots
                .resolve(key, ExpectedKind::FaceOrBody)
                .is_some_and(|(kind, slots, _)| {
                    kind == EntityKind::Face
                        && !slots.is_empty()
                        && slots.iter().all(|slot| {
                            self.states.slot_entities(
                                stored,
                                self.prefix,
                                self.brep_source,
                                kind,
                                *slot,
                            ) == 0
                        })
                })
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
        if let Some((kind, named, _)) = self
            .slots
            .resolve(key, expected)
            .map(in_any_brep)
            .or_else(|| self.slots.datum_faces(key))
        {
            let source = self.slots.source(key, kind).or(self.brep_source);
            let slots = named.iter().map(|&(slot, _)| slot).collect::<Vec<_>>();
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
            for (slot, brep) in named {
                let count =
                    self.states
                        .slot_entities(stored, self.prefix, source.or(brep), kind, slot);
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
            None => match self.slots.edge_operands.get(&key) {
                Some(Some(operand)) => unread_edge_recipe(operand),
                _ => "its native record has no decoded operand-slot binding".to_owned(),
            },
        }
    }

    fn resolve_pick_entity(
        &self,
        stored: &[&LiveState],
        pick: &Picked,
        expected: ExpectedKind,
        asm_slot_direct: bool,
    ) -> Option<(Vec<EntityRef>, Exactness)> {
        if let Some(tool) = self.stored_tool(pick, expected, asm_slot_direct) {
            return self.resolve_stored_tool(stored, tool);
        }
        if let Some(found) = self
            .datum_element()
            .then(|| self.resolve_datum_input(stored, pick, false))
            .flatten()
        {
            return Some(found);
        }
        if let Some(found) = self.resolve_pick_entity_slots(stored, pick, expected, asm_slot_direct)
        {
            return Some(found);
        }
        if self.datum_element() {
            return self.resolve_datum_input(stored, pick, true);
        }
        if self.datum_picks == DatumPicks::DecalTarget {
            return self
                .resolve_datum_input(stored, pick, false)
                .or_else(|| self.resolve_datum_input(stored, pick, true));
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
        self.absent_operands.borrow_mut().remove(&value);
        Some((vec![EntityRef::Body(body)], Exactness::Inferred))
    }

    fn resolve_datum_input(
        &self,
        stored: &[&LiveState],
        pick: &Picked,
        ranked: bool,
    ) -> Option<(Vec<EntityRef>, Exactness)> {
        if pick.resolved.is_some()
            || self.is_elsewhere(pick)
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
        let reading = match (self.datum_picks == DatumPicks::DecalTarget, ranked) {
            (true, true) => &self.ranked_decal_target,
            (true, false) => &self.assumed_decal_target,
            (false, true) => &self.ranked_datum_input,
            (false, false) => &self.assumed_datum_input,
        };
        reading.set(true);
        Some((vec![entity], Exactness::Inferred))
    }

    fn note_datum_inputs(&self, losses: &mut Vec<LossNote>) {
        for (read, code, reading) in [
            (
                &self.assumed_datum_input,
                F3dLossCode::FeatureDatumRecipeAssumed,
                "a datum input is assumed to select the one entity of the input state that carries the names of its topology recipe and agrees with the stored geometry of the datum",
            ),
            (
                &self.assumed_decal_target,
                F3dLossCode::FeatureDecalTargetAssumed,
                "a target of the Decal is assumed to select the one face of the input state that carries the names of its recipe, whose plane or cylinder passes through the centre of the placement, and whose outward normal there is the normal of the placement; a centre inside a cylinder by up to 0.01 of the radius is assumed to lie on a chord of the display mesh",
            ),
            (
                &self.ranked_decal_target,
                F3dLossCode::FeatureDecalTargetAssumed,
                "the names of the recipe of a Decal target and the placement together do not give exactly one face of the input state; where several faces with the names have a plane or a cylinder through the centre of the placement, with a centre up to 0.01 of the radius inside a cylinder on a chord of the display mesh, and the normal of the placement, the target is assumed to select the one whose neighbours carry the most names of the recipe; where no face has, it is assumed to select the face that the names alone select, without the planes and cylinders that the placement of a Decal with one target contradicts, and of several the one with the most such neighbours",
            ),
            (
                &self.ranked_datum_input,
                F3dLossCode::FeatureDatumRecipeAssumed,
                "several entities of the input state carry the names of the topology recipe of a datum input and agree with the stored geometry of the datum or cannot be compared with it; the input is assumed to select the one that agrees and whose neighbours carry the most names of the recipe",
            ),
        ] {
            if read.get() {
                losses.push(code.note(format!("feature {}: {reading}", self.feature)).with_entity(self.feature.as_str()));
            }
        }
    }

    /// The face of the input state that a limit or a profile member in another
    /// component selects.
    fn component_face(
        &self,
        stored: &[&LiveState],
        &(source, face): &(&str, &DesignInputEntity),
    ) -> Option<(Vec<EntityRef>, Exactness)> {
        let face = self.states.match_slot(
            stored,
            self.prefix,
            Some(source),
            EntityKind::Face,
            face.slot,
        )?;
        (entity_brep_source(face.id()) == Some(source)).then(|| (vec![face], Exactness::Inferred))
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
        // The recipe of an operand with several browser nodes names the last of
        // its bodies only.
        let names_several = tail_key.is_some_and(|key| self.tails.several.contains(&key));
        let owned = matches!(pick.target, PickTarget::Native { .. });
        if pick.resolved.is_some()
            || !(pick.target == (PickTarget::Native { within: None })
                || ((tail.is_some() || multi_tail.is_some()) && owned))
        {
            return None;
        }
        // Without the witness of the limit, the design does not hold its
        // occurrence. The operand can then keep a face of its own component.
        let limit = u32::try_from(value)
            .ok()
            .filter(|_| !asm_slot_direct)
            .and_then(|record| {
                let key = (self.stream, self.scope_record_index, record);
                self.slots.component_faces.get(&key)
            })
            .filter(|(_, face)| {
                pick.witness
                    .as_ref()
                    .is_some_and(|held| *held == face.witness || *held == face.outward_witness())
            });
        let component_body = tail_key
            .filter(|_| !names_several)
            .and_then(|key| self.slots.component_bodies.get(&key).copied().flatten());
        if self.is_elsewhere(pick) && component_body.is_none() {
            return self.component_face(stored, limit?);
        }
        let slot_resolution = if asm_slot_direct {
            Some((EntityKind::Face, vec![(value, None)], false))
        } else {
            u32::try_from(value).ok().and_then(|record| {
                let key = (self.stream, self.scope_record_index, record);
                if self.datum_element() {
                    self.slots.resolve_datum(key)
                } else {
                    self.slots.resolve(key, expected).map(in_any_brep)
                }
            })
        }
        .filter(|(kind, ..)| !names_several || *kind != EntityKind::Body);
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
        if let Some(limit) = limit {
            return self.component_face(stored, limit);
        }
        if slot_resolution.is_none() {
            if let Some(component) = component_body {
                let source = component.brep_source.as_str();
                let body = self
                    .states
                    .match_slot(
                        stored,
                        self.prefix,
                        Some(source),
                        EntityKind::Body,
                        component.slot,
                    )
                    .filter(|body| entity_brep_source(body.id()) == Some(source))?;
                if component.named_by_node {
                    self.assumed_node.set(true);
                    return Some((vec![body], Exactness::Inferred));
                }
                if component.named_by_chain {
                    self.assumed_chain.set(true);
                    return Some((vec![body], Exactness::Inferred));
                }
                return Some((vec![body], Exactness::Derived));
            }
        }
        let (kind, slots, inferred) = slot_resolution?;
        let own_source = u32::try_from(value)
            .ok()
            .filter(|_| !asm_slot_direct)
            .and_then(|record| {
                self.slots
                    .source((self.stream, self.scope_record_index, record), kind)
            });
        let source = own_source.or(self.brep_source);
        let datum_candidates = self.datum_element()
            && u32::try_from(value).ok().is_some_and(|record| {
                self.slots.datum_face_candidates.contains_key(&(
                    self.stream,
                    self.scope_record_index,
                    record,
                ))
            });
        if self.datum_element() && !datum_candidates && slots.len() != 1 {
            return None;
        }
        let several = slots.len() > 1;
        let mut resolved = Vec::with_capacity(slots.len());
        let mut assumed_consumed = Vec::new();
        let mut assumed_working = Vec::new();
        for (slot, brep) in slots {
            let source = source.or(brep);
            if several && !self.datum_element() {
                match self.consumed_slots.holds(
                    self.states,
                    stored,
                    (self.prefix, source),
                    (kind, slot),
                ) {
                    Some(OmittedBody::Consumed) => continue,
                    Some(OmittedBody::AssumedConsumed) => {
                        assumed_consumed.push(slot);
                        continue;
                    }
                    Some(OmittedBody::AssumedWorking) => {
                        assumed_working.push(slot);
                        continue;
                    }
                    None => {}
                }
            }
            if self.datum_element() {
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
                .match_slot(stored, self.prefix, source, kind, slot)
                .filter(|entity| {
                    kind == EntityKind::Edge
                        || own_source.is_none_or(|source| {
                            self.slots
                                .in_source(entity.id(), source, self.brep_source.is_none())
                        })
                });
            let Some(entity) = entity else {
                if kind != EntityKind::Edge && own_source.is_some() && !stored.is_empty() {
                    self.absent_operands.borrow_mut().insert(value);
                }
                return None;
            };
            if !resolved.contains(&entity) {
                resolved.push(entity);
            }
        }
        if resolved.is_empty() || (self.datum_element() && resolved.len() != 1) {
            return None;
        }
        if self.turns_from_datum(&resolved) {
            return None;
        }
        if self.datum_element() {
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
        let names_target = !asm_slot_direct
            && kind == EntityKind::Face
            && u32::try_from(value).ok().is_some_and(|record| {
                let key = (self.stream, self.scope_record_index, record);
                self.slots.rolled_back_targets.contains(&key)
            });
        if names_target {
            self.assumed_target_names.set(true);
        }
        let body_confirmed = tail.zip(tail_key).is_some_and(|(tail, key)| {
            historical_brep_source(&tail.history) == source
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
        let exactness = if inferred
            || body_assumed
            || self.datum_element()
            || !assumed_consumed.is_empty()
            || !assumed_working.is_empty()
        {
            Exactness::Inferred
        } else {
            Exactness::Derived
        };
        self.assumed_consumed.borrow_mut().extend(assumed_consumed);
        self.assumed_working.borrow_mut().extend(assumed_working);
        Some((resolved, exactness))
    }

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
        let source = historical_brep_source(&tail.history);
        let after = tail.after.as_ref().map(|feature| {
            self.states
                .of_feature(self.feature)
                .anchored(&Anchor::Pinned(Position::After(Member::Feature(
                    feature.clone(),
                ))))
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
        resolving: Resolving,
    ) {
        let asm_slot_direct = resolving
            == Resolving::Entities {
                asm_slot_direct: true,
            };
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
            if let Some((entities, exactness)) = (resolving != Resolving::CreatorsAlone)
                .then(|| self.resolve_pick_entity(stored, pick, expected, asm_slot_direct))
                .flatten()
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
            || self.is_elsewhere(pick)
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
                        self.states.slot_candidates(
                            stored,
                            self.prefix,
                            self.brep_source,
                            EntityKind::Edge,
                            slot,
                        )
                    })
                    .collect::<Vec<_>>();
                candidates.sort();
                candidates.dedup();
                if candidates.len() >= 2 {
                    candidates.truncate(16);
                    return Some(PickResolution::Unresolved(UnresolvedPick {
                        candidates: Some(candidates),
                        ..UnresolvedPick::new(UnresolvedPickReason::MultipleCandidates)
                    }));
                }
            }
        }
        if let Some((kind, unresolved)) = self.slots.member_unresolved.get(&key) {
            let mut candidates = Vec::new();
            for &slot in &unresolved.candidate_slots {
                if let Some(entity) =
                    self.states
                        .match_slot(stored, self.prefix, self.brep_source, *kind, slot)
                {
                    if !candidates.contains(&entity) {
                        candidates.push(entity);
                    }
                }
            }
            return Some(PickResolution::Unresolved(UnresolvedPick {
                candidates: (!candidates.is_empty()).then_some(candidates),
                ..UnresolvedPick::new(unresolved_reason(unresolved.reason))
            }));
        }
        let (kind, slots, _) = self.slots.resolve(key, expected)?;
        if stored.is_empty() {
            return None;
        }
        let source = self.slots.source(key, kind).or(self.brep_source);
        let candidates = self
            .states
            .slot_candidates(stored, self.prefix, source, kind, slots[0]);
        if candidates.len() > 1 {
            return Some(PickResolution::Unresolved(UnresolvedPick {
                candidates: Some(candidates),
                ..UnresolvedPick::new(UnresolvedPickReason::MultipleCandidates)
            }));
        }
        let in_other_state = if kind == EntityKind::Edge {
            self.states
                .edge_slot_in_other_state(stored, self.prefix, source, slots[0])
        } else {
            self.states
                .slot_in_other_state(stored, self.prefix, source, kind, slots[0])
        };
        if candidates.is_empty() && in_other_state {
            return Some(PickResolution::Unresolved(UnresolvedPick::new(
                UnresolvedPickReason::DifferentEvaluation,
            )));
        }
        Some(PickResolution::Unresolved(UnresolvedPick::new(
            UnresolvedPickReason::NotFound,
        )))
    }

    fn resolve_together<O: MemberOrder>(
        &mut self,
        stored: &[&LiveState],
        path_prefix: &str,
        members: &mut Members<Picked, O>,
        expected: ExpectedKind,
    ) {
        let mut picks = members.as_slice().to_vec();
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
            {
                continue;
            }
            let Some((entity_kind, slot)) = held_entity(pick) else {
                continue;
            };
            // Any group of the scope can hold the entity. It is inferred where
            // every one that holds it is.
            let mut holding = self
                .slots
                .group_selected
                .get(&(self.stream, self.scope_record_index))
                .into_iter()
                .flatten()
                .filter(|group| group.entity == entity_kind && group.slots.contains(&slot))
                .peekable();
            if holding.peek().is_none() {
                continue;
            }
            let inferred = holding.all(|group| group.inferred);
            let kind = match entity_kind {
                DesignGroupEntity::Face => EntityKind::Face,
                DesignGroupEntity::Edge => EntityKind::Edge,
            };
            let compatible = matches!(
                (expected, kind),
                (ExpectedKind::Any, _)
                    | (
                        ExpectedKind::Face
                            | ExpectedKind::FaceOrBody
                            | ExpectedKind::FaceOrBodyFaces,
                        EntityKind::Face
                    )
                    | (ExpectedKind::Edge, EntityKind::Edge)
            );
            if !compatible {
                continue;
            }
            let Some(entity) =
                self.states
                    .match_slot(stored, self.prefix, self.brep_source, kind, slot)
            else {
                continue;
            };
            pick.resolved = Some(vec![entity]);
            any = true;
            new_marks.push(Mark {
                owner: MarkOwner::Feature(self.feature.clone()),
                field: format!("{path_prefix}.{index}.resolved"),
                exactness: if inferred {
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
        let stored = self.states.of_feature(self.feature).anchored(&selection.at);
        if stored.is_empty()
            && self
                .states
                .of_feature(self.feature)
                .names_unstored(&selection.at)
        {
            self.unstored_selection(at, selection);
            if expected == ExpectedKind::Body && self.identities.is_some() && !asm_slot_direct {
                if let Picks::Named(members) = &mut selection.picks {
                    self.resolve_members(
                        &stored,
                        &format!("value.{at}.picks.value"),
                        members,
                        expected,
                        Resolving::CreatorsAlone,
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
                    Resolving::Entities { asm_slot_direct },
                );
            }
            Picks::Rule {
                terms,
                excluded,
                resolved,
            } => {
                for (t, term) in terms.iter_mut().enumerate() {
                    self.resolve_members(
                        &stored,
                        &format!("value.{at}.picks.value.terms.{t}.seeds"),
                        &mut term.seeds,
                        expected.of_seeds(&term.rule),
                        Resolving::Entities { asm_slot_direct },
                    );
                }
                for (t, term) in excluded.iter_mut().enumerate() {
                    self.resolve_members(
                        &stored,
                        &format!("value.{at}.picks.value.excluded.{t}.seeds"),
                        &mut term.seeds,
                        expected.of_seeds(&term.rule),
                        Resolving::Entities { asm_slot_direct },
                    );
                }
                if let Some(members) = resolved {
                    self.resolve_together(
                        &stored,
                        &format!("value.{at}.picks.value.resolved"),
                        members,
                        expected,
                    );
                }
            }
        }
    }

    fn copied_bodies<O: MemberOrder>(&mut self, at: &str, selection: &mut Selection<O>) {
        let (Some(sources), Picks::Named(members)) = (self.copy_sources, &mut selection.picks)
        else {
            return;
        };
        let stored = self.states.of_feature(self.feature).anchored(&selection.at);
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

    fn unstored_selection<O: MemberOrder>(&mut self, at: &str, selection: &mut Selection<O>) {
        if let Picks::Named(members) = &mut selection.picks {
            if let Some(creator) = self.tail_creator(members.as_slice()) {
                selection.at = Anchor::Pinned(Position::After(Member::Feature(creator)));
                let stored = self.states.of_feature(self.feature).anchored(&selection.at);
                self.resolve_members(
                    &stored,
                    &format!("value.{at}.picks.value"),
                    members,
                    ExpectedKind::Body,
                    Resolving::Entities {
                        asm_slot_direct: false,
                    },
                );
                return;
            }
        }
        let cleared = clear_resolved(&mut selection.picks);
        if cleared == 0 {
            return;
        }
        if let Some(next) = self.unstored.checked_add(cleared) {
            self.unstored = next;
        }
        self.changed = true;
        let given_up = GivenUp {
            feature: self.feature.clone(),
            at: at.to_owned(),
            keeps_list: matches!(
                selection.picks,
                Picks::Rule {
                    resolved: Some(_),
                    ..
                }
            ),
        };
        self.marks.retain(|mark| {
            !matches!(&mark.owner, MarkOwner::Feature(id) if *id == given_up.feature)
                || !given_up.holds(&mark.field)
        });
        self.given_up.push(given_up);
    }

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
            if tail.after.is_none() && tail.assumed {
                return None;
            }
            let after = &tail.creator;
            if !self.states.precedes(after, self.feature) {
                return None;
            }
            if creator.is_some_and(|creator| creator != after) {
                return None;
            }
            let stored = self
                .states
                .of_feature(self.feature)
                .anchored(&Anchor::Pinned(Position::After(Member::Feature(
                    after.clone(),
                ))));
            self.resolve_tail(&stored, tail)?;
            creator = Some(after);
        }
        creator.cloned()
    }

    /// Resolve a candidate `5662F619` planar-face parent of an offset
    /// `WorkPlane` when exactly one face that its recipe references in every
    /// stored entering state is planar with an oriented plane that matches the
    /// expected parent plane stored in the pick witness. Returns `true` when
    /// the plane matched the offset-parent-candidate shape (whether resolved
    /// or cleanly reverted to an unnamed inferred witness).
    fn try_resolve_offset_plane_parent(
        &mut self,
        plane: &mut cadmpeg_ir::design::construction::Construction<
            cadmpeg_ir::design::construction::kinds::Plane,
        >,
        own: Option<&PlaneValue>,
    ) -> bool {
        use cadmpeg_ir::design::construction::{
            InputReference, Relation, ScalarDimension, Subject,
        };
        use cadmpeg_ir::design::dimension::Dimension;

        let Some(solved) = plane.resolved.clone() else {
            return false;
        };
        if plane.inputs.len() != 1 {
            return false;
        }
        let input = &plane.inputs[0];
        let matches_shape = matches!(
            input.role,
            Some(ref role) if role.subject == Subject::Whole && role.relation == Relation::Offset
        ) && matches!(
            input.value,
            Some(ScalarDimension::Length(Dimension::Parameter(_)))
        );
        if !matches_shape {
            return false;
        }
        let Some(InputReference::Picks(picks)) = &input.reference else {
            return false;
        };
        let Picks::Named(members) = &picks.picks else {
            return false;
        };
        let [pick] = members.as_slice() else {
            return false;
        };
        if pick.resolved.is_some()
            || self.is_elsewhere(pick)
            || pick.target != (PickTarget::Native { within: None })
            || integer_native_record(pick).is_none()
            || !matches!(
                pick.witness
                    .as_ref()
                    .and_then(|witness| witness.surface.as_ref()),
                Some(InlineSurface::Plane(_))
            )
        {
            return false;
        }
        let matched = self.sole_fit(input, &|walker, input, faces| {
            walker.plane_fits(&solved, input, faces)
        });
        let Some(InputReference::Picks(picks)) = &mut plane.inputs[0].reference else {
            return false;
        };
        let Picks::Named(members) = &mut picks.picks else {
            return false;
        };
        let mut updated = members.as_slice().to_vec();
        if let Some(chosen) = matched {
            updated[0].resolved = Some(chosen.into_iter().map(EntityRef::Face).collect());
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
            updated[0].context = None;
            if let Some(witness) = own.and_then(|own| own_parent(&updated[0], &solved, own)) {
                updated[0].witness = Some(witness);
            }
        }
        if let Ok(rebuilt) = Members::new(updated) {
            *members = rebuilt;
        }
        true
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
                if is_datum {
                    self.datum_picks = DatumPicks::Element;
                }
                let axis = self
                    .datum_face_normal
                    .take_if(|_| !datum_faces::is_normal(input.role.as_ref()));
                self.selection(
                    &format!("{at}.inputs.{index}.reference.value"),
                    picks,
                    expected,
                );
                self.datum_picks = DatumPicks::Other;
                self.datum_face_normal = self.datum_face_normal.or(axis);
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

    fn unresolved_point(&mut self, role: &str, point: &Construction<kinds::Point>) {
        for input in &point.inputs {
            if let Some(InputReference::Picks(picks)) = &input.reference {
                self.unresolved_picks(
                    F3dLossCode::FeatureExtrudeLimitFaceUnresolved,
                    role,
                    ExpectedKind::Any,
                    picks,
                );
            }
        }
    }

    /// Charge the lost target of an end that the end face of the Extrude shows.
    fn unresolved_shown_end(&mut self, role: &str, plane: &Construction<kinds::Plane>) {
        for input in &plane.inputs {
            let Some(InputReference::Picks(picks)) = &input.reference else {
                continue;
            };
            let is_shown = matches!(&picks.picks, Picks::Named(members)
            if members.as_slice().iter().any(|pick| {
                integer_native_record(pick).is_some_and(|record| {
                    let key = (self.stream, self.scope_record_index, record);
                    self.slots.shown_ends.contains(&key)
                })
            }));
            if is_shown {
                self.unresolved_picks(
                    F3dLossCode::FeatureExtrudeLimitFaceUnresolved,
                    role,
                    ExpectedKind::FaceOrBody,
                    picks,
                );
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
        if let Limit::ToPoint(point) = limit {
            self.construction(&format!("{at}.value"), point, ExpectedKind::Any);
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
                if let Some(ExtrudeOrigin::Point(point)) = &extrude.origin {
                    self.unresolved_point("start point", point);
                }
                if let Some(Span::Between { start, end }) = &mut extrude.span {
                    for (name, limit) in [("span start", start), ("span end", end)] {
                        if let Limit::ToPoint(point) = &**limit {
                            self.unresolved_point(name, point);
                        }
                        if let Limit::ToPlane(plane) = &**limit {
                            self.unresolved_shown_end(name, plane);
                        }
                        if let Limit::ToGeometry { target, .. } = &mut **limit {
                            self.unresolved_picks(
                                F3dLossCode::FeatureExtrudeLimitFaceUnresolved,
                                name,
                                ExpectedKind::FaceOrBody,
                                target,
                            );
                            self.withdraw_absent_face_witnesses(name, target);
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
                self.unresolved_picks(
                    F3dLossCode::FeatureSweepPathUnresolved,
                    "path",
                    ExpectedKind::Any,
                    &sweep.path,
                );
                self.sweep_controls("controls", &mut sweep.controls);
                for (index, guide) in sweep.guides.iter_mut().enumerate() {
                    self.selection(
                        &format!("guides.{index}.path"),
                        &mut guide.path,
                        ExpectedKind::Any,
                    );
                    self.unresolved_picks(
                        F3dLossCode::FeatureSweepPathUnresolved,
                        "guide",
                        ExpectedKind::Any,
                        &guide.path,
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
                self.selection("faces", &mut thicken.faces, ExpectedKind::FaceOrBodyFaces);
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
                self.datum_picks = DatumPicks::DecalTarget;
                self.selection("faces", &mut decal.faces, ExpectedKind::Face);
                self.datum_picks = DatumPicks::Other;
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
                        let own = self
                            .input_plane
                            .filter(|_| plane.resolved.is_some())
                            .and_then(|input| plane.resolved.replace(input.clone()));
                        if !self.try_resolve_offset_plane_parent(plane, own.as_ref()) {
                            self.settle_faces(plane, Self::plane_fits);
                            self.construction("element.value", plane, ExpectedKind::Any);
                            if self.is_midway(plane) {
                                self.proven_roles.insert(self.feature.clone());
                            }
                        }
                        if own.is_some() {
                            plane.resolved = own;
                        }
                    }
                    DatumElement::Axis(axis) => {
                        self.settle_faces(axis, Self::axis_fits);
                        self.datum_face_normal =
                            axis.resolved.as_ref().map(|solved| solved.direction);
                        self.construction("element.value", axis, ExpectedKind::Any);
                        self.datum_face_normal = None;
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
                    SheetMetalKind::Unfold { fixed, bends } => {
                        if let Some(fixed) = fixed {
                            self.selection("kind.value.fixed", fixed, ExpectedKind::Face);
                        }
                        if let Some(BendSet::Selected(bends)) = bends {
                            self.selection("kind.value.bends", bends, ExpectedKind::Face);
                        }
                    }
                    SheetMetalKind::Convert(convert) => {
                        self.selection("kind.value.body", &mut convert.body, ExpectedKind::Body);
                        self.selection("kind.value.fixed", &mut convert.fixed, ExpectedKind::Face);
                    }
                    SheetMetalKind::Rip(rip) => self.rip(rip),
                    SheetMetalKind::CornerSeam { corners, .. } => {
                        for (at, corner) in corners.iter_mut().enumerate() {
                            for (side, edge) in corner.iter_mut().enumerate() {
                                self.selection(
                                    &format!("kind.value.corners.{at}.{side}"),
                                    edge,
                                    ExpectedKind::Edge,
                                );
                            }
                        }
                    }
                    _ => {}
                }
                self.native_options(&mut sheet.native_options);
            }
            _ => {}
        }
    }

    fn rip(&mut self, rip: &mut Rip) {
        match rip {
            Rip::Faces { faces } => {
                self.selection("kind.value.faces", faces, ExpectedKind::Face);
            }
            Rip::Along {
                path: RipPath::Line { face, from, to },
                ..
            } => {
                self.selection("kind.value.path.face", face, ExpectedKind::Face);
                self.construction("kind.value.path.from", from, ExpectedKind::Any);
                self.construction("kind.value.path.to", to, ExpectedKind::Any);
            }
            Rip::Along { .. } => {}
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
        let has_native = match &selection.picks {
            Picks::Unread => return,
            Picks::Named(members) => members.as_slice().iter().any(is_unscoped_native),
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
        let stored = self.states.of_feature(self.feature).anchored(&selection.at);
        if stored.is_empty() {
            if self
                .states
                .of_feature(self.feature)
                .names_unstored(&selection.at)
            {
                let cleared = self.unstored;
                self.unstored_selection(at, selection);
                let native = matches!(
                    &selection.picks,
                    Picks::Named(members) if members.as_slice().iter().any(is_unscoped_native)
                );
                if native && self.unstored == cleared {
                    self.loft_losses.push(unstored_loft_section(at));
                }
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
            if !is_unscoped_native(pick) {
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
            let source = self.slots.source(key, kind).or(self.brep_source);
            if slots.iter().any(|&slot| {
                self.states
                    .slot_in_other_state(stored, self.prefix, source, kind, slot)
            }) {
                return format!(
                    "pick {record} resolves to geometry in a later model state that is absent from the feature's input state"
                );
            }
        }
        self.unresolved_reason(stored, record, ExpectedKind::Any)
    }
}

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

fn first_branch(ends: &[[VertexId; 2]]) -> Option<(&VertexId, usize)> {
    let mut incident: FastMap<&VertexId, usize> = FastMap::default();
    for vertex in ends.iter().flatten() {
        let count = incident.entry(vertex).or_default();
        if let Some(next) = count.checked_add(1_usize) {
            *count = next;
        }
    }
    ends.iter()
        .flatten()
        .map(|vertex| (vertex, incident[vertex]))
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
        if edge_ends.start == edge_ends.end {
            return Err(format!(
                "closed self-loop edge {edge_id} cannot join other edges in a single loop"
            ));
        }
        ends.push([edge_ends.start.clone(), edge_ends.end.clone()]);
    }
    let mut numbers: FastMap<&VertexId, usize> = FastMap::default();
    let joints: Vec<[usize; 2]> = ends
        .iter()
        .map(|ends| {
            ends.each_ref().map(|vertex| {
                let next = numbers.len();
                *numbers.entry(vertex).or_insert(next)
            })
        })
        .collect();
    let found = chains(&joints);
    let [Chain::Open(links) | Chain::Closed(links)] = found.as_slice() else {
        return Err(match first_branch(&ends) {
            Some((vertex, incident)) => format!(
                "selected edges branch at vertex {vertex} ({incident} incident edges) rather than forming a single loop"
            ),
            None => "selected edges form multiple disconnected loops or chains in the input state"
                .to_owned(),
        });
    };
    let mut index_remap = FastMap::with_capacity_and_hasher(
        links.len(),
        cadmpeg_ir::identity_hash::FastBuildHasher::default(),
    );
    let mut old_picks = std::mem::take(picks);
    for (new_idx, link) in links.iter().enumerate() {
        index_remap.insert(link.curve, new_idx);
        let mut pick = std::mem::replace(&mut old_picks[link.curve], Picked::native_placeholder());
        populate_edge_witness(&mut pick, &edge_ids[link.curve], !link.reversed, topo);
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
        Self::new(PickTarget::Native { within: None })
    }
}

fn populate_edge_witness(pick: &mut Picked, edge: &EdgeId, forward: bool, topo: &TopoIndex<'_>) {
    let sampled = topo.edge_witness(edge, forward);
    let inline_curve = topo.edge_inline_curve(edge, forward);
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
    if let Some(sampled) = sampled {
        if let Some(endpoints) = sampled.endpoints {
            witness.endpoints = Some(endpoints);
        }
        if witness.point.is_none() {
            witness.point = sampled.point;
        }
        if witness.direction.is_none() {
            witness.direction = sampled.direction;
        }
    }
    if witness.curves.is_empty() {
        if let Some(curve) = inline_curve {
            witness.curves.push(curve);
        }
    }
}

#[cfg(test)]
mod tests;
