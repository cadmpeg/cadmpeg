// SPDX-License-Identifier: Apache-2.0
//! 3D solid, mesh, NURBS, polygon, and locus decoding for `Vectorworks` `.vwx`.
//!
//! Decodes embedded `Parasolid` section-19 bodies through the shared
//! `cadmpeg_parasolid` driver, scales them from `10 m` transmit units to
//! millimetres, and decodes native primitives (`95`/`85`), meshes (`40`/`41`),
//! NURBS surfaces (`113` with `111` trim curves), standalone NURBS curves
//! (`111`), 3D polygons (`25`), and 3D loci (`9`).
//!
//! Every emitted item carries a deterministic source identity derived from the
//! owning record's UUID (`u<hex>`), falling back to `r<ref_num>` or
//! `o<record_index>`, and is indexed in [`SolidsOutcome::emitted`] so downstream
//! structure decoding can attach names, colors, classes, layers, and symbol
//! instances without re-parsing geometry.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

pub(crate) mod parasolid;
pub(crate) mod primitives;
pub(crate) mod profile_brep;
#[cfg(test)]
mod tests;

use std::collections::BTreeSet;

use cadmpeg_core::decode::{DecodeContext, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::ids::TessellationId;
use cadmpeg_ir::native::unknown::UnknownRecord;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::unknown::part::GivenUpPart;
use cadmpeg_ir::SourceFidelity;
use memchr::memmem;

use crate::curves::{self, Shape2d};
use crate::loss::VwxLossCode;
use crate::records::{kind, Record, RecordTree};

/// Pitch magnitude below which a sweep (`34`) is treated as a pure revolution.
const ZERO_PITCH_TOL: f64 = 1.0e-9;

/// Helper group tags skipped during 3D geometry extraction.
pub(crate) const SKIP_GROUP_TAGS: &[[u8; 4]] = &[
    *b"gchw", // wall-hole cutter helper
    *b"ggcw", // wall-cut helper
    *b"cotq", // wall component/opening helper cache
    *b"porc", // viewport crop helper
    *b"onna", // viewport annotation helper
    *b"mnna", // viewport annotation helper
    *b"hcac", // viewport cache helper
];

/// Emitted IR identifier produced for one source 3D object record.
#[derive(Debug, Clone)]
pub(crate) enum EmittedGeometry {
    Body(BodyId),
    Tessellation(TessellationId),
}

/// Source-to-IR link for one emitted 3D solid, sheet, wire, or mesh.
#[derive(Debug, Clone)]
pub(crate) struct EmittedSolid {
    pub(crate) record_index: u32,
    pub(crate) owner_layer_record: Option<u32>,
    pub(crate) owner_symdef_record: Option<u32>,
    pub(crate) geometry: EmittedGeometry,
}

/// Summary returned by [`decode_solids`] for downstream slices.
#[derive(Debug, Default)]
pub(crate) struct SolidsOutcome {
    pub(crate) emitted: Vec<EmittedSolid>,
    pub(crate) emitted_body_count: u64,
    pub(crate) emitted_mesh_count: u64,
    pub(crate) undecoded_parasolid_streams: u64,
    pub(crate) has_geometry: bool,
}

/// Version-dependent offsets shared across 3D object records.
#[derive(Debug, Clone, Copy)]
struct BodyVersionLayout {
    header_len: usize,
    ab: usize,
    tbl_114: usize,
    pio86_mat: usize,
    is_v195_or_199: bool,
}

impl BodyVersionLayout {
    const fn for_format_version(format_version: u32) -> Option<Self> {
        match format_version {
            195 | 199 => Some(Self {
                header_len: 0x48,
                ab: 0x80,
                tbl_114: 0x4e,
                pio86_mat: 0xe4,
                is_v195_or_199: true,
            }),
            203 => Some(Self {
                header_len: 0x50,
                ab: 0x88,
                tbl_114: 0x56,
                pio86_mat: 0xec,
                is_v195_or_199: false,
            }),
            210..=232 => Some(Self {
                header_len: 0x50,
                ab: 0x8c,
                tbl_114: 0x60,
                pio86_mat: 0xf0,
                is_v195_or_199: false,
            }),
            _ => None,
        }
    }
}

#[derive(Debug, Default)]
struct MissingCounts {
    extrude_24: u64,
    sweep_34: u64,
    multiple_extrude_38: u64,
    csg_84: u64,
    multi_extrude_local_38: u64,
    wall_direct_114: u64,
    slab_direct_114: u64,
    pio_nonid_direct_114: u64,
    sweep_multi_114: u64,
    prim_95_mesh_fallback: u64,
    matrix_unreadable: u64,
    scan_capped: bool,
}

struct SolidsWalker<'a, 'ctx> {
    ctx: &'a DecodeContext<'ctx>,
    tree: &'a RecordTree<'a>,
    skip_layers: &'a BTreeSet<u32>,
    layout: BodyVersionLayout,
    format_version: u32,
    work: &'a WorkBudget,
    ir: &'a mut CadIr,
    source_fidelity: &'a mut SourceFidelity,
    unknowns: Vec<UnknownRecord>,
    given_up: Vec<GivenUpPart>,
    losses: &'a mut Vec<LossNote>,
    emitted: Vec<EmittedSolid>,
    emitted_body_count: u64,
    emitted_mesh_count: u64,
    undecoded_parasolid_streams: u64,
    missing: MissingCounts,
}

/// Inputs to [`decode_solids`].
pub(crate) struct SolidsInputs<'a, 'ctx> {
    pub(crate) ctx: &'a DecodeContext<'ctx>,
    pub(crate) tree: &'a RecordTree<'a>,
    pub(crate) skip_layers: &'a BTreeSet<u32>,
    pub(crate) format_version: u32,
    pub(crate) work: &'a WorkBudget,
}

/// Decodes all 3D geometry records from `tree` into `ir` under `work`.
pub(crate) fn decode_solids(
    inputs: &SolidsInputs<'_, '_>,
    ir: &mut CadIr,
    source_fidelity: &mut SourceFidelity,
    losses: &mut Vec<LossNote>,
) -> Result<SolidsOutcome, CodecError> {
    let ctx = inputs.ctx;
    let tree = inputs.tree;
    let skip_layers = inputs.skip_layers;
    let format_version = inputs.format_version;
    let work = inputs.work;
    let Some(layout) = BodyVersionLayout::for_format_version(format_version) else {
        let count_3d = tree
            .iter()
            .filter(|rec| {
                matches!(
                    rec.rec_type(),
                    kind::BODY
                        | kind::CSG_SOLID
                        | kind::EXTRUDE
                        | kind::SWEEP
                        | kind::MULTIPLE_EXTRUDE
                        | kind::SOLID
                        | kind::POLY_MESH
                        | kind::MESH
                        | kind::POLYGON_3D
                        | kind::LOCUS_3D
                        | kind::NURBS_SURFACE
                        | kind::NURBS_CURVE
                )
            })
            .count();
        if count_3d > 0 {
            losses.push(VwxLossCode::LayoutUnsupported.note(format!(
                "3D solid and geometry record offsets for format version {format_version} are not verified ({count_3d} record(s) skipped)"
            )));
        }
        return Ok(SolidsOutcome::default());
    };

    let mut walker = SolidsWalker {
        ctx,
        tree,
        skip_layers,
        layout,
        format_version,
        work,
        ir,
        source_fidelity,
        unknowns: Vec::new(),
        given_up: Vec::new(),
        losses,
        emitted: Vec::new(),
        emitted_body_count: 0,
        emitted_mesh_count: 0,
        undecoded_parasolid_streams: 0,
        missing: MissingCounts::default(),
    };

    for root_idx in tree.roots() {
        walker.walk_node(root_idx, None, None, None)?;
    }

    if !walker.unknowns.is_empty() {
        let unknowns = std::mem::take(&mut walker.unknowns);
        walker
            .source_fidelity
            .attach_native_unknown_records(walker.ir, "vwx", unknowns, ctx)?;
    }
    if !walker.given_up.is_empty() {
        let given_up = std::mem::take(&mut walker.given_up);
        GivenUpPart::commit_all(
            given_up,
            ctx,
            walker.ir,
            walker.source_fidelity,
            walker.losses,
        )?;
    }

    walker.push_summary_losses();

    let has_geometry =
        walker.ir.has_transferred_geometry() || !walker.ir.geometry.bodies.is_empty();

    Ok(SolidsOutcome {
        emitted: walker.emitted,
        emitted_body_count: walker.emitted_body_count,
        emitted_mesh_count: walker.emitted_mesh_count,
        undecoded_parasolid_streams: walker.undecoded_parasolid_streams,
        has_geometry,
    })
}

fn inc_u64(counter: &mut u64, label: &'static str) -> Result<(), CodecError> {
    *counter = counter
        .checked_add(1)
        .ok_or_else(|| CodecError::Malformed(format!("{label} counter overflow")))?;
    Ok(())
}

impl SolidsWalker<'_, '_> {
    fn walk_node(
        &mut self,
        idx: u32,
        parent_transform: Option<Transform>,
        owner_layer: Option<u32>,
        owner_symdef: Option<u32>,
    ) -> Result<(), CodecError> {
        if !self.work.charge() {
            self.missing.scan_capped = true;
            return Ok(());
        }
        let Some(rec) = self.tree.get(idx) else {
            return Ok(());
        };
        let _depth = self.ctx.enter_nested("vwx scene tree nesting")?;

        match rec.rec_type() {
            // Viewport subtrees contain sheet-space duplicates and annotation caches.
            kind::VIEWPORT => Ok(()),

            // Symbol instances are placed by the structure slice; definitions hold geometry once.
            kind::SYMBOL => Ok(()),

            kind::SYMBOL_DEFINITION => {
                for child in self.tree.children(idx) {
                    self.walk_node(child, None, owner_layer, Some(idx))?;
                }
                Ok(())
            }

            // Layer elevation is already baked into 3D object matrices.
            // Sheet layers and non-design/private layers are excluded from the 3D model.
            kind::LAYER => {
                if self.skip_layers.contains(&idx) {
                    return Ok(());
                }
                self.emit_direct_114_children(rec, None, Some(idx), owner_symdef)?;
                for child in self.tree.children(idx) {
                    let Some(child_rec) = self.tree.get(child) else {
                        continue;
                    };
                    if child_rec.rec_type() == kind::BODY {
                        continue;
                    }
                    self.walk_node(child, None, Some(idx), owner_symdef)?;
                }
                Ok(())
            }

            kind::GROUP => {
                if self.group_has_skip_tag(idx) {
                    return Ok(());
                }
                for child in self.tree.children(idx) {
                    self.walk_node(child, parent_transform, owner_layer, owner_symdef)?;
                }
                Ok(())
            }

            kind::CSG_SOLID => {
                let bodies = self.collect_direct_114_sec19(idx);
                if bodies.is_empty() {
                    return inc_u64(&mut self.missing.csg_84, "csg_84");
                }
                // CSG cached bodies are already in parent coordinates; skip operand children.
                self.emit_114_list(rec, &bodies, parent_transform, owner_layer, owner_symdef)
            }

            kind::EXTRUDE => {
                let bodies = self.collect_direct_114_sec19(idx);
                let local = self.read_object_matrix_or_warn(rec)?;
                let placed = self.compose_or_warn(rec, parent_transform, local);
                if bodies.is_empty() {
                    if !self.try_build_extrude(rec, placed, owner_layer, owner_symdef)? {
                        inc_u64(&mut self.missing.extrude_24, "extrude_24")?;
                    }
                    return Ok(());
                }
                self.emit_114_list(rec, &bodies, placed, owner_layer, owner_symdef)
            }

            kind::SWEEP => {
                let bodies = self.collect_direct_114_sec19(idx);
                let local = self.read_object_matrix_or_warn(rec)?;
                let placed = self.compose_or_warn(rec, parent_transform, local);
                if bodies.is_empty() {
                    if !self.try_build_sweep(rec, placed, owner_layer, owner_symdef)? {
                        inc_u64(&mut self.missing.sweep_34, "sweep_34")?;
                    }
                    return Ok(());
                }
                if bodies.len() > 1 {
                    inc_u64(&mut self.missing.sweep_multi_114, "sweep_multi_114")?;
                }
                self.emit_114_list(rec, &bodies, placed, owner_layer, owner_symdef)
            }

            kind::MULTIPLE_EXTRUDE => {
                let bodies = self.collect_direct_114_sec19(idx);
                let local = self.read_object_matrix_or_warn(rec)?;
                let placed = self.compose_or_warn(rec, parent_transform, local);
                if bodies.is_empty() {
                    if !self.try_build_multiple_extrude(rec, placed, owner_layer, owner_symdef)? {
                        inc_u64(&mut self.missing.multiple_extrude_38, "multiple_extrude_38")?;
                    }
                    return Ok(());
                }
                if local.is_some_and(|m| m != Transform::identity()) {
                    inc_u64(
                        &mut self.missing.multi_extrude_local_38,
                        "multi_extrude_local_38",
                    )?;
                }
                self.emit_114_list(rec, &bodies, placed, owner_layer, owner_symdef)
            }

            kind::PLUG_IN_OBJECT => {
                // Structure creates the PIO product definition and occurrence with
                // its placement matrix, so geometry inside stays in PIO-local frame.
                let bodies = self.collect_direct_114_sec19(idx);
                if !bodies.is_empty() {
                    let local = primitives::read_matrix_12(rec.raw_bytes(), self.layout.pio86_mat);
                    if local.is_some_and(|m| m != Transform::identity()) {
                        inc_u64(
                            &mut self.missing.pio_nonid_direct_114,
                            "pio_nonid_direct_114",
                        )?;
                    }
                    // Direct section-19 caches under a PIO are in PIO-local coordinates;
                    // sibling NURBS faces and profile groups duplicate this solid.
                    return self.emit_114_list(rec, &bodies, None, owner_layer, owner_symdef);
                }
                for child in self.tree.children(idx) {
                    self.walk_node(child, None, owner_layer, owner_symdef)?;
                }
                Ok(())
            }

            kind::SOLID => {
                self.handle_primitive_95(rec, parent_transform, owner_layer, owner_symdef)
            }

            kind::WALL | kind::SLAB => {
                let bodies = self.collect_direct_114_sec19(idx);
                if !bodies.is_empty() {
                    if rec.rec_type() == kind::WALL {
                        inc_u64(&mut self.missing.wall_direct_114, "wall_direct_114")?;
                    } else {
                        inc_u64(&mut self.missing.slab_direct_114, "slab_direct_114")?;
                    }
                    self.emit_114_list(rec, &bodies, parent_transform, owner_layer, owner_symdef)?;
                }
                for child in self.tree.children(idx) {
                    let Some(child_rec) = self.tree.get(child) else {
                        continue;
                    };
                    if child_rec.rec_type() == kind::BODY {
                        continue;
                    }
                    self.walk_node(child, parent_transform, owner_layer, owner_symdef)?;
                }
                Ok(())
            }

            kind::NURBS_SURFACE => {
                let bodies = self.collect_direct_114_sec19(idx);
                if !bodies.is_empty() {
                    return self.emit_114_list(
                        rec,
                        &bodies,
                        parent_transform,
                        owner_layer,
                        owner_symdef,
                    );
                }
                self.handle_nurbs_113(rec, parent_transform, owner_layer, owner_symdef)
            }

            kind::NURBS_CURVE => {
                self.handle_standalone_nurbs_111(rec, parent_transform, owner_layer, owner_symdef)
            }

            kind::MESH => {
                self.handle_mesh_40(rec, parent_transform, owner_layer, owner_symdef)?;
                Ok(())
            }

            kind::POLYGON_3D => {
                self.handle_poly3d_25(rec, parent_transform, owner_layer, owner_symdef)
            }

            kind::LOCUS_3D => self.handle_locus_9(rec, parent_transform, owner_layer, owner_symdef),

            // Unexpected standalone type-114 records with Parasolid payloads remain undecoded.
            kind::BODY => {
                if parasolid::has_section_19(rec.raw_bytes(), self.layout.tbl_114)
                    || has_raw_parasolid_transmit(rec.payload())
                {
                    inc_u64(
                        &mut self.undecoded_parasolid_streams,
                        "undecoded_parasolid_streams",
                    )?;
                }
                Ok(())
            }

            // Skip already-consumed geometry helper types at non-expected positions.
            kind::POLY_MESH | kind::MESH_FACE | kind::USER_DATA | kind::END => Ok(()),

            _ => {
                for child in self.tree.children(idx) {
                    self.walk_node(child, parent_transform, owner_layer, owner_symdef)?;
                }
                Ok(())
            }
        }
    }

    fn group_has_skip_tag(&self, group_idx: u32) -> bool {
        for child in self.tree.children(group_idx) {
            let Some(rec) = self.tree.get(child) else {
                continue;
            };
            if rec.rec_type() != kind::USER_DATA {
                continue;
            }
            let payload = rec.payload();
            if payload.len() >= 4 && SKIP_GROUP_TAGS.iter().any(|tag| &payload[0..4] == tag) {
                return true;
            }
        }
        false
    }

    fn collect_direct_114_sec19(&self, owner_idx: u32) -> Vec<u32> {
        let mut out = Vec::new();
        for child in self.tree.children(owner_idx) {
            let Some(rec) = self.tree.get(child) else {
                continue;
            };
            if rec.rec_type() == kind::BODY
                && parasolid::has_section_19(rec.raw_bytes(), self.layout.tbl_114)
            {
                out.push(child);
            }
        }
        out
    }

    fn emit_direct_114_children(
        &mut self,
        owner: Record<'_>,
        placement: Option<Transform>,
        owner_layer: Option<u32>,
        owner_symdef: Option<u32>,
    ) -> Result<(), CodecError> {
        let bodies = self.collect_direct_114_sec19(owner.index());
        if !bodies.is_empty() {
            self.emit_114_list(owner, &bodies, placement, owner_layer, owner_symdef)?;
        }
        Ok(())
    }

    fn emit_114_list(
        &mut self,
        owner: Record<'_>,
        body_indices: &[u32],
        placement: Option<Transform>,
        owner_layer: Option<u32>,
        owner_symdef: Option<u32>,
    ) -> Result<(), CodecError> {
        let base_scope = object_scope(owner);
        let multi = body_indices.len() > 1;
        for (pos, &body_idx) in body_indices.iter().enumerate() {
            let Some(body_rec) = self.tree.get(body_idx) else {
                continue;
            };
            let Some(ps_bytes) =
                parasolid::extract_section_19(body_rec.raw_bytes(), self.layout.tbl_114)
            else {
                continue;
            };
            let scope = if multi {
                format!("{base_scope}-{pos}")
            } else {
                base_scope.clone()
            };
            let label = format!(
                "record {} (type {}) body {pos}",
                owner.index(),
                owner.rec_type()
            );
            let mut sink = parasolid::XtDecodeSink {
                ir: self.ir,
                source_fidelity: self.source_fidelity,
                unknowns: &mut self.unknowns,
                given_up: &mut self.given_up,
                losses: self.losses,
            };
            let decoded = parasolid::decode_xt_stream(
                self.ctx, &scope, &label, ps_bytes, placement, &mut sink,
            )?;
            for body_id in decoded.body_ids {
                inc_u64(&mut self.emitted_body_count, "emitted_body_count")?;
                self.emitted.push(EmittedSolid {
                    record_index: owner.index(),
                    owner_layer_record: owner_layer,
                    owner_symdef_record: owner_symdef,
                    geometry: EmittedGeometry::Body(body_id),
                });
            }
        }
        Ok(())
    }

    fn handle_primitive_95(
        &mut self,
        rec: Record<'_>,
        parent_transform: Option<Transform>,
        owner_layer: Option<u32>,
        owner_symdef: Option<u32>,
    ) -> Result<(), CodecError> {
        let raw = rec.raw_bytes();
        let bodies = self.collect_direct_114_sec19(rec.index());
        if !bodies.is_empty() {
            let local = match self.layout.ab.checked_add(8) {
                Some(mat_off) => self.read_matrix_or_warn(raw, mat_off)?,
                None => {
                    inc_u64(&mut self.missing.matrix_unreadable, "matrix_unreadable")?;
                    None
                }
            };
            let placed = self.compose_or_warn(rec, parent_transform, local);
            return self.emit_114_list(rec, &bodies, placed, owner_layer, owner_symdef);
        }

        let scope = object_scope(rec);
        if let Some(prim) = primitives::parse_primitive_95(raw, self.layout.ab) {
            match primitives::emit_exact_primitive_95(
                &scope,
                &prim,
                parent_transform,
                &mut self.ir.geometry,
            ) {
                Ok(Some(body_id)) => {
                    self.record_body(rec, owner_layer, owner_symdef, body_id)?;
                    return Ok(());
                }
                Ok(None) => {}
                Err(msg) => {
                    self.losses
                        .push(VwxLossCode::SolidBodyUnreadable.note(format!(
                        "record {} (type 95): exact primitive failed, trying mesh fallback: {msg}",
                        rec.index()
                    )));
                }
            }
        }

        for child in self.tree.children(rec.index()) {
            let Some(child_rec) = self.tree.get(child) else {
                continue;
            };
            if child_rec.rec_type() != kind::POLY_MESH {
                continue;
            }
            let mesh_scope = object_scope(child_rec);
            match primitives::emit_mesh_85(
                self.ctx,
                self.work,
                &mesh_scope,
                child_rec.raw_bytes(),
                self.layout.ab,
                parent_transform,
                &mut self.ir.model.tessellations,
            ) {
                Ok((tess_id, approximated)) => {
                    if approximated > 0 {
                        self.losses.push(VwxLossCode::SolidBodyPartial.note(format!(
                            "record {} (type 85): approximated {approximated} face(s) whose triangulation fell back to a fan",
                            child_rec.index()
                        )));
                    }
                    inc_u64(
                        &mut self.missing.prim_95_mesh_fallback,
                        "prim_95_mesh_fallback",
                    )?;
                    self.record_tess(rec, owner_layer, owner_symdef, tess_id)?;
                    return Ok(());
                }
                Err(primitives::MeshError::BudgetExceeded) => {
                    self.missing.scan_capped = true;
                    return Ok(());
                }
                Err(primitives::MeshError::Policy(err)) => return Err(err),
                Err(primitives::MeshError::Malformed(msg)) => {
                    self.losses.push(
                        VwxLossCode::SolidBodyUnreadable
                            .note(format!("record {} (type 85): {msg}", child_rec.index())),
                    );
                }
            }
        }
        self.losses
            .push(VwxLossCode::SolidBodyUnreadable.note(format!(
                "record {} (type 95): no cached body, exact primitive, or fallback mesh",
                rec.index()
            )));
        Ok(())
    }

    fn handle_nurbs_113(
        &mut self,
        rec: Record<'_>,
        parent_transform: Option<Transform>,
        owner_layer: Option<u32>,
        owner_symdef: Option<u32>,
    ) -> Result<(), CodecError> {
        let mut trims: Vec<&[u8]> = Vec::new();
        for child in self.tree.children(rec.index()) {
            if let Some(child_rec) = self.tree.get(child) {
                if child_rec.rec_type() == kind::NURBS_CURVE {
                    trims.push(child_rec.raw_bytes());
                }
            }
        }
        let scope = object_scope(rec);
        match primitives::emit_nurbs_surface_113(
            &scope,
            rec.raw_bytes(),
            &trims,
            self.layout.ab,
            parent_transform,
            &mut self.ir.geometry,
        ) {
            Ok((body_id, skipped_trims)) => {
                if skipped_trims > 0 {
                    self.losses.push(VwxLossCode::SolidBodyPartial.note(format!(
                        "record {} (type 113): skipped {skipped_trims} unreadable trim curve piece(s)",
                        rec.index()
                    )));
                }
                self.record_body(rec, owner_layer, owner_symdef, body_id)?;
            }
            Err(msg) => self.losses.push(
                VwxLossCode::SolidBodyUnreadable
                    .note(format!("record {} (type 113): {msg}", rec.index())),
            ),
        }
        Ok(())
    }

    fn handle_standalone_nurbs_111(
        &mut self,
        rec: Record<'_>,
        parent_transform: Option<Transform>,
        owner_layer: Option<u32>,
        owner_symdef: Option<u32>,
    ) -> Result<(), CodecError> {
        let scope = object_scope(rec);
        match primitives::emit_nurbs_wire_111(
            &scope,
            rec.raw_bytes(),
            self.layout.ab,
            parent_transform,
            &mut self.ir.geometry,
        ) {
            Ok(body_id) => self.record_body(rec, owner_layer, owner_symdef, body_id)?,
            Err(msg) => self.losses.push(
                VwxLossCode::SolidBodyUnreadable
                    .note(format!("record {} (type 111): {msg}", rec.index())),
            ),
        }
        Ok(())
    }

    fn handle_mesh_40(
        &mut self,
        rec: Record<'_>,
        parent_transform: Option<Transform>,
        owner_layer: Option<u32>,
        owner_symdef: Option<u32>,
    ) -> Result<(), CodecError> {
        let mut faces: Vec<&[u8]> = Vec::new();
        for child in self.tree.children(rec.index()) {
            if let Some(child_rec) = self.tree.get(child) {
                if child_rec.rec_type() == kind::MESH_FACE {
                    faces.push(child_rec.raw_bytes());
                }
            }
        }
        let scope = object_scope(rec);
        match primitives::emit_mesh_40_41(
            primitives::Mesh40Context {
                ctx: self.ctx,
                work: self.work,
                ab: self.layout.ab,
                is_v195_or_199: self.layout.is_v195_or_199,
            },
            &scope,
            rec.raw_bytes(),
            &faces,
            parent_transform,
            &mut self.ir.model.tessellations,
        ) {
            Ok((tess_id, approximated)) => {
                if approximated > 0 {
                    self.losses.push(VwxLossCode::SolidBodyPartial.note(format!(
                        "record {} (type 40): approximated {approximated} face(s) whose triangulation fell back to a fan",
                        rec.index()
                    )));
                }
                self.record_tess(rec, owner_layer, owner_symdef, tess_id)?;
            }
            Err(primitives::MeshError::BudgetExceeded) => self.missing.scan_capped = true,
            Err(primitives::MeshError::Policy(err)) => return Err(err),
            Err(primitives::MeshError::Malformed(msg)) => self.losses.push(
                VwxLossCode::SolidBodyUnreadable
                    .note(format!("record {} (type 40): {msg}", rec.index())),
            ),
        }
        Ok(())
    }

    fn handle_poly3d_25(
        &mut self,
        rec: Record<'_>,
        parent_transform: Option<Transform>,
        owner_layer: Option<u32>,
        owner_symdef: Option<u32>,
    ) -> Result<(), CodecError> {
        let scope = object_scope(rec);
        match primitives::emit_poly3d_25(
            &scope,
            rec.raw_bytes(),
            self.layout.ab,
            self.layout.is_v195_or_199,
            parent_transform,
            &mut self.ir.geometry,
        ) {
            Ok(body_id) => self.record_body(rec, owner_layer, owner_symdef, body_id)?,
            Err(msg) => self.losses.push(
                VwxLossCode::SolidBodyUnreadable
                    .note(format!("record {} (type 25): {msg}", rec.index())),
            ),
        }
        Ok(())
    }

    fn handle_locus_9(
        &mut self,
        rec: Record<'_>,
        parent_transform: Option<Transform>,
        owner_layer: Option<u32>,
        owner_symdef: Option<u32>,
    ) -> Result<(), CodecError> {
        let scope = object_scope(rec);
        match primitives::emit_locus_9(
            &scope,
            rec.raw_bytes(),
            self.layout.header_len,
            parent_transform,
            &mut self.ir.geometry,
        ) {
            Ok(body_id) => self.record_body(rec, owner_layer, owner_symdef, body_id)?,
            Err(msg) => self.losses.push(
                VwxLossCode::SolidBodyUnreadable
                    .note(format!("record {} (type 9): {msg}", rec.index())),
            ),
        }
        Ok(())
    }

    fn read_object_matrix_or_warn(
        &mut self,
        rec: Record<'_>,
    ) -> Result<Option<Transform>, CodecError> {
        let raw = rec.raw_bytes();
        let Some(mat_off) = self.layout.ab.checked_add(0x40) else {
            inc_u64(&mut self.missing.matrix_unreadable, "matrix_unreadable")?;
            return Ok(None);
        };
        self.read_matrix_or_warn(raw, mat_off)
    }

    fn read_matrix_or_warn(
        &mut self,
        raw: &[u8],
        off: usize,
    ) -> Result<Option<Transform>, CodecError> {
        let result = primitives::read_matrix_12(raw, off);
        if result.is_none() {
            inc_u64(&mut self.missing.matrix_unreadable, "matrix_unreadable")?;
        }
        Ok(result)
    }

    fn collect_profile_shapes(&mut self, owner: Record<'_>) -> (Vec<Shape2d>, Option<f64>, bool) {
        let mut profiles = Vec::new();
        let mut locus_x = None;
        for child_idx in self.tree.children(owner.index()) {
            let Some(child) = self.tree.get(child_idx) else {
                continue;
            };
            if !curves::is_shape_2d(child.rec_type()) {
                continue;
            }
            match curves::read_shape_2d(self.tree, child, self.format_version, self.work) {
                Ok(Some(shape)) => {
                    if child.rec_type() == kind::LOCUS {
                        if locus_x.is_none() {
                            locus_x = shape.point.map(|p| p[0]);
                        }
                        continue;
                    }
                    profiles.push(shape);
                }
                Ok(None) => {}
                Err(curves::ShapeError::BudgetExceeded) => {
                    self.missing.scan_capped = true;
                    return (Vec::new(), None, true);
                }
                Err(err) => {
                    self.losses.push(VwxLossCode::RecordDamaged.note(format!(
                        "record {} (type {}): unreadable profile child record {} (type {}): {err:?}",
                        owner.index(),
                        owner.rec_type(),
                        child.index(),
                        child.rec_type()
                    )));
                    return (Vec::new(), None, true);
                }
            }
        }
        (profiles, locus_x, false)
    }

    fn try_build_extrude(
        &mut self,
        rec: Record<'_>,
        placement: Option<Transform>,
        owner_layer: Option<u32>,
        owner_symdef: Option<u32>,
    ) -> Result<bool, CodecError> {
        let raw = rec.raw_bytes();
        let (Some(bot), Some(top)) = (
            self.layout
                .ab
                .checked_add(0xa4)
                .and_then(|off| cadmpeg_core::decode::View::f64_le_at(raw, off)),
            self.layout
                .ab
                .checked_add(0xac)
                .and_then(|off| cadmpeg_core::decode::View::f64_le_at(raw, off)),
        ) else {
            return Ok(false);
        };
        let (profiles, _, aborted) = self.collect_profile_shapes(rec);
        if aborted {
            return Ok(true);
        }
        if profiles.is_empty() {
            return Ok(false);
        }
        let base_scope = object_scope(rec);
        let multi = profiles.len() > 1;
        let mut emitted_any = false;
        let mut failed = 0_usize;
        for (pos, shape) in profiles.iter().enumerate() {
            let scope = if multi {
                format!("{base_scope}-{pos}")
            } else {
                base_scope.clone()
            };
            match profile_brep::build_extrude_one(
                self.ctx,
                &scope,
                shape,
                profile_brep::ExtrudeParams {
                    bot,
                    top,
                    placement,
                },
                self.work,
                &mut self.ir.geometry,
            ) {
                Ok(body_id) => {
                    self.record_body(rec, owner_layer, owner_symdef, body_id)?;
                    emitted_any = true;
                }
                Err(profile_brep::BrepError::Policy(err)) => return Err(err),
                Err(profile_brep::BrepError::Malformed(msg)) => {
                    failed = failed.checked_add(1).ok_or_else(|| {
                        CodecError::Malformed("failed profile counter overflow".into())
                    })?;
                    self.losses
                        .push(VwxLossCode::SolidCacheMissing.note(format!(
                            "record {} (type 24) profile {pos}: cannot reconstruct extruded body: {msg}",
                            rec.index()
                        )));
                }
            }
        }
        Ok(emitted_any || failed > 0)
    }

    fn try_build_sweep(
        &mut self,
        rec: Record<'_>,
        placement: Option<Transform>,
        owner_layer: Option<u32>,
        owner_symdef: Option<u32>,
    ) -> Result<bool, CodecError> {
        let raw = rec.raw_bytes();
        let ab = self.layout.ab;
        let read_f64 = |rel: usize| {
            ab.checked_add(rel)
                .and_then(|off| cadmpeg_core::decode::View::f64_le_at(raw, off))
        };
        let (Some(bot), Some(pitch), Some(start_deg), Some(arc_deg)) = (
            read_f64(0xa4),
            read_f64(0xb4),
            read_f64(0xc4),
            read_f64(0xcc),
        ) else {
            return Ok(false);
        };
        if !pitch.is_finite() || pitch.abs() > ZERO_PITCH_TOL {
            return Ok(false);
        }
        let (profiles, locus_x, aborted) = self.collect_profile_shapes(rec);
        if aborted {
            return Ok(true);
        }
        if profiles.is_empty() {
            return Ok(false);
        }
        let axis_x = locus_x.unwrap_or_else(|| min_profile_x(&profiles));
        if !axis_x.is_finite() {
            return Ok(false);
        }
        let base_scope = object_scope(rec);
        let multi = profiles.len() > 1;
        let mut emitted_any = false;
        let mut failed = 0_usize;
        for (pos, shape) in profiles.iter().enumerate() {
            let scope = if multi {
                format!("{base_scope}-{pos}")
            } else {
                base_scope.clone()
            };
            match profile_brep::build_sweep_one(
                self.ctx,
                &scope,
                shape,
                profile_brep::SweepParams {
                    axis_x,
                    z_offset: bot,
                    angles_deg: [start_deg, arc_deg],
                    placement,
                },
                self.work,
                &mut self.ir.geometry,
            ) {
                Ok(body_id) => {
                    self.record_body(rec, owner_layer, owner_symdef, body_id)?;
                    emitted_any = true;
                }
                Err(profile_brep::BrepError::Policy(err)) => return Err(err),
                Err(profile_brep::BrepError::Malformed(msg)) => {
                    failed = failed.checked_add(1).ok_or_else(|| {
                        CodecError::Malformed("failed profile counter overflow".into())
                    })?;
                    self.losses
                        .push(VwxLossCode::SolidCacheMissing.note(format!(
                            "record {} (type 34) profile {pos}: cannot reconstruct revolved body: {msg}",
                            rec.index()
                        )));
                }
            }
        }
        Ok(emitted_any || failed > 0)
    }

    fn try_build_multiple_extrude(
        &mut self,
        rec: Record<'_>,
        placement: Option<Transform>,
        owner_layer: Option<u32>,
        owner_symdef: Option<u32>,
    ) -> Result<bool, CodecError> {
        let mut shapes = Vec::new();
        let mut grid42 = None;
        for child_idx in self.tree.children(rec.index()) {
            let Some(child) = self.tree.get(child_idx) else {
                continue;
            };
            if child.rec_type() == kind::PROFILE_GRID {
                grid42 = profile_brep::parse_grid_42(
                    child.raw_bytes(),
                    self.layout.header_len,
                    self.layout.is_v195_or_199,
                );
            } else if curves::is_shape_2d(child.rec_type()) {
                match curves::read_shape_2d(self.tree, child, self.format_version, self.work) {
                    Ok(Some(shape)) => shapes.push(shape),
                    Ok(None) => {}
                    Err(curves::ShapeError::BudgetExceeded) => {
                        self.missing.scan_capped = true;
                        return Ok(true);
                    }
                    Err(err) => {
                        self.losses.push(VwxLossCode::RecordDamaged.note(format!(
                            "record {} (type 38): unreadable profile child record {} (type {}): {err:?}",
                            rec.index(),
                            child.index(),
                            child.rec_type()
                        )));
                        return Ok(true);
                    }
                }
            }
        }
        let scope = object_scope(rec);
        match profile_brep::build_multiple_extrude(
            self.ctx,
            &scope,
            &shapes,
            grid42.as_ref(),
            placement,
            self.work,
            &mut self.ir.geometry,
        ) {
            Ok(Some(body_id)) => {
                self.record_body(rec, owner_layer, owner_symdef, body_id)?;
                Ok(true)
            }
            Ok(None) => Ok(false),
            Err(profile_brep::BrepError::Policy(err)) => Err(err),
            Err(profile_brep::BrepError::Malformed(msg)) => {
                self.losses
                    .push(VwxLossCode::SolidCacheMissing.note(format!(
                        "record {} (type 38): cannot reconstruct multiple extrude body: {msg}",
                        rec.index()
                    )));
                Ok(true)
            }
        }
    }

    fn compose_or_warn(
        &mut self,
        rec: Record<'_>,
        outer: Option<Transform>,
        inner: Option<Transform>,
    ) -> Option<Transform> {
        match primitives::compose_optional(outer, inner) {
            Ok(t) => t,
            Err(msg) => {
                self.losses
                    .push(VwxLossCode::SolidBodyUnreadable.note(format!(
                        "record {} (type {}): failed to compose transform: {msg}",
                        rec.index(),
                        rec.rec_type()
                    )));
                outer
            }
        }
    }

    fn record_body(
        &mut self,
        rec: Record<'_>,
        owner_layer: Option<u32>,
        owner_symdef: Option<u32>,
        body_id: BodyId,
    ) -> Result<(), CodecError> {
        inc_u64(&mut self.emitted_body_count, "emitted_body_count")?;
        self.emitted.push(EmittedSolid {
            record_index: rec.index(),
            owner_layer_record: owner_layer,
            owner_symdef_record: owner_symdef,
            geometry: EmittedGeometry::Body(body_id),
        });
        Ok(())
    }

    fn record_tess(
        &mut self,
        rec: Record<'_>,
        owner_layer: Option<u32>,
        owner_symdef: Option<u32>,
        tess_id: TessellationId,
    ) -> Result<(), CodecError> {
        inc_u64(&mut self.emitted_mesh_count, "emitted_mesh_count")?;
        self.emitted.push(EmittedSolid {
            record_index: rec.index(),
            owner_layer_record: owner_layer,
            owner_symdef_record: owner_symdef,
            geometry: EmittedGeometry::Tessellation(tess_id),
        });
        Ok(())
    }

    fn push_summary_losses(&mut self) {
        if self.missing.extrude_24 > 0 {
            self.losses
                .push(VwxLossCode::SolidCacheMissing.note(format!(
                    "{} extrude record(s) (type 24) have no cached Parasolid section-19 body",
                    self.missing.extrude_24
                )));
        }
        if self.missing.sweep_34 > 0 {
            self.losses
                .push(VwxLossCode::SolidCacheMissing.note(format!(
                    "{} sweep record(s) (type 34) have no cached Parasolid section-19 body",
                    self.missing.sweep_34
                )));
        }
        if self.missing.multiple_extrude_38 > 0 {
            self.losses
                .push(VwxLossCode::SolidCacheMissing.note(format!(
                "{} multiple extrude record(s) (type 38) have no cached Parasolid section-19 body",
                self.missing.multiple_extrude_38
            )));
        }
        if self.missing.csg_84 > 0 {
            self.losses
                .push(VwxLossCode::SolidCacheMissing.note(format!(
                    "{} CSG solid record(s) (type 84) have no cached Parasolid section-19 body",
                    self.missing.csg_84
                )));
        }
        if self.missing.multi_extrude_local_38 > 0 {
            self.losses.push(VwxLossCode::SolidBodyPartial.note(format!(
                "{} multiple extrude record(s) (type 38) carry a non-identity matrix whose cached-body coordinate frame is unverified",
                self.missing.multi_extrude_local_38
            )));
        }
        if self.missing.wall_direct_114 > 0 {
            self.losses.push(VwxLossCode::SolidBodyPartial.note(format!(
                "{} wall record(s) (type 68) with direct section-19 caches decoded in parent coordinates (not verified across 3 design groups)",
                self.missing.wall_direct_114
            )));
        }
        if self.missing.slab_direct_114 > 0 {
            self.losses.push(VwxLossCode::SolidBodyPartial.note(format!(
                "{} slab record(s) (type 71) with direct section-19 caches decoded in parent coordinates (not verified across 3 design groups)",
                self.missing.slab_direct_114
            )));
        }
        if self.missing.pio_nonid_direct_114 > 0 {
            self.losses.push(VwxLossCode::SolidBodyPartial.note(format!(
                "{} plug-in object record(s) (type 86) with non-identity matrix and direct section-19 cache decoded in local coordinates (not verified across 3 design groups)",
                self.missing.pio_nonid_direct_114
            )));
        }
        if self.missing.sweep_multi_114 > 0 {
            self.losses.push(VwxLossCode::SolidBodyPartial.note(format!(
                "{} sweep record(s) (type 34) emitted multiple direct section-19 bodies (not verified across 3 design groups)",
                self.missing.sweep_multi_114
            )));
        }
        if self.missing.prim_95_mesh_fallback > 0 {
            self.losses.push(VwxLossCode::SolidBodyPartial.note(format!(
                "{} primitive solid record(s) (type 95) fell back to type-85 poly-mesh (unverified on non-round primitives)",
                self.missing.prim_95_mesh_fallback
            )));
        }
        if self.missing.matrix_unreadable > 0 {
            self.losses.push(VwxLossCode::SolidBodyPartial.note(format!(
                "{} 3D object record(s) had an unreadable placement matrix and kept the parent transform",
                self.missing.matrix_unreadable
            )));
        }
        if self.missing.scan_capped {
            self.losses.push(
                VwxLossCode::BodyScanCapped
                    .note("3D geometry scan reached its work bound; output may be incomplete"),
            );
        }
    }
}

fn has_raw_parasolid_transmit(payload: &[u8]) -> bool {
    const MAGIC: &[u8] = b"PS\x00\x00";
    const TRANSMIT: &[u8] = b"TRANSMIT FILE";
    const WINDOW: usize = 256;
    let ps_finder = memmem::Finder::new(MAGIC);
    let tx_finder = memmem::Finder::new(TRANSMIT);
    let mut next_tx: Option<usize> = None;
    for offset in ps_finder.find_iter(payload) {
        let end = offset
            .checked_add(WINDOW)
            .map_or(payload.len(), |v| v.min(payload.len()));
        if next_tx.is_none_or(|tx| tx < offset) {
            match tx_finder.find(&payload[offset..]) {
                Some(rel) => next_tx = offset.checked_add(rel),
                None => return false,
            }
        }
        if next_tx.is_some_and(|tx| tx < end) {
            return true;
        }
    }
    false
}

fn min_profile_x(profiles: &[Shape2d]) -> f64 {
    let mut min_x = f64::INFINITY;
    for shape in profiles {
        for loop_shape in std::iter::once(shape).chain(shape.holes.iter()) {
            for seg in &loop_shape.segments {
                let (seg_min, _) = profile_brep::segment_x_range(seg.curve);
                min_x = min_x.min(seg_min);
            }
        }
    }
    min_x
}

/// Computes the deterministic source scope for an owning object record.
///
/// Uses lowercase 32-digit hex UUID (`u<hex>`) when non-zero, falling back to
/// `r<ref_num>` or `o<record_index>`.
pub(crate) fn object_scope(rec: Record<'_>) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let uuid = rec.uuid();
    if uuid != [0_u8; 16] {
        let mut out = String::with_capacity(33);
        out.push('u');
        for byte in uuid {
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
        return out;
    }
    let ref_num = rec.ref_num();
    if ref_num != 0 {
        return format!("r{ref_num}");
    }
    format!("o{}", rec.index())
}
