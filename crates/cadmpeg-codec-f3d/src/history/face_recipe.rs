// SPDX-License-Identifier: Apache-2.0
//! Bind bounded-face nodes to complete historical face boundaries.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::topology_cache::TopologyQueryCache;
use cadmpeg_core::decode::{BudgetExhausted, WorkBudget};
use cadmpeg_core::matching;
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_f3d_native::history_records::keyed_rows::{DenseRanks, LazyKeyedRows};
use cadmpeg_f3d_native::history_records::{
    AsmHistoricalCoedge, AsmHistoricalEdge, AsmHistoricalRelation, AsmHistoricalTopology,
};
use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;
use cadmpeg_f3d_native::records::feature::scope_layout::sole;
use cadmpeg_f3d_native::records::topology::face::{
    prefix_operand_count, prefix_operand_ordinals, DesignFaceOperand, DesignFaceRecipeStructure,
};
use std::convert::Infallible;
use std::ops::{Index, Range};
use std::sync::{Arc, OnceLock};

mod mixed_nodes;
pub(super) mod own_name;

// resource-cap: MAX_FACE_RECIPE_MATCH_WORK = 4
pub(super) const MAX_FACE_RECIPE_MATCH_WORK: usize = 1 << 22;
const FAN_MATCH_PASSES: usize = 6;

/// Whether [`bind_operation_operand`] selects the faces of an operation of this
/// kind.
pub(super) fn operation_binds(kind: &DesignFeatureKind) -> bool {
    matches!(
        kind,
        DesignFeatureKind::MoveFace | DesignFeatureKind::OffsetFaces | DesignFeatureKind::Shell
    )
}

pub(super) fn bind_operation_operand<'a>(
    operand: &mut DesignFaceOperand,
    kind: &DesignFeatureKind,
    topology: &'a AsmHistoricalTopology,
    indices: &mut TopologyQueryCache<'a>,
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    if operand.recipe_kind
        != cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind::BoundedFace
        || !operation_binds(kind)
    {
        return None;
    }
    if !FaceRecipeIndex::reads(operand) {
        operand.resolved_face_slots.clear();
        return None;
    }
    let index = indices.face_recipe(topology);
    let resolved = if matches!(kind, DesignFeatureKind::Shell) {
        index.resolve_loop_program(operand, &WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK))
    } else {
        let direct = index.resolve(operand);
        if direct.is_none()
            && matches!(kind, DesignFeatureKind::OffsetFaces)
            && FaceRecipeIndex::counted(operand).is_some()
        {
            index.resolve_boundary_program(operand, &WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK))
        } else {
            Ok(direct)
        }
    };
    let face = match resolved {
        Ok(face) => face,
        Err(BudgetExhausted) => {
            operand.resolved_face_slots.clear();
            return Some(boundary_search_exhausted(&operand.id));
        }
    };
    operand.resolved_face_slots = face.into_iter().collect();
    None
}

/// The loss of `operand`, whose counted nodes give no face because the search
/// for the boundary that they bind ran out of work.
pub(super) fn boundary_search_exhausted(operand: &str) -> cadmpeg_ir::report::loss::LossNote {
    crate::loss::F3dLossCode::FaceRecipeMatchWorkExceeded
        .note(format!(
            "Operand {operand} exhausted MAX_FACE_RECIPE_MATCH_WORK ({MAX_FACE_RECIPE_MATCH_WORK}) while assigning counted face nodes to boundary edges; its source recipe is retained."
        ))
        .about(operand)
}

#[derive(Clone, Copy)]
struct Corner {
    face: i64,
    edges: [i64; 2],
    ordered: bool,
}

struct Fan {
    faces: Vec<i64>,
    against_loops: Option<bool>,
}

#[derive(Clone, Copy)]
enum ClauseDirection {
    Either,
    AgainstLoops,
}

const BOTH_DIRECTIONS: &[bool] = &[false, true];

#[derive(Clone, Copy, PartialEq)]
enum Lanes {
    Any,
    PriorFeature,
    EveryName,
}

struct BoundaryRecipe<'a> {
    lanes: Vec<FastSet<i64>>,
    nodes: Vec<&'a DesignFaceRecipeStructure>,
    candidates: Vec<i64>,
}

#[derive(Default)]
struct ScratchBufs {
    edges: Vec<i64>,
    ends: Vec<[i64; 2]>,
    vertices: Vec<CornerVertices>,
}

struct RecipeSource {
    faces: Arc<LazyKeyedRows<i64>>,
    face_loops: Arc<LazyKeyedRows<AsmHistoricalRelation>>,
    loop_coedges: Arc<LazyKeyedRows<AsmHistoricalRelation>>,
    coedges: Arc<LazyKeyedRows<AsmHistoricalCoedge>>,
    edge_vertices: Arc<LazyKeyedRows<AsmHistoricalEdge>>,
    edge_endpoint_values: OnceLock<Option<(DenseRanks, Vec<[i64; 2]>)>>,
}

type BoundarySlots = Box<[OnceLock<Option<Box<FaceBoundaryData>>>]>;

#[derive(Clone, Copy)]
struct FaceSpan {
    edge_start: usize,
    edge_end: usize,
    loop_start: usize,
    loop_end: usize,
}

struct FlatFaceBoundaries {
    edges: Vec<i64>,
    corners: Vec<CornerVertices>,
    loops: Vec<Range<usize>>,
    spans: Box<[Option<FaceSpan>]>,
}

impl RecipeSource {
    fn from_rows(
        faces: Arc<LazyKeyedRows<i64>>,
        face_loops: Arc<LazyKeyedRows<AsmHistoricalRelation>>,
        loop_coedges: Arc<LazyKeyedRows<AsmHistoricalRelation>>,
        coedges: Arc<LazyKeyedRows<AsmHistoricalCoedge>>,
        edge_vertices: Arc<LazyKeyedRows<AsmHistoricalEdge>>,
    ) -> Self {
        Self {
            faces,
            face_loops,
            loop_coedges,
            coedges,
            edge_vertices,
            edge_endpoint_values: OnceLock::new(),
        }
    }

    fn new(topology: &AsmHistoricalTopology) -> Self {
        Self::from_rows(
            Arc::new(LazyKeyedRows::new(&topology.faces)),
            Arc::new(LazyKeyedRows::new(&topology.face_loops)),
            Arc::new(LazyKeyedRows::new(&topology.loop_coedges)),
            Arc::new(LazyKeyedRows::new(&topology.coedge_topology)),
            Arc::new(LazyKeyedRows::new(&topology.edge_vertices)),
        )
    }

    fn ensure_dense(&self) {
        self.faces.ensure_dense();
        self.face_loops.ensure_dense();
        self.loop_coedges.ensure_dense();
        self.coedges.ensure_dense();
        self.edge_endpoint_values.get_or_init(|| {
            self.edge_vertices.ensure_dense();
            self.edge_vertices.dense_ranks().cloned().map(|dense| {
                let values = self
                    .edge_vertices
                    .rows()
                    .iter()
                    .map(|row| [row.start_vertex, row.end_vertex])
                    .collect();
                (dense, values)
            })
        });
    }

    fn compute_face_boundary_into(
        &self,
        face: i64,
        endpoints: &LazyEndpoints,
        scratch: &mut ScratchBufs,
        out_edges: &mut Vec<i64>,
        out_corners: &mut Vec<CornerVertices>,
        out_loops: &mut Vec<Range<usize>>,
    ) -> Option<FaceSpan> {
        let loops = self.face_loops.sole(face)?.member_refs.as_slice();
        let edge_base = out_edges.len();
        let loop_base = out_loops.len();
        for &loop_ in loops {
            let Some(coedges) = self
                .loop_coedges
                .sole(loop_)
                .map(|r| r.member_refs.as_slice())
            else {
                out_edges.truncate(edge_base);
                out_corners.truncate(edge_base);
                out_loops.truncate(loop_base);
                return None;
            };
            if coedges.is_empty() {
                out_edges.truncate(edge_base);
                out_corners.truncate(edge_base);
                out_loops.truncate(loop_base);
                return None;
            }
            scratch.edges.clear();
            scratch.edges.reserve(coedges.len());
            for &coedge in coedges {
                let Some(row) = self.coedges.sole(coedge) else {
                    out_edges.truncate(edge_base);
                    out_corners.truncate(edge_base);
                    out_loops.truncate(loop_base);
                    return None;
                };
                if row.owner_loop != loop_ {
                    out_edges.truncate(edge_base);
                    out_corners.truncate(edge_base);
                    out_loops.truncate(loop_base);
                    return None;
                }
                scratch.edges.push(row.edge);
            }
            if !loop_corner_vertices_into(
                &scratch.edges,
                endpoints,
                &mut scratch.ends,
                &mut scratch.vertices,
            ) {
                out_edges.truncate(edge_base);
                out_corners.truncate(edge_base);
                out_loops.truncate(loop_base);
                return None;
            }
            let Some(rel_start) = out_edges.len().checked_sub(edge_base) else {
                out_edges.truncate(edge_base);
                out_corners.truncate(edge_base);
                out_loops.truncate(loop_base);
                return None;
            };
            out_edges.extend_from_slice(&scratch.edges);
            out_corners.extend_from_slice(&scratch.vertices);
            let Some(rel_end) = out_edges.len().checked_sub(edge_base) else {
                out_edges.truncate(edge_base);
                out_corners.truncate(edge_base);
                out_loops.truncate(loop_base);
                return None;
            };
            out_loops.push(rel_start..rel_end);
        }
        if out_edges.len() == edge_base {
            out_loops.truncate(loop_base);
            return None;
        }
        Some(FaceSpan {
            edge_start: edge_base,
            edge_end: out_edges.len(),
            loop_start: loop_base,
            loop_end: out_loops.len(),
        })
    }

    fn compute_face_boundary(
        &self,
        face: i64,
        endpoints: &LazyEndpoints,
    ) -> Option<FaceBoundaryData> {
        let mut scratch = ScratchBufs::default();
        let mut boundary = Vec::new();
        let mut corners = Vec::new();
        let mut loop_boundaries = Vec::new();
        self.compute_face_boundary_into(
            face,
            endpoints,
            &mut scratch,
            &mut boundary,
            &mut corners,
            &mut loop_boundaries,
        )?;
        Some(FaceBoundaryData {
            edges: boundary,
            loops: loop_boundaries,
            corners: corners.into_boxed_slice(),
        })
    }

    fn compute_face_corners_from_slices(
        face: i64,
        edges: &[i64],
        corners: &[CornerVertices],
        loops: &[Range<usize>],
        out: &mut Vec<(i64, Corner)>,
    ) {
        for range in loops {
            let loop_edges = &edges[range.clone()];
            let shared_vertices = &corners[range.clone()];
            for (ordinal, shared) in shared_vertices.iter().enumerate() {
                let edge = loop_edges[ordinal];
                let Some(&next) = ordinal
                    .checked_add(1)
                    .and_then(|next| loop_edges.get(next))
                    .or_else(|| loop_edges.first())
                else {
                    continue;
                };
                let ordered = edge != next && shared.len == 1;
                for &vertex in shared.as_slice() {
                    out.push((
                        vertex,
                        Corner {
                            face,
                            edges: [edge, next],
                            ordered,
                        },
                    ));
                }
            }
        }
    }
}

struct FaceBoundaryData {
    edges: Vec<i64>,
    loops: Vec<Range<usize>>,
    corners: Box<[CornerVertices]>,
}

struct LazyEndpoints {
    source: Arc<RecipeSource>,
}

impl LazyEndpoints {
    fn new(source: Arc<RecipeSource>) -> Self {
        Self { source }
    }

    #[inline]
    fn get(&self, edge: i64) -> Option<[i64; 2]> {
        if let Some(Some((dense, values))) = self.source.edge_endpoint_values.get() {
            let rank = dense.rank(edge)?;
            return values.get(rank).copied();
        }
        self.source
            .edge_vertices
            .sole(edge)
            .map(|row| [row.start_vertex, row.end_vertex])
    }
}

struct LazyBoundaries {
    source: Arc<RecipeSource>,
    endpoints: Arc<LazyEndpoints>,
    slots: OnceLock<BoundarySlots>,
    all_boundaries: OnceLock<FlatFaceBoundaries>,
}

impl LazyBoundaries {
    fn new(source: Arc<RecipeSource>, endpoints: Arc<LazyEndpoints>) -> Self {
        Self {
            source,
            endpoints,
            slots: OnceLock::new(),
            all_boundaries: OnceLock::new(),
        }
    }

    fn all(&self) -> &FlatFaceBoundaries {
        self.all_boundaries.get_or_init(|| {
            self.source.ensure_dense();
            let face_rows = self.source.faces.rows();
            let coedge_cap = self.source.coedges.rows().len();
            let loop_cap = self.source.loop_coedges.rows().len();
            let mut edges = Vec::with_capacity(coedge_cap);
            let mut corners = Vec::with_capacity(coedge_cap);
            let mut loops = Vec::with_capacity(loop_cap);
            let mut spans = vec![None; face_rows.len()].into_boxed_slice();
            let mut computed = vec![false; face_rows.len()];
            let mut scratch = ScratchBufs::default();

            if face_rows.in_key_order() {
                let mut prev: Option<(i64, usize)> = None;
                for (rank, &face) in face_rows.iter().enumerate() {
                    if let Some((last_face, first_rank)) = prev {
                        if last_face == face {
                            spans[rank] = spans[first_rank];
                            continue;
                        }
                    }
                    prev = Some((face, rank));
                    let span = if let Some(existing) = self.slots.get().and_then(|s| s[rank].get())
                    {
                        existing.as_deref().map(|data| {
                            let edge_start = edges.len();
                            let loop_start = loops.len();
                            edges.extend_from_slice(&data.edges);
                            corners.extend_from_slice(&data.corners);
                            loops.extend_from_slice(&data.loops);
                            FaceSpan {
                                edge_start,
                                edge_end: edges.len(),
                                loop_start,
                                loop_end: loops.len(),
                            }
                        })
                    } else {
                        self.source.compute_face_boundary_into(
                            face,
                            &self.endpoints,
                            &mut scratch,
                            &mut edges,
                            &mut corners,
                            &mut loops,
                        )
                    };
                    spans[rank] = span;
                }
            } else {
                for &face in face_rows {
                    let Some(rank) = self.source.faces.first_rank(face) else {
                        continue;
                    };
                    if computed[rank] {
                        continue;
                    }
                    computed[rank] = true;
                    let span = if let Some(existing) = self.slots.get().and_then(|s| s[rank].get())
                    {
                        existing.as_deref().map(|data| {
                            let edge_start = edges.len();
                            let loop_start = loops.len();
                            edges.extend_from_slice(&data.edges);
                            corners.extend_from_slice(&data.corners);
                            loops.extend_from_slice(&data.loops);
                            FaceSpan {
                                edge_start,
                                edge_end: edges.len(),
                                loop_start,
                                loop_end: loops.len(),
                            }
                        })
                    } else {
                        self.source.compute_face_boundary_into(
                            face,
                            &self.endpoints,
                            &mut scratch,
                            &mut edges,
                            &mut corners,
                            &mut loops,
                        )
                    };
                    spans[rank] = span;
                }
            }

            FlatFaceBoundaries {
                edges,
                corners,
                loops,
                spans,
            }
        })
    }

    #[inline]
    fn data_at(&self, rank: usize, face: i64) -> Option<&FaceBoundaryData> {
        let slots = self.slots.get_or_init(|| {
            self.source.ensure_dense();
            (0..self.source.faces.rows().len())
                .map(|_| OnceLock::new())
                .collect()
        });
        slots[rank]
            .get_or_init(|| {
                self.source
                    .compute_face_boundary(face, &self.endpoints)
                    .map(Box::new)
            })
            .as_deref()
    }

    #[cfg(test)]
    fn data(&self, face: i64) -> Option<&FaceBoundaryData> {
        let rank = self.source.faces.first_rank(face)?;
        self.data_at(rank, face)
    }

    fn contains_key<K: std::borrow::Borrow<i64> + ?Sized>(&self, face: &K) -> bool {
        let face = *face.borrow();
        if let Some(flat) = self.all_boundaries.get() {
            return self
                .source
                .faces
                .first_rank(face)
                .is_some_and(|rank| flat.spans[rank].is_some());
        }
        let Some(rank) = self.source.faces.first_rank(face) else {
            return false;
        };
        self.data_at(rank, face).is_some()
    }

    fn get<K: std::borrow::Borrow<i64> + ?Sized>(&self, face: &K) -> Option<&[i64]> {
        let face = *face.borrow();
        if let Some(flat) = self.all_boundaries.get() {
            let rank = self.source.faces.first_rank(face)?;
            let span = flat.spans[rank]?;
            return Some(&flat.edges[span.edge_start..span.edge_end]);
        }
        let rank = self.source.faces.first_rank(face)?;
        self.data_at(rank, face).map(|data| data.edges.as_slice())
    }

    fn loops(&self, face: i64) -> Option<&[Range<usize>]> {
        if let Some(flat) = self.all_boundaries.get() {
            let rank = self.source.faces.first_rank(face)?;
            let span = flat.spans[rank]?;
            return Some(&flat.loops[span.loop_start..span.loop_end]);
        }
        let rank = self.source.faces.first_rank(face)?;
        self.data_at(rank, face).map(|data| data.loops.as_slice())
    }
}

struct Csr<T> {
    keys: Vec<i64>,
    offsets: Vec<usize>,
    values: Vec<T>,
}

impl<T> Csr<T> {
    fn from_sorted_pairs(pairs: Vec<(i64, T)>) -> Self {
        let mut keys = Vec::new();
        let mut offsets = Vec::new();
        let mut values = Vec::with_capacity(pairs.len());
        for (key, value) in pairs {
            if keys.last() != Some(&key) {
                keys.push(key);
                offsets.push(values.len());
            }
            values.push(value);
        }
        offsets.push(values.len());
        Self {
            keys,
            offsets,
            values,
        }
    }

    fn slice(&self, key: i64) -> Option<&[T]> {
        let index = self.keys.binary_search(&key).ok()?;
        let start = *self.offsets.get(index)?;
        let end = *index
            .checked_add(1)
            .and_then(|next| self.offsets.get(next))?;
        self.values.get(start..end)
    }
}

impl<T: Copy> Csr<T> {
    fn try_from_pairs_dense(pairs: &[(i64, T)], filler: T) -> Option<Self> {
        let first = pairs.first()?.0;
        let mut min_k = first;
        let mut max_k = first;
        for &(k, _) in &pairs[1..] {
            min_k = min_k.min(k);
            max_k = max_k.max(k);
        }
        let span = max_k.checked_sub(min_k)?;
        let span_usize = usize::try_from(span).ok()?;
        let dense_limit = pairs
            .len()
            .checked_mul(8)
            .unwrap_or(2_000_000)
            .clamp(1024, 2_000_000);
        if span_usize > dense_limit {
            return None;
        }
        let count_len = span_usize.checked_add(1)?;
        let mut counts: Vec<usize> = std::iter::repeat_n(0_usize, count_len).collect();
        for &(k, _) in pairs {
            let bucket = k
                .checked_sub(min_k)
                .and_then(|diff| usize::try_from(diff).ok())?;
            let slot = counts.get_mut(bucket)?;
            *slot = slot.checked_add(1)?;
        }
        let mut keys = Vec::new();
        let mut offsets = Vec::new();
        let mut cursor = 0_usize;
        for (bucket, slot) in counts.iter_mut().enumerate() {
            let count = *slot;
            if count > 0 {
                let key = min_k.checked_add(i64::try_from(bucket).ok()?)?;
                let next_cursor = cursor.checked_add(count)?;
                keys.push(key);
                offsets.push(cursor);
                *slot = cursor;
                cursor = next_cursor;
            }
        }
        offsets.push(cursor);
        let mut values = vec![filler; pairs.len()];
        for &(k, v) in pairs {
            let bucket = k
                .checked_sub(min_k)
                .and_then(|diff| usize::try_from(diff).ok())?;
            let pos = *counts.get(bucket)?;
            *values.get_mut(pos)? = v;
            *counts.get_mut(bucket)? = pos.checked_add(1)?;
        }
        Some(Self {
            keys,
            offsets,
            values,
        })
    }

    /// Two-pass stable counting sort directly into a `Csr<T>` when keys are
    /// dense, falling back to `sort_by_key` when sparse.
    fn from_pairs_stable(mut pairs: Vec<(i64, T)>, filler: T) -> Self {
        if pairs.is_empty() {
            return Self {
                keys: Vec::new(),
                offsets: vec![0],
                values: Vec::new(),
            };
        }
        if let Some(csr) = Self::try_from_pairs_dense(&pairs, filler) {
            return csr;
        }
        pairs.sort_by_key(|&(k, _)| k);
        Self::from_sorted_pairs(pairs)
    }
}

struct LazyEdgeFaces {
    source: Arc<RecipeSource>,
    boundaries: Arc<LazyBoundaries>,
    built: OnceLock<Csr<i64>>,
}

impl LazyEdgeFaces {
    fn new(source: Arc<RecipeSource>, boundaries: Arc<LazyBoundaries>) -> Self {
        Self {
            source,
            boundaries,
            built: OnceLock::new(),
        }
    }

    fn csr(&self) -> &Csr<i64> {
        self.built.get_or_init(|| {
            let flat = self.boundaries.all();
            let mut pairs = Vec::with_capacity(flat.edges.len());
            let face_rows = self.source.faces.rows();
            if face_rows.in_key_order() {
                for (rank, &face) in face_rows.iter().enumerate() {
                    if let Some(span) = flat.spans[rank] {
                        for &edge in &flat.edges[span.edge_start..span.edge_end] {
                            pairs.push((edge, face));
                        }
                    }
                }
            } else {
                for &face in face_rows {
                    if let Some(rank) = self.source.faces.first_rank(face) {
                        if let Some(span) = flat.spans[rank] {
                            for &edge in &flat.edges[span.edge_start..span.edge_end] {
                                pairs.push((edge, face));
                            }
                        }
                    }
                }
            }
            Csr::from_pairs_stable(pairs, 0)
        })
    }

    fn slice(&self, edge: i64) -> Option<&[i64]> {
        self.csr().slice(edge)
    }
}

struct VertexMaps {
    corners: Csr<Corner>,
    vertex_edges: Csr<i64>,
}

impl VertexMaps {
    fn build(source: &RecipeSource, boundaries: &LazyBoundaries) -> Self {
        let flat = boundaries.all();
        let mut ve_pairs = Vec::new();
        if let Some(capacity) = source.edge_vertices.rows().len().checked_mul(2) {
            ve_pairs.reserve(capacity);
        }
        for row in source.edge_vertices.rows() {
            ve_pairs.push((row.start_vertex, row.edge));
            if row.end_vertex != row.start_vertex {
                ve_pairs.push((row.end_vertex, row.edge));
            }
        }
        ve_pairs.sort_by_key(|&(vertex, _)| vertex);
        let mut dedup_ve = Vec::with_capacity(ve_pairs.len());
        let mut current_vertex: Option<i64> = None;
        let mut current_start = 0usize;
        for (vertex, edge) in ve_pairs {
            if current_vertex != Some(vertex) {
                current_vertex = Some(vertex);
                current_start = dedup_ve.len();
            }
            if !dedup_ve[current_start..]
                .iter()
                .any(|&(_, existing)| existing == edge)
            {
                dedup_ve.push((vertex, edge));
            }
        }
        let vertex_edges = Csr::from_sorted_pairs(dedup_ve);

        let mut corner_pairs = Vec::with_capacity(flat.edges.len());
        let face_rows = source.faces.rows();
        if face_rows.in_key_order() {
            for (rank, &face) in face_rows.iter().enumerate() {
                if let Some(span) = flat.spans[rank] {
                    RecipeSource::compute_face_corners_from_slices(
                        face,
                        &flat.edges[span.edge_start..span.edge_end],
                        &flat.corners[span.edge_start..span.edge_end],
                        &flat.loops[span.loop_start..span.loop_end],
                        &mut corner_pairs,
                    );
                }
            }
        } else {
            for &face in face_rows {
                if let Some(rank) = source.faces.first_rank(face) {
                    if let Some(span) = flat.spans[rank] {
                        RecipeSource::compute_face_corners_from_slices(
                            face,
                            &flat.edges[span.edge_start..span.edge_end],
                            &flat.corners[span.edge_start..span.edge_end],
                            &flat.loops[span.loop_start..span.loop_end],
                            &mut corner_pairs,
                        );
                    }
                }
            }
        }
        let corners = Csr::from_pairs_stable(
            corner_pairs,
            Corner {
                face: 0,
                edges: [0, 0],
                ordered: false,
            },
        );

        Self {
            corners,
            vertex_edges,
        }
    }
}

struct LazyCorners {
    source: Arc<RecipeSource>,
    boundaries: Arc<LazyBoundaries>,
    maps: Arc<OnceLock<VertexMaps>>,
}

impl LazyCorners {
    fn maps(&self) -> &VertexMaps {
        self.maps
            .get_or_init(|| VertexMaps::build(&self.source, &self.boundaries))
    }

    fn get<K: std::borrow::Borrow<i64> + ?Sized>(&self, vertex: &K) -> Option<&[Corner]> {
        self.maps().corners.slice(*vertex.borrow())
    }
}

impl Index<&i64> for LazyCorners {
    type Output = [Corner];

    fn index(&self, vertex: &i64) -> &Self::Output {
        self.get(vertex).unwrap_or(&[])
    }
}

struct LazyVertexEdges {
    source: Arc<RecipeSource>,
    boundaries: Arc<LazyBoundaries>,
    maps: Arc<OnceLock<VertexMaps>>,
}

impl LazyVertexEdges {
    fn maps(&self) -> &VertexMaps {
        self.maps
            .get_or_init(|| VertexMaps::build(&self.source, &self.boundaries))
    }

    fn get<K: std::borrow::Borrow<i64> + ?Sized>(&self, vertex: &K) -> Option<&[i64]> {
        self.maps().vertex_edges.slice(*vertex.borrow())
    }
}

pub(super) struct FaceRecipeIndex {
    boundaries: Arc<LazyBoundaries>,
    edge_faces: LazyEdgeFaces,
    endpoints: Arc<LazyEndpoints>,
    corners: LazyCorners,
    vertex_edges: LazyVertexEdges,
}

#[derive(Clone, Copy)]
struct CornerVertices {
    slots: [i64; 2],
    len: u8,
}

impl CornerVertices {
    #[inline]
    fn as_slice(&self) -> &[i64] {
        &self.slots[..usize::from(self.len)]
    }
}

fn loop_corner_vertices_into(
    edges: &[i64],
    endpoints: &LazyEndpoints,
    ends_buf: &mut Vec<[i64; 2]>,
    vertices: &mut Vec<CornerVertices>,
) -> bool {
    ends_buf.clear();
    ends_buf.reserve(edges.len());
    for &edge in edges {
        let Some(end) = endpoints.get(edge) else {
            return false;
        };
        ends_buf.push(end);
    }
    let count = ends_buf.len();
    vertices.clear();
    vertices.reserve(count);
    for (ordinal, ends_here) in ends_buf.iter().enumerate() {
        let Some(&next) = ordinal
            .checked_add(1)
            .and_then(|idx| ends_buf.get(idx))
            .or_else(|| ends_buf.first())
        else {
            return false;
        };
        let mut shared = [0_i64; 2];
        let mut shared_len = 0_usize;
        for &vertex in ends_here {
            if next.contains(&vertex) && !shared[..shared_len].contains(&vertex) {
                shared[shared_len] = vertex;
                let Some(next_len) = shared_len.checked_add(1) else {
                    return false;
                };
                shared_len = next_len;
            }
        }
        if shared_len == 2 && shared[0] > shared[1] {
            shared.swap(0, 1);
        }
        match (shared_len, count) {
            (0, _) => return false,
            (2, 2) if ordinal == 1 => {
                vertices.clear();
                vertices.push(CornerVertices {
                    slots: shared,
                    len: 2,
                });
                vertices.push(CornerVertices {
                    slots: [0, 0],
                    len: 0,
                });
                return true;
            }
            (1, _) => vertices.push(CornerVertices {
                slots: [shared[0], 0],
                len: 1,
            }),
            _ => vertices.push(CornerVertices {
                slots: [0, 0],
                len: 0,
            }),
        }
    }
    let Some(first) = vertices.iter().position(|shared| shared.len > 0) else {
        return false;
    };
    let Some(steps) = count.checked_sub(1) else {
        return false;
    };
    let mut prev_ordinal = first;
    for ordinal in (0..count).cycle().skip(first).skip(1).take(steps) {
        if vertices[ordinal].len == 0 {
            let reached = vertices[prev_ordinal].slots[0];
            let Some(vertex) = ends_buf[ordinal]
                .into_iter()
                .find(|vertex| *vertex != reached)
            else {
                return false;
            };
            vertices[ordinal] = CornerVertices {
                slots: [vertex, 0],
                len: 1,
            };
        }
        prev_ordinal = ordinal;
    }
    true
}

impl FaceRecipeIndex {
    pub(super) fn from_rows(
        faces: Arc<LazyKeyedRows<i64>>,
        face_loops: Arc<LazyKeyedRows<AsmHistoricalRelation>>,
        loop_coedges: Arc<LazyKeyedRows<AsmHistoricalRelation>>,
        coedges: Arc<LazyKeyedRows<AsmHistoricalCoedge>>,
        edge_vertices: Arc<LazyKeyedRows<AsmHistoricalEdge>>,
    ) -> Self {
        let source = Arc::new(RecipeSource::from_rows(
            faces,
            face_loops,
            loop_coedges,
            coedges,
            edge_vertices,
        ));
        Self::from_source(source)
    }

    pub(super) fn new(topology: &AsmHistoricalTopology) -> Self {
        Self::from_source(Arc::new(RecipeSource::new(topology)))
    }

    fn from_source(source: Arc<RecipeSource>) -> Self {
        let endpoints = Arc::new(LazyEndpoints::new(Arc::clone(&source)));
        let boundaries = Arc::new(LazyBoundaries::new(
            Arc::clone(&source),
            Arc::clone(&endpoints),
        ));
        let edge_faces = LazyEdgeFaces::new(Arc::clone(&source), Arc::clone(&boundaries));
        let vertex_maps = Arc::new(OnceLock::new());
        let corners = LazyCorners {
            source: Arc::clone(&source),
            boundaries: Arc::clone(&boundaries),
            maps: Arc::clone(&vertex_maps),
        };
        let vertex_edges = LazyVertexEdges {
            source,
            boundaries: Arc::clone(&boundaries),
            maps: vertex_maps,
        };
        Self {
            boundaries,
            edge_faces,
            endpoints,
            corners,
            vertex_edges,
        }
    }

    fn corners_cover_vertex_edges(&self, vertex: i64, corners: &[Corner]) -> bool {
        self.vertex_edges.get(&vertex).is_some_and(|edges| {
            edges
                .iter()
                .all(|edge| corners.iter().any(|corner| corner.edges.contains(edge)))
        })
    }

    pub(super) fn walk_fan(
        &self,
        vertex: i64,
        start_edge: i64,
        end_edge: i64,
        first_face: Option<i64>,
    ) -> Option<(Vec<i64>, u8)> {
        let corners = self.corners.get(&vertex)?;
        let mut current_edge = start_edge;
        let mut previous = None;
        let mut visited = SmallVisited::new(corners.len());
        let mut faces = Vec::new();
        let mut direction_mask: u8 = 0;
        loop {
            let mut matches = corners.iter().enumerate().filter(|(index, corner)| {
                Some(*index) != previous
                    && corner.edges.contains(&current_edge)
                    && (first_face.is_none()
                        || !faces.is_empty()
                        || Some(corner.face) == first_face)
            });
            let (index, corner) = matches.next()?;
            if matches.next().is_some() || !visited.insert(index) {
                return None;
            }
            faces.push(corner.face);
            if corner.ordered {
                direction_mask |= if corner.edges[1] == current_edge {
                    2
                } else {
                    1
                };
            }
            current_edge = if corner.edges[0] == current_edge {
                corner.edges[1]
            } else {
                corner.edges[0]
            };
            if current_edge == end_edge {
                return (visited.len() == corners.len()).then_some((faces, direction_mask));
            }
            previous = Some(index);
        }
    }

    fn fan(&self, edge: i64, vertex: i64, first_face: i64) -> Option<Fan> {
        let (faces, direction_mask) = self.walk_fan(vertex, edge, edge, Some(first_face))?;
        Some(Fan {
            faces,
            against_loops: match direction_mask {
                1 => Some(false),
                2 => Some(true),
                _ => None,
            },
        })
    }

    /// The faces of the corners at `vertex` in the order of the loops, from
    /// each of the `departures` corners that leave along `edge`.
    fn oriented_fan(&self, edge: i64, vertex: i64, departures: usize) -> Option<Vec<i64>> {
        let corners = self.corners.get(&vertex)?;
        if !self.corners_cover_vertex_edges(vertex, corners)
            || corners
                .iter()
                .any(|corner| !corner.ordered && corner.edges[0] != corner.edges[1])
        {
            return None;
        }
        let leaving_by = |edge: i64| {
            corners
                .iter()
                .enumerate()
                .filter(move |(_, corner)| corner.edges[1] == edge)
                .map(|(index, _)| index)
        };
        let mut faces = Vec::new();
        let mut visited = SmallVisited::new(corners.len());
        for start in leaving_by(edge) {
            let mut index = start;
            loop {
                if !visited.insert(index) {
                    return None;
                }
                let Corner { face, edges, .. } = &corners[index];
                let arriving = edges[0];
                faces.push(*face);
                if arriving == edge {
                    break;
                }
                let closed = self
                    .endpoints
                    .get(arriving)
                    .is_some_and(|vertices| vertices[0] == vertices[1]);
                let mut following =
                    leaving_by(arriving).filter(|next| !closed || corners[*next].face != *face);
                index = following.next()?;
                if following.next().is_some() {
                    return None;
                }
            }
        }
        (leaving_by(edge).count() == departures && visited.len() == corners.len()).then_some(faces)
    }

    /// Whether a clause walks through every corner at `vertex`, where one edge
    /// has four face uses and every other edge has two. The walk starts and
    /// ends at `edge`, which has `uses` face uses.
    fn branching_fan_matches(
        &self,
        (edge, uses): (i64, usize),
        vertex: i64,
        first_face: i64,
        ordinals: &[i32],
        lanes: &[FastSet<i64>],
    ) -> bool {
        let Some(corners) = self.corners.get(&vertex) else {
            return false;
        };
        if ordinals.len() != corners.len()
            || !self.corners_cover_vertex_edges(vertex, corners)
            || corners
                .iter()
                .any(|corner| corner.edges[0] == corner.edges[1])
        {
            return false;
        }
        let mut incidence = FastMap::<_, Vec<_>>::default();
        for (index, corner) in corners.iter().enumerate() {
            for &incident in &corner.edges {
                incidence.entry(incident).or_default().push(index);
            }
        }
        if incidence.get(&edge).is_none_or(|held| held.len() != uses)
            || incidence.values().filter(|uses| uses.len() == 4).count() != 1
            || incidence.values().any(|uses| !matches!(uses.len(), 2 | 4))
        {
            return false;
        }
        let Some(ordinal_lanes) = ordinals
            .iter()
            .map(|&ordinal| usize::try_from(ordinal).ok().and_then(|i| lanes.get(i)))
            .collect::<Option<Vec<_>>>()
        else {
            return false;
        };
        (0..corners.len()).any(|start| {
            [false, true].into_iter().any(|reverse| {
                let Some(pattern) = (0..corners.len())
                    .map(|offset| {
                        let index = cyclic_index(corners.len(), start, offset, reverse)?;
                        ordinal_lanes.get(index).copied()
                    })
                    .collect::<Option<Vec<_>>>()
                else {
                    return false;
                };
                corner_walk_matches(edge, first_face, corners, &incidence, &pattern)
            })
        })
    }

    fn node_incident_matches(
        &self,
        node: &DesignFaceRecipeStructure,
        edge: i64,
        lanes: &[FastSet<i64>],
    ) -> bool {
        let Some(faces) = self.edge_faces.slice(edge) else {
            return false;
        };
        let [left, right] = faces else {
            return false;
        };
        let Some(root) = usize::try_from(node.root).ok().and_then(|i| lanes.get(i)) else {
            return false;
        };
        let Some(other) = usize::try_from(node.prelude[0])
            .ok()
            .and_then(|i| lanes.get(i))
        else {
            return false;
        };
        root.contains(left) && other.contains(right) || root.contains(right) && other.contains(left)
    }

    pub(super) fn node_edges(
        &self,
        node: &DesignFaceRecipeStructure,
        lanes: &[FastSet<i64>],
        edges: &[i64],
    ) -> Vec<i64> {
        edges
            .iter()
            .copied()
            .filter(|&edge| self.node_matches(node, edge, lanes, ClauseDirection::AgainstLoops))
            .collect()
    }

    /// The open edges among `edges` between the two faces that `node` names.
    pub(super) fn node_open_edges(
        &self,
        node: &DesignFaceRecipeStructure,
        lanes: &[FastSet<i64>],
        edges: &[i64],
    ) -> Vec<i64> {
        edges
            .iter()
            .copied()
            .filter(|&edge| {
                self.endpoints
                    .get(edge)
                    .is_some_and(|vertices| vertices[0] != vertices[1])
                    && self.node_incident_matches(node, edge, lanes)
            })
            .collect()
    }

    /// The one edge of `edges` at whose end a clause of `node` runs against the
    /// face loops, when the same clause runs along the face loops at an end of
    /// every other edge. `None` for fewer than two edges.
    pub(super) fn edge_by_one_end(
        &self,
        node: &DesignFaceRecipeStructure,
        lanes: &[FastSet<i64>],
        edges: &[i64],
    ) -> Option<i64> {
        if edges.len() < 2 || node.sides.len() != 2 {
            return None;
        }
        let turns = |side: usize, against: bool| {
            let ordinals = node.sides[side].values().collect::<Vec<_>>();
            edges
                .iter()
                .copied()
                .filter(|&edge| self.clause_turns(&ordinals, edge, lanes, against))
                .collect::<Vec<_>>()
        };
        let against = [turns(0, true), turns(1, true)];
        let &edge = against.iter().flatten().next()?;
        if against.iter().flatten().any(|other| *other != edge) {
            return None;
        }
        (0..2)
            .any(|side| {
                let along = turns(side, false);
                against[side].contains(&edge)
                    && edges
                        .iter()
                        .all(|other| (*other == edge) != along.contains(other))
            })
            .then_some(edge)
    }

    /// Whether a clause lists the faces around an end of `edge` against the
    /// face loops, or along them where `against` is false.
    fn clause_turns(
        &self,
        ordinals: &[i32],
        edge: i64,
        lanes: &[FastSet<i64>],
        against: bool,
    ) -> bool {
        let (Some(&[left, _]), Some(vertices)) =
            (self.edge_faces.slice(edge), self.endpoints.get(edge))
        else {
            return false;
        };
        vertices.into_iter().any(|vertex| {
            self.fan(edge, vertex, left).is_some_and(|fan| {
                fan.against_loops.is_some_and(|fan_against| {
                    fan_matches_in(ordinals, &fan.faces, lanes, &[fan_against != against])
                })
            })
        })
    }

    fn end_faces_match(
        &self,
        edge: i64,
        vertex: i64,
        first_face: i64,
        ordinals: &[i32],
        lanes: &[FastSet<i64>],
        direction: ClauseDirection,
    ) -> bool {
        if let Some(fan) = self.fan(edge, vertex, first_face) {
            let reversed = match (direction, fan.against_loops) {
                (ClauseDirection::AgainstLoops, Some(true)) => &[false],
                (ClauseDirection::AgainstLoops, Some(false)) => &[true],
                _ => BOTH_DIRECTIONS,
            };
            return fan_matches_in(ordinals, &fan.faces, lanes, reversed);
        }
        match mixed_nodes::open_fan(self, vertex) {
            Some(fan) => mixed_nodes::open_fan_matches(ordinals, &fan, lanes),
            None => self.branching_fan_matches((edge, 2), vertex, first_face, ordinals, lanes),
        }
    }

    fn node_matches(
        &self,
        node: &DesignFaceRecipeStructure,
        edge: i64,
        lanes: &[FastSet<i64>],
        direction: ClauseDirection,
    ) -> bool {
        if !self.node_incident_matches(node, edge, lanes) {
            return false;
        }
        let Some(faces) = self.edge_faces.slice(edge) else {
            return false;
        };
        let left = faces[0];
        let Some(vertices) = self.endpoints.get(edge) else {
            return false;
        };
        let closed = vertices[0] == vertices[1];
        if node.sides.is_empty() {
            return closed;
        }
        let use_end_faces = !closed && node.sides.len() > 1;
        let Ok(holds) = sides_hold(node.sides.len(), vertices, |side, end| {
            let ordinals = node.sides[side].values().collect::<Vec<_>>();
            Ok::<_, Infallible>(if use_end_faces {
                self.end_faces_match(edge, vertices[end], left, &ordinals, lanes, direction)
            } else {
                self.oriented_fan(edge, vertices[end], 2)
                    .is_some_and(|fan| fan_matches(&ordinals, &fan, lanes))
            })
        });
        holds
    }

    pub(super) fn resolve(&self, operand: &DesignFaceOperand) -> Option<i64> {
        self.resolve_boundary(operand, false)
    }

    pub(super) fn resolve_prior_feature(&self, operand: &DesignFaceOperand) -> Option<i64> {
        let reference = operand.recipe_references.first()?.design_reference;
        if reference >= 0
            || operand
                .recipe_references
                .iter()
                .any(|held| held.design_reference != reference)
        {
            return None;
        }
        self.resolve_prepared_boundary(&self.prepare(operand, Lanes::PriorFeature)?, false)
    }

    /// The one face whose complete boundary the nodes of `operand` bind when
    /// each prefix operand also supplies the faces that its negative Design
    /// references name. `None` for an operand without a negative reference.
    fn prepare_and_resolve(
        &self,
        operand: &DesignFaceOperand,
        lanes: Lanes,
        feature_faces: Option<&dyn Fn(i64) -> Vec<i64>>,
        single_loop: bool,
        work: &WorkBudget,
    ) -> Result<Option<i64>, BudgetExhausted> {
        let Some(recipe) = self.prepare_lanes(operand, lanes, feature_faces) else {
            return Ok(None);
        };
        self.resolve_program(&recipe, single_loop, work)
    }

    pub(super) fn resolve_earlier_features(
        &self,
        operand: &DesignFaceOperand,
        work: &WorkBudget,
    ) -> Result<Option<i64>, BudgetExhausted> {
        if operand
            .recipe_references
            .iter()
            .all(|reference| reference.design_reference >= 0)
        {
            return Ok(None);
        }
        self.prepare_and_resolve(operand, Lanes::PriorFeature, None, false, work)
    }

    pub(super) fn resolve_feature_side_lanes(
        &self,
        operand: &DesignFaceOperand,
        feature_faces: &dyn Fn(i64) -> Vec<i64>,
    ) -> Result<Option<i64>, BudgetExhausted> {
        self.prepare_and_resolve(
            operand,
            Lanes::Any,
            Some(feature_faces),
            false,
            &WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK),
        )
    }

    pub(super) fn complete_boundaries(&self, operand: &DesignFaceOperand) -> Option<Vec<i64>> {
        Some(self.bindings(&self.prepare(operand, Lanes::Any)?, false))
    }

    pub(super) fn resolve_every_name(&self, operand: &DesignFaceOperand) -> Option<i64> {
        let any = self.bindings(&self.prepare(operand, Lanes::Any)?, false);
        if any.len() < 2 {
            return None;
        }
        let named = self.bindings(&self.prepare(operand, Lanes::EveryName)?, false);
        let mut kept = named.into_iter().filter(|face| any.contains(face));
        let face = kept.next()?;
        kept.next().is_none().then_some(face)
    }

    pub(super) fn binds_face(
        &self,
        operand: &DesignFaceOperand,
        face: i64,
    ) -> Result<bool, BudgetExhausted> {
        if self.resolve(operand) == Some(face)
            || self.resolve_every_name(operand) == Some(face)
            || self.resolve_loop(operand) == Some(face)
        {
            return Ok(true);
        }
        self.resolve_boundary_program(operand, &WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK))
            .map(|bound| bound == Some(face))
    }

    pub(super) fn resolve_loop(&self, operand: &DesignFaceOperand) -> Option<i64> {
        if operand
            .recipe_nodes
            .iter()
            .any(|node| !node.has_two_side_clauses())
        {
            return None;
        }
        self.resolve_boundary(operand, true)
    }

    pub(super) fn reads(operand: &DesignFaceOperand) -> bool {
        Self::counted(operand).is_some() || mixed_nodes::has_mixed_counted_recipe(operand)
    }

    fn counted(
        operand: &DesignFaceOperand,
    ) -> Option<(Vec<usize>, Vec<&DesignFaceRecipeStructure>)> {
        use crate::design::decode::operands::{face_recipe_program_kind, FaceRecipeProgramKind};
        if operand.recipe_kind
            != cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind::BoundedFace
        {
            return None;
        }
        let FaceRecipeProgramKind::Counted { header_value } =
            face_recipe_program_kind(&operand.recipe_program)?
        else {
            return None;
        };
        if header_value != operand.recipe_nodes.len() || header_value == 0 {
            return None;
        }
        let ordinals = prefix_operand_ordinals(&operand.recipe_references)?;
        let nodes = operand
            .recipe_nodes
            .iter()
            .map(|node| node.recipe_structure.as_ref())
            .collect::<Option<Vec<_>>>()?;
        let operand_count = prefix_operand_count(&ordinals);
        if nodes
            .iter()
            .any(|node| !node.has_boundary_edge_ordinals_below(operand_count))
        {
            return None;
        }
        Some((ordinals, nodes))
    }

    fn prepare<'a>(
        &self,
        operand: &'a DesignFaceOperand,
        reading: Lanes,
    ) -> Option<BoundaryRecipe<'a>> {
        self.prepare_lanes(operand, reading, None)
    }

    fn prepare_lanes<'a>(
        &self,
        operand: &'a DesignFaceOperand,
        reading: Lanes,
        feature_faces: Option<&dyn Fn(i64) -> Vec<i64>>,
    ) -> Option<BoundaryRecipe<'a>> {
        let (ordinals, nodes) = Self::counted(operand)?;
        let mut lanes = Vec::<FastSet<i64>>::new();
        let mut named = Vec::<bool>::new();
        for (reference, &ordinal) in operand.recipe_references.iter().zip(&ordinals) {
            if ordinal == lanes.len() {
                lanes.push(FastSet::default());
                named.push(false);
            }
            let lane = lanes.get_mut(ordinal)?;
            if reference.design_reference < 0 && reading != Lanes::PriorFeature {
                continue;
            }
            let faces = crate::design::face_resolve::effective_faces(reference)
                .iter()
                .filter_map(|face| super::body_closures::stable_ref(face.as_str()))
                .filter(|slot| self.boundaries.contains_key(slot));
            if reading == Lanes::EveryName && named[ordinal] {
                let faces = faces.collect::<FastSet<_>>();
                lane.retain(|slot| faces.contains(slot));
            } else {
                lane.extend(faces);
            }
            named[ordinal] = true;
        }
        if let Some(feature_faces) = feature_faces {
            if lanes.iter().all(FastSet::is_empty) {
                return None;
            }
            let mut filled = false;
            for (ordinal, lane) in lanes.iter_mut().enumerate() {
                let mut held = operand
                    .recipe_references
                    .iter()
                    .zip(&ordinals)
                    .filter(|(_, held)| **held == ordinal)
                    .map(|(reference, _)| reference)
                    .peekable();
                let Some(first) = held.peek().map(|reference| reference.design_reference) else {
                    continue;
                };
                if !lane.is_empty()
                    || held.any(|reference| {
                        reference.design_reference < 0
                            || !reference.candidate_faces.is_empty()
                            || !reference.candidate_edges.is_empty()
                            || !reference.alternate_selector_faces.is_empty()
                    })
                {
                    continue;
                }
                lane.extend(
                    feature_faces(first)
                        .into_iter()
                        .filter(|slot| self.boundaries.contains_key(slot)),
                );
                filled |= !lane.is_empty();
            }
            if !filled {
                return None;
            }
        }
        let mut candidates = None::<FastSet<i64>>;
        for node in &nodes {
            let mut incident = lanes[usize::try_from(node.root).ok()?].clone();
            incident.extend(&lanes[usize::try_from(node.prelude[0]).ok()?]);
            candidates = Some(match candidates {
                Some(previous) => previous.intersection(&incident).copied().collect(),
                None => incident,
            });
        }
        let mut candidates: Vec<i64> = candidates?.into_iter().collect();
        candidates.sort_unstable();
        Some(BoundaryRecipe {
            lanes,
            nodes,
            candidates,
        })
    }

    fn resolve_boundary(&self, operand: &DesignFaceOperand, single_loop: bool) -> Option<i64> {
        self.resolve_prepared_boundary(&self.prepare(operand, Lanes::Any)?, single_loop)
    }

    fn resolve_prepared_boundary(
        &self,
        recipe: &BoundaryRecipe<'_>,
        single_loop: bool,
    ) -> Option<i64> {
        match self.bindings(recipe, single_loop)[..] {
            [face] => Some(face),
            _ => None,
        }
    }

    fn bindings(&self, recipe: &BoundaryRecipe<'_>, single_loop: bool) -> Vec<i64> {
        let BoundaryRecipe {
            lanes,
            nodes,
            candidates,
        } = recipe;
        let mut resolved = Vec::new();
        for &face in candidates {
            let Some(mut rings) = self.rings(face, single_loop, nodes.len()) else {
                return Vec::new();
            };
            let bound = rings.any(|ring| {
                let mut covered = FastSet::default();
                nodes.iter().all(|node| {
                    sole(ring.iter().copied().filter(|edge| {
                        self.node_matches(node, *edge, lanes, ClauseDirection::Either)
                    }))
                    .is_some_and(|edge| covered.insert(edge))
                })
            });
            if bound {
                resolved.push(face);
            }
        }
        resolved
    }

    fn distinct_edges(&self, face: i64) -> Option<Vec<i64>> {
        let mut seen = FastSet::default();
        let mut edges = self.boundaries.get(&face)?.to_vec();
        edges.retain(|edge| seen.insert(*edge));
        Some(edges)
    }

    fn rings(
        &self,
        face: i64,
        single_loop: bool,
        count: usize,
    ) -> Option<impl Iterator<Item = &[i64]>> {
        let boundary = self.boundaries.get(&face)?;
        let loops = self.boundaries.loops(face)?;
        let whole = (!single_loop).then_some(0..boundary.len());
        let loops = single_loop.then_some(loops).into_iter().flatten().cloned();
        Some(
            whole
                .into_iter()
                .chain(loops)
                .map(|range| &boundary[range])
                .filter(move |ring| ring.len() == count && all_distinct_edges(ring)),
        )
    }

    pub(super) fn resolve_complete(
        &self,
        operand: &DesignFaceOperand,
        work: &WorkBudget,
    ) -> Result<Option<i64>, BudgetExhausted> {
        match self.resolve(operand) {
            None => self.resolve_boundary_program(operand, work),
            face => Ok(face),
        }
    }

    pub(super) fn resolve_boundary_program(
        &self,
        operand: &DesignFaceOperand,
        work: &WorkBudget,
    ) -> Result<Option<i64>, BudgetExhausted> {
        if let Some(recipe) = self.prepare(operand, Lanes::Any) {
            return self.resolve_program(&recipe, false, work);
        }
        mixed_nodes::resolve_mixed_boundary_program(self, operand, work)
    }

    pub(super) fn resolve_loop_program(
        &self,
        operand: &DesignFaceOperand,
        work: &WorkBudget,
    ) -> Result<Option<i64>, BudgetExhausted> {
        self.prepare_and_resolve(operand, Lanes::Any, None, true, work)
    }

    fn resolve_program(
        &self,
        recipe: &BoundaryRecipe<'_>,
        single_loop: bool,
        work: &WorkBudget,
    ) -> Result<Option<i64>, BudgetExhausted> {
        let BoundaryRecipe {
            lanes,
            nodes,
            candidates,
        } = recipe;
        let binds =
            |node: &&DesignFaceRecipeStructure, edge: i64| -> Result<bool, BudgetExhausted> {
                if !self.node_incident_matches(node, edge, lanes) {
                    return Ok(false);
                }
                self.charge_match(edge, work)?;
                Ok(self.node_matches(node, edge, lanes, ClauseDirection::Either))
            };
        let mut resolved = None;
        for &face in candidates {
            let Some(rings) = self.rings(face, single_loop, nodes.len()) else {
                return Ok(None);
            };
            for ring in rings {
                if !nodes_take_edges(nodes, ring, work, binds)? {
                    continue;
                }
                if resolved.is_some_and(|previous| previous != face) {
                    return Ok(None);
                }
                resolved = Some(face);
            }
        }
        Ok(resolved)
    }

    fn charge_match(&self, edge: i64, work: &WorkBudget) -> Result<(), BudgetExhausted> {
        let cost = self.match_work(edge).ok_or(BudgetExhausted)?;
        work.charge_by(cost).then_some(()).ok_or(BudgetExhausted)
    }

    fn match_work(&self, edge: i64) -> Option<usize> {
        let Some(vertices) = self.endpoints.get(edge) else {
            return Some(1);
        };
        vertices.iter().try_fold(1usize, |total, vertex| {
            let corners = self.corners.get(vertex).map_or(0, <[Corner]>::len);
            total.checked_add(
                corners
                    .checked_mul(corners)?
                    .checked_mul(FAN_MATCH_PASSES)?,
            )
        })
    }
}

fn sides_hold<E>(
    clauses: usize,
    vertices: [i64; 2],
    holds: impl Fn(usize, usize) -> Result<bool, E>,
) -> Result<bool, E> {
    let closed = vertices[0] == vertices[1];
    if clauses == 0 || closed != (clauses == 1) {
        return Ok(false);
    }
    if closed {
        return holds(0, 0);
    }
    Ok(holds(0, 0)? && holds(1, 1)? || holds(0, 1)? && holds(1, 0)?)
}

fn nodes_take_edges<N>(
    nodes: &[N],
    ring: &[i64],
    work: &WorkBudget,
    binds: impl Fn(&N, i64) -> Result<bool, BudgetExhausted>,
) -> Result<bool, BudgetExhausted> {
    let mut choices = Vec::with_capacity(nodes.len());
    for node in nodes {
        let mut edges = Vec::new();
        for &edge in ring {
            if !work.charge() {
                return Err(BudgetExhausted);
            }
            if binds(node, edge)? {
                edges.push(edge);
            }
        }
        if edges.is_empty() {
            return Ok(false);
        }
        choices.push(edges);
    }
    has_distinct_edges(&choices, work)
}

fn has_distinct_edges(choices: &[Vec<i64>], work: &WorkBudget) -> Result<bool, BudgetExhausted> {
    let edges = matching::complete_within(
        choices.len(),
        |node| choices[node].iter().copied(),
        || work.charge().then_some(()).ok_or(BudgetExhausted),
    )?;
    Ok(edges.is_some())
}

fn corner_walk_matches(
    edge: i64,
    first_face: i64,
    corners: &[Corner],
    incidence: &FastMap<i64, Vec<usize>>,
    pattern: &[&FastSet<i64>],
) -> bool {
    let mut stack = vec![(edge, 0)];
    let mut path = Vec::new();
    let mut visited = FastSet::default();
    while let Some((current, next)) = stack.last_mut() {
        if path.len() == corners.len() && *current == edge {
            return true;
        }
        let Some(&index) = incidence
            .get(current)
            .and_then(|choices| choices.get(*next))
        else {
            stack.pop();
            if let Some(previous) = path.pop() {
                visited.remove(&previous);
            }
            continue;
        };
        let Some(next_choice) = next.checked_add(1) else {
            return false;
        };
        *next = next_choice;
        let corner = &corners[index];
        if visited.contains(&index)
            || path.is_empty() && corner.face != first_face
            || !pattern[path.len()].contains(&corner.face)
        {
            continue;
        }
        let following = if corner.edges[0] == *current {
            corner.edges[1]
        } else {
            corner.edges[0]
        };
        if following != edge && path.len().checked_add(1) == Some(corners.len()) {
            continue;
        }
        visited.insert(index);
        path.push(index);
        stack.push((following, 0));
    }
    false
}

fn fan_matches(ordinals: &[i32], fan: &[i64], lanes: &[FastSet<i64>]) -> bool {
    fan_matches_in(ordinals, fan, lanes, BOTH_DIRECTIONS)
}

fn cyclic_index(len: usize, start: usize, offset: usize, reverse: bool) -> Option<usize> {
    if len == 0 || start >= len || offset >= len {
        return None;
    }
    if reverse {
        match start.checked_sub(offset) {
            Some(index) => Some(index),
            None => len.checked_sub(offset.checked_sub(start)?),
        }
    } else {
        let rem = len.checked_sub(start)?;
        if offset < rem {
            start.checked_add(offset)
        } else {
            offset.checked_sub(rem)
        }
    }
}

enum SmallVisited {
    Bits { mask: u64, len: usize },
    Set(FastSet<usize>),
}

impl SmallVisited {
    #[inline]
    fn new(capacity: usize) -> Self {
        if capacity <= 64 {
            Self::Bits { mask: 0, len: 0 }
        } else {
            Self::Set(FastSet::default())
        }
    }

    #[inline]
    fn insert(&mut self, index: usize) -> bool {
        match self {
            Self::Bits { mask, len } => {
                let Ok(shift) = u32::try_from(index) else {
                    return false;
                };
                let Some(bit) = 1_u64.checked_shl(shift) else {
                    return false;
                };
                if *mask & bit != 0 {
                    return false;
                }
                *mask |= bit;
                if let Some(next) = len.checked_add(1) {
                    *len = next;
                }
                true
            }
            Self::Set(set) => set.insert(index),
        }
    }

    #[inline]
    fn len(&self) -> usize {
        match self {
            Self::Bits { len, .. } => *len,
            Self::Set(set) => set.len(),
        }
    }
}

#[inline]
fn all_distinct_edges(ring: &[i64]) -> bool {
    if ring.len() <= 16 {
        return (0..ring.len()).all(|i| {
            i.checked_add(1)
                .is_some_and(|start| !ring[start..].contains(&ring[i]))
        });
    }
    let mut seen =
        FastSet::with_capacity_and_hasher(ring.len(), std::hash::BuildHasherDefault::default());
    ring.iter().all(|&edge| seen.insert(edge))
}

fn fan_matches_in(
    ordinals: &[i32],
    fan: &[i64],
    lanes: &[FastSet<i64>],
    reversed: &[bool],
) -> bool {
    ordinals.len() == fan.len()
        && (0..fan.len()).any(|start| {
            reversed.iter().any(|&reverse| {
                ordinals.iter().enumerate().all(|(offset, ordinal)| {
                    let Some(index) = cyclic_index(fan.len(), start, offset, reverse) else {
                        return false;
                    };
                    usize::try_from(*ordinal)
                        .ok()
                        .and_then(|ordinal| lanes.get(ordinal))
                        .is_some_and(|lane| lane.contains(&fan[index]))
                })
            })
        })
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod prh16b_tests {
    use super::FaceRecipeIndex;
    use crate::test_support::history::tetrahedron_topology;

    #[test]
    fn lazy_face_recipe_index_matches_eager() {
        let mut topology = tetrahedron_topology();
        let index = FaceRecipeIndex::new(&topology);
        // Querying individual faces before touching reverse maps must populate only face data.
        for &face in &topology.faces {
            assert!(index.boundaries.contains_key(&face));
            assert!(index.boundaries.get(&face).is_some_and(|e| !e.is_empty()));
        }
        assert!(!index.boundaries.contains_key(&999_999));
        assert!(index.edge_faces.built.get().is_none());
        assert!(index.corners.maps.get().is_none());

        // Trigger lazy reverse maps and verify consistency across forward/reversed tables.
        let mut expected_edges: Vec<(i64, Vec<i64>)> = Vec::new();
        for &face in &topology.faces {
            for &edge in index.boundaries.get(&face).unwrap() {
                if let Some((_, faces)) = expected_edges.iter_mut().find(|(e, _)| *e == edge) {
                    faces.push(face);
                } else {
                    expected_edges.push((edge, vec![face]));
                }
            }
        }
        for (edge, mut expected_faces) in expected_edges {
            let mut got = index.edge_faces.slice(edge).unwrap().to_vec();
            got.sort_unstable();
            expected_faces.sort_unstable();
            assert_eq!(got, expected_faces);
        }
        for &vertex in &topology.vertices {
            assert!(index
                .vertex_edges
                .get(&vertex)
                .is_some_and(|e| !e.is_empty()));
            assert!(index.corners.get(&vertex).is_some_and(|c| !c.is_empty()));
            assert_eq!(
                index.corners[&vertex].len(),
                index.corners.get(&vertex).unwrap().len()
            );
        }

        // Unsorted topology order must produce identical boundary and edge-face sets.
        topology.faces.reverse();
        topology.face_loops.reverse();
        topology.loop_coedges.reverse();
        topology.coedge_topology.reverse();
        topology.edge_vertices.reverse();
        let rev_index = FaceRecipeIndex::new(&topology);
        for &face in &topology.faces {
            assert_eq!(rev_index.boundaries.get(&face), index.boundaries.get(&face));
        }
    }

    #[test]
    fn edge_ends_are_those_of_the_sole_row_in_any_table_order() {
        use super::{LazyEndpoints, RecipeSource};
        use cadmpeg_f3d_native::history_records::{
            AsmHistoricalEdge, AsmHistoricalTopology, SharedVec,
        };
        use std::sync::Arc;

        let mut rows: Vec<AsmHistoricalEdge> = (0..128)
            .map(|i| AsmHistoricalEdge {
                edge: 1000 + i * 2,
                start_vertex: i,
                end_vertex: i + 1,
            })
            .collect();
        // Duplicate key + unsorted order
        rows.push(AsmHistoricalEdge {
            edge: 1020,
            start_vertex: 99,
            end_vertex: 100,
        });
        let dup_sorted = AsmHistoricalTopology {
            edge_vertices: SharedVec::from({
                let mut v = rows.clone();
                v.sort_by_key(|r| r.edge);
                v
            }),
            ..Default::default()
        };
        rows.reverse();
        let dup_unsorted = AsmHistoricalTopology {
            edge_vertices: SharedVec::from(rows),
            ..Default::default()
        };
        for topo in [&dup_sorted, &dup_unsorted] {
            let source = Arc::new(RecipeSource::new(topo));
            let endpoints = LazyEndpoints::new(Arc::clone(&source));
            assert_eq!(endpoints.get(1000), Some([0, 1]));
            assert_eq!(endpoints.get(1020), None);
            assert_eq!(endpoints.get(1021), None);
            source.ensure_dense();
            assert_eq!(endpoints.get(1000), Some([0, 1]));
            assert_eq!(endpoints.get(1020), None);
            assert_eq!(endpoints.get(1021), None);
        }
    }

    #[test]
    fn face_boundary_data_cached_corners_and_dense_endpoints_match_fresh_computation() {
        use super::{
            loop_corner_vertices_into, LazyBoundaries, LazyEndpoints, RecipeSource, VertexMaps,
        };
        use cadmpeg_f3d_native::history_records::{
            AsmHistoricalCoedge, AsmHistoricalEdge, AsmHistoricalRelation, AsmHistoricalTopology,
            SharedVec,
        };
        use std::sync::Arc;

        // Build >= 64 edges so dense RankBlock + flat Vec<[i64; 2]> endpoints activate.
        let mut edges = Vec::new();
        let mut coedges = Vec::new();
        let mut loop_coedges = Vec::new();

        // Face 1: 4-edge outer loop (loop 100) + 2-edge inner bi-gon loop (loop 101).
        let face_loops = vec![AsmHistoricalRelation {
            owner_ref: 1,
            member_refs: vec![100, 101],
        }];
        loop_coedges.push(AsmHistoricalRelation {
            owner_ref: 100,
            member_refs: vec![200, 201, 202, 203],
        });
        for (i, (v0, v1)) in [(10, 11), (11, 12), (12, 13), (13, 10)]
            .into_iter()
            .enumerate()
        {
            let e = 1000 + i64::try_from(i).expect("fits");
            let ce = 200 + i64::try_from(i).expect("fits");
            edges.push(AsmHistoricalEdge {
                edge: e,
                start_vertex: v0,
                end_vertex: v1,
            });
            coedges.push(AsmHistoricalCoedge {
                coedge: ce,
                owner_loop: 100,
                edge: e,
                next: 200 + i64::try_from((i + 1) % 4).expect("fits"),
                previous: 200 + i64::try_from((i + 3) % 4).expect("fits"),
                radial_next: ce,
            });
        }
        // Inner 2-edge bi-gon loop sharing two vertices (20, 21).
        loop_coedges.push(AsmHistoricalRelation {
            owner_ref: 101,
            member_refs: vec![204, 205],
        });
        for (i, (v0, v1)) in [(20, 21), (21, 20)].into_iter().enumerate() {
            let e = 1004 + i64::try_from(i).expect("fits");
            let ce = 204 + i64::try_from(i).expect("fits");
            edges.push(AsmHistoricalEdge {
                edge: e,
                start_vertex: v0,
                end_vertex: v1,
            });
            coedges.push(AsmHistoricalCoedge {
                coedge: ce,
                owner_loop: 101,
                edge: e,
                next: 204 + i64::try_from((i + 1) % 2).expect("fits"),
                previous: 204 + i64::try_from((i + 1) % 2).expect("fits"),
                radial_next: ce,
            });
        }
        // Pad remaining edges up to 80 so dense endpoints activate.
        for i in 6..80_i64 {
            edges.push(AsmHistoricalEdge {
                edge: 1000 + i,
                start_vertex: 100 + i,
                end_vertex: 101 + i,
            });
        }

        let topology = AsmHistoricalTopology {
            faces: vec![1].into(),
            face_loops: SharedVec::from(face_loops),
            loop_coedges: SharedVec::from(loop_coedges),
            coedge_topology: SharedVec::from(coedges),
            edge_vertices: SharedVec::from(edges),
            ..Default::default()
        };

        let source = Arc::new(RecipeSource::new(&topology));
        let endpoints = Arc::new(LazyEndpoints::new(Arc::clone(&source)));
        let boundaries = Arc::new(LazyBoundaries::new(
            Arc::clone(&source),
            Arc::clone(&endpoints),
        ));

        // LazyBoundaries triggers ensure_dense() on first access.
        let data = boundaries.data(1).expect("face 1 boundary");
        assert!(source.edge_vertices.ensure_dense());
        assert!(source
            .edge_endpoint_values
            .get()
            .is_some_and(Option::is_some));

        // Verify dense flat endpoints match LazyKeyedRows::sole for present/absent/out-of-range keys.
        for edge_id in [999, 1000, 1005, 1079, 1080, 9999] {
            assert_eq!(
                endpoints.get(edge_id),
                source
                    .edge_vertices
                    .sole(edge_id)
                    .map(|row| [row.start_vertex, row.end_vertex])
            );
        }

        // Verify cached FaceBoundaryData.corners matches fresh loop_corner_vertices_into.
        assert_eq!(data.corners.len(), data.edges.len());
        let mut ends_buf = Vec::new();
        let mut fresh_vertices = Vec::new();
        for range in &data.loops {
            assert!(loop_corner_vertices_into(
                &data.edges[range.clone()],
                &endpoints,
                &mut ends_buf,
                &mut fresh_vertices
            ));
            let cached = &data.corners[range.clone()];
            assert_eq!(cached.len(), fresh_vertices.len());
            for (c, f) in cached.iter().zip(&fresh_vertices) {
                assert_eq!(c.as_slice(), f.as_slice());
            }
        }

        // Verify VertexMaps::build produces exact expected corners using cached corners.
        let maps = VertexMaps::build(&source, &boundaries);
        for v in [10_i64, 11, 12, 13] {
            let cs = maps.corners.slice(v).expect("outer vertex corners");
            assert_eq!(cs.len(), 1);
            assert!(cs[0].ordered);
            assert_eq!(cs[0].face, 1);
        }
        for v in [20_i64, 21] {
            let cs = maps.corners.slice(v).expect("bi-gon vertex corners");
            assert_eq!(cs.len(), 1);
            assert!(!cs[0].ordered);
            assert_eq!(cs[0].face, 1);
        }
    }
}
