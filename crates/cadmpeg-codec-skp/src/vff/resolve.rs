// SPDX-License-Identifier: Apache-2.0
//! Deferred reference resolution and component cycle removal for VFF models.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::HashMap;
use std::num::NonZeroU64;

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;

use crate::model::{
    Curve, DiagnosticKind, Edge, EdgeIdx, EdgeUse, EntityRef, Face, FontIdx, Instance, LayerIdx,
    Loop, MaterialIdx, Span, UvMappingIdx,
};

use super::model::VffBuilder;

impl VffBuilder {
    fn resolve_layer(&self, id: Option<u64>) -> Option<LayerIdx> {
        let id = id?;
        match self.model.entity(id) {
            Some(EntityRef::Layer(idx)) => Some(idx),
            _ => None,
        }
    }

    fn resolve_material(&self, id: Option<u64>) -> Option<MaterialIdx> {
        let id = id?;
        match self.model.entity(id) {
            Some(EntityRef::Material(idx)) => Some(idx),
            _ => None,
        }
    }

    fn resolve_font(&self, id: Option<u64>) -> Option<FontIdx> {
        let id = id?;
        match self.model.entity(id) {
            Some(EntityRef::Font(idx)) => Some(idx),
            _ => None,
        }
    }

    pub(super) fn resolve_all_refs(&mut self, ctx: &DecodeContext<'_>) -> Result<(), CodecError> {
        // 1. Curves (allocate slots first so edges can link their CurveIdx).
        let def_count = self.model.definitions.len();
        let mut def_curve_maps: Vec<HashMap<u64, crate::model::CurveIdx>> =
            ctx.alloc_filled(def_count, HashMap::new(), "skp.vff.curve_maps")?;
        let pending_curves = std::mem::take(&mut self.pending_curves);
        let mut curve_edge_buckets: Vec<Vec<EdgeIdx>> = Vec::new();
        let mut curve_edge_buckets_by_def: Vec<Vec<usize>> =
            ctx.alloc_filled(def_count, Vec::new(), "skp.vff.curve_bucket_index")?;
        let mut curve_slot_to_cidx: Vec<Option<(usize, crate::model::CurveIdx)>> =
            ctx.alloc_filled(pending_curves.len(), None, "skp.vff.curve_slots")?;
        for (pc, slot) in pending_curves.iter().zip(curve_slot_to_cidx.iter_mut()) {
            let def = &mut self.model.definitions[pc.def.index()];
            let Some(cidx) = crate::model::CurveIdx::from_usize(def.curves.len()) else {
                *slot = None;
                continue;
            };
            def.curves.push(Curve {
                entity_id: pc.entity_id,
                persistent_id: NonZeroU64::new(pc.entity_id),
                kind: pc.kind,
                edges: Span::EMPTY,
                arc: pc.arc,
                attr_dicts: pc.attr_dicts,
            });
            let bucket_id = curve_edge_buckets.len();
            curve_edge_buckets.push(Vec::new());
            curve_edge_buckets_by_def[pc.def.index()].push(bucket_id);
            *slot = Some((pc.def.index(), cidx));
            if pc.entity_id != 0 {
                def_curve_maps[pc.def.index()].insert(pc.entity_id, cidx);
                self.model
                    .index_entity(pc.entity_id, EntityRef::Curve(pc.def, cidx));
            }
        }

        // 2. Edges.
        let mut def_edge_maps: Vec<HashMap<u64, EdgeIdx>> =
            ctx.alloc_filled(def_count, HashMap::new(), "skp.vff.edge_maps")?;
        let pending_edges = std::mem::take(&mut self.pending_edges);
        for pe in pending_edges {
            let vmap = &self.def_vertices[pe.def.index()];
            let (Some(start_id), Some(end_id)) = (pe.start_vid, pe.end_vid) else {
                self.model.push_diagnostic(
                    DiagnosticKind::MalformedRecord,
                    "edge missing vertex endpoint reference",
                    (pe.entity_id != 0).then_some(pe.entity_id),
                );
                continue;
            };
            let (Some(&start), Some(&end)) = (vmap.get(&start_id), vmap.get(&end_id)) else {
                self.model.push_diagnostic(
                    DiagnosticKind::DanglingReference,
                    "edge references missing vertex",
                    (pe.entity_id != 0).then_some(pe.entity_id),
                );
                continue;
            };
            let curve = pe
                .curve_id
                .and_then(|cid| def_curve_maps[pe.def.index()].get(&cid).copied());
            let material = self.resolve_material(pe.mat_id);
            let layer = self.resolve_layer(pe.layer_id);
            let def = &mut self.model.definitions[pe.def.index()];
            let Some(eidx) = EdgeIdx::from_usize(def.edges.len()) else {
                continue;
            };
            def.edges.push(Edge {
                entity_id: pe.entity_id,
                persistent_id: NonZeroU64::new(pe.entity_id),
                start,
                end,
                curve,
                material,
                layer,
                flags: pe.flags,
                attr_dicts: pe.attr_dicts,
            });
            if let Some(cidx) = curve {
                let bucket_id = curve_edge_buckets_by_def[pe.def.index()][cidx.index()];
                curve_edge_buckets[bucket_id].push(eidx);
            }
            if pe.entity_id != 0 {
                def_edge_maps[pe.def.index()].insert(pe.entity_id, eidx);
                self.model
                    .index_entity(pe.entity_id, EntityRef::Edge(pe.def, eidx));
            }
        }

        // Populate curve edge spans and closed flags.
        for (pc, mapped) in pending_curves.iter().zip(curve_slot_to_cidx) {
            let Some((di, cidx)) = mapped else {
                continue;
            };
            let bucket_id = curve_edge_buckets_by_def[di][cidx.index()];
            let bucket = &curve_edge_buckets[bucket_id];
            let span = if bucket.is_empty() {
                Span::EMPTY
            } else if let Some(edge_bytes) =
                u64_from_index(bucket.len()).checked_mul(u64_from_index(size_of::<EdgeIdx>()))
            {
                if ctx.admit_optional(edge_bytes, 0, "skp curve edges").is_ok() {
                    let def = &mut self.model.definitions[di];
                    let span_start = def.curve_edges.len();
                    if let Some(span) = Span::from_usize(span_start, bucket.len()) {
                        def.curve_edges.extend_from_slice(bucket);
                        span
                    } else {
                        self.model.push_diagnostic(
                            DiagnosticKind::ResourceSkipped,
                            "curve edge index list exceeds u32 span",
                            (pc.entity_id != 0).then_some(pc.entity_id),
                        );
                        Span::EMPTY
                    }
                } else {
                    self.model.push_diagnostic(
                        DiagnosticKind::ResourceSkipped,
                        "curve edge index list exceeds decode budget",
                        (pc.entity_id != 0).then_some(pc.entity_id),
                    );
                    Span::EMPTY
                }
            } else {
                self.model.push_diagnostic(
                    DiagnosticKind::ResourceSkipped,
                    "curve edge index list byte size overflows",
                    (pc.entity_id != 0).then_some(pc.entity_id),
                );
                Span::EMPTY
            };
            let def = &mut self.model.definitions[di];
            let c = &mut def.curves[cidx.index()];
            c.edges = span;
        }

        // 3. Faces & loops.
        let pending_faces = std::mem::take(&mut self.pending_faces);
        for pf in pending_faces {
            let emap = &def_edge_maps[pf.def.index()];
            let front_material = self.resolve_material(pf.front_mat_id);
            let back_material = self.resolve_material(pf.back_mat_id);
            let layer = self.resolve_layer(pf.layer_id);
            let loop_start = self.model.definitions[pf.def.index()].loops.len();
            let mut loop_count = 0usize;
            let mut missing_outer = false;
            for (ordinal, raw_loop) in pf.loops.iter().enumerate() {
                let eu_start = self.model.definitions[pf.def.index()].edge_uses.len();
                let mut eu_count = 0usize;
                for use_rec in raw_loop {
                    let Some(&edge) = emap.get(&use_rec.edge_id) else {
                        self.model.push_diagnostic(
                            DiagnosticKind::DanglingReference,
                            "face loop references missing edge",
                            (pf.entity_id != 0).then_some(pf.entity_id),
                        );
                        continue;
                    };
                    let def = &mut self.model.definitions[pf.def.index()];
                    def.edge_uses.push(EdgeUse {
                        edge,
                        reversed: use_rec.reversed,
                    });
                    let Some(next) = eu_count.checked_add(1) else {
                        break;
                    };
                    eu_count = next;
                }
                if eu_count == 0 {
                    if ordinal == 0 {
                        missing_outer = true;
                        break;
                    }
                    continue;
                }
                let Some(eu_span) = Span::from_usize(eu_start, eu_count) else {
                    self.model.definitions[pf.def.index()]
                        .edge_uses
                        .truncate(eu_start);
                    self.model.push_diagnostic(
                        DiagnosticKind::ResourceSkipped,
                        "face loop edge-use arena exceeds u32 span",
                        (pf.entity_id != 0).then_some(pf.entity_id),
                    );
                    if ordinal == 0 {
                        missing_outer = true;
                        break;
                    }
                    continue;
                };
                let def = &mut self.model.definitions[pf.def.index()];
                def.loops.push(Loop { edge_uses: eu_span });
                let Some(next_loop) = loop_count.checked_add(1) else {
                    break;
                };
                loop_count = next_loop;
            }
            if missing_outer || loop_count == 0 {
                self.model.push_diagnostic(
                    DiagnosticKind::DanglingReference,
                    if missing_outer {
                        "face outer loop has no valid edges"
                    } else {
                        "face has no valid boundary loops"
                    },
                    (pf.entity_id != 0).then_some(pf.entity_id),
                );
                continue;
            }
            let Some(loop_span) = Span::from_usize(loop_start, loop_count) else {
                self.model.definitions[pf.def.index()]
                    .loops
                    .truncate(loop_start);
                self.model.push_diagnostic(
                    DiagnosticKind::ResourceSkipped,
                    "face loop arena exceeds u32 span",
                    (pf.entity_id != 0).then_some(pf.entity_id),
                );
                continue;
            };
            let def = &mut self.model.definitions[pf.def.index()];
            let [front_uv_opt, back_uv_opt] = pf.uv_mappings;
            let front_uv = front_uv_opt.and_then(|uv| {
                let idx = UvMappingIdx::from_usize(def.uv_mappings.len())?;
                def.uv_mappings.push(uv);
                Some(idx)
            });
            let back_uv = back_uv_opt.and_then(|uv| {
                let idx = UvMappingIdx::from_usize(def.uv_mappings.len())?;
                def.uv_mappings.push(uv);
                Some(idx)
            });
            let Some(fidx) = crate::model::FaceIdx::from_usize(def.faces.len()) else {
                continue;
            };
            def.faces.push(Face {
                entity_id: pf.entity_id,
                persistent_id: NonZeroU64::new(pf.entity_id),
                plane: pf.plane,
                loops: loop_span,
                front_material,
                back_material,
                front_uv,
                back_uv,
                layer,
                flags: pf.flags,
                attr_dicts: pf.attr_dicts,
            });
            if pf.entity_id != 0 {
                self.model
                    .index_entity(pf.entity_id, EntityRef::Face(pf.def, fidx));
            }
        }

        // 4. Instances.
        let pending_instances = std::mem::take(&mut self.pending_instances);
        for pi in pending_instances {
            let Some(EntityRef::Definition(def_idx)) = self.model.entity(pi.def_id) else {
                self.model.push_diagnostic(
                    DiagnosticKind::DanglingReference,
                    "instance references missing definition",
                    (pi.entity_id != 0).then_some(pi.entity_id),
                );
                continue;
            };
            let material = self.resolve_material(pi.mat_id);
            let layer = self.resolve_layer(pi.layer_id);
            let owner = &mut self.model.definitions[pi.owner.index()];
            let Some(iidx) = crate::model::InstanceIdx::from_usize(owner.instances.len()) else {
                continue;
            };
            owner.instances.push(Instance {
                entity_id: pi.entity_id,
                persistent_id: NonZeroU64::new(pi.entity_id),
                kind: pi.kind,
                definition: def_idx,
                raw_def_entity_id: Some(pi.def_id),
                transform: pi.transform,
                name: pi.name,
                guid: pi.guid,
                material,
                layer,
                flags: pi.flags,
                attr_dicts: pi.attr_dicts,
            });
            if pi.entity_id != 0 {
                self.model
                    .index_entity(pi.entity_id, EntityRef::Instance(pi.owner, iidx));
            }
        }

        // 5. Layers, scenes, annotations, styles, fonts.
        let pending_layers = std::mem::take(&mut self.pending_layers);
        for pl in pending_layers {
            let ls = pl.line_style_id.and_then(|id| match self.model.entity(id) {
                Some(EntityRef::LineStyle(idx)) => Some(idx),
                _ => None,
            });
            let layer = &mut self.model.layers[pl.layer.index()];
            layer.line_style = ls;
            layer.material = pl.material_idx;
        }
        let pending_folders = std::mem::take(&mut self.pending_layer_folders);
        for (fidx, layer_ids) in pending_folders {
            let mut resolved = Vec::new();
            if resolved.try_reserve(layer_ids.len()).is_err() {
                self.model.push_diagnostic(
                    DiagnosticKind::ResourceSkipped,
                    "layer folder member list allocation failed",
                    Some(self.model.layer_folders[fidx.index()].entity_id),
                );
                continue;
            }
            for lid in layer_ids {
                if let Some(lidx) = self.resolve_layer(Some(lid)) {
                    if let Some(existing) = self.model.layers[lidx.index()].folder {
                        if existing != fidx {
                            self.model.push_diagnostic(
                                DiagnosticKind::MalformedRecord,
                                format!("layer {lid} assigned to multiple folders; keeping first"),
                                Some(self.model.layer_folders[fidx.index()].entity_id),
                            );
                        }
                        continue;
                    }
                    resolved.push(lidx);
                    self.model.layers[lidx.index()].folder = Some(fidx);
                } else {
                    self.model.push_diagnostic(
                        DiagnosticKind::DanglingReference,
                        format!("layer folder references missing layer {lid}"),
                        Some(self.model.layer_folders[fidx.index()].entity_id),
                    );
                }
            }
            self.model.layer_folders[fidx.index()].layers = resolved;
        }
        self.model.active_layer = self.resolve_layer(self.pending_active_layer);
        self.model.active_scene =
            self.pending_active_scene
                .and_then(|id| match self.model.entity(id) {
                    Some(EntityRef::Scene(idx)) => Some(idx),
                    _ => None,
                });
        self.model.selected_style =
            self.pending_selected_style
                .and_then(|id| match self.model.entity(id) {
                    Some(EntityRef::Style(idx)) => Some(idx),
                    _ => None,
                });
        let pending_scenes = std::mem::take(&mut self.pending_scenes);
        for ps in pending_scenes {
            let sty = ps.style_id.and_then(|id| match self.model.entity(id) {
                Some(EntityRef::Style(idx)) => Some(idx),
                _ => None,
            });
            self.model.scenes[ps.scene.index()].style = sty;
        }
        let pending_texts = std::mem::take(&mut self.pending_texts);
        for pt in pending_texts {
            let font = self.resolve_font(pt.font_id);
            let mat = self.resolve_material(pt.mat_id);
            let layer = self.resolve_layer(pt.layer_id);
            let text = &mut self.model.definitions[pt.def.index()].texts[pt.idx];
            text.font = font;
            text.material = mat;
            text.layer = layer;
        }
        let pending_dims = std::mem::take(&mut self.pending_dims);
        for pd in pending_dims {
            let font = self.resolve_font(pd.font_id);
            let mat = self.resolve_material(pd.mat_id);
            let layer = self.resolve_layer(pd.layer_id);
            let dim = &mut self.model.definitions[pd.def.index()].dimensions[pd.idx];
            dim.font = font;
            dim.material = mat;
            dim.layer = layer;
        }
        let pending_guides = std::mem::take(&mut self.pending_guides);
        for pg in pending_guides {
            let layer = self.resolve_layer(pg.layer_id);
            let def = &mut self.model.definitions[pg.def.index()];
            if pg.is_line {
                def.guide_lines[pg.idx].layer = layer;
            } else {
                def.guide_points[pg.idx].layer = layer;
            }
        }
        let pending_sections = std::mem::take(&mut self.pending_sections);
        for ps in pending_sections {
            let layer = self.resolve_layer(ps.layer_id);
            self.model.definitions[ps.def.index()].section_planes[ps.idx].layer = layer;
        }
        let active_secs = std::mem::take(&mut self.pending_active_sections);
        for (def_idx, sec_id) in active_secs {
            if let Some(EntityRef::SectionPlane(sd, sidx)) = self.model.entity(sec_id) {
                if sd == def_idx {
                    let def = &mut self.model.definitions[def_idx.index()];
                    def.section_planes[sidx.index()].active = true;
                }
            }
        }
        Ok(())
    }

    /// Iterative 3-color DFS removing any instance back-edge that forms a
    /// component cycle.
    pub(super) fn eliminate_definition_cycles(
        &mut self,
        ctx: &DecodeContext<'_>,
    ) -> Result<(), CodecError> {
        let count = self.model.definitions.len();
        let mut color = ctx.alloc_filled(count, 0_u8, "skp.vff.cycle_color")?;
        let mut drop_edges: Vec<(usize, usize)> = Vec::new();
        for start in 0..count {
            if color[start] != 0 {
                continue;
            }
            let mut stack: Vec<(usize, usize)> = vec![(start, 0)];
            color[start] = 1;
            while let Some((node, next_i)) = stack.pop() {
                let len = self.model.definitions[node].instances.len();
                if next_i >= len {
                    color[node] = 2;
                    continue;
                }
                let next = next_i
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("skp cycle dfs index overflow"))?;
                stack.push((node, next));
                let target = self.model.definitions[node].instances[next_i]
                    .definition
                    .index();
                if color[target] == 1 {
                    let eid = self.model.definitions[node].instances[next_i].entity_id;
                    drop_edges.push((node, next_i));
                    self.model.push_diagnostic(
                        DiagnosticKind::CycleSkipped,
                        "component definition reference cycle skipped",
                        (eid != 0).then_some(eid),
                    );
                } else if color[target] == 0 {
                    color[target] = 1;
                    stack.push((target, 0));
                }
            }
        }
        let mut drop_by_node: HashMap<usize, Vec<usize>> = HashMap::new();
        for (node, inst_idx) in drop_edges {
            drop_by_node.entry(node).or_default().push(inst_idx);
        }
        for (node, indices) in drop_by_node {
            let insts = &mut self.model.definitions[node].instances;
            let mut drop_flags =
                ctx.alloc_filled(insts.len(), false, "skp.vff.cycle_drop_flags")?;
            for idx in indices {
                if let Some(flag) = drop_flags.get_mut(idx) {
                    *flag = true;
                }
            }
            let mut flags = drop_flags.into_iter();
            insts.retain(|_| matches!(flags.next(), Some(false) | None));
        }
        Ok(())
    }
}
