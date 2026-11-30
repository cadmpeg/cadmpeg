// SPDX-License-Identifier: Apache-2.0
//! The operands that a Fusion scope stores, as selections of the design layer
//! (§5.6). A selection names one pick per operand record: the pick's name is
//! the record's index in its Design stream, its target is the design record
//! that the operand names, and its witness is the geometry of the entity that
//! the operand resolves to in the state before the feature.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_ir::assets::Asset;
use cadmpeg_ir::design::construction::PlaneValue;
use cadmpeg_ir::design::ids::SheetMetalRuleId;
use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
use cadmpeg_ir::design::options::BodyForm;
use cadmpeg_ir::design::selection::{
    MemberOrder, Members, NativeOwner, OrderedSelection, PickContext, PickTarget, Picked, Picks,
    PrincipalEntity, RuleTerm, Selection, SelectionRule, Witness,
};
use cadmpeg_ir::document::Model;
use cadmpeg_ir::features::evaluation::{
    FeatureInputTopology, HistoricalFaceGeometry, HistoricalFaceSurface,
};
use cadmpeg_ir::features::geometry::FinitePoint3;
use cadmpeg_ir::features::FeatureId;
use cadmpeg_ir::ids::{
    BodyId, FeatureInputTopologyId, IdentityKey, OccurrenceId, ProductDefinitionId, SubdId,
};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::sketches::{SketchEntityId, SketchId, SpatialSketchId};
use cadmpeg_ir::subd::SubdSurface;
use cadmpeg_ir::topology::{Body, BodyKind};
use cadmpeg_ir::units::UnitVector3;
use cadmpeg_ir::CadIr;

use super::joint::Places;
use super::records::Records;
use super::{selections, sketch};
use crate::design::decode::meta::{sole_origin, OriginEntity};
use crate::design::swept_selections;
use crate::ids::native_stream;
use crate::records::canvas::DesignCanvasImage;
use crate::records::decal::DesignDecalImage;
use crate::records::feature::derived_base::{derived_base_groups, derived_base_owner};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::feature::surface_ops::DesignSurfaceTrimOperation;
use crate::records::feature::swept_selection::DesignSelectedProfile;
use crate::records::feature::thread::DesignThreadConstruction;
use crate::records::mesh::DesignMeshBody;
use crate::records::parameters::DesignParameterOwner;
use crate::records::placement_construction::DesignPlacementConstruction;
use crate::records::sheet_metal_settings::DesignSheetMetalSettings;
use crate::records::sketch_geometry::{SketchCurveIdentity, SketchPoint};
use crate::records::sketch_placement::DesignSketchPlacement;
use crate::records::topology::construction::{DesignConstructionOperandGroup, DesignGroupEntity};
use crate::records::topology::entity_selection::{
    DesignEntitySelectionOperand, DesignProfileCurveSelection,
};
use crate::records::topology::extrude_selection::DesignOperandRole;
use crate::records::topology::face::{DesignFaceOperand, DesignFaceSourceGroup};
use crate::records::topology::fillet::DesignFilletRadiusGroup;
use crate::records::topology::sketch_profile::DesignSketchProfileOperand;

/// The stream, the record index of the scope, and the record index of an
/// operand of that scope.
type OperandKey<'a> = (&'a str, u32, u32);

/// An edge of a history state: the state, where the operand names it, and the
/// edge's slot.
type EdgeSlot = (Option<i64>, i64);

/// The records of one design scope by the references that name them. A key
/// that two records have names neither of them.
pub(super) struct Read<'a> {
    pub(super) model: &'a Model,
    pub(super) features: &'a BTreeSet<FeatureId>,
    pub(super) face_operands: &'a [DesignFaceOperand],
    curve_records: &'a [SketchCurveIdentity],
    scopes: HashMap<(&'a str, u32), Option<&'a DesignParameterScope>>,
    groups: HashMap<(&'a str, u32), Vec<&'a DesignConstructionOperandGroup>>,
    faces: HashMap<OperandKey<'a>, Option<&'a DesignFaceOperand>>,
    entities: HashMap<OperandKey<'a>, Option<&'a DesignEntitySelectionOperand>>,
    profile_curves: HashMap<OperandKey<'a>, Option<&'a DesignProfileCurveSelection>>,
    edges: HashMap<OperandKey<'a>, Option<EdgeSlot>>,
    edge_records: BTreeSet<OperandKey<'a>>,
    fillet_radius_groups: HashMap<(&'a str, u32), Vec<&'a DesignFilletRadiusGroup>>,
    scalar_owners: HashMap<OperandKey<'a>, Option<&'a DesignParameterOwner>>,
    pub(super) placements: &'a [DesignPlacementConstruction],
    sketch_placements: HashMap<(&'a str, u64), Option<&'a DesignSketchPlacement>>,
    curves: HashMap<(&'a str, u32, u64), Vec<&'a SketchCurveIdentity>>,
    points: HashMap<(&'a str, u64, u64), Option<&'a SketchPoint>>,
    origins: HashMap<&'a str, HashMap<u64, OriginEntity>>,
    trim_cells: HashMap<(&'a str, u32), Option<&'a DesignSurfaceTrimOperation>>,
    settings: HashMap<(&'a str, u64), Option<&'a DesignSheetMetalSettings>>,
    threads: HashMap<(&'a str, u32), Vec<(&'a DesignParameterScope, &'a DesignThreadConstruction)>>,
    scope: Scope<'a>,
    face_sources: HashMap<(&'a str, u32), Option<&'a DesignFaceSourceGroup>>,
    sketch_entities: HashMap<&'a str, Option<PickTarget>>,
    sketches: BTreeSet<&'a SketchId>,
    entity_ids: BTreeSet<&'a SketchEntityId>,
    spatial_sketches: BTreeSet<&'a SpatialSketchId>,
    states: HashMap<&'a FeatureInputTopologyId, &'a FeatureInputTopology>,
    bodies: &'a [Body],
    cages: &'a [SubdSurface],
    bindings: HashMap<(&'a str, u64), Option<&'a BodyId>>,
    meshes: HashMap<(&'a str, u32), Vec<&'a DesignMeshBody>>,
    canvases: HashMap<(&'a str, u32), Option<&'a DesignCanvasImage>>,
    decals: HashMap<(&'a str, u32), Option<&'a DesignDecalImage>>,
    derived_bases: HashMap<(&'a str, u32), Vec<&'a DesignParameterScope>>,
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
}

/// The one value of each key of `items`.
fn unique<K: Eq + std::hash::Hash, V>(
    items: impl Iterator<Item = (K, V)>,
) -> HashMap<K, Option<V>> {
    let mut map = HashMap::new();
    for (key, value) in items {
        map.entry(key)
            .and_modify(|held| *held = None)
            .or_insert(Some(value));
    }
    map
}

impl<'a> Read<'a> {
    pub(super) fn new(
        records: &'a Records,
        ir: &'a CadIr,
        sketches: &'a sketch::Sketches,
        features: &'a BTreeSet<FeatureId>,
        scope: &Scope<'a>,
    ) -> Self {
        let model = &ir.model;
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
        for curve in &records.sketch_curve_identities {
            if let (Some(stream), Some(owner)) = (native_stream(&curve.id), curve.owner_reference) {
                by_owner
                    .entry((stream, owner, curve.primary_id.get()))
                    .or_default()
                    .push(curve);
            }
        }
        let held_sketches = sketches
            .records
            .iter()
            .filter(|sketch| features.contains(&sketch.owner))
            .map(|sketch| &sketch.id)
            .collect::<BTreeSet<_>>();
        let held_spatial = sketches
            .spatial
            .iter()
            .filter(|sketch| features.contains(&sketch.owner))
            .map(|sketch| &sketch.id)
            .collect::<BTreeSet<_>>();
        let planar = sketches
            .entities
            .iter()
            .filter(|entity| held_sketches.contains(&entity.sketch))
            .filter_map(|entity| {
                Some((
                    entity.native_ref.as_deref()?,
                    PickTarget::SketchEntity(entity.id.clone()),
                ))
            });
        let spatial = sketches
            .spatial_entities
            .iter()
            .filter(|entity| held_spatial.contains(&entity.sketch))
            .filter_map(|entity| {
                Some((
                    entity.native_ref.as_deref()?,
                    PickTarget::SpatialSketchEntity(entity.id.clone()),
                ))
            });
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
        let mut bindings = HashMap::new();
        for binding in &records.design_body_bindings {
            if let Some(stream) = native_stream(binding.id()) {
                bindings
                    .entry((stream, binding.entity_suffix))
                    .and_modify(|held| {
                        if *held != binding.body.as_ref() {
                            *held = None;
                        }
                    })
                    .or_insert(binding.body.as_ref());
            }
        }
        let mut meshes = HashMap::<_, Vec<_>>::new();
        for feature in &records.design_mesh_features {
            let Some(stream) = native_stream(&feature.id) else {
                continue;
            };
            for body in feature.bodies() {
                if let Some(scope) = body.scope_record_index {
                    meshes.entry((stream, scope)).or_default().push(body);
                }
            }
        }
        for bodies in meshes.values_mut() {
            bodies.sort_by_key(|body| body.scope_body_ordinal);
        }
        let mut edges = HashMap::new();
        for group in &records.design_construction_operand_groups {
            let Some(stream) = native_stream(&group.id) else {
                continue;
            };
            let Some(selected) = group
                .selected
                .as_ref()
                .filter(|selected| selected.entity == DesignGroupEntity::Edge)
            else {
                continue;
            };
            for (member, slot) in group.members().iter().zip(&selected.member_slots) {
                if let Some(slot) = slot {
                    edges
                        .entry((stream, group.scope_record_index, member.value))
                        .or_insert(Some((Some(selected.state_id), *slot)));
                }
            }
        }
        for (key, edge) in unique(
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
            model,
            features,
            threads,
            face_operands: &records.design_face_operands,
            curve_records: &records.sketch_curve_identities,
            scopes: unique(records.design_parameter_scopes.iter().filter_map(|scope| {
                Some(((native_stream(&scope.id)?, scope.record_index), scope))
            })),
            groups,
            faces: unique(records.design_face_operands.iter().filter_map(|operand| {
                let stream = native_stream(&operand.id)?;
                Some((
                    (stream, operand.scope_record_index, operand.record_index()),
                    operand,
                ))
            })),
            entities: unique(records.design_entity_selection_operands.iter().filter_map(
                |operand| {
                    let stream = native_stream(&operand.id)?;
                    Some((
                        (stream, operand.scope_record_index, operand.record_index()),
                        operand,
                    ))
                },
            )),
            profile_curves: unique(records.design_profile_curve_selections.iter().filter_map(
                |operand| {
                    let stream = native_stream(&operand.id)?;
                    Some((
                        (stream, operand.scope_record_index, operand.record_index),
                        operand,
                    ))
                },
            )),
            edges,
            edge_records: records
                .design_edge_operands
                .iter()
                .filter_map(|operand| {
                    let stream = native_stream(&operand.id)?;
                    Some((stream, operand.scope_record_index, operand.record_index()))
                })
                .collect(),
            fillet_radius_groups,
            scalar_owners: unique(records.design_parameter_owners.iter().filter_map(|owner| {
                let stream = native_stream(owner.id())?;
                Some((
                    (stream, owner.scope_record_index(), owner.record_index()),
                    owner,
                ))
            })),
            placements: &records.design_placement_constructions,
            sketch_placements: unique(records.design_sketch_placements.iter().filter_map(
                |placement| {
                    Some((
                        (native_stream(&placement.id)?, placement.entity_id.suffix()),
                        placement,
                    ))
                },
            )),
            curves: by_owner,
            points: unique(records.sketch_points.iter().filter_map(|point| {
                Some((
                    (
                        native_stream(&point.id)?,
                        u64::from(point.owner_reference?),
                        point.persistent_id()?,
                    ),
                    point,
                ))
            })),
            origins: records
                .design_parameter_scopes
                .iter()
                .filter_map(|scope| native_stream(&scope.id))
                .collect::<BTreeSet<_>>()
                .into_iter()
                .map(|stream| (stream, sole_origin(&records.design_types, stream)))
                .collect(),
            trim_cells: unique(
                records
                    .design_surface_trim_operations
                    .iter()
                    .filter_map(|table| {
                        Some(((native_stream(&table.id)?, table.scope_record_index), table))
                    }),
            ),
            settings: unique(
                records
                    .design_sheet_metal_settings
                    .iter()
                    .filter_map(|settings| {
                        Some((
                            (native_stream(settings.id())?, settings.record_index),
                            settings,
                        ))
                    }),
            ),
            scope: *scope,
            face_sources: unique(
                records
                    .design_face_source_groups
                    .iter()
                    .filter(|group| !group.source_members.is_empty())
                    .filter_map(|group| {
                        Some(((native_stream(&group.id)?, group.scope_record_index), group))
                    }),
            ),
            sketch_entities: unique(planar.chain(spatial)),
            entity_ids: sketches
                .entities
                .iter()
                .filter(|entity| held_sketches.contains(&entity.sketch))
                .map(|entity| &entity.id)
                .collect(),
            sketches: held_sketches,
            spatial_sketches: held_spatial,
            states: model
                .feature_input_topologies
                .iter()
                .map(|state| (&state.id, state))
                .collect(),
            bodies: &ir.geometry.bodies,
            cages: &ir.geometry.subds,
            bindings,
            meshes,
            canvases: unique(records.design_canvas_images.iter().filter_map(|image| {
                Some(((native_stream(&image.id)?, image.scope_record_index), image))
            })),
            decals: unique(records.design_decal_images.iter().filter_map(|image| {
                Some((
                    (native_stream(&image.id)?, image.scope_record_index()),
                    image,
                ))
            })),
            derived_bases: derived_base_groups(&records.design_parameter_scopes),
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
            .map(|suffix| (*self.bindings.get(&(stream, suffix))?).cloned())
            .collect::<Option<Vec<_>>>()?;
        self.current(bodies)
    }

    /// The current bodies that `feature` produces.
    pub(super) fn outputs(&self, feature: &FeatureId) -> Option<Vec<BodyId>> {
        let feature = self
            .model
            .features
            .iter()
            .find(|held| held.id == *feature)?;
        self.current(feature.evaluation.outputs().clone())
    }

    /// `bodies`, where each is a body of the current geometry and none is
    /// named twice.
    fn current(&self, bodies: Vec<BodyId>) -> Option<Vec<BodyId>> {
        let held = self
            .bodies
            .iter()
            .map(|body| &body.id)
            .collect::<BTreeSet<_>>();
        let distinct = bodies.iter().collect::<BTreeSet<_>>();
        (distinct.len() == bodies.len() && distinct.is_subset(&held)).then_some(bodies)
    }

    /// The control cages `ids`.
    pub(super) fn cages(&self, ids: &[SubdId]) -> Option<Vec<SubdSurface>> {
        ids.iter()
            .map(|id| self.cages.iter().find(|cage| cage.id == *id).cloned())
            .collect()
    }

    /// The mesh bodies that the mesh import `scope` adds, in its order.
    pub(super) fn meshes(&self, scope: &'a DesignParameterScope) -> &[&'a DesignMeshBody] {
        native_stream(&scope.id)
            .and_then(|stream| self.meshes.get(&(stream, scope.record_index)))
            .map_or(&[], Vec::as_slice)
    }

    /// The image record of the canvas `scope`.
    pub(super) fn canvas(&self, scope: &'a DesignParameterScope) -> Option<&'a DesignCanvasImage> {
        *self
            .canvases
            .get(&(native_stream(&scope.id)?, scope.record_index))?
    }

    /// The image record of the decal `scope`.
    pub(super) fn decal(&self, scope: &'a DesignParameterScope) -> Option<&'a DesignDecalImage> {
        *self
            .decals
            .get(&(native_stream(&scope.id)?, scope.record_index))?
    }

    /// The image `name` of the document that holds the image record `record`,
    /// else the external image that stands for it.
    pub(super) fn image(&self, record: &str, name: &str) -> Option<&'a Asset> {
        let document = super::timeline::document_prefix(native_stream(record)?);
        let mut embedded = self.model.assets.iter().filter(|asset| {
            asset
                .native_ref
                .as_deref()
                .and_then(|native| native.rsplit_once(':'))
                .is_some_and(|(stream, key)| {
                    key.starts_with("image#")
                        && super::timeline::document_prefix(stream) == document
                })
                && asset
                    .name
                    .as_ref()
                    .is_some_and(|held| held.as_str() == name)
        });
        match (embedded.next(), embedded.next()) {
            (Some(image), None) => Some(image),
            _ => self
                .model
                .assets
                .iter()
                .find(|asset| asset.native_ref.as_deref() == Some(record)),
        }
    }

    /// The derived base scopes that `scope` leads as one feature: none of the
    /// others is a feature of its own.
    pub(super) fn derived_bases(
        &self,
        scope: &'a DesignParameterScope,
    ) -> Option<&[&'a DesignParameterScope]> {
        let key = (native_stream(&scope.id)?, derived_base_owner(scope)?);
        let group = self.derived_bases.get(&key)?;
        let (first, rest) = group.split_first()?;
        (first.id == scope.id
            && !rest.iter().any(|other| {
                self.features
                    .contains(&crate::ids::neutral_feature_id(other))
            }))
        .then_some(group)
    }

    /// The form of every body that `feature` produces.
    pub(super) fn form(&self, feature: &FeatureId) -> Option<BodyForm> {
        let feature = self
            .model
            .features
            .iter()
            .find(|held| held.id == *feature)?;
        let mut kinds = feature.evaluation.outputs().iter().map(|output| {
            self.bodies
                .iter()
                .find(|body| body.id == *output)
                .map(|body| body.kind)
        });
        let kind = kinds.next()??;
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
        *self.scopes.get(&(native_stream(&scope.id)?, record))?
    }

    /// The operand groups of `scope` in the order of its reference table.
    pub(super) fn groups(
        &self,
        scope: &'a DesignParameterScope,
    ) -> &[&'a DesignConstructionOperandGroup] {
        native_stream(&scope.id)
            .and_then(|stream| self.groups.get(&(stream, scope.record_index)))
            .map_or(&[], Vec::as_slice)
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
        *self.entities.get(&key)?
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
            return *self.settings.get(&(stream, u64::from(record)))?;
        }
        let mut owned = scope
            .reference_members()
            .values()
            .filter_map(|record| *self.settings.get(&(stream, u64::from(*record)))?)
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
        let stream = native_stream(&scope.id)?;
        let definition = self
            .scope
            .definitions
            .get(super::timeline::document_prefix(stream))?;
        Some(crate::ids::neutral_sheet_metal_rule_id(
            definition,
            stream,
            settings.rule_record_index,
        ))
    }

    /// The records of the source shapes that the Face feature `scope` names.
    pub(super) fn face_sources(&self, scope: &DesignParameterScope) -> Vec<u32> {
        native_stream(&scope.id)
            .and_then(|stream| *self.face_sources.get(&(stream, scope.record_index))?)
            .map_or_else(Vec::new, |group| {
                group
                    .source_members
                    .iter()
                    .map(|member| member.value.record_index)
                    .collect()
            })
    }

    /// The cell table of the surface trim `scope`.
    pub(super) fn trim_cells(
        &self,
        scope: &DesignParameterScope,
    ) -> Option<&'a DesignSurfaceTrimOperation> {
        *self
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
        *self.scalar_owners.get(&key)?
    }

    /// The face operand of `scope` at `record`.
    pub(super) fn face(
        &self,
        scope: &'a DesignParameterScope,
        record: u32,
    ) -> Option<&'a DesignFaceOperand> {
        let key = (native_stream(&scope.id)?, scope.record_index, record);
        *self.faces.get(&key)?
    }

    /// The face operands that `scope` references outside its groups, in the
    /// order of its reference table.
    pub(super) fn direct_faces(
        &self,
        scope: &'a DesignParameterScope,
    ) -> Vec<&'a DesignFaceOperand> {
        let stream = native_stream(&scope.id);
        let mut faces = self
            .face_operands
            .iter()
            .filter(|operand| {
                operand.scope_record_index == scope.record_index
                    && native_stream(&operand.id) == stream
                    && operand.group_record_index().is_none()
            })
            .collect::<Vec<_>>();
        faces.sort_by_key(|operand| operand.scope_reference_ordinal);
        faces
    }

    /// The threads of the stream of `hole` that name it as their hole.
    pub(super) fn threads(
        &self,
        hole: &'a DesignParameterScope,
    ) -> &[(&'a DesignParameterScope, &'a DesignThreadConstruction)] {
        native_stream(&hole.id)
            .and_then(|stream| self.threads.get(&(stream, hole.record_index)))
            .map_or(&[], Vec::as_slice)
    }

    /// The pick of the operand of `scope` at `record`.
    pub(super) fn pick(&self, scope: &'a DesignParameterScope, record: u32) -> Picked {
        let target = self
            .target(scope, record)
            .unwrap_or(PickTarget::Native { within: None });
        Picked {
            witness: self.witness(scope, record),
            ..named(target, record)
        }
    }

    /// The picks of the members of `group`.
    pub(super) fn members(
        &self,
        scope: &'a DesignParameterScope,
        group: &DesignConstructionOperandGroup,
    ) -> Vec<Picked> {
        group
            .members()
            .iter()
            .map(|member| self.pick(scope, member.value))
            .collect()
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
        let together = Members::new(self.together(scope, group))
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
        Some(Selection {
            at: selection.at,
            picks,
            native: None,
        })
    }

    /// The entities that the members of `group` select together, where they are
    /// more than the entities that its members select each.
    fn together(
        &self,
        scope: &'a DesignParameterScope,
        group: &DesignConstructionOperandGroup,
    ) -> Vec<Picked> {
        let Some(selected) = &group.selected else {
            return Vec::new();
        };
        let own = selected.member_slots.iter().copied();
        let together = selected.slots.iter().copied().collect::<BTreeSet<_>>();
        if own.collect::<BTreeSet<_>>() == together.into_iter().map(Some).collect() {
            return Vec::new();
        }
        let state = selected.state_id;
        selected
            .slots
            .iter()
            .map(|slot| {
                let witness = match selected.entity {
                    DesignGroupEntity::Edge => self.edge_witness(scope, Some(state), *slot),
                    DesignGroupEntity::Face => self
                        .face_geometry(scope, state, *slot)
                        .map(selections::face_witness),
                };
                Some(Picked {
                    witness: Some(witness?),
                    ..selections::picked(PickTarget::Native { within: None })
                })
            })
            .collect::<Option<_>>()
            .unwrap_or_default()
    }

    /// Whether the operand of `scope` at `record` is an edge recipe.
    pub(super) fn is_edge(&self, scope: &'a DesignParameterScope, record: u32) -> bool {
        native_stream(&scope.id).is_some_and(|stream| {
            self.edge_records
                .contains(&(stream, scope.record_index, record))
        })
    }

    /// The groups of the fillet `scope` whose law its owners give, in order.
    pub(super) fn fillet_radius_groups(
        &self,
        scope: &'a DesignParameterScope,
    ) -> &[&'a DesignFilletRadiusGroup] {
        native_stream(&scope.id)
            .and_then(|stream| self.fillet_radius_groups.get(&(stream, scope.record_index)))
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

    /// The pick of `occurrence` in a feature of `component`, or of the
    /// definition of the scope.
    pub(super) fn component(
        &self,
        occurrence: &OccurrenceId,
        component: Option<&ProductDefinitionId>,
    ) -> Option<Picked> {
        let path = self
            .scope
            .places
            .path(occurrence, component.unwrap_or(self.scope.definition))?;
        Some(Picked {
            target: PickTarget::Component,
            context: Some(PickContext::Occurrence(path)),
            native: None,
            domain: None,
            witness: None,
            resolved: None,
        })
    }

    /// The pick of the construction plane whose scope is `plane`.
    pub(super) fn datum(&self, plane: &DesignParameterScope) -> Option<Picked> {
        let feature = crate::ids::neutral_feature_id(plane);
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
        let id = crate::ids::neutral_feature_id(feature);
        self.features
            .contains(&id)
            .then(|| named(PickTarget::FeatureResult(id), feature.record_index))
    }

    /// The sketch entity whose native record is `id`.
    pub(super) fn sketch_entity(&self, id: &str) -> Option<PickTarget> {
        self.sketch_entities.get(id)?.clone()
    }

    fn target(&self, scope: &'a DesignParameterScope, record: u32) -> Option<PickTarget> {
        let stream = native_stream(&scope.id)?;
        if let Some(Some(selection)) =
            self.profile_curves
                .get(&(stream, scope.record_index, record))
        {
            return self.within(stream, selection.owner_text.parse().ok()?);
        }
        let selection = self.entity(scope, record)?;
        if let Some((owner, point)) = selection.sketch_point() {
            let point = (*self.points.get(&(stream, owner, point))?)?;
            return self.sketch_entity(&point.id);
        }
        let Some(secondary) = selection.secondary() else {
            return match self.work_plane(scope, selection) {
                Some(plane) => self.datum(plane).map(|pick| pick.target),
                None => Some(PickTarget::Principal {
                    entity: match self.origin(scope, selection)? {
                        OriginEntity::Axis(0) => PrincipalEntity::XAxis,
                        OriginEntity::Axis(1) => PrincipalEntity::YAxis,
                        OriginEntity::Axis(_) => PrincipalEntity::ZAxis,
                        OriginEntity::Plane(0) => PrincipalEntity::XyPlane,
                        OriginEntity::Plane(1) => PrincipalEntity::XzPlane,
                        OriginEntity::Plane(_) => PrincipalEntity::YzPlane,
                    },
                    container: None,
                }),
            };
        };
        let owner = u32::try_from(selection.primary_identity).ok()?;
        let mut curves = self
            .curves
            .get(&(stream, owner, secondary.identity.value))
            .into_iter()
            .flatten()
            .filter(|curve| {
                secondary
                    .curve_identity
                    .is_none_or(|identity| curve.secondary_id == identity.value)
            });
        match (curves.next(), curves.next()) {
            (Some(curve), None) => self.sketch_entity(&curve.id),
            _ => None,
        }
        .or_else(|| self.within(stream, selection.primary_identity))
    }

    /// The work plane whose entity `selection` names alone.
    fn work_plane(
        &self,
        scope: &'a DesignParameterScope,
        selection: &DesignEntitySelectionOperand,
    ) -> Option<&'a DesignParameterScope> {
        let record = u32::try_from(selection.primary_identity)
            .ok()?
            .checked_add(1)?;
        self.scope(scope, record)
            .filter(|plane| plane.kind() == DesignFeatureKind::WorkPlane)
    }

    /// The origin entity that `selection` names, where the stream stores one
    /// component.
    fn origin(
        &self,
        scope: &'a DesignParameterScope,
        selection: &DesignEntitySelectionOperand,
    ) -> Option<OriginEntity> {
        self.origins
            .get(native_stream(&scope.id)?)?
            .get(&selection.primary_identity)
            .copied()
    }

    /// The plane that the operand at `record` names: a work plane, or an
    /// origin plane in the frame of its component.
    pub(super) fn plane(&self, scope: &'a DesignParameterScope, record: u32) -> Option<PlaneValue> {
        let selection = self
            .entity(scope, record)
            .filter(|selection| selection.secondary().is_none())?;
        if let Some(plane) = self.work_plane(scope, selection) {
            return super::datum::work_plane(plane);
        }
        let OriginEntity::Plane(ordinal) = self.origin(scope, selection)? else {
            return None;
        };
        let [x, y, z] = [
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
        ];
        let (normal, x_axis) = [(z, x), (y, z), (x, y)][ordinal];
        Some(PlaneValue {
            origin: FinitePoint3::ZERO,
            normal: UnitVector3::normalized(normal)?,
            x_axis: UnitVector3::normalized(x_axis)?,
        })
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
        let placement = (*self.sketch_placements.get(&(stream, suffix))?)?;
        let planar = crate::ids::neutral_sketch_id(placement);
        let spatial = crate::ids::neutral_spatial_sketch_id(placement);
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
        if let Some([slot]) = self
            .face(scope, record)
            .map(|operand| operand.resolved_face_slots.as_slice())
        {
            return self
                .face_geometry(scope, scope.previous_history_state_id()?, *slot)
                .map(selections::face_witness);
        }
        let key = (native_stream(&scope.id)?, scope.record_index, record);
        let (recipe, slot) = (*self.edges.get(&key)?)?;
        self.edge_witness(scope, recipe, slot)
    }

    /// The geometry of the face `slot` in `state`.
    fn face_geometry(
        &self,
        scope: &DesignParameterScope,
        state: i64,
        slot: i64,
    ) -> Option<&'a HistoricalFaceGeometry> {
        let (state, prefix) = self.state(scope, state)?;
        let face = crate::ids::history_input_face_id(&prefix, slot);
        state
            .face_geometry
            .iter()
            .find(|sample| sample.face == face)
    }

    /// The outward normal of the one plane face that `group` selects.
    pub(super) fn outward(
        &self,
        scope: &'a DesignParameterScope,
        group: &DesignConstructionOperandGroup,
    ) -> Option<Vector3> {
        let [member] = group.members() else {
            return None;
        };
        let [slot] = self.face(scope, member.value)?.resolved_face_slots[..] else {
            return None;
        };
        let face = self.face_geometry(scope, scope.previous_history_state_id()?, slot)?;
        let HistoricalFaceSurface::Plane(plane) = &face.surface else {
            return None;
        };
        let normal = Vector3::from(*plane.frame().axis());
        Some(if face.reversed {
            normal.scale(-1.0)
        } else {
            normal
        })
    }

    /// The geometry of the edge `slot` in `state`, else in the state before the
    /// feature.
    fn edge_witness(
        &self,
        scope: &DesignParameterScope,
        state: Option<i64>,
        slot: i64,
    ) -> Option<Witness> {
        let (state, prefix) = self.state(scope, state.or(scope.previous_history_state_id())?)?;
        let edge = crate::ids::history_input_edge_id(&prefix, slot);
        state
            .edge_geometry
            .iter()
            .find(|sample| sample.edge == edge)
            .map(selections::edge_witness)
    }

    /// The history state `id` that `scope` reads, and the key of its entities.
    fn state(
        &self,
        scope: &DesignParameterScope,
        id: i64,
    ) -> Option<(&'a FeatureInputTopology, IdentityKey)> {
        let feature = crate::ids::neutral_feature_id(scope);
        let prefix = crate::ids::feature_input_prefix(&feature, id);
        let state = self
            .states
            .get(&crate::ids::history_input_state_id(&prefix))?;
        Some((*state, prefix))
    }

    /// The profile of an extrusion or a revolution: what its records and the
    /// states of the design show together, else what its records store.
    pub(super) fn swept_profile(
        &self,
        scope: &'a DesignParameterScope,
    ) -> Option<OrderedSelection> {
        if let Some(selection) = scope
            .swept_selection
            .as_ref()
            .and_then(|selected| self.selected_profile(selected.profile.as_ref()?))
        {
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
        if let [group] = groups.as_slice() {
            return self.profile(scope, group, scope.extrude_profile());
        }
        if let Some(profile) = scope.extrude_profile() {
            return self.sketch_profile(scope, profile);
        }
        let picks = match scope.extrude_native_profiles() {
            Some(profiles) => profiles
                .iter()
                .map(|profile| self.pick(scope, profile.record_index))
                .collect(),
            None if groups.is_empty() => {
                // A sheet can sweep edges instead of a profile.
                let edges = self.group(scope, DesignOperandRole::ROLE_0X43)?;
                return self.group_selection(scope, edges);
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

    fn selected_profile(&self, profile: &DesignSelectedProfile) -> Option<OrderedSelection> {
        let entity = |entity: &SketchEntityId| self.entity_ids.contains(entity);
        let picks = match profile {
            DesignSelectedProfile::Sketch(sketch) => {
                vec![self
                    .sketches
                    .contains(sketch)
                    .then(|| PickTarget::Sketch(sketch.clone()))]
            }
            DesignSelectedProfile::Regions { sketch, regions } => regions
                .iter()
                .map(|region| {
                    let mut uses = region.outer.iter().chain(region.holes.iter().flatten());
                    (self.sketches.contains(sketch) && uses.all(|usage| entity(&usage.entity)))
                        .then(|| PickTarget::SketchRegion {
                            sketch: sketch.clone(),
                            region: region.clone(),
                        })
                })
                .collect(),
            DesignSelectedProfile::Entities(entities) => entities
                .iter()
                .map(|id| entity(id).then(|| PickTarget::SketchEntity(id.clone())))
                .collect(),
        };
        let picks = picks
            .into_iter()
            .map(|target| target.map(selections::picked))
            .collect::<Option<Vec<_>>>()?;
        selections::selection(picks).ok()
    }

    /// The unit normal of the sketch that holds the profile of `scope`.
    pub(super) fn profile_normal(&self, scope: &'a DesignParameterScope) -> Option<Vector3> {
        let profile = scope.extrude_profile().or_else(|| {
            self.group(scope, DesignOperandRole::PROFILE)?
                .sketch_profile
                .as_ref()
        })?;
        let key = (native_stream(&scope.id)?, profile.entity_id.suffix());
        let rows = (*self.sketch_placements.get(&key)?)?.transform();
        Vector3::new(rows[0][2], rows[1][2], rows[2][2]).unit()
    }

    /// The profile that `group` selects: the sketch or its regions, where the
    /// member is a sketch profile, else a pick per member.
    pub(super) fn profile(
        &self,
        scope: &'a DesignParameterScope,
        group: &DesignConstructionOperandGroup,
        operand: Option<&DesignSketchProfileOperand>,
    ) -> Option<OrderedSelection> {
        let sketch = operand
            .or(group.sketch_profile.as_ref())
            .filter(|profile| {
                group
                    .members()
                    .iter()
                    .map(|member| member.value)
                    .eq([profile.record_index])
            })
            .and_then(|profile| self.sketch_profile(scope, profile));
        match sketch {
            Some(selection) => Some(selection),
            None => self.group_selection(scope, group),
        }
    }

    fn sketch_profile(
        &self,
        scope: &'a DesignParameterScope,
        profile: &DesignSketchProfileOperand,
    ) -> Option<OrderedSelection> {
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
        if profile.region_selection.is_none() {
            let whole = PickTarget::Sketch(sketch.clone());
            return selections::selection(vec![named(whole, profile.record_index)]).ok();
        }
        self.regions(stream, profile, sketch).or_else(|| {
            let part = PickTarget::Native {
                within: Some(within.clone()),
            };
            selections::selection(vec![named(part, profile.record_index)]).ok()
        })
    }

    fn regions(
        &self,
        stream: &str,
        profile: &DesignSketchProfileOperand,
        sketch: &SketchId,
    ) -> Option<OrderedSelection> {
        let held = self.model.sketches.iter().find(|held| held.id == *sketch)?;
        let regions = crate::design::profile_select::resolved_sketch_profile_regions(
            stream,
            profile,
            held,
            self.curve_records,
            &self.model.sketch_entities,
            false,
        )?;
        let picks = swept_selections::regions(held, &self.model.sketch_entities, &regions)?
            .into_iter()
            .map(|region| {
                selections::picked(PickTarget::SketchRegion {
                    sketch: sketch.clone(),
                    region,
                })
            })
            .collect();
        selections::selection(picks).ok()
    }
}

/// A pick of `target`, named by the index of its operand record.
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
    selections::selection(vec![pick]).unwrap_or_else(|_| selections::unread_empty())
}
