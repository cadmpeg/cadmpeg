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
use crate::history::face_resolution::historical_brep_source;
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
use crate::records::mesh::DesignMeshFeature;
use crate::records::parameters::{DesignParameter, DesignParameterCompanion, DesignParameterOwner};
use crate::records::placement_construction::DesignPlacementConstruction;
use crate::records::sheet_metal_settings::DesignSheetMetalSettings;
use crate::records::sketch_geometry::{
    SketchCurveIdentity, SketchDerivation, SketchPoint, SketchSurface, SketchText,
};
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
#[derive(Default)]
pub(crate) struct BodySlotIndex {
    populated: bool,
    pub(super) histories: Vec<IndexedHistoryBodySlots>,
}

pub(super) struct IndexedHistoryBodySlots {
    pub(super) id: String,
    by_state_id: FastMap<i64, Option<usize>>,
    pub(super) states: Vec<IndexedStateBodySlots>,
}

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

    pub(super) fn unique_history_state_pair(
        &self,
        state_id: i64,
        previous_state_id: i64,
    ) -> Option<(&IndexedHistoryBodySlots, usize, usize)> {
        for require_direct in [true, false] {
            let mut matches = self.histories.iter().filter_map(|history| {
                history
                    .state_pair(state_id, previous_state_id, require_direct)
                    .map(|(state_idx, prev_idx)| (history, state_idx, prev_idx))
            });
            if let Some(first) = matches.next() {
                return matches.next().is_none().then_some(first);
            }
        }
        None
    }

    pub(super) fn find_by_id(&self, id: &str) -> Option<&IndexedHistoryBodySlots> {
        self.histories.iter().find(|history| history.id == id)
    }

    pub(super) fn unique_by_source(&self, blob: &str) -> Option<&IndexedHistoryBodySlots> {
        let mut matches = self.histories.iter().filter(|history| {
            historical_brep_source(&history.id)
                .is_some_and(|source| blob.strip_prefix("BREP.") == Some(source))
        });
        matches.next().filter(|_| matches.next().is_none())
    }

    pub(super) fn build(
        histories: &[AsmHistory],
        scopes: &[DesignParameterScope],
        groups: &[DesignConstructionOperandGroup],
        tail_nodes: Option<&[TailBodyNodes]>,
    ) -> Self {
        let mut indexed = Vec::with_capacity(histories.len());
        for history in histories {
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
            indexed.push(IndexedHistoryBodySlots {
                id: history.id.clone(),
                by_state_id,
                states: indexed_states,
            });
        }
        let mut out = Self {
            populated: true,
            histories: indexed,
        };
        if histories.is_empty() {
            return out;
        }
        let tail_scopes = match tail_nodes {
            Some([]) => None,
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
                Some(matched)
            }
            None => None,
        };
        for scope in scopes {
            let Some(state_id) = scope.history_state_id() else {
                continue;
            };
            let has_combine_nodes = scope.combine_operation().is_some_and(|combine| {
                combine.target_body_node.is_some()
                    || combine.tools.iter().any(|tool| tool.body_node.is_some())
            });
            let may_query_tails = match (tail_nodes, &tail_scopes) {
                (None, _) => true,
                (Some(_), _) if has_combine_nodes => true,
                (Some(_), Some(matched)) => native_stream(&scope.id)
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
        out
    }
}

fn scope_needs_full_histories(scope: &DesignParameterScope) -> bool {
    scope.combine_operation().is_some_and(|combine| {
        combine.keep_tools
            && combine.operation == crate::records::feature::combine::BooleanKind::Join
    }) || matches!(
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
            pub(super) body_slots: BodySlotIndex,
            /// Whether the document stores an ASM history.
            pub(super) stored_histories: bool,
            /// The native ids of the ASM history states that hold a body.
            /// The records of a merged archive name those of the root document.
            pub(crate) body_states: BTreeSet<String>,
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
                    histories,
                    body_slots: BodySlotIndex::default(),
                };
                records.compact_histories(&[]);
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
                    histories: native.asm_histories,
                    body_slots: BodySlotIndex::default(),
                }
            }
        }
    };
}

declare_records! {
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
    design_component_occurrences: DesignComponentOccurrence, |record| &record.id;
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
    /// Index tail-relevant history metadata and drop full `Vec<AsmHistory>`
    /// when `design_v11` scopes need neither MoveFace/OffsetFaces nor
    /// kept-tools Join Combine checks.
    pub(crate) fn compact_histories(&mut self, tail_nodes: &[TailBodyNodes]) {
        if !self.body_slots.is_populated() {
            self.body_slots = BodySlotIndex::build(
                &self.histories,
                &self.design_parameter_scopes,
                &self.design_construction_operand_groups,
                Some(tail_nodes),
            );
        }
        if !self.histories.is_empty()
            && !self
                .design_parameter_scopes
                .iter()
                .any(scope_needs_full_histories)
        {
            self.histories = Vec::new();
        }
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
