// SPDX-License-Identifier: Apache-2.0
//! The operands that a Fusion scope stores, as selections of the design layer
//! (§5.6). A selection names one pick per operand record: the pick's name is
//! the record's index in its Design stream, its target is the design record
//! that the operand names, and its witness is the geometry of the entity that
//! the operand resolves to in the state before the feature.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_ir::assets::{Asset, AssetContent};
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
    PickContext, PickResolution, PickTarget, Picked, Picks, PrincipalEntity, RuleTerm, Selection,
    SelectionRule, UnresolvedPick, Witness,
};
use cadmpeg_ir::geometry::{InlineSurface, ProceduralSurface};
use cadmpeg_ir::ids::{BodyId, OccurrenceId, ProductDefinitionId, SubdId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::subd::SubdSurface;
use cadmpeg_ir::topology::{Body, BodyKind};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::units::UnitVector3;
use cadmpeg_ir::Exactness;

use super::combine_tools::{self, Inserted};
use super::joint::Places;
use super::records::Records;
use super::unresolved_reason;
use super::{selections, sketch};
use crate::design::decode::meta::{
    classify_origin_entity, component_origins, is_construction_axis_entity,
    is_construction_plane_entity, sole_origin, OriginClassification, OriginEntity,
};
use crate::design::decode::operands::work_constructions::TRACKED_ENTITY_IDENTITY_TYPE_GUID;
use crate::design::face_resolve::placement_origin;
use crate::ids::native_stream;
use crate::records::bodies::by_entity::BodyRows;
use crate::records::canvas::DesignCanvasImage;
use crate::records::decal::DesignDecalImage;
use crate::records::entity_header::{SegmentType, SegmentTypeData};
use crate::records::feature::combine::DesignCombineOperation;
use crate::records::feature::derived_base::{
    derived_base_groups, derived_base_owner, partly_captured_owners,
};
use crate::records::feature::extrude::limit_face::DesignExtrudeLimitFace;
use crate::records::feature::extrude::profile_places::DesignProfilePlaces;
use crate::records::feature::hole::DesignHoleFaceSelection;
use crate::records::feature::input_state::DesignInputEntity;
use crate::records::feature::owner::DesignScopeOwner;
use crate::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignWorkPlaneInputSelection,
};
use crate::records::feature::surface_ops::DesignSurfaceTrimOperation;
use crate::records::feature::swept_selection::{DesignSelectedProfile, DesignSelectedRegions};
use crate::records::feature::thread::DesignThreadConstruction;
use crate::records::inline_mesh::DesignInlineMesh;
use crate::records::mesh::DesignMeshBody;
use crate::records::parameters::DesignParameterOwner;
use crate::records::placement_construction::DesignPlacementConstruction;
use crate::records::sheet_metal_settings::DesignSheetMetalSettings;
use crate::records::sketch_geometry::{SketchCurveIdentity, SketchPoint};
use crate::records::sketch_placement::{DesignSketchPlacement, SketchPlacementMatrix};
use crate::records::topology::body_recipe::DesignBodyRecipeOperand;
use crate::records::topology::construction::{
    DesignConstructionOperandGroup, DesignGroupEntity, DesignGroupSelection, DesignMemberEvidence,
};
use crate::records::topology::edge_identity::DesignEdgeOperand;
use crate::records::topology::entity_selection::{
    DesignEntitySelectionOperand, DesignProfileCurveSelection,
};
use crate::records::topology::extrude_selection::DesignOperandRole;
use crate::records::topology::face::{DesignFaceOperand, DesignFaceSourceGroup};
use crate::records::topology::fillet::DesignFilletRadiusGroup;
use crate::records::topology::sketch_profile::DesignSketchProfileOperand;
use cadmpeg_core::decode::unique_index;

/// The stream, the record index of the scope, and the record index of an
/// operand of that scope.
type OperandKey<'a> = (&'a str, u32, u32);

/// An edge of a history state: the state, where the operand names it, and the
/// edge's slot.
type EdgeSlot = (Option<i64>, i64);

/// The records of the design by the references that name them. A key that two
/// records have names neither of them.
pub(super) struct Index<'a> {
    pub(super) body_tails: Vec<crate::design::decode::body_reference_tails::TailBodyNodes>,
    assets: &'a [Asset],
    combine_deletions: HashMap<String, bool>,
    pub(super) face_operands: &'a [DesignFaceOperand],
    scopes: HashMap<(&'a str, u32), Option<&'a DesignParameterScope>>,
    groups: HashMap<(&'a str, u32), Vec<&'a DesignConstructionOperandGroup>>,
    faces: HashMap<OperandKey<'a>, Option<&'a DesignFaceOperand>>,
    direct_faces: HashMap<(&'a str, u32), Vec<&'a DesignFaceOperand>>,
    entities: HashMap<OperandKey<'a>, Option<&'a DesignEntitySelectionOperand>>,
    body_recipes: HashMap<OperandKey<'a>, Option<&'a DesignBodyRecipeOperand>>,
    pub(super) design_types: &'a [SegmentType],
    profile_curves: HashMap<OperandKey<'a>, Option<&'a DesignProfileCurveSelection>>,
    edges: HashMap<OperandKey<'a>, Option<EdgeSlot>>,
    group_faces: HashMap<OperandKey<'a>, Option<(i64, i64)>>,
    edge_operands: HashMap<OperandKey<'a>, Option<&'a DesignEdgeOperand>>,
    fillet_radius_groups: HashMap<(&'a str, u32), Vec<&'a DesignFilletRadiusGroup>>,
    scalar_owners: HashMap<OperandKey<'a>, Option<&'a DesignParameterOwner>>,
    pub(super) placements: &'a [DesignPlacementConstruction],
    sketch_placements: HashMap<(&'a str, u64), Option<&'a DesignSketchPlacement>>,
    sketch_placements_by_scope: HashMap<(&'a str, u32), Option<&'a DesignSketchPlacement>>,
    curves: HashMap<(&'a str, u32, u64), Vec<&'a SketchCurveIdentity>>,
    curves_by_record: HashMap<(&'a str, u32), Option<&'a SketchCurveIdentity>>,
    points: HashMap<(&'a str, u64, u64), Option<&'a SketchPoint>>,
    origins: HashMap<&'a str, HashMap<u64, OriginEntity>>,
    component_origins: HashMap<&'a str, HashMap<String, HashMap<u64, OriginEntity>>>,
    root_component_uuids: HashMap<&'a str, String>,
    trim_cells: HashMap<(&'a str, u32), Option<&'a DesignSurfaceTrimOperation>>,
    settings: HashMap<(&'a str, u64), Option<&'a DesignSheetMetalSettings>>,
    threads: HashMap<(&'a str, u32), Vec<(&'a DesignParameterScope, &'a DesignThreadConstruction)>>,
    face_sources: HashMap<(&'a str, u32), Option<&'a DesignFaceSourceGroup>>,
    bodies: HashMap<&'a BodyId, &'a Body>,
    cages: HashMap<&'a SubdId, &'a SubdSurface>,
    procedural_surfaces: &'a [ProceduralSurface],
    body_rows: BodyRows<'a>,
    meshes: HashMap<(&'a str, u32), Vec<&'a DesignMeshBody>>,
    /// The mesh imports that list a body without a joined mesh.
    partial_meshes: HashSet<(&'a str, u32)>,
    inline_meshes: HashMap<(&'a str, u32), Option<&'a DesignInlineMesh>>,
    canvases: HashMap<(&'a str, u32), Option<&'a DesignCanvasImage>>,
    decals: HashMap<(&'a str, u32), Option<&'a DesignDecalImage>>,
    derived_bases: HashMap<(&'a str, u32), Vec<&'a DesignParameterScope>>,
    /// The owners of the derived base scopes that no group holds beside it.
    partly_captured: HashSet<(&'a str, u32)>,
    work_points: HashMap<FeatureId, FinitePoint3>,
    /// The features as the history left them.
    history: &'a [Feature],
    records: &'a Records,
    scope_histories: HashMap<String, String>,
}

/// The order of the features in the containers of a design (cadir-v11.md
/// §5.3).
pub(super) struct FeatureOrder {
    /// `(container_index, member_index)` for each feature placed in a container.
    features: HashMap<FeatureId, (usize, usize)>,
    /// `(parent_container_index, member_index)` for each child container.
    containers: crate::history_records::fast_map::FastMap<usize, (usize, usize)>,
    /// Ordering kind and rollback cutoff for each container index.
    kinds: Vec<ContainerOrder>,
}

enum ContainerOrder {
    Ordered { before_rollback: Option<usize> },
    Unordered,
    Unstated,
}

impl FeatureOrder {
    pub(super) fn new(containers: &[Container]) -> Self {
        let id_to_index: HashMap<&ContainerId, usize> = containers
            .iter()
            .enumerate()
            .map(|(index, container)| (container.id(), index))
            .collect();
        let mut features = HashMap::new();
        let mut container_places = crate::history_records::fast_map::FastMap::default();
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

    /// Whether the state that `holder` enters rests on `target`. `None` where
    /// `holder` has no place, and where a container that decides states no
    /// order.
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

    /// Whether nothing states that `target` is not before `holder`.
    pub(super) fn precedes(&self, target: &FeatureId, holder: &FeatureId) -> bool {
        self.before(target, holder).unwrap_or(true)
    }
}

/// How the frame of a profile sketch lies in the frame of the bodies that its
/// extrusion works on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum ProfileFrame {
    /// The sketch and the bodies have one frame.
    Shared,
    /// The placement of the sketch's component in the component of the bodies,
    /// in centimetres, at the pick of the profile.
    Placed(SketchPlacementMatrix),
    /// The sketch belongs to another component, whose placement is not read.
    Unknown,
}

/// The operands of one design scope.
pub(super) struct Read<'a> {
    pub(super) index: &'a Index<'a>,
    pub(super) features: &'a BTreeSet<FeatureId>,
    pub(super) order: Option<FeatureOrder>,
    scope: Scope<'a>,
    pub(super) unordered_sketches: BTreeSet<SketchId>,
    pub(super) unordered_profile_entities: BTreeSet<SketchEntityId>,
    /// The component of the feature that owns each sketch, where it states one.
    pub(super) sketch_components: HashMap<SketchId, ProductDefinitionId>,
    sketch_entities: HashMap<&'a str, Option<PickTarget>>,
    planar_entities: &'a [SketchEntity<Planar>],
    sketch_planes: HashMap<&'a SketchId, Option<FrameValue>>,
    spatial_entities_by_id: HashMap<&'a SpatialSketchEntityId, &'a SketchEntity<Spatial>>,
    sketches: BTreeSet<&'a SketchId>,
    entity_ids: BTreeSet<&'a SketchEntityId>,
    spatial_sketches: BTreeSet<&'a SpatialSketchId>,
    spatial_entity_ids: BTreeSet<&'a SpatialSketchEntityId>,
    /// The document tolerances of the design.
    pub(super) tolerances: cadmpeg_ir::units::Tolerances,
}

/// How a feature reaches the component of its limit face.
pub(super) struct LimitReach {
    /// `None` where the face lies in the occurrence of the feature, or in its
    /// component where the stored component of the Extrude is another.
    pub(super) context: Option<PickContext>,
    /// The current placement of the component in the one that the Extrude
    /// works in, in millimetres, where it is finite.
    pub(super) placement: Option<Transform>,
    /// Whether the stored component of the Extrude is the one that it states.
    pub(super) own_confirmed: bool,
}

/// How a feature reaches the other component that holds its profile.
pub(super) struct ProfileReach {
    pub(super) context: PickContext,
    /// The placement of that component in the component of the feature at the
    /// pick, in millimetres.
    pub(super) picked: Transform,
    /// The current one, where it is finite.
    pub(super) present: Option<Transform>,
}

/// The definitions that a design scope belongs to.
#[derive(Clone, Copy)]
pub(super) struct Scope<'a> {
    pub(super) definition: &'a ProductDefinitionId,
    /// The definitions that the scope spans.
    pub(super) spanned: &'a BTreeSet<ProductDefinitionId>,
    /// The definition of the scope that holds each document.
    pub(super) definitions: &'a BTreeMap<String, ProductDefinitionId>,
    pub(super) places: &'a Places<'a>,
    /// The designs that the archive of the scope inserts, where it is one.
    pub(super) inserted: Option<&'a Inserted<'a>>,
}

impl<'a> Index<'a> {
    pub(super) fn new(
        records: &'a Records,
        assets: &'a [Asset],
        scope_histories: Option<&HashMap<String, String>>,
        (bodies, cages, procedural_surfaces): (
            &'a [Body],
            &'a [SubdSurface],
            &'a [ProceduralSurface],
        ),
        history: &'a [Feature],
    ) -> Self {
        let empty = HashMap::new();
        let scope_histories = scope_histories.unwrap_or(&empty);
        let combine_deletions = records
            .design_parameter_scopes
            .iter()
            .filter_map(|scope| {
                let combine = scope.combine_operation()?;
                if !combine.keep_tools
                    || combine.operation != crate::records::feature::combine::BooleanKind::Join
                {
                    return None;
                }
                if records.body_slots.is_populated() {
                    let state_id = scope.history_state_id()?;
                    let previous = records
                        .body_slots
                        .previous_state(scope, scope_histories.get(&scope.id))?;
                    if !scope_histories.contains_key(&scope.id) {
                        records
                            .body_slots
                            .unique_history_state_pair(state_id, previous)?;
                    }
                }
                let deleted = crate::history::feature_outputs::combine_deletes_solid(
                    scope,
                    &records.histories,
                    scope_histories,
                )?;
                Some((scope.id.clone(), deleted))
            })
            .collect();
        let mut groups = HashMap::<_, Vec<_>>::new();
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
        let mut by_owner = HashMap::<_, Vec<_>>::new();
        let mut by_record = HashMap::<_, Option<&SketchCurveIdentity>>::new();
        for curve in &records.sketch_curve_identities {
            if let Some(stream) = native_stream(&curve.id) {
                by_record
                    .entry((stream, curve.record_index))
                    .and_modify(|held| *held = None)
                    .or_insert(Some(curve));
                if let Some(owner) = curve.owner_reference {
                    by_owner
                        .entry((stream, owner, curve.primary_id.get()))
                        .or_default()
                        .push(curve);
                }
            }
        }
        let mut threads = HashMap::<_, Vec<_>>::new();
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
        let mut meshes = HashMap::<_, Vec<_>>::new();
        let mut partial_meshes = HashSet::new();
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
        let mut direct_faces = HashMap::<_, Vec<_>>::new();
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
        let mut fillet_radius_groups = HashMap::<_, Vec<_>>::new();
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
        Self {
            body_tails: Vec::new(),
            assets,
            combine_deletions,
            threads,
            face_operands: &records.design_face_operands,
            design_types: &records.design_types,
            body_recipes: unique_index(records.design_body_recipe_operands.iter().filter_map(
                |operand| {
                    let stream = native_stream(&operand.id)?;
                    Some((
                        (stream, operand.scope_record_index, operand.record_index()),
                        operand,
                    ))
                },
            )),
            scopes: unique_index(records.design_parameter_scopes.iter().filter_map(|scope| {
                Some(((native_stream(&scope.id)?, scope.record_index), scope))
            })),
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
            curves: by_owner,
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
            origins: {
                let streams = records
                    .design_parameter_scopes
                    .iter()
                    .filter_map(|scope| native_stream(&scope.id))
                    .collect::<BTreeSet<_>>();
                streams
                    .into_iter()
                    .map(|stream| (stream, sole_origin(&records.design_types, stream)))
                    .collect()
            },
            component_origins: {
                let mut map = HashMap::new();
                for stream in records
                    .design_parameter_scopes
                    .iter()
                    .filter_map(|scope| native_stream(&scope.id))
                    .collect::<BTreeSet<_>>()
                {
                    map.insert(
                        stream,
                        component_origins(
                            &records.design_types,
                            stream,
                            &records.design_component_naming_spaces,
                        ),
                    );
                }
                map
            },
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
            bodies: bodies.iter().map(|body| (&body.id, body)).collect(),
            cages: cages.iter().map(|cage| (&cage.id, cage)).collect(),
            procedural_surfaces,
            history,
            records,
            scope_histories: scope_histories.clone(),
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
            derived_bases: derived_base_groups(&records.design_parameter_scopes),
            partly_captured: partly_captured_owners(&records.design_parameter_scopes),
            work_points:
                records
                    .design_parameter_scopes
                    .iter()
                    .filter_map(|scope| {
                        let crate::records::feature::scope::DesignScopePayload::WorkPoint(Some(
                            stored,
                        )) = scope.payload()
                        else {
                            return None;
                        };
                        let pt = crate::design::datum::position(stored)?;
                        Some((crate::record_ids::neutral_feature_id(scope), pt))
                    })
                    .collect(),
        }
    }
}

impl<'a> Read<'a> {
    /// The operands of `scope`, whose design holds `sketches` and `features`.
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
            sketch_components: HashMap::new(),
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
            order: None,
        }
    }

    /// The current bodies that the entities `suffixes` of the stream of
    /// `scope` bind.
    pub(super) fn bound_bodies(
        &self,
        scope: &'a DesignParameterScope,
        suffixes: impl IntoIterator<Item = u64>,
    ) -> Option<Vec<BodyId>> {
        let stream = native_stream(&scope.id)?;
        let bodies = suffixes
            .into_iter()
            .map(|suffix| self.index.body_rows.row(stream, suffix)?.body.clone())
            .collect::<Option<Vec<_>>>()?;
        self.current(bodies)
    }

    /// The current bodies that the feature of `scope` produces.
    pub(super) fn outputs(&self, scope: &DesignParameterScope) -> Option<Vec<BodyId>> {
        self.current(scope.output_bodies.clone())
    }

    /// `bodies`, where each is a body of the current geometry and none is
    /// named twice.
    fn current(&self, bodies: Vec<BodyId>) -> Option<Vec<BodyId>> {
        let distinct = bodies.iter().collect::<BTreeSet<_>>();
        let held = |body: &&BodyId| self.index.bodies.contains_key(*body);
        (distinct.len() == bodies.len() && distinct.iter().all(held)).then_some(bodies)
    }

    /// Whether the scope's history transition deletes a solid body.
    pub(super) fn combine_deletes_solid(&self, scope: &DesignParameterScope) -> Option<bool> {
        self.index.combine_deletions.get(&scope.id).copied()
    }

    /// The procedural surfaces of the model.
    pub(super) fn procedural_surfaces(&self) -> &'a [ProceduralSurface] {
        self.index.procedural_surfaces
    }

    /// The control cages `ids`.
    pub(super) fn cages(&self, ids: &[SubdId]) -> Option<Vec<SubdSurface>> {
        ids.iter()
            .map(|id| self.index.cages.get(id).map(|cage| (*cage).clone()))
            .collect()
    }

    /// The mesh bodies that the mesh import `scope` adds, in its order.
    pub(super) fn meshes(&self, scope: &'a DesignParameterScope) -> &[&'a DesignMeshBody] {
        native_stream(&scope.id)
            .and_then(|stream| self.index.meshes.get(&(stream, scope.record_index)))
            .map_or(&[], Vec::as_slice)
    }

    /// Whether the mesh import `scope` lists a body without a joined mesh.
    pub(super) fn lists_absent_mesh(&self, scope: &DesignParameterScope) -> bool {
        native_stream(&scope.id).is_some_and(|stream| {
            self.index
                .partial_meshes
                .contains(&(stream, scope.record_index))
        })
    }

    /// The one mesh that the `Mesh` scope `scope` stores in its stream.
    pub(super) fn inline_mesh(
        &self,
        scope: &'a DesignParameterScope,
    ) -> Option<&'a DesignInlineMesh> {
        *self
            .index
            .inline_meshes
            .get(&(native_stream(&scope.id)?, scope.record_index))?
    }

    /// The image record of the canvas `scope`.
    pub(super) fn canvas(&self, scope: &'a DesignParameterScope) -> Option<&'a DesignCanvasImage> {
        *self
            .index
            .canvases
            .get(&(native_stream(&scope.id)?, scope.record_index))?
    }

    /// The image record of the decal `scope`.
    pub(super) fn decal(&self, scope: &'a DesignParameterScope) -> Option<&'a DesignDecalImage> {
        *self
            .index
            .decals
            .get(&(native_stream(&scope.id)?, scope.record_index))?
    }

    /// The image `name` of the document that holds the image record `record`,
    /// else the external image that stands for it.
    pub(super) fn image(&self, record: &str, name: &str) -> Option<&'a Asset> {
        let document = crate::ids::document_prefix(native_stream(record)?);
        let mut embedded = self.index.assets.iter().filter(|asset| {
            matches!(asset.content, AssetContent::Embedded { .. })
                && crate::ids::document_prefix(asset.id.as_str()) == document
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

    /// The derived base scopes that `scope` leads as one feature: none of the
    /// others is a feature of its own.
    pub(super) fn derived_bases(
        &self,
        scope: &'a DesignParameterScope,
    ) -> Option<&[&'a DesignParameterScope]> {
        let key = (native_stream(&scope.id)?, derived_base_owner(scope)?);
        let group = self.index.derived_bases.get(&key)?;
        let (first, rest) = group.split_first()?;
        (first.id == scope.id
            && !rest.iter().any(|other| {
                self.features
                    .contains(&crate::record_ids::neutral_feature_id(other))
            }))
        .then_some(group)
    }

    /// Whether the owner of the derived base `scope` owns another source-pair
    /// scope, whose body the feature of `scope` leaves out.
    pub(super) fn partly_captured(&self, scope: &'a DesignParameterScope) -> bool {
        native_stream(&scope.id)
            .zip(derived_base_owner(scope))
            .is_some_and(|key| self.index.partly_captured.contains(&key))
    }

    /// Whether every body that the feature of `scope` produces resolves and
    /// has `kind`.
    pub(super) fn outputs_are(&self, scope: &DesignParameterScope, kind: BodyKind) -> bool {
        scope.output_bodies.iter().all(|output| {
            self.index
                .bodies
                .get(output)
                .is_some_and(|body| body.kind == kind)
        })
    }

    /// The form of every body that the feature of `scope` produces. Where it has
    /// no current output body, the bodies that its history transition inserts
    /// give the form.
    pub(super) fn form(&self, scope: &DesignParameterScope) -> Option<BodyForm> {
        let mut kinds = scope
            .output_bodies
            .iter()
            .map(|output| self.index.bodies.get(output).map(|body| body.kind));
        let kind = match kinds.next() {
            Some(kind) => kind?,
            None => scope.inserted_body_kind?,
        };
        kinds.all(|other| other == Some(kind)).then_some(())?;
        match kind {
            BodyKind::Solid => Some(BodyForm::Solid),
            BodyKind::Sheet => Some(BodyForm::Sheet),
            _ => None,
        }
    }

    /// The scope of the stream of `scope` at `record`.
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

    /// The operand groups of `scope` in the order of its reference table.
    pub(super) fn groups(
        &self,
        scope: &'a DesignParameterScope,
    ) -> &[&'a DesignConstructionOperandGroup] {
        native_stream(&scope.id)
            .and_then(|stream| self.index.groups.get(&(stream, scope.record_index)))
            .map_or(&[], Vec::as_slice)
    }

    /// The group of `scope` at `record`.
    pub(super) fn group_at(
        &self,
        scope: &'a DesignParameterScope,
        record: u32,
    ) -> Option<&'a DesignConstructionOperandGroup> {
        let mut groups = self.groups(scope).iter();
        groups.find(|group| group.record_index == record).copied()
    }

    /// The one group of `scope` that has members and `role`.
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

    /// The entity selection of `scope` at `record`.
    pub(super) fn entity(
        &self,
        scope: &'a DesignParameterScope,
        record: u32,
    ) -> Option<&'a DesignEntitySelectionOperand> {
        let key = (native_stream(&scope.id)?, scope.record_index, record);
        *self.index.entities.get(&key)?
    }

    /// The one type registration of `record` in the bulk stream entry
    /// `stream`, where the stream's type table lists it under exactly one type.
    pub(super) fn sole_type(&self, stream: &str, record: u32) -> Option<&'a SegmentTypeData> {
        let mut types = self.index.design_types.iter().filter(|design_type| {
            native_stream(design_type.id()).is_some_and(|scope| {
                crate::design::decode::meta::meta_scope_matches_bulk(scope, stream)
            }) && design_type
                .entities
                .values()
                .any(|entity| *entity == u64::from(record))
        });
        let design_type = types.next()?;
        types.next().is_none().then_some(&**design_type)
    }

    /// Whether the operand record of `scope` at `record` is read, as a face, a
    /// body recipe or an entity selection.
    pub(super) fn is_typed(&self, scope: &'a DesignParameterScope, record: u32) -> bool {
        self.entity(scope, record).is_some()
            || self.face(scope, record).is_some()
            || native_stream(&scope.id).is_some_and(|stream| {
                let key = (stream, scope.record_index, record);
                self.index.body_recipes.contains_key(&key)
            })
    }

    /// The whole-body recipe operand of `scope` at `record`.
    pub(super) fn body_recipe(
        &self,
        scope: &'a DesignParameterScope,
        record: u32,
    ) -> Option<&'a DesignBodyRecipeOperand> {
        let key = (native_stream(&scope.id)?, scope.record_index, record);
        *self.index.body_recipes.get(&key)?
    }

    /// The settings record of `scope` at `record`, else the one that names
    /// the scope as its owner and that the scope references.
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

    /// The rule that `settings` of the stream of `scope` names.
    pub(super) fn rule(
        &self,
        scope: &DesignParameterScope,
        settings: &DesignSheetMetalSettings,
    ) -> Option<SheetMetalRuleId> {
        self.rule_record(scope, settings.rule_record_index)
    }

    /// The rule at `record` of the stream of `scope`.
    pub(super) fn rule_record(
        &self,
        scope: &DesignParameterScope,
        record: u64,
    ) -> Option<SheetMetalRuleId> {
        let stream = native_stream(&scope.id)?;
        let definition = self
            .scope
            .definitions
            .get(crate::ids::document_prefix(stream))?;
        Some(crate::ids::neutral_sheet_metal_rule_id(
            definition, stream, record,
        ))
    }

    /// The record of each source shape that the Face feature `scope` names, and
    /// the sketch-profile operand of its source pair.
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

    /// The cell table of the surface trim `scope`.
    pub(super) fn trim_cells(
        &self,
        scope: &DesignParameterScope,
    ) -> Option<&'a DesignSurfaceTrimOperation> {
        *self
            .index
            .trim_cells
            .get(&(native_stream(&scope.id)?, scope.record_index))?
    }

    /// The scalar owner of `scope` at `record`.
    pub(super) fn scalar_owner(
        &self,
        scope: &'a DesignParameterScope,
        record: u32,
    ) -> Option<&'a DesignParameterOwner> {
        let key = (native_stream(&scope.id)?, scope.record_index, record);
        *self.index.scalar_owners.get(&key)?
    }

    /// The face operand of `scope` at `record`.
    pub(super) fn face(
        &self,
        scope: &'a DesignParameterScope,
        record: u32,
    ) -> Option<&'a DesignFaceOperand> {
        let key = (native_stream(&scope.id)?, scope.record_index, record);
        *self.index.faces.get(&key)?
    }

    /// The face operands that `scope` references outside its groups, in the
    /// order of its reference table.
    pub(super) fn direct_faces(&self, scope: &'a DesignParameterScope) -> &[&'a DesignFaceOperand] {
        native_stream(&scope.id)
            .and_then(|stream| self.index.direct_faces.get(&(stream, scope.record_index)))
            .map_or(&[], Vec::as_slice)
    }

    /// The threads of the stream of `hole` that name it as their hole.
    pub(super) fn threads(
        &self,
        hole: &'a DesignParameterScope,
    ) -> &[(&'a DesignParameterScope, &'a DesignThreadConstruction)] {
        native_stream(&hole.id)
            .and_then(|stream| self.index.threads.get(&(stream, hole.record_index)))
            .map_or(&[], Vec::as_slice)
    }

    /// The pick of the operand of `scope` at `record`.
    pub(super) fn pick(&self, scope: &'a DesignParameterScope, record: u32) -> Picked {
        let target = self.target(scope, record);
        // The numbers of a selection that names a design object belong to the
        // Design stream. The history numbers its entities on its own, so an
        // edge with one of these numbers has no relation to the object. One
        // number of an identity record of no known type that names a sketch
        // curve can be meant as that of an edge.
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

    /// Whether the operand of `scope` at `record` stores one number alone.
    fn is_one_number(&self, scope: &'a DesignParameterScope, record: u32) -> bool {
        self.entity(scope, record).is_some_and(|selection| {
            selection.secondary().is_none() && selection.sketch_point().is_none()
        })
    }

    /// Whether the type of the identity record of the selection of `scope` at
    /// `record` makes its number that of a Design record.
    fn identifies_a_design_record(&self, scope: &'a DesignParameterScope, record: u32) -> bool {
        let stream = native_stream(&scope.id)
            .and_then(|stream| stream.strip_prefix("f3d:"))
            .and_then(crate::ids::decode_identity_key_component);
        self.entity(scope, record)
            .zip(stream)
            .and_then(|(selection, stream)| {
                self.sole_type(&stream, selection.identity_record_index())
            })
            .is_some_and(|identity| {
                identity.version == 0
                    && identity
                        .type_guid
                        .as_str()
                        .eq_ignore_ascii_case(TRACKED_ENTITY_IDENTITY_TYPE_GUID)
            })
    }

    /// The operands of `scope` whose one number names a design object and an
    /// entity of the state before the feature, and whose identity record has
    /// no type that says which of them it is.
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

    /// The anchor of the state whose identity is `state` in the history that
    /// `scope` binds: the position after the item that commits it. `None` where
    /// no other item of this document commits it.
    fn state_anchor(&self, scope: &DesignParameterScope, state: i64) -> Option<Anchor> {
        let bound = self.index.scope_histories.get(&scope.id);
        let committer = self
            .index
            .records
            .design_parameter_scopes
            .iter()
            .filter(|other| {
                other.id != scope.id
                    && other.history_state_id() == Some(state)
                    && self.index.scope_histories.get(&other.id) == bound
            })
            .map(crate::record_ids::neutral_feature_id)
            .find(|feature| self.features.contains(feature))?;
        Some(Anchor::Pinned(Position::After(Member::Feature(committer))))
    }

    /// The anchor of the historical state that supplies the faces of `group`
    /// when `group` is a bounded-face Extrude start or termination group whose
    /// face state is committed by another feature of this document.
    fn face_state_anchor(
        &self,
        scope: &DesignParameterScope,
        group: &DesignConstructionOperandGroup,
    ) -> Option<Anchor> {
        let role = group.extrude_face_role()?;
        if !matches!(
            role,
            crate::records::topology::extrude_selection::DesignExtrudeFaceRole::Start
                | crate::records::topology::extrude_selection::DesignExtrudeFaceRole::Termination
        ) {
            return None;
        }
        let state = group
            .selected
            .as_ref()
            .map(|selected| selected.state_id)
            .or_else(|| scope.previous_history_state_id())?;
        let anchor = self.state_anchor(scope, state).or_else(|| {
            if role == crate::records::topology::extrude_selection::DesignExtrudeFaceRole::Start {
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
                            == crate::records::recipes::ConstructionRecipeKind::BoundedFace
                    })
                })
        } else {
            group.members().iter().any(|member| {
                let Some(operand) = self.face(scope, member.value) else {
                    return false;
                };
                operand.recipe_kind == crate::records::recipes::ConstructionRecipeKind::BoundedFace
                    && operand.resolved_face_slots.len() == 1
            })
        };
        bounded.then_some(anchor)
    }

    /// The picks of the members of `group`.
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
                        crate::ids::native_stream(&tail.tail_id) == stream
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
                        pick.resolution = Some(PickResolution::Unresolved(UnresolvedPick {
                            reason: unresolved_reason(unresolved.reason),
                            candidates: None,
                        }));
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
                                    && self
                                        .order
                                        .as_ref()
                                        .is_none_or(|order| order.precedes(feature, &holder))
                            })
                            .map(NativeOwner::Feature);
                        named(PickTarget::Native { within }, node.record_index)
                    })
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    /// The picks of the faces that the history binding selects for the Move
    /// Face `feature`, each with the geometry that its input state stores.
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

    fn source_move_faces(&self, scope: &'a DesignParameterScope) -> Option<Vec<Picked>> {
        use crate::history::face_motion::FaceMotion;
        use crate::history_records::states::{histories_of_scope, unique_history_state_pair};
        use crate::records::feature::scope::DesignScopePayload;
        let records = self.index.records;
        let current = scope.history_state_id()?;
        let scope_histories = &self.index.scope_histories;
        let previous = records.previous_state(scope, scope_histories)?;
        if !scope_histories.contains_key(&scope.id) && records.body_slots.is_populated() {
            records
                .body_slots
                .unique_history_state_pair(current, previous)?;
        }
        let (history, state, before) = unique_history_state_pair(
            histories_of_scope(&scope.id, scope_histories, &records.histories),
            current,
            previous,
        )?;
        let motion = match scope.payload() {
            DesignScopePayload::MoveFace(Some(stored)) if stored.preserves_orientation() => {
                super::move_faces::move_face_motion(stored.transform.as_ref())?
            }
            DesignScopePayload::OffsetFaces(Some(stored)) => FaceMotion::Offset {
                distance: cadmpeg_ir::scalar::Length::new(stored.distance.get() * 10.0)?,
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

    /// The selection of the members of `group`. Where the members select more
    /// together than each on its own, the entities that they select resolve it.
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
        let together = Members::new(Self::together(scope, group))
            .ok()
            .filter(|together| !together.as_slice().is_empty());
        let picks = match together {
            None => Picks::Named(seeds),
            Some(together) => Picks::Rule {
                terms: vec![RuleTerm {
                    rule: SelectionRule::Native(cadmpeg_ir::codec_name!("f3d:operand_group")),
                    seeds,
                    propagation: None,
                }],
                excluded: Vec::new(),
                resolved: Some(together),
            },
        };
        let at = self.face_state_anchor(scope, group).unwrap_or(selection.at);
        Some(Selection {
            at,
            picks,
            native: None,
        })
    }

    /// The entities that the members of `group` select together, where they are
    /// more than the entities that its members select each.
    fn together(
        scope: &'a DesignParameterScope,
        group: &DesignConstructionOperandGroup,
    ) -> Vec<Picked> {
        let Some(selected) = group
            .selected
            .as_ref()
            .filter(|selected| selects_together(selected))
        else {
            return Vec::new();
        };
        selected
            .slots
            .iter()
            .map(|slot| {
                let held = Self::input(scope, selected.state_id, selected.entity, *slot)?;
                Some(Picked {
                    witness: Some(held.witness.clone()),
                    ..selections::picked(PickTarget::Native { within: None })
                })
            })
            .collect::<Option<_>>()
            .unwrap_or_default()
    }

    /// Whether the operand of `scope` at `record` is an edge recipe.
    pub(super) fn is_edge(&self, scope: &'a DesignParameterScope, record: u32) -> bool {
        native_stream(&scope.id).is_some_and(|stream| {
            self.index
                .edge_operands
                .contains_key(&(stream, scope.record_index, record))
        })
    }

    /// The edge-recipe operand of `scope` at `record`.
    pub(super) fn edge_operand(
        &self,
        scope: &'a DesignParameterScope,
        record: u32,
    ) -> Option<&'a DesignEdgeOperand> {
        let key = (native_stream(&scope.id)?, scope.record_index, record);
        *self.index.edge_operands.get(&key)?
    }

    /// The groups of the fillet `scope` whose law its owners give, in order.
    pub(super) fn fillet_radius_groups(
        &self,
        scope: &'a DesignParameterScope,
    ) -> &[&'a DesignFilletRadiusGroup] {
        native_stream(&scope.id)
            .and_then(|stream| {
                self.index
                    .fillet_radius_groups
                    .get(&(stream, scope.record_index))
            })
            .map_or(&[], Vec::as_slice)
    }

    /// The record of the scalar owner of `scope` whose parameter is at
    /// `parameter`.
    pub(super) fn parameter_owner(
        &self,
        scope: &'a DesignParameterScope,
        parameter: u32,
    ) -> Option<u32> {
        scope.reference_members().values().copied().find(|record| {
            self.scalar_owner(scope, *record)
                .is_some_and(|owner| owner.parameter_record_index() == parameter)
        })
    }

    /// Whether a definition that the scope spans lists `occurrence`.
    pub(super) fn places_occurrence(&self, occurrence: &OccurrenceId) -> bool {
        self.scope
            .places
            .owners
            .get(occurrence)
            .is_some_and(|owner| self.scope.spanned.contains(*owner))
    }

    /// The path to `occurrence` from `component`, or from the definition of
    /// the scope.
    fn path(
        &self,
        occurrence: &OccurrenceId,
        component: Option<&ProductDefinitionId>,
    ) -> Option<OccurrencePath> {
        self.scope
            .places
            .path(occurrence, component.unwrap_or(self.scope.definition))
    }

    /// The context of a pick in `occurrence` by a feature of `component`, or
    /// of the definition of the scope: in the assembly of that definition
    /// where `component` has no path to `occurrence`.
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
        Some(PickContext::InContext {
            assembly: DefinitionRef {
                definition: definition.clone(),
                configuration: None,
            },
            own: component
                .and_then(|component| places.placement(component, definition).ok().flatten()),
            target: Some(target),
        })
    }

    /// The face of another component that ends the side of the Extrude `scope`
    /// that `group` limits.
    pub(super) fn limit_face(
        scope: &'a DesignParameterScope,
        group: &DesignConstructionOperandGroup,
    ) -> Option<&'a DesignExtrudeLimitFace> {
        scope
            .extrude_limit_faces()
            .iter()
            .find(|limit| limit.group_record_index == group.record_index)
    }

    /// How an Extrude of `component`, or of the definition of the scope,
    /// reaches the component of `limit`. `None` where a stored key names no
    /// single occurrence.
    pub(super) fn limit_reach(
        &self,
        limit: &DesignExtrudeLimitFace,
        component: Option<&ProductDefinitionId>,
    ) -> Option<LimitReach> {
        let Scope {
            definition, places, ..
        } = self.scope;
        let own = places.named(&limit.own.keys, definition)?;
        let target = places.named(&limit.target.keys, definition)?;
        let placement = own
            .placement
            .zip(target.placement)
            .and_then(|(own, target)| own.try_inverse_affine().ok()?.compose(target).ok());
        let home = component.unwrap_or(definition);
        let own_confirmed = own.definition == home;
        let same_place = !own_confirmed || own.path == target.path;
        let context = if target.definition == home && same_place {
            None
        } else {
            let own = if own_confirmed {
                Some(own.path)
            } else if home == definition {
                Some(OccurrencePath(Vec::new()))
            } else {
                places.placement(home, definition).ok().flatten()
            };
            Some(self.context_between(own, target.path))
        };
        Some(LimitReach {
            context,
            placement,
            own_confirmed,
        })
    }

    /// The context of a pick from the component at `own` in the component at
    /// `target`, two paths from the definition of the scope.
    fn context_between(&self, own: Option<OccurrencePath>, target: OccurrencePath) -> PickContext {
        let below = own
            .as_ref()
            .and_then(|own| target.0.strip_prefix(own.0.as_slice()))
            .map(<[_]>::to_vec);
        match below {
            Some(below) => PickContext::Occurrence(OccurrencePath(below)),
            None => PickContext::InContext {
                assembly: DefinitionRef {
                    definition: self.scope.definition.clone(),
                    configuration: None,
                },
                own,
                target: (!target.0.is_empty()).then_some(target),
            },
        }
    }

    /// The sketch that `pick` selects, whole or in part.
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

    /// Whether, by `agree`, the components at the ends of `places` stand to each
    /// other as at the pick, and so do `component` and `source`, the stated
    /// components of the feature and of its operand.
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

    /// Whether, by `agree`, each component that the Extrude and the sketches of
    /// `picks` can lie in stands as one of `stored` holds it, and each of
    /// `stored` holds a sketch of `picks`. `component` is that of the Extrude,
    /// where it states one. A sketch of that component needs no placement, and
    /// where every sketch of `picks` lies in it, `stored` alone decides.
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

    /// How a feature of `component`, or of the definition of the scope,
    /// reaches the component of `places` that holds every sketch of `picks`.
    /// `None` where the components of the design and `places` do not agree.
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

    /// The picks of the tools of the Combine `scope`, a feature of
    /// `component`, or of the definition of the scope.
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
            let inserted = self.scope.inserted?;
            inserted.state((feature, scope), operation, context, &mut picks)
        }));
        picks
    }

    /// The pick of `occurrence` in a feature of `component`, or of the
    /// definition of the scope.
    pub(super) fn component(
        &self,
        occurrence: &OccurrenceId,
        component: Option<&ProductDefinitionId>,
    ) -> Option<Picked> {
        Some(Picked {
            target: PickTarget::Component,
            context: Some(PickContext::Occurrence(self.path(occurrence, component)?)),
            native: None,
            domain: None,
            witness: None,
            resolved: None,
            resolution: None,
        })
    }

    /// The pick of the construction plane or axis whose scope is `plane`.
    pub(super) fn datum(&self, plane: &DesignParameterScope) -> Option<Picked> {
        let feature = crate::record_ids::neutral_feature_id(plane);
        self.features.contains(&feature).then(|| {
            named(
                PickTarget::Datum {
                    feature,
                    part: None,
                },
                plane.record_index,
            )
        })
    }

    /// The pick of the feature whose scope is `feature`.
    pub(super) fn feature(&self, feature: &DesignParameterScope) -> Option<Picked> {
        let id = crate::record_ids::neutral_feature_id(feature);
        self.features
            .contains(&id)
            .then(|| named(PickTarget::FeatureResult(id), feature.record_index))
    }

    /// The sketch entity whose native record is `id`.
    pub(super) fn sketch_entity(&self, id: &str) -> Option<PickTarget> {
        self.sketch_entities.get(id)?.clone()
    }

    /// The planar or spatial sketch curve entity named by
    /// `(sketch_placement_record, curve_identity)` in `scope`'s stream, when
    /// unique and its owning sketch strictly precedes `holder`.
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
        if let (Some(order), Some(sketch_scope_index)) =
            (self.order.as_ref(), placement.scope_record_index)
        {
            let sketch_scope = self.scope(scope, sketch_scope_index)?;
            let sketch_feature = crate::record_ids::neutral_feature_id(sketch_scope);
            if !order.precedes(&sketch_feature, holder) {
                return None;
            }
        }
        let [curve] = self
            .index
            .curves
            .get(&(stream, owner, curve_identity))?
            .as_slice()
        else {
            return None;
        };
        self.sketch_entity(&curve.id)
    }

    /// The start and the end, in model space, of the planar sketch line that
    /// `target` names.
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
        let (x, y) = (Vector3::from(frame.x_axis), Vector3::from(frame.y_axis));
        Some([start, end].map(|point| {
            let point = point.get();
            frame
                .origin
                .get()
                .translated(x, point.u)
                .translated(y, point.v)
        }))
    }

    /// The one unit normal of the stored planes of the spatial sketches that
    /// hold the curves `picks`.
    pub(super) fn spatial_curves_normal(&self, picks: &[Picked]) -> Option<UnitVector3> {
        let mut normals = picks.iter().map(|pick| self.spatial_curve_normal(pick));
        let normal = normals.next()??;
        normals.all(|other| other == Some(normal)).then_some(normal)
    }

    /// The sketch curve whose own record is `identity`, when its owning sketch
    /// strictly precedes `holder`.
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

    /// The unit normal of the stored plane of the spatial sketch that holds the
    /// curve `pick`.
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

    /// The free and derived planar curves of the sketch entities `ids`, in
    /// order, or `None` when an entity is absent or is another kind of entity.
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

    /// Whether the entities `ids` are planar entities of one sketch.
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
        if let Some(Some(selection)) =
            self.index
                .profile_curves
                .get(&(stream, scope.record_index, record))
        {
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
                                if self
                                    .order
                                    .as_ref()
                                    .is_some_and(|order| !order.precedes(&target, &holder))
                                {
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

    /// The sketch curve with the identities `primary` and `secondary` in the
    /// sketch with the identity `sketch`, or an unnamed part of that sketch.
    fn owned_curve(
        &self,
        stream: &'a str,
        sketch: u64,
        primary: u64,
        secondary: Option<u64>,
    ) -> Option<PickTarget> {
        let owner = u32::try_from(sketch).ok()?;
        let mut curves = self
            .index
            .curves
            .get(&(stream, owner, primary))
            .into_iter()
            .flatten()
            .filter(|curve| secondary.is_none_or(|identity| curve.secondary_id == identity));
        match (curves.next(), curves.next()) {
            (Some(curve), None) => self.sketch_entity(&curve.id),
            _ => None,
        }
        .or_else(|| self.within(stream, sketch))
    }

    /// The axis that a planar sketch curve gives: a line from its start to its
    /// end, a circle or an arc through its centre along the normal of its sketch.
    fn curve_axis(&self, target: &PickTarget) -> Option<AxisValue> {
        let PickTarget::SketchEntity(id) = target else {
            return None;
        };
        let curves = self.planar_curves(&[id])?;
        let [curve] = curves.as_slice() else {
            return None;
        };
        let entity = self
            .planar_entities
            .iter()
            .find(|entity| entity.id == *id)?;
        let frame = self.sketch_planes.get(&entity.sketch)?.as_ref()?;
        let origin = frame.origin.get();
        let (x, y) = (frame.x_axis.as_raw(), frame.y_axis.as_raw());
        let place = |point: cadmpeg_ir::math::Point2| {
            FinitePoint3::new(cadmpeg_ir::math::Point3::new(
                origin.x + point.u * x.x + point.v * y.x,
                origin.y + point.u * x.y + point.v * y.y,
                origin.z + point.u * x.z + point.v * y.z,
            ))
        };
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

    /// The origin axis, the work axis or the sketch curve that gives a circular
    /// pattern its axis, and the own line of a work axis or a sketch curve
    /// where it reads. The scope of a work axis is the record after its
    /// identity.
    pub(super) fn axis_entity(
        &self,
        scope: &'a DesignParameterScope,
        entity: &crate::records::feature::patterns::DesignPatternAxisEntity,
    ) -> Option<(PickTarget, Option<AxisValue>)> {
        let identity = entity.identity.value;
        if let Some(curve) = entity.curve {
            let target = self.owned_curve(
                native_stream(&scope.id)?,
                identity,
                curve.value,
                entity.curve_secondary.map(|secondary| secondary.value),
            )?;
            let line = self.curve_axis(&target);
            return Some((target, line));
        }
        if let Some(axis) = self.origin_axis(scope, identity) {
            return Some((principal(OriginEntity::Axis(axis)), None));
        }
        let record = u32::try_from(identity).ok()?.checked_add(1)?;
        let axis = self
            .scope(scope, record)
            .filter(|axis| axis.kind() == DesignFeatureKind::WorkAxis)?;
        let line = crate::design::datum::axis::solved_line(axis);
        self.datum(axis).map(|pick| (pick.target, line))
    }

    /// The work plane whose entity `selection` names alone.
    pub(super) fn work_plane_for_identity(
        &self,
        scope: &'a DesignParameterScope,
        primary_identity: u64,
    ) -> Option<&'a DesignParameterScope> {
        let record = u32::try_from(primary_identity).ok()?.checked_add(1)?;
        self.scope(scope, record)
            .filter(|plane| plane.kind() == DesignFeatureKind::WorkPlane)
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
        let record = u32::try_from(selection.primary_identity)
            .ok()?
            .checked_add(1)?;
        self.scope(scope, record)
            .filter(|point| point.kind() == DesignFeatureKind::WorkPoint)
    }

    /// World position of a resolved terminal point pick (sketch point, spatial
    /// sketch point, work point, or witnessed pick).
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
                let curve = match &entity.definition {
                    EntityDefinition::Free(curve) => Some(curve),
                    EntityDefinition::Defined { solved, .. } => solved.as_ref(),
                }?;
                let PlanarCurve::Point(pt2) = curve else {
                    return None;
                };
                let frame = self.sketch_planes.get(&entity.sketch)?.as_ref()?;
                FinitePoint3::new(frame.model_point(pt2.get()))
            }
            PickTarget::SpatialSketchEntity(entity_id) => {
                let entity = self.spatial_entities_by_id.get(entity_id)?;
                let curve = match &entity.definition {
                    EntityDefinition::Free(curve) => Some(curve),
                    EntityDefinition::Defined { solved, .. } => solved.as_ref(),
                }?;
                let SpatialCurve::Point(pt3) = curve else {
                    return None;
                };
                Some(*pt3)
            }
            PickTarget::Datum { feature, .. } => self.index.work_points.get(feature).copied(),
            _ => pick.witness.as_ref().and_then(|witness| witness.point),
        }
    }

    /// The unit direction of the line that `pick` names: of an origin axis, of
    /// a sketch line from its start to its end, or from the start to the end of
    /// a body edge, which is the direction of the edge where it is straight.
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
                let curve = match &entity.definition {
                    EntityDefinition::Free(curve) => Some(curve),
                    EntityDefinition::Defined { solved, .. } => solved.as_ref(),
                }?;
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

    /// The origin entity whose entity identity is `identity` in the stream of
    /// `scope`, either from the sole origin of a single-component stream or
    /// from the origin uniquely paired with `scope`'s own component in a
    /// multi-component stream.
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

    /// Whether the operand of `scope` at `record` selects an origin plane that
    /// is not found as an origin of `scope`'s own component, so its frame can
    /// differ from the frame of that component.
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
        matches!(
            classify_origin_entity(self.index.design_types, stream, identity),
            OriginClassification::Origin(OriginEntity::Plane(_))
        ) && self.origin_entity(scope, identity).is_none()
    }

    /// The origin entity of the stream's root component (smallest
    /// `component_record_index` in `design_component_naming_spaces`) whose
    /// entity identity is `identity` in a multi-component stream.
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

    /// The context of a pick in the component `home` by a feature of
    /// `component`, or of the definition of the scope. `None` where the two are
    /// one component. It names no occurrence where the document does not place
    /// `home` exactly once.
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
        let whole = |definition: &ProductDefinitionId| DefinitionRef {
            definition: definition.clone(),
            configuration: None,
        };
        let Ok(target) = places.placement(home, definition) else {
            return Some(PickContext::Definition(whole(home)));
        };
        if let Ok(Some(below)) = places.placement(home, own) {
            return Some(PickContext::Occurrence(below));
        }
        Some(PickContext::InContext {
            assembly: whole(definition),
            own: places.placement(own, definition).ok().flatten(),
            target,
        })
    }

    /// The definition of the component `uuid` in the document of `stream`. The
    /// definition of the scope stands for the root component of the root
    /// document where no definition has its UUID.
    fn component_definition(&self, stream: &str, uuid: &str) -> Option<&'a ProductDefinitionId> {
        let Scope {
            definition,
            spanned,
            ..
        } = self.scope;
        let member = crate::ids::member_key(stream);
        let mut named = spanned.iter().filter(|held| {
            crate::ids::member_key(held.as_str()) == member
                && definition_component_uuid(held).as_deref() == Some(uuid)
        });
        match (named.next(), named.next()) {
            (Some(held), None) => Some(held),
            (Some(_), Some(_)) => None,
            (None, _) => {
                let root = self.index.root_component_uuids.get(stream);
                (member.is_none() && root.is_some_and(|root| root == uuid)).then_some(definition)
            }
        }
    }

    /// The context of a pick of the datum of `plane` by a feature of
    /// `component`, or of the definition of the scope. `None` where they belong
    /// to one component, or where the component of `plane` is not known.
    pub(super) fn datum_context(
        &self,
        plane: &DesignParameterScope,
        component: Option<&ProductDefinitionId>,
    ) -> Option<PickContext> {
        let stream = native_stream(&plane.id)?;
        let home = match plane.product_owner.as_ref()? {
            DesignScopeOwner::Component(_) => {
                self.component_definition(stream, &scope_component_uuid(plane)?)?
            }
            DesignScopeOwner::Document => crate::ids::member_key(stream)
                .is_none()
                .then_some(self.scope.definition)?,
        };
        self.component_context(home, component)
    }

    /// The pick of the origin plane that the operand of `scope`, a feature of
    /// `component` or of the definition of the scope, selects at `record`,
    /// where the plane belongs to the origin of another component.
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

    /// The entity `identity` of the origin of another component in the stream of
    /// `scope`, with the context of its pick by a feature of `component` or of
    /// the definition of the scope.
    pub(super) fn origin_elsewhere(
        &self,
        scope: &DesignParameterScope,
        identity: u64,
        component: Option<&ProductDefinitionId>,
    ) -> Option<(OriginEntity, PickContext)> {
        let stream = native_stream(&scope.id)?;
        let (uuid, entity) = self
            .index
            .component_origins
            .get(stream)?
            .iter()
            .find_map(|(uuid, entities)| Some((uuid, *entities.get(&identity)?)))?;
        let home = self.component_definition(stream, uuid)?;
        Some((entity, self.component_context(home, component)?))
    }

    /// The axis number, `0` for X, `1` for Y, and `2` for Z, of the origin
    /// axis whose entity identity is `identity` in the stream of `scope`.
    pub(super) fn origin_axis(&self, scope: &DesignParameterScope, identity: u64) -> Option<usize> {
        match self.origin_entity(scope, identity)? {
            OriginEntity::Axis(axis) => Some(axis),
            OriginEntity::Plane(_) => None,
        }
    }

    /// The pick of the plane that the direct selection `selection` of `scope`
    /// names, where the selection stores no secondary identity: the origin
    /// plane of the one origin of the stream whose identity is its primary
    /// identity, or else the scope at the record after its primary identity,
    /// where the type table lists that identity as a construction plane and
    /// as no origin entity.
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
        if classify_origin_entity(self.index.design_types, stream, identity)
            != OriginClassification::NotOrigin
            || !is_construction_plane_entity(self.index.design_types, stream, identity)
        {
            return None;
        }
        let record = u32::try_from(identity).ok()?.checked_add(1)?;
        let plane = self
            .scope(scope, record)
            .filter(|plane| plane.kind() == DesignFeatureKind::WorkPlane)?;
        self.datum(plane)
    }

    /// The pick of the selector at `record` of a direction whose solved vector
    /// is `vector`, in the frame of the component that owns `scope`, and
    /// whether the vector points against the picked entity. `selection` is the
    /// one persistent identity of the selector: an origin entity, a Work Plane,
    /// or a Work Axis of that component. Another selector is a pick of its
    /// record.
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

    /// Whether the stream of `scope` has one component, whose origin is read.
    pub(super) fn has_sole_origin(&self, scope: &DesignParameterScope) -> bool {
        native_stream(&scope.id)
            .and_then(|stream| self.index.origins.get(stream))
            .is_some_and(|origin| !origin.is_empty())
    }

    /// The origin entity, Work Plane, or Work Axis whose persistent identity is
    /// `identity`, and its direction: that of the axis or the normal of the
    /// plane. The entity belongs to the component that owns `scope`, so both
    /// have one frame.
    fn directed_entity(
        &self,
        scope: &'a DesignParameterScope,
        identity: u64,
    ) -> Option<(PickTarget, UnitVector3)> {
        if let Some(entity) = self.origin_entity(scope, identity) {
            let axis = match entity {
                OriginEntity::Axis(axis) => axis,
                // The XY, XZ, and YZ planes have the Z, Y, and X axes as normals.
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
        let types = self.index.design_types;
        if classify_origin_entity(types, stream, identity) != OriginClassification::NotOrigin {
            return None;
        }
        let datum = self.scope(scope, u32::try_from(identity).ok()?.checked_add(1)?)?;
        let has_scope_owner =
            scope.product_owner.is_some() && scope.product_owner == datum.product_owner;
        if !has_scope_owner && !self.has_sole_origin(scope) {
            return None;
        }
        let along = match datum.kind() {
            DesignFeatureKind::WorkPlane
                if is_construction_plane_entity(types, stream, identity) =>
            {
                super::datum::work_plane(datum, &self.tolerances)?.normal
            }
            DesignFeatureKind::WorkAxis if is_construction_axis_entity(types, stream, identity) => {
                crate::design::datum::axis::direction(datum)?
            }
            _ => return None,
        };
        Some((self.datum(datum)?.target, along))
    }

    /// The `WorkAxis` scope whose axis entity `identity` is: the scope at the
    /// record after it, where the type table lists `identity` as an axis and as
    /// no origin entity.
    pub(super) fn work_axis(
        &self,
        scope: &'a DesignParameterScope,
        identity: u64,
    ) -> Option<&'a DesignParameterScope> {
        let stream = native_stream(&scope.id)?;
        if classify_origin_entity(self.index.design_types, stream, identity)
            != OriginClassification::NotOrigin
            || !is_construction_axis_entity(self.index.design_types, stream, identity)
        {
            return None;
        }
        let record = u32::try_from(identity).ok()?.checked_add(1)?;
        self.scope(scope, record)
            .filter(|axis| axis.kind() == DesignFeatureKind::WorkAxis)
    }

    /// The sketch id, feature id, and resolved frame of the planar sketch
    /// whose scope record in `scope`'s stream is `sketch_scope_record`.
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

    /// The plane of the Sketch that the primary identity of `selection` names,
    /// where the selection has no secondary identity and the Sketch is a
    /// planar Sketch of the design.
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

    /// The registered origin plane that the support selection of a coil names,
    /// with its plane in the frame of the component.
    pub(super) fn coil_support(
        &self,
        scope: &'a DesignParameterScope,
        placement: &crate::records::feature::coil::DesignCoilPlacement,
    ) -> Option<(Picked, PlaneValue)> {
        use crate::records::feature::coil::DesignCoilSelection;
        let DesignCoilSelection::Persistent {
            primary_identity,
            secondary: None,
            ..
        } = &placement.selection
        else {
            return None;
        };
        let origins = self.index.origins.get(native_stream(&scope.id)?)?;
        if origins.len() != 6 {
            return None;
        }
        let entity @ OriginEntity::Plane(ordinal) = *origins.get(primary_identity)? else {
            return None;
        };
        Some((
            origin_pick(placement.selection_record_index, entity),
            principal_plane(ordinal)?,
        ))
    }

    /// The work plane that the operand at `record` names.
    pub(super) fn named_work_plane(
        &self,
        scope: &'a DesignParameterScope,
        record: u32,
    ) -> Option<&'a DesignParameterScope> {
        self.entity(scope, record)
            .filter(|selection| selection.secondary().is_none())
            .and_then(|selection| self.work_plane(scope, selection))
    }

    /// The plane that the operand at `record` names: a work plane, or an
    /// origin plane in the frame of its component.
    pub(super) fn plane(&self, scope: &'a DesignParameterScope, record: u32) -> Option<PlaneValue> {
        let selection = self
            .entity(scope, record)
            .filter(|selection| selection.secondary().is_none())?;
        if let Some(plane) = self.work_plane(scope, selection) {
            return super::datum::work_plane(plane, &self.tolerances);
        }
        let OriginEntity::Plane(ordinal) = self.origin_entity(scope, selection.primary_identity)?
        else {
            return None;
        };
        principal_plane(ordinal)
    }

    /// The scalar owner of `scope` at `ordinal` of its local order.
    pub(super) fn local_owner(
        &self,
        scope: &'a DesignParameterScope,
        ordinal: u32,
    ) -> Option<&'a DesignParameterOwner> {
        scope.reference_members().values().find_map(|record| {
            self.scalar_owner(scope, *record)
                .filter(|owner| owner.local_ordinal() == ordinal)
        })
    }

    /// A pick of an unnamed part of the sketch whose entity id ends in
    /// `suffix`.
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

    /// The geometry of the entity that the operand at `record` resolves to in
    /// the state before the feature.
    fn witness(&self, scope: &'a DesignParameterScope, record: u32) -> Option<Witness> {
        if self.names_face(scope, record) {
            return self.face_witness(scope, record);
        }
        let key = (native_stream(&scope.id)?, scope.record_index, record);
        let (recipe, slot) = (*self.index.edges.get(&key)?)?;
        let state = recipe.or(scope.previous_history_state_id())?;
        Self::input(scope, state, DesignGroupEntity::Edge, slot).map(|edge| edge.witness.clone())
    }

    /// Whether the operand at `record` resolves to one face.
    fn names_face(&self, scope: &'a DesignParameterScope, record: u32) -> bool {
        self.face(scope, record)
            .is_some_and(|operand| operand.resolved_face_slots.len() == 1)
            || self.hole_start_face(scope, record).is_some()
            || native_stream(&scope.id).is_some_and(|stream| {
                let key = (stream, scope.record_index, record);
                matches!(self.index.group_faces.get(&key), Some(Some(_)))
            })
    }

    /// The geometry of the face that the operand at `record` resolves to in
    /// the state before the feature.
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
        let key = (native_stream(&scope.id)?, scope.record_index, record);
        let (state, slot) = (*self.index.group_faces.get(&key)?)?;
        input(state, slot)
    }

    /// Whether the records show without an assumption that `group` selects one
    /// edge of the state before the feature, and that edge is plain
    /// ([`DesignInputEntity::plain_edge`]).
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

    /// The face slot that the face selection of the Hole `scope` at `record`
    /// names in the state before the Hole, with whether the decoder assumes it.
    pub(super) fn hole_start_face(
        &self,
        scope: &DesignParameterScope,
        record: u32,
    ) -> Option<(i64, bool)> {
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
        let (selected, placed) =
            crate::history::input_states::direct_hole_start_face(scope, self.index.face_operands)?;
        (selected == record).then_some((placed.slot, !placed.drilled))
    }

    /// The plane of the one plane face that `group` selects in the state before
    /// the feature, whose normal points out of the body. A limit face of another
    /// component is moved into the component of the Extrude.
    pub(super) fn face_plane(
        &self,
        scope: &'a DesignParameterScope,
        group: &DesignConstructionOperandGroup,
    ) -> Option<PlaneValue> {
        if let Some(limit) = Self::limit_face(scope, group) {
            self.limit_reach(limit, None)?;
            let placement = limit.target.placement_in(&limit.own)?;
            let plane = plane_outward(&limit.face)?;
            return Some(PlaneValue {
                origin: placement.apply_point(plane.origin.get())?,
                normal: placement.apply_unit_normal(plane.normal)?,
                x_axis: placement.apply_unit_normal(plane.x_axis)?,
            });
        }
        let [member] = group.members() else {
            return None;
        };
        let [slot] = self.face(scope, member.value)?.resolved_face_slots[..] else {
            return None;
        };
        let state = scope.previous_history_state_id()?;
        plane_outward(Self::input(scope, state, DesignGroupEntity::Face, slot)?)
    }

    /// The geometry of the entity `slot` of `state`.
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

    /// What the resolvers show that `scope` selects. A text selection picks its
    /// text alone, so no other part of the Sketch replaces it.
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

    /// The profile of an extrusion or a revolution that its records and the
    /// states of the design show together. A part of a sketch has an exactness
    /// of its own.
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

    /// The profile of an extrusion or a revolution that its records store.
    pub(super) fn stored_profile(
        &self,
        scope: &'a DesignParameterScope,
    ) -> Option<OrderedSelection> {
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

    /// The group of the edges that a sheet sweeps in place of a profile.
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
            None => selections::picked(target),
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
                    let pick = || selections::picked(PickTarget::SketchEntity(id.clone()));
                    self.entity_ids.contains(id).then(pick)
                })
                .collect::<Option<_>>()?,
            DesignSelectedProfile::SpatialEntities(entities) => entities
                .iter()
                .map(|id| {
                    let pick = || selections::picked(PickTarget::SpatialSketchEntity(id.clone()));
                    self.spatial_entity_ids.contains(id).then(pick)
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

    /// A pick of each region of `selected`.
    fn selected_regions(&self, selected: &DesignSelectedRegions) -> Option<Vec<Picked>> {
        let DesignSelectedRegions { sketch, regions } = selected;
        regions
            .iter()
            .map(|region| {
                let mut uses = region.outer.iter().chain(region.holes.iter().flatten());
                (self.sketches.contains(sketch)
                    && uses.all(|usage| self.entity_ids.contains(&usage.entity)))
                .then(|| {
                    selections::picked(PickTarget::SketchRegion {
                        sketch: sketch.clone(),
                        region: region.clone(),
                    })
                })
            })
            .collect()
    }

    /// How the component of the profile sketch of `scope` lies in the component
    /// that `scope` works in.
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
        // The matrix relates the components that the two auxiliary records name.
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

    /// The unit normal of the profile sketch of `scope` in the frame of the
    /// bodies that `scope` works on. A placement that is not read is taken not to
    /// turn the normal.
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

    /// A point and the unit normal of the plane of the profile sketch.
    pub(super) fn profile_plane(
        &self,
        scope: &'a DesignParameterScope,
    ) -> Option<(Point3, Vector3)> {
        let placement = self.profile_placement(scope)?;
        let normal = *placement.normal()?.as_raw();
        Some((placement_origin(placement, false), normal))
    }

    /// The frame of the sketch that holds the profile of `scope`, and its
    /// curves that are not construction curves, which bound no profile. `None`
    /// where a curve has no solved form.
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

    /// Whether the component of the profile sketch, or of `scope` where no sketch
    /// holds the profile, owns the scope `plane`. A sketch without a known scope
    /// has the component of `scope` only in a document of one component.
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

    /// Whether the sketch that holds the profile of `scope` is known to belong
    /// to the component of `scope`: both name the same owner, or an owner is
    /// not stated in a document of one component.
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

    /// Whether the document of `scope` has one component.
    fn has_one_component(&self, scope: &DesignParameterScope) -> bool {
        let stream = native_stream(&scope.id);
        let mut components = self
            .index
            .records
            .design_component_naming_spaces
            .iter()
            .filter(|space| native_stream(&space.id) == stream)
            .map(|space| space.component_record_index);
        let first = components.next();
        self.scope.spanned.len() == 1 && components.all(|component| Some(component) == first)
    }

    fn profile_placement(
        &self,
        scope: &'a DesignParameterScope,
    ) -> Option<&'a DesignSketchPlacement> {
        let profile = scope.extrude_profile().or_else(|| {
            self.group(scope, DesignOperandRole::PROFILE)?
                .sketch_profile
                .as_ref()
        })?;
        let key = (native_stream(&scope.id)?, profile.entity_id.suffix());
        *self.index.sketch_placements.get(&key)?
    }

    /// The unit normal of the sketch whose entity container is `sketch` in the
    /// stream of `scope`.
    pub(super) fn sketch_normal(
        &self,
        scope: &'a DesignParameterScope,
        sketch: u64,
    ) -> Option<Vector3> {
        let key = (native_stream(&scope.id)?, sketch);
        let rows = (*self.index.sketch_placements.get(&key)?)?.transform();
        Vector3::new(rows[0][2], rows[1][2], rows[2][2]).unit()
    }

    /// The profile that `group` selects: the sketch or its regions, where the
    /// member is a sketch profile, else a pick per member.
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

    /// The sketch-profile operands that `scope` and its groups hold, and those
    /// of its source pairs.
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

    /// Whether `scope` holds curve selections, or a sketch-profile operand with
    /// an unread selection record.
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

    /// The planar Sketch that `profile` of `stream` selects in.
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

    /// The Sketch text that the text selection of `profile` names, or why the
    /// Sketch states no such entity. `None` for another selection.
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

    /// A native pick of the Extrude operand `profile`, where it selects a part
    /// of a spatial sketch.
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
            return selections::selection(vec![named(target, profile.record_index)]).ok();
        }
        if profile.region_selection.is_none() {
            let whole = PickTarget::Sketch(sketch.clone());
            return selections::selection(vec![named(whole, profile.record_index)]).ok();
        }
        let picks = scope
            .profile_regions
            .iter()
            .find(|held| held.record_index == profile.record_index)
            .and_then(|held| self.selected_regions(&held.selected))
            .unwrap_or_else(|| {
                let part = PickTarget::Native {
                    within: Some(within.clone()),
                };
                vec![named(part, profile.record_index)]
            });
        selections::selection(picks).ok()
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

/// The plane of a face with a plane surface, whose normal points out of the body.
fn plane_outward(face: &DesignInputEntity) -> Option<PlaneValue> {
    let Some(InlineSurface::Plane(plane)) = &face.witness.surface else {
        return None;
    };
    let normal = *plane.frame().axis();
    Some(PlaneValue {
        origin: plane.origin(),
        normal: if face.reversed {
            normal.negated()
        } else {
            normal
        },
        x_axis: *plane.frame().reference(),
    })
}

/// A pick of `target`, named by the index of its operand record.
/// Whether the members of a group select more together than each on its own.
pub(super) fn selects_together(selected: &DesignGroupSelection) -> bool {
    let own = selected.member_slots.iter().copied();
    let together = selected.slots.iter().copied().map(Some);
    !selected.slots.is_empty() && own.collect::<BTreeSet<_>>() != together.collect()
}

/// The lowercased component UUID of `scope`'s owning component, if it names one.
fn scope_component_uuid(scope: &DesignParameterScope) -> Option<String> {
    let DesignScopeOwner::Component(id) = scope.product_owner.as_ref()? else {
        return None;
    };
    definition_component_uuid(id)
}

/// The naming-space UUID of the component that `id` stands for.
fn definition_component_uuid(id: &ProductDefinitionId) -> Option<String> {
    let trimmed = id
        .as_str()
        .strip_suffix("/stored-frame")
        .unwrap_or(id.as_str());
    let (prefix, uuid) = trimmed.rsplit_once("model:component#")?;
    let valid_prefix = prefix.is_empty() || prefix.ends_with([':', '@', '/']);
    (valid_prefix && !uuid.is_empty() && !uuid.contains('/')).then(|| uuid.to_ascii_lowercase())
}

/// The principal entity of the origin `entity`.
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

/// The origin plane at `ordinal` of its component, in the frame of the component.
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

/// The pick of the operand at `record`, which names the origin `entity`.
pub(super) fn origin_pick(record: u32, entity: OriginEntity) -> Picked {
    named(principal(entity), record)
}

pub(super) fn named(target: PickTarget, record: impl Into<i64>) -> Picked {
    Picked {
        native: Some(NativeName {
            codec: cadmpeg_ir::codec_id!("f3d"),
            value: NativeNameValue::Integers(vec![record.into()]),
        }),
        ..selections::picked(target)
    }
}

/// The selection of the entity that the design stream names by one integer, a
/// record index or a persistent identity.
pub(super) fn record<O: MemberOrder>(name: impl Into<i64>) -> Selection<O> {
    let pick = named(PickTarget::Native { within: None }, name);
    selections::selection(vec![pick]).unwrap_or_else(|_| selections::unread())
}

/// Whether the records of `scope` name whole bodies by whole-body reference
/// tails: the body group of a `RemoveBody`, and the seed group of a Mirror or a
/// body pattern.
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
    use crate::records::feature::scope::{DesignExtrudeScope, DesignScopePayload};
    use crate::records::topology::construction::DesignConstructionOperandRole;
    use crate::records::topology::extrude_selection::{
        DesignExtrudeFaceEncoding, DesignExtrudeFaceRole,
    };
    use cadmpeg_ir::design::container::Rollback;
    use cadmpeg_ir::design::selection::Picks;

    /// An Extrude whose preceding history state holds the face in slot 7.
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

    /// Calls `run` with a root-definition scope of `document` whose features are `ids`.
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
            (
                &document.ir.geometry.bodies,
                &document.ir.geometry.subds,
                &document.ir.geometry.procedural_surfaces,
            ),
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
        use cadmpeg_ir::units::FinitePoint2;

        let sketch = SketchId::mint("f3d:model:sketch#1").unwrap();
        let line = SketchEntityId::mint("f3d:model:sketch-entity#1").unwrap();
        let mut document = Document::new([scope(DesignFeatureKind::Revolve)]);
        document.sketches.records = vec![Sketch {
            id: sketch.clone(),
            owner: FeatureId::mint("f3d:model:feature#sketch").unwrap(),
            name: None,
            plane: SketchPlane::Placed(Box::new(Construction::new(
                Vec::new(),
                Some(FrameValue {
                    origin: FinitePoint3::ZERO,
                    x_axis: UnitVector3::Y_AXIS,
                    y_axis: UnitVector3::Z_AXIS,
                    z_axis: UnitVector3::X_AXIS,
                }),
            ))),
            origin: None,
            solve: SketchSolve {
                state: None,
                status: EvaluationStatus::Current,
            },
            loops: Vec::new(),
            native_options: BTreeMap::default(),
            source_settings: BTreeMap::default(),
            native_ref: None,
        }];
        document.sketches.entities = vec![SketchEntity {
            id: line.clone(),
            sketch,
            definition: EntityDefinition::Free(PlanarCurve::Line {
                start: FinitePoint2::new(Point2::new(3.0, 5.0)).unwrap(),
                end: FinitePoint2::new(Point2::new(3.0, 1.0)).unwrap(),
            }),
            roles: Vec::new(),
            construction: None,
            centerline: None,
            native: None,
            native_options: BTreeMap::default(),
            source_settings: BTreeMap::default(),
            native_ref: None,
        }];
        with_read(&document, &BTreeSet::new(), |read| {
            let pick = named(PickTarget::SketchEntity(line.clone()), 1);
            assert_eq!(
                read.line_direction(&pick),
                Some(Vector3::new(0.0, 0.0, -1.0))
            );
        });
    }

    #[test]
    fn a_remove_body_tail_pick_omits_within_when_creator_does_not_precede_it() {
        use crate::design::decode::body_reference_tails::TailBodyNodes;
        use crate::design_v11::body::tests::{group, scope_at, Document, STREAM};
        use crate::records::feature::combine::DesignCombineBodyNode;
        use crate::records::feature::scope::DesignFeatureKind;
        use crate::records::topology::extrude_selection::DesignOperandRole;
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
            (
                &document.ir.geometry.bodies,
                &document.ir.geometry.subds,
                &document.ir.geometry.procedural_surfaces,
            ),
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
        // Consumer before creator: omit `within`.
        assert_eq!(
            pick_within(vec![
                Member::Feature(consumer_id.clone()),
                Member::Feature(creator_id.clone()),
            ]),
            PickTarget::Native { within: None }
        );
        // Creator before consumer: keep `within`.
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
        // `c` sits at or after `child`'s rollback position.
        assert!(!order.precedes(&c, &d));
        // Siblings inside an unordered container do not precede each other.
        assert!(!order.precedes(&u1, &u2));
        // Features in an earlier ordered container precede members of a later unordered one.
        assert!(order.precedes(&a, &u1));
        assert!(order.precedes(&u1, &d));
    }

    #[test]
    fn feature_order_is_strict_across_nested_and_unordered_containers() {
        use cadmpeg_ir::design::container::{OrderedKind, UnorderedKind};
        use cadmpeg_ir::design::ids::ContainerId;

        let fid = |name: &str| FeatureId::mint(format!("f3d:model:feature#{name}")).unwrap();
        let cid = |name: &str| ContainerId::mint(format!("f3d:model:container#{name}")).unwrap();

        let f_early = fid("early");
        let f_nested_a = fid("nested_a");
        let f_nested_b = fid("nested_b");
        let f_late = fid("late");
        let f_unordered = fid("unordered");

        let containers = vec![
            Container::Ordered {
                id: cid("root"),
                name: None,
                kind: OrderedKind::Timeline,
                members: vec![
                    Member::Feature(f_early.clone()),
                    Member::Container(cid("sub")),
                    Member::Feature(f_late.clone()),
                ],
                folders: Vec::new(),
                rollback: None,
                placement: None,
            },
            Container::Ordered {
                id: cid("sub"),
                name: None,
                kind: OrderedKind::Timeline,
                members: vec![
                    Member::Feature(f_nested_a.clone()),
                    Member::Feature(f_nested_b.clone()),
                ],
                folders: Vec::new(),
                rollback: None,
                placement: None,
            },
            Container::Unordered {
                id: cid("group"),
                name: None,
                kind: UnorderedKind::Group,
                members: [Member::Feature(f_unordered.clone())].into_iter().collect(),
            },
        ];
        let order = FeatureOrder::new(&containers);
        let before = |target, holder| order.before(target, holder) == Some(true);
        assert!(before(&f_early, &f_nested_a));
        assert!(before(&f_nested_a, &f_nested_b));
        assert!(before(&f_nested_b, &f_late));
        assert!(!before(&f_early, &f_early));
        assert!(!before(&f_late, &f_early));
        assert!(!before(&f_nested_b, &f_nested_a));
        assert!(!before(&f_unordered, &f_late));
        assert!(!before(&f_early, &f_unordered));
    }
}
