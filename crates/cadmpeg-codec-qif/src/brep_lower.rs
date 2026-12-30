// SPDX-License-Identifier: Apache-2.0
//! Lowering of ISO 23952 QIF exact B-rep (`<GeometrySet>` + `<TopologySet>`)
//! into neutral [`cadmpeg_ir::brep::Topology`].
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::u64_from_index;
use cadmpeg_ir::geometry::analytic::{
    CircleCurve, ConeSurface, CylinderSurface, EllipseCurve, LineCurve, PlaneSurface,
    SphereSurface, TorusSurface,
};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
use cadmpeg_ir::geometry::pcurve::{
    CirclePcurve, LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbs,
};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, EdgeId, FaceId, LoopId, ProductDefinitionId, ShellId, VertexId,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::scalar::{DirectedParameterRange, FinitePoint3, PositiveLength};
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary,
    LoopRing, PcurveUse, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::CadIr;

use crate::brep_xml::{QifCurve12, QifCurve13, QifExactBrep, QifSurface};
use crate::ids;
use crate::xml_util;

const MIN_VECTOR_NORM: f64 = 1.0e-12;

/// Lookup map from QIF integer topology IDs to lowered neutral CADIR IDs.
#[derive(Debug, Default, Clone)]
pub(crate) struct QifTopologyMap {
    pub(crate) bodies: BTreeMap<u64, BodyId>,
    pub(crate) faces: BTreeMap<u64, FaceId>,
    pub(crate) edges: BTreeMap<u64, EdgeId>,
    pub(crate) vertices: BTreeMap<u64, VertexId>,
}

/// Output of lowering exact QIF B-rep entities.
#[derive(Debug, Default)]
pub(crate) struct BrepLowerResult {
    pub(crate) map: QifTopologyMap,
    pub(crate) unlowered_reasons: Vec<String>,
}

/// Owner body-ID lists for attaching lowered B-rep bodies to product definitions.
pub(crate) struct BodyOwners<'a> {
    pub(crate) part_body_ids: &'a [(u64, Vec<u64>)],
    pub(crate) assembly_body_ids: &'a [(u64, Vec<u64>)],
    pub(crate) root_def_id: &'a ProductDefinitionId,
}

/// Lowers exact `<GeometrySet>` and `<TopologySet>` entities into `ir.geometry`
/// and attaches lowered bodies to their owning `ProductDefinition`s.
pub(crate) fn lower_exact_brep(
    brep: &QifExactBrep,
    mm_per_unit: f64,
    angular_rad_per_unit: Option<f64>,
    owners: &BodyOwners<'_>,
    defs_by_id: &mut BTreeMap<ProductDefinitionId, ProductDefinition>,
    ir: &mut CadIr,
) -> BrepLowerResult {
    let BodyOwners {
        part_body_ids,
        assembly_body_ids,
        root_def_id,
    } = *owners;
    let mut result = BrepLowerResult::default();
    result
        .unlowered_reasons
        .extend(brep.unsupported_elements.iter().cloned());
    result
        .unlowered_reasons
        .extend(brep.invalid_elements.iter().cloned());

    if brep.is_empty() {
        return result;
    }

    // Build candidate geometry records first; only emit those actually referenced
    // by lowered topology so carrier reachability stays spotless.
    let mut candidate_points: BTreeMap<u64, Point> = BTreeMap::new();
    for (&pid, &xyz) in &brep.points {
        match scale_point(xyz, mm_per_unit) {
            Some(pos) => {
                candidate_points.insert(pid, Point::new(ids::point(pid), pos, None));
            }
            None => result
                .unlowered_reasons
                .push(format!("Point id={pid} produced non-finite coordinates")),
        }
    }

    let mut candidate_curves: BTreeMap<u64, Curve> = BTreeMap::new();
    for (&cid, raw) in &brep.curves13 {
        match lower_curve13(cid, raw, mm_per_unit) {
            Ok(curve) => {
                candidate_curves.insert(cid, curve);
            }
            Err(reason) => result.unlowered_reasons.push(reason),
        }
    }

    let mut candidate_pcurves: BTreeMap<u64, Pcurve> = BTreeMap::new();
    for (&cid, raw) in &brep.curves12 {
        match lower_curve12(cid, raw) {
            Ok(pcurve) => {
                candidate_pcurves.insert(cid, pcurve);
            }
            Err(reason) => result.unlowered_reasons.push(reason),
        }
    }

    let mut candidate_surfaces: BTreeMap<u64, Surface> = BTreeMap::new();
    for (&sid, raw) in &brep.surfaces {
        match lower_surface(sid, raw, mm_per_unit, angular_rad_per_unit) {
            Ok(surface) => {
                candidate_surfaces.insert(sid, surface);
            }
            Err(reason) => result.unlowered_reasons.push(reason),
        }
    }

    // Build candidate vertices.
    let mut candidate_vertices: BTreeMap<u64, Vertex> = BTreeMap::new();
    let mut vertex_point_id: BTreeMap<u64, u64> = BTreeMap::new();
    for (&vid, raw) in &brep.vertices {
        let Some(point_id) = raw.point_id else {
            // Leave empty vertices (e.g., stub inventory entries) unlowered.
            result
                .unlowered_reasons
                .push(format!("Vertex id={vid} has no Point reference"));
            continue;
        };
        if !candidate_points.contains_key(&point_id) {
            result.unlowered_reasons.push(format!(
                "Vertex id={vid} references missing or invalid Point id={point_id}"
            ));
            continue;
        }
        let mut vertex = Vertex::new(ids::vertex(vid), ids::point(point_id));
        if let Some(tol) = raw.tolerance {
            vertex.tolerance = PositiveLength::new(tol * mm_per_unit);
        }
        candidate_vertices.insert(vid, vertex);
        vertex_point_id.insert(vid, point_id);
    }

    // Build candidate edges.
    let mut candidate_edges: BTreeMap<u64, Edge> = BTreeMap::new();
    let mut edge_curve_id: BTreeMap<u64, u64> = BTreeMap::new();
    let mut edge_vertex_ids: BTreeMap<u64, (u64, u64)> = BTreeMap::new();
    for (&eid, raw) in &brep.edges {
        let ends = match (raw.vertex_beg, raw.vertex_end) {
            (Some(vb), Some(ve)) => {
                if !candidate_vertices.contains_key(&vb) || !candidate_vertices.contains_key(&ve) {
                    result.unlowered_reasons.push(format!(
                        "Edge id={eid} references missing Vertex ({vb}, {ve})"
                    ));
                    continue;
                }
                Some((vb, ve))
            }
            (None, None) => None,
            _ => {
                result
                    .unlowered_reasons
                    .push(format!("Edge id={eid} specifies only one endpoint vertex"));
                continue;
            }
        };

        let curve_id = match raw.curve_id {
            Some(cid) => {
                if !candidate_curves.contains_key(&cid) {
                    result.unlowered_reasons.push(format!(
                        "Edge id={eid} references missing or invalid Curve13 id={cid}"
                    ));
                    continue;
                }
                Some(cid)
            }
            None => None,
        };

        let param_range = raw.param_range.or_else(|| {
            let cid = curve_id?;
            let curve = candidate_curves.get(&cid)?;
            match (&curve.geometry, ends) {
                (CurveGeometry::Solved(SolvedCurveGeometry::Line(line)), Some((vb, ve))) => {
                    let pb = candidate_points
                        .get(vertex_point_id.get(&vb)?)?
                        .position()
                        .get();
                    let pe = candidate_points
                        .get(vertex_point_id.get(&ve)?)?
                        .position()
                        .get();
                    let origin = line.origin().get();
                    let dir = *line.direction().as_raw();
                    let tb = pb.vector_from(origin).dot(dir);
                    let te = pe.vector_from(origin).dot(dir);
                    let (lo, hi) = if tb <= te { (tb, te) } else { (te, tb) };
                    (lo.is_finite() && hi.is_finite() && hi > lo).then_some([lo, hi])
                }
                (
                    CurveGeometry::Solved(
                        SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_),
                    ),
                    Some((vb, ve)),
                ) if vb == ve => Some([0.0, std::f64::consts::TAU]),
                _ => None,
            }
        });

        let carrier = match EdgeCarrier::new(curve_id.map(ids::curve), param_range) {
            Ok(carrier) => carrier,
            Err(err) => {
                result
                    .unlowered_reasons
                    .push(format!("Edge id={eid} carrier rejected: {err}"));
                continue;
            }
        };

        let edge_ends = ends.map(|(vb, ve)| EdgeEnds::new(ids::vertex(vb), ids::vertex(ve)));
        if let Some((vb, ve)) = ends {
            edge_vertex_ids.insert(eid, (vb, ve));
        }
        if let Some(cid) = curve_id {
            edge_curve_id.insert(eid, cid);
        }
        let mut edge = Edge::new(ids::edge(eid), carrier);
        edge.ends = edge_ends;
        if let Some(tol) = raw.tolerance {
            edge.tolerance = PositiveLength::new(tol * mm_per_unit);
        }
        candidate_edges.insert(eid, edge);
    }

    // Track which entities are actually used by emitted bodies.
    let mut used_points: BTreeSet<u64> = BTreeSet::new();
    let mut used_vertices: BTreeSet<u64> = BTreeSet::new();
    let mut used_curves: BTreeSet<u64> = BTreeSet::new();
    let mut used_pcurves: BTreeSet<u64> = BTreeSet::new();
    let mut used_edges: BTreeSet<u64> = BTreeSet::new();
    let mut used_surfaces: BTreeSet<u64> = BTreeSet::new();

    let mut emitted_bodies: Vec<Body> = Vec::new();
    let mut emitted_regions: Vec<Region> = Vec::new();
    let mut emitted_shells: Vec<Shell> = Vec::new();
    let mut emitted_faces: Vec<Face> = Vec::new();
    let mut emitted_loops: Vec<Loop> = Vec::new();
    let mut emitted_coedges: Vec<Coedge> = Vec::new();
    let mut coedges_by_edge: BTreeMap<u64, Vec<usize>> = BTreeMap::new();

    // Build body owner lookup.
    let mut body_owner: BTreeMap<u64, ProductDefinitionId> = BTreeMap::new();
    for (part_id, body_ids) in part_body_ids {
        let def_id = ids::part(*part_id);
        if defs_by_id.contains_key(&def_id) {
            for &bid in body_ids {
                body_owner.entry(bid).or_insert_with(|| def_id.clone());
            }
        }
    }
    for (asm_id, body_ids) in assembly_body_ids {
        let def_id = ids::assembly(*asm_id);
        if defs_by_id.contains_key(&def_id) {
            for &bid in body_ids {
                body_owner.entry(bid).or_insert_with(|| def_id.clone());
            }
        }
    }

    for (&bid, raw_body) in &brep.bodies {
        let body_id = ids::body(bid);
        let region_id = ids::region(bid);
        let mut shell_entries: Vec<(ShellId, Option<bool>, Vec<u64>)> = Vec::new();

        for &sid in &raw_body.shell_ids {
            if let Some(raw_shell) = brep.shells.get(&sid) {
                shell_entries.push((
                    ids::shell(sid),
                    raw_shell.closed,
                    raw_shell.face_ids.clone(),
                ));
            } else {
                result
                    .unlowered_reasons
                    .push(format!("Body id={bid} references missing Shell id={sid}"));
            }
        }
        if !raw_body.face_ids.is_empty() {
            shell_entries.push((ids::synthetic_shell(bid), None, raw_body.face_ids.clone()));
        }

        let mut region_shell_ids: Vec<ShellId> = Vec::new();
        let mut body_edge_counts: BTreeMap<u64, usize> = BTreeMap::new();
        let mut all_shells_explicitly_closed = !shell_entries.is_empty();
        let mut any_shell_explicitly_open = false;

        for (shell_id, closed_flag, face_ids) in shell_entries {
            if closed_flag == Some(false) {
                any_shell_explicitly_open = true;
            }
            if closed_flag != Some(true) {
                all_shells_explicitly_closed = false;
            }
            let mut shell_face_count = 0_usize;
            for fid in face_ids {
                let Some(raw_face) = brep.faces.get(&fid) else {
                    // May be a FaceMesh rather than an exact Face; skip silently.
                    continue;
                };
                let Some(surface_id) = raw_face.surface_id else {
                    result
                        .unlowered_reasons
                        .push(format!("Face id={fid} has no Surface reference"));
                    continue;
                };
                if !candidate_surfaces.contains_key(&surface_id) {
                    result.unlowered_reasons.push(format!(
                        "Face id={fid} references missing or unlowered Surface id={surface_id}"
                    ));
                    continue;
                }

                let mut face_loop_ids: Vec<LoopId> = Vec::new();
                let mut face_outer_loop: Option<LoopId> = None;
                let mut face_valid = true;
                let mut pending_loops: Vec<Loop> = Vec::new();
                let mut pending_coedges: Vec<(u64, Coedge)> = Vec::new();

                for &lid in &raw_face.loop_ids {
                    let Some(raw_loop) = brep.loops.get(&lid) else {
                        result
                            .unlowered_reasons
                            .push(format!("Face id={fid} references missing Loop id={lid}"));
                        face_valid = false;
                        continue;
                    };
                    if raw_loop.coedges.is_empty() {
                        result
                            .unlowered_reasons
                            .push(format!("Loop id={lid} on Face id={fid} has no coedges"));
                        face_valid = false;
                        continue;
                    }
                    let loop_id = ids::loop_id(lid);
                    let mut ring_coedge_ids: Vec<CoedgeId> =
                        Vec::with_capacity(raw_loop.coedges.len());
                    for (idx, raw_ce) in raw_loop.coedges.iter().enumerate() {
                        if !candidate_edges.contains_key(&raw_ce.edge_id) {
                            result.unlowered_reasons.push(format!(
                                "CoEdge in Loop id={lid} references missing Edge id={}",
                                raw_ce.edge_id
                            ));
                            face_valid = false;
                            continue;
                        }
                        let ce_id = ids::coedge(lid, u64_from_index(idx));
                        let mut pcurves = Vec::new();
                        if let Some(pc_id) = raw_ce.curve12_id {
                            if candidate_pcurves.contains_key(&pc_id) {
                                let parameter_range = raw_ce
                                    .param_range
                                    .and_then(|r| DirectedParameterRange::new(r).ok());
                                let mut pcurve_use = PcurveUse::new(ids::pcurve(pc_id));
                                pcurve_use.isoparametric = raw_ce.isoparametric;
                                pcurve_use.parameter_range = parameter_range;
                                pcurves.push(pcurve_use);
                                used_pcurves.insert(pc_id);
                            } else {
                                result.unlowered_reasons.push(format!(
                                    "CoEdge in Loop id={lid} references unlowered Curve12 id={pc_id}"
                                ));
                            }
                        }
                        let sense = if raw_ce.turned {
                            Sense::Reversed
                        } else {
                            Sense::Forward
                        };
                        let mut ce = Coedge::new(
                            ce_id.clone(),
                            loop_id.clone(),
                            ids::edge(raw_ce.edge_id),
                            ce_id.clone(),
                            sense,
                        );
                        ce.pcurves = pcurves;
                        pending_coedges.push((raw_ce.edge_id, ce));
                        ring_coedge_ids.push(ce_id);
                    }
                    if !ring_coedge_ids.is_empty() && face_valid {
                        if let Ok(ring) = LoopRing::new(ring_coedge_ids, Vec::new()) {
                            let is_outer = raw_face.outer_loop_id == Some(lid)
                                || raw_loop
                                    .form
                                    .as_deref()
                                    .is_some_and(|f| f.eq_ignore_ascii_case("OUTER"));
                            if is_outer && face_outer_loop.is_none() {
                                face_outer_loop = Some(loop_id.clone());
                            }
                            face_loop_ids.push(loop_id.clone());
                            pending_loops.push(Loop {
                                id: loop_id,
                                face: ids::face(fid),
                                boundary: LoopBoundary::Ring(ring),
                            });
                        }
                    }
                }

                if !face_valid {
                    continue;
                }

                let loops = if let Some(outer) = face_outer_loop {
                    let inner = face_loop_ids
                        .into_iter()
                        .filter(|lid| lid != &outer)
                        .collect();
                    FaceLoops::classified(outer, inner)
                } else {
                    let surface_geom = candidate_surfaces.get(&surface_id).map(|s| &s.geometry);
                    let (fl, _unbounded) = FaceLoops::unspecified_on(face_loop_ids, surface_geom);
                    fl
                };

                let face_id = ids::face(fid);
                let sense = if raw_face.turned {
                    Sense::Reversed
                } else {
                    Sense::Forward
                };
                let mut face = Face::new(
                    face_id.clone(),
                    shell_id.clone(),
                    ids::surface(surface_id),
                    sense,
                    loops,
                );
                face.name.clone_from(&raw_face.name);
                if let Some(tol) = raw_face.tolerance {
                    face.tolerance = PositiveLength::new(tol * mm_per_unit);
                }
                used_surfaces.insert(surface_id);
                for (eid, ce) in pending_coedges {
                    used_edges.insert(eid);
                    if let Some(&cid) = edge_curve_id.get(&eid) {
                        used_curves.insert(cid);
                    }
                    if let Some(&(vb, ve)) = edge_vertex_ids.get(&eid) {
                        used_vertices.insert(vb);
                        used_vertices.insert(ve);
                        if let Some(&pb) = vertex_point_id.get(&vb) {
                            used_points.insert(pb);
                        }
                        if let Some(&pe) = vertex_point_id.get(&ve) {
                            used_points.insert(pe);
                        }
                    }
                    let count = body_edge_counts.entry(eid).or_insert(0);
                    *count = count.checked_add(1).unwrap_or(*count);
                    let pos = emitted_coedges.len();
                    emitted_coedges.push(ce);
                    coedges_by_edge.entry(eid).or_default().push(pos);
                }
                emitted_loops.extend(pending_loops);
                emitted_faces.push(face);
                result.map.faces.insert(fid, face_id);
                shell_face_count = shell_face_count.checked_add(1).unwrap_or(shell_face_count);
            }

            if shell_face_count > 0 {
                emitted_shells.push(Shell::new(shell_id.clone(), region_id.clone()));
                region_shell_ids.push(shell_id);
            }
        }

        if region_shell_ids.is_empty() {
            continue;
        }

        let inferred_closed =
            !body_edge_counts.is_empty() && body_edge_counts.values().all(|&count| count >= 2);
        let kind = if any_shell_explicitly_open {
            BodyKind::Sheet
        } else if all_shells_explicitly_closed || inferred_closed {
            BodyKind::Solid
        } else {
            BodyKind::Sheet
        };

        emitted_regions.push(Region::new(region_id, body_id.clone(), region_shell_ids));
        let mut body = Body::new(body_id.clone(), kind);
        body.name.clone_from(&raw_body.name);
        emitted_bodies.push(body);
        result.map.bodies.insert(bid, body_id.clone());

        let owner = body_owner
            .get(&bid)
            .cloned()
            .unwrap_or_else(|| root_def_id.clone());
        if let Some(def) = defs_by_id.get_mut(&owner) {
            if !def.bodies.contains(&body_id) {
                def.bodies.push(body_id);
            }
        }
    }

    // Wire radial_next rings around each shared edge.
    for indices in coedges_by_edge.values() {
        let len = indices.len();
        if len < 2 {
            continue;
        }
        for (slot, &ce_idx) in indices.iter().enumerate() {
            let next_slot = slot
                .checked_add(1)
                .map_or(0, |v| if v >= len { 0 } else { v });
            let next_id = emitted_coedges[indices[next_slot]].id.clone();
            emitted_coedges[ce_idx].radial_next = next_id;
        }
    }

    // Emit only referenced carriers and topology.
    for pid in used_points {
        if let Some(pt) = candidate_points.remove(&pid) {
            ir.geometry.points.push(pt);
        }
    }
    for vid in used_vertices {
        if let Some(v) = candidate_vertices.remove(&vid) {
            result.map.vertices.insert(vid, v.id.clone());
            ir.geometry.vertices.push(v);
        }
    }
    for cid in used_curves {
        if let Some(c) = candidate_curves.remove(&cid) {
            ir.geometry.curves.push(c);
        }
    }
    for pc_id in used_pcurves {
        if let Some(pc) = candidate_pcurves.remove(&pc_id) {
            ir.geometry.pcurves.push(pc);
        }
    }
    for eid in used_edges {
        if let Some(e) = candidate_edges.remove(&eid) {
            result.map.edges.insert(eid, e.id.clone());
            ir.geometry.edges.push(e);
        }
    }
    for sid in used_surfaces {
        if let Some(s) = candidate_surfaces.remove(&sid) {
            ir.geometry.surfaces.push(s);
        }
    }

    ir.geometry.coedges.extend(emitted_coedges);
    ir.geometry.loops.extend(emitted_loops);
    ir.geometry.faces.extend(emitted_faces);
    ir.geometry.shells.extend(emitted_shells);
    ir.geometry.regions.extend(emitted_regions);
    ir.geometry.bodies.extend(emitted_bodies);

    result
}

fn scale_point(raw: [f64; 3], mm_per_unit: f64) -> Option<FinitePoint3> {
    FinitePoint3::new(Point3::new(
        raw[0] * mm_per_unit,
        raw[1] * mm_per_unit,
        raw[2] * mm_per_unit,
    ))
}

fn scale_raw_point(raw: [f64; 3], mm_per_unit: f64) -> Option<Point3> {
    let x = raw[0] * mm_per_unit;
    let y = raw[1] * mm_per_unit;
    let z = raw[2] * mm_per_unit;
    (x.is_finite() && y.is_finite() && z.is_finite()).then_some(Point3::new(x, y, z))
}

fn normalize_vec3(v: [f64; 3]) -> Option<Vector3> {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if !len.is_finite() || len <= MIN_VECTOR_NORM {
        return None;
    }
    Some(Vector3::new(v[0] / len, v[1] / len, v[2] / len))
}

fn orthonormal_pair(axis_raw: [f64; 3], ref_hint: Option<[f64; 3]>) -> Option<(Vector3, Vector3)> {
    let axis = normalize_vec3(axis_raw)?;
    let hint = ref_hint.and_then(normalize_vec3).unwrap_or_else(|| {
        if axis.x.abs() < 0.9 {
            Vector3::new(1.0, 0.0, 0.0)
        } else {
            Vector3::new(0.0, 1.0, 0.0)
        }
    });
    let dot = hint.dot(axis);
    let proj = Vector3::new(
        hint.x - dot * axis.x,
        hint.y - dot * axis.y,
        hint.z - dot * axis.z,
    );
    let reference = normalize_vec3([proj.x, proj.y, proj.z]).or_else(|| {
        let fallback = if axis.x.abs() < 0.9 {
            Vector3::new(1.0, 0.0, 0.0)
        } else {
            Vector3::new(0.0, 1.0, 0.0)
        };
        let d = fallback.dot(axis);
        normalize_vec3([
            fallback.x - d * axis.x,
            fallback.y - d * axis.y,
            fallback.z - d * axis.z,
        ])
    })?;
    Some((axis, reference))
}

fn lower_surface(
    sid: u64,
    raw: &QifSurface,
    mm_per_unit: f64,
    angular_rad_per_unit: Option<f64>,
) -> Result<Surface, String> {
    let solved = match raw {
        QifSurface::Plane {
            origin,
            normal,
            u_axis,
        } => {
            let o = scale_raw_point(*origin, mm_per_unit)
                .ok_or_else(|| format!("Plane id={sid} non-finite origin"))?;
            let (n, u) = orthonormal_pair(*normal, *u_axis)
                .ok_or_else(|| format!("Plane id={sid} invalid frame"))?;
            SolvedSurfaceGeometry::Plane(
                PlaneSurface::try_new(o, n, u).map_err(|e| format!("Plane id={sid}: {e}"))?,
            )
        }
        QifSurface::Cylinder {
            origin,
            axis,
            ref_direction,
            radius,
        } => {
            let o = scale_raw_point(*origin, mm_per_unit)
                .ok_or_else(|| format!("Cylinder id={sid} non-finite origin"))?;
            let (a, r) = orthonormal_pair(*axis, *ref_direction)
                .ok_or_else(|| format!("Cylinder id={sid} invalid frame"))?;
            SolvedSurfaceGeometry::Cylinder(
                CylinderSurface::try_new(o, a, r, *radius * mm_per_unit)
                    .map_err(|e| format!("Cylinder id={sid}: {e}"))?,
            )
        }
        QifSurface::Cone {
            origin,
            axis,
            ref_direction,
            radius,
            ratio,
            half_angle_raw,
            half_angle_unit_attr,
        } => {
            let o = scale_raw_point(*origin, mm_per_unit)
                .ok_or_else(|| format!("Cone id={sid} non-finite origin"))?;
            let (a, r) = orthonormal_pair(*axis, *ref_direction)
                .ok_or_else(|| format!("Cone id={sid} invalid frame"))?;
            let rad_per_unit = half_angle_unit_attr
                .as_deref()
                .and_then(|u| xml_util::resolve_angular_rad_per_unit(None, Some(u), None))
                .or(angular_rad_per_unit)
                .unwrap_or(1.0);
            let half_angle = *half_angle_raw * rad_per_unit;
            SolvedSurfaceGeometry::Cone(
                ConeSurface::try_new(o, a, r, *radius * mm_per_unit, *ratio, half_angle)
                    .map_err(|e| format!("Cone id={sid}: {e}"))?,
            )
        }
        QifSurface::Sphere {
            center,
            axis,
            ref_direction,
            radius,
        } => {
            let c = scale_raw_point(*center, mm_per_unit)
                .ok_or_else(|| format!("Sphere id={sid} non-finite center"))?;
            let (a, r) = orthonormal_pair(*axis, *ref_direction)
                .ok_or_else(|| format!("Sphere id={sid} invalid frame"))?;
            SolvedSurfaceGeometry::Sphere(
                SphereSurface::try_new(c, a, r, *radius * mm_per_unit)
                    .map_err(|e| format!("Sphere id={sid}: {e}"))?,
            )
        }
        QifSurface::Torus {
            center,
            axis,
            ref_direction,
            major_radius,
            minor_radius,
        } => {
            let c = scale_raw_point(*center, mm_per_unit)
                .ok_or_else(|| format!("Torus id={sid} non-finite center"))?;
            let (a, r) = orthonormal_pair(*axis, *ref_direction)
                .ok_or_else(|| format!("Torus id={sid} invalid frame"))?;
            SolvedSurfaceGeometry::Torus(
                TorusSurface::try_new(
                    c,
                    a,
                    r,
                    *major_radius * mm_per_unit,
                    *minor_radius * mm_per_unit,
                )
                .map_err(|e| format!("Torus id={sid}: {e}"))?,
            )
        }
        QifSurface::Nurbs {
            u_degree,
            v_degree,
            u_knots,
            v_knots,
            control_points,
            weights,
            u_periodic,
            v_periodic,
        } => {
            let mut scaled_rows = Vec::with_capacity(control_points.len());
            for row in control_points {
                let mut scaled_row = Vec::with_capacity(row.len());
                for &pt in row {
                    scaled_row.push(
                        scale_raw_point(pt, mm_per_unit)
                            .ok_or_else(|| format!("Nurbs23 id={sid} non-finite pole"))?,
                    );
                }
                scaled_rows.push(scaled_row);
            }
            let poles = if let Some(w_grid) = weights {
                let mut w_rows = Vec::with_capacity(scaled_rows.len());
                for (p_row, w_row) in scaled_rows.into_iter().zip(w_grid) {
                    if p_row.len() != w_row.len() {
                        return Err(format!("Nurbs23 id={sid} weight row length mismatch"));
                    }
                    let mut wp_row = Vec::with_capacity(p_row.len());
                    for (pt, &w) in p_row.into_iter().zip(w_row) {
                        let weight = cadmpeg_ir::scalar::NonZeroReal::new(w)
                            .ok_or_else(|| format!("Nurbs23 id={sid} invalid weight {w}"))?;
                        wp_row
                            .push(cadmpeg_ir::geometry::nurbs::WeightedPole3 { point: pt, weight });
                    }
                    w_rows.push(wp_row);
                }
                NurbsPoleGrid::Rational { rows: w_rows }
            } else {
                NurbsPoleGrid::Polynomial { rows: scaled_rows }
            };
            let u_axis = NurbsSurfaceAxis::new(*u_degree, u_knots.clone(), *u_periodic);
            let v_axis = NurbsSurfaceAxis::new(*v_degree, v_knots.clone(), *v_periodic);
            let surf = NurbsSurface::new(u_axis, v_axis, poles, false)
                .map_err(|e| format!("Nurbs23 id={sid}: {e}"))?;
            SolvedSurfaceGeometry::Nurbs(surf)
        }
        QifSurface::Unsupported { kind } => {
            return Err(format!("Surface `{kind}` id={sid} is not supported"));
        }
    };
    Ok(Surface::new(
        ids::surface(sid),
        SurfaceGeometry::Solved(solved),
    ))
}

fn lower_curve13(cid: u64, raw: &QifCurve13, mm_per_unit: f64) -> Result<Curve, String> {
    let solved = match raw {
        QifCurve13::Line { origin, direction } => {
            let o = scale_raw_point(*origin, mm_per_unit)
                .ok_or_else(|| format!("Line13 id={cid} non-finite origin"))?;
            let d = normalize_vec3(*direction)
                .ok_or_else(|| format!("Line13 id={cid} zero direction"))?;
            SolvedCurveGeometry::Line(
                LineCurve::try_new(o, d).map_err(|e| format!("Line13 id={cid}: {e}"))?,
            )
        }
        QifCurve13::Circle {
            center,
            axis,
            ref_direction,
            radius,
        } => {
            let c = scale_raw_point(*center, mm_per_unit)
                .ok_or_else(|| format!("Circle13 id={cid} non-finite center"))?;
            let (a, r) = orthonormal_pair(*axis, *ref_direction)
                .ok_or_else(|| format!("Circle13 id={cid} invalid frame"))?;
            SolvedCurveGeometry::Circle(
                CircleCurve::try_new(c, a, r, *radius * mm_per_unit)
                    .map_err(|e| format!("Circle13 id={cid}: {e}"))?,
            )
        }
        QifCurve13::Ellipse {
            center,
            axis,
            major_direction,
            major_radius,
            minor_radius,
        } => {
            let c = scale_raw_point(*center, mm_per_unit)
                .ok_or_else(|| format!("Ellipse13 id={cid} non-finite center"))?;
            let (a, m) = orthonormal_pair(*axis, Some(*major_direction))
                .ok_or_else(|| format!("Ellipse13 id={cid} invalid frame"))?;
            SolvedCurveGeometry::Ellipse(
                EllipseCurve::try_new(
                    c,
                    a,
                    m,
                    *major_radius * mm_per_unit,
                    *minor_radius * mm_per_unit,
                )
                .map_err(|e| format!("Ellipse13 id={cid}: {e}"))?,
            )
        }
        QifCurve13::Nurbs {
            degree,
            knots,
            control_points,
            weights,
            periodic,
        } => {
            let mut scaled = Vec::with_capacity(control_points.len());
            for &pt in control_points {
                scaled.push(
                    scale_raw_point(pt, mm_per_unit)
                        .ok_or_else(|| format!("Nurbs13 id={cid} non-finite pole"))?,
                );
            }
            let curve =
                NurbsCurve::from_lanes(*degree, knots.clone(), scaled, weights.clone(), *periodic)
                    .map_err(|e| format!("Nurbs13 id={cid}: {e}"))?;
            SolvedCurveGeometry::Nurbs(curve)
        }
        QifCurve13::Unsupported { kind } => {
            return Err(format!("Curve13 `{kind}` id={cid} is not supported"));
        }
    };
    Ok(Curve::new(ids::curve(cid), CurveGeometry::Solved(solved)))
}

fn lower_curve12(cid: u64, raw: &QifCurve12) -> Result<Pcurve, String> {
    let geometry = match raw {
        QifCurve12::Line { origin, direction } => PcurveGeometry::Line(
            LinePcurve::try_new(
                Point2::new(origin[0], origin[1]),
                Point2::new(direction[0], direction[1]),
            )
            .map_err(|e| format!("Line12 id={cid}: {e}"))?,
        ),
        QifCurve12::Circle {
            center,
            x_axis,
            y_axis,
            radius,
        } => PcurveGeometry::Circle(
            CirclePcurve::try_new(
                Point2::new(center[0], center[1]),
                Point2::new(x_axis[0], x_axis[1]),
                Point2::new(y_axis[0], y_axis[1]),
                *radius,
            )
            .map_err(|e| format!("Circle12 id={cid}: {e}"))?,
        ),
        QifCurve12::Nurbs {
            degree,
            knots,
            control_points,
            weights,
            periodic,
        } => {
            let pts: Vec<Point2> = control_points
                .iter()
                .map(|&[u, v]| Point2::new(u, v))
                .collect();
            let nurbs =
                PcurveNurbs::from_lanes(*degree, knots.clone(), pts, weights.clone(), *periodic)
                    .map_err(|e| format!("Nurbs12 id={cid}: {e}"))?;
            PcurveGeometry::Nurbs { nurbs }
        }
        QifCurve12::Unsupported { kind } => {
            return Err(format!("Curve12 `{kind}` id={cid} is not supported"));
        }
    };
    Ok(Pcurve {
        id: ids::pcurve(cid),
        geometry,
        metadata: PcurveMetadata::default(),
    })
}
