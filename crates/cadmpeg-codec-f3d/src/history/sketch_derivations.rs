// SPDX-License-Identifier: Apache-2.0
//! Decode sketch derivation source selection groups and resolve their recipe
//! members against the sketch's entering ASM history state.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{BudgetExhausted, DecodeContext, WorkBudget};
use cadmpeg_core::CodecError;

use super::body_closures::stable_ref;
use super::cache::SnapshotCache;
use super::face_operand_history::{
    bind_historical_recipe_reference_candidates, direct_face_recipe_candidates,
};
use super::face_recipe::{FaceRecipeIndex, MAX_FACE_RECIPE_MATCH_WORK};
use super::face_resolution::historical_brep_source;
use super::recipe_index::RecipeTopologyCache;
use super::topology_cache::{TopologyQueryCache, VertexBoundaryIndex};
use super::vertex_recipes::vertex_recipe_candidate;
use crate::container::ContainerScan;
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
use crate::history_records::states::unique_history_state;
use crate::history_records::{AsmHistoricalTopology, AsmHistory, HeldTopologies};
use crate::ids::native_stream;
use crate::metastream::IndexedRecordOffsets;
use crate::records::decal::DesignRecordHeader;
use crate::records::dimensions::DesignRecipeReference;
use crate::records::entity_header::DesignFeatureTimeline;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::feature::work_geometry::{DesignVertexRecipe, DesignVertexRecipeDraft};
use crate::records::recipes::{ConstructionRecipe, ConstructionRecipeKind};
use crate::records::sketch_geometry::{
    SketchDerivation, SketchDerivationEntityKind, SketchDerivationResolvedSource,
};
use crate::records::topology::extrude_selection::DesignOperandRole;
use crate::records::topology::face::DesignFaceOperand;

/// The recipe selection record type inside a sketch derivation source group.
const RECIPE_SELECTION_GUID: &str = "5662F619-2281-4AD9-93DC-1FCFDA1062E7";

/// Role code stored on projection/include sketch derivation source groups.
const DERIVATION_PROJECT_ROLE: u64 = 0x0000_0081_0000_0000;

/// Inputs needed to decode and resolve sketch derivation recipe sources.
pub(crate) struct SourceResolutionInputs<'a> {
    pub(crate) scopes: &'a [DesignParameterScope],
    pub(crate) timelines: &'a [DesignFeatureTimeline],
    pub(crate) headers: &'a [DesignRecordHeader],
    pub(crate) recipes: &'a [ConstructionRecipe],
    pub(crate) histories: &'a [AsmHistory],
    pub(crate) scope_histories: &'a HashMap<String, String>,
}

/// Resolve every sketch derivation whose source selection group is a complete
/// `2CA5A1CD` record carrying one `5662F619` recipe member that uniquely names
/// a live face, edge, or vertex in the sketch's entering ASM history state.
///
/// Derivations whose owning sketch is unordered, has no preceding
/// history-bearing feature in the same stream, uses an unsupported selection
/// record type, or resolves ambiguously stay untouched (`resolved_source: None`).
pub(crate) fn resolve_sketch_derivation_sources(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    derivations: &mut [SketchDerivation],
    inputs: &SourceResolutionInputs<'_>,
) -> Result<(), CodecError> {
    if derivations.is_empty() || inputs.histories.is_empty() {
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
    let entering_states = sketch_entering_states(inputs.scopes, inputs.timelines);
    let held = HeldTopologies::new(inputs.histories);
    let histories_by_id: HashMap<&str, &AsmHistory> = inputs
        .histories
        .iter()
        .map(|history| (history.id.as_str(), history))
        .collect();

    let mut recipes_by_stream: HashMap<&str, Vec<&ConstructionRecipe>> = HashMap::new();
    for recipe in inputs.recipes {
        if let Some(stream) = native_stream(&recipe.id) {
            recipes_by_stream.entry(stream).or_default().push(recipe);
        }
    }
    for list in recipes_by_stream.values_mut() {
        list.sort_by_key(|recipe| recipe.byte_offset);
    }

    let mut offsets_cache: HashMap<&str, Option<Arc<IndexedRecordOffsets>>> = HashMap::new();
    let mut primary_by_key_cache: HashMap<&str, HashMap<u32, String>> = HashMap::new();
    let mut caches = SketchDerivationCaches::default();

    for derivation in derivations.iter_mut() {
        derivation.resolved_source = None;
        let Some(stream) = native_stream(&derivation.id) else {
            continue;
        };
        let Some(&scope) = scopes_by_key.get(&(stream, derivation.sketch_reference)) else {
            continue;
        };
        if scope.kind() != DesignFeatureKind::Sketch {
            continue;
        }
        let Some(&(preceding_scope_id, state_id)) =
            entering_states.get(&(stream, derivation.sketch_reference))
        else {
            continue;
        };
        let bound_history = inputs
            .scope_histories
            .get(preceding_scope_id)
            .and_then(|history_id| histories_by_id.get(history_id.as_str()).copied())
            .and_then(|history| {
                let mut matches = history
                    .states()
                    .iter()
                    .filter(|state| state.state_id == state_id);
                let state = matches.next()?;
                matches.next().is_none().then_some((history, state))
            });
        let Some((history, state)) =
            bound_history.or_else(|| unique_history_state(inputs.histories, state_id))
        else {
            continue;
        };
        let Some(topology) = held.topology(history, state) else {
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
        if !member_guid.eq_ignore_ascii_case(RECIPE_SELECTION_GUID) {
            continue;
        }
        let Some(stream_recipes) = recipes_by_stream.get(stream) else {
            continue;
        };
        let offsets = offsets_cache
            .entry(stream)
            .or_insert_with(|| Some(Arc::new(IndexedRecordOffsets::build(bytes))));
        let Some(offsets) = offsets.as_deref() else {
            continue;
        };
        let Some((recipe_rec_offset, member_limit)) =
            recipe_record_bounds(offsets, member_header, bytes.len())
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
        let Some((entity_kind, slot)) = resolve_recipe_member(
            ctx,
            RecipeMember {
                bytes,
                offsets,
                stream,
                scope,
                group_record_index: group.record_index,
                member_header,
                member_end: member_limit,
                first_kind: first_recipe.kind,
                recipes: inputs.recipes,
            },
            topology,
            &mut caches,
        )?
        else {
            continue;
        };
        derivation.resolved_source = Some(SketchDerivationResolvedSource {
            member_record_index: member_index,
            state_id,
            brep_source: historical_brep_source(&history.id).map(str::to_owned),
            entity_kind,
            slot,
        });
    }
    Ok(())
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

/// For each `Sketch` scope in an ordered timeline, find the last
/// history-bearing feature scope and state that precedes it in the same stream.
fn sketch_entering_states<'a>(
    scopes: &'a [DesignParameterScope],
    timelines: &[DesignFeatureTimeline],
) -> HashMap<(&'a str, u32), (&'a str, i64)> {
    let source_ordinals = crate::design::features::ordinals(scopes, timelines).positions;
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
        let predecessor = scopes
            .iter()
            .filter_map(|candidate| {
                let candidate_stream = native_stream(&candidate.id)?;
                if candidate_stream != stream {
                    return None;
                }
                let candidate_ordinal =
                    *source_ordinals.get(&(candidate_stream, candidate.record_index))?;
                (candidate_ordinal < ordinal).then_some((
                    candidate_ordinal,
                    candidate.id.as_str(),
                    candidate.history_state_id()?,
                ))
            })
            .max_by_key(|(candidate_ordinal, _, _)| *candidate_ordinal);
        if let Some((_, scope_id, state_id)) = predecessor {
            out.insert((stream, scope.record_index), (scope_id, state_id));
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
    topology: &'a AsmHistoricalTopology,
    caches: &mut SketchDerivationCaches<'a>,
) -> Result<Option<(SketchDerivationEntityKind, i64)>, CodecError> {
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
            Ok(slot.map(|slot| (SketchDerivationEntityKind::Face, slot)))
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
            let slot = resolve_edge_source(&mut parsed.recipe_references, topology, caches)?;
            Ok(slot.map(|slot| (SketchDerivationEntityKind::Edge, slot)))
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
            Ok(slot.map(|slot| (SketchDerivationEntityKind::Vertex, slot)))
        }
        ConstructionRecipeKind::Body => Ok(None),
    }
}

/// Per-pass caches indexed by immutable entering history topology snapshot.
#[derive(Default)]
pub(crate) struct SketchDerivationCaches<'a> {
    recipe_topologies: RecipeTopologyCache<'a>,
    face_recipes: SnapshotCache<'a, AsmHistoricalTopology, FaceRecipeIndex>,
    topology_queries: TopologyQueryCache<'a>,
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
    let live_faces: HashSet<i64> = topology.faces.iter().copied().collect();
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
                Err(BudgetExhausted) => return Ok(None),
            }
        }
        if face.is_none() && operand.recipe_kind == ConstructionRecipeKind::BoundedFace {
            match index.resolve_loop_program(operand, &WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK))
            {
                Ok(resolved) => face = resolved,
                Err(BudgetExhausted) => return Ok(None),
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
                .filter(|slot| live_faces.contains(slot))
                .collect();
            live.sort_unstable();
            live.dedup();
            if let [single] = live.as_slice() {
                face = Some(*single);
            }
        }
    }
    Ok(face.filter(|slot| live_faces.contains(slot)))
}

/// Resolve an edge derivation recipe against the sketch's entering history
/// topology. Returns a slot only when the recipe references uniquely prove one
/// live edge in `topology` — either by direct edge-tag intersection or as the
/// sole boundary edge shared by two or more distinct uniquely named faces.
pub(crate) fn resolve_edge_source<'a>(
    references: &mut [DesignRecipeReference],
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
    let live_edges: HashSet<i64> = topology.edges.iter().copied().collect();
    let mut common_edges: Option<HashSet<i64>> = None;
    for reference in references.iter() {
        let slots: HashSet<i64> = reference
            .candidate_edges
            .iter()
            .filter_map(|id| stable_ref(id.as_str()))
            .filter(|slot| live_edges.contains(slot))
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
    let live_faces: HashSet<i64> = topology.faces.iter().copied().collect();
    let mut unique_faces = Vec::new();
    for reference in references.iter() {
        let mut slots: Vec<i64> = reference
            .candidate_faces
            .iter()
            .filter_map(|id| stable_ref(id.as_str()))
            .filter(|slot| live_faces.contains(slot))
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
    let boundary_index = caches
        .topology_queries
        .vertices
        .get(topology, VertexBoundaryIndex::new);
    let mut shared: Option<HashSet<i64>> = None;
    for face in &unique_faces {
        let Some(edges) = boundary_index.boundaries.get(face) else {
            return Ok(None);
        };
        let live: HashSet<i64> = edges
            .iter()
            .copied()
            .filter(|slot| live_edges.contains(slot))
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
    let live_vertices: HashSet<i64> = topology.vertices.iter().copied().collect();
    Ok(
        vertex_recipe_candidate(recipe, topology, &mut caches.topology_queries)
            .map(|(slot, _)| slot)
            .filter(|slot| live_vertices.contains(slot)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history_records::{
        AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalEdge,
        AsmHistoricalPersistentSubentityTag, AsmHistoricalPoint, AsmHistoricalRelation,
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
            ],
            loop_coedges: vec![
                relation(200, vec![300, 301]),
                relation(201, vec![302, 303]),
                relation(202, vec![304, 305]),
            ],
            coedge_topology: vec![
                coedge(300, 200, 100),
                coedge(301, 200, 101),
                coedge(302, 201, 100),
                coedge(303, 201, 102),
                coedge(304, 202, 101),
                coedge(305, 202, 103),
            ],
            edge_vertices: vec![
                edge(100, 1000, 1001),
                edge(101, 1000, 1002),
                edge(102, 1000, 1003),
                edge(103, 1002, 1003),
            ],
            vertex_points: vec![AsmHistoricalCarrierBinding {
                entity: 1000,
                carrier: 50,
            }],
            point_positions: vec![AsmHistoricalPoint {
                point: 50,
                position: Point3::new(0.0, 0.0, 0.0),
            }],
            persistent_subentity_tags: vec![
                tag(AsmHistoricalEntityKind::Face, 10, "1", 500),
                tag(AsmHistoricalEntityKind::Face, 20, "2", 500),
                tag(AsmHistoricalEntityKind::Face, 30, "3", 500),
                tag(AsmHistoricalEntityKind::Face, 10, "9", 600),
                tag(AsmHistoricalEntityKind::Face, 20, "9", 600),
                tag(AsmHistoricalEntityKind::Edge, 100, "7", 700),
                tag(AsmHistoricalEntityKind::Edge, 100, "8", 700),
                tag(AsmHistoricalEntityKind::Edge, 101, "8", 700),
            ],
            ..AsmHistoricalTopology::default()
        }
    }

    #[test]
    fn edge_source_resolves_unique_direct_edge_and_shared_face_edge_and_rejects_ambiguous() {
        let topology = box_corner_topology();
        let mut caches = SketchDerivationCaches::default();

        // Direct unique edge tag.
        let mut refs = vec![recipe_ref("7", 700, 10)];
        assert_eq!(
            resolve_edge_source(&mut refs, &topology, &mut caches).unwrap(),
            Some(100)
        );

        // Ambiguous direct edge tag without narrowing face intersection -> None.
        let mut refs = vec![recipe_ref("8", 700, 10)];
        assert_eq!(
            resolve_edge_source(&mut refs, &topology, &mut caches).unwrap(),
            None
        );

        // Intersection of two edge tag sets narrows to 100.
        let mut refs = vec![recipe_ref("8", 700, 10), recipe_ref("7", 700, 20)];
        assert_eq!(
            resolve_edge_source(&mut refs, &topology, &mut caches).unwrap(),
            Some(100)
        );

        // Two distinct uniquely named faces (10, 20) share only edge 100.
        let mut refs = vec![recipe_ref("1", 500, 10), recipe_ref("2", 500, 20)];
        assert_eq!(
            resolve_edge_source(&mut refs, &topology, &mut caches).unwrap(),
            Some(100)
        );

        // One face alone cannot uniquely prove an edge.
        let mut refs = vec![recipe_ref("1", 500, 10)];
        assert_eq!(
            resolve_edge_source(&mut refs, &topology, &mut caches).unwrap(),
            None
        );

        // Ambiguous face tag resolves to no edge.
        let mut refs = vec![recipe_ref("9", 600, 10), recipe_ref("2", 500, 20)];
        assert_eq!(
            resolve_edge_source(&mut refs, &topology, &mut caches).unwrap(),
            None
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
        assert_eq!(
            resolve_vertex_source(&mut recipe, &topology, &mut caches).unwrap(),
            None
        );
    }
}
