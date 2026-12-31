// SPDX-License-Identifier: Apache-2.0
//! Conversion of [`SkpModel`] planar faces, straight edges, curves, arcs, and
//! display flags into neutral CADIR B-rep topology and carriers.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

mod curves;
mod face;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet, HashSet};

use cadmpeg_core::decode::{u64_from_index, ArenaClass, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::brep::wire_body::WireBodyIds;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::analytic::LineCurve;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CoedgeId, CurveId, EdgeId, VertexId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::presentation::{PresentationItem, PresentationLayer};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::ParameterInterval;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::topology::edge_balance::SenseUses;
use cadmpeg_ir::topology::radial_rings;
use cadmpeg_ir::topology::shell_volume::ShellVolume;
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary,
    LoopRing, Point, Region, Sense, Shell, Vertex,
};

use self::curves::emit_support_curves;
use self::face::{prepare_face, PreparedEdge, PreparedFace};
use crate::ids;
use crate::loss::SkpLossCode;
use crate::model::{DefIdx, Definition, DrawFlags, EdgeIdx, SkpModel, VertexIdx, MM_PER_INCH};

/// Minimum edge length in millimetres admitted for a straight `LineCurve`.
const MIN_EDGE_LEN_MM: f64 = 1.0e-12;

/// Name assigned to the dedicated layer that hides individual faces or edges.
const HIDDEN_LAYER_NAME: &str = "Hidden Geometry";

/// Source attribute name storing non-default edge display flags.
const EDGE_DISPLAY_ATTR: &str = "skp.edge.display";

/// Bytes charged per estimated emitted topology entity.
const BYTES_PER_GEOM_ENTITY: u64 = 160;

/// Bytes charged per emitted edge display attribute.
const BYTES_PER_EDGE_ATTR: u64 = 96;

/// Summary of emitted geometry records.
#[derive(Debug, Default)]
pub(crate) struct GeometryOutput {
    pub(crate) faces: usize,
    pub(crate) edges: usize,
    pub(crate) solids: usize,
    pub(crate) sheets: usize,
    pub(crate) wires: usize,
}

/// Converts every definition's faces, edges, curves, arcs, isolated vertices,
/// and display attributes from `model` into `ir`.
pub(crate) fn emit(
    ctx: &DecodeContext<'_>,
    model: &SkpModel,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<GeometryOutput, CodecError> {
    let mut out = GeometryOutput::default();
    if ctx.container_only() || !ctx.depth().scope().holds(ArenaClass::Model) {
        return Ok(out);
    }
    let mut hidden_items: BTreeSet<InstanceTarget<PresentationItem>> = BTreeSet::new();

    let mut state = EmitState {
        hidden_items: &mut hidden_items,
        losses,
        out: &mut out,
    };

    for (raw_idx, def) in model.definitions.iter().enumerate() {
        let Some(def_idx) = DefIdx::from_usize(raw_idx) else {
            state.losses.push(
                SkpLossCode::GeometryRecordSkipped
                    .note("definition index exceeded u32 range; definition geometry skipped"),
            );
            continue;
        };
        let def_key = ids::definition_key(def_idx, def);
        emit_definition(ctx, def_key, def, ir, &mut state)?;
    }

    if !hidden_items.is_empty() {
        let layer_bytes = u64_from_index(hidden_items.len())
            .checked_mul(64)
            .ok_or_else(|| CodecError::Malformed("hidden layer byte count overflow".to_owned()))?;
        ctx.retain_bytes(layer_bytes, "skp hidden geometry layer")?;
        ctx.charge_entities(1, "skp hidden geometry layer")?;
        ir.model.presentation_layers.push(PresentationLayer {
            description: Some("Individually hidden SketchUp faces and edges".to_owned()),
            visible: Some(false),
            items: hidden_items,
            ..PresentationLayer::new(ids::hidden_layer_id(), HIDDEN_LAYER_NAME.to_owned())
        });
    }

    Ok(out)
}

struct DisjointSet {
    parent: Vec<usize>,
    rank: Vec<u8>,
}

impl DisjointSet {
    fn new(ctx: &DecodeContext<'_>, len: usize) -> Result<Self, CodecError> {
        let mut parent = ctx.alloc_filled(len, 0usize, "skp geometry dsu parents")?;
        for (i, slot) in parent.iter_mut().enumerate() {
            *slot = i;
        }
        Ok(Self {
            parent,
            rank: ctx.alloc_filled(len, 0u8, "skp geometry dsu ranks")?,
        })
    }

    fn find(&mut self, mut x: usize) -> usize {
        while self.parent[x] != x {
            let grand = self.parent[self.parent[x]];
            self.parent[x] = grand;
            x = grand;
        }
        x
    }

    fn union(&mut self, a: usize, b: usize) {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra == rb {
            return;
        }
        match self.rank[ra].cmp(&self.rank[rb]) {
            std::cmp::Ordering::Less => self.parent[ra] = rb,
            std::cmp::Ordering::Greater => self.parent[rb] = ra,
            std::cmp::Ordering::Equal => {
                self.parent[rb] = ra;
                if let Some(next) = self.rank[ra].checked_add(1) {
                    self.rank[ra] = next;
                }
            }
        }
    }
}

/// Compact CSR adjacency table mapping each edge index to its face uses.
struct EdgeFaceCsr {
    offsets: Vec<usize>,
    entries: Vec<(usize, bool)>,
}

impl EdgeFaceCsr {
    fn build(
        ctx: &DecodeContext<'_>,
        edge_count: usize,
        faces: &[PreparedFace],
    ) -> Result<Self, CodecError> {
        let mut counts = ctx.alloc_filled(edge_count, 0usize, "skp edge-face csr counts")?;
        for face in faces {
            for lp in &face.loops {
                for &(edge_idx, _) in &lp.coedges {
                    let count = &mut counts[edge_idx.index()];
                    *count = count.checked_add(1).ok_or_else(|| {
                        CodecError::Malformed("edge-face adjacency overflow".to_owned())
                    })?;
                }
            }
        }
        let offset_len = edge_count
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("edge-face offset overflow".to_owned()))?;
        let mut offsets = ctx.alloc_filled(offset_len, 0usize, "skp edge-face csr offsets")?;
        let mut cursor = ctx.alloc_filled(edge_count, 0usize, "skp edge-face csr cursor")?;
        let mut total = 0usize;
        for (ei, count) in counts.into_iter().enumerate() {
            offsets[ei] = total;
            cursor[ei] = total;
            total = total
                .checked_add(count)
                .ok_or_else(|| CodecError::Malformed("edge-face adjacency overflow".to_owned()))?;
        }
        offsets[edge_count] = total;
        let mut entries = ctx.alloc_filled(total, (0usize, false), "skp edge-face csr entries")?;
        for (fi, face) in faces.iter().enumerate() {
            for lp in &face.loops {
                for &(edge_idx, reversed) in &lp.coedges {
                    let slot = &mut cursor[edge_idx.index()];
                    entries[*slot] = (fi, reversed);
                    *slot = slot.checked_add(1).ok_or_else(|| {
                        CodecError::Malformed("edge-face cursor overflow".to_owned())
                    })?;
                }
            }
        }
        Ok(Self { offsets, entries })
    }

    fn uses(&self, edge_idx: usize) -> &[(usize, bool)] {
        let Some(start) = self.offsets.get(edge_idx).copied() else {
            return &[];
        };
        let Some(end) = edge_idx
            .checked_add(1)
            .and_then(|next| self.offsets.get(next).copied())
        else {
            return &[];
        };
        match self.entries.get(start..end) {
            Some(slice) => slice,
            None => &[],
        }
    }
}

struct DefEmitter<'a> {
    ctx: &'a DecodeContext<'a>,
    def_key: u64,
    def: &'a Definition,
    vertex_pts: Vec<Option<Point3>>,
    edges: Vec<Option<PreparedEdge>>,
    emitted_vertices: Vec<Option<VertexId>>,
    emitted_edges: Vec<Option<(EdgeId, CurveId)>>,
    hidden_items: &'a mut BTreeSet<InstanceTarget<PresentationItem>>,
    losses: &'a mut Vec<LossNote>,
}

impl DefEmitter<'_> {
    fn ensure_vertex(&mut self, v_idx: VertexIdx, ir: &mut CadIr) -> Option<VertexId> {
        let i = v_idx.index();
        if let Some(id) = &self.emitted_vertices[i] {
            return Some(id.clone());
        }
        let pos = self.vertex_pts[i]?;
        let finite = FinitePoint3::new(pos)?;
        let key = self.def.vertices[i].entity_id;
        let vid = ids::vertex_id(self.def_key, key);
        let pid = ids::point_id(self.def_key, key);
        ir.geometry
            .points
            .push(Point::new(pid.clone(), finite, None));
        ir.geometry.vertices.push(Vertex::new(vid.clone(), pid));
        self.emitted_vertices[i] = Some(vid.clone());
        Some(vid)
    }

    fn ensure_edge(
        &mut self,
        e_idx: EdgeIdx,
        ir: &mut CadIr,
        emit_edge_hidden_to_layer: bool,
        out: &mut GeometryOutput,
    ) -> Option<(EdgeId, CurveId)> {
        let i = e_idx.index();
        if let Some(pair) = &self.emitted_edges[i] {
            return Some(pair.clone());
        }
        let edge_geom = self.edges.get(i).and_then(Option::as_ref).copied()?;
        let start_id = self.ensure_vertex(edge_geom.start_v, ir)?;
        let end_id = self.ensure_vertex(edge_geom.end_v, ir)?;
        let start_pt = self.vertex_pts[edge_geom.start_v.index()]?;
        let line = LineCurve::try_new(start_pt, edge_geom.dir).ok()?;
        let interval = ParameterInterval::new([0.0, edge_geom.len_mm]).ok()?;
        let raw = &self.def.edges[i];
        let key = raw.entity_id;
        let eid = ids::edge_id(self.def_key, key);
        let cid = ids::curve_id(self.def_key, key);

        ir.geometry.curves.push(Curve::new(
            cid.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Line(line)),
        ));
        ir.geometry.edges.push(Edge {
            ends: Some(EdgeEnds::new(start_id, end_id)),
            ..Edge::new(eid.clone(), EdgeCarrier::Bounded(cid.clone(), interval))
        });
        if emit_edge_hidden_to_layer && raw.flags.is_hidden() {
            self.hidden_items
                .insert(PresentationItem::Edge { edge: eid.clone() }.into());
        }
        push_edge_display_attribute(self.def_key, key, raw.flags, &eid, ir);
        out.edges = out.edges.checked_add(1)?;
        let pair = (eid, cid);
        self.emitted_edges[i] = Some(pair.clone());
        Some(pair)
    }
}

fn push_edge_display_attribute(
    def_key: u64,
    edge_key: u64,
    flags: DrawFlags,
    edge_id: &EdgeId,
    ir: &mut CadIr,
) {
    let soft = flags.is_soft();
    let smooth = flags.is_smooth();
    let casts_shadows = flags.casts_shadows();
    // Omit zero-initialized default flags so lean models skip redundant attributes.
    let explicit_no_shadow = !casts_shadows && flags.bits() != 0;
    if !soft && !smooth && !explicit_no_shadow {
        return;
    }
    let scope = format!("edge-d{def_key}");
    ir.model.attributes.push(SourceAttribute {
        values: vec![
            Some(AttributeValue::Boolean(soft)),
            Some(AttributeValue::Boolean(smooth)),
            Some(AttributeValue::Boolean(casts_shadows)),
        ],
        ..SourceAttribute::new(
            ids::attribute_id(&scope, edge_key, "display"),
            AttributeTarget::Edge(edge_id.clone()).into(),
            EDGE_DISPLAY_ATTR.to_owned(),
        )
    });
}

struct EmitState<'a> {
    hidden_items: &'a mut BTreeSet<InstanceTarget<PresentationItem>>,
    losses: &'a mut Vec<LossNote>,
    out: &'a mut GeometryOutput,
}

fn emit_definition(
    ctx: &DecodeContext<'_>,
    def_key: u64,
    def: &Definition,
    ir: &mut CadIr,
    state: &mut EmitState<'_>,
) -> Result<(), CodecError> {
    let edge_entities = u64_from_index(def.edges.len())
        .checked_mul(2)
        .ok_or_else(|| CodecError::Malformed("edge entity estimate overflow".to_owned()))?;
    let face_entities = u64_from_index(def.faces.len())
        .checked_mul(2)
        .ok_or_else(|| CodecError::Malformed("face entity estimate overflow".to_owned()))?;
    let est_entities = u64_from_index(def.vertices.len())
        .checked_add(edge_entities)
        .and_then(|n| n.checked_add(face_entities))
        .ok_or_else(|| CodecError::Malformed("geometry entity estimate overflow".to_owned()))?;
    let est_bytes = est_entities
        .checked_mul(BYTES_PER_GEOM_ENTITY)
        .ok_or_else(|| CodecError::Malformed("geometry byte estimate overflow".to_owned()))?;
    ctx.charge_entities(est_entities, "skp definition geometry")?;
    ctx.retain_bytes(est_bytes, "skp definition geometry")?;

    let hidden_items = &mut *state.hidden_items;
    let losses = &mut *state.losses;
    let out = &mut *state.out;

    let mut vertex_pts = ctx.alloc_filled(def.vertices.len(), None, "skp vertex points")?;
    for (vi, v) in def.vertices.iter().enumerate() {
        let scaled = [
            v.pos[0] * MM_PER_INCH,
            v.pos[1] * MM_PER_INCH,
            v.pos[2] * MM_PER_INCH,
        ];
        if scaled.iter().all(|c| c.is_finite()) {
            vertex_pts[vi] = Some(Point3::new(scaled[0], scaled[1], scaled[2]));
        } else {
            losses.push(SkpLossCode::GeometryVertexInvalid.note(format!(
                "non-finite vertex coordinates skipped in definition {def_key} index {vi}"
            )));
        }
    }

    let mut edges = ctx.alloc_filled(def.edges.len(), None, "skp prepared edges")?;
    for (ei, e) in def.edges.iter().enumerate() {
        let Some(p0) = vertex_pts.get(e.start.index()).and_then(|p| *p) else {
            losses.push(SkpLossCode::GeometryEdgeDropped.note(format!(
                "edge {} in definition {def_key} references missing start vertex",
                e.entity_id
            )));
            continue;
        };
        let Some(p1) = vertex_pts.get(e.end.index()).and_then(|p| *p) else {
            losses.push(SkpLossCode::GeometryEdgeDropped.note(format!(
                "edge {} in definition {def_key} references missing end vertex",
                e.entity_id
            )));
            continue;
        };
        if e.start == e.end {
            losses.push(SkpLossCode::GeometryZeroLengthEdge.note(format!(
                "self-loop edge {} (index {ei}) in definition {def_key} skipped",
                e.entity_id
            )));
            continue;
        }
        let delta = p1.vector_from(p0);
        let len_mm = delta.norm();
        if !len_mm.is_finite() || len_mm <= MIN_EDGE_LEN_MM {
            losses.push(SkpLossCode::GeometryZeroLengthEdge.note(format!(
                "zero-length edge {} (index {ei}) in definition {def_key} skipped",
                e.entity_id
            )));
            continue;
        }
        let Some(dir) = delta.unit() else {
            losses.push(SkpLossCode::GeometryZeroLengthEdge.note(format!(
                "degenerate edge direction {} in definition {def_key} skipped",
                e.entity_id
            )));
            continue;
        };
        edges[ei] = Some(PreparedEdge {
            start_v: e.start,
            end_v: e.end,
            len_mm,
            dir,
        });
    }

    let mut prepared_faces = Vec::with_capacity(def.faces.len());
    for face in &def.faces {
        if let Some(pf) = prepare_face(def_key, face, def, &vertex_pts, &edges, losses) {
            prepared_faces.push(pf);
        }
    }

    let csr = EdgeFaceCsr::build(ctx, def.edges.len(), &prepared_faces)?;
    let mut dsu = DisjointSet::new(ctx, prepared_faces.len())?;
    for ei in 0..def.edges.len() {
        let uses = csr.uses(ei);
        if uses.len() >= 2 {
            let first = uses[0].0;
            for &(other, _) in &uses[1..] {
                dsu.union(first, other);
            }
        }
    }

    let mut comp_map: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for fi in 0..prepared_faces.len() {
        comp_map.entry(dsu.find(fi)).or_default().push(fi);
    }
    let mut components: Vec<(u64, usize, Vec<usize>)> = comp_map
        .into_values()
        .map(|indices| {
            let part_key = indices
                .iter()
                .map(|&fi| prepared_faces[fi].entity_id)
                .min()
                .unwrap_or(0);
            let tie_idx = indices[0];
            (part_key, tie_idx, indices)
        })
        .collect();
    components.sort_by_key(|&(part_key, tie_idx, _)| (part_key, tie_idx));

    let emitted_vertices = ctx.alloc_filled(def.vertices.len(), None, "skp emitted vertices")?;
    let emitted_edges = ctx.alloc_filled(def.edges.len(), None, "skp emitted edges")?;
    let mut emitter = DefEmitter {
        ctx,
        def_key,
        def,
        vertex_pts,
        edges,
        emitted_vertices,
        emitted_edges,
        hidden_items,
        losses,
    };
    let attrs_start = ir.model.attributes.len();
    let mut comp_seen_edges = HashSet::new();

    for (part_key, _, face_indices) in components {
        comp_seen_edges.clear();
        let mut is_closed_manifold = true;
        let mut any_dropped_inner = false;
        let mut all_hidden = true;
        for &fi in &face_indices {
            let pf = &prepared_faces[fi];
            any_dropped_inner |= pf.dropped_inner;
            all_hidden &= pf.hidden;
            for lp in &pf.loops {
                for &(e_idx, _) in &lp.coedges {
                    if comp_seen_edges.insert(e_idx.index()) {
                        let uses = csr.uses(e_idx.index()).iter();
                        let senses = uses.map(|&(_, reversed)| {
                            if reversed {
                                Sense::Reversed
                            } else {
                                Sense::Forward
                            }
                        });
                        if !senses.collect::<SenseUses>().once_each_way() {
                            is_closed_manifold = false;
                        }
                    }
                }
            }
        }

        let mut flip_solid = false;
        let mut kind = BodyKind::Sheet;
        if is_closed_manifold && !any_dropped_inner {
            let mut vol = ShellVolume::default();
            let mut ok = true;
            for &fi in &face_indices {
                let pf = &prepared_faces[fi];
                let rings: Vec<&[Point3]> =
                    pf.loops.iter().map(|lp| lp.points_mm.as_slice()).collect();
                if vol.add_face(&rings, None).is_none() {
                    ok = false;
                    break;
                }
            }
            if ok {
                if let Some(signed_vol) = vol.signed() {
                    kind = BodyKind::Solid;
                    if signed_vol < 0.0 {
                        flip_solid = true;
                        emitter
                            .losses
                            .push(SkpLossCode::GeometrySolidInverted.note(format!(
                                "closed manifold component {part_key} in definition {def_key} \
                                 had negative signed volume and was inverted outward"
                            )));
                    }
                }
            }
        }

        let b_id = ids::body_id(def_key, part_key);
        let r_id = ids::region_id(def_key, part_key);
        let s_id = ids::shell_id(def_key, part_key);

        ir.geometry.bodies.push(Body {
            visible: all_hidden.then_some(false),
            ..Body::new(b_id.clone(), kind)
        });
        ir.geometry
            .regions
            .push(Region::new(r_id.clone(), b_id, vec![s_id.clone()]));
        ir.geometry.shells.push(Shell::new(s_id.clone(), r_id));

        match kind {
            BodyKind::Solid => {
                out.solids = out
                    .solids
                    .checked_add(1)
                    .ok_or_else(|| CodecError::Malformed("solid body count overflow".to_owned()))?;
            }
            BodyKind::Sheet => {
                out.sheets = out
                    .sheets
                    .checked_add(1)
                    .ok_or_else(|| CodecError::Malformed("sheet body count overflow".to_owned()))?;
            }
            BodyKind::Wire => {
                out.wires = out
                    .wires
                    .checked_add(1)
                    .ok_or_else(|| CodecError::Malformed("wire body count overflow".to_owned()))?;
            }
            BodyKind::General => {}
        }

        let mut comp_coedges: Vec<Coedge> = Vec::new();
        for &fi in &face_indices {
            let pf = &prepared_faces[fi];
            let face_key = pf.entity_id;
            let f_id = ids::face_id(def_key, face_key);
            let surf_id = ids::surface_id(def_key, face_key);

            ir.geometry.surfaces.push(Surface::new(
                surf_id.clone(),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(pf.plane)),
            ));

            let mut loop_ids = Vec::with_capacity(pf.loops.len());
            for lp in &pf.loops {
                let l_id = ids::loop_id(def_key, face_key, lp.source_ordinal);
                let n_co = lp.coedges.len();
                let mut ring_coedge_ids: Vec<CoedgeId> = Vec::with_capacity(n_co);
                for co_ord in 0..n_co {
                    let (e_idx, raw_rev) = if flip_solid {
                        let rev_idx = n_co
                            .checked_sub(1)
                            .and_then(|last| last.checked_sub(co_ord))
                            .ok_or_else(|| {
                                CodecError::Malformed("coedge reverse index underflow".to_owned())
                            })?;
                        lp.coedges[rev_idx]
                    } else {
                        lp.coedges[co_ord]
                    };
                    let Some((e_id, _)) = emitter.ensure_edge(e_idx, ir, !all_hidden, out) else {
                        continue;
                    };
                    let ord_u32 = u32::try_from(co_ord).map_err(|_| {
                        CodecError::Malformed("coedge ordinal exceeds u32 range".to_owned())
                    })?;
                    let c_id = ids::coedge_id(def_key, face_key, lp.source_ordinal, ord_u32);
                    let reversed = if flip_solid { !raw_rev } else { raw_rev };
                    let sense = if reversed {
                        Sense::Reversed
                    } else {
                        Sense::Forward
                    };
                    comp_coedges.push(Coedge::new(
                        c_id.clone(),
                        l_id.clone(),
                        e_id,
                        c_id.clone(),
                        sense,
                    ));
                    ring_coedge_ids.push(c_id);
                }
                if let Ok(ring) = LoopRing::new(ring_coedge_ids, Vec::new()) {
                    ir.geometry.loops.push(Loop {
                        id: l_id.clone(),
                        face: f_id.clone(),
                        boundary: LoopBoundary::Ring(ring),
                    });
                    loop_ids.push(l_id);
                }
            }

            let face_loops = if pf.classified && !loop_ids.is_empty() {
                let outer = loop_ids.remove(0);
                FaceLoops::classified(outer, loop_ids)
            } else {
                FaceLoops::unspecified(loop_ids)
            };
            let sense = if flip_solid {
                Sense::Reversed
            } else {
                Sense::Forward
            };
            let tolerance = pf.tolerance_mm.and_then(PositiveLength::new);
            ir.geometry.faces.push(Face {
                tolerance,
                ..Face::new(f_id.clone(), s_id.clone(), surf_id, sense, face_loops)
            });
            if !all_hidden && pf.hidden {
                emitter
                    .hidden_items
                    .insert(PresentationItem::Face { face: f_id }.into());
            }
            out.faces = out
                .faces
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("face count overflow".to_owned()))?;
        }

        radial_rings::link(&mut comp_coedges);
        ir.geometry.coedges.extend(comp_coedges);
    }

    // Loose edges grouped by curve or ungrouped per definition.
    let mut curve_loose_edges: BTreeMap<u32, Vec<EdgeIdx>> = BTreeMap::new();
    let mut ungrouped_loose_edges: Vec<EdgeIdx> = Vec::new();
    for (ei, raw_edge) in def.edges.iter().enumerate() {
        if emitter.edges[ei].is_none() || !csr.uses(ei).is_empty() {
            continue;
        }
        let Some(e_idx) = EdgeIdx::from_usize(ei) else {
            continue;
        };
        if let Some(c_idx) = raw_edge.curve {
            curve_loose_edges.entry(c_idx.0).or_default().push(e_idx);
        } else {
            ungrouped_loose_edges.push(e_idx);
        }
    }

    let mut loose_groups: Vec<(u64, usize, Vec<EdgeIdx>)> = Vec::new();
    for (_, group) in curve_loose_edges {
        if !group.is_empty() {
            let min_eid = group
                .iter()
                .map(|idx| def.edges[idx.index()].entity_id)
                .min()
                .unwrap_or(0);
            let tie_idx = group[0].index();
            loose_groups.push((min_eid, tie_idx, group));
        }
    }
    if !ungrouped_loose_edges.is_empty() {
        let min_eid = ungrouped_loose_edges
            .iter()
            .map(|idx| def.edges[idx.index()].entity_id)
            .min()
            .unwrap_or(0);
        let tie_idx = ungrouped_loose_edges[0].index();
        loose_groups.push((min_eid, tie_idx, ungrouped_loose_edges));
    }
    loose_groups.sort_by_key(|&(key, tie_idx, _)| (key, tie_idx));

    for (part_key, _, group) in loose_groups {
        let all_hidden = group
            .iter()
            .all(|idx| def.edges[idx.index()].flags.is_hidden());
        let mut wire_edge_ids = Vec::with_capacity(group.len());
        for e_idx in &group {
            if let Some((e_id, _)) = emitter.ensure_edge(*e_idx, ir, !all_hidden, out) {
                wire_edge_ids.push(e_id);
            }
        }
        if wire_edge_ids.is_empty() {
            continue;
        }
        let b_id = ids::body_id(def_key, part_key);
        let r_id = ids::region_id(def_key, part_key);
        let s_id = ids::shell_id(def_key, part_key);
        if let Some(body) = ir.geometry.push_wire_body(
            WireBodyIds {
                body: b_id,
                region: r_id,
                shell: s_id,
            },
            wire_edge_ids,
            Vec::new(),
        ) {
            if all_hidden {
                body.visible = Some(false);
            }
            out.wires = out
                .wires
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("wire body count overflow".to_owned()))?;
        }
    }

    // Isolated vertices referenced by no emitted edge.
    let mut free_vertex_ids = Vec::new();
    let mut min_free_eid: Option<u64> = None;
    for (vi, raw_v) in def.vertices.iter().enumerate() {
        if emitter.emitted_vertices[vi].is_some() || emitter.vertex_pts[vi].is_none() {
            continue;
        }
        let Some(v_idx) = VertexIdx::from_usize(vi) else {
            continue;
        };
        if let Some(v_id) = emitter.ensure_vertex(v_idx, ir) {
            min_free_eid = Some(min_free_eid.map_or(raw_v.entity_id, |m| m.min(raw_v.entity_id)));
            free_vertex_ids.push(v_id);
        }
    }
    if let Some(part_key) = min_free_eid {
        let b_id = ids::body_id(def_key, part_key);
        let r_id = ids::region_id(def_key, part_key);
        let s_id = ids::shell_id(def_key, part_key);
        if ir
            .geometry
            .push_wire_body(
                WireBodyIds {
                    body: b_id,
                    region: r_id,
                    shell: s_id,
                },
                Vec::new(),
                free_vertex_ids,
            )
            .is_some()
        {
            out.wires = out
                .wires
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("wire body count overflow"))?;
        }
    }

    emit_support_curves(&mut emitter, ir)?;

    let attrs_added = ir
        .model
        .attributes
        .len()
        .checked_sub(attrs_start)
        .ok_or_else(|| CodecError::Malformed("edge attribute count underflow".to_owned()))?;
    if attrs_added > 0 {
        let count = u64_from_index(attrs_added);
        let bytes = count.checked_mul(BYTES_PER_EDGE_ATTR).ok_or_else(|| {
            CodecError::Malformed("edge attribute byte count overflow".to_owned())
        })?;
        emitter
            .ctx
            .charge_entities(count, "skp edge display attributes")?;
        emitter
            .ctx
            .retain_bytes(bytes, "skp edge display attributes")?;
    }

    Ok(())
}
