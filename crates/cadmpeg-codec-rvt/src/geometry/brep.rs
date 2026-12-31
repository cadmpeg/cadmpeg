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
use cadmpeg_ir::topology::edge_balance::SenseUses;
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
/// Maximum allowed endpoint gap in feet between consecutive edges in a closed
/// loop (twice Revit's vertex coincidence tolerance).
const LOOP_GAP_TOL_FT: f64 = REVIT_VERTEX_TOL_FT * 2.0;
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
type FaceLoopSegments = Vec<Option<Vec<LoopSegment>>>;

struct PreparedFace {
    face_flags: i64,
    revt_surf: RevitSurface,
    /// `None` for procedural helix-rail ruled surfaces, emitted directly when
    /// finalizing kept faces so unused constructions are never orphaned.
    conv_surf: Option<ConvertedSurface>,
    render_style_id: Option<i64>,
    category_id: Option<i64>,
    raw_loops: Vec<RawLoop>,
    /// Set when at least one loop on this face was dropped or truncated while
    /// another loop survived.
    dropped_loop: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum EdgeKey {
    Original(usize),
    Split(usize, u32),
}

#[derive(Clone)]
struct LoopEdgeRef {
    /// Revit edge object index in `ObjectGraph`.
    revt_edge_idx: usize,
    /// Owning-face side (`0` or `1`) on that Revit edge.
    side: usize,
    /// For a validated region outer edge, maps onto a parent boundary edge:
    /// `(parent_edge_idx, forward_on_parent, t_lo, t_hi)`.
    parent_span: Option<(usize, bool, f64, f64)>,
}

struct RawLoop {
    edges: Vec<LoopEdgeRef>,
}

struct LoopSegment {
    edge_key: EdgeKey,
    canonical_end0_ft: [f64; 3],
    canonical_end1_ft: [f64; 3],
    uv_pts: Vec<[f64; 2]>,
}

enum FaceGroup {
    Whole(Box<PreparedFace>),
    Split {
        source_face_idx: usize,
        parent: Box<PreparedFace>,
        regions: Vec<PreparedFace>,
        splits: HashMap<usize, Vec<f64>>,
    },
}

struct ParentEdgeInfo {
    revt_edge_idx: usize,
    p0_ft: [f64; 3],
    p1_ft: [f64; 3],
    len_ft: f64,
    intervals: Vec<(f64, f64)>,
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
    let Some(geom_obj) = graph.objects.get(geom_idx) else {
        losses.push(RvtLossCode::SolidMalformed.note(format!(
            "element {elem_id}: Geometry object {geom_idx} is missing"
        )));
        return None;
    };
    let Some(face_ptrs) = geom_obj.field("m_pFaces").and_then(FieldValue::as_array) else {
        losses.push(RvtLossCode::SolidMalformed.note(format!(
            "element {elem_id}: Geometry object {geom_idx} lacks m_pFaces array"
        )));
        return None;
    };
    if face_ptrs.is_empty() {
        return None;
    }

    let mut face_groups: Vec<FaceGroup> = Vec::new();
    let mut empty_trim_faces_skipped = 0_usize;
    let mut dropped_boundary = false;

    for fp in face_ptrs {
        let Some(ptr) = fp.as_ptr() else {
            dropped_boundary = true;
            losses.push(RvtLossCode::SolidMalformed.note(format!(
                "element {elem_id}: Geometry m_pFaces contains a non-pointer entry"
            )));
            continue;
        };
        if ptr.is_null() {
            continue;
        }
        let Some(f_idx) = graph.follow(geom_idx, ptr) else {
            dropped_boundary = true;
            losses.push(RvtLossCode::SolidMalformed.note(format!(
                "element {elem_id}: Geometry face pointer token {} could not be resolved",
                ptr.token
            )));
            continue;
        };
        let Some(f_obj) = graph.objects.get(f_idx) else {
            dropped_boundary = true;
            losses.push(RvtLossCode::SolidMalformed.note(format!(
                "element {elem_id}: Geometry face object {f_idx} is missing"
            )));
            continue;
        };
        // Split faces store painted material sub-regions in m_faceRegions;
        // verify they partition the parent face conformally before replacing it.
        let (region_indices, bad_region_entry) = collect_face_regions(graph, f_idx, f_obj);
        if bad_region_entry {
            losses.push(RvtLossCode::FaceRegionsDropped.note(format!(
                "element {elem_id}: face object {f_idx} has unreadable m_faceRegions entry; kept whole face"
            )));
        }
        if region_indices.is_empty() || bad_region_entry {
            match prepare_face(graph, f_idx, None, losses, elem_id) {
                FacePrep::Ok(pf) => {
                    if pf.dropped_loop {
                        dropped_boundary = true;
                    }
                    face_groups.push(FaceGroup::Whole(pf));
                }
                FacePrep::EmptyTrim => empty_trim_faces_skipped += 1,
                FacePrep::Drop => dropped_boundary = true,
            }
            continue;
        }
        match prepare_face(graph, f_idx, None, losses, elem_id) {
            FacePrep::Ok(parent_pf) => {
                if parent_pf.dropped_loop {
                    dropped_boundary = true;
                }
                let mut region_losses = Vec::new();
                let mut regions = Vec::with_capacity(region_indices.len());
                let mut all_ok = true;
                for &ridx in &region_indices {
                    match prepare_face(graph, ridx, Some(f_idx), &mut region_losses, elem_id) {
                        FacePrep::Ok(rpf) if !rpf.dropped_loop => regions.push(*rpf),
                        FacePrep::Ok(_) | FacePrep::EmptyTrim | FacePrep::Drop => {
                            all_ok = false;
                            break;
                        }
                    }
                }
                if all_ok {
                    match validate_and_map_regions(graph, &parent_pf, &region_indices, &mut regions)
                    {
                        Ok(splits) => {
                            face_groups.push(FaceGroup::Split {
                                source_face_idx: f_idx,
                                parent: parent_pf,
                                regions,
                                splits,
                            });
                            continue;
                        }
                        Err(reason) => {
                            losses.push(RvtLossCode::FaceRegionsDropped.note(format!(
                                "element {elem_id}: face object {f_idx} regions dropped ({reason}); kept whole face"
                            )));
                        }
                    }
                } else {
                    losses.push(RvtLossCode::FaceRegionsDropped.note(format!(
                        "element {elem_id}: face object {f_idx} has incomplete regions; kept whole face"
                    )));
                }
                face_groups.push(FaceGroup::Whole(parent_pf));
            }
            FacePrep::EmptyTrim => {
                empty_trim_faces_skipped += 1;
            }
            FacePrep::Drop => {
                dropped_boundary = true;
            }
        }
    }

    let (prepared_faces, face_segments) = resolve_face_groups(graph, face_groups, elem_id, losses);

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
    let mut revt_edge_map: HashMap<EdgeKey, usize> = HashMap::new();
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
        let mut dropped_loop_on_face = false;
        for loop_segs_opt in &face_segments[p_idx] {
            let Some(loop_segs) = loop_segs_opt.as_ref() else {
                dropped_boundary = true;
                dropped_loop_on_face = true;
                continue;
            };
            let chained = match chain_loop_segments(loop_segs) {
                Ok(c) if !c.is_empty() => c,
                Ok(_) => {
                    dropped_boundary = true;
                    dropped_loop_on_face = true;
                    losses.push(RvtLossCode::SolidMalformed.note(format!(
                        "element {elem_id}: face {} loop has no segments",
                        face_ids[p_idx]
                    )));
                    continue;
                }
                Err(reason) => {
                    dropped_boundary = true;
                    dropped_loop_on_face = true;
                    losses.push(RvtLossCode::SolidMalformed.note(format!(
                        "element {elem_id}: face {} loop could not be chained ({reason})",
                        face_ids[p_idx]
                    )));
                    continue;
                }
            };
            let loop_id = ids::loop_id(doc, elem_id, f_ord, loop_ord);
            let mut loop_coedges: Vec<CoedgeId> = Vec::with_capacity(chained.len());
            let mut poly3_mm: Vec<[f64; 3]> = Vec::new();
            let mut poly_uv: Vec<[f64; 2]> = Vec::new();
            for (ce_ord_usize, item) in chained.iter().enumerate() {
                let ce_ord = u32::try_from(ce_ord_usize).unwrap_or(0);
                let e_slot = *revt_edge_map.entry(item.edge_key).or_insert_with(|| {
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
                        } else {
                            dropped_boundary = true;
                            losses.push(RvtLossCode::SolidMalformed.note(format!(
                                "element {elem_id}: face {} interior edge point failed surface evaluation",
                                face_ids[p_idx]
                            )));
                        }
                    }
                } else {
                    for uv in item.uv_pts.iter().take(sample_count) {
                        poly_uv.push(*uv);
                        if let Some(p_ft) = pf.revt_surf.eval_ft(*uv) {
                            poly3_mm.push(space::xyz_ft_to_mm(p_ft));
                        } else {
                            dropped_boundary = true;
                            losses.push(RvtLossCode::SolidMalformed.note(format!(
                                "element {elem_id}: face {} interior edge point failed surface evaluation",
                                face_ids[p_idx]
                            )));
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
            match LoopRing::new(loop_coedges, Vec::new()) {
                Ok(ring) => {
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
                Err(err) => {
                    dropped_boundary = true;
                    dropped_loop_on_face = true;
                    losses.push(RvtLossCode::SolidMalformed.note(format!(
                        "element {elem_id}: face {} loop ring invalid: {err}",
                        face_ids[p_idx]
                    )));
                }
            }
        }
        if dropped_loop_on_face && face_loop_ids[p_idx].is_empty() {
            losses.push(RvtLossCode::SolidMalformed.note(format!(
                "element {elem_id}: face {} dropped because no loops could be chained",
                face_ids[p_idx]
            )));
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
    let paired = edges
        .iter()
        .all(|edge| SenseUses::twice(edge.coedges.len()));
    let mut body_kind = if paired && !edges.is_empty() && !dropped_boundary {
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
            let sn = face_segments[p_idx]
                .first()
                .and_then(|l| l.as_deref())
                .and_then(|l| l.first())
                .and_then(|seg| seg.uv_pts.first().copied())
                .and_then(|uv0| pf.revt_surf.eval_normal(uv0, face_flip));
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
            body_kind = BodyKind::Sheet;
            losses.push(RvtLossCode::SolidMalformed.note(format!(
                "element {elem_id}: vertex {} has non-finite coordinates",
                wp.vertex_id
            )));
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
                match LoopRing::new(rev, Vec::new()) {
                    Ok(new_ring) => lp.boundary = LoopBoundary::Ring(new_ring),
                    Err(err) => {
                        body_kind = BodyKind::Sheet;
                        losses.push(RvtLossCode::SolidMalformed.note(format!(
                            "element {elem_id}: loop {} orientation reversal failed: {err}",
                            lp.id
                        )));
                    }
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
                    body_kind = BodyKind::Sheet;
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

fn validate_and_map_regions(
    graph: &ObjectGraph,
    parent: &PreparedFace,
    region_indices: &[usize],
    regions: &mut [PreparedFace],
) -> Result<HashMap<usize, Vec<f64>>, &'static str> {
    if regions.is_empty() || parent.raw_loops.is_empty() {
        return Err("missing parent loops or regions");
    }
    let min_edge_ft = MIN_STRAIGHT_EDGE_MM / FEET_TO_MM;
    let mut parent_edges: Vec<ParentEdgeInfo> = Vec::new();
    for raw_loop in &parent.raw_loops {
        for er in &raw_loop.edges {
            let uv_pts = read_edge_uv_polyline(graph, er.revt_edge_idx, er.side)
                .ok_or("parent edge missing UV polyline")?;
            if uv_pts.len() != 2 {
                return Err("parent boundary edge is curved");
            }
            let p0_ft = parent
                .revt_surf
                .eval_ft(uv_pts[0])
                .ok_or("parent edge start evaluation failed")?;
            let p1_ft = parent
                .revt_surf
                .eval_ft(uv_pts[1])
                .ok_or("parent edge end evaluation failed")?;
            let len_ft = dist3(p0_ft, p1_ft);
            if !len_ft.is_finite() || len_ft <= min_edge_ft {
                return Err("degenerate parent boundary edge");
            }
            parent_edges.push(ParentEdgeInfo {
                revt_edge_idx: er.revt_edge_idx,
                p0_ft,
                p1_ft,
                len_ft,
                intervals: Vec::new(),
            });
        }
    }
    if parent_edges.is_empty() {
        return Err("parent has no boundary edges");
    }

    let region_set: HashSet<usize> = region_indices.iter().copied().collect();
    let mut internal_counts: HashMap<usize, usize> = HashMap::new();
    let mut splits: HashMap<usize, Vec<f64>> = HashMap::new();

    for rpf in regions.iter_mut() {
        for raw_loop in &mut rpf.raw_loops {
            for er in &mut raw_loop.edges {
                let e_obj = graph
                    .objects
                    .get(er.revt_edge_idx)
                    .ok_or("missing region edge object")?;
                let pf_arr = e_obj
                    .field("m_pFace")
                    .and_then(FieldValue::as_array)
                    .ok_or("region edge missing m_pFace")?;
                if pf_arr.len() != 2 {
                    return Err("region edge m_pFace length is not 2");
                }
                let f0 = pf_arr[0]
                    .as_ptr()
                    .and_then(|p| follow_backref(graph, er.revt_edge_idx, p, is_face_object));
                let f1 = pf_arr[1]
                    .as_ptr()
                    .and_then(|p| follow_backref(graph, er.revt_edge_idx, p, is_face_object));
                let both_regions = match (f0, f1) {
                    (Some(a), Some(b)) => {
                        a != b && region_set.contains(&a) && region_set.contains(&b)
                    }
                    _ => false,
                };
                if both_regions {
                    *internal_counts.entry(er.revt_edge_idx).or_insert(0) += 1;
                    er.parent_span = None;
                    continue;
                }
                let uv_pts = read_edge_uv_polyline(graph, er.revt_edge_idx, er.side)
                    .ok_or("region outer edge missing UV polyline")?;
                if uv_pts.len() != 2 {
                    return Err("region outer edge is curved");
                }
                let q0_ft = rpf
                    .revt_surf
                    .eval_ft(uv_pts[0])
                    .ok_or("region edge start evaluation failed")?;
                let q1_ft = rpf
                    .revt_surf
                    .eval_ft(uv_pts[1])
                    .ok_or("region edge end evaluation failed")?;

                let mut matched: Option<(usize, f64, f64)> = None;
                for (pe_idx, pe) in parent_edges.iter().enumerate() {
                    let Some((t0, t1)) =
                        match_subsegment(q0_ft, q1_ft, pe.p0_ft, pe.p1_ft, pe.len_ft)
                    else {
                        continue;
                    };
                    if matched.is_some() {
                        return Err("region outer edge matches multiple parent edges");
                    }
                    matched = Some((pe_idx, t0, t1));
                }
                let Some((pe_idx, t0, t1)) = matched else {
                    return Err("region outer edge lies outside parent boundary");
                };
                let pe = &mut parent_edges[pe_idx];
                let tol_t = (REVIT_VERTEX_TOL_FT / pe.len_ft).min(0.25);
                let t_lo = t0.min(t1).clamp(0.0, 1.0);
                let t_hi = t0.max(t1).clamp(0.0, 1.0);
                let forward = t0 <= t1;
                pe.intervals.push((t_lo, t_hi));
                if t_lo > tol_t && t_lo < 1.0 - tol_t {
                    splits.entry(pe.revt_edge_idx).or_default().push(t_lo);
                }
                if t_hi > tol_t && t_hi < 1.0 - tol_t {
                    splits.entry(pe.revt_edge_idx).or_default().push(t_hi);
                }
                er.parent_span = Some((pe.revt_edge_idx, forward, t_lo, t_hi));
            }
        }
    }

    if internal_counts.values().any(|&c| c != 2) {
        return Err("internal region seam edge is not shared by exactly two regions");
    }

    for pe in &mut parent_edges {
        let tol_t = (REVIT_VERTEX_TOL_FT / pe.len_ft).min(0.25);
        if pe.intervals.is_empty() {
            return Err("parent boundary edge is uncovered");
        }
        pe.intervals
            .sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
        if pe.intervals[0].0 > tol_t {
            return Err("gap at start of parent boundary edge");
        }
        let mut covered = pe.intervals[0].1;
        for &(lo, hi) in &pe.intervals[1..] {
            if (lo - covered).abs() > tol_t {
                return Err("gap or overlap along parent boundary edge");
            }
            covered = hi;
        }
        if 1.0 - covered > tol_t {
            return Err("gap at end of parent boundary edge");
        }
    }

    let parent_area = face_net_area_ft2(graph, parent).ok_or("parent area evaluation failed")?;
    let mut region_area_sum = 0.0_f64;
    for rpf in regions.iter() {
        region_area_sum += face_net_area_ft2(graph, rpf).ok_or("region area evaluation failed")?;
    }
    let area_tol = (parent_area * 1.0e-3).max(1.0e-5);
    if (region_area_sum - parent_area).abs() > area_tol {
        return Err("region areas do not match parent face area");
    }

    Ok(splits)
}

fn match_subsegment(
    q0: [f64; 3],
    q1: [f64; 3],
    p0: [f64; 3],
    p1: [f64; 3],
    len_ft: f64,
) -> Option<(f64, f64)> {
    let dir = sub3(p1, p0);
    let len_sq = dot3(dir, dir);
    if len_sq <= 0.0 {
        return None;
    }
    let tol_t = (REVIT_VERTEX_TOL_FT / len_ft).min(0.25);
    let proj = |q: [f64; 3]| -> Option<f64> {
        let t = dot3(sub3(q, p0), dir) / len_sq;
        if !t.is_finite() || t < -tol_t || t > 1.0 + tol_t {
            return None;
        }
        let tc = t.clamp(0.0, 1.0);
        let on_seg = lerp3(p0, p1, tc);
        (dist3(q, on_seg) <= REVIT_VERTEX_TOL_FT).then_some(t)
    };
    let t0 = proj(q0)?;
    let t1 = proj(q1)?;
    ((t1 - t0).abs() > tol_t).then_some((t0, t1))
}

fn face_net_area_ft2(graph: &ObjectGraph, pf: &PreparedFace) -> Option<f64> {
    let mut loops: Vec<(f64, f64, Vec<[f64; 2]>)> = Vec::with_capacity(pf.raw_loops.len());
    for raw_loop in &pf.raw_loops {
        let mut segs = Vec::with_capacity(raw_loop.edges.len());
        for er in &raw_loop.edges {
            let uv_pts = read_edge_uv_polyline(graph, er.revt_edge_idx, er.side)?;
            if uv_pts.len() < 2 {
                return None;
            }
            let p0 = pf.revt_surf.eval_ft(uv_pts[0])?;
            let p1 = pf.revt_surf.eval_ft(*uv_pts.last()?)?;
            segs.push(LoopSegment {
                edge_key: EdgeKey::Original(er.revt_edge_idx),
                canonical_end0_ft: p0,
                canonical_end1_ft: p1,
                uv_pts,
            });
        }
        let chained = chain_loop_segments(&segs).ok()?;
        let mut poly_uv = Vec::new();
        let mut poly3 = Vec::new();
        for item in &chained {
            let sample_count = item.uv_pts.len().checked_sub(1)?;
            if item.reversed {
                for uv in item.uv_pts.iter().rev().take(sample_count) {
                    poly_uv.push(*uv);
                    poly3.push(pf.revt_surf.eval_ft(*uv)?);
                }
            } else {
                for uv in item.uv_pts.iter().take(sample_count) {
                    poly_uv.push(*uv);
                    poly3.push(pf.revt_surf.eval_ft(*uv)?);
                }
            }
        }
        if poly3.len() < 3 {
            return None;
        }
        let uv_area = signed_uv_area(&poly_uv).abs();
        let area3 = 0.5 * norm3(polygon_normal(&poly3));
        if !uv_area.is_finite() || !area3.is_finite() {
            return None;
        }
        loops.push((uv_area, area3, poly_uv));
    }
    if loops.is_empty() {
        return None;
    }
    let mut net = 0.0_f64;
    for (i, &(uv_i, area3_i, ref poly_i)) in loops.iter().enumerate() {
        let probe = poly_i[0];
        let mut depth = 0_usize;
        for (j, &(uv_j, _, ref poly_j)) in loops.iter().enumerate() {
            if i == j || uv_j <= uv_i {
                continue;
            }
            if point_in_uv_poly(probe, poly_j) {
                depth += 1;
            }
        }
        if depth.is_multiple_of(2) {
            net += area3_i;
        } else {
            net -= area3_i;
        }
    }
    Some(net.abs())
}

fn dedup_edge_knots(raw: &[f64], len_ft: f64) -> Vec<f64> {
    let tol_t = (REVIT_VERTEX_TOL_FT / len_ft).min(0.25);
    let mut interior: Vec<f64> = raw
        .iter()
        .copied()
        .filter(|t| t.is_finite() && *t > tol_t && *t < 1.0 - tol_t)
        .collect();
    interior.sort_by(f64::total_cmp);
    let mut knots = Vec::with_capacity(interior.len() + 2);
    knots.push(0.0);
    for t in interior {
        if let Some(&last) = knots.last() {
            if t - last <= tol_t {
                continue;
            }
        }
        knots.push(t);
    }
    knots.push(1.0);
    knots
}

fn nearest_knot_index(knots: &[f64], t: f64, tol_t: f64) -> Option<usize> {
    let mut best: Option<(usize, f64)> = None;
    for (idx, &k) in knots.iter().enumerate() {
        let d = (k - t).abs();
        if d <= tol_t && best.as_ref().is_none_or(|(_, bd)| d < *bd) {
            best = Some((idx, d));
        }
    }
    best.map(|(idx, _)| idx)
}

fn resolve_face_groups(
    graph: &ObjectGraph,
    mut groups: Vec<FaceGroup>,
    elem_id: u64,
    losses: &mut Vec<LossNote>,
) -> (Vec<PreparedFace>, Vec<FaceLoopSegments>) {
    // Collect canonical 3D endpoints for every original edge referenced directly
    // by a whole face or a split group's parent face.
    let mut orig_edge_ends: HashMap<usize, ([f64; 3], [f64; 3], f64)> = HashMap::new();
    let record_direct_edges =
        |pf: &PreparedFace, map: &mut HashMap<usize, ([f64; 3], [f64; 3], f64)>| {
            for rl in &pf.raw_loops {
                for er in &rl.edges {
                    if map.contains_key(&er.revt_edge_idx) {
                        continue;
                    }
                    if let Some(uv_pts) = read_edge_uv_polyline(graph, er.revt_edge_idx, er.side) {
                        if uv_pts.len() >= 2 {
                            if let (Some(p0), Some(p1)) = (
                                pf.revt_surf.eval_ft(uv_pts[0]),
                                pf.revt_surf.eval_ft(*uv_pts.last().unwrap_or(&uv_pts[0])),
                            ) {
                                map.insert(er.revt_edge_idx, (p0, p1, dist3(p0, p1)));
                            }
                        }
                    }
                }
            }
        };
    for g in &groups {
        match g {
            FaceGroup::Whole(pf) => record_direct_edges(pf, &mut orig_edge_ends),
            FaceGroup::Split { parent, .. } => record_direct_edges(parent, &mut orig_edge_ends),
        }
    }

    // Recompute split knots and revert any split group whose induced split
    // violates straightness/linearity on an incident face or collapses a span.
    let edge_knots = loop {
        let mut raw_splits: HashMap<usize, Vec<f64>> = HashMap::new();
        for g in &groups {
            if let FaceGroup::Split { splits, .. } = g {
                for (&e_idx, ts) in splits {
                    raw_splits
                        .entry(e_idx)
                        .or_default()
                        .extend(ts.iter().copied());
                }
            }
        }
        let mut knots_by_edge: HashMap<usize, Vec<f64>> = HashMap::new();
        for (e_idx, ts) in raw_splits {
            if let Some(&(_, _, len_ft)) = orig_edge_ends.get(&e_idx) {
                let knots = dedup_edge_knots(&ts, len_ft);
                if knots.len() > 2 {
                    knots_by_edge.insert(e_idx, knots);
                }
            }
        }
        if knots_by_edge.is_empty() {
            break knots_by_edge;
        }
        let mut bad_edges: HashSet<usize> = HashSet::new();
        for g in &groups {
            let active_faces: Vec<&PreparedFace> = match g {
                FaceGroup::Whole(pf) => vec![pf],
                FaceGroup::Split { regions, .. } => regions.iter().collect(),
            };
            for pf in active_faces {
                for rl in &pf.raw_loops {
                    for er in &rl.edges {
                        if let Some((pe_idx, forward, t_lo, t_hi)) = er.parent_span {
                            let Some(knots) = knots_by_edge.get(&pe_idx) else {
                                continue;
                            };
                            let Some(&(orig_p0, orig_p1, len_ft)) = orig_edge_ends.get(&pe_idx)
                            else {
                                bad_edges.insert(pe_idx);
                                continue;
                            };
                            let tol_t = (REVIT_VERTEX_TOL_FT / len_ft).min(0.25);
                            let (Some(j_lo), Some(j_hi)) = (
                                nearest_knot_index(knots, t_lo, tol_t),
                                nearest_knot_index(knots, t_hi, tol_t),
                            ) else {
                                bad_edges.insert(pe_idx);
                                continue;
                            };
                            if j_lo >= j_hi {
                                bad_edges.insert(pe_idx);
                                continue;
                            }
                            let Some(uv_pts) =
                                read_edge_uv_polyline(graph, er.revt_edge_idx, er.side)
                            else {
                                bad_edges.insert(pe_idx);
                                continue;
                            };
                            if uv_pts.len() != 2 {
                                bad_edges.insert(pe_idx);
                                continue;
                            }
                            let (uv_lo, uv_hi) = if forward {
                                (uv_pts[0], uv_pts[1])
                            } else {
                                (uv_pts[1], uv_pts[0])
                            };
                            let span = knots[j_hi] - knots[j_lo];
                            if span <= 0.0 {
                                bad_edges.insert(pe_idx);
                                continue;
                            }
                            for &t in &knots[j_lo..=j_hi] {
                                let u = (t - knots[j_lo]) / span;
                                let uv = lerp2(uv_lo, uv_hi, u);
                                let Some(pt) = pf.revt_surf.eval_ft(uv) else {
                                    bad_edges.insert(pe_idx);
                                    break;
                                };
                                if dist3(pt, lerp3(orig_p0, orig_p1, t)) > REVIT_VERTEX_TOL_FT {
                                    bad_edges.insert(pe_idx);
                                    break;
                                }
                            }
                        } else if let Some(knots) = knots_by_edge.get(&er.revt_edge_idx) {
                            let Some(&(orig_p0, orig_p1, _)) =
                                orig_edge_ends.get(&er.revt_edge_idx)
                            else {
                                bad_edges.insert(er.revt_edge_idx);
                                continue;
                            };
                            let Some(uv_pts) =
                                read_edge_uv_polyline(graph, er.revt_edge_idx, er.side)
                            else {
                                bad_edges.insert(er.revt_edge_idx);
                                continue;
                            };
                            if uv_pts.len() != 2 {
                                bad_edges.insert(er.revt_edge_idx);
                                continue;
                            }
                            let Some(my0) = pf.revt_surf.eval_ft(uv_pts[0]) else {
                                bad_edges.insert(er.revt_edge_idx);
                                continue;
                            };
                            if pf.revt_surf.eval_ft(uv_pts[1]).is_none() {
                                bad_edges.insert(er.revt_edge_idx);
                                continue;
                            }
                            let forward = dist3(my0, orig_p0) <= dist3(my0, orig_p1);
                            let (uv_a, uv_b) = if forward {
                                (uv_pts[0], uv_pts[1])
                            } else {
                                (uv_pts[1], uv_pts[0])
                            };
                            for &t in &knots[1..knots.len() - 1] {
                                let uv = lerp2(uv_a, uv_b, t);
                                let Some(pt) = pf.revt_surf.eval_ft(uv) else {
                                    bad_edges.insert(er.revt_edge_idx);
                                    break;
                                };
                                if dist3(pt, lerp3(orig_p0, orig_p1, t)) > REVIT_VERTEX_TOL_FT {
                                    bad_edges.insert(er.revt_edge_idx);
                                    break;
                                }
                            }
                        }
                    }
                }
            }
        }
        if bad_edges.is_empty() {
            break knots_by_edge;
        }
        let mut reverted_any = false;
        for g in &mut groups {
            let should_revert = match g {
                FaceGroup::Split { splits, .. } => splits.keys().any(|k| bad_edges.contains(k)),
                FaceGroup::Whole(_) => false,
            };
            if should_revert {
                let old = std::mem::replace(
                    g,
                    FaceGroup::Whole(Box::new(PreparedFace {
                        face_flags: 0,
                        revt_surf: RevitSurface::Plane {
                            origin_ft: [0.0; 3],
                            x_vec: [1.0, 0.0, 0.0],
                            y_vec: [0.0, 1.0, 0.0],
                            orient_flag: true,
                        },
                        conv_surf: None,
                        render_style_id: None,
                        category_id: None,
                        raw_loops: Vec::new(),
                        dropped_loop: false,
                    })),
                );
                if let FaceGroup::Split {
                    source_face_idx,
                    parent,
                    ..
                } = old
                {
                    losses.push(RvtLossCode::FaceRegionsDropped.note(format!(
                        "element {elem_id}: face object {source_face_idx} regions dropped (non-linear shared edge split); kept whole face"
                    )));
                    *g = FaceGroup::Whole(parent);
                    reverted_any = true;
                }
            }
        }
        if !reverted_any {
            break HashMap::new();
        }
    };

    let mut prepared_faces: Vec<PreparedFace> = Vec::new();
    let mut face_segments: Vec<FaceLoopSegments> = Vec::new();
    let mut expand_face = |pf: &PreparedFace| -> FaceLoopSegments {
        let mut loops_out = Vec::with_capacity(pf.raw_loops.len());
        for rl in &pf.raw_loops {
            // Establish loop traversal orientation on the unsplit edges so split
            // sub-edges are emitted in loop order even when Revit stores an
            // undirected edge reversed relative to this face's loop.
            type UnsplitEdge = (usize, Vec<[f64; 2]>, [f64; 3], [f64; 3]);
            let mut unsplit: Vec<UnsplitEdge> = Vec::with_capacity(rl.edges.len());
            let mut prelim_segs: Vec<LoopSegment> = Vec::with_capacity(rl.edges.len());
            let mut loop_error: Option<String> = None;
            for (idx, er) in rl.edges.iter().enumerate() {
                let Some(uv_pts) = read_edge_uv_polyline(graph, er.revt_edge_idx, er.side) else {
                    loop_error = Some(format!(
                        "edge object {} has unreadable UV polyline",
                        er.revt_edge_idx
                    ));
                    break;
                };
                if uv_pts.len() < 2 {
                    loop_error = Some(format!(
                        "edge object {} has fewer than two UV points",
                        er.revt_edge_idx
                    ));
                    break;
                }
                let (Some(p0_ft), Some(p1_ft)) = (
                    pf.revt_surf.eval_ft(uv_pts[0]),
                    pf.revt_surf.eval_ft(*uv_pts.last().unwrap_or(&uv_pts[0])),
                ) else {
                    loop_error = Some(format!(
                        "edge object {} endpoint surface evaluation failed",
                        er.revt_edge_idx
                    ));
                    break;
                };
                if !is_finite3(p0_ft) || !is_finite3(p1_ft) {
                    loop_error = Some(format!(
                        "edge object {} evaluated to non-finite endpoint",
                        er.revt_edge_idx
                    ));
                    break;
                }
                if uv_pts.len() > 2
                    && uv_pts[1..uv_pts.len() - 1]
                        .iter()
                        .any(|&uv| pf.revt_surf.eval_ft(uv).is_none_or(|p| !is_finite3(p)))
                {
                    loop_error = Some(format!(
                        "edge object {} interior surface evaluation failed",
                        er.revt_edge_idx
                    ));
                    break;
                }
                prelim_segs.push(LoopSegment {
                    edge_key: EdgeKey::Original(er.revt_edge_idx),
                    canonical_end0_ft: p0_ft,
                    canonical_end1_ft: p1_ft,
                    uv_pts: uv_pts.clone(),
                });
                unsplit.push((idx, uv_pts, p0_ft, p1_ft));
            }
            if let Some(reason) = loop_error {
                losses.push(
                    RvtLossCode::SolidMalformed
                        .note(format!("element {elem_id}: face loop failed ({reason})")),
                );
                loops_out.push(None);
                continue;
            }
            let reversed_flags: Vec<bool> = match chain_loop_segments(&prelim_segs) {
                Ok(ch) if ch.len() == unsplit.len() => ch.into_iter().map(|c| c.reversed).collect(),
                Ok(_) => {
                    losses.push(RvtLossCode::SolidMalformed.note(format!(
                        "element {elem_id}: face loop failed (unexpected chained edge count)"
                    )));
                    loops_out.push(None);
                    continue;
                }
                Err(reason) => {
                    losses.push(
                        RvtLossCode::SolidMalformed
                            .note(format!("element {elem_id}: face loop failed ({reason})")),
                    );
                    loops_out.push(None);
                    continue;
                }
            };

            let mut segs = Vec::with_capacity(unsplit.len());
            for ((idx, uv_pts, p0_ft, p1_ft), loop_rev) in unsplit.into_iter().zip(reversed_flags) {
                let er = &rl.edges[idx];
                let loop_start_ft = if loop_rev { p1_ft } else { p0_ft };
                if let Some((pe_idx, forward, t_lo, t_hi)) = er.parent_span {
                    if let Some(&(orig_p0, orig_p1, len_ft)) = orig_edge_ends.get(&pe_idx) {
                        let start_on_pe = if forward {
                            lerp3(orig_p0, orig_p1, t_lo)
                        } else {
                            lerp3(orig_p0, orig_p1, t_hi)
                        };
                        let end_on_pe = if forward {
                            lerp3(orig_p0, orig_p1, t_hi)
                        } else {
                            lerp3(orig_p0, orig_p1, t_lo)
                        };
                        let emit_asc = if dist3(loop_start_ft, start_on_pe)
                            <= dist3(loop_start_ft, end_on_pe)
                        {
                            forward
                        } else {
                            !forward
                        };
                        if let Some(knots) = edge_knots.get(&pe_idx) {
                            let tol_t = (REVIT_VERTEX_TOL_FT / len_ft).min(0.25);
                            if let (Some(j_lo), Some(j_hi)) = (
                                nearest_knot_index(knots, t_lo, tol_t),
                                nearest_knot_index(knots, t_hi, tol_t),
                            ) {
                                if j_lo < j_hi {
                                    let (uv_lo, uv_hi) = if forward {
                                        (uv_pts[0], uv_pts[1])
                                    } else {
                                        (uv_pts[1], uv_pts[0])
                                    };
                                    let span = knots[j_hi] - knots[j_lo];
                                    let iter_range: Vec<usize> = if emit_asc {
                                        (j_lo..j_hi).collect()
                                    } else {
                                        (j_lo..j_hi).rev().collect()
                                    };
                                    for j in iter_range {
                                        let u0 = (knots[j] - knots[j_lo]) / span;
                                        let u1 = (knots[j + 1] - knots[j_lo]) / span;
                                        segs.push(LoopSegment {
                                            edge_key: EdgeKey::Split(
                                                pe_idx,
                                                u32::try_from(j).unwrap_or(0),
                                            ),
                                            canonical_end0_ft: lerp3(orig_p0, orig_p1, knots[j]),
                                            canonical_end1_ft: lerp3(
                                                orig_p0,
                                                orig_p1,
                                                knots[j + 1],
                                            ),
                                            uv_pts: vec![
                                                lerp2(uv_lo, uv_hi, u0),
                                                lerp2(uv_lo, uv_hi, u1),
                                            ],
                                        });
                                    }
                                    continue;
                                }
                            }
                        }
                        // Unsplit parent edge: region takes over the original edge directly.
                        segs.push(LoopSegment {
                            edge_key: EdgeKey::Original(pe_idx),
                            canonical_end0_ft: orig_p0,
                            canonical_end1_ft: orig_p1,
                            uv_pts: if forward {
                                vec![uv_pts[0], uv_pts[1]]
                            } else {
                                vec![uv_pts[1], uv_pts[0]]
                            },
                        });
                        continue;
                    }
                }
                if let Some(knots) = edge_knots.get(&er.revt_edge_idx) {
                    if let Some(&(orig_p0, orig_p1, _)) = orig_edge_ends.get(&er.revt_edge_idx) {
                        let forward = dist3(p0_ft, orig_p0) <= dist3(p0_ft, orig_p1);
                        let emit_asc =
                            dist3(loop_start_ft, orig_p0) <= dist3(loop_start_ft, orig_p1);
                        let (uv_a, uv_b) = if forward {
                            (uv_pts[0], uv_pts[1])
                        } else {
                            (uv_pts[1], uv_pts[0])
                        };
                        let k = knots.len() - 1;
                        let iter_range: Vec<usize> = if emit_asc {
                            (0..k).collect()
                        } else {
                            (0..k).rev().collect()
                        };
                        for j in iter_range {
                            segs.push(LoopSegment {
                                edge_key: EdgeKey::Split(
                                    er.revt_edge_idx,
                                    u32::try_from(j).unwrap_or(0),
                                ),
                                canonical_end0_ft: lerp3(orig_p0, orig_p1, knots[j]),
                                canonical_end1_ft: lerp3(orig_p0, orig_p1, knots[j + 1]),
                                uv_pts: vec![
                                    lerp2(uv_a, uv_b, knots[j]),
                                    lerp2(uv_a, uv_b, knots[j + 1]),
                                ],
                            });
                        }
                        continue;
                    }
                }
                segs.push(LoopSegment {
                    edge_key: EdgeKey::Original(er.revt_edge_idx),
                    canonical_end0_ft: p0_ft,
                    canonical_end1_ft: p1_ft,
                    uv_pts,
                });
            }
            loops_out.push(Some(segs));
        }
        loops_out
    };

    for g in groups {
        match g {
            FaceGroup::Whole(pf) => {
                face_segments.push(expand_face(&pf));
                prepared_faces.push(*pf);
            }
            FaceGroup::Split { regions, .. } => {
                for rpf in regions {
                    face_segments.push(expand_face(&rpf));
                    prepared_faces.push(rpf);
                }
            }
        }
    }
    (prepared_faces, face_segments)
}

fn collect_face_regions(
    graph: &ObjectGraph,
    f_idx: usize,
    f_obj: &GraphObject,
) -> (Vec<usize>, bool) {
    let Some(arr) = f_obj.field("m_faceRegions").and_then(FieldValue::as_array) else {
        return (Vec::new(), false);
    };
    let mut out = Vec::new();
    let mut bad = false;
    for item in arr {
        let Some(ptr) = item.as_ptr() else {
            bad = true;
            continue;
        };
        if ptr.is_null() {
            continue;
        }
        let Some(ridx) = graph.follow(f_idx, ptr) else {
            bad = true;
            continue;
        };
        if graph
            .objects
            .get(ridx)
            .is_some_and(|o| o.class_name.as_ref() == "Face")
        {
            out.push(ridx);
        } else {
            bad = true;
        }
    }
    (out, bad)
}

fn prepare_face(
    graph: &ObjectGraph,
    f_idx: usize,
    parent_face_idx: Option<usize>,
    losses: &mut Vec<LossNote>,
    elem_id: u64,
) -> FacePrep {
    let Some(f_obj) = graph.objects.get(f_idx) else {
        losses.push(
            RvtLossCode::SolidMalformed
                .note(format!("element {elem_id}: face object {f_idx} is missing")),
        );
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
    let mut dropped_loop = false;
    while let Some(l_idx) = cur_loop {
        if !seen_loops.insert(l_idx) {
            break;
        }
        let Some(l_obj) = graph.objects.get(l_idx) else {
            dropped_loop = true;
            losses.push(RvtLossCode::FaceBoundaryUnstated.note(format!(
                "element {elem_id}: face object {f_idx} references missing loop object {l_idx}"
            )));
            break;
        };
        let (edges, walk_err) = walk_loop_edges(graph, f_idx, parent_face_idx, l_idx, l_obj);
        if let Some(reason) = walk_err {
            dropped_loop = true;
            losses.push(RvtLossCode::FaceBoundaryUnstated.note(format!(
                "element {elem_id}: face object {f_idx} loop object {l_idx} incomplete ({reason})"
            )));
        } else if edges.is_empty() {
            dropped_loop = true;
            losses.push(RvtLossCode::FaceBoundaryUnstated.note(format!(
                "element {elem_id}: face object {f_idx} loop object {l_idx} has no walkable edges"
            )));
        } else {
            raw_loops.push(RawLoop { edges });
        }
        let next_ptr = l_obj.field("m_nextLoop").and_then(FieldValue::as_ptr);
        cur_loop = match next_ptr {
            None => None,
            Some(p) if p.is_null() => None,
            Some(p) => match graph.follow(l_idx, p) {
                Some(next_idx) => Some(next_idx),
                None => {
                    dropped_loop = true;
                    losses.push(RvtLossCode::FaceBoundaryUnstated.note(format!(
                        "element {elem_id}: face object {f_idx} loop object {l_idx} has dangling m_nextLoop"
                    )));
                    None
                }
            },
        };
    }

    if raw_loops.is_empty() {
        losses.push(RvtLossCode::FaceBoundaryUnstated.note(format!(
            "element {elem_id}: face object {f_idx} has m_pFirstLoop but no walkable loops"
        )));
        return FacePrep::Drop;
    }

    FacePrep::Ok(Box::new(PreparedFace {
        face_flags,
        revt_surf,
        conv_surf,
        render_style_id,
        category_id,
        raw_loops,
        dropped_loop,
    }))
}

fn walk_loop_edges(
    graph: &ObjectGraph,
    face_idx: usize,
    parent_face_idx: Option<usize>,
    loop_idx: usize,
    loop_obj: &GraphObject,
) -> (Vec<LoopEdgeRef>, Option<&'static str>) {
    let mut out = Vec::new();
    let Some(start_ptr) = loop_obj.field("m_next").and_then(FieldValue::as_ptr) else {
        return (out, Some("missing loop m_next pointer"));
    };
    if start_ptr.is_null() {
        return (out, None);
    }
    let Some(first_edge) = follow_backref(graph, loop_idx, start_ptr, is_edge_object) else {
        return (out, Some("loop m_next does not resolve to an Edge"));
    };
    let loop_class = loop_obj.class_name.as_ref();
    let mut cur = Some(first_edge);
    let mut seen = HashSet::new();
    let mut walk_err: Option<&'static str> = None;
    while let Some(e_idx) = cur {
        if !seen.insert(e_idx) {
            walk_err = Some("edge ring cycles without returning to loop");
            break;
        }
        let Some(e_obj) = graph.objects.get(e_idx) else {
            walk_err = Some("missing edge object");
            break;
        };
        if !is_edge_object(e_obj) {
            walk_err = Some("non-Edge object in loop");
            break;
        }
        let Some(pf_arr) = e_obj.field("m_pFace").and_then(FieldValue::as_array) else {
            walk_err = Some("edge missing m_pFace array");
            break;
        };
        if pf_arr.len() != 2 {
            walk_err = Some("edge m_pFace length is not 2");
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
            walk_err = Some("edge does not reference owning face");
            break;
        };
        out.push(LoopEdgeRef {
            revt_edge_idx: e_idx,
            side,
            parent_span: None,
        });
        let next_ptr = e_obj
            .field("m_next")
            .and_then(FieldValue::as_array)
            .and_then(|arr| arr.get(side))
            .and_then(FieldValue::as_ptr);
        cur = match next_ptr {
            None => {
                walk_err = Some("edge missing m_next pointer");
                None
            }
            Some(p) if p.is_null() => {
                walk_err = Some("edge m_next pointer is null");
                None
            }
            Some(p) => {
                if let Some(ne) = follow_backref(graph, e_idx, p, is_edge_object) {
                    Some(ne)
                } else if follow_backref(graph, e_idx, p, |o| o.class_name.as_ref() == loop_class)
                    == Some(loop_idx)
                {
                    None
                } else {
                    walk_err = Some("edge m_next does not close back to loop");
                    None
                }
            }
        };
    }
    (out, walk_err)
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
    edge_key: EdgeKey,
    reversed: bool,
    canonical_end0_ft: [f64; 3],
    canonical_end1_ft: [f64; 3],
    uv_pts: Vec<[f64; 2]>,
}

fn chain_loop_segments(records: &[LoopSegment]) -> Result<Vec<ChainedEdge>, String> {
    if records.is_empty() {
        return Err("loop has no segments".to_owned());
    }
    for seg in records {
        if !is_finite3(seg.canonical_end0_ft) || !is_finite3(seg.canonical_end1_ft) {
            return Err("loop edge has non-finite endpoint".to_owned());
        }
    }
    if records.len() == 1 {
        let seg = &records[0];
        let gap = dist3(seg.canonical_end0_ft, seg.canonical_end1_ft);
        if !gap.is_finite() || gap > LOOP_GAP_TOL_FT {
            return Err(format!(
                "single-edge loop gap {:.4} mm exceeds tolerance",
                gap * FEET_TO_MM
            ));
        }
        return Ok(vec![ChainedEdge {
            edge_key: seg.edge_key,
            reversed: false,
            canonical_end0_ft: seg.canonical_end0_ft,
            canonical_end1_ft: seg.canonical_end1_ft,
            uv_pts: seg.uv_pts.clone(),
        }]);
    }
    // Try both orientations of the first edge and pick the one closing cleanly.
    let mut best: Option<(f64, Vec<ChainedEdge>)> = None;
    for rev0 in [false, true] {
        let mut chain = Vec::with_capacity(records.len());
        let first = &records[0];
        let start = if rev0 {
            first.canonical_end1_ft
        } else {
            first.canonical_end0_ft
        };
        let mut tail = if rev0 {
            first.canonical_end0_ft
        } else {
            first.canonical_end1_ft
        };
        chain.push(ChainedEdge {
            edge_key: first.edge_key,
            reversed: rev0,
            canonical_end0_ft: first.canonical_end0_ft,
            canonical_end1_ft: first.canonical_end1_ft,
            uv_pts: first.uv_pts.clone(),
        });
        let mut worst = 0.0_f64;
        for seg in &records[1..] {
            let da = dist3(seg.canonical_end0_ft, tail);
            let db = dist3(seg.canonical_end1_ft, tail);
            if !da.is_finite() || !db.is_finite() {
                worst = f64::INFINITY;
                break;
            }
            let rev = db < da;
            worst = worst.max(da.min(db));
            tail = if rev {
                seg.canonical_end0_ft
            } else {
                seg.canonical_end1_ft
            };
            chain.push(ChainedEdge {
                edge_key: seg.edge_key,
                reversed: rev,
                canonical_end0_ft: seg.canonical_end0_ft,
                canonical_end1_ft: seg.canonical_end1_ft,
                uv_pts: seg.uv_pts.clone(),
            });
        }
        let close_gap = dist3(tail, start);
        worst = if close_gap.is_finite() {
            worst.max(close_gap)
        } else {
            f64::INFINITY
        };
        if worst.is_finite() && best.as_ref().is_none_or(|(b, _)| worst < *b) {
            best = Some((worst, chain));
        }
    }
    match best {
        Some((worst, chain)) if worst <= LOOP_GAP_TOL_FT => Ok(chain),
        Some((worst, _)) => Err(format!(
            "loop junction gap {:.4} mm exceeds tolerance",
            worst * FEET_TO_MM
        )),
        None => Err("loop junction gap is non-finite".to_owned()),
    }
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
            pts.push(read_uv_pair(m, side)?);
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
fn lerp2(a: [f64; 2], b: [f64; 2], t: f64) -> [f64; 2] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

#[inline]
fn lerp3(a: [f64; 3], b: [f64; 3], t: f64) -> [f64; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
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
fn is_finite3(p: [f64; 3]) -> bool {
    p[0].is_finite() && p[1].is_finite() && p[2].is_finite()
}

#[inline]
fn dist3(a: [f64; 3], b: [f64; 3]) -> f64 {
    norm3(sub3(a, b))
}
