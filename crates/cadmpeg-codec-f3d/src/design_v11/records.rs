// SPDX-License-Identifier: Apache-2.0
//! The stored records that the design layer of a Fusion document reads.

use crate::design::scope_histories::ScopeHistories;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_core::CodecError;
use cadmpeg_ir::native::NativeNamespace;

use crate::design::decode::body_reference_tails::TailBodyNodes;
use crate::design::decode::operands::failed_steps::FailedSteps;
use crate::design::decode::operands::lost_references::LostReferences;
use crate::design::decode::placement_construction::work_planes::foot_origin_placements;
use crate::design::features::Feature;
use crate::design::sketches::{Sketches, Sources};
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_f3d_native::history_records::states::{
    agreed_previous, effective_scope_previous_history_state_id, histories_of_scope, pair_holders,
    HistoryLinks,
};
use cadmpeg_f3d_native::history_records::AsmHistory;
use cadmpeg_f3d_native::ids::{document_prefix, native_stream};
use cadmpeg_f3d_native::native::F3dNative;
use cadmpeg_f3d_native::records::bodies::{BodyVisibility, DesignBodyBinding};
use cadmpeg_f3d_native::records::canvas::DesignCanvasImage;
use cadmpeg_f3d_native::records::configuration::DesignConfiguration;
use cadmpeg_f3d_native::records::decal::DesignDecalImage;
use cadmpeg_f3d_native::records::dimension_locus_arenas::{
    DesignDimensionLocusPairs, DesignDimensionNullLocusPairs,
};
use cadmpeg_f3d_native::records::dimensions::{
    DesignDimensionAnnotationFrame, DesignDimensionLocusGroup, DesignDimensionPresentationFrame,
    DesignDimensionRecipeRecord,
};
use cadmpeg_f3d_native::records::entity_header::{DesignFeatureTimeline, SegmentType};
use cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentOccurrence;
use cadmpeg_f3d_native::records::feature::derived_context::DesignDerivedContext;
use cadmpeg_f3d_native::records::feature::joint_motion::DesignJointMotion;
use cadmpeg_f3d_native::records::feature::new_component::DesignNewComponent;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::feature::surface_ops::DesignSurfaceTrimOperation;
use cadmpeg_f3d_native::records::feature::timeline_group::DesignTimelineGroup;
use cadmpeg_f3d_native::records::feature::work_geometry::DesignEdgeTreatmentVertexOperand;
use cadmpeg_f3d_native::records::inline_mesh::DesignInlineMesh;
use cadmpeg_f3d_native::records::mesh::DesignMeshFeature;
use cadmpeg_f3d_native::records::parameters::{
    DesignParameter, DesignParameterCompanion, DesignParameterOwner,
};
use cadmpeg_f3d_native::records::placement_construction::DesignPlacementConstruction;
use cadmpeg_f3d_native::records::recipes::{ConstructionRecipe, DesignComponentNamingSpace};
use cadmpeg_f3d_native::records::sheet_metal_settings::DesignSheetMetalSettings;
use cadmpeg_f3d_native::records::sketch_geometry::{
    SketchCurveIdentity, SketchDerivation, SketchPoint, SketchSurface, SketchText,
};
use cadmpeg_f3d_native::records::sketch_links::PersistentDesignLink;
use cadmpeg_f3d_native::records::sketch_placement::DesignSketchPlacement;
use cadmpeg_f3d_native::records::sketch_relations::SketchRelation;
use cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeOperand;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::edge_identity::{
    DesignEdgeIdentityOperand, DesignEdgeOperand,
};
use cadmpeg_f3d_native::records::topology::entity_selection::{
    DesignEntitySelectionOperand, DesignProfileCurveSelection,
};
use cadmpeg_f3d_native::records::topology::face::{DesignFaceOperand, DesignFaceSourceGroup};
use cadmpeg_f3d_native::records::topology::fillet::DesignFilletRadiusGroup;
use cadmpeg_f3d_native::records::xref::XrefReference;

#[derive(Clone, Debug, Default)]
pub(crate) struct BodySlotIndex {
    populated: bool,
    pub(super) histories: Vec<IndexedHistoryBodySlots>,
}

#[derive(Clone, Debug)]
pub(super) struct IndexedHistoryBodySlots {
    pub(super) id: String,
    pub(super) links: HistoryLinks,
    pub(super) states: Vec<IndexedStateBodySlots>,
}

#[derive(Clone, Debug)]
pub(super) struct IndexedStateBodySlots {
    pub(super) inserted: Vec<i64>,
    pub(super) bodies: Option<Vec<i64>>,
}

/// What the ASM histories and the Design streams of merged documents state and
/// their stored native records omit.
#[derive(Debug, Default)]
pub(crate) struct HistoryFacts {
    pub(crate) body_states: BTreeSet<String>,
    body_slots: BodySlotIndex,
    histories: Vec<AsmHistory>,
    lost_references: LostReferences,
    failed_steps: FailedSteps,
    pub(crate) items: ItemHistories,
}

impl HistoryFacts {
    pub(crate) fn merge_mapped(&mut self, other: Self, map_id: impl Fn(&str) -> String) {
        self.body_states
            .extend(other.body_states.iter().map(|id| map_id(id)));
        self.body_slots.merge_mapped(&other.body_slots, &map_id);
        self.histories
            .extend(other.histories.into_iter().map(|mut history| {
                history.id = map_id(&history.id);
                history
            }));
        self.lost_references
            .merge_mapped(other.lost_references, &map_id);
        self.failed_steps.merge_mapped(&other.failed_steps, &map_id);
        self.items.merge(other.items.mapped(map_id));
    }
}

/// What the stored data of a document tells of the histories of its timeline
/// items.
#[derive(Debug, Default)]
pub(crate) struct ItemHistories {
    /// The history that the stored data of a scope names, by scope id.
    named: BTreeMap<String, String>,
    /// The native ids of the first states that hold no body.
    pub(crate) bodiless_starts: BTreeSet<String>,
}

impl ItemHistories {
    fn new(
        scopes: &[DesignParameterScope],
        body_bindings: &[DesignBodyBinding],
        histories: &[AsmHistory],
    ) -> Self {
        Self {
            named: crate::history::scope_histories::named_by_stored_data(
                scopes,
                body_bindings,
                histories,
            ),
            bodiless_starts: histories
                .iter()
                .filter_map(AsmHistory::bodiless_start)
                .map(str::to_owned)
                .collect(),
        }
    }

    /// The history that the stored data of `scope` names.
    pub(crate) fn named(&self, scope: &str) -> Option<&str> {
        self.named.get(scope).map(String::as_str)
    }

    fn mapped(self, map_id: impl Fn(&str) -> String) -> Self {
        Self {
            named: self
                .named
                .iter()
                .map(|(scope, history)| (map_id(scope), map_id(history)))
                .collect(),
            bodiless_starts: self.bodiless_starts.iter().map(|id| map_id(id)).collect(),
        }
    }

    fn merge(&mut self, other: Self) {
        self.named.extend(other.named);
        self.bodiless_starts.extend(other.bodiless_starts);
    }

    pub(crate) fn texts(&self) -> impl Iterator<Item = &String> {
        self.named
            .iter()
            .flat_map(|(scope, history)| [scope, history])
            .chain(&self.bodiless_starts)
    }
}

fn same_document(left: &str, right: &str) -> bool {
    document_prefix(left) == document_prefix(right)
}

impl BodySlotIndex {
    pub(super) fn is_populated(&self) -> bool {
        self.populated
    }

    /// The histories of the document that holds the record `id`.
    pub(super) fn of_document<'s, 'd>(
        &'s self,
        id: &'d str,
    ) -> impl Iterator<Item = (usize, &'s IndexedHistoryBodySlots)> + Clone + 'd
    where
        's: 'd,
    {
        self.histories
            .iter()
            .enumerate()
            .filter(move |(_, history)| same_document(&history.id, id))
    }

    fn merge_mapped(&mut self, other: &Self, mut map_id: impl FnMut(&str) -> String) {
        if !other.populated {
            return;
        }
        self.populated = true;
        for history in &other.histories {
            let mut cloned = history.clone();
            cloned.id = map_id(&history.id);
            if let Some(existing) = self.histories.iter_mut().find(|held| held.id == cloned.id) {
                if existing.states.is_empty() {
                    *existing = cloned;
                }
            } else {
                self.histories.push(cloned);
            }
        }
    }

    pub(super) fn previous_state(
        &self,
        scope: &DesignParameterScope,
        bound: Option<&str>,
    ) -> Option<i64> {
        scope.previous_history_state_id().or_else(|| {
            let histories = self
                .of_document(&scope.id)
                .filter(|(_, history)| bound.is_none_or(|id| *id == history.id))
                .map(|(_, history)| &history.links);
            agreed_previous(histories, scope.history_state_id()?)
        })
    }

    /// The one history of the document of the scope `scope_id` that links the
    /// two states.
    pub(super) fn unique_history_state_pair(
        &self,
        scope_id: &str,
        state_id: i64,
        previous_state_id: i64,
    ) -> Option<(usize, usize, usize)> {
        let histories = self
            .of_document(scope_id)
            .map(|(index, history)| (index, &history.links));
        let holders = pair_holders(histories, state_id, previous_state_id);
        let &[index] = holders.as_slice() else {
            return None;
        };
        let (state, previous) = self.histories[index]
            .links
            .pair(state_id, previous_state_id)?;
        Some((index, state, previous))
    }

    /// The body slots that the states of `scope` insert after the state before
    /// it, where one history holds both states.
    pub(super) fn inserted(
        &self,
        scope: &DesignParameterScope,
        bound: Option<&str>,
    ) -> Option<Vec<i64>> {
        let last = scope.history_state_id()?;
        let previous = self.previous_state(scope, bound)?;
        let index = match bound {
            Some(id) => self
                .histories
                .iter()
                .position(|history| history.id == *id)?,
            None => self.unique_history_state_pair(&scope.id, last, previous)?.0,
        };
        let history = &self.histories[index];
        history.links.pair(last, previous)?;
        let mut inserted = Vec::new();
        let mut state = last;
        while state != previous {
            let slots = history.states.get(history.links.state(state)?)?;
            inserted.extend_from_slice(&slots.inserted);
            state = history.links.previous(state)?;
        }
        Some(inserted)
    }

    pub(super) fn build(
        histories: &[AsmHistory],
        scopes: &[DesignParameterScope],
        groups: &[DesignConstructionOperandGroup],
        tail_nodes: Option<&[TailBodyNodes]>,
    ) -> Self {
        let build_history = |history: &AsmHistory| {
            let states = history.states().iter().map(|state| IndexedStateBodySlots {
                inserted: state
                    .transition
                    .as_ref()
                    .map(|transition| transition.topology.bodies.inserted.clone())
                    .unwrap_or_default(),
                bodies: None,
            });
            IndexedHistoryBodySlots {
                id: history.id.clone(),
                links: history.links().clone(),
                states: states.collect(),
            }
        };
        let indexed = Schedule::at_once(cadmpeg_core::parallelism())
            .map(histories.len(), |index| build_history(&histories[index]));
        let mut out = Self {
            populated: true,
            histories: indexed,
        };
        if histories.is_empty() {
            return out;
        }
        let (tail_scopes, tail_keys, tail_creators) = match tail_nodes {
            Some([]) => (None, None, None),
            Some(tails) => {
                let tail_keys: FastSet<(&str, u64)> = tails
                    .iter()
                    .filter_map(|tail| {
                        native_stream(&tail.tail_id).map(|s| (s, tail.tail_record_index))
                    })
                    .collect();
                let mut matched: FastSet<(&str, u32)> = FastSet::default();
                for group in groups {
                    let Some(stream) = native_stream(&group.id) else {
                        continue;
                    };
                    if group
                        .members()
                        .iter()
                        .any(|member| tail_keys.contains(&(stream, u64::from(member.value))))
                    {
                        matched.insert((stream, group.scope_record_index));
                    }
                }
                let creators: FastSet<(&str, u32)> = tails
                    .iter()
                    .filter_map(|tail| {
                        let stream = native_stream(&tail.tail_id)?;
                        Some(
                            tail.nodes
                                .iter()
                                .map(move |node| (stream, node.creating_scope_record_index)),
                        )
                    })
                    .flatten()
                    .collect();
                (Some(matched), Some(tail_keys), Some(creators))
            }
            None => (None, None, None),
        };
        let scope_states: FastMap<(&str, u32), i64> = scopes
            .iter()
            .filter_map(|scope| {
                Some((
                    (native_stream(&scope.id)?, scope.record_index),
                    scope.history_state_id()?,
                ))
            })
            .collect();
        let mut creator_state_ids: FastSet<i64> = FastSet::default();
        if let Some(creators) = &tail_creators {
            for &key in creators {
                if let Some(&cs) = scope_states.get(&key) {
                    creator_state_ids.insert(cs);
                }
            }
        }
        for scope in scopes {
            let Some(state_id) = scope.history_state_id() else {
                continue;
            };
            let scope_stream = native_stream(&scope.id);
            let has_combine_nodes = scope.combine_operation().is_some_and(|combine| {
                if let Some(stream) = scope_stream {
                    if let Some(node) = combine.target_body_node {
                        if let Some(&cs) =
                            scope_states.get(&(stream, node.creating_scope_record_index))
                        {
                            creator_state_ids.insert(cs);
                        }
                    }
                    for tool in combine.tools.iter() {
                        if let Some(node) = tool.body_node {
                            if let Some(&cs) =
                                scope_states.get(&(stream, node.creating_scope_record_index))
                            {
                                creator_state_ids.insert(cs);
                            }
                        }
                    }
                }
                combine.target_body_node.is_some()
                    || combine.tools.iter().any(|tool| tool.body_node.is_some())
                    || scope_stream
                        .zip(tail_keys.as_ref())
                        .is_some_and(|(s, keys)| {
                            keys.contains(&(s, u64::from(combine.target_record_index)))
                                || combine
                                    .tools
                                    .iter()
                                    .any(|tool| keys.contains(&(s, u64::from(tool.record_index))))
                        })
            });
            let may_query_tails = match (tail_nodes, &tail_scopes) {
                (None, _) => true,
                (Some(_), _) if has_combine_nodes => true,
                (Some(_), Some(matched)) => scope_stream
                    .is_some_and(|stream| matched.contains(&(stream, scope.record_index))),
                (Some([]), None) => false,
                (Some(_), None) => false,
            };
            if !may_query_tails {
                continue;
            }
            for (h_idx, indexed_history) in out.histories.iter_mut().enumerate() {
                let links = &indexed_history.links;
                let previous = scope
                    .previous_history_state_id()
                    .or_else(|| links.previous(state_id));
                let Some((_, prev_idx)) =
                    previous.and_then(|previous| links.pair(state_id, previous))
                else {
                    continue;
                };
                if indexed_history.states[prev_idx].bodies.is_none() {
                    let history = &histories[h_idx];
                    indexed_history.states[prev_idx].bodies = history
                        .topology(&history.states()[prev_idx])
                        .map(|topology| topology.bodies.to_vec());
                }
            }
        }
        if !creator_state_ids.is_empty() {
            for (h_idx, indexed_history) in out.histories.iter_mut().enumerate() {
                for &state_id in &creator_state_ids {
                    let Some(state_idx) = indexed_history.links.state(state_id) else {
                        continue;
                    };
                    if indexed_history.states[state_idx].bodies.is_none() {
                        let history = &histories[h_idx];
                        indexed_history.states[state_idx].bodies = history
                            .topology(&history.states()[state_idx])
                            .map(|topology| topology.bodies.to_vec());
                    }
                }
            }
        }
        out
    }
}

fn scope_needs_combine_history(scope: &DesignParameterScope) -> bool {
    scope.combine_operation().is_some_and(|combine| {
        combine.keep_tools
            && combine.operation == cadmpeg_f3d_native::records::feature::combine::BooleanKind::Join
    })
}

fn scope_needs_move_face_history(scope: &DesignParameterScope) -> bool {
    matches!(
        scope.payload(),
        cadmpeg_f3d_native::records::feature::scope::DesignScopePayload::MoveFace(Some(stored))
            if stored.preserves_orientation()
    ) || matches!(
        scope.payload(),
        cadmpeg_f3d_native::records::feature::scope::DesignScopePayload::OffsetFaces(Some(_))
    )
}

pub(super) const HISTORIES: &str = "asm_histories";

macro_rules! declare_records {
    ($($field:ident: $record:ty, $loader:ident, |$held:ident| $id:expr;)*) => {
        #[derive(Default)]
        pub(crate) struct Records {
            $(pub(super) $field: Vec<$record>,)*
            pub(crate) design_parameter_scopes: Vec<DesignParameterScope>,
            pub(super) design_dimension_locus_pairs: DesignDimensionLocusPairs,
            pub(super) design_dimension_null_locus_pairs: DesignDimensionNullLocusPairs,
            pub(super) design_configurations: Vec<DesignConfiguration>,
            pub(super) histories: Vec<AsmHistory>,
            pub(crate) removed_occurrences: crate::design::decode::removed_occurrences::RemovalTargets,
            pub(crate) lost_references: LostReferences,
            pub(crate) failed_steps: FailedSteps,
            pub(super) body_slots: BodySlotIndex,
            pub(super) stored_histories: bool,
            pub(super) body_states: BTreeSet<String>,
            /// The operation tables of the document by Design stream. A
            /// merged archive states none.
            pub(crate) pose_histories:
                std::collections::BTreeMap<String, crate::xref::operation_pose::StreamPoseHistories>,
            pub(super) item_histories: ItemHistories,
            pub(crate) component_paths: Vec<cadmpeg_f3d_native::records::component_path::DesignComponentPath>,
        }

        impl Records {
            pub(crate) fn reads(arena: &str) -> bool {
                matches!(arena, $(stringify!($field) |)* "design_parameter_scopes"
                    | "design_dimension_locus_pairs" | "design_dimension_null_locus_pairs"
                    | "design_configurations" | HISTORIES)
            }

            pub(crate) fn load(
                ctx: &DecodeContext<'_>,
                namespace: &NativeNamespace,
            ) -> Result<Self, CodecError> {
                let histories: Vec<AsmHistory> = cadmpeg_f3d_native::native::load_asm_histories(ctx, namespace)?;
                let body_states = histories
                    .iter()
                    .filter(|history| cadmpeg_f3d_native::ids::document_prefix(&history.id).is_empty())
                    .flat_map(AsmHistory::body_states)
                    .map(str::to_owned)
                    .collect();
                let mut records = Self {
                    $($field: cadmpeg_f3d_native::native::$loader(ctx, namespace)?,)*
                    design_parameter_scopes: cadmpeg_f3d_native::native::load_design_parameter_scopes(ctx, namespace)?,
                    design_dimension_locus_pairs: cadmpeg_f3d_native::native::load_design_dimension_locus_pairs(
                        ctx,
                        namespace,
                    )?
                    .try_into()
                    .map_err(cadmpeg_ir::NativeConvertError::InvalidCollection)?,
                    design_dimension_null_locus_pairs: DesignDimensionNullLocusPairs::from_entries(
                        cadmpeg_f3d_native::native::load_design_dimension_null_locus_pairs(ctx, namespace)?,
                    )?,
                    design_configurations: cadmpeg_f3d_native::native::load_design_configurations(
                        ctx,
                        namespace,
                    )?,
                    stored_histories: namespace
                        .arenas()
                        .iter()
                        .any(|(name, records)| name.as_str() == HISTORIES && !records.is_empty()),
                    body_states,
                    pose_histories: std::collections::BTreeMap::new(),
                    item_histories: ItemHistories::default(),
                    component_paths: Vec::new(),
                    histories,
                    body_slots: BodySlotIndex::default(),
                    removed_occurrences: crate::design::decode::removed_occurrences::RemovalTargets::default(),
                    lost_references: LostReferences::default(),
                    failed_steps: FailedSteps::default(),
                };
                records.compact_histories(&[], None);
                Ok(records)
            }
        }

        #[cfg(test)]
        impl Records {
            /// Each arena with the fields of its records, also those that the
            /// comparison of two records leaves out.
            pub(crate) fn rows(&self) -> Vec<(&'static str, Vec<String>)> {
                fn sorted<T: std::fmt::Debug>(records: &[T]) -> Vec<String> {
                    let mut rows: Vec<_> =
                        records.iter().map(|record| format!("{record:?}")).collect();
                    rows.sort();
                    rows
                }
                vec![
                    $((stringify!($field), sorted(&self.$field)),)*
                    ("design_parameter_scopes", sorted(&self.design_parameter_scopes)),
                    ("design_dimension_locus_pairs", sorted(&self.design_dimension_locus_pairs)),
                    (
                        "design_dimension_null_locus_pairs",
                        sorted(&self.design_dimension_null_locus_pairs),
                    ),
                    ("design_configurations", sorted(&self.design_configurations)),
                ]
            }
        }

        impl From<F3dNative> for Records {
            fn from(mut native: F3dNative) -> Self {
                native.design_parameter_scopes.sort_by(|left, right| left.id.cmp(&right.id));
                $(
                    let id: fn(&$record) -> &str = |$held| $id;
                    native.$field.sort_by(|left, right| id(left).cmp(id(right)));
                )*
                let item_histories = ItemHistories::new(
                    &native.design_parameter_scopes,
                    &native.design_body_bindings,
                    &native.asm_histories,
                );
                Self {
                    $($field: native.$field,)*
                    design_parameter_scopes: native.design_parameter_scopes,
                    design_dimension_locus_pairs: native.design_dimension_locus_pairs,
                    design_dimension_null_locus_pairs: native.design_dimension_null_locus_pairs,
                    design_configurations: native.design_configurations,
                    stored_histories: !native.asm_histories.is_empty(),
                    body_states: native
                        .asm_histories
                        .iter()
                        .flat_map(AsmHistory::body_states)
                        .map(str::to_owned)
                        .collect(),
                    pose_histories: std::collections::BTreeMap::new(),
                    item_histories,
                    component_paths: native.design_component_paths,
                    histories: native.asm_histories,
                    body_slots: BodySlotIndex::default(),
                    removed_occurrences: crate::design::decode::removed_occurrences::RemovalTargets::default(),
                    lost_references: LostReferences::default(),
                    failed_steps: FailedSteps::default(),
                }
            }
        }
    };
}

declare_records! {
    construction_recipes: ConstructionRecipe, load_construction_recipes, |record| &record.id;
    persistent_design_links: PersistentDesignLink, load_persistent_design_links, |record| &record.id;
    design_feature_timelines: DesignFeatureTimeline, load_design_feature_timelines, |record| record.id();
    design_new_components: DesignNewComponent, load_design_new_components, |record| &record.id;
    design_derived_contexts: DesignDerivedContext, load_design_derived_contexts, |record| &record.id;
    design_timeline_groups: DesignTimelineGroup, load_design_timeline_groups, |record| &record.id;
    design_types: SegmentType, load_design_types, |record| record.id();
    design_parameter_owners: DesignParameterOwner, load_design_parameter_owners, |record| record.id();
    design_parameters: DesignParameter, load_design_parameters, |record| &record.id;
    design_dimension_annotation_frames: DesignDimensionAnnotationFrame, load_design_dimension_annotation_frames, |record| &record.id;
    design_dimension_presentation_frames: DesignDimensionPresentationFrame, load_design_dimension_presentation_frames, |record| &record.id;
    design_construction_operand_groups: DesignConstructionOperandGroup, load_design_construction_operand_groups, |record| &record.id;
    design_face_operands: DesignFaceOperand, load_design_face_operands, |record| &record.id;
    design_body_recipe_operands: DesignBodyRecipeOperand, load_design_body_recipe_operands, |record| &record.id;
    design_face_source_groups: DesignFaceSourceGroup, load_design_face_source_groups, |record| &record.id;
    design_entity_selection_operands: DesignEntitySelectionOperand, load_design_entity_selection_operands, |record| &record.id;
    design_profile_curve_selections: DesignProfileCurveSelection, load_design_profile_curve_selections, |record| &record.id;
    design_edge_identity_operands: DesignEdgeIdentityOperand, load_design_edge_identity_operands, |record| &record.id;
    design_edge_operands: DesignEdgeOperand, load_design_edge_operands, |record| &record.id;
    design_edge_treatment_vertex_operands: DesignEdgeTreatmentVertexOperand, load_design_edge_treatment_vertex_operands, |record| &record.id;
    design_fillet_radius_groups: DesignFilletRadiusGroup, load_design_fillet_radius_groups, |record| &record.id;
    design_surface_trim_operations: DesignSurfaceTrimOperation, load_design_surface_trim_operations, |record| &record.id;
    design_placement_constructions: DesignPlacementConstruction, load_design_placement_constructions, |record| &record.id;
    design_sketch_placements: DesignSketchPlacement, load_design_sketch_placements, |record| &record.id;
    sketch_curve_identities: SketchCurveIdentity, load_sketch_curve_identities, |record| &record.id;
    sketch_points: SketchPoint, load_sketch_points, |record| &record.id;
    sketch_texts: SketchText, load_sketch_texts, |record| &record.id;
    sketch_surfaces: SketchSurface, load_sketch_surfaces, |record| &record.id;
    sketch_relations: SketchRelation, load_sketch_relations, |record| &record.id;
    sketch_derivations: SketchDerivation, load_sketch_derivations, |record| &record.id;
    design_parameter_companions: DesignParameterCompanion, load_design_parameter_companions, |record| record.id();
    design_dimension_locus_groups: DesignDimensionLocusGroup, load_design_dimension_locus_groups, |record| &record.id;
    design_dimension_recipe_records: DesignDimensionRecipeRecord, load_design_dimension_recipe_records, |record| &record.id;
    design_sheet_metal_settings: DesignSheetMetalSettings, load_design_sheet_metal_settings, |record| record.id();
    design_body_bindings: DesignBodyBinding, load_design_body_bindings, |record| record.id();
    design_joint_motions: DesignJointMotion, load_design_joint_motions, |record| &record.id;
    design_canvas_images: DesignCanvasImage, load_design_canvas_images, |record| &record.id;
    design_decal_images: DesignDecalImage, load_design_decal_images, |record| &record.id;
    design_mesh_features: DesignMeshFeature, load_design_mesh_features, |record| &record.id;
    design_inline_meshes: DesignInlineMesh, load_design_inline_meshes, |record| &record.id;
    design_component_occurrences: DesignComponentOccurrence, load_design_component_occurrences, |record| &record.id;
    design_component_naming_spaces: DesignComponentNamingSpace, load_design_component_naming_spaces, |record| &record.id;
    xref_references: XrefReference, load_xref_references, |record| &record.id;
    body_visibilities: BodyVisibility, load_body_visibilities, |record| record.id();
}

pub(crate) struct ByDocument<'a, T>(BTreeMap<&'a str, Vec<&'a [T]>>);

impl<'a, T: Clone> ByDocument<'a, T> {
    pub(crate) fn new(records: &'a [T], id: impl Fn(&T) -> &str) -> Self {
        let mut runs = BTreeMap::<_, Vec<_>>::new();
        for run in
            records.chunk_by(|left, right| document_prefix(id(left)) == document_prefix(id(right)))
        {
            runs.entry(document_prefix(id(&run[0])))
                .or_default()
                .push(run);
        }
        Self(runs)
    }

    pub(crate) fn of(&self, document: &str) -> Cow<'a, [T]> {
        match self.0.get(document).map(Vec::as_slice) {
            None => Cow::Borrowed(&[]),
            Some([run]) => Cow::Borrowed(run),
            Some(runs) => Cow::Owned(runs.concat()),
        }
    }

    pub(crate) fn keys(&self) -> impl Iterator<Item = &&'a str> {
        self.0.keys()
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (&&'a str, &Vec<&'a [T]>)> {
        self.0.iter()
    }

    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }
}

impl Records {
    pub(super) fn order_records(
        &self,
    ) -> cadmpeg_f3d_native::records::feature::derived_base::OrderRecords<'_> {
        cadmpeg_f3d_native::records::feature::derived_base::OrderRecords {
            timelines: &self.design_feature_timelines,
            bodies: &self.design_body_bindings,
        }
    }

    pub(super) fn previous_state(
        &self,
        scope: &DesignParameterScope,
        scope_histories: &ScopeHistories,
    ) -> Option<i64> {
        if self.body_slots.is_populated() {
            self.body_slots
                .previous_state(scope, scope_histories.of(&scope.id))
        } else {
            effective_scope_previous_history_state_id(
                scope,
                histories_of_scope(scope_histories.of(&scope.id), self.histories_of(&scope.id)),
            )
        }
    }

    pub(crate) fn take_history_facts(&mut self) -> HistoryFacts {
        HistoryFacts {
            body_states: std::mem::take(&mut self.body_states),
            body_slots: std::mem::take(&mut self.body_slots),
            histories: std::mem::take(&mut self.histories),
            lost_references: std::mem::take(&mut self.lost_references),
            failed_steps: std::mem::take(&mut self.failed_steps),
            items: std::mem::take(&mut self.item_histories),
        }
    }

    pub(super) fn attach(&mut self, facts: HistoryFacts) {
        self.body_states.extend(facts.body_states);
        self.body_slots
            .merge_mapped(&facts.body_slots, str::to_owned);
        self.lost_references
            .merge_mapped(facts.lost_references, str::to_owned);
        self.failed_steps
            .merge_mapped(&facts.failed_steps, str::to_owned);
        self.item_histories.merge(facts.items);
        self.histories.extend(facts.histories);
        self.histories
            .sort_by(|left, right| document_prefix(&left.id).cmp(document_prefix(&right.id)));
    }

    pub(super) fn without_histories(mut self) -> Self {
        self.histories = Vec::new();
        self
    }

    /// The kept histories of the document that holds the record `id`.
    pub(super) fn histories_of(&self, id: &str) -> &[AsmHistory] {
        self.histories
            .chunk_by(|left, right| same_document(&left.id, &right.id))
            .find(|run| run.first().is_some_and(|held| same_document(&held.id, id)))
            .unwrap_or_default()
    }

    fn histories_needed_for_scopes(&self, scope_histories: &ScopeHistories) -> Vec<bool> {
        let mut keep = vec![false; self.histories.len()];
        let by_id = self.histories.iter().enumerate().fold(
            FastMap::<&str, Option<usize>>::default(),
            |mut map, (idx, history)| {
                cadmpeg_core::decode::insert_unique(&mut map, history.id.as_str(), idx);
                map
            },
        );
        for scope in &self.design_parameter_scopes {
            if !scope_needs_combine_history(scope) && !scope_needs_move_face_history(scope) {
                continue;
            }
            let bound = scope_histories.of(&scope.id);
            let states = scope
                .history_state_id()
                .zip(self.body_slots.previous_state(scope, bound));
            let Some((state_id, previous_state_id)) = states else {
                continue;
            };
            let index = if let Some(bound) = bound {
                by_id.get(bound).copied().flatten().filter(|&index| {
                    self.body_slots.histories[index]
                        .links
                        .pair(state_id, previous_state_id)
                        .is_some()
                })
            } else {
                self.body_slots
                    .unique_history_state_pair(&scope.id, state_id, previous_state_id)
                    .map(|(index, _, _)| index)
            };
            if let Some(index) = index {
                keep[index] = true;
            }
        }
        keep
    }

    /// Drop the histories that stored data names when an entry of `possible`
    /// holds a history that is not read, because that history can store the
    /// same states.
    pub(crate) fn drop_named_beside_unread<'s>(
        &mut self,
        mut possible: impl Iterator<Item = &'s str>,
    ) {
        let read = self
            .histories
            .iter()
            .filter_map(|history| crate::history::history_stream(&history.id))
            .collect::<BTreeSet<_>>();
        if possible.any(|entry| !read.contains(entry)) {
            self.item_histories.named.clear();
        }
    }

    pub(crate) fn compact_histories(
        &mut self,
        tail_nodes: &[TailBodyNodes],
        scope_histories: Option<&ScopeHistories>,
    ) {
        if !self.body_slots.is_populated() {
            self.body_slots = BodySlotIndex::build(
                &self.histories,
                &self.design_parameter_scopes,
                &self.design_construction_operand_groups,
                Some(tail_nodes),
            );
        }
        if self.histories.is_empty() {
            return;
        }
        if self
            .histories
            .iter()
            .all(|history| history.states().is_empty())
        {
            self.histories = Vec::new();
            return;
        }
        let Some(scope_histories) = scope_histories else {
            if !self.design_parameter_scopes.iter().any(|scope| {
                scope_needs_combine_history(scope) || scope_needs_move_face_history(scope)
            }) {
                self.histories = Vec::new();
            }
            return;
        };
        let keep = self.histories_needed_for_scopes(scope_histories);
        if !keep.iter().any(|&needed| needed) {
            self.histories = Vec::new();
            return;
        }
        if keep.iter().all(|&needed| needed) {
            return;
        }
        let mut iter = keep.into_iter();
        self.histories.retain(|_| iter.next().unwrap_or(false));
    }

    pub(super) fn sketches(
        &self,
        ctx: &DecodeContext<'_>,
        features: &[Feature<'_>],
        linear_tolerance: f64,
        members: &HashMap<String, f64>,
    ) -> Result<Sketches, CodecError> {
        let foot_origin = foot_origin_placements(
            &self.design_sketch_placements,
            &self.design_parameter_scopes,
            &self.design_placement_constructions,
        );
        let features = ByDocument::new(features, |record| &record.scope.id);
        let placements = ByDocument::new(&self.design_sketch_placements, |record| &record.id);
        let points = ByDocument::new(&self.sketch_points, |record| &record.id);
        let curves = ByDocument::new(&self.sketch_curve_identities, |record| &record.id);
        let texts = ByDocument::new(&self.sketch_texts, |record| &record.id);
        let surfaces = ByDocument::new(&self.sketch_surfaces, |record| &record.id);
        let relations = ByDocument::new(&self.sketch_relations, |record| &record.id);
        let parameters = ByDocument::new(&self.design_parameters, |record| &record.id);
        let owners = ByDocument::new(&self.design_parameter_owners, |record| record.id());
        let companions = ByDocument::new(&self.design_parameter_companions, |record| record.id());
        let pairs = ByDocument::new(&self.design_dimension_locus_pairs, |record| &record.id);
        let null_pairs =
            ByDocument::new(&self.design_dimension_null_locus_pairs, |record| &record.id);
        let groups = ByDocument::new(&self.design_dimension_locus_groups, |record| &record.id);
        let annotation_frames =
            ByDocument::new(&self.design_dimension_annotation_frames, |record| {
                &record.id
            });
        let presentation_frames =
            ByDocument::new(&self.design_dimension_presentation_frames, |record| {
                &record.id
            });
        let recipe_records =
            ByDocument::new(&self.design_dimension_recipe_records, |record| &record.id);
        let mut out = Sketches::default();
        for &document in placements.keys() {
            let read = crate::design::sketches::read(
                ctx,
                &Sources {
                    features: &features.of(document),
                    placements: &placements.of(document),
                    foot_origin: &foot_origin,
                    points: &points.of(document),
                    curves: &curves.of(document),
                    texts: &texts.of(document),
                    surfaces: &surfaces.of(document),
                    relations: &relations.of(document),
                    parameters: &parameters.of(document),
                    owners: &owners.of(document),
                    companions: &companions.of(document),
                    pairs: &pairs.of(document),
                    null_pairs: &null_pairs.of(document),
                    groups: &groups.of(document),
                    annotation_frames: &annotation_frames.of(document),
                    presentation_frames: &presentation_frames.of(document),
                    recipe_records: &recipe_records.of(document),
                    linear_tolerance: members.get(document).copied().unwrap_or(linear_tolerance),
                },
                &mut Vec::new(),
            )?;
            out.append(read);
        }
        out.sort();
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_f3d_native::records::feature::combine::{
        BooleanKind, DesignCombineBodySelection, DesignCombineDestination, DesignCombineForm,
        DesignCombineOperation, DesignCombineTools,
    };
    use cadmpeg_f3d_native::records::feature::direct_face::DesignMoveOperation;
    use cadmpeg_f3d_native::records::feature::scope::{
        DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
    };

    fn move_face_scope(
        record_index: u32,
        state_id: i64,
        previous_state_id: i64,
    ) -> DesignParameterScope {
        let mut scope = DesignParameterScope::try_empty(
            &format!("f3d:Design/BulkStream.dat:design-parameter-scope#{record_index}"),
            DesignFeatureKind::MoveFace,
            record_index,
        )
        .unwrap();
        scope
            .try_edit(|draft| {
                draft.history_state_id = Some(state_id);
                draft.previous_history_state_id = Some(previous_state_id);
                draft.layout_fixture_tail();
            })
            .unwrap();
        let DesignScopePayloadMut::MoveFace(slot) = scope.payload_mut() else {
            panic!("move_face scope");
        };
        *slot = Some(DesignMoveOperation::default());
        scope
    }

    #[test]
    fn a_history_that_links_the_states_of_a_scope_in_reverse_is_not_retained() {
        for (state_id, previous_state_id, retained) in [(11, 10, 1), (10, 11, 0)] {
            let history = crate::test_support::history::state_pair(
                "f3d:BREP.move.smbh:asm-history#1",
                11,
                10,
            );
            let scope = move_face_scope(1, state_id, previous_state_id);
            let scope_histories = crate::test_support::history::settled_histories([(
                scope.id.clone(),
                history.id.clone(),
            )]);
            let mut records = Records {
                design_parameter_scopes: vec![scope],
                histories: vec![history],
                ..Default::default()
            };
            records.compact_histories(&[], Some(&scope_histories));
            assert_eq!(records.histories.len(), retained);
        }
    }

    #[test]
    fn selective_compact_histories_retains_only_referenced_histories() {
        let h_move =
            crate::test_support::history::state_pair("f3d:BREP.move.smbh:asm-history#1", 11, 10);
        let h_combine =
            crate::test_support::history::state_pair("f3d:BREP.combine.smbh:asm-history#2", 21, 20);
        let h_unused =
            crate::test_support::history::state_pair("f3d:BREP.unused.smbh:asm-history#3", 31, 30);
        let h_ambiguous_a =
            crate::test_support::history::state_pair("f3d:BREP.ambig_a.smbh:asm-history#4", 41, 40);
        let h_ambiguous_b =
            crate::test_support::history::state_pair("f3d:BREP.ambig_b.smbh:asm-history#5", 41, 40);

        let move_scope = move_face_scope(1, 11, 10);

        let mut combine_scope = DesignParameterScope::try_empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#2",
            DesignFeatureKind::Combine,
            2,
        )
        .unwrap();
        combine_scope
            .try_edit(|draft| {
                draft.history_state_id = Some(21);
                draft.previous_history_state_id = Some(20);
                draft.layout_fixture_tail();
            })
            .unwrap();
        let DesignScopePayloadMut::Combine(slot) = combine_scope.payload_mut() else {
            panic!("combine scope");
        };
        slot.operation = Some(DesignCombineOperation {
            form: DesignCombineForm::Standard,
            operation: BooleanKind::Join,
            operation_offset: 0,
            keep_tools: true,
            keep_tools_offset: 0,
            target_record_index: 100,
            target_body_node: None,
            tools: DesignCombineTools {
                first: DesignCombineBodySelection {
                    record_index: 101,
                    external_identity: None,
                    legacy_external_identity: None,
                    body_node: None,
                },
                additional: Vec::new(),
            },
            destination: DesignCombineDestination::default(),
            created_body_nodes: Vec::new(),
            consumed_body_nodes: Vec::new(),
        });

        let mut extrude_scope = DesignParameterScope::try_empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#3",
            DesignFeatureKind::Extrude,
            3,
        )
        .unwrap();
        extrude_scope
            .try_edit(|draft| {
                draft.history_state_id = Some(31);
                draft.previous_history_state_id = Some(30);
                draft.layout_fixture_tail();
            })
            .unwrap();

        let ambiguous_move = move_face_scope(4, 41, 40);

        let mut records = Records {
            design_parameter_scopes: vec![
                move_scope.clone(),
                combine_scope,
                extrude_scope,
                ambiguous_move.clone(),
            ],
            histories: vec![
                h_move.clone(),
                h_combine.clone(),
                h_unused,
                h_ambiguous_a,
                h_ambiguous_b,
            ],
            ..Default::default()
        };
        let scope_histories = crate::test_support::history::settled_histories([(
            move_scope.id.clone(),
            "f3d:BREP.move.smbh:asm-history#1".to_owned(),
        )]);
        records.compact_histories(&[], Some(&scope_histories));

        assert_eq!(records.body_slots.histories.len(), 5);
        assert_eq!(records.histories.len(), 2);
        assert_eq!(records.histories[0].id, h_move.id);
        assert_eq!(records.histories[1].id, h_combine.id);
        assert!(records
            .body_slots
            .unique_history_state_pair(&ambiguous_move.id, 41, 40)
            .is_none());
        assert_eq!(
            records.previous_state(&ambiguous_move, &scope_histories),
            Some(40)
        );
    }
}
