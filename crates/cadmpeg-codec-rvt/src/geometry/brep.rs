// SPDX-License-Identifier: Apache-2.0
//! Conversion of Revit `Geometry` B-rep records into exact CADIR solid/sheet
//! topology, surfaces, 3D line carriers, and parameter-space pcurves.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_ir::geometry::analytic::LineCurve;
use cadmpeg_ir::geometry::nurbs::{linear_knots, NurbsPoles};
use cadmpeg_ir::geometry::pcurve::{
    LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbs,
};
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::{BodyId, CoedgeId, EdgeId, FaceId, LoopId, SurfaceId, VertexId};
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FinitePoint3, IncreasingParameterInterval, PositiveLength};
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary,
    LoopRing, PcurveUse, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::units::COINCIDENCE_TOLERANCE;
use cadmpeg_ir::CadIr;

use crate::geometry::surfaces::{self, ConvertedSurface, RevitSurface};
use crate::ids::{self, DocKey};
use crate::loss::RvtLossCode;
use crate::reader::{GraphObject, ObjectGraph};
use crate::space::{self, FEET_TO_MM};
use crate::value::FieldValue;

/// Revit's internal vertex coincidence tolerance in feet (~0.1595 mm).
const REVIT_VERTEX_TOL_FT: f64 = 0.000_523_383_279_5;
const REVIT_VERTEX_TOL_MM: f64 = REVIT_VERTEX_TOL_FT * FEET_TO_MM;
const MIN_STRAIGHT_EDGE_MM: f64 = 1.0e-6;
const MIN_NORMAL_NORM: f64 = 1.0e-6;
const MIN_UV_SEGMENT_SQ: f64 = 1.0e-24;
const MIN_KNOT_STEP: f64 = 1.0e-12;
const MIN_LOOP_UV_AREA: f64 = 1.0e-12;

/// Sequential CADIR entity ordinal allocator scoped to one Revit element.
pub(crate) struct GeomAlloc {
    pub(crate) doc: DocKey,
    pub(crate) elem_id: u64,
    pub(crate) next_shell: u32,
    pub(crate) next_face: u32,
    pub(crate) next_surf: u32,
    pub(crate) next_edge: u32,
    pub(crate) next_curve: u32,
    pub(crate) next_vertex: u32,
    pub(crate) next_point: u32,
}

impl GeomAlloc {
    pub(crate) const fn new(doc: DocKey, elem_id: u64) -> Self {
        Self {
            doc,
            elem_id,
            next_shell: 0,
            next_face: 0,
            next_surf: 0,
            next_edge: 0,
            next_curve: 0,
            next_vertex: 0,
            next_point: 0,
        }
    }
}

/// Material/style reference carried by one emitted face.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FaceMaterialRef {
    pub(crate) render_style_id: Option<i64>,
    pub(crate) category_id: Option<i64>,
}

/// Statistics and ownership returned after converting one `Geometry` solid.
pub(crate) struct SolidEmitOutcome {
    pub(crate) body_id: BodyId,
    pub(crate) kind: BodyKind,
    pub(crate) face_count: usize,
    pub(crate) edge_count: usize,
    pub(crate) laminar_edge_count: usize,
    pub(crate) empty_trim_faces_skipped: usize,
    pub(crate) max_edge_gap_mm: f64,
    pub(crate) face_materials: Vec<(FaceId, FaceMaterialRef)>,
}

type LoopUvArea = (usize, f64, Vec<[f64; 2]>);

struct PreparedFace {
    face_flags: i64,
    revt_surf: RevitSurface,
    /// `None` for procedural helix-rail ruled surfaces, emitted directly when
    /// finalizing kept faces so unused constructions are never orphaned.
    conv_surf: Option<ConvertedSurface>,
    render_style_id: Option<i64>,
    category_id: Option<i64>,
    raw_loops: Vec<RawLoop>,
}

struct RawLoop {
    /// Ordered Revit edge indices and owning-face side (`0` or `1`).
    edges: Vec<(usize, usize)>,
}

struct WeldedPoint {
    pos_mm: [f64; 3],
    point_id: cadmpeg_ir::ids::PointId,
    vertex_id: VertexId,
    max_tol_mm: f64,
}

struct BuiltEdge {
    edge_id: EdgeId,
    /// Revit `m_firstAndLastEdgePnts[0]` and `[1]` positions in mm.
    end_pos_mm: [[f64; 3]; 2],
    start_vertex: VertexId,
    end_vertex: VertexId,
    start_vert_idx: usize,
    end_vert_idx: usize,
    gap_mm: f64,
    is_straight: bool,
    coedges: Vec<usize>,
}

#[derive(Clone)]
struct DraftCoedge {
    id: CoedgeId,
    owner_loop: LoopId,
    edge_idx: usize,
    sense: Sense,
    pcurve_use: Option<PcurveUse>,
    pcurve_matches_edge_dir: bool,
}

/// Converts one Revit `Geometry` node into a CADIR [`Body`] (`Solid` or
/// `Sheet`) with exact surfaces, shared edges, welded vertices, oriented
/// loops, pcurves, and 3D straight-edge line carriers.
pub(crate) fn emit_geometry_solid(
    alloc: &mut GeomAlloc,
    body_ordinal: u32,
    graph: &ObjectGraph,
    geom_idx: usize,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Option<SolidEmitOutcome> {
    let doc = alloc.doc;
    let elem_id = alloc.elem_id;
    let geom_obj = graph.objects.get(geom_idx)?;
    let face_ptrs = geom_obj.field("m_pFaces")?.as_array()?;
    if face_ptrs.is_empty() {
        return None;
    }

    let mut prepared_faces: Vec<PreparedFace> = Vec::new();
    let mut empty_trim_faces_skipped = 0_usize;

    for fp in face_ptrs {
        let Some(ptr) = fp.as_ptr() else {
            continue;
        };
        let Some(f_idx) = graph.follow(geom_idx, ptr) else {
            continue;
        };
        let Some(f_obj) = graph.objects.get(f_idx) else {
            continue;
        };
        // Split faces store distinct material regions in m_faceRegions.
        let region_indices = collect_face_regions(graph, f_idx, f_obj);
        let targets: Vec<(usize, Option<usize>)> = if region_indices.is_empty() {
            vec![(f_idx, None)]
        } else {
            region_indices
                .into_iter()
                .map(|ridx| (ridx, Some(f_idx)))
                .collect()
        };
        for (target_idx, fallback_parent) in targets {
            match prepare_face(graph, target_idx, fallback_parent, losses, elem_id) {
                FacePrep::Ok(pf) => {
                    prepared_faces.push(*pf);
                }
                FacePrep::EmptyTrim => {
                    empty_trim_faces_skipped += 1;
                }
                FacePrep::Drop => {}
            }
        }
    }

    if prepared_faces.is_empty() {
        losses.push(RvtLossCode::SolidMalformed.note(format!(
            "element {elem_id}: Geometry has no convertible trimmed faces"
        )));
        return None;
    }

    let body_id = ids::body_id(doc, elem_id, body_ordinal);
    let region_id = ids::region_id(doc, elem_id, body_ordinal);

    let mut vertices: Vec<WeldedPoint> = Vec::new();
    let mut vertex_grid: HashMap<(i64, i64, i64), Vec<usize>> = HashMap::new();
    let mut revt_edge_map: HashMap<usize, usize> = HashMap::new();
    let mut edges: Vec<BuiltEdge> = Vec::new();
    let mut draft_coedges: Vec<DraftCoedge> = Vec::new();
    let mut draft_loops: Vec<Loop> = Vec::new();
    let mut face_loop_ids: Vec<Vec<LoopId>> = vec![Vec::new(); prepared_faces.len()];
    let mut face_loop_uv_areas: Vec<Vec<LoopUvArea>> = vec![Vec::new(); prepared_faces.len()];
    let mut face_ids: Vec<FaceId> = Vec::with_capacity(prepared_faces.len());
    let mut surface_ids: Vec<SurfaceId> = Vec::with_capacity(prepared_faces.len());
    let mut face_ordinals: Vec<u32> = Vec::with_capacity(prepared_faces.len());
    let mut face_polys_mm: Vec<Vec<Vec<[f64; 3]>>> = vec![Vec::new(); prepared_faces.len()];
    let mut face_normal_flip_adjust: Vec<bool> = vec![false; prepared_faces.len()];
    let mut max_edge_gap_mm = 0.0_f64;

    // Assign stable face ordinals and surface ordinals first; surfaces are
    // emitted once kept faces are known so procedural carriers are never orphaned.
    for _ in &prepared_faces {
        let f_ord = alloc.next_face;
        alloc.next_face += 1;
        let s_ord = alloc.next_surf;
        alloc.next_surf += 1;
        face_ordinals.push(f_ord);
        face_ids.push(ids::face_id(doc, elem_id, f_ord));
        surface_ids.push(ids::surface_id(doc, elem_id, s_ord));
    }

    // Build loops, chain edges, weld vertices, emit coedges & pcurves.
    for (p_idx, pf) in prepared_faces.iter().enumerate() {
        let f_id = &face_ids[p_idx];
        let f_ord = face_ordinals[p_idx];
        let mut loop_ord = 0_u32;
        for raw_loop in &pf.raw_loops {
            let chained = match chain_loop_edges(graph, pf, raw_loop) {
                Some(c) if !c.is_empty() => c,
                _ => continue,
            };
            let loop_id = ids::loop_id(doc, elem_id, f_ord, loop_ord);
            let mut loop_coedges: Vec<CoedgeId> = Vec::with_capacity(chained.len());
            let mut poly3_mm: Vec<[f64; 3]> = Vec::new();
            let mut poly_uv: Vec<[f64; 2]> = Vec::new();
            for (ce_ord_usize, item) in chained.iter().enumerate() {
                let ce_ord = u32::try_from(ce_ord_usize).unwrap_or(0);
                let e_slot = *revt_edge_map.entry(item.revt_edge_idx).or_insert_with(|| {
                    let slot = edges.len();
                    let p0_mm = space::xyz_ft_to_mm(item.canonical_end0_ft);
                    let p1_mm = space::xyz_ft_to_mm(item.canonical_end1_ft);
                    let (v0_idx, d0) = weld_vertex(alloc, &mut vertices, &mut vertex_grid, p0_mm);
                    let (v1_idx, d1) = weld_vertex(alloc, &mut vertices, &mut vertex_grid, p1_mm);
                    vertices[v0_idx].max_tol_mm = vertices[v0_idx].max_tol_mm.max(d0);
                    vertices[v1_idx].max_tol_mm = vertices[v1_idx].max_tol_mm.max(d1);
                    let edge_ord = alloc.next_edge;
                    alloc.next_edge += 1;
                    edges.push(BuiltEdge {
                        edge_id: ids::edge_id(doc, elem_id, edge_ord),
                        end_pos_mm: [p0_mm, p1_mm],
                        start_vertex: vertices[v0_idx].vertex_id.clone(),
                        end_vertex: vertices[v1_idx].vertex_id.clone(),
                        start_vert_idx: v0_idx,
                        end_vert_idx: v1_idx,
                        gap_mm: d0.max(d1),
                        is_straight: matches!(pf.revt_surf, RevitSurface::Plane { .. })
                            && item.uv_pts.len() == 2,
                        coedges: Vec::new(),
                    });
                    slot
                });

                // Measure shared-face endpoint gap against the owning edge's
                // canonical endpoints.
                let edge_entry = &mut edges[e_slot];
                let my_0 = space::xyz_ft_to_mm(item.canonical_end0_ft);
                let my_1 = space::xyz_ft_to_mm(item.canonical_end1_ft);
                let g0 = dist3(my_0, edge_entry.end_pos_mm[0]);
                let g1 = dist3(my_1, edge_entry.end_pos_mm[1]);
                let edge_gap = g0.max(g1);
                if edge_gap > edge_entry.gap_mm {
                    edge_entry.gap_mm = edge_gap;
                }
                if edge_gap > max_edge_gap_mm {
                    max_edge_gap_mm = edge_gap;
                }
                vertices[edge_entry.start_vert_idx].max_tol_mm =
                    vertices[edge_entry.start_vert_idx].max_tol_mm.max(g0);
                vertices[edge_entry.end_vert_idx].max_tol_mm =
                    vertices[edge_entry.end_vert_idx].max_tol_mm.max(g1);
                if !matches!(pf.revt_surf, RevitSurface::Plane { .. }) || item.uv_pts.len() != 2 {
                    edge_entry.is_straight = false;
                }

                // Collect 3D samples for polygon volume/normal verification
                // and Revit `(u, v)` polyline points for geometric loop
                // orientation (outer CCW, holes CW relative to outward normal).
                let sample_count = if item.uv_pts.len() > 1 {
                    item.uv_pts.len() - 1
                } else {
                    0
                };
                if item.reversed {
                    for uv in item.uv_pts.iter().rev().take(sample_count) {
                        poly_uv.push(*uv);
                        if let Some(p_ft) = pf.revt_surf.eval_ft(*uv) {
                            poly3_mm.push(space::xyz_ft_to_mm(p_ft));
                        }
                    }
                } else {
                    for uv in item.uv_pts.iter().take(sample_count) {
                        poly_uv.push(*uv);
                        if let Some(p_ft) = pf.revt_surf.eval_ft(*uv) {
                            poly3_mm.push(space::xyz_ft_to_mm(p_ft));
                        }
                    }
                }

                // Build exact parameter-space pcurve in CADIR surface chart.
                let pcurve_use = emit_pcurve(alloc, f_ord, loop_ord, ce_ord, pf, &item.uv_pts, ir);
                let pcurve_matches_edge_dir =
                    dist3(my_0, edge_entry.end_pos_mm[0]) <= dist3(my_0, edge_entry.end_pos_mm[1]);
                let ce_id = ids::coedge_id(doc, elem_id, f_ord, loop_ord, ce_ord);
                let ce_idx = draft_coedges.len();
                let sense = if item.reversed {
                    Sense::Reversed
                } else {
                    Sense::Forward
                };
                draft_coedges.push(DraftCoedge {
                    id: ce_id.clone(),
                    owner_loop: loop_id.clone(),
                    edge_idx: e_slot,
                    sense,
                    pcurve_use,
                    pcurve_matches_edge_dir,
                });
                edges[e_slot].coedges.push(ce_idx);
                loop_coedges.push(ce_id);
            }

            if loop_coedges.is_empty() {
                continue;
            }
            if let Ok(ring) = LoopRing::new(loop_coedges, Vec::new()) {
                let draft_li = draft_loops.len();
                draft_loops.push(Loop {
                    id: loop_id.clone(),
                    face: f_id.clone(),
                    boundary: LoopBoundary::Ring(ring),
                });
                face_loop_ids[p_idx].push(loop_id);
                let uv_area = signed_uv_area(&poly_uv);
                face_loop_uv_areas[p_idx].push((draft_li, uv_area, poly_uv));
                if poly3_mm.len() >= 3 {
                    face_polys_mm[p_idx].push(poly3_mm);
                }
                loop_ord += 1;
            }
        }
    }

    // Keep only faces that kept at least one valid loop.
    let mut kept_faces = 0_usize;
    let mut face_materials = Vec::new();
    let mut laminar_edge_count = 0_usize;
    for be in &edges {
        if be.coedges.len() == 1 {
            laminar_edge_count += 1;
        }
    }
    let body_kind = if laminar_edge_count == 0 && !edges.is_empty() {
        BodyKind::Solid
    } else {
        BodyKind::Sheet
    };

    // Check signed volume on closed shells using loop winding aligned with
    // the Revit face normal.
    if body_kind == BodyKind::Solid {
        let mut vol = 0.0_f64;
        for (p_idx, pf) in prepared_faces.iter().enumerate() {
            let face_flip = (pf.face_flags & 2) != 0;
            let sn = pf.raw_loops.first().and_then(|l| {
                let &(ei, side) = l.edges.first()?;
                let (uv0, _) = read_edge_uv_endpoints(graph, ei, side)?;
                pf.revt_surf.eval_normal(uv0, face_flip)
            });
            for poly in &face_polys_mm[p_idx] {
                if poly.len() < 3 {
                    continue;
                }
                let flip_tri = match sn {
                    Some(n) => {
                        let pn = polygon_normal(poly);
                        norm3(pn) > MIN_NORMAL_NORM && dot3(pn, n) < 0.0
                    }
                    None => false,
                };
                let p0 = poly[0];
                for k in 1..poly.len() - 1 {
                    let v = if flip_tri {
                        signed_tet_vol(p0, poly[k + 1], poly[k])
                    } else {
                        signed_tet_vol(p0, poly[k], poly[k + 1])
                    };
                    vol += v;
                }
            }
        }
        if vol < 0.0 {
            face_normal_flip_adjust.fill(true);
        }
    }

    // Emit points and vertices (with exact tolerances where needed).
    for wp in &vertices {
        let Some(fp) = FinitePoint3::new(Point3::new(wp.pos_mm[0], wp.pos_mm[1], wp.pos_mm[2]))
        else {
            continue;
        };
        ir.geometry
            .points
            .push(Point::new(wp.point_id.clone(), fp, None));
        let mut vert = Vertex::new(wp.vertex_id.clone(), wp.point_id.clone());
        if wp.max_tol_mm > COINCIDENCE_TOLERANCE {
            vert.tolerance = PositiveLength::new(wp.max_tol_mm.min(REVIT_VERTEX_TOL_MM * 2.0));
        }
        ir.geometry.vertices.push(vert);
    }

    // Emit edges (with exact LineCurve carrier when straight across both faces).
    for be in &edges {
        let carrier = if be.is_straight {
            let p0 = be.end_pos_mm[0];
            let p1 = be.end_pos_mm[1];
            let d = sub3(p1, p0);
            let len = norm3(d);
            if len.is_finite() && len > MIN_STRAIGHT_EDGE_MM {
                if let Some(dir) = space::unit_dir(d) {
                    if let Ok(line) = LineCurve::try_new(Point3::new(p0[0], p0[1], p0[2]), dir) {
                        let cv_id = ids::curve_id(doc, elem_id, alloc.next_curve);
                        alloc.next_curve += 1;
                        let mut cv = Curve::new(
                            cv_id.clone(),
                            CurveGeometry::Solved(SolvedCurveGeometry::Line(line)),
                        );
                        cv.parameter_range = IncreasingParameterInterval::new([0.0, len]);
                        ir.geometry.curves.push(cv);
                        EdgeCarrier::new(Some(cv_id), Some([0.0, len])).unwrap_or(EdgeCarrier::Free)
                    } else {
                        EdgeCarrier::Free
                    }
                } else {
                    EdgeCarrier::Free
                }
            } else {
                EdgeCarrier::Free
            }
        } else {
            EdgeCarrier::Free
        };
        let mut edge = Edge::new(be.edge_id.clone(), carrier);
        edge.ends = Some(EdgeEnds::new(
            be.start_vertex.clone(),
            be.end_vertex.clone(),
        ));
        if be.gap_mm > COINCIDENCE_TOLERANCE {
            edge.tolerance = PositiveLength::new(be.gap_mm.min(REVIT_VERTEX_TOL_MM * 2.0));
        }
        ir.geometry.edges.push(edge);
    }

    // Emit coedges with radial_next cycling around each shared edge.
    let mut radial_next_for: Vec<CoedgeId> = draft_coedges.iter().map(|c| c.id.clone()).collect();
    for be in &edges {
        let n = be.coedges.len();
        if n >= 2 {
            for k in 0..n {
                let cur = be.coedges[k];
                let nxt = be.coedges[(k + 1) % n];
                radial_next_for[cur] = draft_coedges[nxt].id.clone();
            }
        }
    }
    // Orient every loop from its own face's geometry: signed area in the
    // face's `(u, v)` parameter space compared with the finalized outward
    // normal. Nesting depth determines outer (even -> CCW) vs hole (odd -> CW),
    // so disjoint multi-region faces keep every outer loop CCW.
    {
        let mut flip_loop: Vec<bool> = vec![false; draft_loops.len()];
        for (p_idx, pf) in prepared_faces.iter().enumerate() {
            let loops = &face_loop_uv_areas[p_idx];
            if loops.is_empty() {
                continue;
            }
            let face_flip = (pf.face_flags & 2) != 0;
            // `eval_normal` flips `cross(dS/du, dS/dv)` when `(!orient_flag) ^ face_flip`.
            let flip_outward =
                (!pf.revt_surf.orient_flag()) ^ face_flip ^ face_normal_flip_adjust[p_idx];
            for (i, &(draft_li, area_uv, ref poly_i)) in loops.iter().enumerate() {
                if !area_uv.is_finite() || area_uv.abs() <= MIN_LOOP_UV_AREA || poly_i.is_empty() {
                    continue;
                }
                let probe = poly_i[0];
                let mut depth = 0_usize;
                for (j, &(_, other_area, ref poly_j)) in loops.iter().enumerate() {
                    if i == j || other_area.abs() <= area_uv.abs() {
                        continue;
                    }
                    if point_in_uv_poly(probe, poly_j) {
                        depth += 1;
                    }
                }
                let is_outer = depth.is_multiple_of(2);
                let want_positive = is_outer != flip_outward;
                if (area_uv > 0.0) != want_positive {
                    flip_loop[draft_li] = true;
                }
            }
        }
        let loop_idx_by_id: HashMap<LoopId, usize> = draft_loops
            .iter()
            .enumerate()
            .map(|(li, lp)| (lp.id.clone(), li))
            .collect();
        for (li, lp) in draft_loops.iter_mut().enumerate() {
            if !flip_loop[li] {
                continue;
            }
            if let LoopBoundary::Ring(ref ring) = lp.boundary {
                let rev: Vec<CoedgeId> = ring.coedges().iter().rev().cloned().collect();
                if let Ok(new_ring) = LoopRing::new(rev, Vec::new()) {
                    lp.boundary = LoopBoundary::Ring(new_ring);
                }
            }
        }
        for dc in &mut draft_coedges {
            if let Some(&li) = loop_idx_by_id.get(&dc.owner_loop) {
                if flip_loop[li] {
                    dc.sense = match dc.sense {
                        Sense::Forward => Sense::Reversed,
                        Sense::Reversed => Sense::Forward,
                    };
                }
            }
        }
    }

    for (idx, dc) in draft_coedges.iter().cloned().enumerate() {
        let mut coedge = Coedge::new(
            dc.id,
            dc.owner_loop,
            edges[dc.edge_idx].edge_id.clone(),
            radial_next_for[idx].clone(),
            dc.sense,
        );
        if let Some(pu) = dc.pcurve_use {
            let against = (dc.sense == Sense::Reversed) == dc.pcurve_matches_edge_dir;
            let aligned = PcurveUse::over(pu.pcurve.clone(), [0.0, 1.0], against).unwrap_or(pu);
            coedge.pcurves.push(aligned);
        }
        ir.geometry.coedges.push(coedge);
    }

    for lp in draft_loops {
        ir.geometry.loops.push(lp);
    }

    // Group kept faces into connected components across shared edges and
    // shared vertices so every emitted shell is face-connected.
    let kept_indices: Vec<usize> = (0..prepared_faces.len())
        .filter(|&i| !face_loop_ids[i].is_empty())
        .collect();
    if kept_indices.is_empty() {
        losses.push(RvtLossCode::SolidMalformed.note(format!(
            "element {elem_id}: Geometry produced no valid loops"
        )));
        return None;
    }
    let mut face_slot_by_id: HashMap<&str, usize> = HashMap::with_capacity(kept_indices.len());
    for (slot, &p_idx) in kept_indices.iter().enumerate() {
        face_slot_by_id.insert(face_ids[p_idx].as_str(), slot);
    }
    let mut loop_face_slot: HashMap<&str, usize> = HashMap::new();
    for &p_idx in &kept_indices {
        if let Some(&slot) = face_slot_by_id.get(face_ids[p_idx].as_str()) {
            for lid in &face_loop_ids[p_idx] {
                loop_face_slot.insert(lid.as_str(), slot);
            }
        }
    }
    let n_kept = kept_indices.len();
    let mut parent: Vec<usize> = (0..n_kept).collect();
    let uf_union = |parent: &mut [usize], a: usize, b: usize| {
        let ra = uf_find(parent, a);
        let rb = uf_find(parent, b);
        if ra != rb {
            parent[rb] = ra;
        }
    };
    let mut vert_first_face: HashMap<usize, usize> = HashMap::new();
    for be in &edges {
        let mut first_slot: Option<usize> = None;
        for &ce_idx in &be.coedges {
            if let Some(&slot) = loop_face_slot.get(draft_coedges[ce_idx].owner_loop.as_str()) {
                match first_slot {
                    None => first_slot = Some(slot),
                    Some(prev) => uf_union(&mut parent, prev, slot),
                }
                for v_idx in [be.start_vert_idx, be.end_vert_idx] {
                    if let Some(&other) = vert_first_face.get(&v_idx) {
                        uf_union(&mut parent, other, slot);
                    } else {
                        vert_first_face.insert(v_idx, slot);
                    }
                }
            }
        }
    }
    let mut comp_shell_id: BTreeMap<usize, cadmpeg_ir::ids::ShellId> = BTreeMap::new();
    let mut shell_ids_out: Vec<cadmpeg_ir::ids::ShellId> = Vec::new();
    for (slot, &p_idx) in kept_indices.iter().enumerate() {
        let root = uf_find(&mut parent, slot);
        let sid = comp_shell_id
            .entry(root)
            .or_insert_with(|| {
                let s_ord = alloc.next_shell;
                alloc.next_shell += 1;
                let s = ids::shell_id(doc, elem_id, s_ord);
                ir.geometry
                    .shells
                    .push(Shell::new(s.clone(), region_id.clone()));
                shell_ids_out.push(s.clone());
                s
            })
            .clone();
        let pf = &prepared_faces[p_idx];
        let surf_geom = if let Some(cs) = &pf.conv_surf {
            SurfaceGeometry::Solved(cs.geometry.clone())
        } else {
            match pf.revt_surf.emit_procedural_ruled(
                doc,
                elem_id,
                face_ordinals[p_idx],
                &mut alloc.next_curve,
                ir,
            ) {
                Ok(g) => g,
                Err(drop) => {
                    losses.push(RvtLossCode::SurfaceUnsupported.note(format!(
                        "element {elem_id}: {} conversion failed: {}",
                        drop.class_name, drop.reason
                    )));
                    continue;
                }
            }
        };
        ir.geometry
            .surfaces
            .push(Surface::new(surface_ids[p_idx].clone(), surf_geom));
        let loops = std::mem::take(&mut face_loop_ids[p_idx]);
        let face_flip = (pf.face_flags & 2) != 0;
        let surf_flip = pf.conv_surf.as_ref().is_some_and(|cs| cs.flip_normal);
        let eff_flip =
            (!pf.revt_surf.orient_flag()) ^ face_flip ^ surf_flip ^ face_normal_flip_adjust[p_idx];
        let sense = if eff_flip {
            Sense::Reversed
        } else {
            Sense::Forward
        };
        let f_id = face_ids[p_idx].clone();
        let face = Face::new(
            f_id.clone(),
            sid,
            surface_ids[p_idx].clone(),
            sense,
            FaceLoops::unspecified(loops),
        );
        ir.geometry.faces.push(face);
        face_materials.push((
            f_id,
            FaceMaterialRef {
                render_style_id: pf.render_style_id,
                category_id: pf.category_id,
            },
        ));
        kept_faces += 1;
    }

    ir.geometry
        .regions
        .push(Region::new(region_id, body_id.clone(), shell_ids_out));
    ir.geometry
        .bodies
        .push(Body::new(body_id.clone(), body_kind));

    Some(SolidEmitOutcome {
        body_id,
        kind: body_kind,
        face_count: kept_faces,
        edge_count: edges.len(),
        laminar_edge_count,
        empty_trim_faces_skipped,
        max_edge_gap_mm,
        face_materials,
    })
}

fn uf_find(parent: &mut [usize], mut x: usize) -> usize {
    while parent[x] != x {
        parent[x] = parent[parent[x]];
        x = parent[x];
    }
    x
}

fn signed_uv_area(poly: &[[f64; 2]]) -> f64 {
    let n = poly.len();
    if n < 3 {
        return 0.0;
    }
    let mut sum = 0.0_f64;
    for i in 0..n {
        let a = poly[i];
        let b = poly[(i + 1) % n];
        sum += a[0] * b[1] - b[0] * a[1];
    }
    0.5 * sum
}

fn point_in_uv_poly(pt: [f64; 2], poly: &[[f64; 2]]) -> bool {
    let n = poly.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    let mut prev = poly[n - 1];
    for &cur in poly {
        if ((cur[1] > pt[1]) != (prev[1] > pt[1]))
            && (pt[0] < (prev[0] - cur[0]) * (pt[1] - cur[1]) / (prev[1] - cur[1]) + cur[0])
        {
            inside = !inside;
        }
        prev = cur;
    }
    inside
}

enum FacePrep {
    Ok(Box<PreparedFace>),
    EmptyTrim,
    Drop,
}

fn collect_face_regions(graph: &ObjectGraph, f_idx: usize, f_obj: &GraphObject) -> Vec<usize> {
    let Some(arr) = f_obj.field("m_faceRegions").and_then(FieldValue::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in arr {
        if let Some(ptr) = item.as_ptr() {
            if let Some(ridx) = graph.follow(f_idx, ptr) {
                if graph
                    .objects
                    .get(ridx)
                    .is_some_and(|o| o.class_name.as_ref() == "Face")
                {
                    out.push(ridx);
                }
            }
        }
    }
    out
}

fn prepare_face(
    graph: &ObjectGraph,
    f_idx: usize,
    parent_face_idx: Option<usize>,
    losses: &mut Vec<LossNote>,
    elem_id: u64,
) -> FacePrep {
    let Some(f_obj) = graph.objects.get(f_idx) else {
        return FacePrep::Drop;
    };
    let first_loop_ptr = f_obj.field("m_pFirstLoop").and_then(FieldValue::as_ptr);
    let first_loop_idx = first_loop_ptr.and_then(|ptr| graph.follow(f_idx, ptr));
    let Some(fl_idx) = first_loop_idx else {
        let gflags = f_obj
            .field("m_GInfo")
            .and_then(|gi| gi.get("m_flags"))
            .and_then(FieldValue::as_i64)
            .unwrap_or(0);
        if (gflags & 0x8000) == 0 {
            losses.push(RvtLossCode::FaceBoundaryUnstated.note(format!(
                "element {elem_id}: face object {f_idx} has no trim loop"
            )));
        }
        return FacePrep::EmptyTrim;
    };

    let surf_idx = f_obj
        .field("m_pSurf")
        .and_then(FieldValue::as_ptr)
        .and_then(|p| graph.follow(f_idx, p))
        .or_else(|| {
            let pidx = parent_face_idx?;
            let pobj = graph.objects.get(pidx)?;
            pobj.field("m_pSurf")
                .and_then(FieldValue::as_ptr)
                .and_then(|p| graph.follow(pidx, p))
        });
    let Some(s_idx) = surf_idx else {
        losses.push(RvtLossCode::SurfaceUnsupported.note(format!(
            "element {elem_id}: face object {f_idx} has no surface pointer"
        )));
        return FacePrep::Drop;
    };

    let revt_surf = match surfaces::parse_surface(graph, s_idx) {
        Ok(s) => s,
        Err(drop) => {
            losses.push(RvtLossCode::SurfaceUnsupported.note(format!(
                "element {elem_id}: {} skipped: {}",
                drop.class_name, drop.reason
            )));
            return FacePrep::Drop;
        }
    };
    let conv_surf = if revt_surf.has_helix_rail() {
        if let Err(drop) = revt_surf.validate_helix_ruled() {
            losses.push(RvtLossCode::SurfaceUnsupported.note(format!(
                "element {elem_id}: {} conversion failed: {}",
                drop.class_name, drop.reason
            )));
            return FacePrep::Drop;
        }
        None
    } else {
        match revt_surf.to_cadir() {
            Ok(s) => Some(s),
            Err(drop) => {
                losses.push(RvtLossCode::SurfaceUnsupported.note(format!(
                    "element {elem_id}: {} conversion failed: {}",
                    drop.class_name, drop.reason
                )));
                return FacePrep::Drop;
            }
        }
    };

    let face_flags = f_obj
        .field("m_faceFlags_v9")
        .or_else(|| f_obj.field("m_faceFlags"))
        .and_then(FieldValue::as_i64)
        .unwrap_or(0);
    let render_style_id = f_obj
        .field("m_renderStyleId")
        .and_then(FieldValue::as_elem_id)
        .filter(|&id| id != -1);
    let category_id = f_obj
        .field("m_GInfo")
        .and_then(|gi| gi.get("m_categoryId"))
        .and_then(FieldValue::as_elem_id)
        .filter(|&id| id != -1);

    let mut raw_loops = Vec::new();
    let mut cur_loop = Some(fl_idx);
    let mut seen_loops = HashSet::new();
    while let Some(l_idx) = cur_loop {
        if !seen_loops.insert(l_idx) {
            break;
        }
        let Some(l_obj) = graph.objects.get(l_idx) else {
            break;
        };
        let edges = walk_loop_edges(graph, f_idx, parent_face_idx, l_idx, l_obj);
        if !edges.is_empty() {
            raw_loops.push(RawLoop { edges });
        }
        cur_loop = l_obj
            .field("m_nextLoop")
            .and_then(FieldValue::as_ptr)
            .and_then(|p| graph.follow(l_idx, p));
    }

    if raw_loops.is_empty() {
        return FacePrep::EmptyTrim;
    }

    FacePrep::Ok(Box::new(PreparedFace {
        face_flags,
        revt_surf,
        conv_surf,
        render_style_id,
        category_id,
        raw_loops,
    }))
}

fn walk_loop_edges(
    graph: &ObjectGraph,
    face_idx: usize,
    parent_face_idx: Option<usize>,
    loop_idx: usize,
    loop_obj: &GraphObject,
) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let Some(start_ptr) = loop_obj.field("m_next").and_then(FieldValue::as_ptr) else {
        return out;
    };
    let mut cur = follow_backref(graph, loop_idx, start_ptr, is_edge_object);
    let mut seen = HashSet::new();
    while let Some(e_idx) = cur {
        if !seen.insert(e_idx) {
            break;
        }
        let Some(e_obj) = graph.objects.get(e_idx) else {
            break;
        };
        if !is_edge_object(e_obj) {
            break;
        }
        let Some(pf_arr) = e_obj.field("m_pFace").and_then(FieldValue::as_array) else {
            break;
        };
        if pf_arr.len() != 2 {
            break;
        }
        let f0 = pf_arr[0]
            .as_ptr()
            .and_then(|p| follow_backref(graph, e_idx, p, is_face_object));
        let f1 = pf_arr[1]
            .as_ptr()
            .and_then(|p| follow_backref(graph, e_idx, p, is_face_object));
        let side = if f0 == Some(face_idx) || (parent_face_idx.is_some() && f0 == parent_face_idx) {
            0
        } else if f1 == Some(face_idx) || (parent_face_idx.is_some() && f1 == parent_face_idx) {
            1
        } else {
            break;
        };
        out.push((e_idx, side));
        let next_ptr = e_obj
            .field("m_next")
            .and_then(FieldValue::as_array)
            .and_then(|arr| arr.get(side))
            .and_then(FieldValue::as_ptr);
        cur = next_ptr.and_then(|p| follow_backref(graph, e_idx, p, is_edge_object));
    }
    out
}

fn follow_backref(
    graph: &ObjectGraph,
    src_idx: usize,
    ptr: crate::value::PtrRef,
    pred: impl Fn(&GraphObject) -> bool,
) -> Option<usize> {
    if ptr.is_null() {
        return None;
    }
    if let Some(target) = graph.follow(src_idx, ptr) {
        return graph
            .objects
            .get(target)
            .is_some_and(&pred)
            .then_some(target);
    }
    if ptr.class_tag.is_none() {
        return graph.by_token_where(ptr.token, pred);
    }
    None
}

struct ChainedEdge {
    revt_edge_idx: usize,
    reversed: bool,
    canonical_end0_ft: [f64; 3],
    canonical_end1_ft: [f64; 3],
    uv_pts: Vec<[f64; 2]>,
}

type EdgeChainRecord = (usize, Vec<[f64; 2]>, [f64; 3], [f64; 3]);

fn chain_loop_edges(
    graph: &ObjectGraph,
    pf: &PreparedFace,
    raw_loop: &RawLoop,
) -> Option<Vec<ChainedEdge>> {
    let mut records: Vec<EdgeChainRecord> = Vec::with_capacity(raw_loop.edges.len());
    for &(e_idx, side) in &raw_loop.edges {
        let uv_pts = read_edge_uv_polyline(graph, e_idx, side)?;
        if uv_pts.len() < 2 {
            continue;
        }
        let p0_ft = pf.revt_surf.eval_ft(uv_pts[0])?;
        let p1_ft = pf.revt_surf.eval_ft(*uv_pts.last()?)?;
        records.push((e_idx, uv_pts, p0_ft, p1_ft));
    }
    if records.is_empty() {
        return None;
    }
    if records.len() == 1 {
        let (e_idx, uv_pts, p0, p1) = records.remove(0);
        return Some(vec![ChainedEdge {
            revt_edge_idx: e_idx,
            reversed: false,
            canonical_end0_ft: p0,
            canonical_end1_ft: p1,
            uv_pts,
        }]);
    }
    // Try both orientations of the first edge and pick the one closing cleanly.
    let mut best: Option<(f64, Vec<ChainedEdge>)> = None;
    for rev0 in [false, true] {
        let mut chain = Vec::with_capacity(records.len());
        let (e0, uv0, p0a, p0b) = &records[0];
        let start = if rev0 { *p0b } else { *p0a };
        let mut tail = if rev0 { *p0a } else { *p0b };
        chain.push(ChainedEdge {
            revt_edge_idx: *e0,
            reversed: rev0,
            canonical_end0_ft: *p0a,
            canonical_end1_ft: *p0b,
            uv_pts: uv0.clone(),
        });
        let mut worst = 0.0_f64;
        for (ei, uvs, pa, pb) in &records[1..] {
            let da = dist3(*pa, tail);
            let db = dist3(*pb, tail);
            let rev = db < da;
            worst = worst.max(da.min(db));
            tail = if rev { *pa } else { *pb };
            chain.push(ChainedEdge {
                revt_edge_idx: *ei,
                reversed: rev,
                canonical_end0_ft: *pa,
                canonical_end1_ft: *pb,
                uv_pts: uvs.clone(),
            });
        }
        worst = worst.max(dist3(tail, start));
        if best.as_ref().is_none_or(|(b, _)| worst < *b) {
            best = Some((worst, chain));
        }
    }
    best.map(|(_, c)| c)
}

fn read_edge_uv_endpoints(
    graph: &ObjectGraph,
    edge_idx: usize,
    side: usize,
) -> Option<([f64; 2], [f64; 2])> {
    let e_obj = graph.objects.get(edge_idx)?;
    let ends = e_obj
        .field("m_firstAndLastEdgePnts")
        .and_then(FieldValue::as_array)?;
    if ends.len() != 2 {
        return None;
    }
    Some((read_uv_pair(&ends[0], side)?, read_uv_pair(&ends[1], side)?))
}

fn read_edge_uv_polyline(
    graph: &ObjectGraph,
    edge_idx: usize,
    side: usize,
) -> Option<Vec<[f64; 2]>> {
    let e_obj = graph.objects.get(edge_idx)?;
    let (uv0, uv1) = read_edge_uv_endpoints(graph, edge_idx, side)?;
    let mut pts = Vec::new();
    pts.push(uv0);
    if let Some(mid) = e_obj
        .field("m_interiorEdgePnts")
        .and_then(FieldValue::as_array)
    {
        for m in mid {
            if let Some(uv) = read_uv_pair(m, side) {
                pts.push(uv);
            }
        }
    }
    pts.push(uv1);
    Some(pts)
}

fn read_uv_pair(val: &FieldValue, side: usize) -> Option<[f64; 2]> {
    let uvs = val.get("uv")?.as_array()?;
    let pair = uvs.get(side)?.as_array()?;
    if pair.len() != 2 {
        return None;
    }
    let u = pair[0].as_f64()?;
    let v = pair[1].as_f64()?;
    (u.is_finite() && v.is_finite()).then_some([u, v])
}

fn emit_pcurve(
    alloc: &GeomAlloc,
    face_ord: u32,
    loop_ord: u32,
    ce_ord: u32,
    pf: &PreparedFace,
    uv_pts_rvt: &[[f64; 2]],
    ir: &mut CadIr,
) -> Option<PcurveUse> {
    if uv_pts_rvt.len() < 2 {
        return None;
    }
    let conv_surf = pf.conv_surf.as_ref()?;
    let mapped: Vec<Point2> = conv_surf
        .param_map
        .map_uv_polyline(&pf.revt_surf, &conv_surf.geometry, uv_pts_rvt)
        .into_iter()
        .map(|m| Point2::new(m[0], m[1]))
        .collect();
    if mapped.iter().any(|p| !p.u.is_finite() || !p.v.is_finite()) {
        return None;
    }
    let geom = if mapped.len() == 2 {
        let p0 = mapped[0];
        let p1 = mapped[1];
        let du = p1.u - p0.u;
        let dv = p1.v - p0.v;
        if du * du + dv * dv <= MIN_UV_SEGMENT_SQ {
            return None;
        }
        let line = LinePcurve::try_new(p0, Point2::new(du, dv)).ok()?;
        PcurveGeometry::Line(line)
    } else {
        let mut s = vec![0.0_f64];
        let mut total = 0.0_f64;
        for pair in mapped.windows(2) {
            total += libm::hypot(pair[1].u - pair[0].u, pair[1].v - pair[0].v).max(MIN_KNOT_STEP);
            s.push(total);
        }
        let knots = linear_knots(s.into_iter().map(|v| v / total));
        let nurbs =
            PcurveNurbs::new(1, knots, NurbsPoles::Polynomial { points: mapped }, false).ok()?;
        PcurveGeometry::Nurbs { nurbs }
    };
    let pc_id = ids::pcurve_id(alloc.doc, alloc.elem_id, face_ord, loop_ord, ce_ord);
    ir.geometry.pcurves.push(Pcurve {
        id: pc_id.clone(),
        geometry: geom,
        metadata: PcurveMetadata::default(),
    });
    PcurveUse::over(pc_id, [0.0, 1.0], false).ok()
}

fn weld_cell(pos_mm: [f64; 3]) -> Option<(i64, i64, i64)> {
    let inv = 1.0 / REVIT_VERTEX_TOL_MM;
    let cx = cadmpeg_core::convert::truncate_f64_to_i64((pos_mm[0] * inv).floor())?;
    let cy = cadmpeg_core::convert::truncate_f64_to_i64((pos_mm[1] * inv).floor())?;
    let cz = cadmpeg_core::convert::truncate_f64_to_i64((pos_mm[2] * inv).floor())?;
    Some((cx, cy, cz))
}

fn weld_vertex(
    alloc: &mut GeomAlloc,
    vertices: &mut Vec<WeldedPoint>,
    grid: &mut HashMap<(i64, i64, i64), Vec<usize>>,
    pos_mm: [f64; 3],
) -> (usize, f64) {
    let cell = weld_cell(pos_mm);
    let mut best: Option<(usize, f64)> = None;
    if let Some((cx, cy, cz)) = cell {
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    let (Some(nx), Some(ny), Some(nz)) =
                        (cx.checked_add(dx), cy.checked_add(dy), cz.checked_add(dz))
                    else {
                        continue;
                    };
                    let Some(bucket) = grid.get(&(nx, ny, nz)) else {
                        continue;
                    };
                    for &idx in bucket {
                        let d = dist3(vertices[idx].pos_mm, pos_mm);
                        if d <= REVIT_VERTEX_TOL_MM && best.as_ref().is_none_or(|(_, bd)| d < *bd) {
                            best = Some((idx, d));
                        }
                    }
                }
            }
        }
    } else {
        for (idx, existing) in vertices.iter().enumerate() {
            let d = dist3(existing.pos_mm, pos_mm);
            if d <= REVIT_VERTEX_TOL_MM && best.as_ref().is_none_or(|(_, bd)| d < *bd) {
                best = Some((idx, d));
            }
        }
    }
    if let Some(hit) = best {
        return hit;
    }
    let pid = ids::point_id(alloc.doc, alloc.elem_id, alloc.next_point);
    alloc.next_point += 1;
    let vid = ids::vertex_id(alloc.doc, alloc.elem_id, alloc.next_vertex);
    alloc.next_vertex += 1;
    let idx = vertices.len();
    vertices.push(WeldedPoint {
        pos_mm,
        point_id: pid,
        vertex_id: vid,
        max_tol_mm: 0.0,
    });
    if let Some(key) = cell {
        grid.entry(key).or_default().push(idx);
    }
    (idx, 0.0)
}

#[inline]
fn is_edge_object(obj: &GraphObject) -> bool {
    obj.class_name.as_ref() == "Edge"
}

#[inline]
fn is_face_object(obj: &GraphObject) -> bool {
    obj.class_name.as_ref() == "Face"
}

fn polygon_normal(pts: &[[f64; 3]]) -> [f64; 3] {
    let mut nx = 0.0;
    let mut ny = 0.0;
    let mut nz = 0.0;
    for i in 0..pts.len() {
        let a = pts[i];
        let b = pts[(i + 1) % pts.len()];
        nx += (a[1] - b[1]) * (a[2] + b[2]);
        ny += (a[2] - b[2]) * (a[0] + b[0]);
        nz += (a[0] - b[0]) * (a[1] + b[1]);
    }
    [nx, ny, nz]
}

#[inline]
fn signed_tet_vol(a: [f64; 3], b: [f64; 3], c: [f64; 3]) -> f64 {
    (a[0] * (b[1] * c[2] - b[2] * c[1])
        + a[1] * (b[2] * c[0] - b[0] * c[2])
        + a[2] * (b[0] * c[1] - b[1] * c[0]))
        / 6.0
}

#[inline]
fn sub3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

#[inline]
fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[inline]
fn norm3(v: [f64; 3]) -> f64 {
    libm::sqrt(dot3(v, v))
}

#[inline]
fn dist3(a: [f64; 3], b: [f64; 3]) -> f64 {
    norm3(sub3(a, b))
}
