// SPDX-License-Identifier: Apache-2.0
//! The operands that a Fusion scope stores, as selections of the design layer
//! (§5.6). A selection names one pick per operand record: the pick's name is
//! the record's index in its Design stream, its target is the design record
//! that the operand names, and its witness is the geometry of the entity that
//! the operand resolves to in the state before the feature.

use crate::design::scope_histories::ScopeHistories;
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_ir::assets::{Asset, AssetContent};
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::design::construction::PlaneValue;
use cadmpeg_ir::design::construction::{AxisValue, FrameValue};
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::SheetMetalRuleId;
use cadmpeg_ir::design::ids::{ContainerId, FeatureId};
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId, SpatialSketchEntityId, SpatialSketchId};
use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
use cadmpeg_ir::design::ops::sketch::{
    EntityDefinition, EntityForm, Planar, PlanarCurve, SketchEntity, SketchPlane, Spatial,
    SpatialCurve,
};
use cadmpeg_ir::design::options::BodyForm;
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::design::selection::{
    Anchor, DefinitionRef, MemberOrder, Members, NativeOwner, OccurrencePath, OrderedSelection,
    PickContext, PickDomain, PickResolution, PickTarget, Picked, Picks, PrincipalEntity, RuleTerm,
    Selection, SelectionRule, StepRef, UnresolvedPick, Witness,
};
use cadmpeg_ir::geometry::{InlineCurve, InlineSurface, ProceduralSurface};
use cadmpeg_ir::ids::{BodyId, OccurrenceId, ProductDefinitionId, SubdId};
use cadmpeg_ir::index::records::TopologyRecords;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::subd::SubdSurface;
use cadmpeg_ir::topology::{Body, BodyKind};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::Exactness;

use super::combine_tools::{self, Inserted};
use super::joint::{NamedPlace, Places};
use super::outside_faces::OutsideFace;
use super::records::Records;
use super::unresolved_reason;
use super::{selections, sketch};
use crate::design::datum::entity_scopes::EntityScopes;
use crate::design::decode::meta::{
    registers_one_component, OriginClassification, OriginEntity, OriginSummaryIndex,
    ORIGIN_POINT_TYPE_GUID,
};
use crate::design::decode::operands::sketch_profiles::separate_sketch_profiles;
use crate::design::decode::operands::work_constructions::TRACKED_ENTITY_IDENTITY_TYPE_GUID;
use crate::design::face_resolve::placement_origin;
use crate::loss::F3dLossCode;
use crate::xref::operation_pose::agree;
use cadmpeg_core::decode::unique_index;
use cadmpeg_f3d_native::history_records::same_axis_line_within;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::bodies::by_entity::BodyRows;
use cadmpeg_f3d_native::records::canvas::DesignCanvasImage;
use cadmpeg_f3d_native::records::decal::DesignDecalImage;
use cadmpeg_f3d_native::records::entity_header::{SegmentType, SegmentTypeData};
use cadmpeg_f3d_native::records::feature::combine::{
    DesignCombineOperation, DesignCombineToolEntity,
};
use cadmpeg_f3d_native::records::feature::derived_base::{
    derived_base_groups, named_owner, DerivedBaseGroup, NamedOwner,
};
use cadmpeg_f3d_native::records::feature::derived_context::{
    DesignDerivedContext, DesignDerivedContextScope,
};
use cadmpeg_f3d_native::records::feature::extrude::limit_face::{
    DesignExtrudeLimitFace, DesignExtrudeOutsideTarget, DesignOccurrencePlace,
};
use cadmpeg_f3d_native::records::feature::extrude::profile_places::{
    DesignInputPlaces, DesignProfilePlaces,
};
use cadmpeg_f3d_native::records::feature::hole::{DesignHoleFaceSelection, StartFaceEvidence};
use cadmpeg_f3d_native::records::feature::input_state::DesignInputEntity;
use cadmpeg_f3d_native::records::feature::owner::DesignScopeOwner;
use cadmpeg_f3d_native::records::feature::patterns::DesignPatternAxisEntity;
use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignWorkPlaneInputSelection,
};
use cadmpeg_f3d_native::records::feature::surface_ops::DesignSurfaceTrimOperation;
use cadmpeg_f3d_native::records::feature::swept_selection::{
    DesignSelectedProfile, DesignSelectedRegions,
};
use cadmpeg_f3d_native::records::feature::thread::DesignThreadConstruction;
use cadmpeg_f3d_native::records::inline_mesh::DesignInlineMesh;
use cadmpeg_f3d_native::records::mesh::{DesignMeshBody, DesignOccurrenceKey};
use cadmpeg_f3d_native::records::parameters::DesignParameterOwner;
use cadmpeg_f3d_native::records::placement_construction::DesignPlacementConstruction;
use cadmpeg_f3d_native::records::sheet_metal_settings::DesignSheetMetalSettings;
use cadmpeg_f3d_native::records::sketch_geometry::{SketchCurveIdentity, SketchPoint};
use cadmpeg_f3d_native::records::sketch_placement::{DesignSketchPlacement, SketchPlacementMatrix};
use cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeOperand;
use cadmpeg_f3d_native::records::topology::construction::{
    DesignConstructionOperandGroup, DesignGroupEntity, DesignGroupSelection, DesignMemberEvidence,
};
use cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand;
use cadmpeg_f3d_native::records::topology::entity_selection::{
    DesignEntitySelectionOperand, DesignProfileCurveSelection,
};
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;
use cadmpeg_f3d_native::records::topology::face::{DesignFaceOperand, DesignFaceSourceGroup};
use cadmpeg_f3d_native::records::topology::fillet::DesignFilletRadiusGroup;
use cadmpeg_f3d_native::records::topology::sketch_profile::DesignSketchProfileOperand;

type OperandKey<'a> = (&'a str, u32, u32);

type EdgeSlot = (Option<i64>, i64);

/// What the members of an operand group select together.
pub(super) enum Together<O: MemberOrder> {
    /// Nothing more than they select each.
    Alone,
    /// These entities, which are more than they select each.
    Held(Members<Picked, O>),
    /// More than they select each, but the stored input state does not hold
    /// every one of those entities.
    Unheld,
}

/// The rule of an operand group whose members select more than they name.
pub(super) fn group_rule() -> SelectionRule {
    SelectionRule::Native(cadmpeg_ir::codec_name!("f3d:operand_group"))
}

/// The rule of the edges of faces that an operand group selects, where the
/// stored input state does not hold every one of those faces.
pub(super) fn unheld_face_edges() -> SelectionRule {
    SelectionRule::Native(cadmpeg_ir::codec_name!("f3d:unheld_group_face_edges"))
}

/// The rule of the edges of loops that an operand group selects, where the
/// stored input state does not hold every one of those loops.
pub(super) fn unheld_loop_edges() -> SelectionRule {
    SelectionRule::Native(cadmpeg_ir::codec_name!("f3d:unheld_group_loop_edges"))
}

/// The picks of an operand group that selects `resolved` from `seeds`.
pub(super) fn group_picks<O: MemberOrder>(
    seeds: Members<Picked, O>,
    resolved: Option<Members<Picked, O>>,
) -> Picks<O> {
    Picks::Rule {
        terms: vec![RuleTerm::new(group_rule(), seeds)],
        excluded: Vec::new(),
        resolved,
    }
}

/// The first integer of the native name of a held face or edge. The second is
/// its history slot. One integer alone names a record.
const HELD_FACE: i64 = 0;
const HELD_EDGE: i64 = 1;

/// The native name of a held entity. It identifies the pick, since two
/// entities of a state can have one witness.
fn held_name(entity: DesignGroupEntity, slot: i64) -> NativeName {
    let tag = match entity {
        DesignGroupEntity::Face => HELD_FACE,
        DesignGroupEntity::Edge => HELD_EDGE,
    };
    NativeName {
        codec: cadmpeg_ir::codec_id!("f3d"),
        value: NativeNameValue::Integers(vec![tag, slot]),
    }
}

/// The held entity that a pick names.
pub(super) fn held_entity(pick: &Picked) -> Option<(DesignGroupEntity, i64)> {
    let NativeNameValue::Integers(values) = &pick.native.as_ref()?.value else {
        return None;
    };
    match *values.as_slice() {
        [HELD_FACE, slot] => Some((DesignGroupEntity::Face, slot)),
        [HELD_EDGE, slot] => Some((DesignGroupEntity::Edge, slot)),
        _ => None,
    }
}

pub(super) struct Index<'a> {
    pub(super) body_tails: Vec<crate::design::decode::body_reference_tails::TailBodyNodes>,
    assets: &'a [Asset],
    combine_deletions: FastMap<String, bool>,
    pub(super) face_operands: &'a [DesignFaceOperand],
    scopes: HashMap<(&'a str, u32), Option<&'a DesignParameterScope>>,
    entity_scopes: EntityScopes,
    groups: FastMap<(&'a str, u32), Vec<&'a DesignConstructionOperandGroup>>,
    faces: HashMap<OperandKey<'a>, Option<&'a DesignFaceOperand>>,
    direct_faces: FastMap<(&'a str, u32), Vec<&'a DesignFaceOperand>>,
    entities: HashMap<OperandKey<'a>, Option<&'a DesignEntitySelectionOperand>>,
    body_recipes: HashMap<OperandKey<'a>, Option<&'a DesignBodyRecipeOperand>>,
    pub(super) design_types: &'a [SegmentType],
    origin_summary: OriginSummaryIndex,
    profile_curves: HashMap<OperandKey<'a>, Option<&'a DesignProfileCurveSelection>>,
    edges: HashMap<OperandKey<'a>, Option<EdgeSlot>>,
    group_faces: HashMap<OperandKey<'a>, Option<(i64, i64)>>,
    edge_operands: HashMap<OperandKey<'a>, Option<&'a DesignEdgeOperand>>,
    fillet_radius_groups: FastMap<(&'a str, u32), Vec<&'a DesignFilletRadiusGroup>>,
    scalar_owners: HashMap<OperandKey<'a>, Option<&'a DesignParameterOwner>>,
    pub(super) placements: &'a [DesignPlacementConstruction],
    sketch_placements: HashMap<(&'a str, u64), Option<&'a DesignSketchPlacement>>,
    sketch_placements_by_scope: HashMap<(&'a str, u32), Option<&'a DesignSketchPlacement>>,
    curves: crate::design::sketch_curves::SketchCurveIndex<'a>,
    curves_by_record: FastMap<(&'a str, u32), Option<&'a SketchCurveIdentity>>,
    points: HashMap<(&'a str, u64, u64), Option<&'a SketchPoint>>,
    points_by_record: HashMap<(&'a str, u32), Option<&'a SketchPoint>>,
    origins: HashMap<&'a str, HashMap<u64, OriginEntity>>,
    component_origins: HashMap<&'a str, HashMap<String, HashMap<u64, OriginEntity>>>,
    root_component_uuids: HashMap<&'a str, String>,
    trim_cells: HashMap<(&'a str, u32), Option<&'a DesignSurfaceTrimOperation>>,
    settings: HashMap<(&'a str, u64), Option<&'a DesignSheetMetalSettings>>,
    threads: FastMap<(&'a str, u32), Vec<(&'a DesignParameterScope, &'a DesignThreadConstruction)>>,
    face_sources: HashMap<(&'a str, u32), Option<&'a DesignFaceSourceGroup>>,
    bodies: FastMap<&'a BodyId, &'a Body>,
    cages: FastMap<&'a SubdId, &'a SubdSurface>,
    procedural_surfaces: &'a [ProceduralSurface],
    body_surfaces: FastMap<&'a BodyId, Vec<&'a ProceduralSurface>>,
    body_rows: BodyRows<'a>,
    meshes: FastMap<(&'a str, u32), Vec<&'a DesignMeshBody>>,
    partial_meshes: FastSet<(&'a str, u32)>,
    inline_meshes: HashMap<(&'a str, u32), Option<&'a DesignInlineMesh>>,
    canvases: HashMap<(&'a str, u32), Option<&'a DesignCanvasImage>>,
    decals: HashMap<(&'a str, u32), Option<&'a DesignDecalImage>>,
    derived_bases: HashMap<(&'a str, u32), DerivedBaseGroup<'a>>,
    derived_contexts: super::derived_context::Contexts<'a>,
    work_points: FastMap<FeatureId, FinitePoint3>,
    /// The scopes of the work planes, work axes, and work points.
    datums: FastMap<FeatureId, &'a DesignParameterScope>,
    history: &'a [Feature],
    records: &'a Records,
    scope_histories: ScopeHistories,
    /// The component-mirror items that are one operation with their steps.
    pub(super) mirrors: super::component_mirror::Items<'a>,
}

/// The order of the features in the containers of a design (cadir-v11.md
/// §5.3).
pub(super) struct FeatureOrder {
    features: FastMap<FeatureId, (usize, usize)>,
    containers: FastMap<usize, (usize, usize)>,
    kinds: Vec<ContainerOrder>,
}

enum ContainerOrder {
    Ordered { before_rollback: Option<usize> },
    Unordered,
    Unstated,
}

impl FeatureOrder {
    pub(super) fn new(containers: &[Container]) -> Self {
        let id_to_index: FastMap<&ContainerId, usize> = containers
            .iter()
            .enumerate()
            .map(|(index, container)| (container.id(), index))
            .collect();
        let mut features = FastMap::default();
        let mut container_places = FastMap::default();
        let mut kinds = Vec::with_capacity(containers.len());
        for (index, container) in containers.iter().enumerate() {
            for (member_index, member) in container.members().into_iter().enumerate() {
                let place = (index, member_index);
                match member {
                    Member::Feature(feature) => {
                        features.entry(feature.clone()).or_insert(place);
                    }
                    Member::Container(child) => {
                        if let Some(&child_index) = id_to_index.get(child) {
                            container_places.entry(child_index).or_insert(place);
                        }
                    }
                }
            }
            kinds.push(match container {
                Container::Ordered { .. } => ContainerOrder::Ordered {
                    before_rollback: container.built().map(<[Member]>::len),
                },
                Container::Unordered { .. } => ContainerOrder::Unordered,
                Container::Unstated { .. } => ContainerOrder::Unstated,
            });
        }
        Self {
            features,
            containers: container_places,
            kinds,
        }
    }

    pub(super) fn before(&self, target: &FeatureId, holder: &FeatureId) -> Option<bool> {
        let &(mut h_container, mut h_index) = self.features.get(holder)?;
        let mut holder_chain = Vec::new();
        for _ in 0..=self.kinds.len() {
            if matches!(self.kinds[h_container], ContainerOrder::Unstated) {
                return None;
            }
            holder_chain.push((h_container, h_index));
            let Some(&(parent, parent_index)) = self.containers.get(&h_container) else {
                break;
            };
            h_container = parent;
            h_index = parent_index;
        }
        let Some(&(mut t_container, mut t_index)) = self.features.get(target) else {
            return Some(false);
        };
        for _ in 0..=self.kinds.len() {
            if let Some(&(_, holder_index)) = holder_chain
                .iter()
                .find(|&&(container, _)| container == t_container)
            {
                return match self.kinds[t_container] {
                    ContainerOrder::Ordered { .. } => Some(t_index < holder_index),
                    ContainerOrder::Unordered => Some(false),
                    ContainerOrder::Unstated => None,
                };
            }
            match self.kinds[t_container] {
                ContainerOrder::Ordered { before_rollback } => {
                    if before_rollback.is_some_and(|bar| t_index >= bar) {
                        return Some(false);
                    }
                }
                ContainerOrder::Unordered => {}
                ContainerOrder::Unstated => return None,
            }
            let Some(&(parent, parent_index)) = self.containers.get(&t_container) else {
                return Some(false);
            };
            t_container = parent;
            t_index = parent_index;
        }
        Some(false)
    }

    pub(super) fn precedes(&self, target: &FeatureId, holder: &FeatureId) -> bool {
        self.before(target, holder).unwrap_or(true)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum ProfileFrame {
    Shared,
    Placed(SketchPlacementMatrix),
    Unknown,
}

/// The type row of each entity that one row registers, by entry name of the
/// stream.
pub(super) type SoleTypes<'a> = FastMap<String, FastMap<u64, &'a SegmentTypeData>>;

pub(super) struct Read<'a> {
    pub(super) index: &'a Index<'a>,
    pub(super) features: &'a BTreeSet<FeatureId>,
    pub(super) order: Option<FeatureOrder>,
    scope: Scope<'a>,
    pub(super) unordered_sketches: BTreeSet<SketchId>,
    pub(super) unordered_profile_entities: BTreeSet<SketchEntityId>,
    pub(super) sketch_components: FastMap<SketchId, ProductDefinitionId>,
    /// The component of each feature that makes a sketch.
    pub(super) sketch_owner_components: FastMap<FeatureId, ProductDefinitionId>,
    sketch_owners: FastMap<&'a SketchId, &'a FeatureId>,
    spatial_sketch_owners: FastMap<&'a SpatialSketchId, &'a FeatureId>,
    /// The model owner of each feature of an archive member, for a feature that
    /// states no component.
    pub(super) member_owners: HashMap<FeatureId, ProductDefinitionId>,
    sketch_entities: HashMap<&'a str, Option<PickTarget>>,
    planar_entities: &'a [SketchEntity<Planar>],
    sketch_planes: FastMap<&'a SketchId, Option<FrameValue>>,
    spatial_entities_by_id: FastMap<&'a SpatialSketchEntityId, &'a SketchEntity<Spatial>>,
    sketches: BTreeSet<&'a SketchId>,
    entity_ids: BTreeSet<&'a SketchEntityId>,
    spatial_sketches: BTreeSet<&'a SpatialSketchId>,
    spatial_entity_ids: BTreeSet<&'a SpatialSketchEntityId>,
    pub(super) tolerances: cadmpeg_ir::units::Tolerances,
    /// The Design assets of the documents in the container, in lowercase,
    /// where each one is known.
    pub(super) held_assets: Option<&'a BTreeSet<String>>,
}

pub(super) struct LimitReach {
    pub(super) context: Option<PickContext>,
    pub(super) placement: Option<Transform>,
    /// Whether the first path leads to the component that the feature works in.
    /// `None` where that component does not read.
    pub(super) own_confirmed: Option<bool>,
    /// Whether the path leads to the component that a reader takes for the feature.
    pub(super) own_stated: bool,
}

const LOCATED_ELSEWHERE: &str =
    "the locator of a tool names another component than its body selection";

/// Whether `context` gives the place of the component that it names.
pub(super) fn is_placed(context: Option<&PickContext>) -> bool {
    matches!(
        context,
        Some(PickContext::Occurrence(_) | PickContext::InContext { own: Some(_), .. })
    )
}

/// The component of a body that an input of a feature selects by its own
/// locators.
pub(super) struct InputReach {
    pub(super) reach: OperandReach,
    /// Whether both components had one frame at the pick.
    pub(super) shared_frame: bool,
}

/// The component of a datum or a body that a feature picks in another component.
pub(super) struct OperandReach {
    pub(super) context: Option<PickContext>,
    /// Whether both components stand as the locators of the operand store them.
    pub(super) stands: bool,
}

pub(super) struct ProfileReach {
    pub(super) context: PickContext,
    pub(super) picked: Transform,
    pub(super) present: Option<Transform>,
}

#[derive(Clone, Copy)]
pub(super) struct Scope<'a> {
    pub(super) definition: &'a ProductDefinitionId,
    pub(super) spanned: &'a BTreeSet<ProductDefinitionId>,
    pub(super) definitions: &'a BTreeMap<String, ProductDefinitionId>,
    pub(super) places: &'a Places<'a>,
    pub(super) inserted: Option<&'a Inserted<'a>>,
}

/// The procedural surfaces of the faces of each body.
fn body_surfaces(geometry: &Topology) -> FastMap<&BodyId, Vec<&ProceduralSurface>> {
    let records = TopologyRecords::new(geometry);
    let mut surfaces = FastMap::<_, Vec<_>>::default();
    for face in &geometry.faces {
        let held = || {
            let surface = records.surfaces(face.surface.as_str())?;
            let construction = surface.geometry.procedural_construction()?;
            let region = &records.shells(face.shell.as_str())?.region;
            Some((
                &records.regions(region.as_str())?.body,
                records.procedural_surfaces(construction.as_str())?,
            ))
        };
        if let Some((body, surface)) = held() {
            surfaces.entry(body).or_default().push(surface);
        }
    }
    surfaces
}

impl<'a> Index<'a> {
    pub(super) fn new(
        records: &'a Records,
        assets: &'a [Asset],
        scope_histories: Option<&ScopeHistories>,
        geometry: &'a Topology,
        history: &'a [Feature],
    ) -> Self {
        let empty = ScopeHistories::default();
        let scope_histories = scope_histories.unwrap_or(&empty);
        let combine_deletions = records
            .design_parameter_scopes
            .iter()
            .filter_map(|scope| {
                let combine = scope.combine_operation()?;
                if !combine.keep_tools
                    || combine.operation
                        != cadmpeg_f3d_native::records::feature::combine::BooleanKind::Join
                {
                    return None;
                }
                if records.body_slots.is_populated() {
                    let state_id = scope.history_state_id()?;
                    let previous = records
                        .body_slots
                        .previous_state(scope, scope_histories.of(&scope.id))?;
                    if scope_histories.of(&scope.id).is_none() {
                        records
                            .body_slots
                            .unique_history_state_pair(&scope.id, state_id, previous)?;
                    }
                }
                let deleted = crate::history::feature_outputs::combine_deletes_solid(
                    scope,
                    records.histories_of(&scope.id),
                    scope_histories,
                )?;
                Some((scope.id.clone(), deleted))
            })
            .collect();
        let mut groups = FastMap::<_, Vec<_>>::default();
        for group in &records.design_construction_operand_groups {
            if let Some(stream) = native_stream(&group.id) {
                groups
                    .entry((stream, group.scope_record_index))
                    .or_default()
                    .push(group);
            }
        }
        for groups in groups.values_mut() {
            groups.sort_by_key(|group| group.scope_reference_ordinal);
        }
        let mut by_record = FastMap::<_, Option<&SketchCurveIdentity>>::default();
        for curve in &records.sketch_curve_identities {
            if let Some(stream) = native_stream(&curve.id) {
                cadmpeg_core::decode::insert_unique(
                    &mut by_record,
                    (stream, curve.record_index),
                    curve,
                );
            }
        }
        let mut threads = FastMap::<_, Vec<_>>::default();
        for scope in &records.design_parameter_scopes {
            let named = scope.thread_construction().and_then(|stored| {
                let hole = stored.form.hole_reference()?;
                Some((native_stream(&scope.id)?, hole.value.get(), stored))
            });
            if let Some((stream, hole, stored)) = named {
                threads
                    .entry((stream, hole))
                    .or_default()
                    .push((scope, stored));
            }
        }
        let mut meshes = FastMap::<_, Vec<_>>::default();
        let mut partial_meshes = FastSet::default();
        for feature in &records.design_mesh_features {
            let Some(stream) = native_stream(&feature.id) else {
                continue;
            };
            partial_meshes.extend(
                feature
                    .scopes()
                    .filter(|scope| !scope.absent_body_records.is_empty())
                    .map(|scope| (stream, scope.record().record_index())),
            );
            for body in feature.bodies() {
                if let Some(scope) = body.scope_record_index {
                    meshes.entry((stream, scope)).or_default().push(body);
                }
            }
        }
        for bodies in meshes.values_mut() {
            bodies.sort_by_key(|body| body.scope_body_ordinal);
        }
        let grouped = |entity| {
            records
                .design_construction_operand_groups
                .iter()
                .filter_map(move |group| {
                    let selected = group.selected.as_ref()?;
                    let stream = native_stream(&group.id)?;
                    (selected.entity == entity).then_some((stream, group, selected))
                })
        };
        let group_faces = unique_index(grouped(DesignGroupEntity::Face).flat_map(
            |(stream, group, selected)| {
                let members = group.members().iter().zip(&selected.member_slots);
                members.filter_map(move |(member, slot)| {
                    let key = (stream, group.scope_record_index, member.value);
                    Some((key, (selected.state_id, (*slot)?)))
                })
            },
        ));
        let mut edges = unique_index(grouped(DesignGroupEntity::Edge).flat_map(
            |(stream, group, selected)| {
                let members = group.members().iter().zip(&selected.member_slots);
                members.filter_map(move |(member, slot)| {
                    let key = (stream, group.scope_record_index, member.value);
                    Some((key, (Some(selected.state_id), (*slot)?)))
                })
            },
        ));
        for (key, edge) in unique_index(
            records
                .design_edge_identity_operands
                .iter()
                .filter_map(|operand| {
                    let stream = native_stream(&operand.id)?;
                    Some((
                        (stream, operand.scope_record_index, operand.record_index()),
                        (None, operand.resolved_edge_slot?),
                    ))
                })
                .chain(records.design_edge_operands.iter().filter_map(|operand| {
                    let stream = native_stream(&operand.id)?;
                    Some((
                        (stream, operand.scope_record_index, operand.record_index()),
                        (operand.recipe_state_id, operand.resolved_edge_slot?),
                    ))
                }))
                .chain(
                    records
                        .design_entity_selection_operands
                        .iter()
                        .filter_map(|operand| {
                            let stream = native_stream(&operand.id)?;
                            Some((
                                (stream, operand.scope_record_index, operand.record_index()),
                                (None, operand.resolved_edge_slot?),
                            ))
                        }),
                ),
        ) {
            edges.entry(key).or_insert(edge);
        }
        let mut direct_faces = FastMap::<_, Vec<_>>::default();
        for operand in &records.design_face_operands {
            if let Some(stream) =
                native_stream(&operand.id).filter(|_| operand.group_record_index().is_none())
            {
                direct_faces
                    .entry((stream, operand.scope_record_index))
                    .or_default()
                    .push(operand);
            }
        }
        for faces in direct_faces.values_mut() {
            faces.sort_by_key(|operand| operand.scope_reference_ordinal);
        }
        let mut fillet_radius_groups = FastMap::<_, Vec<_>>::default();
        for group in &records.design_fillet_radius_groups {
            if let Some(stream) = native_stream(&group.id) {
                fillet_radius_groups
                    .entry((stream, group.scope_record_index))
                    .or_default()
                    .push(group);
            }
        }
        for groups in fillet_radius_groups.values_mut() {
            groups.sort_by_key(|group| group.group_ordinal);
        }
        let mut scopes =
            unique_index(records.design_parameter_scopes.iter().filter_map(|scope| {
                Some(((native_stream(&scope.id)?, scope.record_index), scope))
            }));
        scopes.extend(
            crate::design::features::operations(
                &records.design_parameter_scopes,
                records.order_records(),
            )
            .into_iter()
            .map(|(item, operation)| (item, Some(operation))),
        );
        let origin_summary = OriginSummaryIndex::new(&records.design_types);
        let origin_streams = records
            .design_parameter_scopes
            .iter()
            .filter_map(|scope| native_stream(&scope.id))
            .collect::<BTreeSet<_>>();
        let origins = origin_streams
            .iter()
            .map(|&stream| (stream, origin_summary.sole_origin(stream)))
            .collect();
        let component_origins = origin_streams
            .iter()
            .map(|&stream| {
                (
                    stream,
                    origin_summary
                        .component_origins(stream, &records.design_component_naming_spaces),
                )
            })
            .collect();
        Self {
            body_tails: Vec::new(),
            assets,
            combine_deletions,
            threads,
            face_operands: &records.design_face_operands,
            design_types: &records.design_types,
            origin_summary,
            body_recipes: unique_index(records.design_body_recipe_operands.iter().filter_map(
                |operand| {
                    let stream = native_stream(&operand.id)?;
                    Some((
                        (stream, operand.scope_record_index, operand.record_index()),
                        operand,
                    ))
                },
            )),
            scopes,
            entity_scopes: EntityScopes::new(&records.design_parameter_scopes),
            groups,
            faces: unique_index(records.design_face_operands.iter().filter_map(|operand| {
                let stream = native_stream(&operand.id)?;
                Some((
                    (stream, operand.scope_record_index, operand.record_index()),
                    operand,
                ))
            })),
            entities: unique_index(records.design_entity_selection_operands.iter().filter_map(
                |operand| {
                    let stream = native_stream(&operand.id)?;
                    Some((
                        (stream, operand.scope_record_index, operand.record_index()),
                        operand,
                    ))
                },
            )),
            profile_curves: unique_index(
                records
                    .design_profile_curve_selections
                    .iter()
                    .filter_map(|operand| {
                        let stream = native_stream(&operand.id)?;
                        Some((
                            (stream, operand.scope_record_index, operand.record_index),
                            operand,
                        ))
                    }),
            ),
            edges,
            group_faces,
            edge_operands: unique_index(records.design_edge_operands.iter().filter_map(
                |operand| {
                    let stream = native_stream(&operand.id)?;
                    Some((
                        (stream, operand.scope_record_index, operand.record_index()),
                        operand,
                    ))
                },
            )),
            direct_faces,
            fillet_radius_groups,
            scalar_owners: unique_index(records.design_parameter_owners.iter().filter_map(
                |owner| {
                    let stream = native_stream(owner.id())?;
                    Some((
                        (stream, owner.scope_record_index(), owner.record_index()),
                        owner,
                    ))
                },
            )),
            placements: &records.design_placement_constructions,
            sketch_placements: unique_index(records.design_sketch_placements.iter().filter_map(
                |placement| {
                    Some((
                        (native_stream(&placement.id)?, placement.entity_id.suffix()),
                        placement,
                    ))
                },
            )),
            sketch_placements_by_scope: unique_index(
                records
                    .design_sketch_placements
                    .iter()
                    .filter_map(|placement| {
                        Some((
                            (native_stream(&placement.id)?, placement.scope_record_index?),
                            placement,
                        ))
                    }),
            ),
            curves: crate::design::sketch_curves::SketchCurveIndex::new(
                &records.sketch_curve_identities,
            ),
            curves_by_record: by_record,
            points: unique_index(records.sketch_points.iter().filter_map(|point| {
                Some((
                    (
                        native_stream(&point.id)?,
                        u64::from(point.owner_reference?),
                        point.persistent_id()?,
                    ),
                    point,
                ))
            })),
            points_by_record: unique_index(records.sketch_points.iter().filter_map(|point| {
                Some(((native_stream(&point.id)?, point.record_index), point))
            })),
            origins,
            component_origins,
            root_component_uuids: records
                .design_parameter_scopes
                .iter()
                .filter_map(|scope| native_stream(&scope.id))
                .collect::<BTreeSet<_>>()
                .into_iter()
                .filter_map(|stream| {
                    let root_uuid = records
                        .design_component_naming_spaces
                        .iter()
                        .filter(|space| native_stream(&space.id) == Some(stream))
                        .min_by_key(|space| space.component_record_index)
                        .map(|space| space.context_uuid.as_str().to_ascii_lowercase())?;
                    Some((stream, root_uuid))
                })
                .collect(),
            trim_cells: unique_index(records.design_surface_trim_operations.iter().filter_map(
                |table| Some(((native_stream(&table.id)?, table.scope_record_index), table)),
            )),
            settings: unique_index(records.design_sheet_metal_settings.iter().filter_map(
                |settings| {
                    Some((
                        (native_stream(settings.id())?, settings.record_index),
                        settings,
                    ))
                },
            )),
            face_sources: unique_index(
                records
                    .design_face_source_groups
                    .iter()
                    .filter(|group| !group.source_members.is_empty())
                    .filter_map(|group| {
                        Some(((native_stream(&group.id)?, group.scope_record_index), group))
                    }),
            ),
            bodies: geometry
                .bodies
                .iter()
                .map(|body| (&body.id, body))
                .collect(),
            cages: geometry.subds.iter().map(|cage| (&cage.id, cage)).collect(),
            procedural_surfaces: &geometry.procedural_surfaces,
            body_surfaces: if records
                .design_parameter_scopes
                .iter()
                .any(|scope| scope.thread_construction().is_some())
            {
                body_surfaces(geometry)
            } else {
                FastMap::default()
            },
            history,
            records,
            scope_histories: scope_histories.clone(),
            mirrors: super::component_mirror::Items::default(),
            body_rows: BodyRows::new(&records.design_body_bindings),
            meshes,
            partial_meshes,
            inline_meshes: unique_index(records.design_inline_meshes.iter().filter_map(|mesh| {
                Some(((native_stream(&mesh.id)?, mesh.scope_record_index), mesh))
            })),
            canvases: unique_index(records.design_canvas_images.iter().filter_map(|image| {
                Some(((native_stream(&image.id)?, image.scope_record_index), image))
            })),
            decals: unique_index(records.design_decal_images.iter().filter_map(|image| {
                Some((
                    (native_stream(&image.id)?, image.scope_record_index()),
                    image,
                ))
            })),
            derived_bases: derived_base_groups(
                &records.design_parameter_scopes,
                &records.design_body_bindings,
            ),
            derived_contexts: super::derived_context::index(&records.design_derived_contexts),
            work_points: records
                .design_parameter_scopes
                .iter()
                .filter_map(|scope| {
                    let cadmpeg_f3d_native::records::feature::scope::DesignScopePayload::WorkPoint(
                        Some(stored),
                    ) = scope.payload()
                    else {
                        return None;
                    };
                    let pt = crate::design::datum::position(stored)?;
                    Some((crate::record_ids::neutral_feature_id(scope), pt))
                })
                .collect(),
            datums: records
                .design_parameter_scopes
                .iter()
                .filter(|scope| {
                    matches!(
                        scope.kind(),
                        DesignFeatureKind::WorkPlane
                            | DesignFeatureKind::WorkAxis
                            | DesignFeatureKind::WorkPoint
                    )
                })
                .map(|scope| (crate::record_ids::neutral_feature_id(scope), scope))
                .collect(),
        }
    }
}

impl<'a> Read<'a> {
    pub(super) fn new(
        index: &'a Index<'a>,
        sketches: &'a sketch::Sketches,
        features: &'a BTreeSet<FeatureId>,
        scope: Scope<'a>,
    ) -> Self {
        let planar = sketches.entities.iter().filter_map(|entity| {
            Some((
                entity
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str)?,
                PickTarget::SketchEntity(entity.id.clone()),
            ))
        });
        let spatial = sketches.spatial_entities.iter().filter_map(|entity| {
            Some((
                entity
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str)?,
                PickTarget::SpatialSketchEntity(entity.id.clone()),
            ))
        });
        Self {
            index,
            features,
            scope,
            unordered_sketches: BTreeSet::new(),
            unordered_profile_entities: BTreeSet::new(),
            sketch_components: FastMap::default(),
            sketch_owner_components: FastMap::default(),
            spatial_sketch_owners: sketches
                .spatial
                .iter()
                .map(|sketch| (&sketch.id, &sketch.owner))
                .collect(),
            sketch_owners: sketches
                .records
                .iter()
                .map(|sketch| (&sketch.id, &sketch.owner))
                .collect(),
            member_owners: HashMap::new(),
            sketch_entities: unique_index(planar.chain(spatial)),
            planar_entities: &sketches.entities,
            sketch_planes: sketches
                .records
                .iter()
                .map(|record| {
                    let frame = match &record.plane {
                        SketchPlane::Placed(placed) => placed.resolved.clone(),
                        SketchPlane::Block => None,
                    };
                    (&record.id, frame)
                })
                .collect(),
            spatial_entities_by_id: sketches
                .spatial_entities
                .iter()
                .map(|entity| (&entity.id, entity))
                .collect(),
            sketches: sketches.records.iter().map(|sketch| &sketch.id).collect(),
            entity_ids: sketches.entities.iter().map(|entity| &entity.id).collect(),
            spatial_sketches: sketches.spatial.iter().map(|sketch| &sketch.id).collect(),
            spatial_entity_ids: sketches
                .spatial_entities
                .iter()
                .map(|entity| &entity.id)
                .collect(),
            tolerances: cadmpeg_ir::units::Tolerances::default(),
            held_assets: None,
            order: None,
        }
    }

    pub(super) fn bound_bodies(
        &self,
        scope: &'a DesignParameterScope,
        suffixes: impl IntoIterator<Item = u64>,
    ) -> Option<Vec<BodyId>> {
        let stream = native_stream(&scope.id)?;
        let bodies = crate::design::stored_results::bound_bodies_in_stream(
            &self.index.body_rows,
            stream,
            suffixes,
        )?;
        bodies
            .iter()
            .all(|body| self.index.bodies.contains_key(body))
            .then_some(bodies)
    }

    pub(super) fn outputs(&self, scope: &DesignParameterScope) -> Option<Vec<BodyId>> {
        self.current(scope.output_bodies.clone())
    }

    fn current(&self, bodies: Vec<BodyId>) -> Option<Vec<BodyId>> {
        let distinct = bodies.iter().collect::<BTreeSet<_>>();
        let held = |body: &&BodyId| self.index.bodies.contains_key(*body);
        (distinct.len() == bodies.len() && distinct.iter().all(held)).then_some(bodies)
    }

    pub(super) fn combine_deletes_solid(&self, scope: &DesignParameterScope) -> Option<bool> {
        self.index.combine_deletions.get(&scope.id).copied()
    }

    /// The procedural surfaces of the faces of the bodies that `scope` makes,
    /// or of the final model where the scope names no body of it.
    pub(super) fn procedural_surfaces(
        &self,
        scope: &DesignParameterScope,
    ) -> Vec<&'a ProceduralSurface> {
        match self.outputs(scope).filter(|bodies| !bodies.is_empty()) {
            Some(bodies) => bodies
                .iter()
                .filter_map(|body| self.index.body_surfaces.get(body))
                .flatten()
                .copied()
                .collect(),
            None => self.index.procedural_surfaces.iter().collect(),
        }
    }

    pub(super) fn cages(&self, ids: &[SubdId]) -> Option<Vec<SubdSurface>> {
        ids.iter()
            .map(|id| self.index.cages.get(id).map(|cage| (*cage).clone()))
            .collect()
    }

    pub(super) fn meshes(&self, scope: &'a DesignParameterScope) -> &[&'a DesignMeshBody] {
        native_stream(&scope.id)
            .and_then(|stream| self.index.meshes.get(&(stream, scope.record_index)))
            .map_or(&[], Vec::as_slice)
    }

    pub(super) fn lists_absent_mesh(&self, scope: &DesignParameterScope) -> bool {
        native_stream(&scope.id).is_some_and(|stream| {
            self.index
                .partial_meshes
                .contains(&(stream, scope.record_index))
        })
    }

    pub(super) fn inline_mesh(
        &self,
        scope: &'a DesignParameterScope,
    ) -> Option<&'a DesignInlineMesh> {
        *self
            .index
            .inline_meshes
            .get(&(native_stream(&scope.id)?, scope.record_index))?
    }

    pub(super) fn canvas(&self, scope: &'a DesignParameterScope) -> Option<&'a DesignCanvasImage> {
        *self
            .index
            .canvases
            .get(&(native_stream(&scope.id)?, scope.record_index))?
    }

    pub(super) fn decal(&self, scope: &'a DesignParameterScope) -> Option<&'a DesignDecalImage> {
        *self
            .index
            .decals
            .get(&(native_stream(&scope.id)?, scope.record_index))?
    }

    pub(super) fn image(&self, record: &str, name: &str) -> Option<&'a Asset> {
        let document = cadmpeg_f3d_native::ids::document_prefix(native_stream(record)?);
        let mut embedded = self.index.assets.iter().filter(|asset| {
            matches!(asset.content, AssetContent::Embedded { .. })
                && cadmpeg_f3d_native::ids::document_prefix(asset.id.as_str()) == document
                && asset
                    .name
                    .as_ref()
                    .is_some_and(|held| held.as_str() == name)
        });
        match (embedded.next(), embedded.next()) {
            (Some(image), None) => Some(image),
            _ => self.index.assets.iter().find(|asset| {
                asset
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str)
                    == Some(record)
            }),
        }
    }

    pub(super) fn derived_bases(
        &self,
        scope: &'a DesignParameterScope,
    ) -> Option<&DerivedBaseGroup<'a>> {
        let Some(NamedOwner::Grouped(owner)) = named_owner(scope) else {
            return None;
        };
        let key = (native_stream(&scope.id)?, owner);
        let group = self.index.derived_bases.get(&key)?;
        let (first, rest) = group.scopes.split_first()?;
        (first.id == scope.id
            && !rest.iter().any(|other| {
                self.features
                    .contains(&crate::record_ids::neutral_feature_id(other))
            }))
        .then_some(group)
    }

    /// The derive record that owns the derived base scopes of the feature of
    /// `scope`, and these scopes. `None` where the record leaves out one of them.
    pub(super) fn derived_context(
        &self,
        scope: &'a DesignParameterScope,
    ) -> Option<(&'a DesignDerivedContext, Vec<&'a DesignDerivedContextScope>)> {
        let key = (
            native_stream(&scope.id)?,
            named_owner(scope)?.record_index(),
        );
        let context = self.index.derived_contexts.get(&key)?;
        let led = context.scopes(
            self.derived_bases(scope)
                .map_or(&[scope][..], |group| &group.scopes)
                .iter()
                .map(|scope| scope.record_index),
        )?;
        Some((context.record, led))
    }

    pub(super) fn form(&self, scope: &DesignParameterScope) -> Option<BodyForm> {
        if scope.output_bodies.is_empty() {
            return BodyForm::of_kinds(scope.inserted_body_kind);
        }
        BodyForm::of_kinds(scope.output_bodies.iter().map(|output| {
            self.index
                .bodies
                .get(output)
                .map_or(BodyKind::General, |body| body.kind)
        }))
    }

    pub(super) fn scope(
        &self,
        scope: &'a DesignParameterScope,
        record: u32,
    ) -> Option<&'a DesignParameterScope> {
        *self
            .index
            .scopes
            .get(&(native_stream(&scope.id)?, record))?
    }

    fn by_scope<'s, T, S: std::hash::BuildHasher>(
        scope: &'a DesignParameterScope,
        map: &'s HashMap<(&'a str, u32), Vec<T>, S>,
    ) -> &'s [T] {
        native_stream(&scope.id)
            .and_then(|stream| map.get(&(stream, scope.record_index)))
            .map_or(&[], Vec::as_slice)
    }

    fn by_scope_record<T: Copy>(
        scope: &DesignParameterScope,
        record: u32,
        map: &HashMap<(&str, u32, u32), Option<T>>,
    ) -> Option<T> {
        let key = (native_stream(&scope.id)?, scope.record_index, record);
        *map.get(&key)?
    }

    fn has_scope_record<V>(
        scope: &DesignParameterScope,
        record: u32,
        map: &HashMap<(&str, u32, u32), V>,
    ) -> bool {
        native_stream(&scope.id)
            .is_some_and(|stream| map.contains_key(&(stream, scope.record_index, record)))
    }

    pub(super) fn precedes_if_ordered(&self, target: &FeatureId, holder: &FeatureId) -> bool {
        self.order
            .as_ref()
            .is_none_or(|order| order.precedes(target, holder))
    }

    fn named_feature(
        &self,
        scope: &DesignParameterScope,
        target: impl FnOnce(FeatureId) -> PickTarget,
    ) -> Option<Picked> {
        let id = crate::record_ids::neutral_feature_id(scope);
        self.features
            .contains(&id)
            .then(|| named(target(id), scope.record_index))
    }

    fn scope_scalar_owners(
        &self,
        scope: &'a DesignParameterScope,
    ) -> impl Iterator<Item = (u32, &'a DesignParameterOwner)> + '_ {
        scope
            .reference_members()
            .values()
            .copied()
            .filter_map(|record| Some((record, self.scalar_owner(scope, record)?)))
    }

    fn work_datum_for_identity(
        &self,
        scope: &'a DesignParameterScope,
        primary_identity: u64,
        kind: &DesignFeatureKind,
    ) -> Option<&'a DesignParameterScope> {
        let stream = native_stream(&scope.id)?;
        let record = match kind {
            DesignFeatureKind::WorkPlane => self
                .index
                .entity_scopes
                .work_plane(stream, primary_identity)?,
            DesignFeatureKind::WorkAxis => self
                .index
                .entity_scopes
                .work_axis(stream, primary_identity)?,
            DesignFeatureKind::WorkPoint => self
                .index
                .entity_scopes
                .work_point(stream, primary_identity)?,
            _ => return None,
        };
        self.scope(scope, record)
    }

    pub(super) fn groups(
        &self,
        scope: &'a DesignParameterScope,
    ) -> &[&'a DesignConstructionOperandGroup] {
        Self::by_scope(scope, &self.index.groups)
    }

    pub(super) fn group_at(
        &self,
        scope: &'a DesignParameterScope,
        record: u32,
    ) -> Option<&'a DesignConstructionOperandGroup> {
        let mut groups = self.groups(scope).iter();
        groups.find(|group| group.record_index == record).copied()
    }

    pub(super) fn group(
        &self,
        scope: &'a DesignParameterScope,
        role: DesignOperandRole,
    ) -> Option<&'a DesignConstructionOperandGroup> {
        let mut groups = self
            .groups(scope)
            .iter()
            .filter(|group| group.role() == role && !group.members().is_empty());
        let group = groups.next()?;
        groups.next().is_none().then_some(*group)
    }

    pub(super) fn entity(
        &self,
        scope: &'a DesignParameterScope,
        record: u32,
    ) -> Option<&'a DesignEntitySelectionOperand> {
        Self::by_scope_record(scope, record, &self.index.entities)
    }

    pub(super) fn sole_type(&self, stream: &str, record: u32) -> Option<&'a SegmentTypeData> {
        let rows = crate::design::decode::meta::bulk_stream_types(self.index.design_types, stream);
        let rows = rows.map(|row| &**row).enumerate();
        crate::metastream::sole_row(rows, u64::from(record)).map(|(_, row)| row)
    }

    pub(super) fn is_typed(&self, scope: &'a DesignParameterScope, record: u32) -> bool {
        self.entity(scope, record).is_some()
            || self.face(scope, record).is_some()
            || Self::has_scope_record(scope, record, &self.index.body_recipes)
    }

    pub(super) fn body_recipe(
        &self,
        scope: &'a DesignParameterScope,
        record: u32,
    ) -> Option<&'a DesignBodyRecipeOperand> {
        Self::by_scope_record(scope, record, &self.index.body_recipes)
    }

    pub(super) fn settings(
        &self,
        scope: &DesignParameterScope,
        record: Option<u32>,
    ) -> Option<&'a DesignSheetMetalSettings> {
        let stream = native_stream(&scope.id)?;
        if let Some(record) = record {
            return *self.index.settings.get(&(stream, u64::from(record)))?;
        }
        let mut owned = scope
            .reference_members()
            .values()
            .filter_map(|record| *self.index.settings.get(&(stream, u64::from(*record)))?)
            .filter(|settings| settings.owner_record_index == u64::from(scope.record_index));
        let settings = owned.next()?;
        owned.next().is_none().then_some(settings)
    }

    pub(super) fn rule(
        &self,
        scope: &DesignParameterScope,
        settings: &DesignSheetMetalSettings,
    ) -> Option<SheetMetalRuleId> {
        self.rule_record(scope, settings.rule_record_index)
    }

    pub(super) fn rule_record(
        &self,
        scope: &DesignParameterScope,
        record: u64,
    ) -> Option<SheetMetalRuleId> {
        let stream = native_stream(&scope.id)?;
        let definition = self
            .scope
            .definitions
            .get(cadmpeg_f3d_native::ids::document_prefix(stream))?;
        Some(cadmpeg_f3d_native::ids::neutral_sheet_metal_rule_id(
            definition, stream, record,
        ))
    }

    pub(super) fn face_sources(
        &self,
        scope: &DesignParameterScope,
    ) -> Vec<(u32, Option<&'a DesignSketchProfileOperand>)> {
        native_stream(&scope.id)
            .and_then(|stream| *self.index.face_sources.get(&(stream, scope.record_index))?)
            .map_or_else(Vec::new, |group| {
                group
                    .source_members
                    .iter()
                    .enumerate()
                    .map(|(ordinal, member)| {
                        let profile = group.source_profiles.get(ordinal).and_then(Option::as_ref);
                        (member.value.record_index, profile)
                    })
                    .collect()
            })
    }

    pub(super) fn trim_cells(
        &self,
        scope: &DesignParameterScope,
    ) -> Option<&'a DesignSurfaceTrimOperation> {
        *self
            .index
            .trim_cells
            .get(&(native_stream(&scope.id)?, scope.record_index))?
    }

    pub(super) fn scalar_owner(
        &self,
        scope: &'a DesignParameterScope,
        record: u32,
    ) -> Option<&'a DesignParameterOwner> {
        Self::by_scope_record(scope, record, &self.index.scalar_owners)
    }

    pub(super) fn face(
        &self,
        scope: &'a DesignParameterScope,
        record: u32,
    ) -> Option<&'a DesignFaceOperand> {
        Self::by_scope_record(scope, record, &self.index.faces)
    }

    pub(super) fn direct_faces(&self, scope: &'a DesignParameterScope) -> &[&'a DesignFaceOperand] {
        Self::by_scope(scope, &self.index.direct_faces)
    }

    pub(super) fn threads(
        &self,
        hole: &'a DesignParameterScope,
    ) -> &[(&'a DesignParameterScope, &'a DesignThreadConstruction)] {
        Self::by_scope(hole, &self.index.threads)
    }

    pub(super) fn pick(&self, scope: &'a DesignParameterScope, record: u32) -> Picked {
        let target = self.target(scope, record);
        let witness = match &target {
            None => self.witness(scope, record),
            Some(PickTarget::SketchEntity(_) | PickTarget::SpatialSketchEntity(_))
                if self.is_one_number(scope, record) =>
            {
                self.witness(scope, record)
                    .filter(|_| !self.identifies_a_design_record(scope, record))
            }
            Some(PickTarget::Native { .. }) => self.face_witness(scope, record),
            Some(_) => None,
        };
        Picked {
            witness,
            ..named(
                target.unwrap_or(PickTarget::Native { within: None }),
                record,
            )
        }
    }

    fn is_one_number(&self, scope: &'a DesignParameterScope, record: u32) -> bool {
        self.entity(scope, record).is_some_and(|selection| {
            selection.secondary().is_none() && selection.sketch_point().is_none()
        })
    }

    fn identifies_a_design_record(&self, scope: &'a DesignParameterScope, record: u32) -> bool {
        let stream = native_stream(&scope.id).and_then(cadmpeg_f3d_native::ids::stream_entry_name);
        self.entity(scope, record)
            .zip(stream)
            .and_then(|(selection, stream)| {
                self.sole_type(&stream, selection.identity_record_index())
            })
            .is_some_and(|identity| {
                identity.version == 0 && identity.is_type(TRACKED_ENTITY_IDENTITY_TYPE_GUID)
            })
    }

    pub(super) fn design_or_body_operands(&self, scope: &'a DesignParameterScope) -> BTreeSet<u32> {
        let members = self.groups(scope).iter().flat_map(|group| group.members());
        let members = members.map(|member| member.value);
        members
            .chain(scope.reference_members().values().copied())
            .filter(|record| {
                self.is_one_number(scope, *record)
                    && self.target(scope, *record).is_some()
                    && self.witness(scope, *record).is_some()
                    && !self.identifies_a_design_record(scope, *record)
            })
            .collect()
    }

    fn state_anchor(&self, scope: &DesignParameterScope, state: i64) -> Option<Anchor> {
        let bound = self.index.scope_histories.of(&scope.id);
        let committer = self
            .index
            .records
            .design_parameter_scopes
            .iter()
            .filter(|other| {
                other.id != scope.id
                    && other.history_state_id() == Some(state)
                    && self.index.scope_histories.of(&other.id) == bound
            })
            .map(crate::record_ids::neutral_feature_id)
            .find(|feature| self.features.contains(feature))?;
        Some(Anchor::Pinned(Position::After(Member::Feature(committer))))
    }

    fn face_state_anchor(
        &self,
        scope: &DesignParameterScope,
        group: &DesignConstructionOperandGroup,
    ) -> Option<Anchor> {
        let role = group.extrude_face_role()?;
        if !matches!(
            role,
            cadmpeg_f3d_native::records::topology::extrude_selection::DesignExtrudeFaceRole::Start
                | cadmpeg_f3d_native::records::topology::extrude_selection::DesignExtrudeFaceRole::Termination
        ) {
            return None;
        }
        let state = group
            .selected
            .as_ref()
            .map(|selected| selected.state_id)
            .or_else(|| scope.previous_history_state_id())?;
        let anchor = self.state_anchor(scope, state).or_else(|| {
            if role == cadmpeg_f3d_native::records::topology::extrude_selection::DesignExtrudeFaceRole::Start {
                scope
                    .previous_history_state_id()
                    .and_then(|previous| self.state_anchor(scope, previous))
            } else {
                None
            }
        })?;
        let bounded = if let Some(selected) = group
            .selected
            .as_ref()
            .filter(|selected| selects_together(selected))
        {
            selected.entity == DesignGroupEntity::Face
                && !selected.slots.is_empty()
                && group.members().iter().all(|member| {
                    self.face(scope, member.value).is_some_and(|operand| {
                        operand.recipe_kind
                            == cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind::BoundedFace
                    })
                })
        } else {
            group.members().iter().any(|member| {
                let Some(operand) = self.face(scope, member.value) else {
                    return false;
                };
                operand.recipe_kind
                    == cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind::BoundedFace
                    && operand.resolved_face_slots.len() == 1
            })
        };
        bounded.then_some(anchor)
    }

    pub(super) fn members(
        &self,
        scope: &'a DesignParameterScope,
        group: &DesignConstructionOperandGroup,
    ) -> Vec<Picked> {
        let stream = native_stream(&scope.id);
        let body_tails = if takes_body_tails(scope) {
            self.index.body_tails.as_slice()
        } else {
            &[]
        };
        group
            .members()
            .iter()
            .enumerate()
            .flat_map(|(ordinal, member)| {
                let tails = body_tails
                    .iter()
                    .filter(|tail| {
                        cadmpeg_f3d_native::ids::native_stream(&tail.tail_id) == stream
                            && tail.tail_record_index == u64::from(member.value)
                    })
                    .collect::<Vec<_>>();
                let [tail] = tails.as_slice() else {
                    let mut pick = self.pick(scope, member.value);
                    if let Some(DesignMemberEvidence::Unresolved(unresolved)) = group
                        .selected
                        .as_ref()
                        .and_then(|selected| selected.member_evidence.get(ordinal))
                        .and_then(Option::as_ref)
                    {
                        pick.resolution = Some(PickResolution::Unresolved(UnresolvedPick::new(
                            unresolved_reason(unresolved.reason),
                        )));
                    }
                    return vec![pick];
                };
                tail.nodes
                    .iter()
                    .map(|node| {
                        let creator = stream
                            .and_then(|stream| {
                                self.index
                                    .scopes
                                    .get(&(stream, node.creating_scope_record_index))
                            })
                            .and_then(|creator| *creator);
                        let holder = crate::record_ids::neutral_feature_id(scope);
                        let within = creator
                            .map(crate::record_ids::neutral_feature_id)
                            .filter(|feature| {
                                self.features.contains(feature)
                                    && self.precedes_if_ordered(feature, &holder)
                            })
                            .map(NativeOwner::Feature);
                        named(PickTarget::Native { within }, node.record_index)
                    })
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    pub(super) fn bound_move_faces(&self, feature: &FeatureId) -> Option<Vec<Picked>> {
        if let Some(scope) = self
            .index
            .records
            .design_parameter_scopes
            .iter()
            .find(|scope| crate::record_ids::neutral_feature_id(scope) == *feature)
        {
            if let Some(picks) = self.source_move_faces(scope) {
                return Some(picks);
            }
        }
        let held = self.index.history.iter().find(|held| held.id == *feature)?;
        let faces = match &held.definition.operation {
            FeatureOperation::MoveFaces(moved) => &moved.faces,
            FeatureOperation::Offset(offset) if offset.sets.len() == 1 => &offset.sets[0].faces,
            _ => return None,
        };
        match &faces.picks {
            Picks::Named(picks) => Some(picks.as_slice().to_vec()),
            Picks::Rule {
                resolved: Some(picks),
                ..
            } => Some(picks.as_slice().to_vec()),
            _ => None,
        }
    }

    /// Whether the members of `group` each state one face with its geometry, and
    /// these faces are the native faces of `picks`.
    pub(super) fn members_state(
        &self,
        scope: &'a DesignParameterScope,
        group: &DesignConstructionOperandGroup,
        picks: &[Picked],
    ) -> bool {
        let own = group
            .members()
            .iter()
            .map(|member| {
                let operand = self.face(scope, member.value)?;
                let [slot] = operand.resolved_face_slots.as_slice() else {
                    return None;
                };
                self.face_witness(scope, member.value)?;
                Some(NativeNameValue::Integers(vec![*slot]))
            })
            .collect::<Option<Vec<_>>>();
        let stated = |value: &NativeNameValue| {
            picks.iter().any(|pick| {
                pick.native
                    .as_ref()
                    .is_some_and(|name| name.value == *value)
            })
        };
        own.is_some_and(|own| {
            let distinct = own
                .iter()
                .enumerate()
                .all(|(at, value)| !own[..at].contains(value));
            distinct && own.len() == picks.len() && own.iter().all(stated)
        })
    }

    fn source_move_faces(&self, scope: &'a DesignParameterScope) -> Option<Vec<Picked>> {
        use crate::history::face_motion::FaceMotion;
        use cadmpeg_f3d_native::history_records::states::{
            histories_of_scope, unique_history_state_pair,
        };
        use cadmpeg_f3d_native::records::feature::scope::DesignScopePayload;
        let records = self.index.records;
        let current = scope.history_state_id()?;
        let scope_histories = &self.index.scope_histories;
        let previous = records.previous_state(scope, scope_histories)?;
        if scope_histories.of(&scope.id).is_none() && records.body_slots.is_populated() {
            records
                .body_slots
                .unique_history_state_pair(&scope.id, current, previous)?;
        }
        let (history, state, before) = unique_history_state_pair(
            histories_of_scope(
                scope_histories.of(&scope.id),
                records.histories_of(&scope.id),
            ),
            current,
            previous,
        )?;
        let motion = match scope.payload() {
            DesignScopePayload::MoveFace(Some(stored)) if stored.preserves_orientation() => {
                crate::history::face_motion::move_face_motion(stored.transform.as_ref())?
            }
            DesignScopePayload::OffsetFaces(Some(stored)) => FaceMotion::Offset {
                distance: cadmpeg_ir::scalar::Length::new(
                    stored.distance.get() * crate::design::parameters::DESIGN_LENGTH_TO_MILLIMETRE,
                )?,
            },
            _ => return None,
        };
        let mut groups = self
            .groups(scope)
            .iter()
            .filter(|group| group.role() == DesignOperandRole::ROLE_0X10);
        let group = groups.next()?;
        if groups.next().is_some() {
            return None;
        }
        let members = group
            .members()
            .iter()
            .map(|member| member.value)
            .collect::<Vec<_>>();
        let operands = self.direct_faces(scope).to_vec();
        let slots = crate::history::face_motion::binding::selected(
            &members, &motion, history, state, before, &operands,
        )?;
        let topology = history.topology(before)?;
        Some(
            slots
                .into_iter()
                .map(|slot| {
                    let mut pick = named(PickTarget::Native { within: None }, slot);
                    pick.witness = topology
                        .face_samples
                        .iter()
                        .find(|sample| sample.face == slot)
                        .map(selections::face_witness);
                    pick
                })
                .collect(),
        )
    }

    pub(super) fn group_selection<O: MemberOrder>(
        &self,
        scope: &'a DesignParameterScope,
        group: &DesignConstructionOperandGroup,
    ) -> Option<Selection<O>> {
        let members = self.members(scope, group);
        let selection = selections::selection(members).ok()?;
        let seeds = match selection.picks {
            Picks::Named(ref seeds) if seeds.as_slice().is_empty() => return None,
            Picks::Named(seeds) => seeds,
            _ => return None,
        };
        let picks = match Self::together(scope, group) {
            Together::Alone => Picks::Named(seeds),
            Together::Held(together) => group_picks(seeds, Some(together)),
            Together::Unheld => group_picks(seeds, None),
        };
        let at = self.face_state_anchor(scope, group).unwrap_or(selection.at);
        Some(Selection::new(at, picks))
    }

    /// What the members of `group` select together.
    pub(super) fn together<O: MemberOrder>(
        scope: &'a DesignParameterScope,
        group: &DesignConstructionOperandGroup,
    ) -> Together<O> {
        let Some(selected) = group
            .selected
            .as_ref()
            .filter(|selected| selects_together(selected))
        else {
            return Together::Alone;
        };
        selected
            .slots
            .iter()
            .map(|slot| {
                let held = Self::input(scope, selected.state_id, selected.entity, *slot)?;
                Some(Picked {
                    native: Some(held_name(selected.entity, *slot)),
                    witness: Some(held.witness.clone()),
                    ..Picked::new(PickTarget::Native { within: None })
                })
            })
            .collect::<Option<Vec<_>>>()
            .and_then(|picks| Members::new(picks).ok())
            .map_or(Together::Unheld, Together::Held)
    }

    pub(super) fn is_edge(&self, scope: &'a DesignParameterScope, record: u32) -> bool {
        Self::has_scope_record(scope, record, &self.index.edge_operands)
    }

    pub(super) fn edge_operand(
        &self,
        scope: &'a DesignParameterScope,
        record: u32,
    ) -> Option<&'a DesignEdgeOperand> {
        Self::by_scope_record(scope, record, &self.index.edge_operands)
    }

    pub(super) fn fillet_radius_groups(
        &self,
        scope: &'a DesignParameterScope,
    ) -> &[&'a DesignFilletRadiusGroup] {
        Self::by_scope(scope, &self.index.fillet_radius_groups)
    }

    pub(super) fn parameter_owner(
        &self,
        scope: &'a DesignParameterScope,
        parameter: u32,
    ) -> Option<u32> {
        self.scope_scalar_owners(scope).find_map(|(record, owner)| {
            (owner.parameter_record_index() == parameter).then_some(record)
        })
    }

    pub(super) fn places_occurrence(&self, occurrence: &OccurrenceId) -> bool {
        self.scope
            .places
            .owner(occurrence)
            .is_some_and(|owner| self.scope.spanned.contains(owner))
    }

    pub(super) fn path(
        &self,
        occurrence: &OccurrenceId,
        component: Option<&ProductDefinitionId>,
    ) -> Option<OccurrencePath> {
        self.scope
            .places
            .path(occurrence, component.unwrap_or(self.scope.definition))
    }

    fn context(
        &self,
        occurrence: &OccurrenceId,
        component: Option<&ProductDefinitionId>,
    ) -> Option<PickContext> {
        if let Some(path) = self.path(occurrence, component) {
            return Some(PickContext::Occurrence(path));
        }
        let Scope {
            definition, places, ..
        } = self.scope;
        let target = places.path(occurrence, definition)?;
        places.pick_context(definition, component, Some(target))
    }

    pub(super) fn definition(&self) -> &'a ProductDefinitionId {
        self.scope.definition
    }

    pub(super) fn limit_face(
        scope: &'a DesignParameterScope,
        group: &DesignConstructionOperandGroup,
    ) -> Option<&'a DesignExtrudeLimitFace> {
        scope
            .extrude_limit_faces()
            .iter()
            .find(|limit| limit.group_record_index == group.record_index)
    }

    /// The face of an inserted design that `target` names, with its context for
    /// an Extrude in the root component of the document.
    pub(super) fn outside_face(
        &self,
        scope: &DesignParameterScope,
        target: &DesignExtrudeOutsideTarget,
        component: Option<&ProductDefinitionId>,
    ) -> Option<(PickContext, OutsideFace<'a>)> {
        let root = self.scope.definition;
        if component.is_some_and(|component| component != root) {
            return None;
        }
        let inserted = self.scope.inserted?;
        let found = inserted.outside_face(scope, target, root, &self.tolerances)?;
        Some((self.context(found.occurrence, component)?, found))
    }

    pub(super) fn limit_reach(
        &self,
        limit: &DesignExtrudeLimitFace,
        component: Option<&ProductDefinitionId>,
        owner: Option<&ProductDefinitionId>,
    ) -> Option<LimitReach> {
        self.place_reach((&limit.own, &limit.target), component, owner)
    }

    pub(super) fn place_reach(
        &self,
        (own, target): (&DesignOccurrencePlace, &DesignOccurrencePlace),
        component: Option<&ProductDefinitionId>,
        owner: Option<&ProductDefinitionId>,
    ) -> Option<LimitReach> {
        let Scope {
            definition, places, ..
        } = self.scope;
        let own = places.named(&own.keys, definition)?;
        let target = places.named(&target.keys, definition)?;
        Some(self.reach_between(own, target, component, owner))
    }

    /// As [`Self::limit_reach`], also for an occurrence that another component
    /// holds since the pick.
    pub(super) fn profile_face_reach(
        &self,
        face: &DesignExtrudeLimitFace,
        component: Option<&ProductDefinitionId>,
        owner: Option<&ProductDefinitionId>,
    ) -> Option<LimitReach> {
        let Scope {
            definition, places, ..
        } = self.scope;
        let own = places.named_since(&face.own.keys, definition)?;
        let target = places.named_since(&face.target.keys, definition)?;
        Some(self.reach_between(own, target, component, owner))
    }

    fn reach_between(
        &self,
        own: NamedPlace<'_>,
        target: NamedPlace<'_>,
        component: Option<&ProductDefinitionId>,
        owner: Option<&ProductDefinitionId>,
    ) -> LimitReach {
        let Scope {
            definition, places, ..
        } = self.scope;
        let placement = own
            .placement
            .zip(target.placement)
            .and_then(|(own, target)| own.try_inverse_affine().ok()?.compose(target).ok());
        let home = component.unwrap_or(definition);
        let own_stated = own.definition == home;
        let own_confirmed = owner.map(|owner| own.definition == owner);
        let same_place = !own_stated || own.path == target.path;
        let context = if target.definition == home && same_place {
            None
        } else {
            let own = if own_stated {
                Some(own.path)
            } else if home == definition {
                Some(OccurrencePath(Vec::new()))
            } else {
                places.placement(home, definition).ok().flatten()
            };
            Some(self.context_between(own, target.path))
        };
        LimitReach {
            context,
            placement,
            own_confirmed,
            own_stated,
        }
    }

    fn context_between(&self, own: Option<OccurrencePath>, target: OccurrencePath) -> PickContext {
        let below = own
            .as_ref()
            .and_then(|own| target.0.strip_prefix(own.0.as_slice()))
            .map(<[_]>::to_vec);
        match below {
            Some(below) => PickContext::Occurrence(OccurrencePath(below)),
            None => PickContext::InContext {
                assembly: DefinitionRef::new(self.scope.definition.clone()),
                own,
                target: (!target.0.is_empty()).then_some(target),
            },
        }
    }

    pub(super) fn picked_sketch<'p>(&self, pick: &'p Picked) -> Option<&'p SketchId>
    where
        'a: 'p,
    {
        match &pick.target {
            PickTarget::Sketch(sketch)
            | PickTarget::SketchRegion { sketch, .. }
            | PickTarget::Native {
                within: Some(NativeOwner::Sketch(sketch)),
            } => Some(sketch),
            PickTarget::SketchEntity(id) => self
                .planar_entities
                .iter()
                .find(|entity| entity.id == *id)
                .map(|entity| &entity.sketch),
            _ => None,
        }
    }

    pub(super) fn place_stands(
        &self,
        places: &DesignProfilePlaces,
        (component, source): (Option<&ProductDefinitionId>, Option<&ProductDefinitionId>),
        agree: fn(Transform, Transform) -> bool,
    ) -> bool {
        let Scope {
            definition,
            places: held,
            ..
        } = self.scope;
        let (Some(picked), Some(own), Some(sources)) = (
            places.source.placement_in(&places.own),
            held.present_placements(&places.own.keys, component, definition),
            held.present_placements(&places.source.keys, source, definition),
        ) else {
            return false;
        };
        own.iter().all(|own| {
            own.try_inverse_affine().is_ok_and(|inverse| {
                sources.iter().all(|source| {
                    inverse
                        .compose(*source)
                        .is_ok_and(|present| agree(present, picked))
                })
            })
        })
    }

    pub(super) fn profiles_stand(
        &self,
        stored: &[DesignProfilePlaces],
        component: Option<&ProductDefinitionId>,
        picks: &[Picked],
        agree: fn(Transform, Transform) -> bool,
    ) -> bool {
        let stands = |places: &DesignProfilePlaces, sketch: Option<&ProductDefinitionId>| {
            self.place_stands(places, (component, sketch), agree)
        };
        let elsewhere = picks
            .iter()
            .map(|pick| {
                self.picked_sketch(pick)
                    .and_then(|sketch| self.sketch_components.get(sketch))
            })
            .filter(|sketch| component.is_none() || *sketch != component)
            .collect::<Vec<_>>();
        if elsewhere.is_empty() {
            return stored.iter().all(|places| stands(places, None));
        }
        stored
            .iter()
            .all(|places| elsewhere.iter().any(|sketch| stands(places, *sketch)))
            && elsewhere
                .iter()
                .all(|sketch| stored.iter().any(|places| stands(places, *sketch)))
    }

    pub(super) fn profile_reach(
        &self,
        places: &DesignProfilePlaces,
        component: Option<&ProductDefinitionId>,
        picks: &[Picked],
    ) -> Option<ProfileReach> {
        let Scope {
            definition,
            places: held,
            ..
        } = self.scope;
        let own = held.named_since(&places.own.keys, definition)?;
        let source = held.named_since(&places.source.keys, definition)?;
        let holds = |pick: &Picked| {
            self.picked_sketch(pick).is_some_and(|sketch| {
                self.sketch_components.get(sketch).unwrap_or(definition) == source.definition
            })
        };
        if own.definition != component.unwrap_or(definition) || !picks.iter().all(holds) {
            return None;
        }
        let present = own
            .placement
            .zip(source.placement)
            .and_then(|(own, source)| own.try_inverse_affine().ok()?.compose(source).ok());
        Some(ProfileReach {
            context: self.context_between(Some(own.path), source.path),
            picked: places.source.placement_in(&places.own)?,
            present,
        })
    }

    /// Whether each of `picks` names a planar Sketch that states its component:
    /// the model owner of the Sketch reads and belongs to the span of the scope.
    pub(super) fn sketches_state_component(&self, picks: &[Picked]) -> bool {
        picks.iter().all(|pick| {
            self.picked_sketch(pick)
                .and_then(|sketch| self.sketch_components.get(sketch))
                .is_some_and(|component| self.scope.spanned.contains(component))
        })
    }

    /// Whether the two paths of `places` lead to the model owner of `scope` and
    /// to the model owner of the Sketch of each of `picks`, in the document of
    /// `scope`. `None` where a path or an owner does not read and nothing
    /// contradicts the paths. A pick that names no Sketch contradicts them.
    pub(super) fn member_places_confirmed(
        &self,
        scope: &DesignParameterScope,
        places: &DesignProfilePlaces,
        owner: Option<&ProductDefinitionId>,
        picks: &[Picked],
    ) -> Option<bool> {
        let sketches = picks
            .iter()
            .map(|pick| self.picked_sketch(pick))
            .collect::<Option<Vec<_>>>();
        let Some(sketches) = sketches else {
            return Some(false);
        };
        let document = cadmpeg_f3d_native::ids::document_prefix(&scope.id);
        let root = self.scope.definitions.get(document)?;
        let held = self.scope.places;
        let leads = |keys: &[DesignOccurrenceKey], owner: Option<&ProductDefinitionId>| {
            Some(held.named_since(keys, root)?.definition == owner?)
        };
        let sketches = sketches
            .into_iter()
            .map(|sketch| leads(&places.source.keys, self.sketch_components.get(sketch)));
        let led = std::iter::once(leads(&places.own.keys, owner))
            .chain(sketches)
            .collect::<Vec<_>>();
        if led.contains(&Some(false)) {
            return Some(false);
        }
        (!led.contains(&None)).then_some(true)
    }

    pub(super) fn combine_tools(
        &self,
        (feature, scope): (&FeatureId, &'a DesignParameterScope),
        operation: &DesignCombineOperation,
        component: Option<&ProductDefinitionId>,
        losses: &mut Vec<LossNote>,
    ) -> Vec<Picked> {
        let mut picks = operation
            .tools
            .iter()
            .map(|tool| self.pick(scope, tool.record_index))
            .collect::<Vec<_>>();
        let context = |occurrence: &OccurrenceId| self.context(occurrence, component);
        losses.extend(combine_tools::refusal(feature, operation).or_else(|| {
            match self.scope.inserted {
                Some(inserted) => inserted.state((feature, scope), operation, context, &mut picks),
                None => combine_tools::absent(feature, operation, &picks, self.held_assets),
            }
        }));
        for (pick, tool) in picks.iter_mut().zip(operation.tools.iter()) {
            let entity = scope
                .combine_tool_entities
                .iter()
                .find(|entity| entity.record_index == tool.record_index);
            let record = tool.record_index;
            let reach = match entity {
                Some(entity) => self.tool_reach(entity, component).map(Some),
                None => self.recipe_tool_reach(scope, component, record),
            };
            match reach {
                Ok(None) => {}
                Ok(Some(reach)) => {
                    pick.context = reach.context;
                    if !reach.stands {
                        losses.push(F3dLossCode::FeatureDesignOperandOmitted.note(format!(
                            "Combine {feature}: the components of the Combine and of its tool {record} stood in another relative place at the pick; the pick states the present occurrence, and the design omits the earlier place"
                        )));
                    }
                }
                Err(reason) => {
                    losses.push(F3dLossCode::FeatureOccurrencePathUnresolved.note(format!(
                        "Combine {feature}: {reason}; the occurrence that supplies the tool {record} is not stated"
                    )));
                }
            }
        }
        picks
    }

    fn tool_reach(
        &self,
        entity: &DesignCombineToolEntity,
        component: Option<&ProductDefinitionId>,
    ) -> Result<OperandReach, &'static str> {
        let Scope {
            definition,
            places: held,
            ..
        } = self.scope;
        let located = entity
            .located
            .as_ref()
            .ok_or("the locators of a tool do not read")?;
        if entity.is_located_elsewhere() {
            return Err(LOCATED_ELSEWHERE);
        }
        let own = held.named_since(&located.places.own.keys, definition);
        let tool = held.named_since(&located.places.source.keys, definition);
        let (own, tool) = own
            .zip(tool)
            .ok_or("the design holds no occurrence that the locators of a tool name")?;
        let reach = self.reach_between(own, tool, component, None);
        let picked = located.places.source.placement_in(&located.places.own);
        Ok(OperandReach {
            context: reach.context,
            stands: reach
                .placement
                .zip(picked)
                .is_some_and(|(present, picked)| agree(present, picked)),
        })
    }

    /// The component of the tool `record` of a `Combine` that a body recipe
    /// names, as [`Self::body_tool_reach`] gives it.
    fn recipe_tool_reach(
        &self,
        scope: &'a DesignParameterScope,
        component: Option<&ProductDefinitionId>,
        record: u32,
    ) -> Result<Option<OperandReach>, &'static str> {
        let Some(reach) = self.body_tool_reach(scope, component, record) else {
            return Ok(None);
        };
        let located = crate::history::combine_tools::combine_tool_places(scope, record);
        let held = self.body_recipe(scope, record);
        if located.zip(held).is_some_and(|(located, held)| {
            let (located, held) = (located.context_id.as_str(), held.context_id.as_str());
            !located.eq_ignore_ascii_case(held)
        }) {
            return Err(LOCATED_ELSEWHERE);
        }
        if !is_placed(reach.context.as_ref()) {
            return Err("no single occurrence path places the component of a tool");
        }
        Ok(Some(OperandReach {
            stands: reach.stands || located.is_none(),
            ..reach
        }))
    }

    pub(super) fn component(
        &self,
        occurrence: &OccurrenceId,
        component: Option<&ProductDefinitionId>,
    ) -> Option<Picked> {
        self.path(occurrence, component).map(component_pick)
    }

    /// The component-mirror item that is one operation with its step `scope`.
    pub(super) fn mirror_item(
        &self,
        scope: &DesignParameterScope,
    ) -> Option<&'a super::component_mirror::Item<'a>> {
        self.index.mirrors.of_step(scope)
    }

    /// The pick of the component `occurrence` in a feature of `component`, and
    /// the placement there of the component that contains it. The occurrence
    /// keys `keys` lead to it and tell the placements of its container apart.
    pub(super) fn held_component(
        &self,
        keys: &[DesignOccurrenceKey],
        occurrence: &OccurrenceId,
        component: Option<&'a ProductDefinitionId>,
    ) -> Option<(Picked, Option<Transform>)> {
        let Scope {
            definition, places, ..
        } = self.scope;
        let owner = component.unwrap_or(definition);
        let last = StepRef::Occurrence(occurrence.clone());
        let named = (0..keys.len()).find_map(|from| {
            let keys = keys.get(from..)?;
            let (_, above) = keys.split_last()?;
            let named = places.named(keys, owner)?;
            if named.path.0.last()?.occurrence != last {
                return None;
            }
            Some((named.path, places.named(above, owner)?.placement))
        });
        let (path, placement) = match named {
            Some(named) => named,
            None => (
                places.path(occurrence, owner)?,
                places.holder_placement(occurrence, owner),
            ),
        };
        Some((component_pick(path), placement))
    }

    pub(super) fn datum(&self, plane: &DesignParameterScope) -> Option<Picked> {
        self.named_feature(plane, |feature| PickTarget::Datum {
            feature,
            part: None,
        })
    }

    /// The construction or origin entity at record `identity` of the stream of
    /// `scope`, and its context where another component than `component`
    /// holds it.
    pub(super) fn datum_entity(
        &self,
        (holder, scope): (&FeatureId, &'a DesignParameterScope),
        identity: u32,
        component: Option<&ProductDefinitionId>,
        types: &mut SoleTypes<'a>,
    ) -> Option<(PickTarget, Option<PickContext>)> {
        let record = u64::from(identity);
        let datum = [
            DesignFeatureKind::WorkPlane,
            DesignFeatureKind::WorkAxis,
            DesignFeatureKind::WorkPoint,
        ]
        .iter()
        .find_map(|kind| self.work_datum_for_identity(scope, record, kind));
        if let Some(datum) = datum {
            let feature = crate::record_ids::neutral_feature_id(datum);
            if !self.precedes_if_ordered(&feature, holder) {
                return None;
            }
            let own = component.unwrap_or(self.scope.definition);
            let context = if datum.product_owner == scope.product_owner
                || self.datum_component(datum) == Some(own)
            {
                None
            } else {
                Some(self.datum_context(datum, component)?)
            };
            return Some((self.datum(datum)?.target, context));
        }
        let in_root = component.is_none_or(|own| own == self.scope.definition);
        let origin = |record| {
            self.origin_entity(scope, record)
                .or_else(|| self.root_origin_entity(scope, record).filter(|_| in_root))
                .map(|entity| (entity, None))
                .or_else(|| {
                    let (entity, context) = self.origin_elsewhere(scope, record, component)?;
                    Some((entity, Some(context)))
                })
        };
        if let Some((entity, context)) = origin(record) {
            return Some((principal(entity), context));
        }
        let (OriginEntity::Axis(0), context) = origin(record.checked_add(1)?)? else {
            return None;
        };
        let stream =
            native_stream(&scope.id).and_then(cadmpeg_f3d_native::ids::stream_entry_name)?;
        let row = types
            .entry(stream)
            .or_insert_with_key(|stream| {
                let types = self.index.design_types;
                let rows = crate::design::decode::meta::bulk_stream_types(types, stream);
                crate::metastream::sole_types(rows.map(|row| &**row))
            })
            .get(&record)?;
        (row.version == 0 && row.is_type(ORIGIN_POINT_TYPE_GUID)).then_some((
            PickTarget::Principal {
                entity: PrincipalEntity::Origin,
                container: None,
            },
            context,
        ))
    }

    pub(super) fn feature(&self, feature: &DesignParameterScope) -> Option<Picked> {
        self.named_feature(feature, PickTarget::FeatureResult)
    }

    pub(super) fn sketch_entity(&self, id: &str) -> Option<PickTarget> {
        self.sketch_entities.get(id)?.clone()
    }

    /// The sketch point at `record` of the Design stream that holds `scope`.
    pub(super) fn sketch_point_record_target(
        &self,
        scope: &DesignParameterScope,
        record: u32,
    ) -> Option<PickTarget> {
        let point = (*self
            .index
            .points_by_record
            .get(&(native_stream(&scope.id)?, record))?)?;
        self.sketch_entity(&point.id)
    }

    pub(super) fn sketch_curve_target(
        &self,
        scope: &'a DesignParameterScope,
        sketch_placement_record: u64,
        curve_identity: u64,
        holder: &FeatureId,
    ) -> Option<PickTarget> {
        let stream = native_stream(&scope.id)?;
        let owner = u32::try_from(sketch_placement_record).ok()?;
        let placement = (*self
            .index
            .sketch_placements
            .get(&(stream, sketch_placement_record))?)?;
        if let Some(sketch_scope_index) = placement.scope_record_index {
            let sketch_scope = self.scope(scope, sketch_scope_index)?;
            let sketch_feature = crate::record_ids::neutral_feature_id(sketch_scope);
            if !self.precedes_if_ordered(&sketch_feature, holder) {
                return None;
            }
        }
        let curve = self
            .index
            .curves
            .sole(crate::design::sketch_curves::CurveName {
                stream,
                owner,
                primary: curve_identity,
                secondary: None,
            })?;
        self.sketch_entity(&curve.id)
    }

    pub(super) fn sketch_line(&self, target: &PickTarget) -> Option<[cadmpeg_ir::math::Point3; 2]> {
        let PickTarget::SketchEntity(id) = target else {
            return None;
        };
        let curves = self.planar_curves(&[id])?;
        let [PlanarCurve::Line { start, end }] = curves.as_slice() else {
            return None;
        };
        let entity = self
            .planar_entities
            .iter()
            .find(|entity| &entity.id == id)?;
        let frame = self.sketch_planes.get(&entity.sketch)?.as_ref()?;
        Some([start, end].map(|point| frame.model_point(point.get())))
    }

    pub(super) fn spatial_curves_normal(&self, picks: &[Picked]) -> Option<UnitVector3> {
        let mut normals = picks.iter().map(|pick| self.spatial_curve_normal(pick));
        let normal = normals.next()??;
        normals.all(|other| other == Some(normal)).then_some(normal)
    }

    pub(super) fn sketch_curve_record_target(
        &self,
        scope: &'a DesignParameterScope,
        identity: u64,
        holder: &FeatureId,
    ) -> Option<PickTarget> {
        let record = u32::try_from(identity).ok()?;
        let curve = (*self
            .index
            .curves_by_record
            .get(&(native_stream(&scope.id)?, record))?)?;
        self.sketch_curve_target(
            scope,
            u64::from(curve.owner_reference?),
            curve.primary_id.get(),
            holder,
        )
    }

    fn spatial_curve_normal(&self, pick: &Picked) -> Option<UnitVector3> {
        let PickTarget::SpatialSketchEntity(entity) = &pick.target else {
            return None;
        };
        let sketch = &self.spatial_entities_by_id.get(entity)?.sketch;
        self.index
            .sketch_placements
            .values()
            .flatten()
            .find(|placement| crate::record_ids::neutral_spatial_sketch_id(placement) == *sketch)?
            .normal()
    }

    pub(super) fn planar_curves(&self, ids: &[&SketchEntityId]) -> Option<Vec<&'a PlanarCurve>> {
        ids.iter()
            .map(|id| {
                let entity = self
                    .planar_entities
                    .iter()
                    .find(|entity| entity.id == **id)?;
                match &entity.definition {
                    EntityDefinition::Free(curve) => Some(curve),
                    EntityDefinition::Defined { form, solved } => {
                        matches!(**form, EntityForm::Derived(_))
                            .then_some(solved.as_ref())
                            .flatten()
                    }
                }
            })
            .collect()
    }

    pub(super) fn in_one_sketch(&self, ids: &[&SketchEntityId]) -> bool {
        let mut sketches = ids.iter().map(|id| {
            self.planar_entities
                .iter()
                .find(|entity| entity.id == **id)
                .map(|entity| &entity.sketch)
        });
        let first = sketches.next().flatten();
        first.is_some() && sketches.all(|sketch| sketch == first)
    }

    fn target(&self, scope: &'a DesignParameterScope, record: u32) -> Option<PickTarget> {
        let stream = native_stream(&scope.id)?;
        if let Some(selection) = Self::by_scope_record(scope, record, &self.index.profile_curves) {
            return self.within(stream, selection.owner_text.parse().ok()?);
        }
        let selection = self.entity(scope, record)?;
        if let Some((owner, point)) = selection.sketch_point() {
            let point = (*self.index.points.get(&(stream, owner, point))?)?;
            return self.sketch_entity(&point.id);
        }
        let Some(secondary) = selection.secondary() else {
            return match self
                .work_plane(scope, selection)
                .or_else(|| self.work_point(scope, selection))
                .or_else(|| self.work_axis(scope, selection.primary_identity))
            {
                Some(datum) => self.datum(datum).map(|pick| pick.target),
                None => self
                    .origin_entity(scope, selection.primary_identity)
                    .map(principal)
                    .or_else(|| {
                        if !selection.is_compact_three_record() {
                            return None;
                        }
                        let record = u32::try_from(selection.primary_identity).ok()?;
                        let curve = (*self.index.curves_by_record.get(&(stream, record))?)?;
                        if let Some(owner) = curve.owner_reference {
                            if let Some(Some(owner_scope)) = self.index.scopes.get(&(stream, owner))
                            {
                                let target = crate::record_ids::neutral_feature_id(owner_scope);
                                let holder = crate::record_ids::neutral_feature_id(scope);
                                if !self.precedes_if_ordered(&target, &holder) {
                                    return None;
                                }
                            }
                        }
                        self.sketch_entity(&curve.id)
                    }),
            };
        };
        self.owned_curve(
            stream,
            selection.primary_identity,
            secondary.identity.value,
            secondary.curve_identity.map(|identity| identity.value),
        )
    }

    fn owned_curve(
        &self,
        stream: &'a str,
        sketch: u64,
        primary: u64,
        secondary: Option<u64>,
    ) -> Option<PickTarget> {
        let owner = u32::try_from(sketch).ok()?;
        let name = crate::design::sketch_curves::CurveName {
            stream,
            owner,
            primary,
            secondary,
        };
        self.index
            .curves
            .sole(name)
            .and_then(|curve| self.sketch_entity(&curve.id))
            .or_else(|| self.within(stream, sketch))
    }

    /// The axis of the sketch curve `target`, and whether the curve is a line,
    /// where each of them reads.
    fn curve_axis(&self, target: &PickTarget) -> (Option<AxisValue>, Option<bool>) {
        let curve = match target {
            PickTarget::SketchEntity(id) => self.planar_entity_curve(id),
            PickTarget::SpatialSketchEntity(id) => {
                let solved = self
                    .spatial_entities_by_id
                    .get(id)
                    .and_then(|entity| entity.definition.solved_curve());
                let line = solved.and_then(|curve| match curve {
                    SpatialCurve::Bounded(curve) => match &curve.carrier {
                        InlineCurve::Line(line) => Some(AxisValue {
                            origin: line.origin(),
                            direction: line.direction(),
                        }),
                        _ => None,
                    },
                    SpatialCurve::Point(_) => None,
                });
                return (line.clone(), solved.map(|_| line.is_some()));
            }
            _ => None,
        };
        let axis = curve.and_then(|(sketch, curve)| self.placed_axis(sketch, curve));
        let straight = curve.map(|(_, curve)| matches!(curve, PlanarCurve::Line { .. }));
        (axis, straight)
    }

    fn planar_entity_curve(&self, id: &SketchEntityId) -> Option<(&'a SketchId, &'a PlanarCurve)> {
        let entity = self
            .planar_entities
            .iter()
            .find(|entity| entity.id == *id)?;
        Some((&entity.sketch, entity.definition.solved_curve()?))
    }

    /// The only line of the Sketch `sketch` that lies on `axis`.
    pub(super) fn sole_line_on(
        &self,
        sketch: &SketchId,
        axis: &AxisValue,
    ) -> Option<SketchEntityId> {
        let mut lines = self.planar_entities.iter().filter(|entity| {
            let curve = entity.definition.solved_curve();
            entity.sketch == *sketch
                && curve
                    .filter(|curve| matches!(curve, PlanarCurve::Line { .. }))
                    .and_then(|curve| self.placed_axis(sketch, curve))
                    .is_some_and(|line| {
                        same_axis_line_within(
                            (line.origin.get(), line.direction),
                            (axis.origin.get(), axis.direction),
                            self.tolerances.linear.get(),
                        )
                    })
        });
        let line = lines.next()?;
        lines.next().is_none().then(|| line.id.clone())
    }

    /// The direction of the work axis that `pick` names.
    pub(super) fn datum_direction(&self, pick: &Picked) -> Option<Vector3> {
        let PickTarget::Datum { feature, .. } = &pick.target else {
            return None;
        };
        let axis = self
            .index
            .records
            .design_parameter_scopes
            .iter()
            .filter(|scope| scope.kind() == DesignFeatureKind::WorkAxis)
            .find(|scope| crate::record_ids::neutral_feature_id(scope) == *feature)?;
        crate::design::datum::axis::direction(axis).map(Vector3::from)
    }

    fn placed_axis(&self, sketch: &SketchId, curve: &PlanarCurve) -> Option<AxisValue> {
        let frame = self.sketch_planes.get(sketch)?.as_ref()?;
        let place = |point: cadmpeg_ir::math::Point2| FinitePoint3::new(frame.model_point(point));
        match curve {
            PlanarCurve::Circle { center, .. } | PlanarCurve::Arc { center, .. } => {
                Some(AxisValue {
                    origin: place(center.get())?,
                    direction: frame.z_axis,
                })
            }
            PlanarCurve::Line { start, end } => {
                let (start, end) = (place(start.get())?, place(end.get())?);
                Some(AxisValue {
                    origin: start,
                    direction: UnitVector3::normalized(end.get().vector_from(start.get()))?,
                })
            }
            _ => None,
        }
    }

    /// The axis or sketch curve that `entity` names, for a pattern of `component`.
    pub(super) fn axis_entity(
        &self,
        scope: &'a DesignParameterScope,
        entity: &DesignPatternAxisEntity,
        component: Option<&ProductDefinitionId>,
    ) -> Option<NamedAxis> {
        let stream = native_stream(&scope.id)?;
        let identity = entity.identity.value;
        if let Some(curve) = entity.curve {
            let target = self.owned_curve(
                stream,
                identity,
                curve.value,
                entity.curve_secondary.map(|secondary| secondary.value),
            )?;
            let holder = self
                .index
                .sketch_placements
                .get(&(stream, identity))
                .copied()
                .flatten()
                .and_then(|placement| self.scope(scope, placement.scope_record_index?));
            let (line, straight) = self.curve_axis(&target);
            return Some(NamedAxis {
                straight,
                ..self.held_axis(scope, (target, line), holder, component)
            });
        }
        if let Some(axis) = self.origin_axis(scope, identity) {
            return Some(NamedAxis {
                own_origin: true,
                ..NamedAxis::new(principal(OriginEntity::Axis(axis)), Some(origin_line(axis)))
            });
        }
        if let Some((OriginEntity::Axis(axis), home)) = self.origin_home(scope, identity) {
            let line = origin_line(axis);
            return Some(NamedAxis {
                holder: self.holder(scope, home, component, Some(&line)),
                ..NamedAxis::new(principal(OriginEntity::Axis(axis)), Some(line))
            });
        }
        let axis = self.work_axis_for_identity(scope, identity)?;
        let line = crate::design::datum::axis::solved_line(axis);
        let target = self.datum(axis)?.target;
        Some(self.held_axis(scope, (target, line), Some(axis), component))
    }

    /// The axis or sketch curve that the direction of the pattern `holder`
    /// names. The type table lists a work axis as an axis, the feature that makes
    /// the entity precedes the pattern, and the component of the entity reads.
    pub(super) fn direction_entity(
        &self,
        scope: &'a DesignParameterScope,
        entity: &DesignPatternAxisEntity,
        component: Option<&ProductDefinitionId>,
        holder: &FeatureId,
    ) -> Option<NamedAxis> {
        let axis = self.axis_entity(scope, entity, component)?;
        let listed = !matches!(axis.target, PickTarget::Datum { .. })
            || self.work_axis(scope, entity.identity.value).is_some();
        let ordered = axis
            .feature
            .as_ref()
            .is_none_or(|feature| self.precedes_if_ordered(feature, holder));
        let held = !matches!(axis.holder, AxisHolder::Unread);
        (listed && ordered && held).then_some(axis)
    }

    /// The entity `target` with the line `line` that the feature `maker` makes,
    /// for a pattern of `component`.
    fn held_axis(
        &self,
        scope: &DesignParameterScope,
        (target, line): (PickTarget, Option<AxisValue>),
        maker: Option<&DesignParameterScope>,
        component: Option<&ProductDefinitionId>,
    ) -> NamedAxis {
        let sketch_owner = self.sketch_owner(&target);
        let holder = if maker.is_some_and(|maker| maker.product_owner == scope.product_owner) {
            AxisHolder::Own
        } else {
            let home = maker
                .and_then(|maker| self.owner_component(maker))
                .or_else(|| self.sketch_owner_components.get(sketch_owner?));
            match home {
                Some(home) => self.holder(scope, home, component, line.as_ref()),
                None if self.scope.spanned.len() == 1 => AxisHolder::Own,
                None => AxisHolder::Unread,
            }
        };
        let feature = maker
            .map(crate::record_ids::neutral_feature_id)
            .or_else(|| sketch_owner.cloned());
        NamedAxis {
            holder,
            feature,
            ..NamedAxis::new(target, line)
        }
    }

    /// The feature that makes the sketch of the sketch curve `target`.
    fn sketch_owner(&self, target: &PickTarget) -> Option<&'a FeatureId> {
        match target {
            PickTarget::SketchEntity(id) => {
                let entity = self.planar_entities.iter().find(|held| held.id == *id)?;
                self.sketch_owners.get(&entity.sketch).copied()
            }
            PickTarget::SpatialSketchEntity(id) => {
                let entity = self.spatial_entities_by_id.get(id)?;
                self.spatial_sketch_owners.get(&entity.sketch).copied()
            }
            _ => None,
        }
    }

    /// The component that owns the feature `scope`.
    fn owner_component(&self, scope: &DesignParameterScope) -> Option<&'a ProductDefinitionId> {
        match scope.product_owner.as_ref()? {
            DesignScopeOwner::Component(id) => self
                .scope
                .spanned
                .get(id)
                .or_else(|| self.datum_component(scope)),
            DesignScopeOwner::Document => {
                let document = cadmpeg_f3d_native::ids::document_prefix(native_stream(&scope.id)?);
                self.scope.definitions.get(document)
            }
        }
    }

    /// The component `home`, which holds an entity with the line `line`, as the
    /// pattern `scope` of `component` sees it.
    fn holder(
        &self,
        scope: &DesignParameterScope,
        home: &ProductDefinitionId,
        component: Option<&ProductDefinitionId>,
        line: Option<&AxisValue>,
    ) -> AxisHolder {
        let stated = component.unwrap_or(self.scope.definition);
        let own = self.owner_component(scope).unwrap_or(stated);
        if home == own {
            return AxisHolder::Own;
        }
        let context = self.component_context(home, component);
        if context.is_none() && home != stated {
            return AxisHolder::Unread;
        }
        AxisHolder::Other {
            context,
            line: line.and_then(|line| self.moved_line(line, home, own)),
        }
    }

    /// `line` of the component `home`, in the frame of `component`.
    fn moved_line(
        &self,
        line: &AxisValue,
        home: &ProductDefinitionId,
        component: &ProductDefinitionId,
    ) -> Option<AxisValue> {
        let Scope {
            definition, places, ..
        } = self.scope;
        let place = places.between(home, component, definition)?;
        Some(AxisValue {
            origin: place.apply_point(line.origin.get())?,
            direction: UnitVector3::normalized(
                place.apply_vector(*line.direction.as_raw())?.get(),
            )?,
        })
    }

    /// The work plane that the persistent identity `primary_identity` names.
    pub(super) fn work_plane_for_identity(
        &self,
        scope: &'a DesignParameterScope,
        primary_identity: u64,
    ) -> Option<&'a DesignParameterScope> {
        self.work_datum_for_identity(scope, primary_identity, &DesignFeatureKind::WorkPlane)
    }

    fn work_plane(
        &self,
        scope: &'a DesignParameterScope,
        selection: &DesignEntitySelectionOperand,
    ) -> Option<&'a DesignParameterScope> {
        self.work_plane_for_identity(scope, selection.primary_identity)
    }

    fn work_point(
        &self,
        scope: &'a DesignParameterScope,
        selection: &DesignEntitySelectionOperand,
    ) -> Option<&'a DesignParameterScope> {
        self.work_datum_for_identity(
            scope,
            selection.primary_identity,
            &DesignFeatureKind::WorkPoint,
        )
    }

    pub(super) fn point_position(&self, selection: &OrderedSelection) -> Option<FinitePoint3> {
        let Picks::Named(picks) = &selection.picks else {
            return None;
        };
        let [pick] = picks.as_slice() else {
            return None;
        };
        match &pick.target {
            PickTarget::SketchEntity(entity_id) => {
                let entity = self
                    .planar_entities
                    .iter()
                    .find(|entity| &entity.id == entity_id)?;
                let curve = entity.definition.solved_curve()?;
                let PlanarCurve::Point(pt2) = curve else {
                    return None;
                };
                let frame = self.sketch_planes.get(&entity.sketch)?.as_ref()?;
                FinitePoint3::new(frame.model_point(pt2.get()))
            }
            PickTarget::SpatialSketchEntity(entity_id) => {
                let entity = self.spatial_entities_by_id.get(entity_id)?;
                let curve = entity.definition.solved_curve()?;
                let SpatialCurve::Point(pt3) = curve else {
                    return None;
                };
                Some(*pt3)
            }
            PickTarget::Datum { feature, .. } => self.index.work_points.get(feature).copied(),
            _ => pick.witness.as_ref().and_then(|witness| witness.point),
        }
    }

    pub(super) fn line_direction(&self, pick: &Picked) -> Option<Vector3> {
        if pick.context.is_some() {
            return None;
        }
        match &pick.target {
            PickTarget::Principal {
                entity,
                container: None,
            } => match entity {
                PrincipalEntity::XAxis => Some(UnitVector3::X_AXIS.into()),
                PrincipalEntity::YAxis => Some(UnitVector3::Y_AXIS.into()),
                PrincipalEntity::ZAxis => Some(UnitVector3::Z_AXIS.into()),
                _ => None,
            },
            PickTarget::SketchEntity(id) => {
                let entity = self
                    .planar_entities
                    .iter()
                    .find(|entity| &entity.id == id)?;
                let curve = entity.definition.solved_curve()?;
                let PlanarCurve::Line { start, end } = curve else {
                    return None;
                };
                let frame = self.sketch_planes.get(&entity.sketch)?.as_ref()?;
                let (start, end) = (start.get(), end.get());
                (frame.x_axis.as_raw().scale(end.u - start.u)
                    + frame.y_axis.as_raw().scale(end.v - start.v))
                .unit()
            }
            _ => {
                let [start, end] = pick.witness.as_ref()?.endpoints?;
                let (start, end) = (start.get(), end.get());
                end.vector_from(start).unit()
            }
        }
    }

    pub(super) fn origin_entity(
        &self,
        scope: &DesignParameterScope,
        identity: u64,
    ) -> Option<OriginEntity> {
        let stream = native_stream(&scope.id)?;
        if let Some(entity) = self
            .index
            .origins
            .get(stream)
            .and_then(|origins| origins.get(&identity))
            .copied()
        {
            return Some(entity);
        }
        let component = scope_component_uuid(scope)?;
        self.index
            .component_origins
            .get(stream)?
            .get(&component)?
            .get(&identity)
            .copied()
    }

    /// The root component is the own component of a scope of the document.
    pub(super) fn is_foreign_origin_plane(
        &self,
        scope: &'a DesignParameterScope,
        record: u32,
    ) -> bool {
        let (Some(stream), Some(selection)) =
            (native_stream(&scope.id), self.entity(scope, record))
        else {
            return false;
        };
        let identity = selection.primary_identity;
        let own = self.origin_entity(scope, identity).or_else(|| {
            matches!(scope.product_owner, Some(DesignScopeOwner::Document))
                .then(|| self.root_origin_entity(scope, identity))
                .flatten()
        });
        matches!(
            self.index.origin_summary.classify(stream, identity),
            OriginClassification::Origin(OriginEntity::Plane(_))
        ) && own.is_none()
    }

    pub(super) fn root_origin_entity(
        &self,
        scope: &DesignParameterScope,
        identity: u64,
    ) -> Option<OriginEntity> {
        let stream = native_stream(&scope.id)?;
        let root_uuid = self.index.root_component_uuids.get(stream)?;
        self.index
            .component_origins
            .get(stream)?
            .get(root_uuid)?
            .get(&identity)
            .copied()
    }

    pub(super) fn in_root_component(&self, scope: &DesignParameterScope) -> bool {
        let owner = scope_component_uuid(scope);
        let root =
            native_stream(&scope.id).and_then(|stream| self.index.root_component_uuids.get(stream));
        owner.is_some() && owner.as_ref() == root
    }

    fn component_context(
        &self,
        home: &ProductDefinitionId,
        component: Option<&ProductDefinitionId>,
    ) -> Option<PickContext> {
        let Scope {
            definition, places, ..
        } = self.scope;
        let own = component.unwrap_or(definition);
        if home == own {
            return None;
        }
        let whole = |definition: &ProductDefinitionId| DefinitionRef::new(definition.clone());
        let Ok(target) = places.placement(home, definition) else {
            return Some(PickContext::Definition(whole(home)));
        };
        if let Ok(Some(below)) = places.placement(home, own) {
            return Some(PickContext::Occurrence(below));
        }
        places.pick_context(definition, Some(own), target)
    }

    fn component_definition(&self, stream: &str, uuid: &str) -> Option<&'a ProductDefinitionId> {
        let Scope {
            definition,
            spanned,
            ..
        } = self.scope;
        let member = cadmpeg_f3d_native::ids::member_key(stream);
        let mut named = spanned.iter().filter(|held| {
            cadmpeg_f3d_native::ids::member_key(held.as_str()) == member
                && definition_component_uuid(held).as_deref() == Some(uuid)
        });
        match (named.next(), named.next()) {
            (Some(held), None) => Some(held),
            (Some(_), Some(_)) => None,
            (None, _) => {
                let root = self.index.root_component_uuids.get(stream);
                (self.scope_is_document_of(stream) && root.is_some_and(|root| root == uuid))
                    .then_some(definition)
            }
        }
    }

    /// Whether the scope definition is the document that holds `stream`, and so
    /// stands for the root component of that document.
    fn scope_is_document_of(&self, stream: &str) -> bool {
        cadmpeg_f3d_native::ids::member_key(stream).is_none_or(|key| {
            cadmpeg_f3d_native::ids::member_definition_key(self.scope.definition.as_str())
                == Some(key)
        })
    }

    pub(super) fn datum_context(
        &self,
        plane: &DesignParameterScope,
        component: Option<&ProductDefinitionId>,
    ) -> Option<PickContext> {
        self.component_context(self.datum_component(plane)?, component)
    }

    /// The component of `datum`, which the pick at `record` of `scope` names,
    /// as seen from `component`, or from the definition of the scope. `None`
    /// where the datum belongs to it, or where one of the two features has no
    /// owner. The locators of the operand group tell several occurrences of a
    /// component apart.
    pub(super) fn datum_reach(
        &self,
        scope: &'a DesignParameterScope,
        component: Option<&ProductDefinitionId>,
        (datum, record): (&FeatureId, Option<u32>),
    ) -> Option<OperandReach> {
        let datum = *self.index.datums.get(datum)?;
        let (held_by, scope_owner) = (datum.product_owner.as_ref()?, scope.product_owner.as_ref()?);
        if held_by == scope_owner {
            return None;
        }
        let Some(home) = self.owner_component(datum) else {
            return Some(OperandReach {
                context: None,
                stands: false,
            });
        };
        self.home_reach(component, home, self.stored_places(scope, record))
    }

    /// The component of the body that the tool at `record` of the `Split` or the
    /// `Combine` `scope` selects in another component than the targets. `None`
    /// where the component of the feature holds it, or where neither the locators
    /// of the tool nor a sole occurrence give its place.
    pub(super) fn body_tool_reach(
        &self,
        scope: &'a DesignParameterScope,
        component: Option<&ProductDefinitionId>,
        record: u32,
    ) -> Option<OperandReach> {
        use crate::history::combine_tools::{component_uuid, tool_places};

        let tool = self.body_recipe(scope, record)?;
        tool.component_body.as_ref()?;
        let spaces = &self.index.records.design_component_naming_spaces;
        let home = component_uuid(tool, spaces)
            .zip(native_stream(&scope.id))
            .and_then(|(uuid, stream)| self.component_definition(stream, &uuid));
        let owned = component.is_some() || scope.product_owner.is_some();
        let reach = match home.filter(|_| owned) {
            Some(home) => {
                self.home_reach(component, home, self.stored_places(scope, Some(record)))?
            }
            None => OperandReach {
                context: None,
                stands: false,
            },
        };
        (is_placed(reach.context.as_ref()) || tool_places(scope, tool).is_some()).then_some(reach)
    }

    /// The component of the body that the input `input` of `scope` selects in
    /// another component, by the locators beside it. `None` where the component
    /// of the feature holds it, or where the input stores no two components.
    pub(super) fn input_reach(
        &self,
        scope: &'a DesignParameterScope,
        component: Option<&ProductDefinitionId>,
        input: u32,
    ) -> Option<InputReach> {
        let mut stored = scope.input_places.iter().filter(|held| held.input == input);
        let located = stored.next()?;
        let places = &located.places;
        let one_place = stored.all(|DesignInputPlaces { places: other, .. }| {
            other.own == places.own && other.source == places.source
        });
        let settled = one_place
            && !located.selects_elsewhere
            && (component.is_some() || scope.product_owner.is_some());
        let spaces = &self.index.records.design_component_naming_spaces;
        let stream = native_stream(&scope.id)?;
        let home = settled
            .then(|| {
                let context = located.context_id.as_str();
                crate::history::combine_tools::context_uuid(Some(stream), context, spaces)
            })
            .flatten()
            .and_then(|uuid| self.component_definition(stream, &uuid));
        let reach = match home {
            Some(home) => self.home_reach(component, home, Some(places))?,
            None => OperandReach {
                context: None,
                stands: false,
            },
        };
        let picked = places.source.placement_in(&places.own);
        Some(InputReach {
            reach,
            shared_frame: picked.is_some_and(|picked| agree(Transform::identity(), picked)),
        })
    }

    /// The places of two components that the operand at `record` of `scope`
    /// stores.
    fn stored_places(
        &self,
        scope: &'a DesignParameterScope,
        record: Option<u32>,
    ) -> Option<&'a DesignProfilePlaces> {
        let record = record?;
        if let Some(located) = crate::history::combine_tools::combine_tool_places(scope, record) {
            return Some(&located.places);
        }
        let mut groups = self.groups(scope).iter();
        let group = groups.find(|group| {
            let mut members = group.members().iter();
            members.any(|member| member.value == record)
        })?;
        let mut places = scope.operand_places.iter();
        places.find(|places| places.group_record_index == group.record_index)
    }

    /// The component `home` as seen from `component`, by the two places that
    /// the locators `stored` name, or by the one occurrence of each.
    fn home_reach(
        &self,
        component: Option<&ProductDefinitionId>,
        home: &ProductDefinitionId,
        stored: Option<&DesignProfilePlaces>,
    ) -> Option<OperandReach> {
        let Scope {
            definition,
            places: held,
            ..
        } = self.scope;
        let own = component.unwrap_or(definition);
        if home == own {
            return None;
        }
        let named = stored.and_then(|places| {
            let own_place = held.named_since(&places.own.keys, definition)?;
            let target = held.named_since(&places.source.keys, definition)?;
            (own_place.definition == own && target.definition == home)
                .then_some((own_place, target))
        });
        let (context, present) = match named {
            Some((own_place, target)) => (
                Some(self.context_between(Some(own_place.path), target.path)),
                own_place
                    .placement
                    .zip(target.placement)
                    .and_then(|(own, target)| own.try_inverse_affine().ok()?.compose(target).ok()),
            ),
            None => (
                self.component_context(home, component),
                held.between(home, own, definition),
            ),
        };
        let picked = stored.and_then(|places| places.source.placement_in(&places.own));
        Some(OperandReach {
            context,
            stands: present
                .zip(picked)
                .is_some_and(|(present, picked)| agree(present, picked)),
        })
    }

    /// The component that holds the construction entity of `plane`.
    fn datum_component(&self, plane: &DesignParameterScope) -> Option<&'a ProductDefinitionId> {
        let stream = native_stream(&plane.id)?;
        Some(match plane.product_owner.as_ref()? {
            DesignScopeOwner::Component(_) => {
                self.component_definition(stream, &scope_component_uuid(plane)?)?
            }
            DesignScopeOwner::Document => self
                .scope_is_document_of(stream)
                .then_some(self.scope.definition)?,
        })
    }

    pub(super) fn origin_plane_elsewhere(
        &self,
        scope: &'a DesignParameterScope,
        record: u32,
        component: Option<&ProductDefinitionId>,
    ) -> Option<Picked> {
        let selection = self
            .entity(scope, record)
            .filter(|selection| selection.secondary().is_none())?;
        let (entity @ OriginEntity::Plane(_), context) =
            self.origin_elsewhere(scope, selection.primary_identity, component)?
        else {
            return None;
        };
        Some(Picked {
            context: Some(context),
            ..origin_pick(record, entity)
        })
    }

    pub(super) fn origin_elsewhere(
        &self,
        scope: &DesignParameterScope,
        identity: u64,
        component: Option<&ProductDefinitionId>,
    ) -> Option<(OriginEntity, PickContext)> {
        let (entity, home) = self.origin_home(scope, identity)?;
        Some((entity, self.component_context(home, component)?))
    }

    /// The origin entity that `identity` names, and the component of its origin.
    fn origin_home(
        &self,
        scope: &DesignParameterScope,
        identity: u64,
    ) -> Option<(OriginEntity, &'a ProductDefinitionId)> {
        let stream = native_stream(&scope.id)?;
        let (uuid, entity) = self
            .index
            .component_origins
            .get(stream)?
            .iter()
            .find_map(|(uuid, entities)| Some((uuid, *entities.get(&identity)?)))?;
        Some((entity, self.component_definition(stream, uuid)?))
    }

    pub(super) fn origin_axis(&self, scope: &DesignParameterScope, identity: u64) -> Option<usize> {
        match self.origin_entity(scope, identity)? {
            OriginEntity::Axis(axis) => Some(axis),
            OriginEntity::Plane(_) => None,
        }
    }

    /// The pick of the plane that the direct selection `selection` of `scope`
    /// names, where the selection stores no secondary identity: the origin
    /// plane of the one origin of the stream whose identity is its primary
    /// identity, or else the work plane that its primary identity names, where
    /// the type table lists that identity as a construction plane and as no
    /// origin entity.
    pub(super) fn selected_plane(
        &self,
        scope: &'a DesignParameterScope,
        selection: &DesignHoleFaceSelection,
    ) -> Option<Picked> {
        let stream = native_stream(&scope.id)?;
        let identity = selection.primary_identity;
        if selection.secondary.is_some() {
            return None;
        }
        if let Some(entity @ OriginEntity::Plane(_)) = self.origin_entity(scope, identity) {
            return Some(origin_pick(selection.record_index, entity));
        }
        self.constructed_plane(scope, stream, identity)
    }

    /// The pick of the plane that the record `record` selects by its entity
    /// identity `identity`, in a feature of `component`, or of the definition
    /// of the scope: an origin plane of that component, or a work plane, with
    /// the context of a plane of another component. A component without a
    /// naming-space UUID stands for the root component of the stream.
    pub(super) fn identified_plane(
        &self,
        scope: &'a DesignParameterScope,
        component: Option<&ProductDefinitionId>,
        record: u32,
        identity: u64,
    ) -> Option<Picked> {
        let stream = native_stream(&scope.id)?;
        let sole = || self.index.origins.get(stream)?.get(&identity).copied();
        let entity = match component.and_then(definition_component_uuid) {
            None => sole().or_else(|| self.root_origin_entity(scope, identity)),
            Some(uuid) => self
                .index
                .component_origins
                .get(stream)
                .and_then(|origins| origins.get(&uuid)?.get(&identity).copied())
                .or_else(sole),
        };
        if let Some(entity @ OriginEntity::Plane(_)) = entity {
            return Some(origin_pick(record, entity));
        }
        let pick = self.constructed_plane(scope, stream, identity)?;
        let plane = self.work_plane_for_identity(scope, identity)?;
        Some(Picked {
            context: self.datum_context(plane, component),
            ..pick
        })
    }

    /// The pick of the work plane at the record after `identity`, where the
    /// type table lists `identity` as a construction plane and as no origin
    /// entity.
    fn constructed_plane(
        &self,
        scope: &'a DesignParameterScope,
        stream: &str,
        identity: u64,
    ) -> Option<Picked> {
        if self.index.origin_summary.classify(stream, identity) != OriginClassification::NotOrigin
            || !self
                .index
                .origin_summary
                .is_construction_plane(stream, identity)
        {
            return None;
        }
        self.datum(self.work_plane_for_identity(scope, identity)?)
    }

    pub(super) fn direction_pick(
        &self,
        scope: &'a DesignParameterScope,
        record: u32,
        selection: Option<&DesignWorkPlaneInputSelection>,
        vector: Option<UnitVector3>,
    ) -> (Picked, Option<bool>) {
        let entity = selection.zip(vector).and_then(|(selection, vector)| {
            let (target, along) = self.directed_entity(scope, selection.primary_identity)?;
            let (vector, along) = (Vector3::from(vector), Vector3::from(along));
            if vector.cross(along).norm() > self.tolerances.angular.get() {
                return None;
            }
            Some((target, (vector.dot(along) < 0.0).then_some(true)))
        });
        match entity {
            Some((target, reversed)) => (named(target, record), reversed),
            None => (self.pick(scope, record), None),
        }
    }

    pub(super) fn has_sole_origin(&self, scope: &DesignParameterScope) -> bool {
        native_stream(&scope.id)
            .and_then(|stream| self.index.origins.get(stream))
            .is_some_and(|origin| !origin.is_empty())
    }

    /// Whether the type table registers one component in the stream of `scope`, so
    /// that its numbers have one frame.
    pub(super) fn registers_one_component(&self, scope: &DesignParameterScope) -> bool {
        native_stream(&scope.id)
            .is_some_and(|stream| registers_one_component(self.index.design_types, stream))
    }

    fn directed_entity(
        &self,
        scope: &'a DesignParameterScope,
        identity: u64,
    ) -> Option<(PickTarget, UnitVector3)> {
        if let Some(entity) = self.origin_entity(scope, identity) {
            let axis = match entity {
                OriginEntity::Axis(axis) => axis,
                OriginEntity::Plane(plane) => 2_usize.checked_sub(plane)?,
            };
            let axes = [
                UnitVector3::X_AXIS,
                UnitVector3::Y_AXIS,
                UnitVector3::Z_AXIS,
            ];
            return Some((principal(entity), *axes.get(axis)?));
        }
        let stream = native_stream(&scope.id)?;
        if self.index.origin_summary.classify(stream, identity) != OriginClassification::NotOrigin {
            return None;
        }
        let plane = self
            .index
            .origin_summary
            .is_construction_plane(stream, identity)
            .then(|| self.work_plane_for_identity(scope, identity))
            .flatten();
        let datum = plane.or_else(|| self.work_axis(scope, identity))?;
        let has_scope_owner =
            scope.product_owner.is_some() && scope.product_owner == datum.product_owner;
        if !has_scope_owner && !self.has_sole_origin(scope) {
            return None;
        }
        let along = if plane.is_some() {
            super::datum::component_plane(datum, &self.tolerances)?.normal
        } else {
            crate::design::datum::axis::direction(datum)?
        };
        Some((self.datum(datum)?.target, along))
    }

    /// The work axis that `identity` names, where the type table lists
    /// `identity` as an axis and as no origin entity.
    pub(super) fn work_axis(
        &self,
        scope: &'a DesignParameterScope,
        identity: u64,
    ) -> Option<&'a DesignParameterScope> {
        let stream = native_stream(&scope.id)?;
        if self.index.origin_summary.classify(stream, identity) != OriginClassification::NotOrigin
            || !self
                .index
                .origin_summary
                .is_construction_axis(stream, identity)
        {
            return None;
        }
        self.work_axis_for_identity(scope, identity)
    }

    /// The work axis that the persistent identity `identity` names.
    fn work_axis_for_identity(
        &self,
        scope: &'a DesignParameterScope,
        identity: u64,
    ) -> Option<&'a DesignParameterScope> {
        self.work_datum_for_identity(scope, identity, &DesignFeatureKind::WorkAxis)
    }

    pub(super) fn sketch_for_scope(
        &self,
        scope: &'a DesignParameterScope,
        sketch_scope_record: u32,
    ) -> Option<(
        SketchId,
        FeatureId,
        cadmpeg_ir::design::construction::FrameValue,
    )> {
        let stream = native_stream(&scope.id)?;
        let placement = (*self
            .index
            .sketch_placements_by_scope
            .get(&(stream, sketch_scope_record))?)?;
        let sketch_scope = self.scope(scope, sketch_scope_record)?;
        let sketch_id = crate::record_ids::neutral_sketch_id(placement);
        if !self.sketches.contains(&sketch_id) {
            return None;
        }
        let frame = self.sketch_planes.get(&sketch_id)?.clone()?;
        let feature_id = crate::record_ids::neutral_feature_id(sketch_scope);
        Some((sketch_id, feature_id, frame))
    }

    pub(super) fn selected_sketch_plane(
        &self,
        scope: &'a DesignParameterScope,
        selection: &DesignHoleFaceSelection,
    ) -> Option<Picked> {
        if selection.secondary.is_some() {
            return None;
        }
        let stream = native_stream(&scope.id)?;
        let PickTarget::Native {
            within: Some(NativeOwner::Sketch(sketch)),
        } = self.within(stream, selection.primary_identity)?
        else {
            return None;
        };
        Some(named(
            PickTarget::SketchFrame {
                sketch,
                entity: PrincipalEntity::XyPlane,
            },
            selection.record_index,
        ))
    }

    pub(super) fn coil_support(
        &self,
        scope: &'a DesignParameterScope,
        placement: &cadmpeg_f3d_native::records::feature::coil::DesignCoilPlacement,
    ) -> Option<(Picked, PlaneValue)> {
        use cadmpeg_f3d_native::records::feature::coil::DesignCoilSelection;
        let DesignCoilSelection::Persistent {
            primary_identity,
            secondary: None,
            ..
        } = &placement.selection
        else {
            return None;
        };
        let stream = native_stream(&scope.id)?;
        if self
            .index
            .origins
            .get(stream)
            .is_some_and(|origins| !origins.is_empty() && origins.len() != 6)
        {
            return None;
        }
        let entity @ OriginEntity::Plane(ordinal) = self.origin_entity(scope, *primary_identity)?
        else {
            return None;
        };
        Some((
            origin_pick(placement.selection_record_index, entity),
            principal_plane(ordinal)?,
        ))
    }

    pub(super) fn named_work_plane(
        &self,
        scope: &'a DesignParameterScope,
        record: u32,
    ) -> Option<&'a DesignParameterScope> {
        self.entity(scope, record)
            .filter(|selection| selection.secondary().is_none())
            .and_then(|selection| self.work_plane(scope, selection))
    }

    pub(super) fn plane(&self, scope: &'a DesignParameterScope, record: u32) -> Option<PlaneValue> {
        let selection = self
            .entity(scope, record)
            .filter(|selection| selection.secondary().is_none())?;
        if let Some(plane) = self.work_plane(scope, selection) {
            return super::datum::component_plane(plane, &self.tolerances);
        }
        let OriginEntity::Plane(ordinal) = self.origin_entity(scope, selection.primary_identity)?
        else {
            return None;
        };
        principal_plane(ordinal)
    }

    pub(super) fn local_owner(
        &self,
        scope: &'a DesignParameterScope,
        ordinal: u32,
    ) -> Option<&'a DesignParameterOwner> {
        self.scope_scalar_owners(scope)
            .find_map(|(_, owner)| (owner.local_ordinal() == ordinal).then_some(owner))
    }

    fn within(&self, stream: &str, suffix: u64) -> Option<PickTarget> {
        let placement = (*self.index.sketch_placements.get(&(stream, suffix))?)?;
        let planar = crate::record_ids::neutral_sketch_id(placement);
        let spatial = crate::record_ids::neutral_spatial_sketch_id(placement);
        let within = if self.sketches.contains(&planar) {
            NativeOwner::Sketch(planar)
        } else if self.spatial_sketches.contains(&spatial) {
            NativeOwner::SpatialSketch(spatial)
        } else {
            return None;
        };
        Some(PickTarget::Native {
            within: Some(within),
        })
    }

    fn witness(&self, scope: &'a DesignParameterScope, record: u32) -> Option<Witness> {
        if self.names_face(scope, record) {
            return self.face_witness(scope, record);
        }
        let (recipe, slot) = Self::by_scope_record(scope, record, &self.index.edges)?;
        let state = recipe.or(scope.previous_history_state_id())?;
        Self::input(scope, state, DesignGroupEntity::Edge, slot).map(|edge| edge.witness.clone())
    }

    fn names_face(&self, scope: &'a DesignParameterScope, record: u32) -> bool {
        self.face(scope, record)
            .is_some_and(|operand| operand.resolved_face_slots.len() == 1)
            || self.hole_start_face(scope, record).is_some()
            || Self::by_scope_record(scope, record, &self.index.group_faces).is_some()
    }

    fn face_witness(&self, scope: &'a DesignParameterScope, record: u32) -> Option<Witness> {
        let input = |state: i64, slot: i64| {
            Self::input(scope, state, DesignGroupEntity::Face, slot)
                .map(|face| face.witness.clone())
        };
        let previous = scope.previous_history_state_id();
        if let Some([slot]) = self
            .face(scope, record)
            .map(|operand| operand.resolved_face_slots.as_slice())
        {
            let selected = self
                .groups(scope)
                .iter()
                .filter(|group| group.members().iter().any(|member| member.value == record))
                .find_map(|group| group.selected.as_ref().map(|selected| selected.state_id));
            return selected
                .and_then(|state| input(state, *slot))
                .or_else(|| input(previous?, *slot));
        }
        if let Some((slot, _)) = self.hole_start_face(scope, record) {
            return input(previous?, slot);
        }
        let (state, slot) = Self::by_scope_record(scope, record, &self.index.group_faces)?;
        input(state, slot)
    }

    pub(super) fn one_plain_edge(
        scope: &'a DesignParameterScope,
        group: &DesignConstructionOperandGroup,
    ) -> bool {
        let Some(selected) = &group.selected else {
            return false;
        };
        let ([_], [slot]) = (group.members(), selected.slots.as_slice()) else {
            return false;
        };
        selected.entity == DesignGroupEntity::Edge
            && !selected.inferred
            && scope.previous_history_state_id() == Some(selected.state_id)
            && Self::input(scope, selected.state_id, selected.entity, *slot)
                .is_some_and(|edge| edge.plain_edge)
    }

    pub(super) fn hole_start_face(
        &self,
        scope: &DesignParameterScope,
        record: u32,
    ) -> Option<(i64, StartFaceEvidence)> {
        if scope
            .hole_construction()?
            .face_selection
            .as_ref()
            .is_some_and(|selection| selection.record_index == record)
        {
            return crate::history::input_states::hole_start_face(
                scope,
                &self.index.scope_histories,
            );
        }
        let (selected, slot, evidence) =
            crate::history::input_states::direct_hole_start_face(scope, self.index.face_operands)?;
        (selected == record).then_some((slot, evidence))
    }

    pub(super) fn face_plane(
        &self,
        scope: &'a DesignParameterScope,
        group: &DesignConstructionOperandGroup,
    ) -> Option<PlaneValue> {
        if let Some(limit) = Self::limit_face(scope, group) {
            if self.limit_reach(limit, None, None).is_some() {
                let placement = limit.target.placement_in(&limit.own)?;
                let plane = plane_outward(&limit.face)?;
                return Some(PlaneValue {
                    origin: placement.apply_point(plane.origin.get())?,
                    normal: placement.apply_unit_normal(plane.normal)?,
                    x_axis: placement.apply_unit_normal(plane.x_axis)?,
                });
            }
        }
        let [member] = group.members() else {
            return None;
        };
        let [slot] = self.face(scope, member.value)?.resolved_face_slots[..] else {
            return None;
        };
        let input = |state: i64| Self::input(scope, state, DesignGroupEntity::Face, slot);
        let selected = group.selected.as_ref().map(|selected| selected.state_id);
        let face = selected
            .and_then(input)
            .or_else(|| input(scope.previous_history_state_id()?))?;
        plane_outward(face)
    }

    /// The plane of the neutral faces that `group` selects: the plane of its one
    /// face, or the plane of several faces that lie in it and have one outward
    /// side.
    pub(super) fn neutral_face_plane(
        &self,
        scope: &'a DesignParameterScope,
        group: &DesignConstructionOperandGroup,
    ) -> Option<PlaneValue> {
        if let Some(plane) = self.face_plane(scope, group) {
            return Some(plane);
        }
        let [member] = group.members() else {
            return None;
        };
        let state = scope.previous_history_state_id()?;
        let faces = self.face(scope, member.value)?;
        let mut planes = faces
            .resolved_face_slots
            .iter()
            .map(|slot| plane_outward(Self::input(scope, state, DesignGroupEntity::Face, *slot)?));
        let first = planes.next()??;
        let normal = Vector3::from(first.normal);
        planes
            .all(|plane| {
                plane.is_some_and(|plane| {
                    super::coil::coplanar(&first, &plane)
                        && normal.dot(Vector3::from(plane.normal)) > 0.0
                })
            })
            .then_some(first)
    }

    pub(super) fn input(
        scope: &'a DesignParameterScope,
        state: i64,
        entity: DesignGroupEntity,
        slot: i64,
    ) -> Option<&'a DesignInputEntity> {
        let states = &scope.input_states;
        let state = states.binary_search_by_key(&state, |held| held.state_id);
        let entities = &states.get(state.ok()?)?.entities;
        let held = entities.binary_search_by_key(&(entity, slot), |held| (held.entity, held.slot));
        entities.get(held.ok()?)
    }

    pub(super) fn resolved_profile(
        &self,
        scope: &'a DesignParameterScope,
    ) -> Option<&'a DesignSelectedProfile> {
        let profile = scope.swept_selection.as_ref()?.profile.as_ref()?;
        let replaces_text = !matches!(profile, DesignSelectedProfile::Entities(_))
            && self
                .profile_operands(scope)
                .any(|operand| operand.text_record_index.is_some());
        (!replaces_text).then_some(profile)
    }

    pub(super) fn shown_profile(
        &self,
        scope: &'a DesignParameterScope,
    ) -> Option<(OrderedSelection, Option<Exactness>)> {
        let profile = self.resolved_profile(scope)?;
        let selected = scope.swept_selection.as_ref()?;
        let exactness = match profile {
            DesignSelectedProfile::Sketch(_) => None,
            _ if selected.inferred => Some(Exactness::Inferred),
            _ => Some(Exactness::Derived),
        };
        let sketch = self.selected_profile(profile)?;
        Some((self.with_profile_members(scope, sketch), exactness))
    }

    /// `sketch`, what the sketch-profile operands of the extrusion `scope`
    /// select, with a pick of each other member of its profile groups. These
    /// members and the first sketch-profile operand keep their stored order. A
    /// design object that `sketch` names is no further pick.
    fn with_profile_members(
        &self,
        scope: &'a DesignParameterScope,
        sketch: OrderedSelection,
    ) -> OrderedSelection {
        let operands = sketch_operands(scope);
        let Picks::Named(picks) = &sketch.picks else {
            return sketch;
        };
        if operands.is_empty() {
            return sketch;
        }
        let mut before = Vec::new();
        let mut after = Vec::new();
        let mut reached = false;
        let groups = self.groups(scope).iter();
        for member in groups
            .filter(|group| group.role() == DesignOperandRole::PROFILE)
            .flat_map(|group| group.members())
        {
            if operands.contains(&member.value) {
                reached = true;
                continue;
            }
            if self.group_at(scope, member.value).is_some() {
                continue;
            }
            let pick = self.pick(scope, member.value);
            let named_already = !matches!(pick.target, PickTarget::Native { .. })
                && picks
                    .as_slice()
                    .iter()
                    .any(|held| held.target == pick.target);
            if named_already {
                continue;
            }
            let others = if reached { &mut after } else { &mut before };
            others.push(pick);
        }
        if before.is_empty() && after.is_empty() {
            return sketch;
        }
        let picks = before
            .into_iter()
            .chain(picks.as_slice().iter().cloned())
            .chain(after)
            .collect();
        Selection::named(sketch.at.clone(), picks).unwrap_or(sketch)
    }

    pub(super) fn stored_profile(
        &self,
        scope: &'a DesignParameterScope,
    ) -> Option<OrderedSelection> {
        if let Some(selection) = self.separate_profiles(scope) {
            return Some(selection);
        }
        let groups = self
            .groups(scope)
            .iter()
            .copied()
            .filter(|group| {
                group.role() == DesignOperandRole::PROFILE && !group.members().is_empty()
            })
            .collect::<Vec<_>>();
        let operand = scope.extrude_profile();
        let listed = operand.filter(|operand| match groups.as_slice() {
            [group] => group.has_member(operand.record_index),
            _ => true,
        });
        if let Some(sketch) = listed.and_then(|operand| self.sketch_profile(scope, operand)) {
            return Some(self.with_profile_members(scope, sketch));
        }
        if let [group] = groups.as_slice() {
            return self.profile(scope, group, operand);
        }
        if let Some(profile) = operand {
            return self.within_spatial_sketch(scope, profile);
        }
        let picks = match scope.extrude_native_profiles() {
            Some(profiles) => {
                let picks = profiles
                    .iter()
                    .map(|profile| self.pick(scope, profile.record_index))
                    .collect();
                let sketch = selections::selection(picks).ok()?;
                return Some(self.with_profile_members(scope, sketch));
            }
            None if groups.is_empty() => {
                return self.group_selection(scope, self.swept_edges(scope)?);
            }
            None => groups
                .iter()
                .flat_map(|group| group.members())
                .filter(|member| {
                    !groups
                        .iter()
                        .any(|group| group.record_index == member.value)
                })
                .map(|member| self.pick(scope, member.value))
                .collect(),
        };
        selections::selection(picks).ok()
    }

    /// The regions of several sketches that the sketch-profile operands of an
    /// extrusion select, and a pick of each other member of its profile
    /// groups, in member order. A region that two operands select is one pick.
    fn separate_profiles(&self, scope: &'a DesignParameterScope) -> Option<OrderedSelection> {
        let profiles = scope
            .extrude_native_profiles()
            .filter(|profiles| separate_sketch_profiles(profiles))?;
        let listed = self
            .groups(scope)
            .iter()
            .filter(|group| group.role() == DesignOperandRole::PROFILE)
            .flat_map(|group| group.members())
            .map(|member| member.value)
            .filter(|record| self.group_at(scope, *record).is_none())
            .collect::<Vec<_>>();
        let unlisted = profiles
            .iter()
            .map(|profile| profile.record_index)
            .filter(|record| !listed.contains(record));
        let mut picks = Vec::<Picked>::new();
        for record in listed.iter().copied().chain(unlisted) {
            let selected = profiles
                .iter()
                .find(|profile| profile.record_index == record)
                .and_then(|profile| self.sketch_profile_picks(scope, profile))
                .unwrap_or_else(|| vec![self.pick(scope, record)]);
            for pick in selected {
                let repeated = matches!(pick.target, PickTarget::SketchRegion { .. })
                    && picks.iter().any(|held| held.target == pick.target);
                if !repeated {
                    picks.push(pick);
                }
            }
        }
        selections::selection(picks).ok()
    }

    pub(super) fn swept_edges(
        &self,
        scope: &'a DesignParameterScope,
    ) -> Option<&'a DesignConstructionOperandGroup> {
        let profiled = scope.extrude_profile().is_some()
            || scope.extrude_native_profiles().is_some()
            || self.groups(scope).iter().any(|group| {
                group.role() == DesignOperandRole::PROFILE && !group.members().is_empty()
            });
        (!profiled).then(|| self.group(scope, DesignOperandRole::ROLE_0X43))?
    }

    fn selected_profile<O: MemberOrder>(
        &self,
        profile: &DesignSelectedProfile,
    ) -> Option<Selection<O>> {
        self.selected_profile_with_member(profile, None)
    }

    fn selected_profile_with_member<O: MemberOrder>(
        &self,
        profile: &DesignSelectedProfile,
        member_record: Option<u32>,
    ) -> Option<Selection<O>> {
        let single_pick = |target: PickTarget| match member_record {
            Some(record) => named(target, record),
            None => Picked::new(target),
        };
        let picks = match profile {
            DesignSelectedProfile::Sketch(sketch) => {
                let whole = PickTarget::Sketch(sketch.clone());
                vec![self.sketches.contains(sketch).then(|| single_pick(whole))?]
            }
            DesignSelectedProfile::Regions(regions) => self.selected_regions(regions)?,
            DesignSelectedProfile::Entities(entities) => entities
                .iter()
                .map(|id| {
                    let pick = || Picked::new(PickTarget::SketchEntity(id.clone()));
                    self.entity_ids.contains(id).then(pick)
                })
                .collect::<Option<_>>()?,
            DesignSelectedProfile::SpatialEntities(entities) => entities
                .iter()
                .map(|id| {
                    let pick = || Picked::new(PickTarget::SpatialSketchEntity(id.clone()));
                    self.spatial_entity_ids.contains(id).then(pick)
                })
                .collect::<Option<_>>()?,
            DesignSelectedProfile::SpatialPieces(pieces) => pieces
                .iter()
                .map(|piece| {
                    let pick = || {
                        let mut pick =
                            Picked::new(PickTarget::SpatialSketchEntity(piece.entity.clone()));
                        pick.domain = piece
                            .interval
                            .map(|[start, end]| PickDomain::EdgeInterval { start, end });
                        pick
                    };
                    self.spatial_entity_ids.contains(&piece.entity).then(pick)
                })
                .collect::<Option<_>>()?,
            DesignSelectedProfile::WithinSketch(sketch) => {
                let within = PickTarget::Native {
                    within: Some(NativeOwner::Sketch(sketch.clone())),
                };
                vec![self
                    .sketches
                    .contains(sketch)
                    .then(|| single_pick(within))?]
            }
            DesignSelectedProfile::WithinSpatialSketch(sketch) => {
                let within = PickTarget::Native {
                    within: Some(NativeOwner::SpatialSketch(sketch.clone())),
                };
                vec![self
                    .spatial_sketches
                    .contains(sketch)
                    .then(|| single_pick(within))?]
            }
        };
        selections::selection(picks).ok()
    }

    fn selected_regions(&self, selected: &DesignSelectedRegions) -> Option<Vec<Picked>> {
        let DesignSelectedRegions { sketch, regions } = selected;
        regions
            .iter()
            .map(|region| {
                let mut uses = region.outer.iter().chain(region.holes.iter().flatten());
                (self.sketches.contains(sketch)
                    && uses.all(|usage| self.entity_ids.contains(&usage.entity)))
                .then(|| {
                    Picked::new(PickTarget::SketchRegion {
                        sketch: sketch.clone(),
                        region: region.clone(),
                    })
                })
            })
            .collect()
    }

    pub(super) fn profile_frame(&self, scope: &'a DesignParameterScope) -> ProfileFrame {
        let group = match scope.extrude_profile() {
            Some(profile) => self
                .groups(scope)
                .iter()
                .find(|group| {
                    group.role() == DesignOperandRole::PROFILE
                        && group
                            .members()
                            .iter()
                            .any(|member| member.value == profile.record_index)
                })
                .copied(),
            None => self.group(scope, DesignOperandRole::PROFILE),
        };
        let carrier = group.map(|group| &group.frame);
        let placed = carrier
            .filter(|frame| frame.auxiliary_records.len() == 2)
            .and_then(|frame| frame.trailing_transforms().first());
        if let Some(carried) = placed {
            return ProfileFrame::Placed(carried.transform);
        }
        let identity = carrier
            .and_then(|frame| frame.trailing_flags().first())
            .is_some_and(|flag| flag.value);
        if identity || self.shares_profile_component(scope, scope) {
            ProfileFrame::Shared
        } else {
            ProfileFrame::Unknown
        }
    }

    pub(super) fn profile_normal_at_bodies(
        &self,
        scope: &'a DesignParameterScope,
    ) -> Option<Vector3> {
        let (_, normal) = self.profile_plane(scope)?;
        match self.profile_frame(scope) {
            ProfileFrame::Shared | ProfileFrame::Unknown => Some(normal),
            ProfileFrame::Placed(placement) => {
                let [x, y, z, _] = placement
                    .rows()
                    .map(|[x, y, z, _]| Vector3::new(x, y, z).dot(normal));
                Vector3::new(x, y, z).unit()
            }
        }
    }

    pub(super) fn profile_plane(
        &self,
        scope: &'a DesignParameterScope,
    ) -> Option<(Point3, Vector3)> {
        let placement = self.profile_placement(scope)?;
        let normal = *placement.normal()?.as_raw();
        let origin = self
            .spatial_profile_point(scope)
            .map_or_else(|| placement_origin(placement, false), FinitePoint3::get);
        Some((origin, normal))
    }

    pub(super) fn profile_plane_value(
        &self,
        scope: &'a DesignParameterScope,
    ) -> Option<PlaneValue> {
        let (origin, _) = self.profile_plane(scope)?;
        let placement = self.profile_placement(scope)?;
        let [x, y, z, _] = placement.transform().map(|row| row[0]);
        Some(PlaneValue {
            origin: FinitePoint3::new(origin)?,
            normal: placement.normal()?,
            x_axis: UnitVector3::normalized(Vector3::new(x, y, z))?,
        })
    }

    /// A point of the plane of the spatial Sketch curves that `scope` selects.
    fn spatial_profile_point(&self, scope: &'a DesignParameterScope) -> Option<FinitePoint3> {
        let DesignSelectedProfile::SpatialEntities(entities) = self.resolved_profile(scope)? else {
            return None;
        };
        let entity = self.spatial_entities_by_id.get(entities.first()?)?;
        match entity.definition.solved_curve()? {
            SpatialCurve::Point(point) => Some(*point),
            SpatialCurve::Bounded(curve) => match &curve.carrier {
                InlineCurve::Line(line) => Some(line.origin()),
                InlineCurve::Circle(circle) => Some(circle.center()),
                InlineCurve::Ellipse(ellipse) => Some(ellipse.center()),
                InlineCurve::Nurbs(curve) => curve.control_points().first().copied(),
                _ => None,
            },
        }
    }

    pub(super) fn profile_curves(
        &self,
        scope: &'a DesignParameterScope,
    ) -> Option<(&FrameValue, Vec<&'a PlanarCurve>)> {
        let sketch = crate::record_ids::neutral_sketch_id(self.profile_placement(scope)?);
        let frame = self.sketch_planes.get(&sketch)?.as_ref()?;
        let curves = self
            .planar_entities
            .iter()
            .filter(|entity| entity.sketch == sketch && entity.construction != Some(true))
            .map(|entity| entity.definition.solved_curve())
            .filter(|curve| !matches!(curve, Some(PlanarCurve::Point(_))))
            .collect::<Option<_>>()?;
        Some((frame, curves))
    }

    pub(super) fn shares_profile_component(
        &self,
        scope: &'a DesignParameterScope,
        plane: &DesignParameterScope,
    ) -> bool {
        let holder = match self.profile_placement(scope) {
            None => Some(scope),
            Some(placement) => placement
                .scope_record_index
                .and_then(|sketch| self.scope(scope, sketch))
                .or_else(|| self.has_one_component(scope).then_some(scope)),
        };
        holder.is_some_and(|holder| holder.product_owner == plane.product_owner)
    }

    pub(super) fn profile_in_own_component(&self, scope: &'a DesignParameterScope) -> bool {
        let sketch = self
            .profile_placement(scope)
            .and_then(|placement| self.scope(scope, placement.scope_record_index?));
        let owner = sketch.and_then(|sketch| sketch.product_owner.as_ref());
        match (owner, scope.product_owner.as_ref()) {
            (Some(sketch), Some(extrude)) => sketch == extrude,
            _ => self.has_one_component(scope),
        }
    }

    fn has_one_component(&self, scope: &DesignParameterScope) -> bool {
        if self.scope.spanned.len() != 1 {
            return false;
        }
        let spaces = &self.index.records.design_component_naming_spaces;
        let stream = native_stream(&scope.id);
        let listed = spaces
            .iter()
            .any(|space| native_stream(&space.id) == stream);
        !listed
            || crate::history::scope_graph::sole_component(
                spaces,
                &self.index.records.design_types,
                &scope.id,
            )
            .is_some()
    }

    fn profile_placement(
        &self,
        scope: &'a DesignParameterScope,
    ) -> Option<&'a DesignSketchPlacement> {
        if let Some(profile) = self.profile_operand(scope) {
            return self.sketch_placement(scope, profile.entity_id.suffix());
        }
        self.curve_selection_placement(scope).filter(|placement| {
            let spatial = crate::record_ids::neutral_spatial_sketch_id(placement);
            !self.spatial_sketches.contains(&spatial)
        })
    }

    fn sketch_placement(
        &self,
        scope: &'a DesignParameterScope,
        suffix: u64,
    ) -> Option<&'a DesignSketchPlacement> {
        let key = (native_stream(&scope.id)?, suffix);
        *self.index.sketch_placements.get(&key)?
    }

    fn profile_operand(
        &self,
        scope: &'a DesignParameterScope,
    ) -> Option<&'a DesignSketchProfileOperand> {
        scope.extrude_profile().or_else(|| {
            self.group(scope, DesignOperandRole::PROFILE)?
                .sketch_profile
                .as_ref()
        })
    }

    /// The placement of the one Sketch that each member of the profile groups
    /// of `scope` names, where each member is a curve selection.
    fn curve_selection_placement(
        &self,
        scope: &'a DesignParameterScope,
    ) -> Option<&'a DesignSketchPlacement> {
        let stream = native_stream(&scope.id)?;
        let selections = self
            .groups(scope)
            .iter()
            .filter(|group| group.role() == DesignOperandRole::PROFILE)
            .flat_map(|group| group.members())
            .map(|member| Self::by_scope_record(scope, member.value, &self.index.profile_curves))
            .collect::<Option<Vec<_>>>()?;
        let first = selections.first()?;
        let owner = first.owner_text.parse::<u32>().ok()?;
        let sketch = first.sketch_scope_record_index;
        let placement = self.sketch_placement(scope, u64::from(owner))?;
        let scoped = self.index.sketch_placements_by_scope.get(&(stream, sketch));
        let joined = match scoped {
            Some(only) => only.is_some() && placement.scope_record_index == Some(sketch),
            None => placement.scope_record_index.is_none(),
        };
        (joined
            && selections.iter().all(|selection| {
                selection.owner_text.parse::<u32>() == Ok(owner)
                    && selection.sketch_scope_record_index == sketch
                    && (scoped.is_some() || selection.scope_sketch_containers.contains(&owner))
            }))
        .then_some(placement)
    }

    pub(super) fn sketch_normal(
        &self,
        scope: &'a DesignParameterScope,
        sketch: u64,
    ) -> Option<Vector3> {
        let key = (native_stream(&scope.id)?, sketch);
        let rows = (*self.index.sketch_placements.get(&key)?)?.transform();
        Vector3::new(rows[0][2], rows[1][2], rows[2][2]).unit()
    }

    pub(super) fn profile<O: MemberOrder>(
        &self,
        scope: &'a DesignParameterScope,
        group: &DesignConstructionOperandGroup,
        operand: Option<&DesignSketchProfileOperand>,
    ) -> Option<Selection<O>> {
        let sketch = operand
            .or(group.sketch_profile.as_ref())
            .filter(|profile| group.holds_only(profile.record_index))
            .and_then(|profile| self.sketch_profile(scope, profile));
        match sketch {
            Some(selection) => Some(selection),
            None => {
                if let Some(held) = scope
                    .group_profiles
                    .iter()
                    .find(|held| held.group_record_index == group.record_index)
                {
                    let member = match group.members() {
                        [member] => Some(member.value),
                        _ => None,
                    };
                    if let Some(selection) =
                        self.selected_profile_with_member(&held.selected, member)
                    {
                        return Some(selection);
                    }
                }
                scope
                    .extrude_profile()
                    .filter(|profile| {
                        matches!(group.members(), [member] if member.value == profile.record_index)
                    })
                    .and_then(|profile| self.within_spatial_sketch(scope, profile))
                    .or_else(|| self.group_selection(scope, group))
            }
        }
    }

    pub(super) fn profile_operands(
        &self,
        scope: &'a DesignParameterScope,
    ) -> impl Iterator<Item = &'a DesignSketchProfileOperand> {
        let grouped = self
            .groups(scope)
            .iter()
            .filter_map(|group| group.sketch_profile.as_ref())
            .collect::<Vec<_>>();
        let sources = self.face_sources(scope);
        scope
            .sketch_profiles()
            .chain(grouped)
            .chain(sources.into_iter().filter_map(|(_, profile)| profile))
    }

    pub(super) fn selects_part_of_sketch(&self, scope: &'a DesignParameterScope) -> bool {
        let stream = native_stream(&scope.id);
        self.profile_operands(scope)
            .any(|operand| operand.selection_unread)
            || self
                .index
                .records
                .design_profile_curve_selections
                .iter()
                .any(|selection| {
                    native_stream(&selection.id) == stream
                        && selection.scope_record_index == scope.record_index
                })
    }

    pub(super) fn profile_sketch(
        &self,
        stream: &str,
        profile: &DesignSketchProfileOperand,
    ) -> Option<SketchId> {
        match self.within(stream, profile.entity_id.suffix())? {
            PickTarget::Native {
                within: Some(NativeOwner::Sketch(sketch)),
            } => Some(sketch),
            _ => None,
        }
    }

    pub(super) fn profile_text(
        &self,
        stream: &str,
        profile: &DesignSketchProfileOperand,
    ) -> Option<Result<PickTarget, &'static str>> {
        let record = profile.text_record_index?;
        let mut texts = self.index.records.sketch_texts.iter().filter(|text| {
            text.record_index == record
                && native_stream(&text.id) == Some(stream)
                && u64::from(text.owner_reference) == profile.entity_id.suffix()
        });
        let (Some(text), None) = (texts.next(), texts.next()) else {
            return Some(Err("which is no one read text of the Sketch"));
        };
        Some(
            self.sketch_entity(&text.id)
                .ok_or("whose stored orientation or style no neutral Sketch entity states"),
        )
    }

    fn within_spatial_sketch<O: MemberOrder>(
        &self,
        scope: &'a DesignParameterScope,
        profile: &DesignSketchProfileOperand,
    ) -> Option<Selection<O>> {
        let within = self
            .within(native_stream(&scope.id)?, profile.entity_id.suffix())
            .filter(|target| {
                matches!(
                    target,
                    PickTarget::Native {
                        within: Some(NativeOwner::SpatialSketch(_)),
                    }
                )
            })?;
        selections::selection(vec![named(within, profile.record_index)]).ok()
    }

    pub(super) fn sketch_profile<O: MemberOrder>(
        &self,
        scope: &'a DesignParameterScope,
        profile: &DesignSketchProfileOperand,
    ) -> Option<Selection<O>> {
        selections::selection(self.sketch_profile_picks(scope, profile)?).ok()
    }

    /// The picks of the sketch or of its regions that `profile` selects.
    fn sketch_profile_picks(
        &self,
        scope: &'a DesignParameterScope,
        profile: &DesignSketchProfileOperand,
    ) -> Option<Vec<Picked>> {
        let stream = native_stream(&scope.id)?;
        let PickTarget::Native {
            within: Some(within),
        } = self.within(stream, profile.entity_id.suffix())?
        else {
            return None;
        };
        let NativeOwner::Sketch(sketch) = &within else {
            return None;
        };
        if profile.text_record_index.is_some() {
            let target = match self.profile_text(stream, profile) {
                Some(Ok(text)) => text,
                _ => PickTarget::Native {
                    within: Some(within.clone()),
                },
            };
            return Some(vec![named(target, profile.record_index)]);
        }
        if profile.region_selection.is_none() {
            let whole = PickTarget::Sketch(sketch.clone());
            return Some(vec![named(whole, profile.record_index)]);
        }
        Some(
            scope
                .profile_regions
                .iter()
                .find(|held| held.record_index == profile.record_index)
                .and_then(|held| self.selected_regions(&held.selected))
                .unwrap_or_else(|| {
                    let part = PickTarget::Native {
                        within: Some(within.clone()),
                    };
                    vec![named(part, profile.record_index)]
                }),
        )
    }
}

/// The records of the sketch-profile operands of the extrusion `scope`.
pub(super) fn sketch_operands(scope: &DesignParameterScope) -> Vec<u32> {
    scope
        .extrude_profile()
        .into_iter()
        .chain(scope.extrude_native_profiles().unwrap_or_default())
        .map(|profile| profile.record_index)
        .collect()
}

fn plane_outward(face: &DesignInputEntity) -> Option<PlaneValue> {
    let Some(InlineSurface::Plane(plane)) = &face.witness.surface else {
        return None;
    };
    let normal = *plane.frame().axis();
    Some(PlaneValue {
        origin: plane.origin(),
        normal: cadmpeg_ir::topology::Sense::from_reversed(face.reversed).orient(normal),
        x_axis: *plane.frame().reference(),
    })
}

pub(super) fn selects_together(selected: &DesignGroupSelection) -> bool {
    let own = selected.member_slots.iter().copied();
    let together = selected.slots.iter().copied().map(Some);
    // No member slots: the members name a body, and the slots are its faces.
    !selected.member_slots.is_empty()
        && !selected.slots.is_empty()
        && own.collect::<BTreeSet<_>>() != together.collect()
}

fn scope_component_uuid(scope: &DesignParameterScope) -> Option<String> {
    let DesignScopeOwner::Component(id) = scope.product_owner.as_ref()? else {
        return None;
    };
    definition_component_uuid(id)
}

fn definition_component_uuid(id: &ProductDefinitionId) -> Option<String> {
    let trimmed = id
        .as_str()
        .strip_suffix("/stored-frame")
        .unwrap_or(id.as_str());
    let (prefix, uuid) = trimmed.rsplit_once("model:component#")?;
    let valid_prefix = prefix.is_empty() || prefix.ends_with([':', '@', '/']);
    (valid_prefix && !uuid.is_empty() && !uuid.contains('/')).then(|| uuid.to_ascii_lowercase())
}

/// The entity that the axis or direction selection of a pattern names.
pub(super) struct NamedAxis {
    target: PickTarget,
    pub(super) holder: AxisHolder,
    /// Whether the entity is an axis of the origin of the component that owns the
    /// pattern.
    pub(super) own_origin: bool,
    /// The feature that makes the entity.
    feature: Option<FeatureId>,
    /// The line of the entity in the frame of the component that holds it.
    pub(super) line: Option<AxisValue>,
    /// Whether a sketch curve is a line, where the curve reads.
    pub(super) straight: Option<bool>,
}

/// The component that holds the entity of a pattern axis or direction.
pub(super) enum AxisHolder {
    /// The component of the pattern.
    Own,
    /// Another component. `line` is the line of the entity where that component
    /// now stands, in the frame of the component of the pattern. A pick without
    /// `context` resolves in that other component.
    Other {
        context: Option<PickContext>,
        line: Option<AxisValue>,
    },
    Unread,
}

impl NamedAxis {
    fn new(target: PickTarget, line: Option<AxisValue>) -> Self {
        Self {
            target,
            holder: AxisHolder::Own,
            own_origin: false,
            feature: None,
            line,
            straight: None,
        }
    }

    /// The line of the entity in the frame of the component of the pattern.
    pub(super) fn present_line(&self) -> Option<&AxisValue> {
        match &self.holder {
            AxisHolder::Own | AxisHolder::Unread => self.line.as_ref(),
            AxisHolder::Other { line, .. } => line.as_ref(),
        }
    }

    pub(super) fn pick(self, record: u32) -> Picked {
        Picked {
            context: match self.holder {
                AxisHolder::Other { context, .. } => context,
                AxisHolder::Own | AxisHolder::Unread => None,
            },
            ..named(self.target, record)
        }
    }
}

fn origin_line(axis: usize) -> AxisValue {
    AxisValue {
        origin: FinitePoint3::ZERO,
        direction: match axis {
            0 => UnitVector3::X_AXIS,
            1 => UnitVector3::Y_AXIS,
            _ => UnitVector3::Z_AXIS,
        },
    }
}

fn component_pick(path: OccurrencePath) -> Picked {
    Picked {
        context: Some(PickContext::Occurrence(path)),
        ..Picked::new(PickTarget::Component)
    }
}

fn principal(entity: OriginEntity) -> PickTarget {
    PickTarget::Principal {
        entity: match entity {
            OriginEntity::Axis(0) => PrincipalEntity::XAxis,
            OriginEntity::Axis(1) => PrincipalEntity::YAxis,
            OriginEntity::Axis(_) => PrincipalEntity::ZAxis,
            OriginEntity::Plane(0) => PrincipalEntity::XyPlane,
            OriginEntity::Plane(1) => PrincipalEntity::XzPlane,
            OriginEntity::Plane(_) => PrincipalEntity::YzPlane,
        },
        container: None,
    }
}

fn principal_plane(ordinal: usize) -> Option<PlaneValue> {
    let [x, y, z] = [
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
    ];
    let (normal, x_axis) = *[(z, x), (y, z), (x, y)].get(ordinal)?;
    Some(PlaneValue {
        origin: FinitePoint3::ZERO,
        normal: UnitVector3::normalized(normal)?,
        x_axis: UnitVector3::normalized(x_axis)?,
    })
}

pub(super) fn origin_pick(record: u32, entity: OriginEntity) -> Picked {
    named(principal(entity), record)
}

pub(super) fn named(target: PickTarget, record: impl Into<i64>) -> Picked {
    Picked {
        native: Some(NativeName {
            codec: cadmpeg_ir::codec_id!("f3d"),
            value: NativeNameValue::Integers(vec![record.into()]),
        }),
        ..Picked::new(target)
    }
}

pub(super) fn record<O: MemberOrder>(name: impl Into<i64>) -> Selection<O> {
    let pick = named(PickTarget::Native { within: None }, name);
    selections::selection(vec![pick]).unwrap_or_else(|_| selections::unread())
}

pub(super) fn takes_body_tails(scope: &DesignParameterScope) -> bool {
    matches!(
        scope.kind(),
        DesignFeatureKind::RemoveBody
            | DesignFeatureKind::Mirror
            | DesignFeatureKind::CPattern
            | DesignFeatureKind::CircularPattern
            | DesignFeatureKind::RPattern
            | DesignFeatureKind::RectangularPattern
            | DesignFeatureKind::PathPattern
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design_v11::body::tests::{face_operand, group, scope, scope_at, state, Document};
    use cadmpeg_f3d_native::records::feature::scope::{DesignExtrudeScope, DesignScopePayload};
    use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandRole;
    use cadmpeg_f3d_native::records::topology::extrude_selection::{
        DesignExtrudeFaceEncoding, DesignExtrudeFaceRole,
    };
    use cadmpeg_ir::design::container::Rollback;
    use cadmpeg_ir::design::selection::Picks;

    fn face_extrude_after_state_4() -> DesignParameterScope {
        let mut stored = scope(DesignScopePayload::Extrude(Some(
            DesignExtrudeScope::default(),
        )));
        stored
            .try_edit(|draft| {
                draft.previous_history_state_id = Some(4);
                draft.layout_fixture_tail();
            })
            .unwrap();
        stored.input_states = vec![state(
            4,
            vec![DesignInputEntity {
                entity: DesignGroupEntity::Face,
                slot: 7,
                witness: Witness::default(),
                reversed: false,
                plain_edge: false,
            }],
        )];
        stored
    }

    fn start_face_group() -> DesignConstructionOperandGroup {
        let mut start = group(1, 120, &[121], DesignOperandRole::FACES);
        start.operand_role = DesignConstructionOperandRole::ExtrudeFaces {
            encoding: DesignExtrudeFaceEncoding::Faces,
            usage: DesignExtrudeFaceRole::Start,
        };
        start
    }

    fn with_read(document: &Document, ids: &BTreeSet<FeatureId>, run: impl FnOnce(&Read<'_>)) {
        let root = crate::tree::file_root_id();
        let definitions = BTreeMap::from([(String::new(), root.clone())]);
        let spanned = BTreeSet::from([root.clone()]);
        let places = crate::design_v11::joint::Places::new(
            &[],
            &[],
            &crate::tree::operand_keys::OperandKeys::new(&[], &[], &[]),
        );
        let index = Index::new(
            &document.records,
            &document.ir.model.assets,
            None,
            &document.ir.geometry,
            &document.ir.design.features,
        );
        run(&Read::new(
            &index,
            &document.sketches,
            ids,
            Scope {
                definition: &root,
                spanned: &spanned,
                definitions: &definitions,
                places: &places,
                inserted: None,
            },
        ));
    }

    #[test]
    fn start_face_resolution_keeps_the_preceding_witness_and_native_name() {
        let stored = face_extrude_after_state_4();
        let mut missing = stored.clone();
        missing.input_states.clear();
        let mut plate = scope_at(DesignScopePayload::Extrude(None), 421);
        plate
            .try_edit(|draft| {
                draft.history_state_id = Some(4);
                draft.layout_fixture_tail();
            })
            .unwrap();
        let mut document = Document::new([stored, missing, plate]);
        let plate_feature =
            crate::record_ids::neutral_feature_id(&document.records.design_parameter_scopes[2]);
        document
            .records
            .design_face_operands
            .push(face_operand(121, 7));
        let mut start = start_face_group();
        with_read(
            &document,
            &BTreeSet::from([plate_feature.clone()]),
            |read| {
                let scope = &document.records.design_parameter_scopes[0];
                for usage in [
                    DesignExtrudeFaceRole::Start,
                    DesignExtrudeFaceRole::Termination,
                ] {
                    start.operand_role = DesignConstructionOperandRole::ExtrudeFaces {
                        encoding: DesignExtrudeFaceEncoding::Faces,
                        usage,
                    };
                    let selection: cadmpeg_ir::design::selection::SetSelection =
                        read.group_selection(scope, &start).unwrap();
                    assert_eq!(
                        selection.at,
                        Anchor::Pinned(Position::After(Member::Feature(plate_feature.clone())))
                    );
                    let Picks::Named(members) = selection.picks else {
                        panic!("expected named picks")
                    };
                    let pick = &members.as_slice()[0];
                    assert!(pick.resolved.is_none());
                    assert_eq!(pick.witness, Some(Witness::default()));
                    assert!(pick.native.is_some());
                }
            },
        );
    }

    #[test]
    fn members_state_a_moved_set_that_they_name_face_by_face() {
        let mut stored = face_extrude_after_state_4();
        let second_face = DesignInputEntity {
            slot: 8,
            ..stored.input_states[0].entities[0].clone()
        };
        stored.input_states[0].entities.push(second_face);
        let mut without_geometry = stored.clone();
        without_geometry.input_states.clear();
        let pair = group(1, 120, &[121, 122], DesignOperandRole::FACES);
        let picks = |slots: &[i64]| -> Vec<Picked> {
            slots
                .iter()
                .map(|slot| named(PickTarget::Native { within: None }, *slot))
                .collect()
        };
        for (second, stored, moved, expected) in [
            (8, &stored, &[7, 8][..], true),
            (8, &stored, &[8, 7], true),
            (8, &stored, &[7, 9], false),
            (8, &stored, &[7], false),
            (8, &stored, &[7, 8, 9], false),
            (7, &stored, &[7, 8], false),
            (8, &without_geometry, &[7, 8], false),
        ] {
            let mut document = Document::new([stored.clone()]);
            for operand in [face_operand(121, 7), face_operand(122, second)] {
                document.records.design_face_operands.push(operand);
            }
            with_read(&document, &BTreeSet::new(), |read| {
                let scope = &document.records.design_parameter_scopes[0];
                assert_eq!(
                    read.members_state(scope, &pair, &picks(moved)),
                    expected,
                    "{second} {moved:?}"
                );
            });
        }
    }

    #[test]
    fn start_face_without_a_stored_preceding_state_keeps_the_entering_anchor() {
        let stored = face_extrude_after_state_4();
        let mut document = Document::new([stored]);
        document
            .records
            .design_face_operands
            .push(face_operand(121, 7));
        let start = start_face_group();
        with_read(&document, &BTreeSet::new(), |read| {
            let scope = &document.records.design_parameter_scopes[0];
            let selection: cadmpeg_ir::design::selection::SetSelection =
                read.group_selection(scope, &start).unwrap();
            let Picks::Named(members) = selection.picks else {
                panic!("expected named picks")
            };
            assert!(members.as_slice()[0].resolved.is_none());
            assert_eq!(selection.at, Anchor::Input);
        });
    }

    #[test]
    fn a_sketch_line_runs_from_its_start_to_its_end_in_the_plane_of_its_sketch() {
        use cadmpeg_ir::design::construction::Construction;
        use cadmpeg_ir::design::evaluation::EvaluationStatus;
        use cadmpeg_ir::design::ops::sketch::{Sketch, SketchSolve};
        use cadmpeg_ir::math::Point2;
        use cadmpeg_ir::scalar::FinitePoint2;

        let sketch = SketchId::mint("f3d:model:sketch#1").unwrap();
        let line = SketchEntityId::mint("f3d:model:sketch-entity#1").unwrap();
        let mut document = Document::new([scope(DesignFeatureKind::Revolve)]);
        document.sketches.records = vec![Sketch::new(
            sketch.clone(),
            FeatureId::mint("f3d:model:feature#sketch").unwrap(),
            SketchPlane::Placed(Box::new(Construction::new(
                Vec::new(),
                Some(FrameValue {
                    origin: FinitePoint3::ZERO,
                    x_axis: UnitVector3::Y_AXIS,
                    y_axis: UnitVector3::Z_AXIS,
                    z_axis: UnitVector3::X_AXIS,
                }),
            ))),
            SketchSolve::new(EvaluationStatus::Current),
        )];
        document.sketches.entities = vec![SketchEntity::new(
            line.clone(),
            sketch,
            EntityDefinition::Free(PlanarCurve::Line {
                start: FinitePoint2::new(Point2::new(3.0, 5.0)).unwrap(),
                end: FinitePoint2::new(Point2::new(3.0, 1.0)).unwrap(),
            }),
        )];
        with_read(&document, &BTreeSet::new(), |read| {
            let pick = named(PickTarget::SketchEntity(line.clone()), 1);
            assert_eq!(
                read.line_direction(&pick),
                Some(Vector3::new(0.0, 0.0, -1.0))
            );
        });
    }

    #[test]
    fn a_record_of_an_item_names_the_linked_scope_that_states_its_operation() {
        use crate::design_v11::body::tests::{scope_at, Document, STREAM};
        use crate::design_v11::tests::{tail_flags, timeline};
        use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;

        let mut item = scope_at(DesignFeatureKind::Extrude, 2);
        item.linked_scopes = vec![2, 3];
        item.tail_flags = Some(tail_flags([false; 2], true, false));
        let mut operation = scope_at(DesignFeatureKind::Extrude, 3);
        operation
            .try_edit(|draft| {
                draft.previous_history_state_id = Some(5);
                draft.history_state_id = Some(6);
                draft.layout_fixture_tail();
            })
            .unwrap();
        let named = operation.id.clone();
        let later = scope_at(DesignFeatureKind::Mirror, 1);
        let mut document = Document::new([later, item, operation]);
        document.records.design_feature_timelines = vec![timeline(STREAM, 0, &[2, 1])];
        with_read(&document, &BTreeSet::new(), |read| {
            let later = &document.records.design_parameter_scopes[0];
            for record in [2, 3] {
                let scope = read.scope(later, record).expect("the scope of the record");
                assert_eq!(scope.id, named, "{record}");
            }
        });
    }

    #[test]
    fn a_remove_body_tail_pick_omits_within_when_creator_does_not_precede_it() {
        use crate::design::decode::body_reference_tails::TailBodyNodes;
        use crate::design_v11::body::tests::{group, scope_at, Document, STREAM};
        use cadmpeg_f3d_native::records::feature::combine::DesignCombineBodyNode;
        use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;
        use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;
        use cadmpeg_ir::design::ids::ContainerId;

        let consumer = scope_at(DesignFeatureKind::RemoveBody, 1);
        let creator = scope_at(DesignFeatureKind::Extrude, 2);
        let consumer_id = crate::record_ids::neutral_feature_id(&consumer);
        let creator_id = crate::record_ids::neutral_feature_id(&creator);
        let group = group(0, 100, &[21], DesignOperandRole::BODIES_A);
        let mut document =
            Document::new([consumer.clone(), creator.clone()]).groups([group.clone()]);
        document.body_tails = vec![TailBodyNodes {
            tail_id: format!("{STREAM}:design-body-reference-tail#21"),
            tail_record_index: 21,
            nodes: vec![DesignCombineBodyNode {
                record_index: 31,
                body_entity_suffix: 7,
                creating_scope_record_index: 2,
            }],
        }];
        let root = crate::tree::file_root_id();
        let definitions = BTreeMap::from([(String::new(), root.clone())]);
        let spanned = BTreeSet::from([root.clone()]);
        let places = crate::design_v11::joint::Places::new(
            &[],
            &[],
            &crate::tree::operand_keys::OperandKeys::new(&[], &[], &[]),
        );
        let mut index = Index::new(
            &document.records,
            &document.ir.model.assets,
            None,
            &document.ir.geometry,
            &document.ir.design.features,
        );
        index.body_tails = document.body_tails.clone();
        let features = BTreeSet::from([consumer_id.clone(), creator_id.clone()]);
        let timeline = |members: Vec<Member>| {
            vec![Container::Ordered {
                id: ContainerId::mint("f3d:design:timeline#root").unwrap(),
                kind: cadmpeg_ir::design::container::OrderedKind::Timeline,
                members,
                folders: Vec::new(),
                rollback: Some(Rollback::End),
                name: None,
                placement: None,
            }]
        };
        let pick_within = |members: Vec<Member>| {
            let mut read = Read::new(
                &index,
                &document.sketches,
                &features,
                Scope {
                    definition: &root,
                    spanned: &spanned,
                    definitions: &definitions,
                    places: &places,
                    inserted: None,
                },
            );
            read.order = Some(FeatureOrder::new(&timeline(members)));
            let scope = &document.records.design_parameter_scopes[0];
            read.members(scope, &group)[0].target.clone()
        };
        assert_eq!(
            pick_within(vec![
                Member::Feature(consumer_id.clone()),
                Member::Feature(creator_id.clone()),
            ]),
            PickTarget::Native { within: None }
        );
        assert_eq!(
            pick_within(vec![
                Member::Feature(creator_id.clone()),
                Member::Feature(consumer_id.clone()),
            ]),
            PickTarget::Native {
                within: Some(NativeOwner::Feature(creator_id)),
            }
        );
    }

    #[test]
    fn feature_order_respects_nesting_unordered_and_rollback() {
        use cadmpeg_ir::design::ids::ContainerId;

        let fid = |name: &str| FeatureId::mint(format!("f3d:model:feature#{name}")).unwrap();
        let cid = |name: &str| ContainerId::mint(format!("f3d:design:container#{name}")).unwrap();
        let (a, b, c, d, u1, u2) = (fid("a"), fid("b"), fid("c"), fid("d"), fid("u1"), fid("u2"));
        let containers = vec![
            Container::Ordered {
                id: cid("root"),
                kind: cadmpeg_ir::design::container::OrderedKind::Timeline,
                members: vec![
                    Member::Container(cid("child")),
                    Member::Container(cid("unordered")),
                    Member::Feature(d.clone()),
                ],
                folders: Vec::new(),
                rollback: Some(Rollback::End),
                name: None,
                placement: None,
            },
            Container::Ordered {
                id: cid("child"),
                kind: cadmpeg_ir::design::container::OrderedKind::Timeline,
                members: vec![
                    Member::Feature(a.clone()),
                    Member::Feature(b.clone()),
                    Member::Feature(c.clone()),
                ],
                folders: Vec::new(),
                rollback: Some(Rollback::Before(Member::Feature(c.clone()))),
                name: None,
                placement: None,
            },
            Container::Unordered {
                id: cid("unordered"),
                kind: cadmpeg_ir::design::container::UnorderedKind::Group,
                members: BTreeSet::from([Member::Feature(u1.clone()), Member::Feature(u2.clone())]),
                name: None,
            },
        ];
        let order = FeatureOrder::new(&containers);
        assert!(order.precedes(&a, &b));
        assert!(!order.precedes(&b, &a));
        assert!(!order.precedes(&a, &a));
        assert!(order.precedes(&a, &d));
        assert!(!order.precedes(&c, &d));
        assert!(!order.precedes(&u1, &u2));
        assert!(order.precedes(&a, &u1));
        assert!(order.precedes(&u1, &d));
    }
}
