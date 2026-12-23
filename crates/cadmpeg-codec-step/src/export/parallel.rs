// SPDX-License-Identifier: Apache-2.0
//! Parallel-safe topology precomputation and shape-item emission dispatch.

use std::cmp::Reverse;
use std::collections::hash_map::Entry;
use std::collections::BTreeSet;
use std::hash::BuildHasher;
use std::ops::Range;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::approximation::{
    AheadKind, ApproximatorView, BatchCommitOutcome, ExactCurvePeek, SampledCurvePeek, SurfacePeek,
};
use cadmpeg_ir::geometry::helix::{HelixCurveConstruction, HelixSurfaceConstruction};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface};
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::ids::ShellId;
use cadmpeg_ir::index::FastBuildHasher;
use cadmpeg_ir::topology::{BodyKind, Region};

use super::closed_surfaces::ClosedBound;
use super::face_emit::{self, EmitStore, ModelTables};
use super::implicit_outer::OuterBound;
use super::{Builder, FastMap, Helices, RegionItem, WrittenAnalyticSurface, WrittenSurface};
use crate::geometry;
use crate::loss::StepLossCode;
use crate::options::StepSchema;
use crate::writer::{
    checked_ref_u32, checked_span_u32, push_ref, usize_from_u32, ChunkPiece, CoordinateKey,
    DeferredChunk, Emitter, NonFiniteMark, Ref, StepEmit,
};

const WAVE_REGIONS: usize = 256;
const WAVE_FACES: usize = 65_536;

impl<'a> Builder<'a> {
    /// Emit all shape items in deterministic document order.
    ///
    /// Self-contained B-rep regions run across `workers` in bounded waves using
    /// a read-only view of precomputed `Approximator` fits (falling back to
    /// serial for any region that requires dynamic `Approximator` / `Helices`
    /// mutation, shares topology/carriers with another region, or hits a
    /// resource refusal).
    pub(super) fn emit_shape_items_parallel(&mut self, context: Ref, workers: usize) -> Vec<Ref> {
        let ir = self.tables.ir;
        let regions = self.region_items();
        let regions = regions.as_slice();
        let deferred_parallel = workers > 1 && regions.len() >= 2;
        self.emitter
            .reserve_for_document(&ir.geometry, deferred_parallel);
        if !deferred_parallel {
            return self.emit_shape_items_serial(regions, context);
        }

        let plan = classify_regions(self, regions);
        let eligible_count = plan.iter().filter(|m| m.eligible).count();
        if eligible_count < 2 {
            return self.emit_shape_items_serial(regions, context);
        }

        let closed_regions: Vec<&[ShellId]> = plan
            .iter()
            .filter_map(|meta| (meta.eligible && meta.is_closed()).then_some(meta.complete)?)
            .collect();
        if closed_regions.len() >= 2 && workers > 1 {
            let chunk_size = closed_regions.len().div_ceil(workers).max(1);
            let chunks: Vec<_> = closed_regions.chunks(chunk_size).collect();
            if chunks.len() > 1 {
                let next = std::sync::atomic::AtomicUsize::new(0);
                let results: Vec<std::sync::Mutex<Option<Vec<NonManifoldSplit<'a>>>>> = (0..chunks
                    .len())
                    .map(|_| std::sync::Mutex::new(None))
                    .collect();
                let run = || loop {
                    let ci = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(chunk) = chunks.get(ci) else {
                        break;
                    };
                    let out = chunk
                        .iter()
                        .map(|shells| collect_non_manifold_splits(&self.tables, shells))
                        .collect();
                    if let Ok(mut guard) = results[ci].lock() {
                        *guard = Some(out);
                    }
                };
                cadmpeg_core::parallelism::join_pool(chunks.len() - 1, &run, run);
                for cell in results {
                    if let Some(batch) = cell.into_inner().ok().flatten() {
                        for split in batch {
                            apply_non_manifold_split(&mut self.tables, split);
                        }
                    }
                }
            } else {
                for shells in closed_regions {
                    self.split_non_manifold_edges(shells);
                }
            }
        } else {
            for shells in closed_regions {
                self.split_non_manifold_edges(shells);
            }
        }

        let mut items = Vec::new();
        let mut cursor = 0_usize;
        let mut scratch_params = String::new();

        while cursor < regions.len() {
            if !plan[cursor].eligible {
                self.emit_region_serial(regions[cursor].region, &plan[cursor], context, &mut items);
                cursor += 1;
                continue;
            }

            let mut wave_indices = Vec::with_capacity(WAVE_REGIONS);
            let mut wave_faces = 0_usize;
            let mut scan = cursor;
            while scan < regions.len() && wave_indices.len() < WAVE_REGIONS {
                if plan[scan].eligible {
                    if !wave_indices.is_empty() && wave_faces + plan[scan].face_count > WAVE_FACES {
                        break;
                    }
                    wave_faces += plan[scan].face_count;
                    wave_indices.push(scan);
                }
                scan += 1;
            }

            if wave_indices.len() < 2 {
                self.emit_region_serial(regions[cursor].region, &plan[cursor], context, &mut items);
                cursor += 1;
                continue;
            }

            let mut dispatch: Vec<(usize, usize)> = wave_indices
                .iter()
                .enumerate()
                .map(|(slot, &reg_idx)| (slot, reg_idx))
                .collect();
            dispatch
                .sort_unstable_by_key(|&(_, reg_idx)| (Reverse(plan[reg_idx].face_count), reg_idx));

            let forks = {
                let sources = ChunkSources {
                    tables: &self.tables,
                    approximations: self.approximations.ahead_view(),
                    helix_surfaces: &self.helix_surfaces,
                    helix_curves: &self.helix_curves,
                };
                self.context
                    .fork_each(workers, &dispatch, |fork_ctx, &(_, reg_idx)| {
                        let meta = &plan[reg_idx];
                        Some(emit_brep_region_chunk(
                            &sources,
                            fork_ctx,
                            regions[reg_idx].region.id.as_str(),
                            meta.shells(),
                            meta.is_closed(),
                        ))
                    })
            };

            let mut ordered_results: Vec<Option<cadmpeg_core::decode::Forked<ChunkOutcome<'a>>>> =
                (0..wave_indices.len()).map(|_| None).collect();
            for ((slot, _), forked) in dispatch.into_iter().zip(forks) {
                ordered_results[slot] = Some(forked);
            }

            let mut wave_pos = 0_usize;
            let Some(&last_wave_reg) = wave_indices.last() else {
                continue;
            };
            let mut refused_at = None;
            while cursor <= last_wave_reg {
                if !plan[cursor].eligible {
                    self.emit_region_serial(
                        regions[cursor].region,
                        &plan[cursor],
                        context,
                        &mut items,
                    );
                    cursor += 1;
                    continue;
                }
                debug_assert_eq!(wave_indices[wave_pos], cursor);
                let slot = ordered_results[wave_pos].take();
                wave_pos += 1;
                let Some(forked) = slot else {
                    refused_at = Some(cursor);
                    break;
                };
                match &forked.value {
                    ChunkOutcome::NeedsSerial => {
                        self.emit_region_serial(
                            regions[cursor].region,
                            &plan[cursor],
                            context,
                            &mut items,
                        );
                    }
                    ChunkOutcome::Ready(chunk) => {
                        match self
                            .approximations
                            .commit_ahead_batch_with_chunk(&chunk.consumed_approximations, &forked)
                        {
                            BatchCommitOutcome::Committed => {
                                if let ChunkOutcome::Ready(chunk) = forked.value {
                                    self.stitch_brep_region_chunk(
                                        regions[cursor].region,
                                        &plan[cursor],
                                        *chunk,
                                        context,
                                        &mut items,
                                        &mut scratch_params,
                                    );
                                }
                            }
                            BatchCommitOutcome::ApproximatorMismatch => {
                                self.emit_region_serial(
                                    regions[cursor].region,
                                    &plan[cursor],
                                    context,
                                    &mut items,
                                );
                            }
                            BatchCommitOutcome::ContextRefused => {
                                refused_at = Some(cursor);
                                break;
                            }
                        }
                    }
                }
                cursor += 1;
            }

            if let Some(start_serial) = refused_at {
                for rem in start_serial..regions.len() {
                    self.emit_region_serial(regions[rem].region, &plan[rem], context, &mut items);
                }
                break;
            }
        }

        self.emitter.write_for(None);
        items
    }

    fn emit_region_serial(
        &mut self,
        region: &'a Region,
        meta: &RegionPlan<'a>,
        context: Ref,
        items: &mut Vec<Ref>,
    ) {
        self.emitter.write_for(Some(region.body.as_str()));
        if meta.is_omitted() {
            return;
        }
        let region_shells = meta.shells();
        if meta.is_wire() {
            let wire_written = if let Some(item) = self.emit_wire_region(region, region_shells) {
                let shape_item = self.place_body_item(&region.body, item, context);
                items.push(shape_item);
                self.body_shape_refs
                    .entry(region.body.as_str().to_owned())
                    .or_insert(shape_item);
                self.body_item_refs
                    .entry(region.body.as_str().to_owned())
                    .or_default()
                    .push(shape_item);
                self.body_step_item_refs
                    .entry(region.body.as_str().to_owned())
                    .or_default()
                    .push(item);
                self.body_step_refs
                    .entry(region.body.as_str().to_owned())
                    .or_insert(item);
                true
            } else {
                self.empty_wire_regions
                    .insert(region.id.as_str().to_owned());
                false
            };
            self.emit_region_fallback_geometry(region, region_shells, context, wire_written, items);
            return;
        }
        if meta.is_surface_set() {
            if let Some(item) = self.emit_surface_set_region(region_shells) {
                self.surface_set_items.insert(item);
                let shape_item = self.place_body_item(&region.body, item, context);
                items.push(shape_item);
                self.body_shape_refs
                    .entry(region.body.as_str().to_owned())
                    .or_insert(shape_item);
                self.body_step_refs
                    .entry(region.body.as_str().to_owned())
                    .or_insert(item);
                self.body_item_refs
                    .entry(region.body.as_str().to_owned())
                    .or_default()
                    .push(shape_item);
                self.body_step_item_refs
                    .entry(region.body.as_str().to_owned())
                    .or_default()
                    .push(item);
                return;
            }
        }
        self.emit_brep_region_serial(
            region,
            region_shells,
            meta.complete.is_none(),
            context,
            items,
        );
    }

    fn stitch_brep_region_chunk(
        &mut self,
        region: &'a Region,
        meta: &RegionPlan<'a>,
        chunk: RegionChunk<'a>,
        context: Ref,
        items: &mut Vec<Ref>,
        scratch_params: &mut String,
    ) {
        self.emitter.write_for(Some(region.body.as_str()));

        let chunk_idx = self.emitter.next_deferred_chunk_index();
        let mut local_to_global = Vec::with_capacity(chunk.emitter.ops.len());
        let mut op_to_global_line = Vec::with_capacity(chunk.emitter.ops.len());
        let mut line_count_before_op = Vec::with_capacity(chunk.emitter.ops.len());

        for op in &chunk.emitter.ops {
            let line_before = self.emitter.instance_count();
            line_count_before_op.push(line_before);
            match op {
                ChunkOp::PcurveContext => {
                    let global_ref = self.emitter.pcurve_context();
                    local_to_global.push(global_ref);
                    op_to_global_line
                        .push((self.emitter.instance_count() > line_before).then_some(line_before));
                }
                ChunkOp::Coord {
                    key,
                    hash,
                    finite,
                    start,
                    end,
                } => {
                    let (global_ref, line_opt) = self
                        .emitter
                        .emit_coord_deferred(*key, *hash, *finite, chunk_idx, *start, *end);
                    local_to_global.push(global_ref);
                    op_to_global_line.push(line_opt);
                }
                ChunkOp::Interned {
                    tally,
                    piece_start,
                    piece_end,
                } => {
                    scratch_params.clear();
                    for piece in &chunk.emitter.pieces[*piece_start..*piece_end] {
                        match *piece {
                            ChunkPiece::Lit(s, e) => {
                                scratch_params.push_str(
                                    &chunk.emitter.text[usize_from_u32(s)..usize_from_u32(e)],
                                );
                            }
                            ChunkPiece::LocalRef(idx) => {
                                push_ref(scratch_params, local_to_global[usize_from_u32(idx)]);
                            }
                        }
                    }
                    let global_ref = self.emitter.emit_interned(tally, scratch_params);
                    local_to_global.push(global_ref);
                    op_to_global_line
                        .push((self.emitter.instance_count() > line_before).then_some(line_before));
                }
                ChunkOp::Entity {
                    tally,
                    has_non_finite,
                    piece_start,
                    piece_end,
                } => {
                    let global_ref = self.emitter.emit_entity_deferred(
                        tally,
                        *has_non_finite,
                        chunk_idx,
                        *piece_start,
                        *piece_end,
                    );
                    local_to_global.push(global_ref);
                    op_to_global_line.push(Some(line_before));
                }
            }
        }

        let end_line_count = self.emitter.instance_count();
        for &(op_idx, answered) in &chunk.emitter.non_finite_ops {
            if let Some(line_idx) = op_to_global_line[op_idx] {
                self.emitter.push_non_finite_line(line_idx, answered);
            }
        }
        for range in &chunk.emitter.discarded_op_ranges {
            let g_start = line_count_before_op
                .get(range.start)
                .copied()
                .unwrap_or(end_line_count);
            let g_end = line_count_before_op
                .get(range.end)
                .copied()
                .unwrap_or(end_line_count);
            self.emitter.push_discarded_range(g_start..g_end);
        }

        let map_ref = |local: Ref| {
            cadmpeg_core::decode::index_from_u64(local.0 - 1)
                .and_then(|idx| local_to_global.get(idx).copied())
                .unwrap_or(local)
        };

        for loss in chunk.losses {
            match loss {
                ChunkLoss::Direct(code, msg) => self.loss(code, msg),
                ChunkLoss::TopologyRelation {
                    identity,
                    code,
                    message,
                } => self.topology_relation_loss(identity, code, message),
                ChunkLoss::RegionRelation {
                    region,
                    identity,
                    code,
                    message,
                } => self.region_relation_loss(&region, identity, code, message),
            }
        }
        if let Some(error) = chunk.edge_split_error {
            self.edge_split_error.get_or_insert(error);
        }
        if let Some(error) = chunk.surface_error {
            self.surface_error.get_or_insert(error);
        }

        self.written_analytic_surfaces
            .extend(chunk.written_analytic_surfaces);
        for (id, mut written) in chunk.surface_refs {
            written.reference = map_ref(written.reference);
            self.surface_refs.insert(id, written);
        }
        for (id, r) in chunk.curve_refs {
            self.curve_refs.insert(id, map_ref(r));
        }
        for (id, mut refs) in chunk.edge_refs {
            for r in &mut refs {
                *r = map_ref(*r);
            }
            self.edge_refs.insert(id, refs);
        }
        for (key, mut refs) in chunk.edge_occurrence_refs {
            for r in &mut refs {
                *r = map_ref(*r);
            }
            self.edge_occurrence_refs.insert(key, refs);
        }
        for (id, r) in chunk.edge_midpoints {
            self.edge_midpoints.insert(id, map_ref(r));
        }
        for (id, r) in chunk.vertex_refs {
            self.vertex_refs.insert(id, map_ref(r));
        }
        for (id, r) in chunk.point_refs {
            self.point_refs.insert(id, map_ref(r));
        }
        for (id, r) in chunk.face_step_refs {
            self.face_step_refs.insert(id, map_ref(r));
        }

        for id in chunk.written_procedural_surfaces {
            self.written_procedural_surfaces.insert(id.to_owned());
        }
        for id in chunk.written_procedural_curves {
            self.written_procedural_curves.insert(id.to_owned());
        }
        for id in chunk.fitted_helix_surfaces {
            self.fitted_helix_surfaces.insert(id.to_owned());
        }
        for id in chunk.fitted_helix_curves {
            self.fitted_helix_curves.insert(id.to_owned());
        }
        for id in chunk.sampled_surfaces {
            self.sampled_surfaces.insert(id.to_owned());
        }
        for id in chunk.sampled_curves {
            self.sampled_curves.insert(id.to_owned());
        }
        for id in chunk.non_finite_carriers {
            self.non_finite_carriers.insert(id.to_owned());
        }
        for id in chunk.non_finite_constructions {
            self.non_finite_constructions.insert(id.to_owned());
        }
        for id in chunk.curveless_edges {
            self.curveless_edges.insert(id.to_owned());
        }
        for id in chunk.point_loop_curves {
            self.point_loop_curves.insert(id.to_owned());
        }
        for id in chunk.point_loop_points {
            self.point_loop_points.insert(id.to_owned());
        }
        for id in chunk.unknown_surface_faces {
            self.unknown_surface_faces.insert(id.to_owned());
        }
        for id in chunk.unsplit_open_edges {
            self.unsplit_open_edges.insert(id.to_owned());
        }
        for id in chunk.fitted_surface_pcurves {
            self.fitted_surface_pcurves.insert(id.to_owned());
        }
        for id in chunk.elliptical_cone_net_surfaces {
            self.elliptical_cone_net_surfaces.insert(id.to_owned());
        }
        for id in chunk.elliptical_cone_net_pcurves {
            self.elliptical_cone_net_pcurves.insert(id.to_owned());
        }
        for id in chunk.unwritten_pcurve_carriers {
            self.unwritten_pcurve_carriers.insert(id.to_owned());
        }

        let region_shells = meta.shells();
        let Some((_, void_ids)) = region_shells.split_first() else {
            return;
        };
        let outer = chunk.outer.map(|(r, c)| (map_ref(r), c));
        let mut voids = Vec::with_capacity(chunk.voids.len());
        for (r, c) in chunk.voids.into_iter().flatten() {
            voids.push((map_ref(r), c));
        }
        if chunk.emitter.span_overflow {
            self.emitter.mark_span_overflow();
        }
        let mut ref_overflow = false;
        let local_to_global_u32: Vec<u32> = local_to_global
            .into_iter()
            .map(|r| checked_ref_u32(r.0, &mut ref_overflow))
            .collect();
        if ref_overflow {
            self.emitter.mark_span_overflow();
        }
        self.emitter.push_deferred_chunk(DeferredChunk {
            text: chunk.emitter.text,
            pieces: chunk.emitter.pieces,
            local_to_global: local_to_global_u32,
        });

        let partial = meta.complete.is_none();
        let closed = meta.is_closed();
        let solid = closed
            && !partial
            && outer.is_some_and(|(_, shell_closed)| shell_closed)
            && voids.len() == self.written_void_count(void_ids)
            && voids.iter().all(|(_, shell_closed)| *shell_closed);
        let mut shell_refs = outer.iter().map(|(shell, _)| *shell).collect::<Vec<_>>();
        shell_refs.extend(voids.iter().map(|(shell, _)| *shell));
        let Some(first_shell) = shell_refs.first().copied() else {
            self.emit_region_fallback_geometry(region, region_shells, context, false, items);
            return;
        };
        if closed && !solid && !partial {
            self.region_loss(
                region.id.as_str(),
                StepLossCode::RegionSolidReducedToSheet,
                format!(
                    "region {} was written as a surface model because its solid shells are incomplete or open",
                    region.id
                ),
            );
        }
        let name = crate::writer::string(
            self.bodies
                .get(region.body.as_str())
                .and_then(|body| body.name.as_deref())
                .unwrap_or(""),
        );
        let item = if !solid {
            self.emitter.emit(
                "SHELL_BASED_SURFACE_MODEL",
                &format!("{name},{}", crate::writer::refs(&shell_refs)),
            )
        } else if voids.is_empty() {
            self.emitter
                .emit("MANIFOLD_SOLID_BREP", &format!("{name},{first_shell}"))
        } else {
            let void_refs: Vec<Ref> = voids
                .iter()
                .map(|(s, _)| {
                    self.emitter
                        .emit("ORIENTED_CLOSED_SHELL", &format!("'',*,{s},.F."))
                })
                .collect();
            self.emitter.emit(
                "BREP_WITH_VOIDS",
                &format!("{name},{first_shell},{}", crate::writer::refs(&void_refs)),
            )
        };
        if solid {
            self.advanced_brep_items.insert(item);
        }
        let shape_item = self.place_body_item(&region.body, item, context);
        items.push(shape_item);
        self.body_shape_refs
            .entry(region.body.as_str().to_owned())
            .or_insert(shape_item);
        self.body_item_refs
            .entry(region.body.as_str().to_owned())
            .or_default()
            .push(shape_item);
        self.body_step_item_refs
            .entry(region.body.as_str().to_owned())
            .or_default()
            .push(item);
        self.body_step_refs
            .entry(region.body.as_str().to_owned())
            .or_insert(if solid { item } else { first_shell });
        let mut wire_written = false;
        if meta.is_mixed_wire() {
            if let Some(item) = self.emit_wire_region(region, region_shells) {
                let shape_item = self.place_body_item(&region.body, item, context);
                items.push(shape_item);
                self.body_shape_refs
                    .entry(region.body.as_str().to_owned())
                    .or_insert(shape_item);
                self.body_item_refs
                    .entry(region.body.as_str().to_owned())
                    .or_default()
                    .push(shape_item);
                self.body_step_item_refs
                    .entry(region.body.as_str().to_owned())
                    .or_default()
                    .push(item);
                self.body_step_refs
                    .entry(region.body.as_str().to_owned())
                    .or_insert(item);
                wire_written = true;
            } else {
                self.empty_wire_regions
                    .insert(region.id.as_str().to_owned());
            }
        }
        self.emit_region_fallback_geometry(region, region_shells, context, wire_written, items);
    }
}

#[derive(Clone, Copy)]
enum RegionFlavor {
    Omitted,
    Wire,
    SurfaceSet,
    Solid { mixed_wire: bool },
    Sheet { mixed_wire: bool },
}

struct RegionPlan<'a> {
    flavor: RegionFlavor,
    complete: Option<&'a [ShellId]>,
    stated: Vec<ShellId>,
    face_count: usize,
    eligible: bool,
}

impl RegionPlan<'_> {
    fn shells(&self) -> &[ShellId] {
        match self.complete {
            Some(shells) => shells,
            None => &self.stated,
        }
    }

    fn is_omitted(&self) -> bool {
        matches!(self.flavor, RegionFlavor::Omitted)
    }

    fn is_wire(&self) -> bool {
        matches!(self.flavor, RegionFlavor::Wire)
    }

    fn is_surface_set(&self) -> bool {
        matches!(self.flavor, RegionFlavor::SurfaceSet)
    }

    fn is_closed(&self) -> bool {
        matches!(self.flavor, RegionFlavor::Solid { .. })
    }

    fn is_mixed_wire(&self) -> bool {
        matches!(
            self.flavor,
            RegionFlavor::Solid { mixed_wire: true } | RegionFlavor::Sheet { mixed_wire: true }
        )
    }
}

#[derive(Default)]
struct RegionTouches<'a> {
    shells: Vec<u32>,
    faces: Vec<u32>,
    loops: Vec<u32>,
    coedges: Vec<u32>,
    edges: Vec<u32>,
    vertices: Vec<u32>,
    points: Vec<u32>,
    surfaces: Vec<u32>,
    curves: Vec<u32>,
    pcurves: Vec<u32>,
    dangling: Vec<(u8, &'a str)>,
}

const ARENA_SHELL: u8 = 0;
const ARENA_EDGE: u8 = 1;
const ARENA_VERTEX: u8 = 2;
const ARENA_POINT: u8 = 3;
const ARENA_FACE: u8 = 4;
const ARENA_LOOP: u8 = 5;
const ARENA_COEDGE: u8 = 6;
const ARENA_SURFACE: u8 = 7;
const ARENA_CURVE: u8 = 8;
const ARENA_PCURVE: u8 = 9;

fn push_indexed<'a, T>(
    map: &super::face_emit::ArenaMap<'a, T>,
    id: &'a str,
    arena_tag: u8,
    indices: &mut Vec<u32>,
    dangling: &mut Vec<(u8, &'a str)>,
) {
    if let Some(idx) = map.index_of(id).and_then(|i| u32::try_from(i).ok()) {
        indices.push(idx);
    } else {
        dangling.push((arena_tag, id));
    }
}

fn push_vertex_touch<'a>(
    tables: &ModelTables<'a>,
    vid: &'a str,
    touches: &mut RegionTouches<'a>,
    seen_vertices: &mut super::FastSet<&'a str>,
) {
    if !seen_vertices.insert(vid) {
        return;
    }
    push_indexed(
        &tables.vertices,
        vid,
        ARENA_VERTEX,
        &mut touches.vertices,
        &mut touches.dangling,
    );
    if let Some(v) = tables.vertices.get(vid).copied() {
        push_indexed(
            &tables.points,
            v.point.as_str(),
            ARENA_POINT,
            &mut touches.points,
            &mut touches.dangling,
        );
    }
}

fn classify_single_region<'a>(
    tables: &ModelTables<'a>,
    item: RegionItem<'a>,
) -> (RegionPlan<'a>, RegionTouches<'a>, bool) {
    let region = item.region;
    let omitted = tables.omitted_prototype_bodies.contains(&region.body);
    if omitted {
        return (
            RegionPlan {
                flavor: RegionFlavor::Omitted,
                complete: None,
                stated: Vec::new(),
                face_count: 0,
                eligible: false,
            },
            RegionTouches::default(),
            false,
        );
    }
    let complete = item.complete_shells(&tables.children);
    let stated = if complete.is_some() {
        Vec::new()
    } else {
        region.stated_shells().cloned().collect()
    };
    let region_shells: &[ShellId] = match complete {
        Some(shells) => shells,
        None => &stated,
    };
    let body_kind = tables
        .bodies
        .get(region.body.as_str())
        .map_or(BodyKind::General, |body| body.kind);
    let mut face_count = 0_usize;
    let mut has_surface_topology = false;
    let mut has_wire_topology = false;
    for shell_id in region_shells {
        if let Some(shell) = tables.shells.get(shell_id.as_str()).copied() {
            let n_faces = tables.children.stated_shell_faces(&shell.id).len();
            face_count += n_faces;
            if n_faces > 0 {
                has_surface_topology = true;
            }
            if !shell.members.is_empty() {
                has_wire_topology = true;
            }
        }
    }
    let mixed_wire = body_kind == BodyKind::General && has_wire_topology;
    let is_wire =
        body_kind == BodyKind::Wire || (body_kind == BodyKind::General && !has_surface_topology);
    let closed = body_kind == BodyKind::Solid;
    let need_surface_set_check = !is_wire && !closed && !mixed_wire;

    let mut touches = RegionTouches::default();
    let mut surface_stack: Vec<&'a str> = Vec::new();
    let mut curve_stack: Vec<&'a str> = Vec::new();
    let mut seen_vertices: super::FastSet<&'a str> = super::FastSet::default();
    let mut seen_edges: super::FastSet<&'a str> = super::FastSet::default();
    let mut seen_surfaces: super::FastSet<&'a str> = super::FastSet::default();
    let mut seen_curves: super::FastSet<&'a str> = super::FastSet::default();

    for shell_id in region_shells {
        let Some(shell) = tables.shells.get(shell_id.as_str()).copied() else {
            continue;
        };
        push_indexed(
            &tables.shells,
            shell.id.as_str(),
            ARENA_SHELL,
            &mut touches.shells,
            &mut touches.dangling,
        );
        for vid in shell.free_vertices() {
            push_vertex_touch(tables, vid.as_str(), &mut touches, &mut seen_vertices);
        }
        for eid in shell.wire_edges() {
            let eid = eid.as_str();
            if seen_edges.insert(eid) {
                push_indexed(
                    &tables.edges,
                    eid,
                    ARENA_EDGE,
                    &mut touches.edges,
                    &mut touches.dangling,
                );
                if let Some(edge) = tables.edges.get(eid).copied() {
                    if let Some(ends) = &edge.ends {
                        push_vertex_touch(
                            tables,
                            ends.start.as_str(),
                            &mut touches,
                            &mut seen_vertices,
                        );
                        push_vertex_touch(
                            tables,
                            ends.end.as_str(),
                            &mut touches,
                            &mut seen_vertices,
                        );
                    }
                    if let Some(cid) = edge.curve() {
                        curve_stack.push(cid.as_str());
                    }
                }
            }
        }
        for &face in tables.children.stated_shell_faces(&shell.id) {
            push_indexed(
                &tables.faces,
                face.id.as_str(),
                ARENA_FACE,
                &mut touches.faces,
                &mut touches.dangling,
            );
            surface_stack.push(face.surface.as_str());
            if let Some(OuterBound::Closed(bound)) =
                tables.implicit_outer_bounds.get(face.id.as_str())
            {
                if let ClosedBound::Spindle(spindle) = bound.as_ref() {
                    for vid in spindle.vertices() {
                        if let Some(v) = tables.vertices.get(vid.as_str()).copied() {
                            push_vertex_touch(
                                tables,
                                v.id.as_str(),
                                &mut touches,
                                &mut seen_vertices,
                            );
                        }
                    }
                }
            }
            for loop_id in face.loops.stated() {
                push_indexed(
                    &tables.loops,
                    loop_id.as_str(),
                    ARENA_LOOP,
                    &mut touches.loops,
                    &mut touches.dangling,
                );
                let Some(lp) = tables.loops.get(loop_id.as_str()).copied() else {
                    continue;
                };
                match &lp.boundary {
                    cadmpeg_ir::topology::LoopBoundary::Vertex { vertex, pcurves } => {
                        push_vertex_touch(
                            tables,
                            vertex.as_str(),
                            &mut touches,
                            &mut seen_vertices,
                        );
                        for p in pcurves {
                            push_indexed(
                                &tables.pcurves,
                                p.pcurve.as_str(),
                                ARENA_PCURVE,
                                &mut touches.pcurves,
                                &mut touches.dangling,
                            );
                        }
                    }
                    cadmpeg_ir::topology::LoopBoundary::Ring(_) => {
                        for coedge_id in lp.coedges() {
                            push_indexed(
                                &tables.coedges,
                                coedge_id.as_str(),
                                ARENA_COEDGE,
                                &mut touches.coedges,
                                &mut touches.dangling,
                            );
                            let Some(coedge) = tables.coedges.get(coedge_id.as_str()).copied()
                            else {
                                continue;
                            };
                            for p in &coedge.pcurves {
                                push_indexed(
                                    &tables.pcurves,
                                    p.pcurve.as_str(),
                                    ARENA_PCURVE,
                                    &mut touches.pcurves,
                                    &mut touches.dangling,
                                );
                            }
                            if let Some(use_curve) = &coedge.use_curve {
                                curve_stack.push(use_curve.curve.as_str());
                            }
                            let eid = coedge.edge.as_str();
                            if seen_edges.insert(eid) {
                                push_indexed(
                                    &tables.edges,
                                    eid,
                                    ARENA_EDGE,
                                    &mut touches.edges,
                                    &mut touches.dangling,
                                );
                                if let Some(edge) = tables.edges.get(eid).copied() {
                                    if let Some(ends) = &edge.ends {
                                        push_vertex_touch(
                                            tables,
                                            ends.start.as_str(),
                                            &mut touches,
                                            &mut seen_vertices,
                                        );
                                        push_vertex_touch(
                                            tables,
                                            ends.end.as_str(),
                                            &mut touches,
                                            &mut seen_vertices,
                                        );
                                    }
                                    if let Some(cid) = edge.curve() {
                                        curve_stack.push(cid.as_str());
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    while !surface_stack.is_empty() || !curve_stack.is_empty() {
        while let Some(sid) = surface_stack.pop() {
            if !seen_surfaces.insert(sid) {
                continue;
            }
            push_indexed(
                &tables.surfaces,
                sid,
                ARENA_SURFACE,
                &mut touches.surfaces,
                &mut touches.dangling,
            );
            if let Some(proc_surf) = tables.procedural_surfaces.get(sid).copied() {
                match proc_surf.definition() {
                    ProceduralSurfaceDefinition::LinearSweep(p) => {
                        curve_stack.push(p.directrix().as_str());
                    }
                    ProceduralSurfaceDefinition::Extrusion(p) => {
                        curve_stack.push(p.directrix().as_str());
                    }
                    ProceduralSurfaceDefinition::AxisRevolution(p) => {
                        curve_stack.push(p.directrix().as_str());
                    }
                    ProceduralSurfaceDefinition::ParallelOffset(p) => {
                        surface_stack.push(p.support().as_str());
                    }
                    ProceduralSurfaceDefinition::Offset(p) => {
                        surface_stack.push(p.support().as_str());
                    }
                    ProceduralSurfaceDefinition::Subset(p) => {
                        surface_stack.push(p.support().as_str());
                    }
                    ProceduralSurfaceDefinition::Replica { source, .. } => {
                        surface_stack.push(source.as_str());
                    }
                    ProceduralSurfaceDefinition::CurveBounded {
                        support,
                        boundaries,
                        boundary_pcurves,
                        ..
                    } => {
                        surface_stack.push(support.as_str());
                        for b in boundaries {
                            curve_stack.push(b.as_str());
                        }
                        for p in boundary_pcurves {
                            push_indexed(
                                &tables.pcurves,
                                p.as_str(),
                                ARENA_PCURVE,
                                &mut touches.pcurves,
                                &mut touches.dangling,
                            );
                        }
                    }
                    ProceduralSurfaceDefinition::Ruled { first, second, .. } => {
                        curve_stack.push(first.as_str());
                        curve_stack.push(second.as_str());
                    }
                    ProceduralSurfaceDefinition::Sum(c) => {
                        curve_stack.push(c.first().as_str());
                        curve_stack.push(c.second().as_str());
                    }
                    _ => {}
                }
            }
        }
        while let Some(cid) = curve_stack.pop() {
            if !seen_curves.insert(cid) {
                continue;
            }
            push_indexed(
                &tables.curves,
                cid,
                ARENA_CURVE,
                &mut touches.curves,
                &mut touches.dangling,
            );
            if let Some(curve) = tables.curves.get(cid).copied() {
                if let CurveGeometry::Solved(SolvedCurveGeometry::Composite { segments, .. }) =
                    &curve.geometry
                {
                    for seg in segments {
                        curve_stack.push(seg.curve.as_str());
                    }
                }
            }
            if let Some(proc_curve) = tables.procedural_curves.get(cid).copied() {
                match proc_curve.definition() {
                    ProceduralCurveDefinition::Subset(p) => {
                        curve_stack.push(p.source().as_str());
                    }
                    ProceduralCurveDefinition::Replica { source, .. } => {
                        curve_stack.push(source.as_str());
                    }
                    ProceduralCurveDefinition::SpatialOffset(p) => {
                        curve_stack.push(p.source().as_str());
                    }
                    ProceduralCurveDefinition::Intersection { context, .. }
                    | ProceduralCurveDefinition::Law { context, .. } => {
                        for side in context.sides() {
                            if let Some(s) = &side.surface {
                                surface_stack.push(s.as_str());
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    let flavor = if is_wire {
        RegionFlavor::Wire
    } else if closed {
        RegionFlavor::Solid { mixed_wire }
    } else {
        RegionFlavor::Sheet { mixed_wire }
    };
    let eligible = !is_wire && !region_shells.is_empty();
    let plan = RegionPlan {
        flavor,
        complete,
        stated,
        face_count,
        eligible,
    };
    (plan, touches, need_surface_set_check)
}

fn mark_dense_owner(owners: &mut [u32], idx: u32, reg_idx: u32, self_contained: &mut [bool]) {
    let slot = &mut owners[usize_from_u32(idx)];
    let prev = *slot;
    if prev == u32::MAX - 1 {
        *slot = reg_idx;
    } else if prev != reg_idx {
        if prev != u32::MAX {
            self_contained[usize_from_u32(prev)] = false;
        }
        self_contained[usize_from_u32(reg_idx)] = false;
        *slot = u32::MAX;
    }
}

fn classify_regions<'a>(builder: &Builder<'a>, regions: &[RegionItem<'a>]) -> Vec<RegionPlan<'a>> {
    let tables = &builder.tables;
    let workers = cadmpeg_core::parallelism();
    let entries: Vec<(RegionPlan<'a>, RegionTouches<'a>, bool)> =
        if workers > 1 && regions.len() >= 16 {
            let chunk_size = regions.len().div_ceil(workers).max(4);
            let chunks: Vec<_> = regions.chunks(chunk_size).collect();
            if chunks.len() > 1 {
                type ClassifySlot<'c> =
                    std::sync::Mutex<Option<Vec<(RegionPlan<'c>, RegionTouches<'c>, bool)>>>;
                let next = std::sync::atomic::AtomicUsize::new(0);
                let results: Vec<ClassifySlot<'a>> = (0..chunks.len())
                    .map(|_| std::sync::Mutex::new(None))
                    .collect();
                let run = || loop {
                    let ci = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(chunk) = chunks.get(ci) else {
                        break;
                    };
                    let out = chunk
                        .iter()
                        .map(|item| classify_single_region(tables, *item))
                        .collect();
                    if let Ok(mut guard) = results[ci].lock() {
                        *guard = Some(out);
                    }
                };
                cadmpeg_core::parallelism::join_pool(chunks.len() - 1, &run, run);
                results
                    .into_iter()
                    .flat_map(|cell| cell.into_inner().ok().flatten().into_iter().flatten())
                    .collect()
            } else {
                regions
                    .iter()
                    .map(|item| classify_single_region(tables, *item))
                    .collect()
            }
        } else {
            regions
                .iter()
                .map(|item| classify_single_region(tables, *item))
                .collect()
        };

    let empty_owner = u32::MAX - 1;
    let mut shell_owners = vec![empty_owner; tables.shells.len()];
    let mut face_owners = vec![empty_owner; tables.faces.len()];
    let mut loop_owners = vec![empty_owner; tables.loops.len()];
    let mut coedge_owners = vec![empty_owner; tables.coedges.len()];
    let mut edge_owners = vec![empty_owner; tables.edges.len()];
    let mut vertex_owners = vec![empty_owner; tables.vertices.len()];
    let mut point_owners = vec![empty_owner; tables.points.len()];
    let mut surface_owners = vec![empty_owner; tables.surfaces.len()];
    let mut curve_owners = vec![empty_owner; tables.curves.len()];
    let mut pcurve_owners = vec![empty_owner; tables.pcurves.len()];
    let mut dangling_owners: FastMap<(u8, &'a str), u32> = FastMap::default();
    let mut self_contained = vec![true; regions.len()];
    let mut plans = Vec::with_capacity(regions.len());

    for (reg_idx, (mut plan, touches, need_surface_set_check)) in entries.into_iter().enumerate() {
        let reg_u32 = u32::try_from(reg_idx).unwrap_or(u32::MAX - 2);
        if need_surface_set_check
            && builder
                .qualifying_surface_set_faces(plan.shells())
                .is_some()
        {
            plan.flavor = RegionFlavor::SurfaceSet;
            plan.eligible = false;
        }
        plans.push(plan);
        for idx in touches.shells {
            mark_dense_owner(&mut shell_owners, idx, reg_u32, &mut self_contained);
        }
        for idx in touches.faces {
            mark_dense_owner(&mut face_owners, idx, reg_u32, &mut self_contained);
        }
        for idx in touches.loops {
            mark_dense_owner(&mut loop_owners, idx, reg_u32, &mut self_contained);
        }
        for idx in touches.coedges {
            mark_dense_owner(&mut coedge_owners, idx, reg_u32, &mut self_contained);
        }
        for idx in touches.edges {
            mark_dense_owner(&mut edge_owners, idx, reg_u32, &mut self_contained);
        }
        for idx in touches.vertices {
            mark_dense_owner(&mut vertex_owners, idx, reg_u32, &mut self_contained);
        }
        for idx in touches.points {
            mark_dense_owner(&mut point_owners, idx, reg_u32, &mut self_contained);
        }
        for idx in touches.surfaces {
            mark_dense_owner(&mut surface_owners, idx, reg_u32, &mut self_contained);
        }
        for idx in touches.curves {
            mark_dense_owner(&mut curve_owners, idx, reg_u32, &mut self_contained);
        }
        for idx in touches.pcurves {
            mark_dense_owner(&mut pcurve_owners, idx, reg_u32, &mut self_contained);
        }
        for key in touches.dangling {
            match dangling_owners.entry(key) {
                Entry::Vacant(e) => {
                    e.insert(reg_u32);
                }
                Entry::Occupied(mut e) => {
                    let prev = *e.get();
                    if prev != reg_u32 {
                        if prev != u32::MAX {
                            self_contained[usize_from_u32(prev)] = false;
                        }
                        self_contained[reg_idx] = false;
                        *e.get_mut() = u32::MAX;
                    }
                }
            }
        }
    }

    for (plan, sc) in plans.iter_mut().zip(self_contained) {
        if !sc {
            plan.eligible = false;
        }
    }
    plans
}

enum ChunkOutcome<'a> {
    NeedsSerial,
    Ready(Box<RegionChunk<'a>>),
}

enum ChunkLoss {
    Direct(StepLossCode, String),
    TopologyRelation {
        identity: String,
        code: StepLossCode,
        message: String,
    },
    RegionRelation {
        region: String,
        identity: String,
        code: StepLossCode,
        message: String,
    },
}

enum ChunkOp {
    PcurveContext,
    Coord {
        key: CoordinateKey,
        hash: u64,
        finite: bool,
        start: usize,
        end: usize,
    },
    Interned {
        tally: &'static str,
        piece_start: usize,
        piece_end: usize,
    },
    Entity {
        tally: &'static str,
        has_non_finite: bool,
        piece_start: usize,
        piece_end: usize,
    },
}

struct ChunkEmitter {
    schema: StepSchema,
    text: String,
    pieces: Vec<ChunkPiece>,
    ops: Vec<ChunkOp>,
    scratch: String,
    key_scratch: String,
    local_coords: FastMap<CoordinateKey, Ref>,
    local_interned: FastMap<String, Ref>,
    local_pcurve_context: Option<Ref>,
    non_finite_ops: Vec<(usize, bool)>,
    discarded_op_ranges: Vec<Range<usize>>,
    span_overflow: bool,
}

impl ChunkEmitter {
    fn new(schema: StepSchema) -> Self {
        Self {
            schema,
            text: String::new(),
            pieces: Vec::new(),
            ops: Vec::new(),
            scratch: String::new(),
            key_scratch: String::new(),
            local_coords: FastMap::with_capacity_and_hasher(256, FastBuildHasher::default()),
            local_interned: FastMap::default(),
            local_pcurve_context: None,
            non_finite_ops: Vec::new(),
            discarded_op_ranges: Vec::new(),
            span_overflow: false,
        }
    }

    fn parse_pieces(&mut self, input: &str) -> (usize, usize) {
        let piece_start = self.pieces.len();
        let bytes = input.as_bytes();
        let mut quoted = false;
        let mut lit_start = 0_usize;
        let mut i = 0_usize;
        let op_count = self.ops.len();
        while i < bytes.len() {
            if bytes[i] == b'\'' {
                quoted = !quoted;
                i += 1;
                continue;
            }
            if bytes[i] == b'#' && !quoted {
                let mut pos = i + 1;
                let mut val = 0_usize;
                let mut overflow = false;
                while pos < bytes.len() && bytes[pos].is_ascii_digit() {
                    let digit = usize::from(bytes[pos] - b'0');
                    match val.checked_mul(10).and_then(|v| v.checked_add(digit)) {
                        Some(next) => val = next,
                        None => overflow = true,
                    }
                    pos += 1;
                }
                if pos > i + 1 && !overflow && val >= 1 && val <= op_count {
                    if i > lit_start {
                        let t_start = checked_span_u32(self.text.len(), &mut self.span_overflow);
                        self.text.push_str(&input[lit_start..i]);
                        let t_end = checked_span_u32(self.text.len(), &mut self.span_overflow);
                        self.pieces.push(ChunkPiece::Lit(t_start, t_end));
                    }
                    let local_ref = checked_span_u32(val - 1, &mut self.span_overflow);
                    self.pieces.push(ChunkPiece::LocalRef(local_ref));
                    i = pos;
                    lit_start = i;
                    continue;
                }
            }
            i += 1;
        }
        if lit_start < bytes.len() {
            let t_start = checked_span_u32(self.text.len(), &mut self.span_overflow);
            self.text.push_str(&input[lit_start..]);
            let t_end = checked_span_u32(self.text.len(), &mut self.span_overflow);
            self.pieces.push(ChunkPiece::Lit(t_start, t_end));
        }
        (piece_start, self.pieces.len())
    }
}

impl StepEmit for ChunkEmitter {
    fn operator_2d_entity(&self) -> &'static str {
        match self.schema {
            StepSchema::Ap203Edition1 => "CARTESIAN_TRANSFORMATION_OPERATOR",
            _ => "CARTESIAN_TRANSFORMATION_OPERATOR_2D",
        }
    }

    fn supports_operator_3d(&self) -> bool {
        !matches!(self.schema, StepSchema::Ap203Edition1)
    }

    fn non_finite_mark(&self) -> NonFiniteMark {
        NonFiniteMark {
            non_finite: self.non_finite_ops.len(),
            line: self.ops.len(),
        }
    }

    fn take_non_finite_since(&mut self, mark: NonFiniteMark) -> bool {
        let mut fresh = false;
        for (_, answered) in self.non_finite_ops.iter_mut().skip(mark.non_finite) {
            fresh |= !*answered;
            *answered = true;
        }
        if fresh {
            self.discarded_op_ranges.push(mark.line..self.ops.len());
        }
        fresh
    }

    fn emit_with(&mut self, tally: &'static str, body: impl FnOnce(&mut String)) -> Ref {
        let mut buf = std::mem::take(&mut self.scratch);
        buf.clear();
        body(&mut buf);
        let has_non_finite = buf.as_bytes().contains(&0);
        let (piece_start, piece_end) = self.parse_pieces(&buf);
        self.scratch = buf;
        let op_idx = self.ops.len();
        self.ops.push(ChunkOp::Entity {
            tally,
            has_non_finite,
            piece_start,
            piece_end,
        });
        if has_non_finite {
            self.non_finite_ops.push((op_idx, false));
        }
        Ref(cadmpeg_core::decode::u64_from_index(op_idx) + 1)
    }

    fn coordinates(&mut self, direction: bool, values: &[f64]) -> Ref {
        let tally = if direction {
            "DIRECTION"
        } else {
            "CARTESIAN_POINT"
        };
        let key = CoordinateKey {
            direction,
            bits: std::array::from_fn(|i| values.get(i).copied().unwrap_or(f64::NAN).to_bits()),
        };
        let finite = values.iter().all(|v| v.is_finite());
        if finite {
            if let Some(&r) = self.local_coords.get(&key) {
                return r;
            }
        }
        let start = self.text.len();
        self.text.push_str(tally);
        self.text.push_str("('',(");
        for (i, &value) in values.iter().enumerate() {
            if i > 0 {
                self.text.push(',');
            }
            Emitter::push_real(&mut self.text, value);
        }
        self.text.push_str("))");
        let end = self.text.len();
        let op_idx = self.ops.len();
        let hash = FastBuildHasher::default().hash_one(key);
        self.ops.push(ChunkOp::Coord {
            key,
            hash,
            finite,
            start,
            end,
        });
        let r = Ref(cadmpeg_core::decode::u64_from_index(op_idx) + 1);
        if finite {
            self.local_coords.insert(key, r);
        } else {
            self.non_finite_ops.push((op_idx, false));
        }
        r
    }

    fn emit_interned(&mut self, type_: &'static str, params: &str) -> Ref {
        if params.as_bytes().contains(&0) {
            return self.emit_with(type_, |out| {
                out.push_str(type_);
                out.push('(');
                out.push_str(params);
                out.push(')');
            });
        }
        self.key_scratch.clear();
        self.key_scratch.push_str(type_);
        self.key_scratch.push('|');
        self.key_scratch.push_str(params);
        if let Some(&r) = self.local_interned.get(&self.key_scratch) {
            return r;
        }
        let (piece_start, piece_end) = self.parse_pieces(params);
        let op_idx = self.ops.len();
        self.ops.push(ChunkOp::Interned {
            tally: type_,
            piece_start,
            piece_end,
        });
        let r = Ref(cadmpeg_core::decode::u64_from_index(op_idx) + 1);
        self.local_interned.insert(self.key_scratch.clone(), r);
        r
    }

    fn pcurve_context(&mut self) -> Ref {
        if let Some(r) = self.local_pcurve_context {
            return r;
        }
        let op_idx = self.ops.len();
        self.ops.push(ChunkOp::PcurveContext);
        let r = Ref(cadmpeg_core::decode::u64_from_index(op_idx) + 1);
        self.local_pcurve_context = Some(r);
        r
    }
}

struct RegionChunk<'a> {
    emitter: ChunkEmitter,
    surface_refs: FastMap<&'a str, WrittenSurface>,
    curve_refs: FastMap<&'a str, Ref>,
    edge_refs: FastMap<&'a str, Vec<Ref>>,
    edge_occurrence_refs: FastMap<(&'a str, usize), Vec<Ref>>,
    edge_midpoints: FastMap<&'a str, Ref>,
    vertex_refs: FastMap<&'a str, Ref>,
    point_refs: FastMap<&'a str, Ref>,
    face_step_refs: FastMap<&'a str, Ref>,
    written_analytic_surfaces: Vec<WrittenAnalyticSurface<'a>>,
    written_procedural_surfaces: BTreeSet<&'a str>,
    written_procedural_curves: BTreeSet<&'a str>,
    fitted_helix_surfaces: BTreeSet<&'a str>,
    fitted_helix_curves: BTreeSet<&'a str>,
    sampled_surfaces: BTreeSet<&'a str>,
    sampled_curves: BTreeSet<&'a str>,
    non_finite_carriers: BTreeSet<&'a str>,
    non_finite_constructions: BTreeSet<&'a str>,
    curveless_edges: BTreeSet<&'a str>,
    point_loop_curves: BTreeSet<&'a str>,
    point_loop_points: BTreeSet<&'a str>,
    unknown_surface_faces: BTreeSet<&'a str>,
    unsplit_open_edges: BTreeSet<&'a str>,
    fitted_surface_pcurves: BTreeSet<&'a str>,
    elliptical_cone_net_surfaces: BTreeSet<&'a str>,
    elliptical_cone_net_pcurves: BTreeSet<&'a str>,
    unwritten_pcurve_carriers: BTreeSet<&'a str>,
    losses: Vec<ChunkLoss>,
    edge_split_error: Option<CodecError>,
    surface_error: Option<CodecError>,
    consumed_approximations: Vec<(AheadKind, &'a str)>,
    outer: Option<(Ref, bool)>,
    voids: Vec<Option<(Ref, bool)>>,
}

struct RegionChunkRunner<'t, 'a, 'c> {
    tables: &'t ModelTables<'a>,
    approximations: ApproximatorView<'t, 'a>,
    helix_surfaces: &'t Helices<'a, HelixSurfaceConstruction, NurbsSurface>,
    helix_curves: &'t Helices<'a, HelixCurveConstruction, NurbsCurve>,
    context: &'c DecodeContext<'c>,
    chunk: RegionChunk<'a>,
    active_surfaces: BTreeSet<&'a str>,
    active_curves: BTreeSet<&'a str>,
    local_exact_intersections: FastMap<&'a str, Option<SolvedCurveGeometry>>,
    local_sampled_curves: FastMap<&'a str, Option<SolvedCurveGeometry>>,
    local_surface_consumed: super::FastSet<&'a str>,
    local_failed_surfaces: super::FastSet<&'a str>,
    depth: usize,
    local_topology_relation_losses: BTreeSet<String>,
    needs_serial: bool,
}

impl<'t, 'a, 'c> RegionChunkRunner<'t, 'a, 'c> {
    fn new(
        tables: &'t ModelTables<'a>,
        approximations: ApproximatorView<'t, 'a>,
        helix_surfaces: &'t Helices<'a, HelixSurfaceConstruction, NurbsSurface>,
        helix_curves: &'t Helices<'a, HelixCurveConstruction, NurbsCurve>,
        context: &'c DecodeContext<'c>,
    ) -> Self {
        Self {
            tables,
            approximations,
            helix_surfaces,
            helix_curves,
            context,
            chunk: RegionChunk {
                emitter: ChunkEmitter::new(tables.schema),
                surface_refs: FastMap::default(),
                curve_refs: FastMap::default(),
                edge_refs: FastMap::default(),
                edge_occurrence_refs: FastMap::default(),
                edge_midpoints: FastMap::default(),
                vertex_refs: FastMap::default(),
                point_refs: FastMap::default(),
                face_step_refs: FastMap::default(),
                written_analytic_surfaces: Vec::new(),
                written_procedural_surfaces: BTreeSet::new(),
                written_procedural_curves: BTreeSet::new(),
                fitted_helix_surfaces: BTreeSet::new(),
                fitted_helix_curves: BTreeSet::new(),
                sampled_surfaces: BTreeSet::new(),
                sampled_curves: BTreeSet::new(),
                non_finite_carriers: BTreeSet::new(),
                non_finite_constructions: BTreeSet::new(),
                curveless_edges: BTreeSet::new(),
                point_loop_curves: BTreeSet::new(),
                point_loop_points: BTreeSet::new(),
                unknown_surface_faces: BTreeSet::new(),
                unsplit_open_edges: BTreeSet::new(),
                fitted_surface_pcurves: BTreeSet::new(),
                elliptical_cone_net_surfaces: BTreeSet::new(),
                elliptical_cone_net_pcurves: BTreeSet::new(),
                unwritten_pcurve_carriers: BTreeSet::new(),
                losses: Vec::new(),
                edge_split_error: None,
                surface_error: None,
                consumed_approximations: Vec::new(),
                outer: None,
                voids: Vec::new(),
            },
            active_surfaces: BTreeSet::new(),
            active_curves: BTreeSet::new(),
            local_exact_intersections: FastMap::default(),
            local_sampled_curves: FastMap::default(),
            local_surface_consumed: super::FastSet::default(),
            local_failed_surfaces: super::FastSet::default(),
            depth: 0,
            local_topology_relation_losses: BTreeSet::new(),
            needs_serial: false,
        }
    }

    fn emit_shell(&mut self, shell_id: &str, closed: bool, reversed: bool) -> Option<(Ref, bool)> {
        let shell = self.tables.shells.get(shell_id).copied()?;
        let face_ids: Vec<&'a str> = self
            .tables
            .children
            .stated_shell_faces(&shell.id)
            .iter()
            .map(|f| f.id.as_str())
            .filter(|face| !self.tables.is_zero_area_face(face))
            .collect();
        let mut face_refs = Vec::with_capacity(face_ids.len());
        let prior_losses = self.local_topology_relation_losses.len();
        for &fid in &face_ids {
            let emitted = face_emit::emit_face_with(self, fid, reversed);
            if self.needs_serial {
                return None;
            }
            if let Some(r) = emitted {
                face_refs.push(r);
            } else if !self
                .tables
                .faces
                .get(fid)
                .is_some_and(|face| face.loops.is_partial())
            {
                let code = match self.tables.faces.get(fid).map(|face| &face.loops) {
                    Some(cadmpeg_ir::topology::FaceLoops::Classified { .. }) => {
                        StepLossCode::ShellOmittedOuterFace
                    }
                    _ => StepLossCode::ShellOmittedUnclassifiedFace,
                };
                self.topology_relation_loss(
                    format!("shell:{shell_id}:face:{fid}"),
                    code,
                    format!(
                        "shell {shell_id} omitted face {fid} because the face has no writable topology"
                    ),
                );
            }
        }
        if face_refs.is_empty() {
            return None;
        }
        let closed = closed
            && face_refs.len() == face_ids.len()
            && self.local_topology_relation_losses.len() == prior_losses
            && self.tables.shell_is_closed(shell);
        Some((
            self.chunk.emitter.emit_entity(
                if closed { "CLOSED_SHELL" } else { "OPEN_SHELL" },
                |out| {
                    out.push_str("'',");
                    crate::writer::push_refs(out, &face_refs);
                },
            ),
            closed,
        ))
    }
}

impl<'a> EmitStore<'a> for RegionChunkRunner<'_, 'a, '_> {
    type Emitter = ChunkEmitter;

    fn emitter(&mut self) -> &mut Self::Emitter {
        &mut self.chunk.emitter
    }

    fn tables(&self) -> &ModelTables<'a> {
        self.tables
    }

    fn context(&self) -> &DecodeContext<'_> {
        self.context
    }

    fn get_surface(&mut self, id: &'a str) -> Option<WrittenSurface> {
        self.chunk.surface_refs.get(id).copied()
    }

    fn insert_surface(&mut self, id: &'a str, written: WrittenSurface) {
        self.chunk.surface_refs.insert(id, written);
    }

    fn surface_chart(&self, surface_id: &str) -> Option<geometry::WrittenChart> {
        self.chunk
            .surface_refs
            .get(surface_id)
            .and_then(|surface| surface.chart)
    }

    fn surface_normal_reversed(&self, surface_id: &str) -> bool {
        self.chunk
            .surface_refs
            .get(surface_id)
            .is_some_and(|surface| surface.reversed_normal)
    }

    fn surface_is_fitted_helix(&self, surface_id: &str) -> bool {
        self.tables
            .procedural_surfaces
            .get(surface_id)
            .is_some_and(|procedural| {
                self.chunk
                    .fitted_helix_surfaces
                    .contains(procedural.id.as_str())
            })
    }

    fn surface_is_elliptical_cone_net(&self, surface_id: &str) -> bool {
        self.chunk.elliptical_cone_net_surfaces.contains(surface_id)
    }

    fn get_curve(&mut self, id: &'a str) -> Option<Ref> {
        self.chunk.curve_refs.get(id).copied()
    }

    fn insert_curve(&mut self, id: &'a str, r: Ref) {
        self.chunk.curve_refs.insert(id, r);
    }

    fn get_edge(&mut self, id: &'a str) -> Option<Vec<Ref>> {
        self.chunk.edge_refs.get(id).cloned()
    }

    fn insert_edge(&mut self, id: &'a str, refs: Vec<Ref>) {
        self.chunk.edge_refs.insert(id, refs);
    }

    fn get_edge_occ(&mut self, id: &'a str, occ: usize) -> Option<Vec<Ref>> {
        self.chunk.edge_occurrence_refs.get(&(id, occ)).cloned()
    }

    fn insert_edge_occ(&mut self, id: &'a str, occ: usize, refs: Vec<Ref>) {
        self.chunk.edge_occurrence_refs.insert((id, occ), refs);
    }

    fn get_edge_midpoint(&mut self, id: &'a str) -> Option<Ref> {
        self.chunk.edge_midpoints.get(id).copied()
    }

    fn insert_edge_midpoint(&mut self, id: &'a str, r: Ref) {
        self.chunk.edge_midpoints.insert(id, r);
    }

    fn get_vertex(&mut self, id: &'a str) -> Option<Ref> {
        self.chunk.vertex_refs.get(id).copied()
    }

    fn insert_vertex(&mut self, id: &'a str, r: Ref) {
        self.chunk.vertex_refs.insert(id, r);
    }

    fn insert_point(&mut self, id: &'a str, r: Ref) {
        self.chunk.point_refs.insert(id, r);
    }

    fn insert_face(&mut self, id: &'a str, r: Ref) {
        self.chunk.face_step_refs.insert(id, r);
    }

    fn depth(&self) -> usize {
        self.depth
    }

    fn set_depth(&mut self, depth: usize) {
        self.depth = depth;
    }

    fn insert_active_surface(&mut self, id: &'a str) -> bool {
        self.active_surfaces.insert(id)
    }

    fn remove_active_surface(&mut self, id: &str) {
        self.active_surfaces.remove(id);
    }

    fn insert_active_curve(&mut self, id: &'a str) -> bool {
        self.active_curves.insert(id)
    }

    fn remove_active_curve(&mut self, id: &str) {
        self.active_curves.remove(id);
    }

    fn resolve_unsolved_helix_surface(
        &mut self,
        id: &'a str,
        _helix: &'a HelixSurfaceConstruction,
    ) -> Option<NurbsSurface> {
        if let Some(Ok(fitted)) = self.helix_surfaces.peek(id) {
            return Some(fitted.clone());
        }
        self.needs_serial = true;
        None
    }

    fn resolve_approx_surface(
        &mut self,
        surface_id: &'a str,
    ) -> Option<(&'a str, SolvedSurfaceGeometry)> {
        let procedural = self.tables.procedural_surfaces.get(surface_id)?.id.as_str();
        if self.local_failed_surfaces.contains(surface_id) {
            return None;
        }
        if self.local_surface_consumed.contains(surface_id) {
            self.needs_serial = true;
            return None;
        }
        match self.approximations.peek_surface(surface_id) {
            SurfacePeek::Failed => {
                self.local_failed_surfaces.insert(surface_id);
                None
            }
            SurfacePeek::Ahead(fitted) => {
                self.local_surface_consumed.insert(surface_id);
                self.chunk
                    .consumed_approximations
                    .push((AheadKind::Surface, surface_id));
                match fitted {
                    Some(nurbs) => Some((procedural, SolvedSurfaceGeometry::Nurbs(nurbs.clone()))),
                    None => {
                        self.local_failed_surfaces.insert(surface_id);
                        None
                    }
                }
            }
            SurfacePeek::Miss => {
                self.needs_serial = true;
                None
            }
        }
    }

    fn resolve_unsolved_helix_curve(
        &mut self,
        id: &'a str,
        _helix: &'a HelixCurveConstruction,
    ) -> Option<NurbsCurve> {
        if let Some(Ok(fitted)) = self.helix_curves.peek(id) {
            return Some(fitted.clone());
        }
        self.needs_serial = true;
        None
    }

    fn resolve_curve_fallback(
        &mut self,
        curve_id: &'a str,
        geometry: &'a CurveGeometry,
    ) -> Option<(SolvedCurveGeometry, Option<&'a str>)> {
        let exact = if let Some(cached) = self.local_exact_intersections.get(curve_id) {
            cached.clone()
        } else {
            match self.approximations.peek_exact_intersection(curve_id) {
                ExactCurvePeek::Cached(opt) => {
                    let cloned = opt.cloned();
                    self.local_exact_intersections
                        .insert(curve_id, cloned.clone());
                    cloned
                }
                ExactCurvePeek::Ahead(opt) => {
                    let cloned = opt.cloned();
                    self.local_exact_intersections
                        .insert(curve_id, cloned.clone());
                    self.chunk
                        .consumed_approximations
                        .push((AheadKind::ExactIntersection, curve_id));
                    cloned
                }
                ExactCurvePeek::NotApplicable => {
                    self.local_exact_intersections.insert(curve_id, None);
                    None
                }
                ExactCurvePeek::Miss => {
                    self.needs_serial = true;
                    return None;
                }
            }
        };
        if let Some(exact) = exact {
            let procedural = self.tables.procedural_curves.get(curve_id)?.id.as_str();
            return Some((exact, Some(procedural)));
        }
        if let Some(chart) = self.approximations.chart_on_edge_vertices_ro(curve_id) {
            return Some((chart, None));
        }
        if geometry::curve_is_supported(geometry) {
            return geometry.solved().cloned().map(|g| (g, None));
        }
        let procedural = self.tables.procedural_curves.get(curve_id)?.id.as_str();
        let sampled = if let Some(cached) = self.local_sampled_curves.get(curve_id) {
            cached.clone()
        } else {
            match self.approximations.peek_sampled_curve(curve_id) {
                SampledCurvePeek::Cached(opt) => {
                    let cloned = opt.cloned();
                    self.local_sampled_curves.insert(curve_id, cloned.clone());
                    cloned
                }
                SampledCurvePeek::Ahead(opt) => {
                    let cloned = opt.cloned();
                    self.local_sampled_curves.insert(curve_id, cloned.clone());
                    self.chunk
                        .consumed_approximations
                        .push((AheadKind::SampledCurve, curve_id));
                    cloned
                }
                SampledCurvePeek::Miss => {
                    self.needs_serial = true;
                    return None;
                }
            }
        };
        sampled.map(|curve| (curve, Some(procedural)))
    }

    fn push_analytic_surface(&mut self, surface: WrittenAnalyticSurface<'a>) {
        self.chunk.written_analytic_surfaces.push(surface);
    }

    fn record_written_procedural_surface(&mut self, id: &'a str) {
        self.chunk.written_procedural_surfaces.insert(id);
    }

    fn record_written_procedural_curve(&mut self, id: &'a str) {
        self.chunk.written_procedural_curves.insert(id);
    }

    fn record_fitted_helix_surface(&mut self, id: &'a str) {
        self.chunk.fitted_helix_surfaces.insert(id);
    }

    fn record_fitted_helix_curve(&mut self, id: &'a str) {
        self.chunk.fitted_helix_curves.insert(id);
    }

    fn record_sampled_surface(&mut self, id: &'a str) {
        self.chunk.sampled_surfaces.insert(id);
    }

    fn record_sampled_curve(&mut self, id: &'a str) {
        self.chunk.sampled_curves.insert(id);
    }

    fn record_non_finite_carrier(&mut self, id: &'a str) {
        self.chunk.non_finite_carriers.insert(id);
    }

    fn record_non_finite_construction(&mut self, id: &'a str) {
        self.chunk.non_finite_constructions.insert(id);
    }

    fn record_curveless_edge(&mut self, id: &'a str) {
        self.chunk.curveless_edges.insert(id);
    }

    fn record_point_loop_curve(&mut self, id: &'a str) {
        self.chunk.point_loop_curves.insert(id);
    }

    fn record_point_loop_point(&mut self, id: &'a str) {
        self.chunk.point_loop_points.insert(id);
    }

    fn record_unknown_surface_face(&mut self, id: &'a str) {
        self.chunk.unknown_surface_faces.insert(id);
    }

    fn record_unsplit_open_edge(&mut self, id: &'a str) {
        self.chunk.unsplit_open_edges.insert(id);
    }

    fn record_fitted_surface_pcurve(&mut self, id: &'a str) {
        self.chunk.fitted_surface_pcurves.insert(id);
    }

    fn record_elliptical_cone_net_surface(&mut self, id: &'a str) {
        self.chunk.elliptical_cone_net_surfaces.insert(id);
    }

    fn record_elliptical_cone_net_pcurve(&mut self, id: &'a str) {
        self.chunk.elliptical_cone_net_pcurves.insert(id);
    }

    fn record_unwritten_pcurve_carrier(&mut self, id: &'a str) {
        self.chunk.unwritten_pcurve_carriers.insert(id);
    }

    fn record_edge_split_error(&mut self, error: CodecError) {
        self.chunk.edge_split_error.get_or_insert(error);
    }

    fn record_surface_error(&mut self, error: CodecError) {
        self.chunk.surface_error.get_or_insert(error);
    }

    fn topology_relation_loss(&mut self, identity: String, code: StepLossCode, message: String) {
        if self.local_topology_relation_losses.insert(identity.clone()) {
            self.chunk.losses.push(ChunkLoss::TopologyRelation {
                identity,
                code,
                message,
            });
        }
    }

    fn loss(&mut self, code: StepLossCode, message: String) {
        self.chunk.losses.push(ChunkLoss::Direct(code, message));
    }
}

impl RegionChunkRunner<'_, '_, '_> {
    fn region_relation_loss(
        &mut self,
        region: &str,
        identity: String,
        code: StepLossCode,
        message: String,
    ) {
        if self.local_topology_relation_losses.insert(identity.clone()) {
            self.chunk.losses.push(ChunkLoss::RegionRelation {
                region: region.to_owned(),
                identity,
                code,
                message,
            });
        }
    }
}

struct ChunkSources<'t, 'a> {
    tables: &'t ModelTables<'a>,
    approximations: ApproximatorView<'t, 'a>,
    helix_surfaces: &'t Helices<'a, HelixSurfaceConstruction, NurbsSurface>,
    helix_curves: &'t Helices<'a, HelixCurveConstruction, NurbsCurve>,
}

fn emit_brep_region_chunk<'a>(
    sources: &ChunkSources<'_, 'a>,
    context: &DecodeContext<'_>,
    region_id: &str,
    region_shells: &[ShellId],
    closed: bool,
) -> ChunkOutcome<'a> {
    let mut runner = RegionChunkRunner::new(
        sources.tables,
        sources.approximations,
        sources.helix_surfaces,
        sources.helix_curves,
        context,
    );
    let Some((outer_id, void_ids)) = region_shells.split_first() else {
        return ChunkOutcome::NeedsSerial;
    };
    runner.chunk.outer = runner.emit_shell(outer_id.as_str(), closed, false);
    if runner.needs_serial {
        return ChunkOutcome::NeedsSerial;
    }
    if runner.chunk.outer.is_none() && !runner.tables.is_zero_area_shell(outer_id.as_str()) {
        runner.region_relation_loss(
            region_id,
            format!("region:{region_id}:outer-shell:{outer_id}"),
            StepLossCode::RegionNoWritableOuterShell,
            format!("region {region_id} has no writable outer shell"),
        );
    }
    let void_reversed = closed;
    runner.chunk.voids.reserve(void_ids.len());
    for sid in void_ids {
        let void = runner.emit_shell(sid.as_str(), closed, void_reversed);
        if runner.needs_serial {
            return ChunkOutcome::NeedsSerial;
        }
        if void.is_none() && !runner.tables.is_zero_area_shell(sid.as_str()) {
            runner.region_relation_loss(
                region_id,
                format!("region:{region_id}:void-shell:{sid}"),
                StepLossCode::RegionOmittedVoidShell,
                format!(
                    "region {region_id} omitted void shell {sid} because it has no writable faces"
                ),
            );
        }
        runner.chunk.voids.push(void);
    }
    if runner.chunk.edge_split_error.is_some()
        || runner.chunk.surface_error.is_some()
        || context.resource_refusal().is_some()
    {
        return ChunkOutcome::NeedsSerial;
    }
    ChunkOutcome::Ready(Box::new(runner.chunk))
}

struct NonManifoldSplit<'a> {
    coedge_occurrences: Vec<(&'a str, usize)>,
    edge_pcurves: Vec<((&'a str, usize), Vec<super::PcurveUse<'a>>)>,
    split_edges: Vec<&'a str>,
}

fn collect_non_manifold_splits<'a>(
    tables: &ModelTables<'a>,
    shells: &[ShellId],
) -> NonManifoldSplit<'a> {
    let mut uses = FastMap::<&'a str, Vec<&'a cadmpeg_ir::topology::Coedge>>::default();
    for shell in shells {
        let Some(shell) = tables.shells.get(shell.as_str()).copied() else {
            continue;
        };
        for face in tables.children.stated_shell_faces(&shell.id) {
            if tables.is_zero_area_face(face.id.as_str()) {
                continue;
            }
            for loop_id in face.loops.stated() {
                let Some(lp) = tables.loops.get(loop_id.as_str()).copied() else {
                    continue;
                };
                for coedge in lp.coedges() {
                    if let Some(coedge) = tables.coedges.get(coedge.as_str()).copied() {
                        uses.entry(coedge.edge.as_str()).or_default().push(coedge);
                    }
                }
            }
        }
    }
    let mut split = NonManifoldSplit {
        coedge_occurrences: Vec::new(),
        edge_pcurves: Vec::new(),
        split_edges: Vec::new(),
    };
    for (edge, coedges) in uses {
        if coedges.len() <= 2 {
            continue;
        }
        let Some(pairs) = super::non_manifold::use_pairs(&coedges) else {
            continue;
        };
        for (occurrence, pair) in pairs.into_iter().enumerate() {
            let mut pcurves = Vec::new();
            for coedge in pair {
                split
                    .coedge_occurrences
                    .push((coedge.id.as_str(), occurrence));
                if let Some((surface, face)) = tables.coedge_faces.get(coedge.id.as_str()) {
                    pcurves.extend(
                        coedge
                            .pcurves
                            .iter()
                            .enumerate()
                            .map(|(use_index, pcurve)| super::PcurveUse {
                                use_: pcurve,
                                use_index,
                                coedge: coedge.id.as_str(),
                                surface,
                                face,
                            }),
                    );
                }
            }
            split.edge_pcurves.push(((edge, occurrence), pcurves));
        }
        split.split_edges.push(edge);
    }
    split
}

fn apply_non_manifold_split<'a>(tables: &mut ModelTables<'a>, split: NonManifoldSplit<'a>) {
    for (coedge_id, occurrence) in split.coedge_occurrences {
        tables.coedge_edge_occurrences.insert(coedge_id, occurrence);
    }
    for (key, pcurves) in split.edge_pcurves {
        tables.edge_occurrence_pcurves.insert(key, pcurves);
    }
    for edge in split.split_edges {
        tables.split_edges.insert(edge);
    }
}

pub(super) fn split_non_manifold_edges_into(tables: &mut ModelTables<'_>, shells: &[ShellId]) {
    let split = collect_non_manifold_splits(tables, shells);
    apply_non_manifold_split(tables, split);
}
