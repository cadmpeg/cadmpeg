// SPDX-License-Identifier: Apache-2.0
//! Conversion of free 3D Revit curves and points into CADIR `BodyKind::Wire`
//! bodies.

use cadmpeg_ir::brep::wire_body::WireBodyIds;
use cadmpeg_ir::geometry::{Curve, CurveGeometry, ProceduralCurve};
use cadmpeg_ir::ids::{BodyId, EdgeId, VertexId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FinitePoint3, IncreasingParameterInterval};
use cadmpeg_ir::topology::{Edge, EdgeCarrier, EdgeEnds, Point, Vertex};
use cadmpeg_ir::CadIr;

use crate::geometry::curves::{self, ConvertedCurve};
use crate::ids::{self, DocKey};
use crate::loss::RvtLossCode;
use crate::reader::ObjectGraph;
use crate::space;
use crate::value::FieldValue;

const SAME_POINT_EPS_FT: f64 = 1.0e-7;
const MIN_SEG_LEN_FT: f64 = 1.0e-9;

/// Sequential CADIR entity ordinal allocator borrowed for wire emission.
pub(crate) struct WireAlloc<'a> {
    pub(crate) doc: DocKey,
    pub(crate) elem_id: u64,
    pub(crate) next_shell: &'a mut u32,
    pub(crate) next_curve: &'a mut u32,
    pub(crate) next_edge: &'a mut u32,
    pub(crate) next_vertex: &'a mut u32,
    pub(crate) next_point: &'a mut u32,
}

/// Emits one `BodyKind::Wire` body containing all convertible free 3D curves
/// and free 3D points on an element.
pub(crate) fn emit_wire_body(
    alloc: &mut WireAlloc<'_>,
    body_ordinal: u32,
    graph: &ObjectGraph,
    curve_indices: &[usize],
    point_indices: &[usize],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Option<BodyId> {
    if curve_indices.is_empty() && point_indices.is_empty() {
        return None;
    }
    let mut wire_edges: Vec<EdgeId> = Vec::new();
    let mut free_vertices: Vec<VertexId> = Vec::new();

    for &cidx in curve_indices {
        let Some(cobj) = graph.objects.get(cidx) else {
            losses.push(RvtLossCode::CurveUnsupported.note(format!(
                "element {}: curve object {cidx} is missing",
                alloc.elem_id
            )));
            continue;
        };
        let cls = cobj.class_name.as_ref();
        if cls == "GPolyLine" {
            emit_polyline_edges(alloc, cobj, ir, losses, &mut wire_edges);
            continue;
        }
        if cls == "GPolyCurve" {
            if let Some(sub) = cobj.field("m_oGCurves").and_then(FieldValue::as_array) {
                for item in sub {
                    let Some(ptr) = item.as_ptr() else {
                        losses.push(RvtLossCode::CurveUnsupported.note(format!(
                            "element {}: GPolyCurve contains a non-pointer entry",
                            alloc.elem_id
                        )));
                        continue;
                    };
                    if ptr.is_null() {
                        continue;
                    }
                    if let Some(sidx) = graph.follow(cidx, ptr) {
                        emit_single_curve_edge(alloc, graph, sidx, ir, losses, &mut wire_edges);
                    } else {
                        losses.push(RvtLossCode::CurveUnsupported.note(format!(
                            "element {}: GPolyCurve has dangling sub-curve token {}",
                            alloc.elem_id, ptr.token
                        )));
                    }
                }
            } else {
                losses.push(RvtLossCode::CurveUnsupported.note(format!(
                    "element {}: GPolyCurve lacks m_oGCurves array",
                    alloc.elem_id
                )));
            }
            continue;
        }
        emit_single_curve_edge(alloc, graph, cidx, ir, losses, &mut wire_edges);
    }

    for &pidx in point_indices {
        let Some(pobj) = graph.objects.get(pidx) else {
            losses.push(RvtLossCode::RecordMalformed.note(format!(
                "element {}: GPoint object {pidx} is missing",
                alloc.elem_id
            )));
            continue;
        };
        let Some(pt_ft) = pobj.field("m_coord").and_then(FieldValue::as_point3_ft) else {
            losses.push(RvtLossCode::RecordMalformed.note(format!(
                "element {}: GPoint object {pidx} lacks m_coord",
                alloc.elem_id
            )));
            continue;
        };
        if !pt_ft.iter().all(|c| c.is_finite()) {
            losses.push(RvtLossCode::RecordMalformed.note(format!(
                "element {}: GPoint object {pidx} has non-finite coordinates",
                alloc.elem_id
            )));
            continue;
        }
        let Some(fp) = FinitePoint3::new(space::point_ft_to_mm(pt_ft)) else {
            losses.push(RvtLossCode::RecordMalformed.note(format!(
                "element {}: GPoint object {pidx} overflows millimetre range",
                alloc.elem_id
            )));
            continue;
        };
        let pid = ids::point_id(alloc.doc, alloc.elem_id, *alloc.next_point);
        *alloc.next_point += 1;
        ir.geometry.points.push(Point::new(pid.clone(), fp, None));
        let vid = ids::vertex_id(alloc.doc, alloc.elem_id, *alloc.next_vertex);
        *alloc.next_vertex += 1;
        ir.geometry.vertices.push(Vertex::new(vid.clone(), pid));
        free_vertices.push(vid);
    }

    if wire_edges.is_empty() && free_vertices.is_empty() {
        return None;
    }
    let body_id = ids::body_id(alloc.doc, alloc.elem_id, body_ordinal);
    let region_id = ids::region_id(alloc.doc, alloc.elem_id, body_ordinal);
    let shell_ord = *alloc.next_shell;
    *alloc.next_shell += 1;
    let shell_id = ids::shell_id(alloc.doc, alloc.elem_id, shell_ord);
    let pushed = ir.geometry.push_wire_body(
        WireBodyIds {
            body: body_id.clone(),
            region: region_id,
            shell: shell_id,
        },
        wire_edges,
        free_vertices,
    );
    if pushed.is_none() {
        losses.push(RvtLossCode::CurveUnsupported.note(format!(
            "element {}: wire body rejected by IR builder",
            alloc.elem_id
        )));
    }
    pushed?;
    Some(body_id)
}

fn emit_single_curve_edge(
    alloc: &mut WireAlloc<'_>,
    graph: &ObjectGraph,
    cidx: usize,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
    wire_edges: &mut Vec<EdgeId>,
) {
    let elem_id = alloc.elem_id;
    let doc = alloc.doc;
    let Some(cobj) = graph.objects.get(cidx) else {
        losses.push(
            RvtLossCode::CurveUnsupported
                .note(format!("element {elem_id}: curve object {cidx} is missing")),
        );
        return;
    };
    let parsed = match curves::parse_curve(cobj) {
        Ok(c) => c,
        Err(drop) => {
            losses.push(RvtLossCode::CurveUnsupported.note(format!(
                "element {elem_id}: {} skipped: {}",
                drop.class_name, drop.reason
            )));
            return;
        }
    };
    let converted = match parsed.to_cadir() {
        Ok(c) => c,
        Err(drop) => {
            losses.push(RvtLossCode::CurveUnsupported.note(format!(
                "element {elem_id}: {} conversion failed: {}",
                drop.class_name, drop.reason
            )));
            return;
        }
    };
    let [t0, t1] = parsed.end_params();
    let p0_ft = parsed.eval_ft(t0);
    let p1_ft = parsed.eval_ft(t1);

    let cv_ord = *alloc.next_curve;
    *alloc.next_curve += 1;
    let cv_id = ids::curve_id(doc, elem_id, cv_ord);
    let (geom, range_opt) = match converted {
        ConvertedCurve::Solved { geometry, range } => (CurveGeometry::Solved(geometry), range),
        ConvertedCurve::Procedural(def) => {
            let pc_id = ids::procedural_curve_id(doc, elem_id, cv_ord);
            ir.geometry
                .procedural_curves
                .push(ProceduralCurve::new(pc_id.clone(), *def));
            (
                CurveGeometry::Procedural {
                    construction: pc_id,
                    cache: None,
                },
                None,
            )
        }
    };
    let mut curve = Curve::new(cv_id.clone(), geom);
    if let Some(r) = range_opt {
        curve.parameter_range = IncreasingParameterInterval::new(r);
    }
    ir.geometry.curves.push(curve);

    let ends = if let (Some(a), Some(b)) = (p0_ft, p1_ft) {
        if let (Some(fa), Some(fb)) = (
            FinitePoint3::new(space::point_ft_to_mm(a)),
            FinitePoint3::new(space::point_ft_to_mm(b)),
        ) {
            let p0_id = ids::point_id(doc, elem_id, *alloc.next_point);
            *alloc.next_point += 1;
            ir.geometry.points.push(Point::new(p0_id.clone(), fa, None));
            let v0_id = ids::vertex_id(doc, elem_id, *alloc.next_vertex);
            *alloc.next_vertex += 1;
            ir.geometry.vertices.push(Vertex::new(v0_id.clone(), p0_id));

            let same = (a[0] - b[0]).abs() <= SAME_POINT_EPS_FT
                && (a[1] - b[1]).abs() <= SAME_POINT_EPS_FT
                && (a[2] - b[2]).abs() <= SAME_POINT_EPS_FT;
            let v1_id = if same {
                v0_id.clone()
            } else {
                let p1_id = ids::point_id(doc, elem_id, *alloc.next_point);
                *alloc.next_point += 1;
                ir.geometry.points.push(Point::new(p1_id.clone(), fb, None));
                let vid = ids::vertex_id(doc, elem_id, *alloc.next_vertex);
                *alloc.next_vertex += 1;
                ir.geometry.vertices.push(Vertex::new(vid.clone(), p1_id));
                vid
            };
            Some(EdgeEnds::new(v0_id, v1_id))
        } else {
            None
        }
    } else {
        None
    };

    let carrier = match range_opt.and_then(|r| EdgeCarrier::new(Some(cv_id.clone()), Some(r)).ok())
    {
        Some(c) => c,
        None => EdgeCarrier::unbounded(Some(cv_id)),
    };
    let ed_id = ids::edge_id(doc, elem_id, *alloc.next_edge);
    *alloc.next_edge += 1;
    let mut edge = Edge::new(ed_id.clone(), carrier);
    edge.ends = ends;
    ir.geometry.edges.push(edge);
    wire_edges.push(ed_id);
}

fn emit_polyline_edges(
    alloc: &mut WireAlloc<'_>,
    obj: &crate::reader::GraphObject,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
    wire_edges: &mut Vec<EdgeId>,
) {
    let doc = alloc.doc;
    let elem_id = alloc.elem_id;
    let Some(coords) = obj.field("m_coord").and_then(FieldValue::as_array) else {
        losses.push(
            RvtLossCode::CurveUnsupported
                .note(format!("element {elem_id}: GPolyLine lacks m_coord array")),
        );
        return;
    };
    let mut pts: Vec<[f64; 3]> = Vec::with_capacity(coords.len());
    for v in coords {
        let Some(p) = v.as_point3_ft() else {
            losses.push(RvtLossCode::CurveUnsupported.note(format!(
                "element {elem_id}: GPolyLine contains malformed coordinate"
            )));
            return;
        };
        if !p.iter().all(|c| c.is_finite()) {
            losses.push(RvtLossCode::CurveUnsupported.note(format!(
                "element {elem_id}: GPolyLine contains non-finite coordinate"
            )));
            return;
        }
        pts.push(p);
    }
    if pts.len() < 2 {
        losses.push(RvtLossCode::CurveUnsupported.note(format!(
            "element {elem_id}: GPolyLine has fewer than two vertices"
        )));
        return;
    }
    let mut verts = Vec::with_capacity(pts.len());
    for p in &pts {
        let Some(fp) = FinitePoint3::new(space::point_ft_to_mm(*p)) else {
            losses.push(RvtLossCode::CurveUnsupported.note(format!(
                "element {elem_id}: GPolyLine vertex overflows millimetre range"
            )));
            return;
        };
        let pid = ids::point_id(doc, elem_id, *alloc.next_point);
        *alloc.next_point += 1;
        ir.geometry.points.push(Point::new(pid.clone(), fp, None));
        let vid = ids::vertex_id(doc, elem_id, *alloc.next_vertex);
        *alloc.next_vertex += 1;
        ir.geometry.vertices.push(Vertex::new(vid.clone(), pid));
        verts.push(vid);
    }
    for i in 0..pts.len() - 1 {
        let a = pts[i];
        let b = pts[i + 1];
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        let dz = b[2] - a[2];
        let len_ft = libm::sqrt(dx * dx + dy * dy + dz * dz);
        if !len_ft.is_finite() {
            losses.push(RvtLossCode::CurveUnsupported.note(format!(
                "element {elem_id}: GPolyLine segment {i} has non-finite length"
            )));
            continue;
        }
        if len_ft <= MIN_SEG_LEN_FT {
            continue;
        }
        let Some(dir) = space::unit_dir([dx, dy, dz]) else {
            losses.push(RvtLossCode::CurveUnsupported.note(format!(
                "element {elem_id}: GPolyLine segment {i} has degenerate direction"
            )));
            continue;
        };
        let Ok(line) =
            cadmpeg_ir::geometry::analytic::LineCurve::try_new(space::point_ft_to_mm(a), dir)
        else {
            losses.push(RvtLossCode::CurveUnsupported.note(format!(
                "element {elem_id}: GPolyLine segment {i} failed LineCurve construction"
            )));
            continue;
        };
        let len_mm = len_ft * space::FEET_TO_MM;
        let cv_id = ids::curve_id(doc, elem_id, *alloc.next_curve);
        *alloc.next_curve += 1;
        let mut curve = Curve::new(
            cv_id.clone(),
            CurveGeometry::Solved(cadmpeg_ir::geometry::SolvedCurveGeometry::Line(line)),
        );
        curve.parameter_range = IncreasingParameterInterval::new([0.0, len_mm]);
        ir.geometry.curves.push(curve);

        let ed_id = ids::edge_id(doc, elem_id, *alloc.next_edge);
        *alloc.next_edge += 1;
        let carrier =
            EdgeCarrier::new(Some(cv_id), Some([0.0, len_mm])).unwrap_or(EdgeCarrier::Free);
        let mut edge = Edge::new(ed_id.clone(), carrier);
        edge.ends = Some(EdgeEnds::new(verts[i].clone(), verts[i + 1].clone()));
        ir.geometry.edges.push(edge);
        wire_edges.push(ed_id);
    }
}
