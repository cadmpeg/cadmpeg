// SPDX-License-Identifier: Apache-2.0
//! The stored records that the design layer of a Fusion document reads.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::native::NativeNamespace;

use crate::design::decode::body_reference_tails::TailBodyNodes;
use crate::design::decode::placement_construction::work_planes::foot_origin_placements;
use crate::design::features::Feature;
use crate::design::sketches::{Sketches, Sources};
use crate::history_records::fast_map::{FastMap, FastSet};
use crate::history_records::AsmHistory;
use crate::ids::{document_prefix, native_stream};
use crate::native::F3dNative;
use crate::records::bodies::{BodyVisibility, DesignBodyBinding};
use crate::records::canvas::DesignCanvasImage;
use crate::records::configuration::DesignConfiguration;
use crate::records::decal::DesignDecalImage;
use crate::records::dimension_locus_arenas::{
    DesignDimensionLocusPairs, DesignDimensionNullLocusPairs,
};
use crate::records::dimensions::{
    DesignDimensionAnnotationFrame, DesignDimensionLocusGroup, DesignDimensionLocusPair,
    DesignDimensionPresentationFrame, DesignDimensionRecipeRecord,
};
use crate::records::entity_header::{DesignFeatureTimeline, SegmentType};
use crate::records::feature::assembly_features::DesignComponentOccurrence;
use crate::records::feature::joint_motion::DesignJointMotion;
use crate::records::feature::new_component::DesignNewComponent;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::feature::surface_ops::DesignSurfaceTrimOperation;
use crate::records::feature::timeline_group::DesignTimelineGroup;
use crate::records::feature::work_geometry::DesignEdgeTreatmentVertexOperand;
use crate::records::inline_mesh::DesignInlineMesh;
use crate::records::mesh::DesignMeshFeature;
use crate::records::parameters::{DesignParameter, DesignParameterCompanion, DesignParameterOwner};
use crate::records::placement_construction::DesignPlacementConstruction;
use crate::records::recipes::{ConstructionRecipe, DesignComponentNamingSpace};
use crate::records::sheet_metal_settings::DesignSheetMetalSettings;
use crate::records::sketch_geometry::{
    SketchCurveIdentity, SketchDerivation, SketchPoint, SketchSurface, SketchText,
};
use crate::records::sketch_links::PersistentDesignLink;
use crate::records::sketch_placement::DesignSketchPlacement;
use crate::records::sketch_relations::SketchRelation;
use crate::records::topology::body_recipe::DesignBodyRecipeOperand;
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::edge_identity::{DesignEdgeIdentityOperand, DesignEdgeOperand};
use crate::records::topology::entity_selection::{
    DesignEntitySelectionOperand, DesignProfileCurveSelection,
};
use crate::records::topology::face::{DesignFaceOperand, DesignFaceSourceGroup};
use crate::records::topology::fillet::DesignFilletRadiusGroup;
use crate::records::xref::XrefReference;

/// Compact history metadata and referenced predecessor body slots for
/// `state_picks::tail_slots` lookups once full `Vec<AsmHistory>` is dropped.
#[derive(Clone, Debug, Default)]
pub(crate) struct BodySlotIndex {
    populated: bool,
    pub(super) histories: Vec<IndexedHistoryBodySlots>,
}

#[derive(Clone, Debug)]
pub(super) struct IndexedHistoryBodySlots {
    pub(super) id: String,
    by_state_id: FastMap<i64, Option<usize>>,
    pub(super) states: Vec<IndexedStateBodySlots>,
}

#[derive(Clone, Debug)]
pub(super) struct IndexedStateBodySlots {
    pub(super) state_id: i64,
    pub(super) previous_state_id: Option<i64>,
    pub(super) inserted: Vec<i64>,
    pub(super) bodies: Option<Vec<i64>>,
}

impl IndexedHistoryBodySlots {
    pub(super) fn unique_state(&self, state_id: i64) -> Option<usize> {
        self.by_state_id.get(&state_id).copied().flatten()
    }

    fn reaches(&self, start_idx: usize, previous_state_id: i64) -> bool {
        let mut current = start_idx;
        for _ in 0..=self.states.len() {
            if self.states[current].state_id == previous_state_id {
                return true;
            }
            let Some(prev_id) = self.states[current].previous_state_id else {
                return false;
            };
            let Some(prev_idx) = self.unique_state(prev_id) else {
                return false;
            };
            current = prev_idx;
        }
        false
    }

    pub(super) fn state_pair(
        &self,
        state_id: i64,
        previous_state_id: i64,
        require_direct: bool,
    ) -> Option<(usize, usize)> {
        let state_idx = self.unique_state(state_id)?;
        if require_direct && self.states[state_idx].previous_state_id != Some(previous_state_id) {
            return None;
        }
        let prev_idx = self.unique_state(previous_state_id)?;
        if !require_direct && !self.reaches(state_idx, previous_state_id) {
            return None;
        }
        Some((state_idx, prev_idx))
    }
}

impl BodySlotIndex {
    pub(super) fn is_populated(&self) -> bool {
        self.populated
    }

    /// Merge histories from `other`, mapping each history identity with
    /// `map_id` and replacing any empty-state placeholder for the same id.
    pub(crate) fn merge_mapped(&mut self, other: &Self, mut map_id: impl FnMut(&str) -> String) {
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

    pub(super) fn effective_scope_previous_history_state_id(
        &self,
        scope: &DesignParameterScope,
    ) -> Option<i64> {
        scope.previous_history_state_id().or_else(|| {
            let state_id = scope.history_state_id()?;
            let mut matches = self.histories.iter().filter_map(|history| {
                let idx = history.unique_state(state_id)?;
                Some(&history.states[idx])
            });
            let state = matches.next()?;
            matches
                .next()
                .is_none()
                .then_some(state.previous_state_id)
                .flatten()
        })
    }

    pub(super) fn unique_history_state_pair_index(
        &self,
        state_id: i64,
        previous_state_id: i64,
    ) -> Option<(usize, usize, usize)> {
        for require_direct in [true, false] {
            let mut matches = self
                .histories
                .iter()
                .enumerate()
                .filter_map(|(h_idx, history)| {
                    history
                        .state_pair(state_id, previous_state_id, require_direct)
                        .map(|(state_idx, prev_idx)| (h_idx, state_idx, prev_idx))
                });
            if let Some(first) = matches.next() {
                return matches.next().is_none().then_some(first);
            }
        }
        None
    }

    pub(super) fn unique_history_state_pair(
        &self,
        state_id: i64,
        previous_state_id: i64,
    ) -> Option<(&IndexedHistoryBodySlots, usize, usize)> {
        let (h_idx, state_idx, prev_idx) =
            self.unique_history_state_pair_index(state_id, previous_state_id)?;
        Some((&self.histories[h_idx], state_idx, prev_idx))
    }

    pub(super) fn unique_history_with_states(
        &self,
        state_id: i64,
        previous_state_id: i64,
    ) -> Option<usize> {
        let mut matches = self
            .histories
            .iter()
            .enumerate()
            .filter(|(_, history)| {
                history.unique_state(state_id).is_some()
                    && history.unique_state(previous_state_id).is_some()
            })
            .map(|(h_idx, _)| h_idx);
        let first = matches.next()?;
        matches.next().is_none().then_some(first)
    }

    pub(super) fn build(
        histories: &[AsmHistory],
        scopes: &[DesignParameterScope],
        groups: &[DesignConstructionOperandGroup],
        tail_nodes: Option<&[TailBodyNodes]>,
    ) -> Self {
        let build_history = |history: &AsmHistory| {
            let states = history.states();
            let mut nodes: FastMap<i64, Option<i64>> = FastMap::with_capacity_and_hasher(
                states.len(),
                std::hash::BuildHasherDefault::default(),
            );
            let mut by_state_id: FastMap<i64, Option<usize>> = FastMap::with_capacity_and_hasher(
                states.len(),
                std::hash::BuildHasherDefault::default(),
            );
            for (idx, state) in states.iter().enumerate() {
                nodes
                    .entry(state.node_index)
                    .and_modify(|v| *v = None)
                    .or_insert(Some(state.state_id));
                by_state_id
                    .entry(state.state_id)
                    .and_modify(|v| *v = None)
                    .or_insert(Some(idx));
            }
            let mut indexed_states = Vec::with_capacity(states.len());
            for state in states {
                let linked = state
                    .next_ref
                    .and_then(|node_index| nodes.get(&node_index).copied().flatten());
                let derived = state
                    .transition
                    .as_ref()
                    .and_then(|transition| transition.previous_state_id);
                let previous_state_id = match (derived, linked) {
                    (Some(derived), Some(linked)) if derived != linked => None,
                    (Some(derived), _) => Some(derived),
                    (None, Some(linked)) => Some(linked),
                    (None, None) => None,
                };
                let inserted = state
                    .transition
                    .as_ref()
                    .map(|transition| transition.topology.bodies.inserted.clone())
                    .unwrap_or_default();
                indexed_states.push(IndexedStateBodySlots {
                    state_id: state.state_id,
                    previous_state_id,
                    inserted,
                    bodies: None,
                });
            }
            IndexedHistoryBodySlots {
                id: history.id.clone(),
                by_state_id,
                states: indexed_states,
            }
        };
        let indexed = if cadmpeg_core::parallelism() > 1 && histories.len() > 1 {
            crate::scoped::ordered(histories.len(), |index| build_history(&histories[index]))
        } else {
            histories.iter().map(build_history).collect()
        };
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
            let Some(previous) = out.effective_scope_previous_history_state_id(scope) else {
                continue;
            };
            for (h_idx, indexed_history) in out.histories.iter_mut().enumerate() {
                let Some((_, prev_idx)) = indexed_history.state_pair(state_id, previous, false)
                else {
                    continue;
                };
                if indexed_history.states[prev_idx].bodies.is_none() {
                    let history = &histories[h_idx];
                    indexed_history.states[prev_idx].bodies = history
                        .topology(&history.states()[prev_idx])
                        .map(|topology| topology.bodies.clone());
                }
            }
        }
        if !creator_state_ids.is_empty() {
            for (h_idx, indexed_history) in out.histories.iter_mut().enumerate() {
                for &state_id in &creator_state_ids {
                    let Some(state_idx) = indexed_history.unique_state(state_id) else {
                        continue;
                    };
                    if indexed_history.states[state_idx].bodies.is_none() {
                        let history = &histories[h_idx];
                        indexed_history.states[state_idx].bodies = history
                            .topology(&history.states()[state_idx])
                            .map(|topology| topology.bodies.clone());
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
            && combine.operation == crate::records::feature::combine::BooleanKind::Join
    })
}

/// Whether the bodies that the transition of `scope` inserts give its form:
/// a new-body Loft or Sweep without a current output body whose solid flag
/// states no form.
pub(super) fn scope_needs_form_history(scope: &DesignParameterScope) -> bool {
    use crate::records::feature::extrude::DesignExtrudeOperation::NewBody;
    use crate::records::feature::path_features::DesignStoredFlag;
    use crate::records::feature::scope::DesignScopePayload;
    let stored = match scope.payload() {
        DesignScopePayload::Loft(Some(loft)) => Some((loft.operation, loft.solid_flag)),
        DesignScopePayload::Sweep(Some(sweep)) => sweep
            .construction
            .as_ref()
            .map(|construction| (construction.operation, construction.solid_flag)),
        _ => None,
    };
    scope.output_bodies.is_empty()
        && stored.is_some_and(|(operation, solid)| {
            operation == NewBody && solid.and_then(DesignStoredFlag::set).is_none()
        })
}

fn scope_needs_move_face_history(scope: &DesignParameterScope) -> bool {
    matches!(
        scope.payload(),
        crate::records::feature::scope::DesignScopePayload::MoveFace(Some(stored))
            if stored.preserves_orientation()
    ) || matches!(
        scope.payload(),
        crate::records::feature::scope::DesignScopePayload::OffsetFaces(Some(_))
    )
}

/// The native arena that holds the ASM histories.
pub(super) const HISTORIES: &str = "asm_histories";

macro_rules! declare_records {
    ($($field:ident: $record:ty, |$held:ident| $id:expr;)*) => {
        /// The records that the design layer reads, each arena in the order of
        /// its ids.
        #[derive(Default)]
        pub(crate) struct Records {
            $(pub(super) $field: Vec<$record>,)*
            pub(crate) design_parameter_scopes: Vec<DesignParameterScope>,
            pub(super) design_dimension_locus_pairs: DesignDimensionLocusPairs,
            pub(super) design_dimension_null_locus_pairs: DesignDimensionNullLocusPairs,
            pub(super) design_configurations: Vec<DesignConfiguration>,
            pub(super) histories: Vec<AsmHistory>,
            pub(crate) body_slots: BodySlotIndex,
            /// Whether the document stores an ASM history.
            pub(super) stored_histories: bool,
            /// The native ids of the ASM history states that hold a body.
            /// The records of a merged archive name those of the root document.
            pub(crate) body_states: BTreeSet<String>,
            /// The component-path carriers of the document. A merged archive
            /// states none.
            pub(crate) component_paths: Vec<crate::records::component_path::DesignComponentPath>,
        }

        impl Records {
            pub(crate) fn reads(arena: &str) -> bool {
                matches!(arena, $(stringify!($field) |)* "design_parameter_scopes"
                    | "design_dimension_locus_pairs" | "design_dimension_null_locus_pairs"
                    | "design_configurations" | HISTORIES)
            }

            /// The records of a merged archive.
            pub(crate) fn load(
                ctx: &DecodeContext<'_>,
                namespace: &NativeNamespace,
            ) -> Result<Self, CodecError> {
                let histories: Vec<AsmHistory> = namespace.arena_as_for_decode(ctx, HISTORIES)?;
                let body_states = histories
                    .iter()
                    .filter(|history| crate::ids::document_prefix(&history.id).is_empty())
                    .flat_map(AsmHistory::body_states)
                    .map(str::to_owned)
                    .collect();
                let mut records = Self {
                    $($field: namespace.arena_as_for_decode(ctx, stringify!($field))?,)*
                    design_parameter_scopes: namespace.arena_as_for_decode(ctx, "design_parameter_scopes")?,
                    design_dimension_locus_pairs: namespace
                        .arena_as_for_decode::<DesignDimensionLocusPair>(
                            ctx,
                            "design_dimension_locus_pairs",
                        )?
                        .try_into()
                        .map_err(cadmpeg_ir::NativeConvertError::InvalidCollection)?,
                    design_dimension_null_locus_pairs: DesignDimensionNullLocusPairs::from_entries(
                        namespace.arena_as_for_decode(ctx, "design_dimension_null_locus_pairs")?,
                    )?,
                    design_configurations: namespace
                        .arena_as_for_decode(ctx, "design_configurations")?,
                    stored_histories: namespace
                        .arenas()
                        .iter()
                        .any(|(name, records)| name.as_str() == HISTORIES && !records.is_empty()),
                    body_states,
                    component_paths: Vec::new(),
                    histories,
                    body_slots: BodySlotIndex::default(),
                };
                records.compact_histories(&[], None);
                Ok(records)
            }
        }

        impl From<F3dNative> for Records {
            fn from(mut native: F3dNative) -> Self {
                native.design_parameter_scopes.sort_by(|left, right| left.id.cmp(&right.id));
                $(
                    let id: fn(&$record) -> &str = |$held| $id;
                    native.$field.sort_by(|left, right| id(left).cmp(id(right)));
                )*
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
                    component_paths: native.design_component_paths,
                    histories: native.asm_histories,
                    body_slots: BodySlotIndex::default(),
                }
            }
        }
    };
}

declare_records! {
    construction_recipes: ConstructionRecipe, |record| &record.id;
    persistent_design_links: PersistentDesignLink, |record| &record.id;
    design_feature_timelines: DesignFeatureTimeline, |record| record.id();
    design_new_components: DesignNewComponent, |record| &record.id;
    design_timeline_groups: DesignTimelineGroup, |record| &record.id;
    design_types: SegmentType, |record| record.id();
    design_parameter_owners: DesignParameterOwner, |record| record.id();
    design_parameters: DesignParameter, |record| &record.id;
    design_dimension_annotation_frames: DesignDimensionAnnotationFrame, |record| &record.id;
    design_dimension_presentation_frames: DesignDimensionPresentationFrame, |record| &record.id;
    design_construction_operand_groups: DesignConstructionOperandGroup, |record| &record.id;
    design_face_operands: DesignFaceOperand, |record| &record.id;
    design_body_recipe_operands: DesignBodyRecipeOperand, |record| &record.id;
    design_face_source_groups: DesignFaceSourceGroup, |record| &record.id;
    design_entity_selection_operands: DesignEntitySelectionOperand, |record| &record.id;
    design_profile_curve_selections: DesignProfileCurveSelection, |record| &record.id;
    design_edge_identity_operands: DesignEdgeIdentityOperand, |record| &record.id;
    design_edge_operands: DesignEdgeOperand, |record| &record.id;
    design_edge_treatment_vertex_operands: DesignEdgeTreatmentVertexOperand, |record| &record.id;
    design_fillet_radius_groups: DesignFilletRadiusGroup, |record| &record.id;
    design_surface_trim_operations: DesignSurfaceTrimOperation, |record| &record.id;
    design_placement_constructions: DesignPlacementConstruction, |record| &record.id;
    design_sketch_placements: DesignSketchPlacement, |record| &record.id;
    sketch_curve_identities: SketchCurveIdentity, |record| &record.id;
    sketch_points: SketchPoint, |record| &record.id;
    sketch_texts: SketchText, |record| &record.id;
    sketch_surfaces: SketchSurface, |record| &record.id;
    sketch_relations: SketchRelation, |record| &record.id;
    sketch_derivations: SketchDerivation, |record| &record.id;
    design_parameter_companions: DesignParameterCompanion, |record| record.id();
    design_dimension_locus_groups: DesignDimensionLocusGroup, |record| &record.id;
    design_dimension_recipe_records: DesignDimensionRecipeRecord, |record| &record.id;
    design_sheet_metal_settings: DesignSheetMetalSettings, |record| record.id();
    design_body_bindings: DesignBodyBinding, |record| record.id();
    design_joint_motions: DesignJointMotion, |record| &record.id;
    design_canvas_images: DesignCanvasImage, |record| &record.id;
    design_decal_images: DesignDecalImage, |record| &record.id;
    design_mesh_features: DesignMeshFeature, |record| &record.id;
    design_inline_meshes: DesignInlineMesh, |record| &record.id;
    design_component_occurrences: DesignComponentOccurrence, |record| &record.id;
    design_component_naming_spaces: DesignComponentNamingSpace, |record| &record.id;
    xref_references: XrefReference, |record| &record.id;
    body_visibilities: BodyVisibility, |record| record.id();
}

/// The records of an arena by the document that holds them.
struct ByDocument<'a, T>(HashMap<&'a str, Vec<&'a [T]>>);

impl<'a, T: Clone> ByDocument<'a, T> {
    fn new(records: &'a [T], id: impl Fn(&T) -> &str) -> Self {
        let mut runs = HashMap::<_, Vec<_>>::new();
        for run in
            records.chunk_by(|left, right| document_prefix(id(left)) == document_prefix(id(right)))
        {
            runs.entry(document_prefix(id(&run[0])))
                .or_default()
                .push(run);
        }
        Self(runs)
    }

    /// The records of `document`, in the order of the arena.
    fn of(&self, document: &str) -> Cow<'a, [T]> {
        match self.0.get(document).map(Vec::as_slice) {
            None => Cow::Borrowed(&[]),
            Some([run]) => Cow::Borrowed(run),
            Some(runs) => Cow::Owned(runs.concat()),
        }
    }
}

impl Records {
    pub(super) fn effective_scope_previous_history_state_id(
        &self,
        scope: &DesignParameterScope,
    ) -> Option<i64> {
        if self.body_slots.is_populated() {
            self.body_slots
                .effective_scope_previous_history_state_id(scope)
        } else {
            crate::history_records::states::effective_scope_previous_history_state_id(
                scope,
                &self.histories,
            )
        }
    }

    /// Whether the scope names one state pair of the source histories. The
    /// retained histories can hold one of several equal pairs, so the index of
    /// all source histories decides it.
    pub(super) fn names_one_history_state_pair(
        &self,
        scope: &DesignParameterScope,
        scope_histories: &HashMap<String, String>,
    ) -> bool {
        if !self.body_slots.is_populated() {
            return true;
        }
        let (Some(state_id), Some(previous)) = (
            scope.history_state_id(),
            self.body_slots
                .effective_scope_previous_history_state_id(scope),
        ) else {
            return false;
        };
        scope_histories.contains_key(&scope.id)
            || self
                .body_slots
                .unique_history_state_pair(state_id, previous)
                .is_some()
    }

    fn histories_needed_for_scopes(&self, scope_histories: &HashMap<String, String>) -> Vec<bool> {
        let mut keep = vec![false; self.histories.len()];
        let by_id = self.histories.iter().enumerate().fold(
            FastMap::<&str, Option<usize>>::default(),
            |mut map, (idx, history)| {
                map.entry(history.id.as_str())
                    .and_modify(|slot| *slot = None)
                    .or_insert(Some(idx));
                map
            },
        );
        for scope in &self.design_parameter_scopes {
            let reads_pair = scope_needs_combine_history(scope) || scope_needs_form_history(scope);
            let is_move_face = scope_needs_move_face_history(scope);
            if !reads_pair && !is_move_face {
                continue;
            }
            let Some(state_id) = scope.history_state_id() else {
                continue;
            };
            let Some(previous_state_id) = self
                .body_slots
                .effective_scope_previous_history_state_id(scope)
            else {
                continue;
            };
            if let Some(bound) = scope_histories.get(&scope.id) {
                let Some(Some(h_idx)) = by_id.get(bound.as_str()).copied() else {
                    continue;
                };
                let indexed = &self.body_slots.histories[h_idx];
                if indexed.unique_state(state_id).is_some()
                    && indexed.unique_state(previous_state_id).is_some()
                {
                    keep[h_idx] = true;
                }
                continue;
            }
            if reads_pair {
                if let Some((h_idx, _, _)) = self
                    .body_slots
                    .unique_history_state_pair_index(state_id, previous_state_id)
                {
                    keep[h_idx] = true;
                }
            }
            if is_move_face {
                if let Some(h_idx) = self
                    .body_slots
                    .unique_history_with_states(state_id, previous_state_id)
                {
                    keep[h_idx] = true;
                }
            }
        }
        keep
    }

    /// Index tail-relevant history metadata and retain only the `AsmHistory`
    /// streams referenced by `MoveFace`, `OffsetFaces`, kept-tools Join
    /// `Combine`, or new-body `Loft` and `Sweep` scopes without a stored form
    /// and without a current output body when `scope_histories` is given.
    pub(crate) fn compact_histories(
        &mut self,
        tail_nodes: &[TailBodyNodes],
        scope_histories: Option<&HashMap<String, String>>,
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
                scope_needs_combine_history(scope)
                    || scope_needs_form_history(scope)
                    || scope_needs_move_face_history(scope)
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

    /// The sketches of the records, whose planar sketches hold no profile.
    /// The sketches of each document are read alone, at the linear tolerance
    /// of the document: the one `members` states by its prefix, or else
    /// `linear_tolerance`.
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
        for &document in placements.0.keys().collect::<BTreeSet<_>>() {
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
    use crate::records::feature::combine::{
        BooleanKind, DesignCombineBodySelection, DesignCombineDestination, DesignCombineForm,
        DesignCombineOperation, DesignCombineTools,
    };
    use crate::records::feature::direct_face::DesignMoveOperation;
    use crate::records::feature::extrude::DesignExtrudeOperation;
    use crate::records::feature::path_features::{DesignLoftConstruction, DesignStoredFlag};
    use crate::records::feature::scope::{
        DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
    };

    fn make_history(id: &str, state_id: i64, prev_id: i64) -> AsmHistory {
        crate::test_support::history::history(
            id.into(),
            0,
            None,
            false,
            vec![
                (
                    crate::history_records::AsmDeltaState {
                        id: format!("{id}:state#{prev_id}"),
                        parent: id.into(),
                        byte_offset: 0,
                        state_id: prev_id,
                        version_flag: 1,
                        state_flag: 0,
                        previous_ref: None,
                        next_ref: None,
                        node_index: 0,
                        partner_ref: None,
                        owner_ref: 0,
                        bulletin_boards: Vec::new(),
                        records: Vec::new(),
                        transition: None,
                    },
                    None,
                    Vec::new(),
                ),
                (
                    crate::history_records::AsmDeltaState {
                        id: format!("{id}:state#{state_id}"),
                        parent: id.into(),
                        byte_offset: 100,
                        state_id,
                        version_flag: 1,
                        state_flag: 0,
                        previous_ref: Some(0),
                        next_ref: Some(0),
                        node_index: 1,
                        partner_ref: None,
                        owner_ref: 0,
                        bulletin_boards: Vec::new(),
                        records: Vec::new(),
                        transition: None,
                    },
                    None,
                    Vec::new(),
                ),
            ],
        )
    }

    /// A new-body Loft from state 50 to state 51 with the solid flag `solid`.
    fn new_body_loft(solid: Option<u8>) -> DesignParameterScope {
        let mut scope = DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#5",
            DesignFeatureKind::Loft,
            5,
        );
        scope
            .try_edit(|draft| {
                draft.history_state_id = Some(51);
                draft.previous_history_state_id = Some(50);
                draft.layout_fixture_tail();
            })
            .unwrap();
        let DesignScopePayloadMut::Loft(slot) = scope.payload_mut() else {
            panic!("loft scope");
        };
        *slot = Some(DesignLoftConstruction {
            operation: DesignExtrudeOperation::NewBody,
            operation_offset: 29,
            reference_target: None,
            section_records: Vec::new(),
            rail_groups: Vec::new(),
            closed_flag: None,
            solid_flag: solid.map(|value| DesignStoredFlag { value, offset: 57 }),
            merge_flag: None,
            first_condition: None,
            last_condition: None,
        });
        scope
    }

    #[test]
    fn a_stored_solid_flag_needs_no_history_for_the_form() {
        assert!(scope_needs_form_history(&new_body_loft(None)));
        assert!(scope_needs_form_history(&new_body_loft(Some(7))));
        assert!(!scope_needs_form_history(&new_body_loft(Some(0))));
        assert!(!scope_needs_form_history(&new_body_loft(Some(1))));
    }

    #[test]
    fn selective_compact_histories_retains_only_referenced_histories() {
        let h_move = make_history("f3d:BREP.move.smbh:asm-history#1", 11, 10);
        let h_combine = make_history("f3d:BREP.combine.smbh:asm-history#2", 21, 20);
        let h_unused = make_history("f3d:BREP.unused.smbh:asm-history#3", 31, 30);
        let h_ambiguous_a = make_history("f3d:BREP.ambig_a.smbh:asm-history#4", 41, 40);
        let h_ambiguous_b = make_history("f3d:BREP.ambig_b.smbh:asm-history#5", 41, 40);

        let mut move_scope = DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#1",
            DesignFeatureKind::MoveFace,
            1,
        );
        move_scope
            .try_edit(|draft| {
                draft.history_state_id = Some(11);
                draft.previous_history_state_id = Some(10);
                draft.layout_fixture_tail();
            })
            .unwrap();
        let DesignScopePayloadMut::MoveFace(slot) = move_scope.payload_mut() else {
            panic!("move_face scope");
        };
        *slot = Some(DesignMoveOperation::default());

        let mut combine_scope = DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#2",
            DesignFeatureKind::Combine,
            2,
        );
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

        let mut extrude_scope = DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#3",
            DesignFeatureKind::Extrude,
            3,
        );
        extrude_scope
            .try_edit(|draft| {
                draft.history_state_id = Some(31);
                draft.previous_history_state_id = Some(30);
                draft.layout_fixture_tail();
            })
            .unwrap();

        let h_loft = make_history("f3d:BREP.loft.smbh:asm-history#6", 51, 50);
        let loft_scope = new_body_loft(None);

        let mut ambiguous_move = DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#4",
            DesignFeatureKind::MoveFace,
            4,
        );
        ambiguous_move
            .try_edit(|draft| {
                draft.history_state_id = Some(41);
                draft.previous_history_state_id = Some(40);
                draft.layout_fixture_tail();
            })
            .unwrap();
        let DesignScopePayloadMut::MoveFace(slot) = ambiguous_move.payload_mut() else {
            panic!("ambiguous move_face scope");
        };
        *slot = Some(DesignMoveOperation::default());

        let mut records = Records {
            design_parameter_scopes: vec![
                move_scope.clone(),
                combine_scope,
                extrude_scope,
                ambiguous_move.clone(),
                loft_scope,
            ],
            histories: vec![
                h_move.clone(),
                h_combine.clone(),
                h_unused,
                h_ambiguous_a,
                h_ambiguous_b,
                h_loft.clone(),
            ],
            ..Default::default()
        };
        let scope_histories = HashMap::from([(
            move_scope.id.clone(),
            "f3d:BREP.move.smbh:asm-history#1".to_owned(),
        )]);
        records.compact_histories(&[], Some(&scope_histories));

        assert_eq!(records.body_slots.histories.len(), 6);
        assert_eq!(records.histories.len(), 3);
        assert_eq!(records.histories[0].id, h_move.id);
        assert_eq!(records.histories[1].id, h_combine.id);
        assert_eq!(records.histories[2].id, h_loft.id);
        assert!(records
            .body_slots
            .unique_history_with_states(41, 40)
            .is_none());
        assert_eq!(
            records.effective_scope_previous_history_state_id(&ambiguous_move),
            Some(40)
        );
    }
}
