// SPDX-License-Identifier: Apache-2.0
//! Decode sketch derivation source selection groups and resolve their recipe
//! members against the sketch's entering ASM history state.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{BudgetExhausted, DecodeContext, View, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::{EdgeId, FaceId};

use super::body_closures::stable_ref;
use super::cache::SnapshotCache;
use super::face_operand_history::{
    bind_historical_recipe_reference_candidates, direct_face_recipe_candidates,
};
use super::face_recipe::{FaceRecipeIndex, MAX_FACE_RECIPE_MATCH_WORK};
use super::face_resolution::historical_brep_source;
use super::recipe_index::RecipeTopologyCache;
use super::reference_edge::primary_reference_common_edge;
use super::topology_cache::{TopologyQueryCache, VertexBoundaryIndex};
use super::vertex_recipes::{recipe_reference_common_vertex, vertex_recipe_candidate};
use crate::bytes::{is_guid_relaxed, lp_ascii_filtered_view, lp_utf16_bounded, take_reference};
use crate::container::ContainerScan;
use crate::design::decode::body_reference_tails::{decode_stream_selection_nodes, SelectionNodes};
use crate::design::decode::meta::{
    metadata_for_bulk_stream, scan_unambiguous_design_primary_frames,
};
use crate::design::decode::operands::construction_groups::{
    parse_construction_operand_group, ConstructionOperandGroupParse, RecordFrame,
};
use crate::design::decode::operands::face_operand_frames::{parse_face_operand, FaceOperandFrame};
use crate::design::decode::operands::recipe_operands::{
    parse_recipe_operand, parse_vertex_recipe, RecipeOperandTerminator,
};
use crate::design::decode::operands::recipe_structure::{
    edge_recipe_structure_within, RECIPE_SIDE_SEARCH_WORK,
};
use crate::design::sketch_project::{placement_frame, planar_curve};
use crate::design::unique;
use crate::history_records::states::unique_history_state;
use crate::history_records::{AsmHistoricalTopology, AsmHistory, FamilySlots};
use crate::ids::native_stream;
use crate::metastream::IndexedRecordOffsets;
use crate::records::decal::DesignRecordHeader;
use crate::records::dimensions::{reference_lanes, DesignRecipeReference};
use crate::records::entity_header::DesignFeatureTimeline;
use crate::records::feature::combine::DesignCombineBodyNode;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::feature::work_geometry::{DesignVertexRecipe, DesignVertexRecipeDraft};
use crate::records::recipes::{ConstructionRecipe, ConstructionRecipeKind};
use crate::records::sketch_geometry::{
    SketchCurveGeometry, SketchCurveIdentity, SketchDerivation, SketchDerivationAssumedSource,
    SketchDerivationEntityKind, SketchDerivationResolvedSource, SketchDerivationSketchEntityKind,
    SketchDerivationSketchSource, SketchPoint,
};
use crate::records::sketch_placement::DesignSketchPlacement;
use crate::records::topology::extrude_selection::DesignOperandRole;
use crate::records::topology::face::DesignFaceOperand;

mod solved_results;

use solved_results::{EdgeTraces, ResultPick, SolvedResults};

/// The recipe selection record type inside a sketch derivation source group.
const RECIPE_SELECTION_GUID: &str = "5662F619-2281-4AD9-93DC-1FCFDA1062E7";

/// The direct persistent selection record type inside a sketch derivation source group.
const DIRECT_SELECTION_GUID: &str = "5A1BF548-241F-46FD-9FB5-E4B05126EB9D";

/// The whole-body selection record type inside a sketch derivation source group.
const BODY_SELECTION_GUID: &str = "9716F783-676D-42E0-93F9-EBF273E7C035";

/// Auxiliary occurrence-path locator record type attached to `2CA5A1CD` groups.
const LOCATOR_TYPE_GUID: &str = "2E3AC990-483D-4A55-8662-C064B976A957";

/// `EntityTracking` carrier GUID for a direct sketch point pick.
const CARRIER_POINT_GUID: &str = "994C518A-A831-400A-B7C7-16DAC55F4F1C";

/// `EntityTracking` carrier GUID for a direct sketch line pick.
const CARRIER_LINE_GUID: &str = "50AEE8B4-9456-4DD7-847D-6F6C909BBB9D";

/// `EntityTracking` carrier GUID for a direct sketch arc/circle pick.
const CARRIER_ARC_GUID: &str = "B0B3FA59-C374-444F-B424-24AA5DE41645";

/// `EntityTracking` carrier GUID for a direct sketch spline/NURBS curve pick.
const CARRIER_SPLINE_GUID: &str = "2319971D-8E07-441A-8F16-11C8F6F862D4";

/// `EntityTracking` wrapper GUID pointing to a sketch point or curve identity.
const TRACKING_WRAPPER_GUID: &str = "CB4F4CC2-9D6F-48BA-9B1F-20C1992C9C9C";

/// Sketch point identity GUID carrying `(owner_sketch_ref, persistent_id)`.
const POINT_IDENTITY_GUID: &str = "D95DBAC0-238B-4429-A0AD-4AE5BEE79ADF";

/// Sketch curve identity GUID carrying `(0, owner_sketch_ref, primary_id, secondary_id)`.
const CURVE_IDENTITY_GUID: &str = "E2CEFD18-D755-4E09-8E7F-953A2F6D43F8";

/// Role code stored on projection/include sketch derivation source groups.
const DERIVATION_PROJECT_ROLE: u64 = 0x0000_0081_0000_0000;

/// Inputs needed to decode and resolve sketch derivation sources.
pub(crate) struct SourceResolutionInputs<'a> {
    pub(crate) scopes: &'a [DesignParameterScope],
    pub(crate) timelines: &'a [DesignFeatureTimeline],
    pub(crate) headers: &'a [DesignRecordHeader],
    pub(crate) recipes: &'a [ConstructionRecipe],
    pub(crate) histories: &'a [AsmHistory],
    pub(crate) scope_histories: &'a HashMap<String, String>,
    pub(crate) sketch_points: &'a [SketchPoint],
    pub(crate) sketch_curves: &'a [SketchCurveIdentity],
    pub(crate) placements: &'a [DesignSketchPlacement],
    /// The ids of the placements that measure from the foot of the design
    /// origin.
    pub(crate) foot_origin: &'a BTreeSet<String>,
    /// The linear tolerance of the document, in millimetres.
    pub(crate) linear_tolerance: f64,
}

/// Resolve every sketch derivation whose source selection group is a complete
/// `2CA5A1CD` record carrying one supported member:
/// - a `5662F619` recipe member that uniquely names a live face, edge, or
///   vertex in the sketch's entering ASM history state, first in the history of
///   the body whose browser node the member names. A match elsewhere is stored
///   as assumed;
/// - a `9716F783` whole-body selection member whose single browser node names
///   a strictly preceding feature that inserted one live body in the sketch's
///   entering ASM history state;
/// - a `5A1BF548` direct persistent selection member whose `EntityTracking`
///   carrier uniquely names a point or curve of a strictly preceding sketch.
///
/// A recipe member that names no single entity in any history gives an assumed
/// source where the solved results select one entity that it admits.
///
/// Derivations whose owning sketch is unordered, has no preceding
/// history-bearing feature (for B-rep sources), or uses an unsupported selection
/// record type stay untouched.
pub(crate) fn resolve_sketch_derivation_sources(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    derivations: &mut [SketchDerivation],
    inputs: &SourceResolutionInputs<'_>,
) -> Result<(), CodecError> {
    enum JobKind<'r> {
        Body {
            creator_bound: Option<&'r str>,
            creator_state: i64,
        },
        Recipe {
            bytes: &'r [u8],
            offsets: Arc<IndexedRecordOffsets>,
            stream: &'r str,
            scope: &'r DesignParameterScope,
            group_record_index: u32,
            member_header: &'r DesignRecordHeader,
            member_end: u64,
            first_kind: ConstructionRecipeKind,
        },
    }
    struct PreparedJob<'r> {
        derivation_index: usize,
        member_index: u32,
        primary: Option<(usize, usize)>,
        /// The history of the last scope before the sketch, where `primary`
        /// is in another one.
        entering: Option<usize>,
        /// The state of the body that a recipe selection names, as a history
        /// index and a state index.
        body_state: Option<(usize, usize)>,
        /// The flag byte of a recipe selection.
        flag: bool,
        siblings: Vec<(usize, usize)>,
        /// Whether each history gives one entering state.
        states_known: bool,
        compact_occurrence_records: Option<Vec<u32>>,
        kind: JobKind<'r>,
        results: Option<SolvedResults>,
    }
    fn eval_job<'a>(
        local_ctx: &DecodeContext<'_>,
        (history_index, history): (usize, &AsmHistory),
        state_id: i64,
        topology: &'a AsmHistoricalTopology,
        job: &PreparedJob<'_>,
        recipes: &[ConstructionRecipe],
        caches: &mut SketchDerivationCaches<'a>,
    ) -> EvalOutcome {
        let hit = |(entity_kind, slot)| SourceHit {
            history_index,
            entity_kind,
            state_id,
            slot,
        };
        match &job.kind {
            JobKind::Body {
                creator_bound,
                creator_state,
            } => Ok(
                resolve_body_slot_in_state(*creator_bound, *creator_state, history, topology)
                    .map(|slot| Finding::Stated(hit((SketchDerivationEntityKind::Body, slot)))),
            ),
            JobKind::Recipe {
                bytes,
                offsets,
                stream,
                scope,
                group_record_index,
                member_header,
                member_end,
                first_kind,
            } => {
                let recipe_member = RecipeMember {
                    bytes,
                    offsets,
                    stream,
                    scope,
                    group_record_index: *group_record_index,
                    member_header,
                    member_end: *member_end,
                    first_kind: *first_kind,
                    recipes,
                };
                resolve_recipe_member(
                    local_ctx,
                    recipe_member,
                    job.results.as_ref(),
                    topology,
                    caches,
                )
                .map(|found| found.map(|found| found.map(hit)))
            }
        }
    }

    if derivations.is_empty() {
        return Ok(());
    }
    let headers_by_key: HashMap<(&str, u32), &DesignRecordHeader> = inputs
        .headers
        .iter()
        .filter_map(|header| Some(((native_stream(&header.id)?, header.record_index), header)))
        .collect();
    let scopes_by_key: HashMap<(&str, u32), &DesignParameterScope> = inputs
        .scopes
        .iter()
        .filter_map(|scope| Some(((native_stream(&scope.id)?, scope.record_index), scope)))
        .collect();
    let source_ordinals =
        crate::design::features::ordinals(inputs.scopes, inputs.timelines).positions;
    let history_scopes_by_stream = history_scopes_by_stream(inputs.scopes, &source_ordinals);
    let entering_states =
        sketch_entering_states(inputs.scopes, &source_ordinals, &history_scopes_by_stream);
    let histories_by_id: HashMap<&str, usize> = inputs
        .histories
        .iter()
        .enumerate()
        .map(|(index, history)| (history.id.as_str(), index))
        .collect();
    let history_ptr_indices: HashMap<*const AsmHistory, usize> = inputs
        .histories
        .iter()
        .enumerate()
        .map(|(index, history)| (std::ptr::from_ref(history), index))
        .collect();
    let unique_state_index = |history_index: usize, state_id: i64| -> Option<usize> {
        let history = inputs.histories.get(history_index)?;
        let mut matches = history
            .states()
            .iter()
            .enumerate()
            .filter(|(_, state)| state.state_id == state_id);
        let (index, _) = matches.next()?;
        matches.next().is_none().then_some(index)
    };

    // The history and the state that a scope commits: the one that the scope
    // binds, else the one that stores the state id alone.
    let state_of = |scope_id: &str, state_id: i64| -> Option<(usize, usize)> {
        let bound = inputs
            .scope_histories
            .get(scope_id)
            .and_then(|history_id| histories_by_id.get(history_id.as_str()).copied())
            .and_then(|history_index| {
                Some((history_index, unique_state_index(history_index, state_id)?))
            });
        bound.or_else(|| {
            let (history, state) = unique_history_state(inputs.histories, state_id)?;
            let history_index = *history_ptr_indices.get(&std::ptr::from_ref(history))?;
            let state_index = history
                .states()
                .iter()
                .position(|candidate| std::ptr::eq(candidate, state))?;
            Some((history_index, state_index))
        })
    };

    // Whether a scope can commit the state to the history: the history stores
    // the state id, and the scope binds no other history.
    let can_commit_to = |history_index: usize, scope_id: &str, state_id: i64| -> bool {
        let bound = inputs
            .scope_histories
            .get(scope_id)
            .and_then(|history_id| histories_by_id.get(history_id.as_str()));
        bound.is_none_or(|bound| *bound == history_index)
            && inputs.histories[history_index]
                .states()
                .iter()
                .any(|state| state.state_id == state_id)
    };
    // Whether the source of a recipe is a match outside the state of the body
    // that its selection names, or the selection sets its flag byte. A single
    // history leaves no choice.
    let history_assumed = |job: &PreparedJob<'_>, history_index: usize, state_id: i64| -> bool {
        let named = job.body_state.is_some_and(|(body_history, body_state)| {
            body_history == history_index
                && inputs.histories[body_history].states()[body_state].state_id == state_id
        });
        matches!(job.kind, JobKind::Recipe { .. })
            && inputs.histories.len() > 1
            && (job.flag || !named)
    };

    let results = ResultRecords::new(inputs);
    let mut recipes_by_stream: HashMap<&str, Vec<&ConstructionRecipe>> = HashMap::new();
    for recipe in inputs.recipes {
        if let Some(stream) = native_stream(&recipe.id) {
            recipes_by_stream.entry(stream).or_default().push(recipe);
        }
    }
    for list in recipes_by_stream.values_mut() {
        list.sort_by_key(|recipe| recipe.byte_offset);
    }

    let mut points_by_owner_pid: HashMap<(&str, u32, u64), Option<&SketchPoint>> = HashMap::new();
    for point in inputs.sketch_points {
        let (Some(stream), Some(owner), Some(pid)) = (
            native_stream(&point.id),
            point.owner_reference,
            point.persistent_id(),
        ) else {
            continue;
        };
        points_by_owner_pid
            .entry((stream, owner, pid))
            .and_modify(|slot| *slot = None)
            .or_insert(Some(point));
    }
    let mut curves_by_owner_id: HashMap<(&str, u32, u64, u64), Option<&SketchCurveIdentity>> =
        HashMap::new();
    let mut curves_by_owner_record: HashMap<(&str, u32, u32), Option<&SketchCurveIdentity>> =
        HashMap::new();
    for curve in inputs.sketch_curves {
        let (Some(stream), Some(owner)) = (native_stream(&curve.id), curve.owner_reference) else {
            continue;
        };
        curves_by_owner_id
            .entry((stream, owner, curve.primary_id.get(), curve.secondary_id))
            .and_modify(|slot| *slot = None)
            .or_insert(Some(curve));
        curves_by_owner_record
            .entry((stream, owner, curve.record_index))
            .and_modify(|slot| *slot = None)
            .or_insert(Some(curve));
    }

    let mut offsets_cache: HashMap<&str, Option<Arc<IndexedRecordOffsets>>> = HashMap::new();
    let mut primary_by_key_cache: HashMap<&str, HashMap<u32, String>> = HashMap::new();
    let mut meta_types_cache: HashMap<&str, Option<Vec<(String, u32)>>> = HashMap::new();
    let mut body_nodes_cache: HashMap<&str, HashMap<u64, SelectionNodes>> = HashMap::new();
    let mut jobs: Vec<PreparedJob<'_>> = Vec::new();

    for (derivation_index, derivation) in derivations.iter_mut().enumerate() {
        derivation.resolved_source = None;
        derivation.resolved_sketch_source = None;
        derivation.sibling_candidates.clear();
        derivation.sibling_occurrence_records.clear();
        derivation.assumed_source = None;
        let Some(derivation_stream) = native_stream(&derivation.id) else {
            continue;
        };
        let Some(&scope) = scopes_by_key.get(&(derivation_stream, derivation.sketch_reference))
        else {
            continue;
        };
        let Some(stream) = native_stream(&scope.id) else {
            continue;
        };
        if scope.kind() != DesignFeatureKind::Sketch {
            continue;
        }
        let Some(&sketch_ordinal) = source_ordinals.get(&(stream, derivation.sketch_reference))
        else {
            continue;
        };
        let Some(&source_header) = headers_by_key.get(&(stream, derivation.source_reference))
        else {
            continue;
        };
        let Some(entry) = scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, stream)
        else {
            continue;
        };
        let bytes = scan.entry_bytes(&entry.name)?;
        let frame = RecordFrame::from(source_header);
        let ConstructionOperandGroupParse::Complete(group) =
            parse_construction_operand_group(bytes, scope, 0, &frame)
        else {
            continue;
        };
        if group.scope_record_index != derivation.sketch_reference
            || !(group.role().raw() == DERIVATION_PROJECT_ROLE
                || group.role() == DesignOperandRole::FACES)
        {
            continue;
        }
        let [member] = group.members() else {
            continue;
        };
        let member_index = member.value;
        let Some(&member_header) = headers_by_key.get(&(stream, member_index)) else {
            continue;
        };
        if !primary_by_key_cache.contains_key(stream) {
            let mut by_id = HashMap::new();
            if let Ok(Some(meta)) = metadata_for_bulk_stream(scan, &entry.name) {
                if let Ok(frames) = scan_unambiguous_design_primary_frames(scan, &entry.name, &meta)
                {
                    for frame in frames {
                        if let Ok(idx) = u32::try_from(frame.entity_id) {
                            by_id.insert(idx, frame.design_type.type_guid.as_str().to_owned());
                        }
                    }
                }
            }
            primary_by_key_cache.insert(stream, by_id);
        }
        let Some(member_guid) = primary_by_key_cache
            .get(stream)
            .and_then(|by_id| by_id.get(&member_index))
        else {
            continue;
        };

        if member_guid.eq_ignore_ascii_case(DIRECT_SELECTION_GUID) {
            let offsets = offsets_cache
                .entry(stream)
                .or_insert_with(|| Some(Arc::new(IndexedRecordOffsets::build(bytes))));
            let Some(offsets) = offsets.as_deref() else {
                continue;
            };
            let meta_types = meta_types_cache.entry(stream).or_insert_with(|| {
                let meta = metadata_for_bulk_stream(scan, &entry.name).ok()??;
                Some(
                    meta.types
                        .iter()
                        .map(|t| (t.type_guid.as_str().to_owned(), t.version))
                        .collect(),
                )
            });
            let Some(meta_types) = meta_types.as_deref() else {
                continue;
            };
            if let Some((entity_kind, record_id, owner_sketch_reference)) =
                resolve_direct_selection_member(
                    &DirectSelectionContext {
                        bytes,
                        offsets,
                        meta_types,
                        stream,
                        source_ordinals: &source_ordinals,
                        points_by_owner_pid: &points_by_owner_pid,
                        curves_by_owner_id: &curves_by_owner_id,
                        curves_by_owner_record: &curves_by_owner_record,
                    },
                    member_header,
                    derivation.sketch_reference,
                    sketch_ordinal,
                )
            {
                derivation.resolved_sketch_source = Some(SketchDerivationSketchSource {
                    member_record_index: member_index,
                    entity_kind,
                    record_id,
                    owner_sketch_reference,
                });
            }
            continue;
        }

        if inputs.histories.is_empty() {
            continue;
        }
        let Some(&(preceding_scope_id, state_id)) =
            entering_states.get(&(stream, derivation.sketch_reference))
        else {
            continue;
        };
        let primary = state_of(preceding_scope_id, state_id);
        let selection = body_nodes_cache
            .entry(stream)
            .or_insert_with(|| {
                metadata_for_bulk_stream(scan, &entry.name)
                    .ok()
                    .flatten()
                    .and_then(|meta| decode_stream_selection_nodes(&meta, bytes).ok())
                    .unwrap_or_default()
            })
            .get(&u64::from(member_index));
        let flag = selection.is_some_and(|selection| selection.flag);
        let node = selection.and_then(|selection| {
            <[DesignCombineBodyNode; 1]>::try_from(selection.nodes.as_slice()).ok()
        });
        let body_state = node
            .filter(|_| member_guid.eq_ignore_ascii_case(RECIPE_SELECTION_GUID))
            .and_then(|[node]| {
                scopes_by_key
                    .get(&(stream, node.creating_scope_record_index))
                    .copied()
            })
            .and_then(|creator| state_of(&creator.id, creator.history_state_id()?))
            .and_then(|(history_index, _)| {
                last_state_in_history(
                    history_scopes_by_stream.get(stream).map(Vec::as_slice),
                    sketch_ordinal,
                    history_index,
                    state_of,
                    |scope_id, state_id| can_commit_to(history_index, scope_id, state_id),
                )
            });
        let entering_known = primary.is_some();
        let (primary, entering) = named_history_first(primary, body_state);
        let (mut siblings, siblings_known) = if inputs.histories.len() > 1 {
            preceding_sibling_history_state_indices(
                history_scopes_by_stream.get(stream).map(Vec::as_slice),
                sketch_ordinal,
                primary.map(|(history_index, _)| history_index),
                inputs.scope_histories,
                &histories_by_id,
                inputs.histories,
            )
        } else {
            (Vec::new(), true)
        };
        let states_known = entering_known && siblings_known;
        if let Some(entering) = entering {
            siblings.retain(|(history_index, _)| *history_index != entering.0);
            siblings.insert(0, entering);
        }

        if member_guid.eq_ignore_ascii_case(BODY_SELECTION_GUID) {
            let Some([node]) = node else {
                continue;
            };
            let Some(&creator) = scopes_by_key.get(&(stream, node.creating_scope_record_index))
            else {
                continue;
            };
            let Some(&creator_ordinal) =
                source_ordinals.get(&(stream, node.creating_scope_record_index))
            else {
                continue;
            };
            if creator_ordinal >= sketch_ordinal {
                continue;
            }
            let Some(creator_state) = creator.history_state_id() else {
                continue;
            };
            let creator_bound = inputs.scope_histories.get(&creator.id).map(String::as_str);
            let compact_occurrence_records = if siblings.len() >= 2 {
                compact_aux_occurrence_records(
                    AuxLocatorContext {
                        scan,
                        entry_name: &entry.name,
                        bytes,
                        stream,
                        expected_scope_record_index: group.scope_record_index,
                    },
                    &group.frame.auxiliary_records,
                    &mut offsets_cache,
                    &mut meta_types_cache,
                )
            } else {
                None
            };
            let compact_occurrence_records =
                compact_occurrence_records.map(|locators| locators.occurrences);
            jobs.push(PreparedJob {
                derivation_index,
                member_index,
                primary,
                entering: entering.map(|(history_index, _)| history_index),
                body_state,
                flag,
                siblings,
                states_known,
                compact_occurrence_records,
                kind: JobKind::Body {
                    creator_bound,
                    creator_state,
                },
                results: None,
            });
            continue;
        }

        if !member_guid.eq_ignore_ascii_case(RECIPE_SELECTION_GUID) {
            continue;
        }
        let Some(stream_recipes) = recipes_by_stream.get(stream) else {
            continue;
        };
        let offsets = offsets_cache
            .entry(stream)
            .or_insert_with(|| Some(Arc::new(IndexedRecordOffsets::build(bytes))));
        let Some(offsets) = offsets.as_ref().map(Arc::clone) else {
            continue;
        };
        let Some((recipe_rec_offset, member_limit)) =
            recipe_record_bounds(&offsets, member_header, bytes.len())
        else {
            continue;
        };
        let lo = stream_recipes.partition_point(|recipe| recipe.byte_offset <= recipe_rec_offset);
        let Some(first_recipe) = stream_recipes
            .get(lo)
            .filter(|recipe| recipe.byte_offset < member_limit)
        else {
            continue;
        };
        let results = results.of(stream, derivation)?;
        let locators = if siblings.len() >= 2 || results.is_some() {
            compact_aux_occurrence_records(
                AuxLocatorContext {
                    scan,
                    entry_name: &entry.name,
                    bytes,
                    stream,
                    expected_scope_record_index: group.scope_record_index,
                },
                &group.frame.auxiliary_records,
                &mut offsets_cache,
                &mut meta_types_cache,
            )
        } else {
            None
        };
        let results = placed_results(results, locators.as_ref());
        let compact_occurrence_records = locators.map(|locators| locators.occurrences);
        jobs.push(PreparedJob {
            derivation_index,
            member_index,
            primary,
            entering: entering.map(|(history_index, _)| history_index),
            body_state,
            flag,
            siblings,
            states_known,
            compact_occurrence_records,
            kind: JobKind::Recipe {
                bytes,
                offsets,
                stream,
                scope,
                group_record_index: group.record_index,
                member_header,
                member_end: member_limit,
                first_kind: first_recipe.kind,
            },
            results,
        });
    }

    if jobs.is_empty() {
        return Ok(());
    }

    let primary_requests: Vec<(usize, usize, usize)> = jobs
        .iter()
        .enumerate()
        .filter_map(|(job_idx, job)| {
            let (history_index, state_index) = job.primary?;
            Some((history_index, state_index, job_idx))
        })
        .collect();
    let primary_batches = super::binding_histories::visit_histories_with_topology_ctx(
        ctx,
        inputs.histories,
        primary_requests,
        true,
        |local_ctx,
         all,
         history_index,
         state_index,
         topology,
         group,
         out: &mut Vec<(usize, EvalOutcome)>| {
            let history = &all[history_index];
            let state_id = history.states()[state_index].state_id;
            let mut caches = SketchDerivationCaches::default();
            for &&job_idx in group {
                let outcome = eval_job(
                    local_ctx,
                    (history_index, history),
                    state_id,
                    topology,
                    &jobs[job_idx],
                    inputs.recipes,
                    &mut caches,
                );
                out.push((job_idx, outcome));
            }
        },
    );
    let mut primary_outcomes: Vec<Option<EvalOutcome>> = (0..jobs.len()).map(|_| None).collect();
    for (job_idx, outcome) in primary_batches.into_iter().flatten() {
        primary_outcomes[job_idx] = Some(outcome);
    }
    let first_primary_error = primary_outcomes
        .iter()
        .position(|outcome| matches!(outcome, Some(Err(_))));

    let mut sibling_outcomes: HashMap<usize, Vec<(usize, EvalOutcome)>> = HashMap::new();
    if inputs.histories.len() > 1 {
        let sibling_requests: Vec<(usize, usize, (usize, usize))> = jobs
            .iter()
            .enumerate()
            .filter(|(job_idx, job)| {
                first_primary_error.is_none_or(|err_idx| *job_idx < err_idx)
                    && reads_siblings(primary_outcomes[*job_idx].as_ref())
                    && !job.siblings.is_empty()
            })
            .flat_map(|(job_idx, job)| {
                job.siblings
                    .iter()
                    .enumerate()
                    .map(move |(sib_rank, &(h, s))| (h, s, (job_idx, sib_rank)))
            })
            .collect();
        if !sibling_requests.is_empty() {
            let sibling_batches = super::binding_histories::visit_histories_with_topology_ctx(
                ctx,
                inputs.histories,
                sibling_requests,
                true,
                |local_ctx,
                 all,
                 history_index,
                 state_index,
                 topology,
                 group,
                 out: &mut Vec<(usize, usize, EvalOutcome)>| {
                    let history = &all[history_index];
                    let state_id = history.states()[state_index].state_id;
                    let mut caches = SketchDerivationCaches::default();
                    for &&(job_idx, sib_rank) in group {
                        let outcome = eval_job(
                            local_ctx,
                            (history_index, history),
                            state_id,
                            topology,
                            &jobs[job_idx],
                            inputs.recipes,
                            &mut caches,
                        );
                        out.push((job_idx, sib_rank, outcome));
                    }
                },
            );
            for (job_idx, sib_rank, outcome) in sibling_batches.into_iter().flatten() {
                sibling_outcomes
                    .entry(job_idx)
                    .or_default()
                    .push((sib_rank, outcome));
            }
        }
    }

    for (job_idx, (job, primary_outcome)) in jobs.iter().zip(primary_outcomes).enumerate() {
        let mut read = Vec::new();
        read.extend(primary_outcome.transpose()?);
        if let Some(mut candidates) = sibling_outcomes.remove(&job_idx) {
            candidates.sort_unstable_by_key(|(sib_rank, _)| *sib_rank);
            for (_, outcome) in candidates {
                read.push(outcome?);
            }
        }
        let states = job.states_known.then_some(1 + job.siblings.len());
        let findings = state_findings(read, states);
        let source = |hit: SourceHit| SketchDerivationResolvedSource {
            member_record_index: job.member_index,
            state_id: hit.state_id,
            brep_source: historical_brep_source(&inputs.histories[hit.history_index].id)
                .map(str::to_owned),
            entity_kind: hit.entity_kind,
            slot: hit.slot,
            history_assumed: history_assumed(job, hit.history_index, hit.state_id),
        };
        let derivation = &mut derivations[job.derivation_index];
        match choose_source(findings, job.entering) {
            SourceChoice::Stated(hit) => derivation.resolved_source = Some(source(hit)),
            SourceChoice::Candidates(hits) => {
                if let Some(occurrence_records) = job.compact_occurrence_records.clone() {
                    derivation.sibling_candidates = hits.into_iter().map(source).collect();
                    derivation.sibling_occurrence_records = occurrence_records;
                }
            }
            SourceChoice::Assumed(hit) => {
                derivation.assumed_source = Some(SketchDerivationAssumedSource {
                    source: source(hit),
                    occurrence_records: job.compact_occurrence_records.clone().unwrap_or_default(),
                });
            }
            SourceChoice::Native => {}
        }
    }
    Ok(())
}

type EvalOutcome = Result<Option<Finding<SourceHit>>, CodecError>;

/// Whether the other histories count after the primary state gave `outcome`.
fn reads_siblings(outcome: Option<&EvalOutcome>) -> bool {
    !matches!(outcome, Some(Ok(Some(Finding::Stated(_))) | Err(_)))
}

/// The findings of the entering states of one derivation. `read` holds one
/// item for each state that was read, and `states` is the number of entering
/// states, `None` where a history gives no single one. A state that was not
/// read leaves the comparison open.
fn state_findings(
    read: Vec<Option<Finding<SourceHit>>>,
    states: Option<usize>,
) -> Vec<Finding<SourceHit>> {
    let unread = states != Some(read.len());
    read.into_iter()
        .flatten()
        .chain(unread.then_some(Finding::Open))
        .collect()
}

/// What one model state gives for a source selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Finding<T> {
    /// The selection record names one entity.
    Stated(T),
    /// The selection record names no single entity, and one entity that it
    /// admits projects to the solved results.
    Assumed(T),
    /// The selection record names no single entity, and the solved results do
    /// not settle one.
    Open,
}

impl<T> Finding<T> {
    fn map<U>(self, change: impl FnOnce(T) -> U) -> Finding<U> {
        match self {
            Self::Stated(item) => Finding::Stated(change(item)),
            Self::Assumed(item) => Finding::Assumed(change(item)),
            Self::Open => Finding::Open,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SourceHit {
    history_index: usize,
    entity_kind: SketchDerivationEntityKind,
    state_id: i64,
    slot: i64,
}

/// The source of a derivation over the model states of all histories.
#[derive(Debug, PartialEq, Eq)]
enum SourceChoice {
    Stated(SourceHit),
    /// The entities that the selection record names in several histories.
    Candidates(Vec<SourceHit>),
    Assumed(SourceHit),
    Native,
}

/// The source that `findings` give, with the history `entering` before the
/// others. A source from the solved results counts only where the selection
/// record names no entity in any history and the solved results settle the same
/// question in each history.
fn choose_source(findings: Vec<Finding<SourceHit>>, entering: Option<usize>) -> SourceChoice {
    let open = findings.contains(&Finding::Open);
    let mut stated = Vec::new();
    let mut assumed = Vec::new();
    for finding in findings {
        match finding {
            Finding::Stated(hit) => stated.push(hit),
            Finding::Assumed(hit) => assumed.push(hit),
            Finding::Open => {}
        }
    }
    if let Some(only) = one_match(&stated, entering) {
        return SourceChoice::Stated(only);
    }
    match (stated.as_slice(), assumed.as_slice()) {
        ([], [only]) if !open => SourceChoice::Assumed(*only),
        ([], _) => SourceChoice::Native,
        _ => SourceChoice::Candidates(stated),
    }
}

/// The records that place and state the results of the projections.
struct ResultRecords<'a> {
    placements: HashMap<(&'a str, u32), Option<&'a DesignSketchPlacement>>,
    foot_origin: &'a BTreeSet<String>,
    linear_tolerance: f64,
    /// The owner of each point record; `None` where it states none, and where
    /// two records share the key.
    points: HashMap<(&'a str, u32), Option<u32>>,
    curves: HashMap<(&'a str, u32), Option<&'a SketchCurveIdentity>>,
}

impl<'a> ResultRecords<'a> {
    fn new(inputs: &SourceResolutionInputs<'a>) -> Self {
        Self {
            placements: unique(inputs.placements.iter().filter_map(|placement| {
                Some((
                    (native_stream(&placement.id)?, placement.scope_record_index?),
                    placement,
                ))
            })),
            foot_origin: inputs.foot_origin,
            linear_tolerance: inputs.linear_tolerance,
            points: unique(inputs.sketch_points.iter().filter_map(|point| {
                Some((
                    (native_stream(&point.id)?, point.record_index),
                    point.owner_reference,
                ))
            }))
            .into_iter()
            .map(|(key, owner)| (key, owner.flatten()))
            .collect(),
            curves: unique(inputs.sketch_curves.iter().filter_map(|curve| {
                Some(((native_stream(&curve.id)?, curve.record_index), curve))
            })),
        }
    }

    /// The solved results of a projection onto the sketch plane. `None` for
    /// another operation, and where a result is not a point, a line, an arc or
    /// a circle of the sketch.
    fn of(
        &self,
        stream: &str,
        derivation: &SketchDerivation,
    ) -> Result<Option<SolvedResults>, CodecError> {
        if !derivation.projects_onto_sketch_plane() {
            return Ok(None);
        }
        let Some(placement) = self
            .placements
            .get(&(stream, derivation.sketch_reference))
            .copied()
            .flatten()
        else {
            return Ok(None);
        };
        let Some(frame) = placement_frame(placement, self.foot_origin.contains(&placement.id))
        else {
            return Ok(None);
        };
        let Ok(sketch) = u32::try_from(placement.entity_id.suffix()) else {
            return Ok(None);
        };
        let mut curves = Vec::new();
        for record_index in derivation.results.iter().flatten() {
            if let Some(owner) = self.points.get(&(stream, *record_index)) {
                if *owner != Some(sketch) {
                    return Ok(None);
                }
                continue;
            }
            let Some(curve) = self
                .curves
                .get(&(stream, *record_index))
                .copied()
                .flatten()
                .filter(|curve| {
                    curve.owner_reference == Some(sketch)
                        && matches!(
                            curve.geometry,
                            Some(
                                SketchCurveGeometry::Line { .. } | SketchCurveGeometry::Arc { .. }
                            )
                        )
                })
            else {
                return Ok(None);
            };
            let Some(geometry) = planar_curve(curve, self.linear_tolerance)? else {
                return Ok(None);
            };
            curves.push(geometry);
        }
        Ok(SolvedResults::new(&frame, &curves))
    }
}

/// Resolve a whole-body selection's creating scope state to one live body slot
/// in the sketch's entering topology, respecting any bound history on the
/// creating scope and rejecting multi-body insertions or dead bodies.
fn resolve_body_slot_in_state(
    creator_bound: Option<&str>,
    creator_state: i64,
    history: &AsmHistory,
    topology: &AsmHistoricalTopology,
) -> Option<i64> {
    if creator_bound.is_some_and(|bound| bound != history.id.as_str()) {
        return None;
    }
    let mut matches = history
        .states()
        .iter()
        .filter(|state| state.state_id == creator_state);
    let state = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    let &[slot] = state
        .transition
        .as_ref()?
        .topology
        .bodies
        .inserted
        .as_slice()
    else {
        return None;
    };
    topology.bodies.contains(&slot).then_some(slot)
}

/// Locate the unique indexed header frame for `record_index` whose class tag
/// resolves in `meta_types` to `(expected_guid, expected_version)`.
fn unique_typed_frame(
    offsets: &IndexedRecordOffsets,
    meta_types: &[(String, u32)],
    bytes_len: usize,
    record_index: u32,
    expected_guid: &str,
    expected_version: u32,
) -> Option<(usize, usize)> {
    let mut found = None;
    for &start in offsets.offsets(record_index) {
        let ordinal = offsets
            .header_at(start)?
            .design_class_tag()?
            .dynamic_ordinal()?;
        let (guid, version) = meta_types.get(ordinal)?;
        if *version == expected_version && guid.eq_ignore_ascii_case(expected_guid) {
            if found.is_some() {
                return None;
            }
            let end = offsets
                .next_offset(start.checked_add(11)?)
                .unwrap_or(bytes_len);
            found = Some((start, end));
        }
    }
    found
}

/// Parse the local `EntityTracking` carrier record index from a `5A1BF548` v1
/// direct persistent selection frame.
fn parse_direct_selection_carrier_ref(
    bytes: &[u8],
    member_header: &DesignRecordHeader,
) -> Option<u32> {
    let start = usize::try_from(member_header.byte_offset).ok()?;
    let (tag, after_tag) = lp_ascii_filtered_view(bytes, start, 3..=3, u8::is_ascii_digit)?;
    if tag != member_header.class_tag.as_str() {
        return None;
    }
    if View::u32_le_at(bytes, after_tag) != Some(member_header.record_index) {
        return None;
    }
    let mut cursor = after_tag.checked_add(4)?;
    if bytes.get(cursor..cursor.checked_add(10)?)? != [0; 10] {
        return None;
    }
    cursor = cursor.checked_add(10)?;
    let nested = take_reference(bytes, &mut cursor)?.into_local()?.0;
    if !matches!(
        nested.checked_sub(u64::from(member_header.record_index)),
        Some(2 | 3)
    ) {
        return None;
    }
    if View::u32_le_at(bytes, cursor) != Some(1) {
        return None;
    }
    cursor = cursor.checked_add(4)?;
    let (asset_id, after_asset) = lp_utf16_bounded(bytes, cursor, 1..=256)?;
    let (context_text, after_context) = lp_utf16_bounded(bytes, after_asset, 1..=256)?;
    let context_id = context_text
        .strip_prefix('{')
        .and_then(|rest| rest.strip_suffix('}'))
        .unwrap_or(context_text.as_str());
    if !is_guid_relaxed(&asset_id) || !is_guid_relaxed(context_id) {
        return None;
    }
    cursor = after_context;
    // Two GUIDs, serialization form 0, count 1.
    let tag_two = View::u32_le_at(bytes, cursor)?;
    let form = View::u32_le_at(bytes, cursor.checked_add(4)?)?;
    let one = View::u32_le_at(bytes, cursor.checked_add(8)?)?;
    if tag_two != 2 || form != 0 || one != 1 {
        return None;
    }
    cursor = cursor.checked_add(12)?;
    let target = take_reference(bytes, &mut cursor)?.into_local()?.0;
    u32::try_from(target).ok()
}

/// Decoded identity target inside a `CB4F4CC2` wrapper record.
enum TrackingIdentity {
    Point {
        owner: u32,
        persistent_id: u64,
    },
    Curve {
        owner: u32,
        primary_id: u64,
        secondary_id: u64,
    },
}

fn parse_point_identity(
    bytes: &[u8],
    offsets: &IndexedRecordOffsets,
    meta_types: &[(String, u32)],
    record_index: u32,
) -> Option<TrackingIdentity> {
    let (start, _) = unique_typed_frame(
        offsets,
        meta_types,
        bytes.len(),
        record_index,
        POINT_IDENTITY_GUID,
        0,
    )?;
    if bytes.get(start.checked_add(11)?..start.checked_add(21)?)? != [0; 10] {
        return None;
    }
    let owner = View::u64_le_at(bytes, start.checked_add(21)?)?;
    let persistent_id = View::u64_le_at(bytes, start.checked_add(29)?)?;
    Some(TrackingIdentity::Point {
        owner: u32::try_from(owner).ok()?,
        persistent_id,
    })
}

fn parse_curve_identity(
    bytes: &[u8],
    offsets: &IndexedRecordOffsets,
    meta_types: &[(String, u32)],
    record_index: u32,
) -> Option<TrackingIdentity> {
    let (start, _) = unique_typed_frame(
        offsets,
        meta_types,
        bytes.len(),
        record_index,
        CURVE_IDENTITY_GUID,
        0,
    )?;
    if bytes.get(start.checked_add(11)?..start.checked_add(21)?)? != [0; 10] {
        return None;
    }
    let secondary_lead = View::u64_le_at(bytes, start.checked_add(21)?)?;
    let owner = View::u64_le_at(bytes, start.checked_add(29)?)?;
    let primary_id = View::u32_le_at(bytes, start.checked_add(37)?)?;
    let secondary_tail = View::u32_le_at(bytes, start.checked_add(41)?)?;
    let secondary_id = match (secondary_lead, secondary_tail) {
        (0, tail) => u64::from(tail),
        (lead, 0) => lead,
        _ => return None,
    };
    Some(TrackingIdentity::Curve {
        owner: u32::try_from(owner).ok()?,
        primary_id: u64::from(primary_id),
        secondary_id,
    })
}

fn parse_wrapper_identity(
    bytes: &[u8],
    offsets: &IndexedRecordOffsets,
    meta_types: &[(String, u32)],
    wrapper_rid: u32,
) -> Option<TrackingIdentity> {
    let (start, _) = unique_typed_frame(
        offsets,
        meta_types,
        bytes.len(),
        wrapper_rid,
        TRACKING_WRAPPER_GUID,
        2,
    )?;
    let mut cursor = if bytes.get(start.checked_add(11)?..start.checked_add(21)?)? == [0; 10] {
        start.checked_add(21)?
    } else if bytes.get(start.checked_add(11)?..start.checked_add(20)?)? == [0; 9]
        && bytes.get(start.checked_add(20)?..start.checked_add(25)?)? == [1, 0, 0, 0, 0]
    {
        start.checked_add(25)?
    } else {
        return None;
    };
    let target = u32::try_from(take_reference(bytes, &mut cursor)?.into_local()?.0).ok()?;
    parse_point_identity(bytes, offsets, meta_types, target)
        .or_else(|| parse_curve_identity(bytes, offsets, meta_types, target))
}

/// Per-stream indexes needed to resolve direct `5A1BF548` derivation selections.
struct DirectSelectionContext<'a> {
    bytes: &'a [u8],
    offsets: &'a IndexedRecordOffsets,
    meta_types: &'a [(String, u32)],
    stream: &'a str,
    source_ordinals: &'a HashMap<(&'a str, u32), u64>,
    points_by_owner_pid: &'a HashMap<(&'a str, u32, u64), Option<&'a SketchPoint>>,
    curves_by_owner_id: &'a HashMap<(&'a str, u32, u64, u64), Option<&'a SketchCurveIdentity>>,
    curves_by_owner_record: &'a HashMap<(&'a str, u32, u32), Option<&'a SketchCurveIdentity>>,
}

fn resolve_direct_selection_member(
    ctx: &DirectSelectionContext<'_>,
    member_header: &DesignRecordHeader,
    sketch_reference: u32,
    sketch_ordinal: u64,
) -> Option<(SketchDerivationSketchEntityKind, String, u32)> {
    let DirectSelectionContext {
        bytes,
        offsets,
        meta_types,
        stream,
        source_ordinals,
        points_by_owner_pid,
        curves_by_owner_id,
        curves_by_owner_record,
    } = *ctx;
    let carrier_rid = parse_direct_selection_carrier_ref(bytes, member_header)?;
    let strictly_before = |owner: u32| match source_ordinals.get(&(stream, owner)) {
        Some(&owner_ordinal) => owner_ordinal < sketch_ordinal,
        // Sketch entity owners use the sketch record index, which can differ
        // from the owning `DesignParameterScope` index; `state_picks` enforces
        // strict `FeatureOrder` against the projected ordered container tree.
        None => owner != sketch_reference,
    };
    if let Some((start, end)) = unique_typed_frame(
        offsets,
        meta_types,
        bytes.len(),
        carrier_rid,
        CARRIER_POINT_GUID,
        0,
    ) {
        let identity = if end.checked_sub(start) == Some(57)
            && bytes.get(start.checked_add(11)?..start.checked_add(21)?) == Some(&[0; 10])
            && View::f64_le_at(bytes, start.checked_add(21)?).is_some_and(f64::is_finite)
            && View::f64_le_at(bytes, start.checked_add(29)?).is_some_and(f64::is_finite)
            && View::f64_le_at(bytes, start.checked_add(37)?).is_some_and(f64::is_finite)
            && bytes.get(start.checked_add(45)?) == Some(&1)
        {
            let mut cursor = start.checked_add(46)?;
            let wrapper_rid =
                u32::try_from(take_reference(bytes, &mut cursor)?.into_local()?.0).ok()?;
            if cursor != end {
                return None;
            }
            parse_wrapper_identity(bytes, offsets, meta_types, wrapper_rid)?
        } else if bytes.get(start.checked_add(174)?) == Some(&1) {
            let mut cursor = start.checked_add(174)?;
            let wrapper_rid =
                u32::try_from(take_reference(bytes, &mut cursor)?.into_local()?.0).ok()?;
            parse_wrapper_identity(bytes, offsets, meta_types, wrapper_rid)?
        } else if bytes.get(start.checked_add(170)?..start.checked_add(176)?)
            == Some(&[0, 1, 0, 0, 0, 0])
            && end >= start.checked_add(187)?
        {
            let mut cursor = start.checked_add(176)?;
            let target_rid =
                u32::try_from(take_reference(bytes, &mut cursor)?.into_local()?.0).ok()?;
            parse_point_identity(bytes, offsets, meta_types, target_rid)
                .or_else(|| parse_wrapper_identity(bytes, offsets, meta_types, target_rid))?
        } else {
            return None;
        };
        let TrackingIdentity::Point {
            owner,
            persistent_id,
        } = identity
        else {
            return None;
        };
        if !strictly_before(owner) {
            return None;
        }
        let point = points_by_owner_pid
            .get(&(stream, owner, persistent_id))
            .copied()
            .flatten()?;
        return Some((
            SketchDerivationSketchEntityKind::Point,
            point.id.clone(),
            owner,
        ));
    }
    if let Some((start, end)) = unique_typed_frame(
        offsets,
        meta_types,
        bytes.len(),
        carrier_rid,
        CARRIER_LINE_GUID,
        0,
    ) {
        if let (Some(c1_start), Some(c2_start)) = (start.checked_add(69), start.checked_add(81)) {
            let two_point = (|| {
                let mut c1 = c1_start;
                let w1 = u32::try_from(take_reference(bytes, &mut c1)?.into_local()?.0).ok()?;
                let mut c2 = c2_start;
                let w2 = u32::try_from(take_reference(bytes, &mut c2)?.into_local()?.0).ok()?;
                let (
                    TrackingIdentity::Point {
                        owner: o1,
                        persistent_id: p1,
                    },
                    TrackingIdentity::Point {
                        owner: o2,
                        persistent_id: p2,
                    },
                ) = (
                    parse_wrapper_identity(bytes, offsets, meta_types, w1)?,
                    parse_wrapper_identity(bytes, offsets, meta_types, w2)?,
                )
                else {
                    return None;
                };
                if o1 != o2 || !strictly_before(o1) {
                    return None;
                }
                let pt1 = points_by_owner_pid
                    .get(&(stream, o1, p1))
                    .copied()
                    .flatten()?;
                let pt2 = points_by_owner_pid
                    .get(&(stream, o1, p2))
                    .copied()
                    .flatten()?;
                let mut shared = None;
                for &cid in pt1.companion().incident_curves {
                    if pt2.companion().incident_curves.contains(&cid) {
                        if shared.is_some() {
                            return None;
                        }
                        shared = Some(cid);
                    }
                }
                let cid = shared?;
                let curve = curves_by_owner_record
                    .get(&(stream, o1, cid))
                    .copied()
                    .flatten()?;
                Some((
                    SketchDerivationSketchEntityKind::Curve,
                    curve.id.clone(),
                    o1,
                ))
            })();
            if two_point.is_some() {
                return two_point;
            }
        }
        if end.checked_sub(start)? < 22 {
            return None;
        }
        let mut cursor = end.checked_sub(11)?;
        let wrapper_rid =
            u32::try_from(take_reference(bytes, &mut cursor)?.into_local()?.0).ok()?;
        if cursor != end {
            return None;
        }
        let TrackingIdentity::Curve {
            owner,
            primary_id,
            secondary_id,
        } = parse_wrapper_identity(bytes, offsets, meta_types, wrapper_rid)?
        else {
            return None;
        };
        if !strictly_before(owner) {
            return None;
        }
        let curve = curves_by_owner_id
            .get(&(stream, owner, primary_id, secondary_id))
            .copied()
            .flatten()?;
        return Some((
            SketchDerivationSketchEntityKind::Curve,
            curve.id.clone(),
            owner,
        ));
    }
    if let Some((start, end)) = unique_typed_frame(
        offsets,
        meta_types,
        bytes.len(),
        carrier_rid,
        CARRIER_ARC_GUID,
        0,
    )
    .or_else(|| {
        unique_typed_frame(
            offsets,
            meta_types,
            bytes.len(),
            carrier_rid,
            CARRIER_SPLINE_GUID,
            2,
        )
    }) {
        if end.checked_sub(start)? < 22 {
            return None;
        }
        let mut cursor = end.checked_sub(11)?;
        let wrapper_rid =
            u32::try_from(take_reference(bytes, &mut cursor)?.into_local()?.0).ok()?;
        if cursor != end {
            return None;
        }
        let TrackingIdentity::Curve {
            owner,
            primary_id,
            secondary_id,
        } = parse_wrapper_identity(bytes, offsets, meta_types, wrapper_rid)?
        else {
            return None;
        };
        if !strictly_before(owner) {
            return None;
        }
        let curve = curves_by_owner_id
            .get(&(stream, owner, primary_id, secondary_id))
            .copied()
            .flatten()?;
        return Some((
            SketchDerivationSketchEntityKind::Curve,
            curve.id.clone(),
            owner,
        ));
    }
    None
}

/// Locate the `m0 + 3` recipe record offset and the upper bound for its
/// frame (either the start of `m0 + 4` / paired `m0`, or `bytes_len`).
fn recipe_record_bounds(
    offsets: &IndexedRecordOffsets,
    member_header: &DesignRecordHeader,
    bytes_len: usize,
) -> Option<(u64, u64)> {
    let start = usize::try_from(member_header.byte_offset).ok()?;
    let mut position = start.checked_add(11)?;
    let mut rec_start = start;
    for delta in 0..4u32 {
        let idx = member_header.record_index.checked_add(delta)?;
        let off = offsets.first_at_or_after(position, idx)?;
        rec_start = off;
        position = off.checked_add(11)?;
    }
    let limit = member_header
        .record_index
        .checked_add(4)
        .and_then(|next| offsets.first_at_or_after(position, next))
        .unwrap_or(bytes_len);
    Some((u64::try_from(rec_start).ok()?, u64::try_from(limit).ok()?))
}

/// A history-bearing feature scope ordered along a Design stream timeline.
#[derive(Clone, Copy)]
struct HistoryScopeEntry<'a> {
    ordinal: u64,
    scope_id: &'a str,
    state_id: i64,
}

/// Group all history-bearing scopes by stream, sorted by timeline ordinal.
fn history_scopes_by_stream<'a>(
    scopes: &'a [DesignParameterScope],
    source_ordinals: &HashMap<(&str, u32), u64>,
) -> HashMap<&'a str, Vec<HistoryScopeEntry<'a>>> {
    let mut by_stream: HashMap<&'a str, Vec<HistoryScopeEntry<'a>>> = HashMap::new();
    for scope in scopes {
        let Some(stream) = native_stream(&scope.id) else {
            continue;
        };
        let Some(&ordinal) = source_ordinals.get(&(stream, scope.record_index)) else {
            continue;
        };
        let Some(state_id) = scope.history_state_id() else {
            continue;
        };
        by_stream
            .entry(stream)
            .or_default()
            .push(HistoryScopeEntry {
                ordinal,
                scope_id: scope.id.as_str(),
                state_id,
            });
    }
    for entries in by_stream.values_mut() {
        entries.sort_by_key(|entry| entry.ordinal);
    }
    by_stream
}

/// The state that `state_of` gives for the last of `entries` before
/// `sketch_ordinal` that commits to the history `history_index`. An entry that
/// `state_of` does not place, and that `can_commit` to the history, leaves the
/// last state open.
fn last_state_in_history(
    entries: Option<&[HistoryScopeEntry<'_>]>,
    sketch_ordinal: u64,
    history_index: usize,
    state_of: impl Fn(&str, i64) -> Option<(usize, usize)>,
    can_commit: impl Fn(&str, i64) -> bool,
) -> Option<(usize, usize)> {
    entries?
        .iter()
        .rev()
        .skip_while(|entry| entry.ordinal >= sketch_ordinal)
        .find_map(|entry| match state_of(entry.scope_id, entry.state_id) {
            Some(state) => (state.0 == history_index).then_some(Some(state)),
            None => can_commit(entry.scope_id, entry.state_id).then_some(None),
        })?
}

/// A state of a history: the history index and the state index.
type StateIndex = (usize, usize);

/// The state to match a recipe in, and the state to match it in next:
/// `entering` of the last scope before the sketch, and `named` of the history
/// of the body that the selection names.
fn named_history_first(
    entering: Option<StateIndex>,
    named: Option<StateIndex>,
) -> (Option<StateIndex>, Option<StateIndex>) {
    match (entering, named) {
        (Some(entering), Some(named)) if entering.0 != named.0 => (Some(named), Some(entering)),
        (entering, named) => (entering.or(named), None),
    }
}

/// The match in the history `entering`, else the one match of `matches`.
fn one_match(matches: &[SourceHit], entering: Option<usize>) -> Option<SourceHit> {
    matches
        .iter()
        .find(|found| Some(found.history_index) == entering)
        .or(match matches {
            [only] => Some(only),
            _ => None,
        })
        .copied()
}

/// For each distinct ASM history other than `primary_history_index`, collect the
/// `(history_index, state_index)` of the latest history-bearing feature state
/// strictly preceding `sketch_ordinal` in the same stream. The flag is false
/// where one of these histories does not hold that state exactly once.
fn preceding_sibling_history_state_indices(
    stream_entries: Option<&[HistoryScopeEntry<'_>]>,
    sketch_ordinal: u64,
    primary_history_index: Option<usize>,
    scope_histories: &HashMap<String, String>,
    histories_by_id: &HashMap<&str, usize>,
    histories: &[AsmHistory],
) -> (Vec<(usize, usize)>, bool) {
    let Some(entries) = stream_entries else {
        return (Vec::new(), true);
    };
    let mut known = true;
    let end = entries.partition_point(|entry| entry.ordinal < sketch_ordinal);
    let mut seen_histories = HashSet::new();
    if let Some(primary) = primary_history_index {
        seen_histories.insert(primary);
    }
    let mut out = Vec::new();
    for entry in entries[..end].iter().rev() {
        let Some(history_id) = scope_histories.get(entry.scope_id) else {
            continue;
        };
        let Some(&history_index) = histories_by_id.get(history_id.as_str()) else {
            continue;
        };
        if !seen_histories.insert(history_index) {
            continue;
        }
        let Some(history) = histories.get(history_index) else {
            continue;
        };
        let mut matches = history
            .states()
            .iter()
            .enumerate()
            .filter(|(_, state)| state.state_id == entry.state_id);
        match (matches.next(), matches.next()) {
            (Some((state_index, _)), None) => out.push((history_index, state_index)),
            _ => known = false,
        }
    }
    (out, known)
}

#[derive(Clone, Copy)]
struct AuxLocatorContext<'a> {
    scan: &'a ContainerScan<'a>,
    entry_name: &'a str,
    bytes: &'a [u8],
    stream: &'a str,
    expected_scope_record_index: u32,
}

/// The occurrences that the compact locators of a source selection name.
#[derive(Debug, PartialEq, Eq)]
struct OccurrenceLocators {
    occurrences: Vec<u32>,
    /// Whether each locator names one occurrence.
    complete: bool,
}

/// The solved results that can select a source: those of a selection whose
/// locators each name one occurrence.
fn placed_results(
    results: Option<SolvedResults>,
    locators: Option<&OccurrenceLocators>,
) -> Option<SolvedResults> {
    results.filter(|_| locators.is_some_and(|locators| locators.complete))
}

/// Return the occurrence records when every auxiliary record attached to a
/// `2CA5A1CD` sketch derivation group is absent or parses as a compact
/// (non-transform) `2E3AC990` v3 occurrence-path locator targeting
/// `ctx.expected_scope_record_index`.
///
/// For each compact locator whose `entity_ref` resolves to a unique `549FBB80`
/// operation table with a single-element occurrence path, that `CE2913AA`
/// occurrence placement record index is collected so `state_picks` can filter
/// sibling candidates to the referenced component's B-rep history.
///
/// Groups that carry a 190-byte transform locator (or any unparsed auxiliary
/// record) return `None` so rotated/translated occurrence projections are never
/// bound without an explicit `Pick.context`.
fn compact_aux_occurrence_records<'a>(
    ctx: AuxLocatorContext<'a>,
    auxiliary_records: &[crate::records::identity::Located<u32>],
    offsets_cache: &mut HashMap<&'a str, Option<Arc<IndexedRecordOffsets>>>,
    meta_types_cache: &mut HashMap<&'a str, Option<Vec<(String, u32)>>>,
) -> Option<OccurrenceLocators> {
    if auxiliary_records.is_empty() {
        return Some(OccurrenceLocators {
            occurrences: Vec::new(),
            complete: true,
        });
    }
    let offsets = offsets_cache
        .entry(ctx.stream)
        .or_insert_with(|| Some(Arc::new(IndexedRecordOffsets::build(ctx.bytes))))
        .as_deref()?;
    let meta_types = meta_types_cache
        .entry(ctx.stream)
        .or_insert_with(|| {
            let meta = metadata_for_bulk_stream(ctx.scan, ctx.entry_name).ok()??;
            Some(
                meta.types
                    .iter()
                    .map(|t| (t.type_guid.as_str().to_owned(), t.version))
                    .collect(),
            )
        })
        .as_deref()?;
    let mut occurrences = Vec::new();
    let mut complete = true;
    for record in auxiliary_records {
        let entity_ref = is_compact_derivation_locator(
            ctx.bytes,
            offsets,
            meta_types,
            ctx.expected_scope_record_index,
            record.value,
        )?;
        let path = match unique_typed_frame_any_version(
            offsets,
            meta_types,
            ctx.bytes.len(),
            entity_ref,
            crate::xref::operation_pose::TYPE_GUID,
        ) {
            Some((start, end, version)) => {
                crate::xref::operation_pose::path_record_indices_for_version(
                    version,
                    ctx.bytes.get(start..end)?,
                )
            }
            None => None,
        };
        match path.as_deref() {
            Some([single]) => {
                if !occurrences.contains(single) {
                    occurrences.push(*single);
                }
            }
            _ => complete = false,
        }
    }
    Some(OccurrenceLocators {
        occurrences,
        complete,
    })
}

fn unique_typed_frame_any_version(
    offsets: &IndexedRecordOffsets,
    meta_types: &[(String, u32)],
    bytes_len: usize,
    record_index: u32,
    expected_guid: &str,
) -> Option<(usize, usize, u32)> {
    let mut found = None;
    for &start in offsets.offsets(record_index) {
        let ordinal = offsets
            .header_at(start)?
            .design_class_tag()?
            .dynamic_ordinal()?;
        let (guid, version) = meta_types.get(ordinal)?;
        if guid.eq_ignore_ascii_case(expected_guid) {
            if found.is_some() {
                return None;
            }
            let end = offsets
                .next_offset(start.checked_add(11)?)
                .unwrap_or(bytes_len);
            found = Some((start, end, *version));
        }
    }
    found
}

/// If `record_index` is a unique 62-byte compact `2E3AC990` v3 locator
/// targeting `expected_scope_record_index` with a nonzero local wrapper ref and
/// a six-zero trailing terminator, return its `entity_ref` record index.
fn is_compact_derivation_locator(
    bytes: &[u8],
    offsets: &IndexedRecordOffsets,
    meta_types: &[(String, u32)],
    expected_scope_record_index: u32,
    record_index: u32,
) -> Option<u32> {
    let (start, end) = unique_typed_frame(
        offsets,
        meta_types,
        bytes.len(),
        record_index,
        LOCATOR_TYPE_GUID,
        3,
    )?;
    if end.checked_sub(start) != Some(62)
        || bytes.get(start + 11..start + 21) != Some(&[0; 10])
        || bytes.get(start + 21) != Some(&1)
        || !matches!(bytes.get(start + 30..start + 34), Some([0, 0, 0 | 1, 0]))
    {
        return None;
    }
    let entity_ref = u32::try_from(View::u64_le_at(bytes, start + 22)?).ok()?;
    let mut cursor = start + 34;
    let scope_ref =
        take_reference(bytes, &mut cursor).and_then(crate::bytes::Reference::into_local)?;
    if scope_ref.0 != u64::from(expected_scope_record_index) {
        return None;
    }
    let nested_ref =
        take_reference(bytes, &mut cursor).and_then(crate::bytes::Reference::into_local)?;
    (nested_ref.0 != 0 && bytes.get(cursor..end) == Some(&[0; 6])).then_some(entity_ref)
}
/// For each `Sketch` scope in an ordered timeline, find the last
/// history-bearing feature scope and state that precedes it in the same stream.
fn sketch_entering_states<'a>(
    scopes: &'a [DesignParameterScope],
    source_ordinals: &HashMap<(&str, u32), u64>,
    history_scopes_by_stream: &HashMap<&'a str, Vec<HistoryScopeEntry<'a>>>,
) -> HashMap<(&'a str, u32), (&'a str, i64)> {
    let mut out = HashMap::new();
    for scope in scopes
        .iter()
        .filter(|scope| scope.kind() == DesignFeatureKind::Sketch)
    {
        let Some(stream) = native_stream(&scope.id) else {
            continue;
        };
        let Some(&ordinal) = source_ordinals.get(&(stream, scope.record_index)) else {
            continue;
        };
        let Some(entries) = history_scopes_by_stream.get(stream) else {
            continue;
        };
        let end = entries.partition_point(|entry| entry.ordinal < ordinal);
        if let Some(entry) = end.checked_sub(1).and_then(|idx| entries.get(idx)) {
            out.insert(
                (stream, scope.record_index),
                (entry.scope_id, entry.state_id),
            );
        }
    }
    out
}

#[derive(Clone, Copy)]
struct RecipeMember<'r> {
    bytes: &'r [u8],
    offsets: &'r IndexedRecordOffsets,
    stream: &'r str,
    scope: &'r DesignParameterScope,
    group_record_index: u32,
    member_header: &'r DesignRecordHeader,
    member_end: u64,
    first_kind: ConstructionRecipeKind,
    recipes: &'r [ConstructionRecipe],
}

fn resolve_recipe_member<'a>(
    ctx: &DecodeContext<'_>,
    member: RecipeMember<'_>,
    results: Option<&SolvedResults>,
    topology: &'a AsmHistoricalTopology,
    caches: &mut SketchDerivationCaches<'a>,
) -> Result<Option<Finding<(SketchDerivationEntityKind, i64)>>, CodecError> {
    let RecipeMember {
        bytes,
        offsets,
        stream,
        scope,
        group_record_index,
        member_header,
        member_end,
        first_kind,
        recipes,
    } = member;
    caches.search_exhausted = false;
    match first_kind {
        ConstructionRecipeKind::Face | ConstructionRecipeKind::BoundedFace => {
            let Some(result) = parse_face_operand(
                ctx,
                bytes,
                offsets,
                FaceOperandFrame {
                    scope,
                    scope_reference_ordinal: 0,
                    group_ownership: Some((group_record_index, 0)),
                    next_byte_offset: None,
                    registered_frame: None,
                    header: member_header,
                },
                recipes,
            ) else {
                return Ok(None);
            };
            let mut operand = result?;
            let Ok(recipe_record_index) = i32::try_from(operand.recipe_record_index()) else {
                return Ok(None);
            };
            let slot = resolve_face_source(&mut operand, recipe_record_index, topology, caches)?;
            if let Some(slot) = slot {
                return Ok(Some(Finding::Stated((
                    SketchDerivationEntityKind::Face,
                    slot,
                ))));
            }
            Ok(results.and_then(|results| {
                let pick = face_from_results(results, &operand.recipe_references, topology, caches);
                picked(
                    pick,
                    caches.search_exhausted,
                    SketchDerivationEntityKind::Face,
                )
            }))
        }
        ConstructionRecipeKind::Edge => {
            let Some(mut parsed) = parse_recipe_operand(
                bytes,
                offsets,
                stream,
                member_header,
                recipes,
                (
                    ConstructionRecipeKind::Edge,
                    RecipeOperandTerminator::NextIndexedAfterRecipe { limit: member_end },
                ),
            ) else {
                return Ok(None);
            };
            let slot = resolve_edge_source(
                ctx,
                &mut parsed.recipe_references,
                &parsed.recipe_program,
                topology,
                caches,
            )?;
            if let Some(slot) = slot {
                return Ok(Some(Finding::Stated((
                    SketchDerivationEntityKind::Edge,
                    slot,
                ))));
            }
            Ok(results.and_then(|results| {
                let pick = edge_from_results(results, &parsed.recipe_references, topology, caches);
                picked(
                    pick,
                    caches.search_exhausted,
                    SketchDerivationEntityKind::Edge,
                )
            }))
        }
        ConstructionRecipeKind::Vertex => {
            let recipe = parse_vertex_recipe(bytes, offsets, stream, member_header, recipes)
                .or_else(|| {
                    let parsed = parse_recipe_operand(
                        bytes,
                        offsets,
                        stream,
                        member_header,
                        recipes,
                        (
                            ConstructionRecipeKind::Vertex,
                            RecipeOperandTerminator::NextIndexedAfterRecipe { limit: member_end },
                        ),
                    )?;
                    DesignVertexRecipe::try_new(DesignVertexRecipeDraft {
                        record_index: member_header.record_index,
                        byte_offset: member_header.byte_offset,
                        class_tag: member_header.class_tag.clone(),
                        paired_byte_offset: parsed.paired_byte_offset,
                        paired_class_tag: parsed.paired_class_tag,
                        recipe_record_index: parsed.recipe_record_index,
                        recipe_record_byte_offset: parsed.recipe_record_byte_offset,
                        recipe_id: parsed.recipe_id,
                        recipe_prefix_offset: parsed.recipe_prefix_offset,
                        recipe_prefix_bytes: parsed.recipe_prefix_bytes,
                        recipe_references: parsed.recipe_references,
                        recipe_program_offset: parsed.recipe_program_offset,
                        recipe_program: parsed.recipe_program,
                        resolution: None,
                        next_record_index: parsed.next_record_index,
                        next_byte_offset: parsed.next_byte_offset,
                    })
                    .ok()
                });
            let Some(mut recipe) = recipe else {
                return Ok(None);
            };
            let slot = resolve_vertex_source(&mut recipe, topology, caches)?;
            Ok(slot.map(|slot| Finding::Stated((SketchDerivationEntityKind::Vertex, slot))))
        }
        ConstructionRecipeKind::Body => Ok(None),
    }
}

/// What the solved results give in one model state. They settle nothing where
/// the search for the entity that the recipe names is `exhausted`.
fn picked(
    pick: ResultPick,
    exhausted: bool,
    kind: SketchDerivationEntityKind,
) -> Option<Finding<(SketchDerivationEntityKind, i64)>> {
    match pick {
        _ if exhausted => Some(Finding::Open),
        ResultPick::NoMatch => None,
        ResultPick::One(slot) => Some(Finding::Assumed((kind, slot))),
        ResultPick::Open => Some(Finding::Open),
    }
}

/// The most comparisons of solved results with the entities of one model
/// state.
const MAX_RESULT_COMPARISONS: usize = 1 << 24;

/// Per-pass caches indexed by immutable entering history topology snapshot.
pub(crate) struct SketchDerivationCaches<'a> {
    recipe_topologies: RecipeTopologyCache<'a>,
    face_recipes: SnapshotCache<'a, AsmHistoricalTopology, FaceRecipeIndex>,
    topology_queries: TopologyQueryCache<'a>,
    edge_traces: SnapshotCache<'a, AsmHistoricalTopology, EdgeTraces>,
    result_comparisons: WorkBudget,
    /// Whether the search for the entity that a recipe names stopped at its
    /// work limit.
    search_exhausted: bool,
    live_faces: Option<(*const AsmHistoricalTopology, FamilySlots<'a>)>,
    live_edges: Option<(*const AsmHistoricalTopology, FamilySlots<'a>)>,
    live_vertices: Option<(*const AsmHistoricalTopology, FamilySlots<'a>)>,
}

impl Default for SketchDerivationCaches<'_> {
    fn default() -> Self {
        Self {
            recipe_topologies: RecipeTopologyCache::default(),
            face_recipes: SnapshotCache::default(),
            topology_queries: TopologyQueryCache::default(),
            edge_traces: SnapshotCache::default(),
            result_comparisons: WorkBudget::new(MAX_RESULT_COMPARISONS),
            search_exhausted: false,
            live_faces: None,
            live_edges: None,
            live_vertices: None,
        }
    }
}

/// The face that `references` admit and whose boundary gives `results`.
fn face_from_results<'a>(
    results: &SolvedResults,
    references: &[DesignRecipeReference],
    topology: &'a AsmHistoricalTopology,
    caches: &mut SketchDerivationCaches<'a>,
) -> ResultPick {
    let faces = named_slots(
        references,
        |reference| {
            reference
                .candidate_faces
                .iter()
                .map(FaceId::as_str)
                .collect()
        },
        live_family_slots(&mut caches.live_faces, topology, &topology.faces),
    );
    let traces = caches.edge_traces.get(topology, EdgeTraces::new);
    let boundaries = caches
        .topology_queries
        .vertices
        .get(topology, VertexBoundaryIndex::new);
    results.face(
        &faces,
        &topology.faces,
        &boundaries.boundaries,
        traces,
        &caches.result_comparisons,
    )
}

/// The edge that `references` admit and that gives `results`.
fn edge_from_results<'a>(
    results: &SolvedResults,
    references: &[DesignRecipeReference],
    topology: &'a AsmHistoricalTopology,
    caches: &mut SketchDerivationCaches<'a>,
) -> ResultPick {
    let faces = named_slots(
        references,
        |reference| {
            reference
                .candidate_faces
                .iter()
                .map(FaceId::as_str)
                .collect()
        },
        live_family_slots(&mut caches.live_faces, topology, &topology.faces),
    );
    let edges = named_slots(
        references,
        |reference| {
            reference
                .candidate_edges
                .iter()
                .map(EdgeId::as_str)
                .collect()
        },
        live_family_slots(&mut caches.live_edges, topology, &topology.edges),
    );
    let traces = caches.edge_traces.get(topology, EdgeTraces::new);
    let boundaries = caches
        .topology_queries
        .vertices
        .get(topology, VertexBoundaryIndex::new);
    results.edge(
        &faces,
        &edges,
        &boundaries.boundaries,
        traces,
        &caches.result_comparisons,
    )
}

/// The live slots among the candidates of each of `references`.
fn named_slots(
    references: &[DesignRecipeReference],
    candidates: impl Fn(&DesignRecipeReference) -> Vec<&str>,
    live: &FamilySlots<'_>,
) -> Vec<Vec<i64>> {
    references
        .iter()
        .map(|reference| {
            candidates(reference)
                .into_iter()
                .filter_map(stable_ref)
                .filter(|slot| live.contains(*slot))
                .collect()
        })
        .collect()
}

/// `SketchDerivationCaches` is always state-local and never shared across threads.
fn live_family_slots<'a, 'c>(
    slot: &'c mut Option<(*const AsmHistoricalTopology, FamilySlots<'a>)>,
    topology: &'a AsmHistoricalTopology,
    family: &'a [i64],
) -> &'c FamilySlots<'a> {
    let key = std::ptr::from_ref(topology);
    if slot.as_ref().is_none_or(|(cached, _)| *cached != key) {
        *slot = Some((key, FamilySlots::new(family)));
    }
    &slot
        .get_or_insert_with(|| (key, FamilySlots::new(family)))
        .1
}

/// Resolve a face or bounded-face derivation recipe against the sketch's
/// entering history topology. Returns a slot only when the recipe uniquely
/// names one live face in `topology`.
pub(crate) fn resolve_face_source<'a>(
    operand: &mut DesignFaceOperand,
    recipe_record_index: i32,
    topology: &'a AsmHistoricalTopology,
    caches: &mut SketchDerivationCaches<'a>,
) -> Result<Option<i64>, CodecError> {
    for reference in &mut operand.recipe_references {
        bind_historical_recipe_reference_candidates(
            reference,
            topology,
            &mut caches.recipe_topologies,
        )?;
    }
    let live_faces = live_family_slots(&mut caches.live_faces, topology, &topology.faces);
    let reads_index = FaceRecipeIndex::reads(operand);
    let mut face = None;
    if reads_index {
        let index = caches.face_recipes.get(topology, FaceRecipeIndex::new);
        face = index.resolve(operand);
        if face.is_none() && operand.recipe_kind == ConstructionRecipeKind::BoundedFace {
            match index
                .resolve_boundary_program(operand, &WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK))
            {
                Ok(resolved) => face = resolved,
                Err(BudgetExhausted) => {
                    caches.search_exhausted = true;
                    return Ok(None);
                }
            }
        }
        if face.is_none() && operand.recipe_kind == ConstructionRecipeKind::BoundedFace {
            match index.resolve_loop_program(operand, &WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK))
            {
                Ok(resolved) => face = resolved,
                Err(BudgetExhausted) => {
                    caches.search_exhausted = true;
                    return Ok(None);
                }
            }
        }
        if face.is_none() {
            face = index.resolve_every_name(operand);
        }
    }
    if face.is_none() && operand.recipe_kind == ConstructionRecipeKind::Face {
        if let Some(candidates) = direct_face_recipe_candidates(
            operand.recipe_kind,
            &operand.recipe_references,
            recipe_record_index,
        ) {
            let mut live: Vec<i64> = candidates
                .into_iter()
                .filter_map(|id| stable_ref(id.as_str()))
                .filter(|slot| live_faces.contains(*slot))
                .collect();
            live.sort_unstable();
            live.dedup();
            if let [single] = live.as_slice() {
                face = Some(*single);
            }
        }
    }
    Ok(face.filter(|slot| live_faces.contains(*slot)))
}

/// Resolve an edge derivation recipe against the sketch's entering history
/// topology. Returns a slot only when the recipe references uniquely prove one
/// live edge in `topology` — by direct edge-tag intersection, by the recipe's
/// primary-side face pair when the program structure decodes cleanly, or as the
/// sole boundary edge shared by two or more distinct uniquely named faces.
pub(crate) fn resolve_edge_source<'a>(
    ctx: &DecodeContext<'_>,
    references: &mut [DesignRecipeReference],
    recipe_program: &[i32],
    topology: &'a AsmHistoricalTopology,
    caches: &mut SketchDerivationCaches<'a>,
) -> Result<Option<i64>, CodecError> {
    for reference in references.iter_mut() {
        bind_historical_recipe_reference_candidates(
            reference,
            topology,
            &mut caches.recipe_topologies,
        )?;
    }
    let live_edges = live_family_slots(&mut caches.live_edges, topology, &topology.edges);
    let mut common_edges: Option<HashSet<i64>> = None;
    for reference in references.iter() {
        let slots: HashSet<i64> = reference
            .candidate_edges
            .iter()
            .filter_map(|id| stable_ref(id.as_str()))
            .filter(|slot| live_edges.contains(*slot))
            .collect();
        if slots.is_empty() {
            continue;
        }
        match &mut common_edges {
            None => common_edges = Some(slots),
            Some(existing) => existing.retain(|slot| slots.contains(slot)),
        }
    }
    if let Some(common) = common_edges {
        if common.len() == 1 {
            return Ok(common.into_iter().next());
        }
    }
    let live_faces = live_family_slots(&mut caches.live_faces, topology, &topology.faces);
    let boundary_index = caches
        .topology_queries
        .vertices
        .get(topology, VertexBoundaryIndex::new);
    let budget = WorkBudget::new(RECIPE_SIDE_SEARCH_WORK);
    let structure = edge_recipe_structure_within(ctx, &budget, recipe_program);
    caches.search_exhausted |= budget.exhausted();
    if let Ok(Some(structure)) = structure {
        let lanes = reference_lanes(references);
        if let Some(edge) = primary_reference_common_edge(&structure, |ordinal| {
            let lane = lanes.get(ordinal)?;
            let mut slots: Vec<i64> = lane
                .iter()
                .flat_map(|reference| reference.candidate_faces.iter())
                .filter_map(|id| stable_ref(id.as_str()))
                .filter(|slot| live_faces.contains(*slot))
                .collect();
            slots.sort_unstable();
            slots.dedup();
            let [face] = slots.as_slice() else {
                return None;
            };
            let edges = boundary_index.boundaries.get(face)?;
            Some((
                *face,
                edges
                    .iter()
                    .copied()
                    .filter(|slot| live_edges.contains(*slot))
                    .collect(),
            ))
        }) {
            return Ok(Some(edge));
        }
    }
    let mut unique_faces = Vec::new();
    for reference in references.iter() {
        let mut slots: Vec<i64> = reference
            .candidate_faces
            .iter()
            .filter_map(|id| stable_ref(id.as_str()))
            .filter(|slot| live_faces.contains(*slot))
            .collect();
        slots.sort_unstable();
        slots.dedup();
        if let [face] = slots.as_slice() {
            if !unique_faces.contains(face) {
                unique_faces.push(*face);
            }
        }
    }
    if unique_faces.len() < 2 {
        return Ok(None);
    }
    let mut shared: Option<HashSet<i64>> = None;
    for face in &unique_faces {
        let Some(edges) = boundary_index.boundaries.get(face) else {
            return Ok(None);
        };
        let live: HashSet<i64> = edges
            .iter()
            .copied()
            .filter(|slot| live_edges.contains(*slot))
            .collect();
        match &mut shared {
            None => shared = Some(live),
            Some(existing) => existing.retain(|slot| live.contains(slot)),
        }
    }
    let Some(shared) = shared else {
        return Ok(None);
    };
    Ok((shared.len() == 1)
        .then(|| shared.into_iter().next())
        .flatten())
}

/// Resolve a vertex derivation recipe against the sketch's entering history
/// topology. Returns a slot only when the recipe references uniquely name one
/// live common vertex in `topology`.
pub(crate) fn resolve_vertex_source<'a>(
    recipe: &mut DesignVertexRecipe,
    topology: &'a AsmHistoricalTopology,
    caches: &mut SketchDerivationCaches<'a>,
) -> Result<Option<i64>, CodecError> {
    for reference in &mut recipe.recipe_references {
        bind_historical_recipe_reference_candidates(
            reference,
            topology,
            &mut caches.recipe_topologies,
        )?;
    }
    let live_vertices = live_family_slots(&mut caches.live_vertices, topology, &topology.vertices);
    let vertex = vertex_recipe_candidate(recipe, topology, &mut caches.topology_queries)
        .map(|(slot, _)| slot)
        .or_else(|| recipe_reference_common_vertex(recipe, topology, &mut caches.topology_queries));
    Ok(vertex.filter(|slot| live_vertices.contains(*slot)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history_records::{
        AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalEdge,
        AsmHistoricalEdgeSample, AsmHistoricalPersistentSubentityTag, AsmHistoricalPoint,
        AsmHistoricalRelation,
    };
    use crate::records::dimensions::DesignRecipeReference;
    use crate::records::feature::work_geometry::DesignVertexRecipeDraft;
    use crate::records::topology::body_recipe::AsmHistoricalEntityKind;
    use cadmpeg_ir::math::Point3;

    fn tag(
        entity_kind: AsmHistoricalEntityKind,
        entity_ref: i64,
        token: &str,
        design_ref: i64,
    ) -> AsmHistoricalPersistentSubentityTag {
        AsmHistoricalPersistentSubentityTag {
            entity_kind,
            entity_ref,
            selector: 1,
            ordinal: 0,
            token: token.to_owned(),
            token_integer: token.parse().unwrap_or(0),
            design_references: vec![design_ref],
        }
    }

    fn recipe_ref(token: &str, design_ref: i64, selector_offset: u64) -> DesignRecipeReference {
        DesignRecipeReference {
            selector: 1,
            selector_offset,
            token: token.to_owned(),
            token_integer: token.parse().unwrap_or(0),
            token_offset: selector_offset,
            design_reference: design_ref,
            design_reference_offset: selector_offset,
            candidate_faces: Vec::new(),
            candidate_edges: Vec::new(),
            alternate_selector_faces: Vec::new(),
            alternate_selector_edges: Vec::new(),
            operand_offset: None,
        }
    }

    fn box_corner_topology() -> AsmHistoricalTopology {
        // Faces 10, 20, 30 meet uniquely at vertex 1000.
        // Faces 10 and 20 share only edge 100.
        let relation = |owner_ref, member_refs| AsmHistoricalRelation {
            owner_ref,
            member_refs,
        };
        let coedge = |coedge, owner_loop, edge| AsmHistoricalCoedge {
            coedge,
            owner_loop,
            edge,
            next: coedge,
            previous: coedge,
            radial_next: coedge,
        };
        let edge = |edge, start_vertex, end_vertex| AsmHistoricalEdge {
            edge,
            start_vertex,
            end_vertex,
        };
        AsmHistoricalTopology {
            faces: vec![10, 20, 30],
            loops: vec![200, 201, 202],
            coedges: vec![300, 301, 302, 303, 304, 305],
            edges: vec![100, 101, 102, 103],
            vertices: vec![1000, 1001, 1002, 1003],
            points: vec![50],
            face_loops: vec![
                relation(10, vec![200]),
                relation(20, vec![201]),
                relation(30, vec![202]),
            ]
            .into(),
            loop_coedges: vec![
                relation(200, vec![300, 301]),
                relation(201, vec![302, 303]),
                relation(202, vec![304, 305]),
            ]
            .into(),
            coedge_topology: vec![
                coedge(300, 200, 100),
                coedge(301, 200, 101),
                coedge(302, 201, 100),
                coedge(303, 201, 102),
                coedge(304, 202, 101),
                coedge(305, 202, 103),
            ]
            .into(),
            edge_vertices: vec![
                edge(100, 1000, 1001),
                edge(101, 1000, 1002),
                edge(102, 1000, 1003),
                edge(103, 1002, 1003),
            ]
            .into(),
            vertex_points: vec![AsmHistoricalCarrierBinding {
                entity: 1000,
                carrier: 50,
            }]
            .into(),
            point_positions: vec![AsmHistoricalPoint {
                point: 50,
                position: Point3::new(0.0, 0.0, 0.0),
            }]
            .into(),
            persistent_subentity_tags: vec![
                tag(AsmHistoricalEntityKind::Face, 10, "1", 500),
                tag(AsmHistoricalEntityKind::Face, 20, "2", 500),
                tag(AsmHistoricalEntityKind::Face, 30, "3", 500),
                tag(AsmHistoricalEntityKind::Face, 10, "9", 600),
                tag(AsmHistoricalEntityKind::Face, 20, "9", 600),
                tag(AsmHistoricalEntityKind::Edge, 100, "7", 700),
                tag(AsmHistoricalEntityKind::Edge, 100, "8", 700),
                tag(AsmHistoricalEntityKind::Edge, 101, "8", 700),
            ]
            .into(),
            ..AsmHistoricalTopology::default()
        }
    }

    /// The box corner with its vertices at the origin and at 10 on each axis.
    fn placed_box_corner() -> AsmHistoricalTopology {
        let positions = [
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(10.0, 0.0, 0.0),
            Point3::new(0.0, 10.0, 0.0),
            Point3::new(0.0, 0.0, 10.0),
        ];
        let sample = |edge, x, y, z| AsmHistoricalEdgeSample {
            edge,
            interior: Point3::new(x, y, z),
            tangent: Point3::new(x, y, z)
                .vector_from(Point3::new(0.0, 0.0, 0.0))
                .unit(),
            bounds: None,
            carrier: None,
        };
        AsmHistoricalTopology {
            vertex_points: [(1000, 50), (1001, 51), (1002, 52), (1003, 53)]
                .map(|(entity, carrier)| AsmHistoricalCarrierBinding { entity, carrier })
                .to_vec()
                .into(),
            point_positions: (50..)
                .zip(positions)
                .map(|(point, position)| AsmHistoricalPoint { point, position })
                .collect::<Vec<_>>()
                .into(),
            edge_samples: vec![
                sample(100, 5.0, 0.0, 0.0),
                sample(101, 0.0, 5.0, 0.0),
                sample(102, 0.0, 0.0, 5.0),
                sample(103, 0.0, 5.0, 5.0),
            ]
            .into(),
            ..box_corner_topology()
        }
    }

    fn ground_results(lines: &[[[f64; 2]; 2]]) -> SolvedResults {
        use crate::design::sketches::{SketchFrame, SketchGeometry};
        use cadmpeg_ir::math::{Point2, Vector3};
        let frame = SketchFrame::new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap();
        let curves = lines
            .iter()
            .map(|[start, end]| {
                SketchGeometry::line(Point2::new(start[0], start[1]), Point2::new(end[0], end[1]))
                    .unwrap()
            })
            .collect::<Vec<_>>();
        SolvedResults::new(&frame, &curves).unwrap()
    }

    const ALONG_X: [[f64; 2]; 2] = [[0.0, 0.0], [10.0, 0.0]];
    const ALONG_Y: [[f64; 2]; 2] = [[0.0, 0.0], [0.0, 10.0]];

    #[test]
    fn solved_results_select_an_edge_that_the_references_leave_open() {
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let mut topology = placed_box_corner();
        let mut tags = topology.persistent_subentity_tags.to_vec();
        tags.push(tag(AsmHistoricalEntityKind::Edge, 100, "6", 700));
        tags.push(tag(AsmHistoricalEntityKind::Edge, 102, "6", 700));
        tags.extend([10, 20, 30].map(|face| tag(AsmHistoricalEntityKind::Face, face, "5", 600)));
        topology.persistent_subentity_tags = tags.into();
        let mut caches = SketchDerivationCaches::default();
        let mut pick = |references: &mut Vec<DesignRecipeReference>, line| {
            assert_eq!(
                resolve_edge_source(&ctx, references, &[], &topology, &mut caches).unwrap(),
                None
            );
            edge_from_results(&ground_results(&[line]), references, &topology, &mut caches)
        };

        let mut faces = vec![recipe_ref("9", 600, 10), recipe_ref("1", 500, 20)];
        assert_eq!(pick(&mut faces, ALONG_X), ResultPick::One(100));
        // Edge 101 also bounds face 30, which no reference names.
        assert_eq!(pick(&mut faces, ALONG_Y), ResultPick::NoMatch);

        let mut faces = vec![recipe_ref("5", 600, 10), recipe_ref("1", 500, 20)];
        assert_eq!(pick(&mut faces, ALONG_X), ResultPick::One(100));
        assert_eq!(pick(&mut faces, ALONG_Y), ResultPick::One(101));

        // The third reference names edges 100 and 102.
        faces.push(recipe_ref("6", 700, 30));
        assert_eq!(pick(&mut faces, ALONG_X), ResultPick::One(100));
        assert_eq!(pick(&mut faces, ALONG_Y), ResultPick::NoMatch);

        // A face that is not live is not compared.
        topology.faces.retain(|face| *face != 20);
        let mut caches = SketchDerivationCaches::default();
        assert_eq!(
            edge_from_results(&ground_results(&[ALONG_X]), &faces, &topology, &mut caches),
            ResultPick::NoMatch
        );
    }

    #[test]
    fn solved_results_select_a_face_that_the_references_leave_open() {
        let topology = placed_box_corner();
        let mut caches = SketchDerivationCaches::default();
        let mut references = vec![recipe_ref("9", 600, 10)];
        for reference in &mut references {
            bind_historical_recipe_reference_candidates(
                reference,
                &topology,
                &mut caches.recipe_topologies,
            )
            .unwrap();
        }
        let results = ground_results(&[ALONG_X, ALONG_Y]);
        assert_eq!(
            face_from_results(&results, &references, &topology, &mut caches),
            ResultPick::One(10)
        );
    }

    fn hit(slot: i64) -> SourceHit {
        SourceHit {
            history_index: 0,
            entity_kind: SketchDerivationEntityKind::Face,
            state_id: 1,
            slot,
        }
    }

    const STREAM: &str = "f3d:Design1/BulkStream.dat";

    fn sketch_placement() -> DesignSketchPlacement {
        use crate::records::sketch_placement::{DesignSketchFrame, DesignSketchFrameForm};
        DesignSketchPlacement {
            display_name: None,
            frame: DesignSketchFrame::new(0, DesignSketchFrameForm::ScopeCompact).unwrap(),
            id: format!("{STREAM}:placement#0"),
            scope_record_index: Some(20),
            entity_id: "Sketch_42".to_owned().try_into().unwrap(),
            visibility: None,
            class_tag: "256".to_owned().try_into().unwrap(),
            record_index: 1,
            paired_class_tag: "257".to_owned().try_into().unwrap(),
        }
    }

    fn sketch_line(record_index: u32, height: f64) -> SketchCurveIdentity {
        use crate::records::sketch_geometry::SketchCurveGeometry;
        use cadmpeg_ir::math::Vector3;
        SketchCurveIdentity {
            id: format!("{STREAM}:curve#{record_index}"),
            record_index,
            owner_reference: Some(42),
            geometry_group: None,
            class_tag: "375".to_owned().try_into().unwrap(),
            byte_offset: 0,
            geometry_offset: 0,
            entity_genesis: None,
            primary_id: std::num::NonZeroU64::new(u64::from(record_index)).unwrap(),
            secondary_id: 0,
            geometry: Some(
                SketchCurveGeometry::line(
                    Point3::new(0.0, 0.0, height),
                    Point3::new(10.0, 0.0, height),
                    Vector3::new(1.0, 0.0, 0.0).unit().unwrap(),
                    Vector3::new(0.0, 0.0, 1.0),
                )
                .unwrap(),
            ),
            planar_z_noise: None,
            tail_marker: Some(0),
            construction: Some(false),
            fixed: Some(false),
        }
    }

    fn sketch_derivation(projected: bool, kind: u32, results: &[Option<u32>]) -> SketchDerivation {
        SketchDerivation {
            id: format!("{STREAM}:sketch-derivation#0"),
            record_index: 5,
            byte_offset: 0,
            version: 1,
            projected,
            kind,
            sketch_reference: 20,
            source_reference: 6,
            results: results.to_vec(),
            resolved_source: None,
            resolved_sketch_source: None,
            sibling_candidates: Vec::new(),
            sibling_occurrence_records: Vec::new(),
            assumed_source: None,
        }
    }

    /// Whether a derivation gives solved results to compare. Record 30 is a
    /// line on the sketch plane, record 31 a line off it, record 32 a line of
    /// another sketch, record 33 two lines, record 40 a point, and record 41 a
    /// point of another sketch.
    fn gives_results(derivation: &SketchDerivation, placements: &[DesignSketchPlacement]) -> bool {
        solved(derivation, placements, &BTreeSet::new()).is_some()
    }

    fn solved(
        derivation: &SketchDerivation,
        placements: &[DesignSketchPlacement],
        foot_origin: &BTreeSet<String>,
    ) -> Option<SolvedResults> {
        let curves = [
            sketch_line(30, 5.0e-7),
            sketch_line(31, 4.0),
            SketchCurveIdentity {
                owner_reference: Some(43),
                ..sketch_line(32, 0.0)
            },
            sketch_line(33, 0.0),
            SketchCurveIdentity {
                id: format!("{STREAM}:curve#second-33"),
                ..sketch_line(33, 0.0)
            },
        ];
        let scope_histories = HashMap::new();
        let mut records = ResultRecords::new(&SourceResolutionInputs {
            scopes: &[],
            timelines: &[],
            headers: &[],
            recipes: &[],
            histories: &[],
            scope_histories: &scope_histories,
            sketch_points: &[],
            sketch_curves: &curves,
            placements,
            foot_origin,
            linear_tolerance: 1.0e-6,
        });
        records.points.insert((STREAM, 40), Some(42));
        records.points.insert((STREAM, 41), Some(43));
        records.of(STREAM, derivation).unwrap()
    }

    #[test]
    fn only_a_projection_onto_the_sketch_plane_gives_solved_results() {
        let placements = [sketch_placement()];
        for (projected, kind, expected) in [
            (true, 1, true),
            (true, 3, true),
            (true, 2, false),
            (true, 4, false),
            (false, 1, false),
            (false, 3, false),
        ] {
            let derivation = sketch_derivation(projected, kind, &[Some(30)]);
            assert_eq!(
                gives_results(&derivation, &placements),
                expected,
                "projected {projected}, kind {kind}"
            );
        }
    }

    #[test]
    fn a_result_that_is_no_point_or_planar_curve_gives_no_solved_results() {
        let placements = [sketch_placement()];
        let gives = |results: &[Option<u32>]| {
            gives_results(&sketch_derivation(true, 1, results), &placements)
        };
        assert!(gives(&[Some(30), None, Some(40)]));
        assert!(!gives(&[Some(30), Some(31)]));
        assert!(!gives(&[Some(30), Some(99)]));
        assert!(!gives(&[Some(40)]));
        assert!(!gives(&[Some(32)]));
        assert!(!gives(&[Some(33)]));
        assert!(!gives(&[Some(30), Some(41)]));
    }

    #[test]
    fn a_sketch_without_one_placement_gives_no_solved_results() {
        let derivation = sketch_derivation(true, 1, &[Some(30)]);
        assert!(!gives_results(&derivation, &[]));
        let second = DesignSketchPlacement {
            id: format!("{STREAM}:placement#1"),
            ..sketch_placement()
        };
        assert!(!gives_results(&derivation, &[sketch_placement(), second]));
    }

    #[test]
    fn a_placement_at_the_foot_of_the_origin_gives_results_from_that_foot() {
        use crate::records::sketch_placement::{DesignSketchFrame, DesignSketchFrameForm};
        let matrix = [
            [1.0, 0.0, 0.0, 7.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        let form = DesignSketchFrameForm::ScopeLegacy305(matrix.try_into().unwrap());
        let placement = DesignSketchPlacement {
            frame: DesignSketchFrame::new(0, form).unwrap(),
            ..sketch_placement()
        };
        let foot = BTreeSet::from([placement.id.clone()]);
        let placements = [placement];
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let topology = placed_box_corner();
        let pick = |foot_origin: &BTreeSet<String>| {
            let derivation = sketch_derivation(true, 1, &[Some(30)]);
            let results = solved(&derivation, &placements, foot_origin).unwrap();
            let mut caches = SketchDerivationCaches::default();
            let mut faces = vec![recipe_ref("9", 600, 10), recipe_ref("1", 500, 20)];
            resolve_edge_source(&ctx, &mut faces, &[], &topology, &mut caches).unwrap();
            edge_from_results(&results, &faces, &topology, &mut caches)
        };
        assert_eq!(pick(&foot), ResultPick::One(100));
        assert_eq!(pick(&BTreeSet::new()), ResultPick::NoMatch);
    }

    #[test]
    fn a_state_that_is_not_read_leaves_an_assumed_source_open() {
        let read = || vec![Some(Finding::Assumed(hit(10))), None];
        assert_eq!(
            choose_source(state_findings(read(), Some(2)), None),
            SourceChoice::Assumed(hit(10))
        );
        for states in [Some(3), None] {
            assert_eq!(
                choose_source(state_findings(read(), states), None),
                SourceChoice::Native
            );
            assert_eq!(
                choose_source(
                    state_findings(vec![Some(Finding::Stated(hit(20)))], states),
                    None
                ),
                SourceChoice::Stated(hit(20))
            );
        }
    }

    #[test]
    fn only_a_stated_source_of_the_primary_state_ends_the_search() {
        assert!(reads_siblings(None));
        assert!(reads_siblings(Some(&Ok(None))));
        assert!(reads_siblings(Some(&Ok(Some(Finding::Open)))));
        assert!(reads_siblings(Some(&Ok(Some(Finding::Assumed(hit(10)))))));
        assert!(!reads_siblings(Some(&Ok(Some(Finding::Stated(hit(10)))))));
    }

    #[test]
    fn a_recipe_search_past_its_limit_leaves_the_source_open() {
        let kind = SketchDerivationEntityKind::Face;
        for pick in [ResultPick::One(10), ResultPick::NoMatch, ResultPick::Open] {
            assert_eq!(picked(pick, true, kind), Some(Finding::Open));
        }
        assert_eq!(
            picked(ResultPick::One(10), false, kind),
            Some(Finding::Assumed((kind, 10)))
        );
        assert_eq!(picked(ResultPick::NoMatch, false, kind), None);
    }

    #[test]
    fn a_stated_source_comes_before_a_source_from_the_solved_results() {
        for other in [Finding::Assumed(hit(10)), Finding::Open] {
            assert_eq!(
                choose_source(vec![other, Finding::Stated(hit(20))], None),
                SourceChoice::Stated(hit(20))
            );
        }
    }

    #[test]
    fn several_stated_sources_stay_candidates_beside_an_assumed_source() {
        let entering = SourceHit {
            history_index: 4,
            ..hit(30)
        };
        let findings = || {
            vec![
                Finding::Assumed(hit(10)),
                Finding::Stated(hit(20)),
                Finding::Stated(entering),
            ]
        };
        assert_eq!(
            choose_source(findings(), None),
            SourceChoice::Candidates(vec![hit(20), entering])
        );
        assert_eq!(
            choose_source(findings(), Some(4)),
            SourceChoice::Stated(entering)
        );
    }

    #[test]
    fn solved_results_that_settle_no_history_alone_give_no_source() {
        assert_eq!(
            choose_source(vec![Finding::Assumed(hit(10))], None),
            SourceChoice::Assumed(hit(10))
        );
        for other in [Finding::Assumed(hit(20)), Finding::Open] {
            assert_eq!(
                choose_source(vec![Finding::Assumed(hit(10)), other], None),
                SourceChoice::Native
            );
        }
        assert_eq!(choose_source(Vec::new(), None), SourceChoice::Native);
    }

    #[test]
    fn edge_source_resolves_unique_direct_edge_and_shared_face_edge_and_rejects_ambiguous() {
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let topology = box_corner_topology();
        let mut caches = SketchDerivationCaches::default();

        // Direct unique edge tag.
        let mut refs = vec![recipe_ref("7", 700, 10)];
        assert_eq!(
            resolve_edge_source(&ctx, &mut refs, &[], &topology, &mut caches).unwrap(),
            Some(100)
        );

        // Ambiguous direct edge tag without narrowing face intersection -> None.
        let mut refs = vec![recipe_ref("8", 700, 10)];
        assert_eq!(
            resolve_edge_source(&ctx, &mut refs, &[], &topology, &mut caches).unwrap(),
            None
        );

        // Intersection of two edge tag sets narrows to 100.
        let mut refs = vec![recipe_ref("8", 700, 10), recipe_ref("7", 700, 20)];
        assert_eq!(
            resolve_edge_source(&ctx, &mut refs, &[], &topology, &mut caches).unwrap(),
            Some(100)
        );

        // Two distinct uniquely named faces (10, 20) share only edge 100.
        let mut refs = vec![recipe_ref("1", 500, 10), recipe_ref("2", 500, 20)];
        assert_eq!(
            resolve_edge_source(&ctx, &mut refs, &[], &topology, &mut caches).unwrap(),
            Some(100)
        );

        // One face alone cannot uniquely prove an edge.
        let mut refs = vec![recipe_ref("1", 500, 10)];
        assert_eq!(
            resolve_edge_source(&ctx, &mut refs, &[], &topology, &mut caches).unwrap(),
            None
        );

        // Ambiguous face tag resolves to no edge.
        let mut refs = vec![recipe_ref("9", 600, 10), recipe_ref("2", 500, 20)];
        assert_eq!(
            resolve_edge_source(&ctx, &mut refs, &[], &topology, &mut caches).unwrap(),
            None
        );

        // Primary-side face pair resolves edge 100 even when a third fan face
        // (30) is also present in the recipe references.
        let primary_side_program = [
            -1, -1, 2, 0, -1, 1, -1, 2, -1, 3, 1, -1, 0, -1, 2, -1, 0, 0, -1, 3, 0, -1, 0, -1, 0,
            -1, 0, 0, -1,
        ];
        let mut refs = vec![
            recipe_ref("1", 500, 10),
            recipe_ref("2", 500, 20),
            recipe_ref("3", 500, 30),
        ];
        assert_eq!(
            resolve_edge_source(
                &ctx,
                &mut refs,
                &primary_side_program,
                &topology,
                &mut caches
            )
            .unwrap(),
            Some(100)
        );
    }

    #[test]
    fn vertex_source_resolves_unique_common_vertex_and_rejects_ambiguous_or_missing() {
        let topology = box_corner_topology();
        let mut caches = SketchDerivationCaches::default();

        let make_recipe = |refs| {
            DesignVertexRecipe::try_new(DesignVertexRecipeDraft {
                record_index: 10,
                byte_offset: 100,
                class_tag: "260".to_owned().try_into().unwrap(),
                paired_byte_offset: 120,
                paired_class_tag: "260".to_owned().try_into().unwrap(),
                recipe_record_index: 13,
                recipe_record_byte_offset: 130,
                recipe_id: "f3d:recipe#13".to_owned(),
                recipe_prefix_offset: 141,
                recipe_prefix_bytes: Vec::new(),
                recipe_references: refs,
                recipe_program_offset: 145,
                recipe_program: Vec::new(),
                resolution: None,
                next_record_index: 15,
                next_byte_offset: 160,
            })
            .unwrap()
        };

        // Faces 10, 20, 30 meet uniquely at vertex 1000.
        let mut recipe = make_recipe(vec![
            recipe_ref("1", 500, 10),
            recipe_ref("2", 500, 20),
            recipe_ref("3", 500, 30),
        ]);
        assert_eq!(
            resolve_vertex_source(&mut recipe, &topology, &mut caches).unwrap(),
            Some(1000)
        );

        // Faces 10 and 20 share vertices 1000 and 1001 -> ambiguous -> None.
        let mut recipe = make_recipe(vec![recipe_ref("1", 500, 10), recipe_ref("2", 500, 20)]);
        assert_eq!(
            resolve_vertex_source(&mut recipe, &topology, &mut caches).unwrap(),
            None
        );

        // Ambiguous face tag -> None.
        let mut recipe = make_recipe(vec![
            recipe_ref("9", 600, 10),
            recipe_ref("2", 500, 20),
            recipe_ref("3", 500, 30),
        ]);
        // Faces {10, 20} share boundary vertices {1000, 1001, 1002, 1003};
        // intersecting with face 20 ({1000, 1001, 1003}) and face 30
        // ({1000, 1002, 1003}) still leaves {1000, 1003} -> ambiguous -> None.
        assert_eq!(
            resolve_vertex_source(&mut recipe, &topology, &mut caches).unwrap(),
            None
        );

        // Multi-candidate face tag ("9" -> faces 10 and 20) narrowed with face 30
        // uniquely resolves to vertex 1000 even when the vertex has no carrier
        // point position.
        let mut topology_no_pos = topology.clone();
        topology_no_pos.vertex_points.clear();
        topology_no_pos.point_positions.clear();
        // Remove vertex 1003 from face 20's extra edge so face 30 and {10,20}
        // share only vertex 1000.
        let mut topology_unique = topology_no_pos;
        topology_unique.persistent_subentity_tags.push(tag(
            AsmHistoricalEntityKind::Face,
            10,
            "10",
            610,
        ));
        topology_unique.persistent_subentity_tags.push(tag(
            AsmHistoricalEntityKind::Face,
            20,
            "10",
            610,
        ));
        // Face 10 boundary: edges 100(1000,1001), 101(1000,1002) -> {1000,1001,1002}
        // Face 20 boundary: edges 100(1000,1001), 102(1000,1003) -> {1000,1001,1003}
        // Union of {10, 20}: {1000,1001,1002,1003}; replace edge 103 endpoints so
        // face 30 only shares vertex 1000 with face 10:
        topology_unique.vertices.push(1004);
        topology_unique.vertices.push(1005);
        topology_unique.edge_vertices = vec![
            AsmHistoricalEdge {
                edge: 100,
                start_vertex: 1000,
                end_vertex: 1001,
            },
            AsmHistoricalEdge {
                edge: 101,
                start_vertex: 1000,
                end_vertex: 1002,
            },
            AsmHistoricalEdge {
                edge: 102,
                start_vertex: 1000,
                end_vertex: 1004,
            },
            AsmHistoricalEdge {
                edge: 103,
                start_vertex: 1002,
                end_vertex: 1005,
            },
        ]
        .into();
        // Face 30 boundary: edges 101(1000,1002), 103(1002,1005) -> {1000,1002,1005}
        // Face 20 boundary: edges 100(1000,1001), 102(1000,1004) -> {1000,1001,1004}
        // Intersection of {10, 20}, 20, and 30 leaves only vertex 1000.
        let mut recipe = make_recipe(vec![
            recipe_ref("10", 610, 10),
            recipe_ref("2", 500, 20),
            recipe_ref("3", 500, 30),
        ]);
        let mut caches_unique = SketchDerivationCaches::default();
        assert_eq!(
            resolve_vertex_source(&mut recipe, &topology_unique, &mut caches_unique).unwrap(),
            Some(1000)
        );

        // Disjoint/missing vertex tag -> None.
        let mut recipe = make_recipe(vec![recipe_ref("99", 500, 10)]);
        assert_eq!(
            resolve_vertex_source(&mut recipe, &topology_unique, &mut caches_unique).unwrap(),
            None
        );
    }

    #[test]
    fn sibling_history_states_obey_feature_order_and_skip_primary() {
        use crate::history_records::AsmDeltaState;

        let make_state = |history_id: &str, state_id: i64| {
            let mut topology = box_corner_topology();
            topology.faces.sort_unstable();
            topology.face_loops.sort_by_key(|row| row.owner_ref);
            topology
                .persistent_subentity_tags
                .sort_by_key(|row| row.entity_ref);
            let versions = [10, 20, 30]
                .into_iter()
                .map(|entity_ref| crate::history_records::AsmEntityVersion {
                    entity_ref,
                    record_ref: entity_ref,
                })
                .collect();
            (
                AsmDeltaState {
                    id: format!("{history_id}:state#{state_id}"),
                    parent: history_id.to_owned(),
                    byte_offset: 0,
                    state_id,
                    version_flag: 1,
                    state_flag: 0,
                    previous_ref: None,
                    next_ref: None,
                    node_index: state_id,
                    partner_ref: None,
                    owner_ref: 0,
                    bulletin_boards: Vec::new(),
                    records: Vec::new(),
                    transition: None,
                },
                Some(topology),
                versions,
            )
        };
        let make_history = |id: &str, state_ids: &[i64]| {
            crate::test_support::history::history(
                id.to_owned(),
                0,
                None,
                false,
                state_ids
                    .iter()
                    .map(|&state_id| make_state(id, state_id))
                    .collect(),
            )
        };
        let h_a = make_history("h_a", &[1, 2]);
        let h_b = make_history("h_b", &[10, 20]);
        let h_c = make_history("h_c", &[30]);
        let histories = vec![h_a, h_b, h_c];
        let histories_by_id: HashMap<&str, usize> = histories
            .iter()
            .enumerate()
            .map(|(i, h)| (h.id.as_str(), i))
            .collect();
        let mut scope_histories = HashMap::new();
        scope_histories.insert("s1".to_owned(), "h_a".to_owned());
        scope_histories.insert("s2".to_owned(), "h_b".to_owned());
        scope_histories.insert("s3".to_owned(), "h_b".to_owned());
        scope_histories.insert("s4".to_owned(), "h_a".to_owned());
        scope_histories.insert("s5".to_owned(), "h_c".to_owned());
        let entries = vec![
            HistoryScopeEntry {
                ordinal: 1,
                scope_id: "s1",
                state_id: 1,
            },
            HistoryScopeEntry {
                ordinal: 2,
                scope_id: "s2",
                state_id: 10,
            },
            HistoryScopeEntry {
                ordinal: 3,
                scope_id: "s3",
                state_id: 20,
            },
            HistoryScopeEntry {
                ordinal: 4,
                scope_id: "s4",
                state_id: 2,
            },
            // Forward-ordered scope after sketch ordinal 5 must be excluded.
            HistoryScopeEntry {
                ordinal: 6,
                scope_id: "s5",
                state_id: 30,
            },
        ];
        let (siblings, known) = preceding_sibling_history_state_indices(
            Some(&entries),
            5,
            Some(0),
            &scope_histories,
            &histories_by_id,
            &histories,
        );
        // Only h_b's latest preceding state (20) is eligible; h_a is primary
        // and h_c is forward-ordered after ordinal 5.
        let summary: Vec<(&str, i64)> = siblings
            .iter()
            .map(|&(h_idx, s_idx)| {
                (
                    histories[h_idx].id.as_str(),
                    histories[h_idx].states()[s_idx].state_id,
                )
            })
            .collect();
        assert_eq!(summary, vec![("h_b", 20)]);
        assert!(known);

        // History h_b does not hold the state of this scope.
        let absent = [HistoryScopeEntry {
            ordinal: 3,
            scope_id: "s3",
            state_id: 99,
        }];
        assert_eq!(
            preceding_sibling_history_state_indices(
                Some(&absent),
                5,
                Some(0),
                &scope_histories,
                &histories_by_id,
                &histories,
            ),
            (Vec::new(), false)
        );
    }

    /// A sketch at ordinal 6 follows a mirror that makes the history 1 from
    /// the body of the history 0.
    #[test]
    fn a_recipe_is_matched_in_the_history_of_the_body_that_its_selection_names() {
        let entry = |ordinal, scope_id, state_id| HistoryScopeEntry {
            ordinal,
            scope_id,
            state_id,
        };
        let entries = [
            entry(1, "body", 5),
            entry(2, "shared", 7),
            entry(3, "edit", 9),
            entry(4, "unstored", 8),
            entry(5, "mirror", 6),
            entry(7, "later", 11),
        ];
        let state_of = |scope_id: &str, state_id: i64| {
            let history = match scope_id {
                "body" | "edit" | "later" => 0,
                "mirror" => 1,
                _ => return None,
            };
            Some((history, usize::try_from(state_id).unwrap()))
        };
        let last = |entries: Option<&[HistoryScopeEntry<'_>]>, ordinal, history| {
            last_state_in_history(entries, ordinal, history, state_of, |_, state| state == 7)
        };
        let named = last(Some(&entries), 6, 0);
        assert_eq!(named, Some((0, 9)));
        assert_eq!(last(Some(&entries), 3, 0), None);
        assert_eq!(last(Some(&entries), 2, 0), Some((0, 5)));
        assert_eq!(last(Some(&entries), 6, 2), None);
        assert_eq!(last(None, 6, 0), None);

        let entering = state_of("mirror", 6);
        assert_eq!(named_history_first(entering, named), (named, entering));
        assert_eq!(named_history_first(entering, None), (entering, None));
        assert_eq!(named_history_first(None, named), (named, None));
        assert_eq!(
            named_history_first(entering, Some((1, 4))),
            (entering, None)
        );
    }

    const SKETCH: u32 = 1500;
    const GROUP: u32 = 1510;
    const SELECTION: u32 = 1520;
    const BODY_NODE: u32 = 1540;
    const BODY_SCOPE: u32 = 1400;
    const COPY_SCOPE: u32 = 1450;

    /// A design whose one projection group selects the edge with the token `7`
    /// of the record 700, on the body that `BODY_SCOPE` creates. The selection
    /// stores the flag byte `flag`.
    fn projected_edge_archive(flag: u8) -> Vec<u8> {
        use crate::test_support::{lp_ascii, lp_utf16, push_reference_u64};
        const COMPANION: (&str, u32) = ("6CCF41D5-40BE-48ED-A834-18F3EAED6C57", 1);
        let words = |out: &mut Vec<u8>, words: &[u32]| {
            for word in words {
                out.extend_from_slice(&word.to_le_bytes());
            }
        };
        let mut records = crate::test_support::record_archive::RecordArchive::new();
        records.derive(
            RECIPE_SELECTION_GUID,
            "6144EA59-3ACA-4172-9F14-A6531E94D69B",
        );
        crate::test_support::operand_records::append_group(
            &mut records,
            SKETCH,
            GROUP,
            0x81,
            SELECTION,
        );

        let mut selection = vec![0; 11];
        selection.push(flag);
        push_reference_u64(&mut selection, u64::from(SELECTION + 3));
        words(&mut selection, &[1]);
        lp_utf16(&mut selection, "11111111-2222-3333-4444-555555555555");
        lp_utf16(&mut selection, "66666666-7777-8888-9999-AAAAAAAAAAAA");
        words(&mut selection, &[2, 0, 0, 1]);
        push_reference_u64(&mut selection, u64::from(BODY_NODE));
        records.append((RECIPE_SELECTION_GUID, 3), SELECTION, &selection, &[]);
        for nested in [SELECTION + 1, SELECTION + 2] {
            records.append_unpaired(COMPANION, nested, &[0; 10]);
        }
        let mut recipe = vec![0; 10];
        words(&mut recipe, &[1, 3, 1]);
        // One operand: selector, token, token integer, one reference, zero.
        words(&mut recipe, &[1]);
        lp_ascii(&mut recipe, "7");
        words(&mut recipe, &[7, 1, 700, 0]);
        words(&mut recipe, &[0]);
        lp_ascii(&mut recipe, "edge_recipe_data");
        words(&mut recipe, &[u32::MAX; 2]);
        records.append_unpaired(COMPANION, SELECTION + 3, &recipe);
        records.append_unpaired(COMPANION, SELECTION + 4, &[0; 10]);

        let mut node = vec![0; 10];
        lp_utf16(&mut node, "20000000-0000-0000-0000-000000000001");
        node.extend_from_slice(&[0, 1]);
        push_reference_u64(&mut node, u64::from(BODY_NODE + 10));
        push_reference_u64(&mut node, u64::from(BODY_SCOPE));
        let class = (crate::records::presentation::BROWSER_NODE_TYPE_GUID, 1);
        records.append(class, BODY_NODE, &node, &[]);
        let smbh = crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh();
        records.finish(&smbh, SKETCH)
    }

    /// The source of the projected edge where the scopes `scopes` commit the
    /// state 5 of the body and the state 9 of its mirrored copy to `histories`:
    /// its blob, its state, and whether its history is assumed.
    fn projected_edge_source(
        flag: u8,
        scopes: &[u32],
        histories: &[AsmHistory],
    ) -> Option<(String, i64, bool)> {
        let scan_source = |scan: &ContainerScan<'_>| {
            let entry = scan
                .entries
                .iter()
                .find(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
                .unwrap();
            let stream = crate::ids::native_scope(&entry.name);
            let scope_id = |record: u32| format!("{stream}:design-parameter-scope#{record}");
            let scopes: Vec<_> = scopes
                .iter()
                .map(|&record| {
                    let state = match record {
                        BODY_SCOPE => Some(5),
                        COPY_SCOPE => Some(9),
                        _ => None,
                    };
                    let kind = if state.is_some() {
                        DesignFeatureKind::Split
                    } else {
                        DesignFeatureKind::Sketch
                    };
                    let mut scope = DesignParameterScope::empty(&scope_id(record), kind, record);
                    if let Some(state) = state {
                        scope
                            .try_edit(|draft| {
                                draft.history_state_id = Some(state);
                                draft.previous_history_state_id = Some(state - 1);
                                draft.layout_fixture_tail();
                            })
                            .unwrap();
                    }
                    scope
                })
                .collect();
            let bytes = scan.entry_bytes(&entry.name).unwrap();
            let meta = metadata_for_bulk_stream(scan, &entry.name)
                .unwrap()
                .unwrap();
            let headers: Vec<_> = crate::metastream::primary_record_frames(&meta, bytes.len())
                .unwrap()
                .into_iter()
                .map(|frame| DesignRecordHeader {
                    id: format!("{stream}:design-record-header#{}", frame.start),
                    record_index: u32::try_from(frame.entity_id).unwrap(),
                    class_tag: std::str::from_utf8(&bytes[frame.start + 4..frame.start + 7])
                        .unwrap()
                        .to_owned()
                        .try_into()
                        .unwrap(),
                    byte_offset: u64::try_from(frame.start).unwrap(),
                })
                .collect();
            let mut recipes = crate::design::decode::parameters::decode_recipes(scan).unwrap();
            recipes.retain(|recipe| recipe.kind == ConstructionRecipeKind::Edge);
            let scope_histories: HashMap<String, String> = histories
                .iter()
                .map(|history| {
                    let body = history.states().iter().any(|state| state.state_id == 5);
                    let record = if body { BODY_SCOPE } else { COPY_SCOPE };
                    (scope_id(record), history.id.clone())
                })
                .collect();
            let mut derivations = vec![SketchDerivation {
                id: format!("{stream}:sketch-derivation#100"),
                record_index: 100,
                byte_offset: 100,
                version: 1,
                projected: true,
                kind: 3,
                sketch_reference: SKETCH,
                source_reference: GROUP,
                results: vec![Some(1)],
                resolved_source: None,
                resolved_sketch_source: None,
                sibling_candidates: Vec::new(),
                sibling_occurrence_records: Vec::new(),
                assumed_source: None,
            }];
            let ctx = cadmpeg_core::decode::test_support::service_decode_context();
            resolve_sketch_derivation_sources(
                &ctx,
                scan,
                &mut derivations,
                &SourceResolutionInputs {
                    scopes: &scopes,
                    timelines: &crate::design::test_support::synthetic_feature_timelines(&scopes),
                    headers: &headers,
                    recipes: &recipes,
                    histories,
                    scope_histories: &scope_histories,
                    sketch_points: &[],
                    sketch_curves: &[],
                    placements: &[],
                    foot_origin: &BTreeSet::new(),
                    linear_tolerance: 1.0e-6,
                },
            )
            .unwrap();
            let source = derivations.remove(0).resolved_source?;
            assert_eq!(
                (source.entity_kind, source.slot, source.member_record_index),
                (SketchDerivationEntityKind::Edge, 100, SELECTION)
            );
            Some((source.brep_source?, source.state_id, source.history_assumed))
        };
        crate::test_support::zip_fixture::with_scan(&projected_edge_archive(flag), scan_source)
    }

    #[test]
    fn a_projected_edge_lies_on_the_named_body_and_a_match_elsewhere_is_assumed() {
        let body = body_state_with_inserted("f3d:Breps/BREP.body.smbh:asm-history#0", 5, vec![1]);
        let copy = body_state_with_inserted("f3d:Breps/BREP.copy.smbh:asm-history#0", 9, vec![1]);
        let mut unmatched = body.clone();
        crate::test_support::history::edit(&mut unmatched, 0, |topology, _| {
            topology.persistent_subentity_tags.clear();
        });
        let on_body = |assumed| Some(("body.smbh".to_owned(), 5, assumed));
        let on_copy = |assumed| Some(("copy.smbh".to_owned(), 9, assumed));

        let all = [BODY_SCOPE, COPY_SCOPE, SKETCH];
        let histories = [body.clone(), copy.clone()];
        assert_eq!(projected_edge_source(0, &all, &histories), on_body(false));
        // The body is the last changed one.
        let body_last = [COPY_SCOPE, BODY_SCOPE, SKETCH];
        assert_eq!(
            projected_edge_source(0, &body_last, &histories),
            on_body(false)
        );
        // The flag byte keeps the source and marks it as assumed.
        assert_eq!(projected_edge_source(1, &all, &histories), on_body(true));
        assert_eq!(
            projected_edge_source(1, &body_last, &histories),
            on_body(true)
        );
        assert_eq!(
            projected_edge_source(1, &[BODY_SCOPE, SKETCH], &histories[..1]),
            on_body(false)
        );
        // The history of the body holds no match.
        let histories = [unmatched, copy.clone()];
        assert_eq!(projected_edge_source(0, &all, &histories), on_copy(true));
        assert_eq!(
            projected_edge_source(0, &body_last, &histories),
            on_copy(true)
        );
        // No scope creates the body, with two histories and with one.
        let without_creator = [COPY_SCOPE, SKETCH];
        let histories = [body, copy.clone()];
        assert_eq!(
            projected_edge_source(0, &without_creator, &histories),
            on_copy(true)
        );
        assert_eq!(
            projected_edge_source(0, &without_creator, &[copy]),
            on_copy(false)
        );
    }

    #[test]
    fn a_match_in_the_entering_history_precedes_the_other_histories() {
        let face = |history_index, slot| SourceHit {
            history_index,
            entity_kind: SketchDerivationEntityKind::Face,
            state_id: 6,
            slot,
        };
        let both = [face(1, 434), face(2, 20)];
        assert_eq!(one_match(&both, Some(1)), Some(face(1, 434)));
        assert_eq!(one_match(&both, Some(3)), None);
        assert_eq!(one_match(&both, None), None);
        assert_eq!(one_match(&both[1..], Some(1)), Some(face(2, 20)));
        assert_eq!(one_match(&[], Some(1)), None);
    }

    #[test]
    fn sibling_history_states_allow_primary_when_none_and_dedup_multiple_states() {
        use crate::history_records::AsmDeltaState;

        let make_state = |history_id: &str, state_id: i64| {
            let mut topology = box_corner_topology();
            topology.faces.sort_unstable();
            topology.face_loops.sort_by_key(|row| row.owner_ref);
            topology
                .persistent_subentity_tags
                .sort_by_key(|row| row.entity_ref);
            let versions = [10, 20, 30]
                .into_iter()
                .map(|entity_ref| crate::history_records::AsmEntityVersion {
                    entity_ref,
                    record_ref: entity_ref,
                })
                .collect();
            (
                AsmDeltaState {
                    id: format!("{history_id}:state#{state_id}"),
                    parent: history_id.to_owned(),
                    byte_offset: 0,
                    state_id,
                    version_flag: 1,
                    state_flag: 0,
                    previous_ref: None,
                    next_ref: None,
                    node_index: state_id,
                    partner_ref: None,
                    owner_ref: 0,
                    bulletin_boards: Vec::new(),
                    records: Vec::new(),
                    transition: None,
                },
                Some(topology),
                versions,
            )
        };
        let h_a = crate::test_support::history::history(
            "h_a".to_owned(),
            0,
            None,
            false,
            vec![make_state("h_a", 1)],
        );
        let h_b = crate::test_support::history::history(
            "h_b".to_owned(),
            0,
            None,
            false,
            vec![make_state("h_b", 10)],
        );
        let histories = vec![h_a, h_b];
        let histories_by_id: HashMap<&str, usize> = histories
            .iter()
            .enumerate()
            .map(|(i, h)| (h.id.as_str(), i))
            .collect();
        let mut scope_histories = HashMap::new();
        scope_histories.insert("s1".to_owned(), "h_a".to_owned());
        scope_histories.insert("s2".to_owned(), "h_b".to_owned());
        let entries = vec![
            HistoryScopeEntry {
                ordinal: 1,
                scope_id: "s1",
                state_id: 1,
            },
            HistoryScopeEntry {
                ordinal: 2,
                scope_id: "s2",
                state_id: 10,
            },
        ];
        // When primary is absent, both preceding sibling histories are returned
        // (most recent first), so uniqueness check rejects ambiguous hits.
        let (siblings, _) = preceding_sibling_history_state_indices(
            Some(&entries),
            3,
            None,
            &scope_histories,
            &histories_by_id,
            &histories,
        );
        let summary: Vec<(&str, i64)> = siblings
            .iter()
            .map(|&(h_idx, s_idx)| {
                (
                    histories[h_idx].id.as_str(),
                    histories[h_idx].states()[s_idx].state_id,
                )
            })
            .collect();
        assert_eq!(summary, vec![("h_b", 10), ("h_a", 1)]);
    }

    fn write_header(buf: &mut Vec<u8>, tag: &str, record_index: u32) -> usize {
        let start = buf.len();
        buf.extend_from_slice(&3u32.to_le_bytes());
        buf.extend_from_slice(tag.as_bytes());
        buf.extend_from_slice(&record_index.to_le_bytes());
        start
    }

    fn write_local_ref(buf: &mut Vec<u8>, target: u32) {
        buf.push(1);
        buf.extend_from_slice(&u64::from(target).to_le_bytes());
        buf.extend_from_slice(&[0; 2]);
    }

    fn write_lp_utf16(buf: &mut Vec<u8>, text: &str) {
        let units: Vec<u16> = text.encode_utf16().collect();
        buf.extend_from_slice(&u32::try_from(units.len()).unwrap().to_le_bytes());
        for unit in units {
            buf.extend_from_slice(&unit.to_le_bytes());
        }
    }

    fn synth_meta_types() -> Vec<(String, u32)> {
        vec![
            (DIRECT_SELECTION_GUID.to_owned(), 1), // tag 256
            (CARRIER_POINT_GUID.to_owned(), 0),    // tag 257
            (CARRIER_LINE_GUID.to_owned(), 0),     // tag 258
            (CARRIER_ARC_GUID.to_owned(), 0),      // tag 259
            (TRACKING_WRAPPER_GUID.to_owned(), 2), // tag 260
            (POINT_IDENTITY_GUID.to_owned(), 0),   // tag 261
            (CURVE_IDENTITY_GUID.to_owned(), 0),   // tag 262
            (CARRIER_SPLINE_GUID.to_owned(), 2),   // tag 263
        ]
    }

    fn write_direct_member(
        buf: &mut Vec<u8>,
        member_index: u32,
        carrier_rid: u32,
    ) -> DesignRecordHeader {
        let offset = write_header(buf, "256", member_index);
        buf.extend_from_slice(&[0; 10]);
        write_local_ref(buf, member_index + 3);
        buf.extend_from_slice(&1u32.to_le_bytes());
        write_lp_utf16(buf, "ee605e77-8109-4b60-ac2b-672ffcc0142f");
        write_lp_utf16(buf, "32071897-cdc4-440f-844d-c9b333d271d2");
        buf.extend_from_slice(&2u32.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf.extend_from_slice(&1u32.to_le_bytes());
        write_local_ref(buf, carrier_rid);
        DesignRecordHeader {
            id: format!("f3d:s:design-record-header#{offset}"),
            record_index: member_index,
            byte_offset: u64::try_from(offset).unwrap(),
            class_tag: "256".to_owned().try_into().unwrap(),
        }
    }

    fn write_wrapper(buf: &mut Vec<u8>, wrapper_rid: u32, target_rid: u32, extended: bool) {
        write_header(buf, "260", wrapper_rid);
        if extended {
            buf.extend_from_slice(&[0; 9]);
            buf.extend_from_slice(&[1, 0, 0, 0, 0]);
        } else {
            buf.extend_from_slice(&[0; 10]);
        }
        write_local_ref(buf, target_rid);
    }

    fn write_point_id(buf: &mut Vec<u8>, rid: u32, owner: u32, pid: u64) {
        write_header(buf, "261", rid);
        buf.extend_from_slice(&[0; 10]);
        buf.extend_from_slice(&u64::from(owner).to_le_bytes());
        buf.extend_from_slice(&pid.to_le_bytes());
    }

    fn write_curve_id(buf: &mut Vec<u8>, rid: u32, owner: u32, primary: u32, secondary: u32) {
        write_header(buf, "262", rid);
        buf.extend_from_slice(&[0; 10]);
        buf.extend_from_slice(&0u64.to_le_bytes());
        buf.extend_from_slice(&u64::from(owner).to_le_bytes());
        buf.extend_from_slice(&primary.to_le_bytes());
        buf.extend_from_slice(&secondary.to_le_bytes());
    }

    fn synth_sketch_point(
        stream: &str,
        record_index: u32,
        owner: u32,
        pid: u64,
        incident_curves: Vec<u32>,
    ) -> SketchPoint {
        use crate::records::sketch_geometry::{
            SketchPointClosure, SketchPointCompanion, SketchPointDraft, SketchPointRecordForm,
        };
        SketchPoint::try_from(SketchPointDraft {
            id: format!("f3d:{stream}:sketch-point#{record_index}"),
            record_index,
            owner_reference: Some(owner),
            geometry_group: None,
            class_tag: "262".to_owned().try_into().unwrap(),
            byte_offset: u64::from(record_index),
            coordinate_offset: 89,
            record_form: SketchPointRecordForm::Version11 {
                depth: 0.0,
                entity_genesis: None,
                padded_paired_reference: false,
                derived_type: false,
                companion_prefix_present_zero: false,
                persistent_id: std::num::NonZeroU64::new(pid).unwrap(),
                flags: [false; 8],
                closure: SketchPointClosure::Selector0State1,
            },
            companion: SketchPointCompanion { incident_curves },
            paired_reference: record_index + 1,
            coordinates: cadmpeg_ir::math::Point2::new(0.0, 0.0),
        })
        .unwrap()
    }

    fn synth_sketch_curve(
        stream: &str,
        record_index: u32,
        owner: u32,
        primary_id: u64,
        secondary_id: u64,
    ) -> SketchCurveIdentity {
        SketchCurveIdentity {
            id: format!("f3d:{stream}:sketch-curve-identity#{record_index}"),
            record_index,
            owner_reference: Some(owner),
            geometry_group: None,
            class_tag: "276".to_owned().try_into().unwrap(),
            byte_offset: u64::from(record_index),
            geometry_offset: 133,
            entity_genesis: None,
            primary_id: std::num::NonZeroU64::new(primary_id).unwrap(),
            secondary_id,
            geometry: None,
            planar_z_noise: None,
            tail_marker: Some(0),
            construction: Some(false),
            fixed: Some(false),
        }
    }

    fn body_state_with_inserted(history_id: &str, state_id: i64, inserted: Vec<i64>) -> AsmHistory {
        use crate::history_records::AsmDeltaState;
        let make_topo = |bodies: Vec<i64>| {
            let mut topology = box_corner_topology();
            topology.bodies = bodies;
            topology.faces.sort_unstable();
            topology.face_loops.sort_by_key(|row| row.owner_ref);
            topology
                .persistent_subentity_tags
                .sort_by_key(|row| row.entity_ref);
            topology
        };
        let make_state = |sid: i64, next_ref: Option<i64>| AsmDeltaState {
            id: format!("{history_id}:state#{sid}"),
            parent: history_id.to_owned(),
            byte_offset: 0,
            state_id: sid,
            version_flag: 1,
            state_flag: 0,
            previous_ref: None,
            next_ref,
            node_index: sid,
            partner_ref: None,
            owner_ref: 0,
            bulletin_boards: Vec::new(),
            records: Vec::new(),
            transition: None,
        };
        let prev_id = state_id - 1;
        crate::test_support::history::history(
            history_id.to_owned(),
            0,
            None,
            false,
            vec![
                (
                    make_state(state_id, Some(prev_id)),
                    Some(make_topo(inserted)),
                    Vec::new(),
                ),
                (
                    make_state(prev_id, None),
                    Some(make_topo(Vec::new())),
                    Vec::new(),
                ),
            ],
        )
    }

    #[test]
    fn body_slot_in_state_requires_single_live_inserted_body_and_matching_history() {
        let history = body_state_with_inserted("h_a", 5, vec![1]);
        let mut live_topology = box_corner_topology();
        live_topology.bodies = vec![1];
        assert_eq!(
            resolve_body_slot_in_state(Some("h_a"), 5, &history, &live_topology),
            Some(1)
        );
        // Bound to another history -> rejected.
        assert_eq!(
            resolve_body_slot_in_state(Some("h_b"), 5, &history, &live_topology),
            None
        );
        // Body no longer live in entering state -> rejected.
        let mut dead_topology = box_corner_topology();
        dead_topology.bodies = vec![2];
        assert_eq!(
            resolve_body_slot_in_state(Some("h_a"), 5, &history, &dead_topology),
            None
        );
        // Missing creator state -> rejected.
        assert_eq!(
            resolve_body_slot_in_state(Some("h_a"), 99, &history, &live_topology),
            None
        );
        // Multiple inserted bodies -> rejected.
        let multi = body_state_with_inserted("h_a", 5, vec![1, 2]);
        assert_eq!(
            resolve_body_slot_in_state(Some("h_a"), 5, &multi, &live_topology),
            None
        );
    }

    #[test]
    fn direct_point_carrier_resolves_wrapped_and_direct_identities_and_rejects_forward() {
        let stream = "Design1/BulkStream.dat";
        let meta_types = synth_meta_types();
        let pt = synth_sketch_point(stream, 350, 100, 131, vec![]);
        let mut points = HashMap::new();
        points.insert((stream, 100, 131), Some(&pt));
        let curves_id = HashMap::new();
        let curves_rec = HashMap::new();
        let mut ordinals = HashMap::new();
        ordinals.insert((stream, 100), 1u64);
        ordinals.insert((stream, 200), 2u64);

        // Wrapped (+174 -> CB4F4CC2 -> D95DBAC0).
        let mut bytes = Vec::new();
        let header = write_direct_member(&mut bytes, 447, 454);
        let c_start = write_header(&mut bytes, "257", 454);
        bytes.resize(c_start + 174, 0);
        write_local_ref(&mut bytes, 455);
        write_wrapper(&mut bytes, 455, 456, false);
        write_point_id(&mut bytes, 456, 100, 131);
        let offsets = IndexedRecordOffsets::build(&bytes);
        assert_eq!(
            resolve_direct_selection_member(
                &DirectSelectionContext {
                    bytes: &bytes,
                    offsets: &offsets,
                    meta_types: &meta_types,
                    stream,
                    source_ordinals: &ordinals,
                    points_by_owner_pid: &points,
                    curves_by_owner_id: &curves_id,
                    curves_by_owner_record: &curves_rec,
                },
                &header,
                200,
                2,
            ),
            Some((SketchDerivationSketchEntityKind::Point, pt.id.clone(), 100))
        );
        // Forward-ordered (owner ordinal 1 >= sketch ordinal 1) -> rejected.
        assert_eq!(
            resolve_direct_selection_member(
                &DirectSelectionContext {
                    bytes: &bytes,
                    offsets: &offsets,
                    meta_types: &meta_types,
                    stream,
                    source_ordinals: &ordinals,
                    points_by_owner_pid: &points,
                    curves_by_owner_id: &curves_id,
                    curves_by_owner_record: &curves_rec,
                },
                &header,
                200,
                1,
            ),
            None
        );

        // Direct (+170..176 == [0, 1, 0, 0, 0, 0], ref at +176 -> D95DBAC0).
        let mut bytes2 = Vec::new();
        let header2 = write_direct_member(&mut bytes2, 447, 454);
        let c2 = write_header(&mut bytes2, "257", 454);
        bytes2.resize(c2 + 170, 0);
        bytes2.extend_from_slice(&[0, 1, 0, 0, 0, 0]);
        write_local_ref(&mut bytes2, 456);
        write_point_id(&mut bytes2, 456, 100, 131);
        let offsets2 = IndexedRecordOffsets::build(&bytes2);
        assert_eq!(
            resolve_direct_selection_member(
                &DirectSelectionContext {
                    bytes: &bytes2,
                    offsets: &offsets2,
                    meta_types: &meta_types,
                    stream,
                    source_ordinals: &ordinals,
                    points_by_owner_pid: &points,
                    curves_by_owner_id: &curves_id,
                    curves_by_owner_record: &curves_rec,
                },
                &header2,
                200,
                2,
            ),
            Some((SketchDerivationSketchEntityKind::Point, pt.id.clone(), 100))
        );
        // Duplicate/ambiguous point entry -> rejected.
        let mut ambiguous = HashMap::new();
        ambiguous.insert((stream, 100, 131), None);
        assert_eq!(
            resolve_direct_selection_member(
                &DirectSelectionContext {
                    bytes: &bytes2,
                    offsets: &offsets2,
                    meta_types: &meta_types,
                    stream,
                    source_ordinals: &ordinals,
                    points_by_owner_pid: &ambiguous,
                    curves_by_owner_id: &curves_id,
                    curves_by_owner_record: &curves_rec,
                },
                &header2,
                200,
                2,
            ),
            None
        );
    }

    #[test]
    fn direct_line_carrier_requires_unique_shared_incident_curve() {
        let stream = "Design1/BulkStream.dat";
        let meta_types = synth_meta_types();
        let p1 = synth_sketch_point(stream, 554, 100, 120, vec![600, 601]);
        let p2 = synth_sketch_point(stream, 556, 100, 121, vec![600, 602]);
        let curve = synth_sketch_curve(stream, 600, 100, 12, 0);
        let mut points = HashMap::new();
        points.insert((stream, 100, 120), Some(&p1));
        points.insert((stream, 100, 121), Some(&p2));
        let mut curves_rec = HashMap::new();
        curves_rec.insert((stream, 100, 600), Some(&curve));
        let curves_id = HashMap::new();
        let mut ordinals = HashMap::new();
        ordinals.insert((stream, 100), 1u64);

        let mut bytes = Vec::new();
        let header = write_direct_member(&mut bytes, 1420, 1427);
        let c_start = write_header(&mut bytes, "258", 1427);
        bytes.resize(c_start + 69, 0);
        write_local_ref(&mut bytes, 1430);
        bytes.push(0); // +80
        write_local_ref(&mut bytes, 1432);
        write_wrapper(&mut bytes, 1430, 1431, false);
        write_point_id(&mut bytes, 1431, 100, 120);
        write_wrapper(&mut bytes, 1432, 1433, false);
        write_point_id(&mut bytes, 1433, 100, 121);
        let offsets = IndexedRecordOffsets::build(&bytes);

        assert_eq!(
            resolve_direct_selection_member(
                &DirectSelectionContext {
                    bytes: &bytes,
                    offsets: &offsets,
                    meta_types: &meta_types,
                    stream,
                    source_ordinals: &ordinals,
                    points_by_owner_pid: &points,
                    curves_by_owner_id: &curves_id,
                    curves_by_owner_record: &curves_rec,
                },
                &header,
                200,
                2,
            ),
            Some((
                SketchDerivationSketchEntityKind::Curve,
                curve.id.clone(),
                100
            ))
        );

        // Two shared incident curves -> ambiguous, rejected.
        let p2_amb = synth_sketch_point(stream, 556, 100, 121, vec![600, 601]);
        let mut amb_points = HashMap::new();
        amb_points.insert((stream, 100, 120), Some(&p1));
        amb_points.insert((stream, 100, 121), Some(&p2_amb));
        assert_eq!(
            resolve_direct_selection_member(
                &DirectSelectionContext {
                    bytes: &bytes,
                    offsets: &offsets,
                    meta_types: &meta_types,
                    stream,
                    source_ordinals: &ordinals,
                    points_by_owner_pid: &amb_points,
                    curves_by_owner_id: &curves_id,
                    curves_by_owner_record: &curves_rec,
                },
                &header,
                200,
                2,
            ),
            None
        );
    }

    #[test]
    fn direct_arc_carrier_resolves_extended_wrapper_curve_identity() {
        let stream = "Design1/BulkStream.dat";
        let meta_types = synth_meta_types();
        let curve = synth_sketch_curve(stream, 700, 100, 165, 113);
        let mut curves_id = HashMap::new();
        curves_id.insert((stream, 100, 165, 113), Some(&curve));
        let curves_rec = HashMap::new();
        let points = HashMap::new();
        let mut ordinals = HashMap::new();
        ordinals.insert((stream, 100), 1u64);

        let mut bytes = Vec::new();
        let header = write_direct_member(&mut bytes, 3577, 3801);
        let c_start = write_header(&mut bytes, "259", 3801);
        bytes.resize(c_start + 121, 0);
        write_local_ref(&mut bytes, 3802); // ends at c_start + 132
        write_wrapper(&mut bytes, 3802, 3803, true);
        write_curve_id(&mut bytes, 3803, 100, 165, 113);
        let offsets = IndexedRecordOffsets::build(&bytes);

        assert_eq!(
            resolve_direct_selection_member(
                &DirectSelectionContext {
                    bytes: &bytes,
                    offsets: &offsets,
                    meta_types: &meta_types,
                    stream,
                    source_ordinals: &ordinals,
                    points_by_owner_pid: &points,
                    curves_by_owner_id: &curves_id,
                    curves_by_owner_record: &curves_rec,
                },
                &header,
                200,
                2,
            ),
            Some((
                SketchDerivationSketchEntityKind::Curve,
                curve.id.clone(),
                100
            ))
        );
        // Self-reference (owner == sketch_reference) -> rejected.
        assert_eq!(
            resolve_direct_selection_member(
                &DirectSelectionContext {
                    bytes: &bytes,
                    offsets: &offsets,
                    meta_types: &meta_types,
                    stream,
                    source_ordinals: &HashMap::new(),
                    points_by_owner_pid: &points,
                    curves_by_owner_id: &curves_id,
                    curves_by_owner_record: &curves_rec,
                },
                &header,
                100,
                2,
            ),
            None
        );
    }

    #[test]
    fn visit_histories_with_topology_ctx_matches_serial_and_commits_refusals() {
        let h_a = body_state_with_inserted("h_a", 1, vec![10]);
        let h_b = body_state_with_inserted("h_b", 2, vec![20]);
        let h_c = body_state_with_inserted("h_c", 3, vec![30]);
        let histories = vec![h_a, h_b, h_c];
        let jobs = vec![(0, 0, 100usize), (1, 0, 101usize), (2, 0, 102usize)];

        let run = |ctx: &DecodeContext<'_>, parallel: bool| {
            let batches = crate::history::binding_histories::visit_histories_with_topology_ctx(
                ctx,
                &histories,
                jobs.clone(),
                parallel,
                |local_ctx,
                 _all,
                 h,
                 s,
                 topology,
                 group,
                 out: &mut Vec<(usize, usize, usize, usize)>| {
                    for &&tag in group {
                        drop(local_ctx.enter_nested("derivation ctx parity"));
                        out.push((tag, h, s, topology.bodies.len()));
                    }
                },
            );
            let mut flat: Vec<_> = batches.into_iter().flatten().collect();
            flat.sort_unstable();
            flat
        };

        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::service();
        let (ctx_par, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let (ctx_ser, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let par = run(&ctx_par, true);
        let ser = run(&ctx_ser, false);
        assert_eq!(par, ser);
        assert_eq!(par.len(), 3);

        // With a tight nesting limit that forces refusal on fork commit, the helper
        // falls back serially and returns the exact same results.
        let mut tight = cadmpeg_core::decode::DecodePolicy::service();
        tight.limits.max_recursion_depth = 0;
        let (ctx_tight, _) = DecodeContext::from_root_bytes(&[], &arena, &tight).unwrap();
        let fallback = run(&ctx_tight, true);
        assert_eq!(fallback, ser);
    }

    #[test]
    fn direct_point_carrier_short_57_resolves_and_rejects_bad_flag_or_non_finite() {
        let stream = "Design1/BulkStream.dat";
        let meta_types = synth_meta_types();
        let pt = synth_sketch_point(stream, 500, 100, 101, vec![]);
        let mut points = HashMap::new();
        points.insert((stream, 100, 101), Some(&pt));
        let curves_id = HashMap::new();
        let curves_rec = HashMap::new();
        let mut ordinals = HashMap::new();
        ordinals.insert((stream, 100), 1u64);

        let build = |x: f64, flag: u8| {
            let mut bytes = Vec::new();
            let header = write_direct_member(&mut bytes, 657, 664);
            let c_start = write_header(&mut bytes, "257", 664);
            bytes.extend_from_slice(&[0; 10]);
            bytes.extend_from_slice(&x.to_le_bytes());
            bytes.extend_from_slice(&1.25f64.to_le_bytes());
            bytes.extend_from_slice(&0.0f64.to_le_bytes());
            bytes.push(flag);
            write_local_ref(&mut bytes, 665);
            assert_eq!(bytes.len() - c_start, 57);
            write_wrapper(&mut bytes, 665, 666, false);
            write_point_id(&mut bytes, 666, 100, 101);
            let offsets = IndexedRecordOffsets::build(&bytes);
            (bytes, offsets, header)
        };

        let (bytes, offsets, header) = build(0.5, 1);
        assert_eq!(
            resolve_direct_selection_member(
                &DirectSelectionContext {
                    bytes: &bytes,
                    offsets: &offsets,
                    meta_types: &meta_types,
                    stream,
                    source_ordinals: &ordinals,
                    points_by_owner_pid: &points,
                    curves_by_owner_id: &curves_id,
                    curves_by_owner_record: &curves_rec,
                },
                &header,
                200,
                2,
            ),
            Some((SketchDerivationSketchEntityKind::Point, pt.id.clone(), 100))
        );
        // Forward-ordered sketch -> rejected.
        assert_eq!(
            resolve_direct_selection_member(
                &DirectSelectionContext {
                    bytes: &bytes,
                    offsets: &offsets,
                    meta_types: &meta_types,
                    stream,
                    source_ordinals: &ordinals,
                    points_by_owner_pid: &points,
                    curves_by_owner_id: &curves_id,
                    curves_by_owner_record: &curves_rec,
                },
                &header,
                200,
                1,
            ),
            None
        );

        for (x, flag) in [(0.5, 0), (f64::NAN, 1)] {
            let (bad_bytes, bad_offsets, bad_header) = build(x, flag);
            assert_eq!(
                resolve_direct_selection_member(
                    &DirectSelectionContext {
                        bytes: &bad_bytes,
                        offsets: &bad_offsets,
                        meta_types: &meta_types,
                        stream,
                        source_ordinals: &ordinals,
                        points_by_owner_pid: &points,
                        curves_by_owner_id: &curves_id,
                        curves_by_owner_record: &curves_rec,
                    },
                    &bad_header,
                    200,
                    2,
                ),
                None
            );
        }
    }

    #[test]
    fn direct_line_carrier_resolves_trailing_curve_wrapper() {
        let stream = "Design1/BulkStream.dat";
        let meta_types = synth_meta_types();
        let curve = synth_sketch_curve(stream, 710, 100, 115, 0);
        let mut curves_id = HashMap::new();
        curves_id.insert((stream, 100, 115, 0), Some(&curve));
        let curves_rec = HashMap::new();
        let points = HashMap::new();
        let mut ordinals = HashMap::new();
        ordinals.insert((stream, 100), 1u64);

        let mut bytes = Vec::new();
        let header = write_direct_member(&mut bytes, 6234, 7023);
        let c_start = write_header(&mut bytes, "258", 7023);
        bytes.resize(c_start + 221, 0);
        write_local_ref(&mut bytes, 7024);
        write_wrapper(&mut bytes, 7024, 7025, false);
        write_curve_id(&mut bytes, 7025, 100, 115, 0);
        let offsets = IndexedRecordOffsets::build(&bytes);

        assert_eq!(
            resolve_direct_selection_member(
                &DirectSelectionContext {
                    bytes: &bytes,
                    offsets: &offsets,
                    meta_types: &meta_types,
                    stream,
                    source_ordinals: &ordinals,
                    points_by_owner_pid: &points,
                    curves_by_owner_id: &curves_id,
                    curves_by_owner_record: &curves_rec,
                },
                &header,
                200,
                2,
            ),
            Some((
                SketchDerivationSketchEntityKind::Curve,
                curve.id.clone(),
                100
            ))
        );
    }

    #[test]
    fn direct_spline_carrier_resolves_leading_secondary_and_rejects_both_nonzero() {
        let stream = "Design1/BulkStream.dat";
        let meta_types = synth_meta_types();
        let curve = synth_sketch_curve(stream, 720, 100, 3438, 3422);
        let mut curves_id = HashMap::new();
        curves_id.insert((stream, 100, 3438, 3422), Some(&curve));
        let curves_rec = HashMap::new();
        let points = HashMap::new();
        let mut ordinals = HashMap::new();
        ordinals.insert((stream, 100), 1u64);

        let build = |lead: u64, tail: u32| {
            let mut bytes = Vec::new();
            let header = write_direct_member(&mut bytes, 62806, 62868);
            let c_start = write_header(&mut bytes, "263", 62868);
            bytes.resize(c_start + 120, 0);
            write_local_ref(&mut bytes, 62869);
            write_wrapper(&mut bytes, 62869, 62870, false);
            write_header(&mut bytes, "262", 62870);
            bytes.extend_from_slice(&[0; 10]);
            bytes.extend_from_slice(&lead.to_le_bytes());
            bytes.extend_from_slice(&100u64.to_le_bytes());
            bytes.extend_from_slice(&3438u32.to_le_bytes());
            bytes.extend_from_slice(&tail.to_le_bytes());
            let offsets = IndexedRecordOffsets::build(&bytes);
            (bytes, offsets, header)
        };

        let (bytes, offsets, header) = build(3422, 0);
        assert_eq!(
            resolve_direct_selection_member(
                &DirectSelectionContext {
                    bytes: &bytes,
                    offsets: &offsets,
                    meta_types: &meta_types,
                    stream,
                    source_ordinals: &ordinals,
                    points_by_owner_pid: &points,
                    curves_by_owner_id: &curves_id,
                    curves_by_owner_record: &curves_rec,
                },
                &header,
                200,
                2,
            ),
            Some((
                SketchDerivationSketchEntityKind::Curve,
                curve.id.clone(),
                100
            ))
        );

        let (bad_bytes, bad_offsets, bad_header) = build(3422, 9);
        assert_eq!(
            resolve_direct_selection_member(
                &DirectSelectionContext {
                    bytes: &bad_bytes,
                    offsets: &bad_offsets,
                    meta_types: &meta_types,
                    stream,
                    source_ordinals: &ordinals,
                    points_by_owner_pid: &points,
                    curves_by_owner_id: &curves_id,
                    curves_by_owner_record: &curves_rec,
                },
                &bad_header,
                200,
                2,
            ),
            None
        );
    }

    /// The locators of a selection whose one locator record has `len` bytes
    /// and names an operation table with the occurrence path `path`.
    fn locators(len: usize, path: Option<&[u32]>, auxiliary: &[u32]) -> Option<OccurrenceLocators> {
        let types = vec![
            (LOCATOR_TYPE_GUID.to_owned(), 3),
            (crate::xref::operation_pose::TYPE_GUID.to_owned(), 4),
        ];
        let mut bytes = Vec::new();
        write_header(&mut bytes, "256", 500);
        bytes.extend_from_slice(&[0; 10]);
        bytes.push(1);
        bytes.extend_from_slice(&999_u64.to_le_bytes());
        bytes.resize(len - 28, 0);
        write_local_ref(&mut bytes, 200);
        write_local_ref(&mut bytes, 777);
        bytes.extend_from_slice(&[0; 6]);
        assert_eq!(bytes.len(), len);
        if let Some(path) = path {
            let count = u32::try_from(path.len()).unwrap().to_le_bytes();
            write_header(&mut bytes, "257", 999);
            // The high half of the record index, an empty name, the zero run,
            // and no dependency.
            bytes.extend_from_slice(&[0; 18]);
            bytes.extend_from_slice(&count);
            for occurrence in path {
                write_local_ref(&mut bytes, *occurrence);
            }
            bytes.push(2);
            bytes.extend_from_slice(&count);
            bytes.resize(bytes.len() + 4 * path.len(), 0);
            write_local_ref(&mut bytes, 700);
        }
        let auxiliary = auxiliary
            .iter()
            .map(|record| crate::records::identity::Located {
                value: *record,
                offset: 0,
            })
            .collect::<Vec<_>>();
        let index = Arc::new(IndexedRecordOffsets::build(&bytes));
        crate::test_support::zip_fixture::with_scan(
            include_bytes!("../../../../corpus/f3d/1WireRGBWController.f3d"),
            |scan| {
                compact_aux_occurrence_records(
                    AuxLocatorContext {
                        scan,
                        entry_name: "",
                        bytes: &bytes,
                        stream: STREAM,
                        expected_scope_record_index: 200,
                    },
                    &auxiliary,
                    &mut HashMap::from([(STREAM, Some(index))]),
                    &mut HashMap::from([(STREAM, Some(types))]),
                )
            },
        )
    }

    #[test]
    fn solved_results_need_one_occurrence_from_each_locator() {
        let found = |occurrences: &[u32], complete| {
            Some(OccurrenceLocators {
                occurrences: occurrences.to_vec(),
                complete,
            })
        };
        for (len, path, auxiliary, expected, placed) in [
            (62, None, &[][..], found(&[], true), true),
            (62, Some(&[300][..]), &[500], found(&[300], true), true),
            (62, Some(&[300, 301]), &[500], found(&[], false), false),
            (62, None, &[500], found(&[], false), false),
            // A locator with a transform.
            (190, Some(&[300]), &[500], None, false),
        ] {
            let read = locators(len, path, auxiliary);
            assert_eq!(read, expected, "{len} {path:?}");
            let results = placed_results(Some(ground_results(&[ALONG_X])), read.as_ref());
            assert_eq!(results.is_some(), placed, "{len} {path:?}");
        }
    }

    #[test]
    fn compact_derivation_locator_accepts_62b_and_rejects_transform_or_bad_fields() {
        let mut meta_types = vec![("00000000-0000-0000-0000-000000000000".to_owned(), 0)];
        meta_types.push((LOCATOR_TYPE_GUID.to_owned(), 3));
        let build =
            |len: usize, plac_variant: u8, scope_ref: u32, nested_ref: u32, tail_byte: u8| {
                let mut bytes = Vec::new();
                let start = write_header(&mut bytes, "257", 500);
                bytes.extend_from_slice(&[0; 10]);
                bytes.push(1);
                bytes.extend_from_slice(&999u64.to_le_bytes());
                if len == 62 {
                    bytes.extend_from_slice(&[0, 0, plac_variant, 0]);
                } else {
                    bytes.extend_from_slice(&[0, 0, 0]);
                    bytes.resize(bytes.len() + 128, 0);
                    bytes.push(0);
                }
                write_local_ref(&mut bytes, scope_ref);
                write_local_ref(&mut bytes, nested_ref);
                bytes.extend_from_slice(&[0, 0, 0, 0, 0, tail_byte]);
                assert_eq!(bytes.len() - start, len);
                let offsets = IndexedRecordOffsets::build(&bytes);
                (bytes, offsets)
            };

        for variant in [0u8, 1u8] {
            let (bytes, offsets) = build(62, variant, 200, 777, 0);
            assert_eq!(
                is_compact_derivation_locator(&bytes, &offsets, &meta_types, 200, 500),
                Some(999)
            );
        }
        // 190-byte transform locator -> rejected.
        let (bytes, offsets) = build(190, 0, 200, 777, 0);
        assert_eq!(
            is_compact_derivation_locator(&bytes, &offsets, &meta_types, 200, 500),
            None
        );
        // Wrong scope ref -> rejected.
        let (bytes, offsets) = build(62, 1, 201, 777, 0);
        assert_eq!(
            is_compact_derivation_locator(&bytes, &offsets, &meta_types, 200, 500),
            None
        );
        // Zero nested ref -> rejected.
        let (bytes, offsets) = build(62, 1, 200, 0, 0);
        assert_eq!(
            is_compact_derivation_locator(&bytes, &offsets, &meta_types, 200, 500),
            None
        );
        // Nonzero trailing byte -> rejected.
        let (bytes, offsets) = build(62, 1, 200, 777, 1);
        assert_eq!(
            is_compact_derivation_locator(&bytes, &offsets, &meta_types, 200, 500),
            None
        );
    }
}
