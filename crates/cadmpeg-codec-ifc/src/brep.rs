// SPDX-License-Identifier: Apache-2.0
//! Exact ISO 16739-1 `IFCADVANCEDBREP` / `IFCADVANCEDBREPWITHVOIDS` lowering
//! into neutral CADIR B-rep topology and analytic/NURBS surface and curve carriers.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;
use std::f64::consts::TAU;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::analytic::{
    CircleCurve, ConeSurface, CylinderSurface, EllipseCurve, LineCurve, PlaneSurface,
    SphereSurface, TorusSurface,
};
use cadmpeg_ir::geometry::nurbs::{
    nurbs_domain_knots, KnotVector, NurbsCurve, NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes,
};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PointId, RegionId, ShellId, SurfaceId,
    VertexId,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{
    Angle, FinitePoint3, FiniteReal, NonNegativeLength, NonZeroLength, OrthonormalFrame3,
    ParameterInterval, PositiveLength, PositiveReal,
};
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary,
    LoopRing, Point, Region, Sense, Shell, Vertex,
};

use crate::geom_math::{
    axis2_placement_any, cartesian_point_3d, cross, direction_3d, dot, normalize, sub, Vec3,
};
use crate::parse::{EntityGraph, EntityRecord, IfcValue};

// resource-cap: MAX_BREP_FACES = 2
const MAX_BREP_FACES: usize = 250_000;

// resource-cap: MAX_BREP_EDGES = 2
const MAX_BREP_EDGES: usize = 500_000;

// resource-cap: MAX_BREP_VERTS = 2
const MAX_BREP_VERTS: usize = 500_000;

// resource-cap: MAX_NURBS_POLES = 2
const MAX_NURBS_POLES: usize = 100_000;

// resource-cap: MAX_BSPLINE_DEGREE = 1
const MAX_BSPLINE_DEGREE: usize = 32;

const CLOSE_POINT_TOL: f64 = 1e-6;
const FULL_TURN_TOL: f64 = 1e-6;
const MIN_VECTOR_LEN: f64 = 1e-12;

/// Outcome of attempting to decode an `IFCADVANCEDBREP` or `IFCADVANCEDBREPWITHVOIDS`.
pub(crate) enum BrepOutcome {
    Emitted(BodyId),
    Unsupported(String),
    Invalid(String),
}

/// Decodes an `IFCADVANCEDBREP` or `IFCADVANCEDBREPWITHVOIDS` into an exact CADIR `Body`.
pub(crate) fn decode_advanced_brep(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    graph: &EntityGraph,
    item: &EntityRecord,
    length_to_mm: f64,
    angle_to_rad: f64,
    name: Option<&str>,
) -> Result<BrepOutcome, CodecError> {
    let Some(outer_id) = item.ref_arg(0) else {
        return Ok(BrepOutcome::Invalid(
            "missing Outer IFCCLOSEDSHELL reference".to_owned(),
        ));
    };
    let mut shell_ids = vec![outer_id];
    if item.type_name == "IFCADVANCEDBREPWITHVOIDS" {
        if let Some(void_refs) = item.list_arg(1) {
            for v in void_refs {
                if let Some(vid) = v.as_ref_id() {
                    shell_ids.push(vid);
                }
            }
        }
    }

    // Validate all shells exist and are IFCCLOSEDSHELL (or IFCOPENSHELL).
    for &sid in &shell_ids {
        let Some(srec) = graph.get(sid) else {
            return Ok(BrepOutcome::Invalid(format!(
                "shell entity #{sid} not found"
            )));
        };
        if srec.type_name != "IFCCLOSEDSHELL" && srec.type_name != "IFCOPENSHELL" {
            return Ok(BrepOutcome::Invalid(format!(
                "expected IFCCLOSEDSHELL for #{sid}, got {}",
                srec.type_name
            )));
        }
    }

    let mut stage = BrepStage::new(item.id, graph, length_to_mm, angle_to_rad);
    let mut emitted_shell_ids = Vec::with_capacity(shell_ids.len());
    for &sid in &shell_ids {
        match stage.stage_shell(sid) {
            Ok(cadir_shell_id) => emitted_shell_ids.push(cadir_shell_id),
            Err(StageErr::Unsupported(what)) => return Ok(BrepOutcome::Unsupported(what)),
            Err(StageErr::Invalid(msg)) => return Ok(BrepOutcome::Invalid(msg)),
        }
    }

    if stage.faces.is_empty() {
        return Ok(BrepOutcome::Invalid(
            "advanced brep contains no valid faces".to_owned(),
        ));
    }

    // Wire radial_next cycles around each shared Edge.
    let mut coedges_by_edge: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (ci, ce) in stage.coedges.iter().enumerate() {
        if let Some(&ei) = stage.edge_pos_by_id.get(ce.edge.as_str()) {
            coedges_by_edge.entry(ei).or_default().push(ci);
        }
    }
    for indices in coedges_by_edge.values() {
        let len = indices.len();
        for pos in 0..len {
            let cur = indices[pos];
            let next_pos = pos
                .checked_add(1)
                .and_then(|v| v.checked_rem(len))
                .unwrap_or(0);
            let next_id = stage.coedges[indices[next_pos]].id.clone();
            stage.coedges[cur].radial_next = next_id;
        }
    }

    let body_id = BodyId::mint(format!("ifc:model:body#brep-{}", item.id))
        .map_err(|e| CodecError::malformed(format_args!("body id: {e}")))?;
    let region_id = RegionId::mint(format!("ifc:model:region#brep-{}", item.id))
        .map_err(|e| CodecError::malformed(format_args!("region id: {e}")))?;

    // Check budget charges once staged (prevents leaving orphan arenas on failure).
    let entity_count = stage
        .points
        .len()
        .checked_add(stage.vertices.len())
        .and_then(|v| v.checked_add(stage.curves.len()))
        .and_then(|v| v.checked_add(stage.surfaces.len()))
        .and_then(|v| v.checked_add(stage.edges.len()))
        .and_then(|v| v.checked_add(stage.coedges.len()))
        .and_then(|v| v.checked_add(stage.loops.len()))
        .and_then(|v| v.checked_add(stage.faces.len()))
        .and_then(|v| v.checked_add(stage.shells.len()))
        .and_then(|v| v.checked_add(2))
        .ok_or_else(|| CodecError::malformed("brep entity count overflow"))?;
    ctx.charge_entities(
        cadmpeg_core::decode::u64_from_index(entity_count),
        "IFC advanced brep topology",
    )?;

    let mut body = Body::new(body_id.clone(), BodyKind::Solid);
    body.name = name.map(str::to_owned);
    let region = Region::new(region_id, body_id.clone(), emitted_shell_ids);

    ir.geometry.bodies.push(body);
    ir.geometry.regions.push(region);
    ir.geometry.shells.append(&mut stage.shells);
    ir.geometry.faces.append(&mut stage.faces);
    ir.geometry.loops.append(&mut stage.loops);
    ir.geometry.coedges.append(&mut stage.coedges);
    ir.geometry.edges.append(&mut stage.edges);
    ir.geometry.vertices.append(&mut stage.vertices);
    ir.geometry.points.append(&mut stage.points);
    ir.geometry.surfaces.append(&mut stage.surfaces);
    ir.geometry.curves.append(&mut stage.curves);

    Ok(BrepOutcome::Emitted(body_id))
}

pub(crate) enum StageErr {
    Unsupported(String),
    Invalid(String),
}

struct BrepStage<'a> {
    brep_id: u64,
    graph: &'a EntityGraph,
    length_to_mm: f64,
    angle_to_rad: f64,
    region_id: Option<RegionId>,
    points: Vec<Point>,
    vertices: Vec<Vertex>,
    curves: Vec<Curve>,
    surfaces: Vec<Surface>,
    edges: Vec<Edge>,
    coedges: Vec<Coedge>,
    loops: Vec<Loop>,
    faces: Vec<Face>,
    shells: Vec<Shell>,
    point_by_ifc: BTreeMap<u64, PointId>,
    vertex_by_ifc: BTreeMap<u64, (VertexId, Vec3)>,
    surface_by_ifc: BTreeMap<u64, SurfaceId>,
    curve_by_ifc: BTreeMap<u64, (CurveId, CurveMeta)>,
    edge_by_ifc: BTreeMap<u64, EdgeId>,
    edge_pos_by_id: BTreeMap<String, usize>,
    next_coedge_seq: usize,
    next_loop_seq: usize,
    next_edge_seq: usize,
}

#[derive(Debug, Clone)]
enum CurveMeta {
    Line {
        origin: Vec3,
        unit_dir: Vec3,
    },
    Circle {
        center: Vec3,
        x_axis: Vec3,
        y_axis: Vec3,
        radius: f64,
    },
    Ellipse {
        center: Vec3,
        x_axis: Vec3,
        y_axis: Vec3,
        rx: f64,
        ry: f64,
    },
    Nurbs(NurbsCurve),
}

impl<'a> BrepStage<'a> {
    fn new(brep_id: u64, graph: &'a EntityGraph, length_to_mm: f64, angle_to_rad: f64) -> Self {
        let region_id = RegionId::mint(format!("ifc:model:region#brep-{brep_id}")).ok();
        Self {
            brep_id,
            graph,
            length_to_mm,
            angle_to_rad,
            region_id,
            points: Vec::new(),
            vertices: Vec::new(),
            curves: Vec::new(),
            surfaces: Vec::new(),
            edges: Vec::new(),
            coedges: Vec::new(),
            loops: Vec::new(),
            faces: Vec::new(),
            shells: Vec::new(),
            point_by_ifc: BTreeMap::new(),
            vertex_by_ifc: BTreeMap::new(),
            surface_by_ifc: BTreeMap::new(),
            curve_by_ifc: BTreeMap::new(),
            edge_by_ifc: BTreeMap::new(),
            edge_pos_by_id: BTreeMap::new(),
            next_coedge_seq: 0,
            next_loop_seq: 0,
            next_edge_seq: 0,
        }
    }

    fn stage_shell(&mut self, ifc_shell_id: u64) -> Result<ShellId, StageErr> {
        let shell_rec = self
            .graph
            .get(ifc_shell_id)
            .ok_or_else(|| StageErr::Invalid(format!("shell #{ifc_shell_id} not found")))?;
        let face_refs = shell_rec
            .list_arg(0)
            .ok_or_else(|| StageErr::Invalid(format!("shell #{ifc_shell_id} missing CfsFaces")))?;
        if face_refs.len() > MAX_BREP_FACES {
            return Err(StageErr::Invalid("shell face count exceeds cap".to_owned()));
        }
        let region_id = self
            .region_id
            .clone()
            .ok_or_else(|| StageErr::Invalid("invalid region id".to_owned()))?;
        let shell_id = ShellId::mint(format!(
            "ifc:model:shell#brep-{}-{ifc_shell_id}",
            self.brep_id
        ))
        .map_err(|e| StageErr::Invalid(format!("shell id: {e}")))?;
        self.shells.push(Shell::new(shell_id.clone(), region_id));

        for fref in face_refs {
            let Some(ifc_face_id) = fref.as_ref_id() else {
                continue;
            };
            self.stage_face(&shell_id, ifc_face_id)?;
        }
        Ok(shell_id)
    }

    fn stage_face(&mut self, shell_id: &ShellId, ifc_face_id: u64) -> Result<(), StageErr> {
        let face_rec = self
            .graph
            .get(ifc_face_id)
            .ok_or_else(|| StageErr::Invalid(format!("face #{ifc_face_id} not found")))?;
        if face_rec.type_name != "IFCADVANCEDFACE" && face_rec.type_name != "IFCFACESURFACE" {
            return Err(StageErr::Unsupported(format!(
                "face entity {}",
                face_rec.type_name
            )));
        }
        let bounds = face_rec
            .list_arg(0)
            .ok_or_else(|| StageErr::Invalid(format!("face #{ifc_face_id} missing Bounds")))?;
        let surf_id = face_rec
            .ref_arg(1)
            .ok_or_else(|| StageErr::Invalid(format!("face #{ifc_face_id} missing FaceSurface")))?;
        let same_sense = face_rec.bool_arg(2).unwrap_or(true);
        let cadir_surf_id = self.intern_surface(surf_id)?;

        let face_id = FaceId::mint(format!(
            "ifc:model:face#brep-{}-{ifc_face_id}",
            self.brep_id
        ))
        .map_err(|e| StageErr::Invalid(format!("face id: {e}")))?;

        let mut outer_loop: Option<LoopId> = None;
        let mut inner_loops: Vec<LoopId> = Vec::new();
        for bref in bounds {
            let Some(ifc_bound_id) = bref.as_ref_id() else {
                continue;
            };
            let bound_rec = self
                .graph
                .get(ifc_bound_id)
                .ok_or_else(|| StageErr::Invalid(format!("bound #{ifc_bound_id} not found")))?;
            let is_outer = bound_rec.type_name == "IFCFACEOUTERBOUND";
            if !is_outer && bound_rec.type_name != "IFCFACEBOUND" {
                return Err(StageErr::Unsupported(format!(
                    "face bound entity {}",
                    bound_rec.type_name
                )));
            }
            let loop_ifc_id = bound_rec.ref_arg(0).ok_or_else(|| {
                StageErr::Invalid(format!("bound #{ifc_bound_id} missing Bound loop"))
            })?;
            let bound_orientation = bound_rec.bool_arg(1).unwrap_or(true);
            let cadir_loop_id = self.stage_loop(&face_id, loop_ifc_id, bound_orientation)?;
            if is_outer {
                if let Some(prev) = outer_loop.replace(cadir_loop_id) {
                    inner_loops.push(prev);
                }
            } else {
                inner_loops.push(cadir_loop_id);
            }
        }

        let face_loops = match outer_loop {
            Some(outer) => FaceLoops::classified(outer, inner_loops),
            None => FaceLoops::unspecified(inner_loops),
        };
        let sense = if same_sense {
            Sense::Forward
        } else {
            Sense::Reversed
        };
        self.faces.push(Face::new(
            face_id,
            shell_id.clone(),
            cadir_surf_id,
            sense,
            face_loops,
        ));
        Ok(())
    }

    fn stage_loop(
        &mut self,
        face_id: &FaceId,
        ifc_loop_id: u64,
        bound_orientation: bool,
    ) -> Result<LoopId, StageErr> {
        let loop_rec = self
            .graph
            .get(ifc_loop_id)
            .ok_or_else(|| StageErr::Invalid(format!("loop #{ifc_loop_id} not found")))?;
        let seq = self.next_loop_seq;
        self.next_loop_seq = seq
            .checked_add(1)
            .ok_or_else(|| StageErr::Invalid("loop counter overflow".to_owned()))?;
        let loop_id = LoopId::mint(format!("ifc:model:loop#brep-{}-{seq}", self.brep_id))
            .map_err(|e| StageErr::Invalid(format!("loop id: {e}")))?;

        match loop_rec.type_name.as_str() {
            "IFCVERTEXLOOP" => {
                let v_ifc_id = loop_rec.ref_arg(0).ok_or_else(|| {
                    StageErr::Invalid(format!("IFCVERTEXLOOP #{ifc_loop_id} missing LoopVertex"))
                })?;
                let (vertex_id, _) = self.intern_vertex(v_ifc_id)?;
                self.loops.push(Loop {
                    id: loop_id.clone(),
                    face: face_id.clone(),
                    boundary: LoopBoundary::Vertex {
                        vertex: vertex_id,
                        pcurves: Vec::new(),
                    },
                });
                Ok(loop_id)
            }
            "IFCEDGELOOP" => {
                let oe_refs = loop_rec.list_arg(0).ok_or_else(|| {
                    StageErr::Invalid(format!("IFCEDGELOOP #{ifc_loop_id} missing EdgeList"))
                })?;
                if oe_refs.is_empty() {
                    return Err(StageErr::Invalid(format!(
                        "IFCEDGELOOP #{ifc_loop_id} is empty"
                    )));
                }
                let mut coedge_ids: Vec<CoedgeId> = Vec::with_capacity(oe_refs.len());
                let iter: Box<dyn Iterator<Item = &IfcValue>> = if bound_orientation {
                    Box::new(oe_refs.iter())
                } else {
                    Box::new(oe_refs.iter().rev())
                };
                for oe_val in iter {
                    let oe_id = oe_val.as_ref_id().ok_or_else(|| {
                        StageErr::Invalid(format!(
                            "IFCEDGELOOP #{ifc_loop_id} edge entry is not a ref"
                        ))
                    })?;
                    let oe_rec = self.graph.get(oe_id).ok_or_else(|| {
                        StageErr::Invalid(format!("oriented edge #{oe_id} not found"))
                    })?;
                    let (edge_curve_ifc_id, oe_orient) = match oe_rec.type_name.as_str() {
                        "IFCORIENTEDEDGE" => {
                            let elem = oe_rec.ref_arg(2).ok_or_else(|| {
                                StageErr::Invalid(format!(
                                    "IFCORIENTEDEDGE #{oe_id} missing EdgeElement"
                                ))
                            })?;
                            let orient = oe_rec.bool_arg(3).unwrap_or(true);
                            (elem, orient)
                        }
                        "IFCEDGECURVE" => (oe_id, true),
                        other => {
                            return Err(StageErr::Unsupported(format!("loop edge entity {other}")));
                        }
                    };
                    let (edge_id, edge_same_sense) = self.intern_edge_curve(edge_curve_ifc_id)?;
                    // Combine bound orientation, oriented-edge orientation, and edge curve sense.
                    // Because `intern_edge_curve` flips `Edge.ends` when `edge_same_sense == false`,
                    // `edge.ends` always runs in the curve parameter direction!
                    let traverse_forward = (oe_orient == edge_same_sense) == bound_orientation;
                    let sense = if traverse_forward {
                        Sense::Forward
                    } else {
                        Sense::Reversed
                    };
                    let cseq = self.next_coedge_seq;
                    self.next_coedge_seq = cseq
                        .checked_add(1)
                        .ok_or_else(|| StageErr::Invalid("coedge counter overflow".to_owned()))?;
                    let cid =
                        CoedgeId::mint(format!("ifc:model:coedge#brep-{}-{cseq}", self.brep_id))
                            .map_err(|e| StageErr::Invalid(format!("coedge id: {e}")))?;
                    self.coedges.push(Coedge::new(
                        cid.clone(),
                        loop_id.clone(),
                        edge_id,
                        cid.clone(),
                        sense,
                    ));
                    coedge_ids.push(cid);
                }
                let ring = LoopRing::new(coedge_ids, Vec::new())
                    .map_err(|e| StageErr::Invalid(format!("loop ring: {e}")))?;
                self.loops.push(Loop {
                    id: loop_id.clone(),
                    face: face_id.clone(),
                    boundary: LoopBoundary::Ring(ring),
                });
                Ok(loop_id)
            }
            other => Err(StageErr::Unsupported(format!("face loop entity {other}"))),
        }
    }

    fn intern_point(&mut self, ifc_pt_id: u64) -> Result<(PointId, Vec3), StageErr> {
        let pos = cartesian_point_3d(self.graph, ifc_pt_id, self.length_to_mm)
            .ok_or_else(|| StageErr::Invalid(format!("IFCCARTESIANPOINT #{ifc_pt_id} invalid")))?;
        if let Some(existing) = self.point_by_ifc.get(&ifc_pt_id) {
            return Ok((existing.clone(), pos));
        }
        let pid = PointId::mint(format!("ifc:model:point#brep-{}-{ifc_pt_id}", self.brep_id))
            .map_err(|e| StageErr::Invalid(format!("point id: {e}")))?;
        let fp = FinitePoint3::new(Point3::new(pos[0], pos[1], pos[2]))
            .ok_or_else(|| StageErr::Invalid("non-finite point".to_owned()))?;
        self.points.push(Point::new(pid.clone(), fp, None));
        self.point_by_ifc.insert(ifc_pt_id, pid.clone());
        Ok((pid, pos))
    }

    fn intern_vertex(&mut self, ifc_v_id: u64) -> Result<(VertexId, Vec3), StageErr> {
        if let Some((vid, pos)) = self.vertex_by_ifc.get(&ifc_v_id) {
            return Ok((vid.clone(), *pos));
        }
        if self.vertices.len() >= MAX_BREP_VERTS {
            return Err(StageErr::Invalid("vertex count exceeds cap".to_owned()));
        }
        let vrec = self
            .graph
            .get(ifc_v_id)
            .ok_or_else(|| StageErr::Invalid(format!("IFCVERTEXPOINT #{ifc_v_id} not found")))?;
        if vrec.type_name != "IFCVERTEXPOINT" {
            return Err(StageErr::Unsupported(format!(
                "vertex entity {}",
                vrec.type_name
            )));
        }
        let pt_ifc_id = vrec.ref_arg(0).ok_or_else(|| {
            StageErr::Invalid(format!("IFCVERTEXPOINT #{ifc_v_id} missing VertexGeometry"))
        })?;
        let (pt_id, pos) = self.intern_point(pt_ifc_id)?;
        let vid = VertexId::mint(format!("ifc:model:vertex#brep-{}-{ifc_v_id}", self.brep_id))
            .map_err(|e| StageErr::Invalid(format!("vertex id: {e}")))?;
        self.vertices.push(Vertex::new(vid.clone(), pt_id));
        self.vertex_by_ifc.insert(ifc_v_id, (vid.clone(), pos));
        Ok((vid, pos))
    }

    fn intern_surface(&mut self, ifc_surf_id: u64) -> Result<SurfaceId, StageErr> {
        if let Some(existing) = self.surface_by_ifc.get(&ifc_surf_id) {
            return Ok(existing.clone());
        }
        let srec = self
            .graph
            .get(ifc_surf_id)
            .ok_or_else(|| StageErr::Invalid(format!("surface #{ifc_surf_id} not found")))?;
        let solved =
            decode_surface_geometry(self.graph, srec, self.length_to_mm, self.angle_to_rad)?;
        let sid = SurfaceId::mint(format!(
            "ifc:model:surface#brep-{}-{ifc_surf_id}",
            self.brep_id
        ))
        .map_err(|e| StageErr::Invalid(format!("surface id: {e}")))?;
        self.surfaces
            .push(Surface::new(sid.clone(), SurfaceGeometry::Solved(solved)));
        self.surface_by_ifc.insert(ifc_surf_id, sid.clone());
        Ok(sid)
    }

    fn intern_curve(&mut self, ifc_curve_id: u64) -> Result<(CurveId, CurveMeta), StageErr> {
        if let Some(found) = self.curve_by_ifc.get(&ifc_curve_id) {
            return Ok(found.clone());
        }
        let crec = self
            .graph
            .get(ifc_curve_id)
            .ok_or_else(|| StageErr::Invalid(format!("curve #{ifc_curve_id} not found")))?;
        let (solved, meta) = decode_curve_geometry(self.graph, crec, self.length_to_mm)?;
        let cid = CurveId::mint(format!(
            "ifc:model:curve#brep-{}-{ifc_curve_id}",
            self.brep_id
        ))
        .map_err(|e| StageErr::Invalid(format!("curve id: {e}")))?;
        self.curves
            .push(Curve::new(cid.clone(), CurveGeometry::Solved(solved)));
        self.curve_by_ifc
            .insert(ifc_curve_id, (cid.clone(), meta.clone()));
        Ok((cid, meta))
    }

    fn intern_edge_curve(&mut self, ifc_edge_id: u64) -> Result<(EdgeId, bool), StageErr> {
        let erec = self
            .graph
            .get(ifc_edge_id)
            .ok_or_else(|| StageErr::Invalid(format!("IFCEDGECURVE #{ifc_edge_id} not found")))?;
        if erec.type_name != "IFCEDGECURVE" {
            return Err(StageErr::Unsupported(format!(
                "edge entity {}",
                erec.type_name
            )));
        }
        let same_sense = erec.bool_arg(3).unwrap_or(true);
        if let Some(existing) = self.edge_by_ifc.get(&ifc_edge_id) {
            return Ok((existing.clone(), same_sense));
        }
        if self.edges.len() >= MAX_BREP_EDGES {
            return Err(StageErr::Invalid("edge count exceeds cap".to_owned()));
        }

        let start_ifc = erec.ref_arg(0);
        let end_ifc = erec.ref_arg(1);
        let geom_ifc = erec.ref_arg(2).ok_or_else(|| {
            StageErr::Invalid(format!("IFCEDGECURVE #{ifc_edge_id} missing EdgeGeometry"))
        })?;
        let (curve_id, meta) = self.intern_curve(geom_ifc)?;

        let start_opt = match start_ifc {
            Some(id) => Some(self.intern_vertex(id)?),
            None => None,
        };
        let end_opt = match end_ifc {
            Some(id) => Some(self.intern_vertex(id)?),
            None => None,
        };

        // Align Edge.ends with curve parameter direction.
        let (ends, p_start, p_end, is_closed_edge) = match (start_opt, end_opt) {
            (Some((vs, ps)), Some((ve, pe))) => {
                let closed = vs == ve;
                if same_sense {
                    (Some(EdgeEnds::new(vs, ve)), Some(ps), Some(pe), closed)
                } else {
                    (Some(EdgeEnds::new(ve, vs)), Some(pe), Some(ps), closed)
                }
            }
            (None, None) => (None, None, None, true),
            _ => {
                return Err(StageErr::Invalid(format!(
                    "IFCEDGECURVE #{ifc_edge_id} has only one endpoint vertex"
                )));
            }
        };

        let carrier = compute_edge_carrier(curve_id, &meta, p_start, p_end, is_closed_edge);

        let eseq = self.next_edge_seq;
        self.next_edge_seq = eseq
            .checked_add(1)
            .ok_or_else(|| StageErr::Invalid("edge counter overflow".to_owned()))?;
        let eid = EdgeId::mint(format!("ifc:model:edge#brep-{}-{eseq}", self.brep_id))
            .map_err(|e| StageErr::Invalid(format!("edge id: {e}")))?;
        let pos = self.edges.len();
        self.edge_pos_by_id.insert(eid.as_str().to_owned(), pos);
        self.edges.push(Edge {
            ends,
            ..Edge::new(eid.clone(), carrier)
        });
        self.edge_by_ifc.insert(ifc_edge_id, eid.clone());
        Ok((eid, same_sense))
    }
}

fn compute_edge_carrier(
    curve_id: CurveId,
    meta: &CurveMeta,
    p_start: Option<Vec3>,
    p_end: Option<Vec3>,
    is_closed: bool,
) -> EdgeCarrier {
    match meta {
        CurveMeta::Line { origin, unit_dir } => {
            if let (Some(ps), Some(pe)) = (p_start, p_end) {
                let t0 = dot(sub(ps, *origin), *unit_dir);
                let t1 = dot(sub(pe, *origin), *unit_dir);
                if t0.is_finite() && t1.is_finite() && t1 >= t0 {
                    if let Ok(interval) = ParameterInterval::new([t0, t1]) {
                        return EdgeCarrier::Bounded(curve_id, interval);
                    }
                }
            }
            EdgeCarrier::Curve(curve_id)
        }
        CurveMeta::Circle {
            center,
            x_axis,
            y_axis,
            radius,
        } => {
            if is_closed {
                if let Ok(interval) = ParameterInterval::new([0.0, TAU]) {
                    return EdgeCarrier::Bounded(curve_id, interval);
                }
                return EdgeCarrier::Curve(curve_id);
            }
            if let (Some(ps), Some(pe)) = (p_start, p_end) {
                let angle_of = |p: Vec3| -> f64 {
                    let rel = sub(p, *center);
                    let lx = dot(rel, *x_axis) / *radius;
                    let ly = dot(rel, *y_axis) / *radius;
                    ly.atan2(lx).rem_euclid(TAU)
                };
                let t0 = angle_of(ps);
                let raw_end = angle_of(pe);
                let mut sweep = (raw_end - t0).rem_euclid(TAU);
                if sweep <= FULL_TURN_TOL {
                    sweep = TAU;
                }
                let t1 = t0 + sweep;
                if let Ok(interval) = ParameterInterval::new([t0, t1]) {
                    return EdgeCarrier::Bounded(curve_id, interval);
                }
            }
            EdgeCarrier::Curve(curve_id)
        }
        CurveMeta::Ellipse {
            center,
            x_axis,
            y_axis,
            rx,
            ry,
        } => {
            if is_closed {
                if let Ok(interval) = ParameterInterval::new([0.0, TAU]) {
                    return EdgeCarrier::Bounded(curve_id, interval);
                }
                return EdgeCarrier::Curve(curve_id);
            }
            if let (Some(ps), Some(pe)) = (p_start, p_end) {
                let angle_of = |p: Vec3| -> f64 {
                    let rel = sub(p, *center);
                    let lx = dot(rel, *x_axis) / *rx;
                    let ly = dot(rel, *y_axis) / *ry;
                    ly.atan2(lx).rem_euclid(TAU)
                };
                let t0 = angle_of(ps);
                let raw_end = angle_of(pe);
                let mut sweep = (raw_end - t0).rem_euclid(TAU);
                if sweep <= FULL_TURN_TOL {
                    sweep = TAU;
                }
                let t1 = t0 + sweep;
                if let Ok(interval) = ParameterInterval::new([t0, t1]) {
                    return EdgeCarrier::Bounded(curve_id, interval);
                }
            }
            EdgeCarrier::Curve(curve_id)
        }
        CurveMeta::Nurbs(curve) => {
            if let Some([d0, d1]) = nurbs_curve_domain(curve) {
                if is_closed {
                    if let Ok(interval) = ParameterInterval::new([d0, d1]) {
                        return EdgeCarrier::Bounded(curve_id, interval);
                    }
                } else if let (Some(ps), Some(pe)) = (p_start, p_end) {
                    let eval_dist = |t: f64, target: Vec3| -> f64 {
                        eval_nurbs_curve_3d(curve, t).map_or(f64::INFINITY, |pt| {
                            let d = sub(pt, target);
                            dot(d, d)
                        })
                    };
                    if eval_dist(d0, ps) <= CLOSE_POINT_TOL && eval_dist(d1, pe) <= CLOSE_POINT_TOL
                    {
                        if let Ok(interval) = ParameterInterval::new([d0, d1]) {
                            return EdgeCarrier::Bounded(curve_id, interval);
                        }
                    }
                }
            }
            EdgeCarrier::Curve(curve_id)
        }
    }
}

fn placement_origin_frame(
    graph: &EntityGraph,
    rec: &EntityRecord,
    length_to_mm: f64,
) -> Result<(Point3, Vector3, Vector3), StageErr> {
    let tf = rec
        .ref_arg(0)
        .and_then(|id| axis2_placement_any(graph, id, length_to_mm))
        .ok_or_else(|| {
            StageErr::Invalid(format!(
                "{} #{} missing valid Position",
                rec.type_name, rec.id
            ))
        })?;
    let r = tf.rows();
    let origin = Point3::new(r[0][3], r[1][3], r[2][3]);
    let x_dir = normalize([r[0][0], r[1][0], r[2][0]])
        .ok_or_else(|| StageErr::Invalid("degenerate placement X axis".to_owned()))?;
    let z_dir = normalize([r[0][2], r[1][2], r[2][2]])
        .ok_or_else(|| StageErr::Invalid("degenerate placement Z axis".to_owned()))?;
    Ok((
        origin,
        Vector3::new(z_dir[0], z_dir[1], z_dir[2]),
        Vector3::new(x_dir[0], x_dir[1], x_dir[2]),
    ))
}

pub(crate) fn decode_surface_geometry(
    graph: &EntityGraph,
    rec: &EntityRecord,
    length_to_mm: f64,
    angle_to_rad: f64,
) -> Result<SolvedSurfaceGeometry, StageErr> {
    match rec.type_name.as_str() {
        "IFCPLANE" => {
            let (origin, normal, u_axis) = placement_origin_frame(graph, rec, length_to_mm)?;
            PlaneSurface::try_new(origin, normal, u_axis)
                .map(SolvedSurfaceGeometry::Plane)
                .map_err(|e| StageErr::Invalid(e.to_owned()))
        }
        "IFCCYLINDRICALSURFACE" => {
            let (origin, axis, ref_dir) = placement_origin_frame(graph, rec, length_to_mm)?;
            let radius = rec.number_arg(1).ok_or_else(|| {
                StageErr::Invalid("IFCCYLINDRICALSURFACE missing Radius".to_owned())
            })? * length_to_mm;
            CylinderSurface::try_new(origin, axis, ref_dir, radius)
                .map(SolvedSurfaceGeometry::Cylinder)
                .map_err(|e| StageErr::Invalid(e.to_owned()))
        }
        "IFCCONICALSURFACE" => {
            let (origin, axis, ref_dir) = placement_origin_frame(graph, rec, length_to_mm)?;
            let radius = rec
                .number_arg(1)
                .ok_or_else(|| StageErr::Invalid("IFCCONICALSURFACE missing Radius".to_owned()))?
                * length_to_mm;
            let semi_angle = rec.number_arg(2).ok_or_else(|| {
                StageErr::Invalid("IFCCONICALSURFACE missing SemiAngle".to_owned())
            })? * angle_to_rad;
            let f_origin = FinitePoint3::new(origin)
                .ok_or_else(|| StageErr::Invalid("non-finite cone origin".to_owned()))?;
            let frame = OrthonormalFrame3::new(axis, ref_dir)
                .ok_or_else(|| StageErr::Invalid("invalid cone frame".to_owned()))?;
            let r = NonNegativeLength::new(radius)
                .ok_or_else(|| StageErr::Invalid("invalid cone radius".to_owned()))?;
            let ang = Angle::new(semi_angle)
                .ok_or_else(|| StageErr::Invalid("invalid cone semi-angle".to_owned()))?;
            Ok(SolvedSurfaceGeometry::Cone(ConeSurface::new(
                f_origin,
                frame,
                r,
                PositiveReal::ONE,
                ang,
            )))
        }
        "IFCSPHERICALSURFACE" => {
            let (center, axis, ref_dir) = placement_origin_frame(graph, rec, length_to_mm)?;
            let radius = rec.number_arg(1).ok_or_else(|| {
                StageErr::Invalid("IFCSPHERICALSURFACE missing Radius".to_owned())
            })? * length_to_mm;
            let f_center = FinitePoint3::new(center)
                .ok_or_else(|| StageErr::Invalid("non-finite sphere center".to_owned()))?;
            let frame = OrthonormalFrame3::new(axis, ref_dir)
                .ok_or_else(|| StageErr::Invalid("invalid sphere frame".to_owned()))?;
            let r = NonZeroLength::new(radius)
                .ok_or_else(|| StageErr::Invalid("invalid sphere radius".to_owned()))?;
            Ok(SolvedSurfaceGeometry::Sphere(SphereSurface::new(
                f_center, frame, r,
            )))
        }
        "IFCTOROIDALSURFACE" => {
            let (center, axis, ref_dir) = placement_origin_frame(graph, rec, length_to_mm)?;
            let major = rec.number_arg(1).ok_or_else(|| {
                StageErr::Invalid("IFCTOROIDALSURFACE missing MajorRadius".to_owned())
            })? * length_to_mm;
            let minor = rec.number_arg(2).ok_or_else(|| {
                StageErr::Invalid("IFCTOROIDALSURFACE missing MinorRadius".to_owned())
            })? * length_to_mm;
            let f_center = FinitePoint3::new(center)
                .ok_or_else(|| StageErr::Invalid("non-finite torus center".to_owned()))?;
            let frame = OrthonormalFrame3::new(axis, ref_dir)
                .ok_or_else(|| StageErr::Invalid("invalid torus frame".to_owned()))?;
            let maj = PositiveLength::new(major.abs())
                .ok_or_else(|| StageErr::Invalid("invalid torus major radius".to_owned()))?;
            let min = NonZeroLength::new(minor)
                .ok_or_else(|| StageErr::Invalid("invalid torus minor radius".to_owned()))?;
            Ok(SolvedSurfaceGeometry::Torus(TorusSurface::new(
                f_center, frame, maj, min,
            )))
        }
        "IFCBSPLINESURFACEWITHKNOTS" | "IFCRATIONALBSPLINESURFACEWITHKNOTS" => {
            decode_ifc_nurbs_surface(graph, rec, length_to_mm)
                .map(SolvedSurfaceGeometry::Nurbs)
                .map_err(StageErr::Invalid)
        }
        other => Err(StageErr::Unsupported(format!("surface entity {other}"))),
    }
}

pub(crate) fn decode_ifc_nurbs_surface(
    graph: &EntityGraph,
    rec: &EntityRecord,
    length_to_mm: f64,
) -> Result<NurbsSurface, String> {
    let u_degree_raw = rec
        .arg(0)
        .and_then(IfcValue::as_int)
        .ok_or_else(|| "missing UDegree".to_owned())?;
    let v_degree_raw = rec
        .arg(1)
        .and_then(IfcValue::as_int)
        .ok_or_else(|| "missing VDegree".to_owned())?;
    let u_degree = u32::try_from(u_degree_raw).map_err(|_| "invalid UDegree".to_owned())?;
    let v_degree = u32::try_from(v_degree_raw).map_err(|_| "invalid VDegree".to_owned())?;
    let rows = rec
        .list_arg(2)
        .ok_or_else(|| "missing ControlPointsList".to_owned())?;
    if rows.is_empty() {
        return Err("empty ControlPointsList".to_owned());
    }
    let u_count = rows.len();
    let v_count = rows[0]
        .as_list()
        .ok_or_else(|| "ControlPointsList row is not a list".to_owned())?
        .len();
    if v_count == 0 {
        return Err("empty ControlPointsList row".to_owned());
    }
    if u_count
        .checked_mul(v_count)
        .is_none_or(|n| n > MAX_NURBS_POLES)
    {
        return Err("NURBS surface control point count exceeds cap".to_owned());
    }
    let mut control_points = Vec::with_capacity(u_count);
    for row in rows {
        let cols = row
            .as_list()
            .ok_or_else(|| "ControlPointsList row is not a list".to_owned())?;
        if cols.len() != v_count {
            return Err("ragged ControlPointsList".to_owned());
        }
        let mut decoded_row = Vec::with_capacity(v_count);
        for item in cols {
            let pid = item
                .as_ref_id()
                .ok_or_else(|| "control point is not a reference".to_owned())?;
            let p = cartesian_point_3d(graph, pid, length_to_mm)
                .ok_or_else(|| format!("control point #{pid} invalid"))?;
            decoded_row.push(Point3::new(p[0], p[1], p[2]));
        }
        control_points.push(decoded_row);
    }

    let expected_u = u_count
        .checked_add(usize::try_from(u_degree).map_err(|_| "u_degree overflow".to_owned())?)
        .and_then(|v| v.checked_add(1))
        .ok_or_else(|| "u knot count overflow".to_owned())?;
    let expected_v = v_count
        .checked_add(usize::try_from(v_degree).map_err(|_| "v_degree overflow".to_owned())?)
        .and_then(|v| v.checked_add(1))
        .ok_or_else(|| "v knot count overflow".to_owned())?;

    let u_mults = rec
        .list_arg(7)
        .ok_or_else(|| "missing UMultiplicities".to_owned())?;
    let v_mults = rec
        .list_arg(8)
        .ok_or_else(|| "missing VMultiplicities".to_owned())?;
    let u_knots_raw = rec.list_arg(9).ok_or_else(|| "missing UKnots".to_owned())?;
    let v_knots_raw = rec
        .list_arg(10)
        .ok_or_else(|| "missing VKnots".to_owned())?;

    let u_knots = expand_knots(u_mults, u_knots_raw, expected_u)?;
    let v_knots = expand_knots(v_mults, v_knots_raw, expected_v)?;

    let weights = if rec.type_name == "IFCRATIONALBSPLINESURFACEWITHKNOTS" {
        let w_rows = rec
            .list_arg(12)
            .ok_or_else(|| "missing WeightsData".to_owned())?;
        if w_rows.len() != u_count {
            return Err("WeightsData row count mismatch".to_owned());
        }
        let mut out_w = Vec::with_capacity(u_count);
        for wrow in w_rows {
            let cols = wrow
                .as_list()
                .ok_or_else(|| "WeightsData row is not a list".to_owned())?;
            if cols.len() != v_count {
                return Err("WeightsData column count mismatch".to_owned());
            }
            let mut decoded_w = Vec::with_capacity(v_count);
            for wval in cols {
                let w = wval
                    .as_number()
                    .filter(|v| v.is_finite() && *v > 0.0)
                    .ok_or_else(|| "invalid NURBS surface weight".to_owned())?;
                decoded_w.push(w);
            }
            out_w.push(decoded_w);
        }
        Some(out_w)
    } else {
        None
    };

    // Treat geometric closed flag conservatively as clamped (periodic = false)
    // unless knots are explicitly periodic/unclamped.
    let _u_closed = rec.bool_arg(4).unwrap_or(false);
    let _v_closed = rec.bool_arg(5).unwrap_or(false);

    NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(u_degree, u_knots, false),
        NurbsSurfaceAxis::new(v_degree, v_knots, false),
        NurbsSurfaceLanes::new(control_points, weights),
        false,
    )
    .map_err(|e| e.to_string())
}

fn decode_curve_geometry(
    graph: &EntityGraph,
    rec: &EntityRecord,
    length_to_mm: f64,
) -> Result<(SolvedCurveGeometry, CurveMeta), StageErr> {
    match rec.type_name.as_str() {
        "IFCLINE" => {
            let pnt_id = rec
                .ref_arg(0)
                .ok_or_else(|| StageErr::Invalid("IFCLINE missing Pnt".to_owned()))?;
            let origin = cartesian_point_3d(graph, pnt_id, length_to_mm)
                .ok_or_else(|| StageErr::Invalid("IFCLINE invalid Pnt".to_owned()))?;
            let vec_id = rec
                .ref_arg(1)
                .ok_or_else(|| StageErr::Invalid("IFCLINE missing Dir".to_owned()))?;
            let vrec = graph
                .get(vec_id)
                .ok_or_else(|| StageErr::Invalid(format!("IFCVECTOR #{vec_id} not found")))?;
            let dir_id = vrec
                .ref_arg(0)
                .ok_or_else(|| StageErr::Invalid("IFCVECTOR missing Orientation".to_owned()))?;
            let raw_dir = direction_3d(graph, dir_id)
                .ok_or_else(|| StageErr::Invalid("IFCVECTOR invalid Orientation".to_owned()))?;
            let unit_dir = normalize(raw_dir)
                .ok_or_else(|| StageErr::Invalid("IFCVECTOR degenerate Orientation".to_owned()))?;
            let line = LineCurve::try_new(
                Point3::new(origin[0], origin[1], origin[2]),
                Vector3::new(unit_dir[0], unit_dir[1], unit_dir[2]),
            )
            .map_err(|e| StageErr::Invalid(e.to_owned()))?;
            Ok((
                SolvedCurveGeometry::Line(line),
                CurveMeta::Line { origin, unit_dir },
            ))
        }
        "IFCCIRCLE" => {
            let (center_pt, axis_v, x_v) = placement_origin_frame(graph, rec, length_to_mm)?;
            let radius = rec
                .number_arg(1)
                .ok_or_else(|| StageErr::Invalid("IFCCIRCLE missing Radius".to_owned()))?
                * length_to_mm;
            let circle = CircleCurve::try_new(center_pt, axis_v, x_v, radius)
                .map_err(|e| StageErr::Invalid(e.to_owned()))?;
            let x_axis = [x_v.x, x_v.y, x_v.z];
            let z_axis = [axis_v.x, axis_v.y, axis_v.z];
            let y_axis = normalize(cross(z_axis, x_axis))
                .ok_or_else(|| StageErr::Invalid("degenerate circle frame".to_owned()))?;
            Ok((
                SolvedCurveGeometry::Circle(circle),
                CurveMeta::Circle {
                    center: [center_pt.x, center_pt.y, center_pt.z],
                    x_axis,
                    y_axis,
                    radius,
                },
            ))
        }
        "IFCELLIPSE" => {
            let (center_pt, axis_v, x_v) = placement_origin_frame(graph, rec, length_to_mm)?;
            let rx = rec
                .number_arg(1)
                .ok_or_else(|| StageErr::Invalid("IFCELLIPSE missing SemiAxis1".to_owned()))?
                * length_to_mm;
            let ry = rec
                .number_arg(2)
                .ok_or_else(|| StageErr::Invalid("IFCELLIPSE missing SemiAxis2".to_owned()))?
                * length_to_mm;
            let (ellipse, _shift) =
                EllipseCurve::try_from_semiaxes(center_pt, axis_v, x_v, [rx, ry])
                    .map_err(|e| StageErr::Invalid(e.to_owned()))?;
            let frame = ellipse.frame();
            let rx_eff = ellipse.major_radius().get();
            let ry_eff = ellipse.minor_radius().get();
            let x_u = frame.reference().as_raw();
            let y_u_vec = frame.binormal();
            let y_u = y_u_vec.as_raw();
            Ok((
                SolvedCurveGeometry::Ellipse(ellipse),
                CurveMeta::Ellipse {
                    center: [center_pt.x, center_pt.y, center_pt.z],
                    x_axis: [x_u.x, x_u.y, x_u.z],
                    y_axis: [y_u.x, y_u.y, y_u.z],
                    rx: rx_eff,
                    ry: ry_eff,
                },
            ))
        }
        "IFCBSPLINECURVEWITHKNOTS" | "IFCRATIONALBSPLINECURVEWITHKNOTS" => {
            let nurbs =
                decode_ifc_nurbs_curve(graph, rec, length_to_mm).map_err(StageErr::Invalid)?;
            Ok((
                SolvedCurveGeometry::Nurbs(nurbs.clone()),
                CurveMeta::Nurbs(nurbs),
            ))
        }
        other => Err(StageErr::Unsupported(format!("curve entity {other}"))),
    }
}

pub(crate) fn decode_ifc_nurbs_curve(
    graph: &EntityGraph,
    rec: &EntityRecord,
    length_to_mm: f64,
) -> Result<NurbsCurve, String> {
    let degree_raw = rec
        .arg(0)
        .and_then(IfcValue::as_int)
        .ok_or_else(|| "missing Degree".to_owned())?;
    let degree = u32::try_from(degree_raw).map_err(|_| "invalid Degree".to_owned())?;
    let cp_refs = rec
        .list_arg(1)
        .ok_or_else(|| "missing ControlPointsList".to_owned())?;
    if cp_refs.is_empty() || cp_refs.len() > MAX_NURBS_POLES {
        return Err("invalid ControlPointsList count".to_owned());
    }
    let mut control_points = Vec::with_capacity(cp_refs.len());
    for entry in cp_refs {
        let pid = entry
            .as_ref_id()
            .ok_or_else(|| "control point is not a reference".to_owned())?;
        let p = cartesian_point_3d(graph, pid, length_to_mm)
            .ok_or_else(|| format!("control point #{pid} invalid"))?;
        control_points.push(Point3::new(p[0], p[1], p[2]));
    }
    let expected = control_points
        .len()
        .checked_add(usize::try_from(degree).map_err(|_| "degree overflow".to_owned())?)
        .and_then(|v| v.checked_add(1))
        .ok_or_else(|| "knot count overflow".to_owned())?;
    let mults = rec
        .list_arg(5)
        .ok_or_else(|| "missing KnotMultiplicities".to_owned())?;
    let knots_raw = rec.list_arg(6).ok_or_else(|| "missing Knots".to_owned())?;
    let knots = expand_knots(mults, knots_raw, expected)?;
    let weights = if rec.type_name == "IFCRATIONALBSPLINECURVEWITHKNOTS" {
        let w_list = rec
            .list_arg(8)
            .ok_or_else(|| "missing WeightsData".to_owned())?;
        if w_list.len() != control_points.len() {
            return Err("WeightsData length mismatch".to_owned());
        }
        let mut ws = Vec::with_capacity(w_list.len());
        for wval in w_list {
            let w = wval
                .as_number()
                .filter(|v| v.is_finite() && *v > 0.0)
                .ok_or_else(|| "invalid NURBS curve weight".to_owned())?;
            ws.push(w);
        }
        Some(ws)
    } else {
        None
    };

    NurbsCurve::from_lanes(degree, knots, control_points, weights, false).map_err(|e| e.to_string())
}

fn expand_knots(
    multiplicities: &[IfcValue],
    distinct: &[IfcValue],
    expected: usize,
) -> Result<KnotVector, String> {
    if multiplicities.len() != distinct.len() {
        return Err("knot multiplicities and distinct knots length mismatch".to_owned());
    }
    let mut knots = Vec::new();
    for (mult_val, knot_val) in multiplicities.iter().zip(distinct) {
        let count_raw = mult_val
            .as_int()
            .ok_or_else(|| "knot multiplicity is not an integer".to_owned())?;
        let count =
            usize::try_from(count_raw).map_err(|_| "invalid knot multiplicity".to_owned())?;
        let knot = knot_val
            .as_number()
            .and_then(FiniteReal::new)
            .ok_or_else(|| "knot value is not finite".to_owned())?;
        if count == 0
            || knots
                .len()
                .checked_add(count)
                .is_none_or(|len| len > expected)
        {
            return Err("expanded knot count invalid".to_owned());
        }
        knots.extend(std::iter::repeat_with(|| knot.get()).take(count));
    }
    if knots.len() != expected {
        return Err(format!(
            "expanded knot count {} does not match expected {expected}",
            knots.len()
        ));
    }
    KnotVector::new(knots).map_err(|e| e.to_string())
}

/// Evaluates a unit surface normal near 3D point `p` for `IFCSURFACECURVESWEPTAREASOLID`.
pub(crate) fn reference_surface_normal(surface: &SolvedSurfaceGeometry, p: Vec3) -> Option<Vec3> {
    match surface {
        SolvedSurfaceGeometry::Plane(plane) => {
            let n = plane.frame().axis().as_raw();
            normalize([n.x, n.y, n.z])
        }
        SolvedSurfaceGeometry::Cylinder(cyl) => {
            let o = cyl.origin().get();
            let a = cyl.frame().axis().as_raw();
            let rel = sub(p, [o.x, o.y, o.z]);
            let proj = dot(rel, [a.x, a.y, a.z]);
            let radial = [
                rel[0] - proj * a.x,
                rel[1] - proj * a.y,
                rel[2] - proj * a.z,
            ];
            normalize(radial).or_else(|| {
                let r = cyl.frame().reference().as_raw();
                normalize([r.x, r.y, r.z])
            })
        }
        SolvedSurfaceGeometry::Cone(cone) => {
            let o = cone.origin().get();
            let a = cone.frame().axis().as_raw();
            let rel = sub(p, [o.x, o.y, o.z]);
            let proj = dot(rel, [a.x, a.y, a.z]);
            let radial = [
                rel[0] - proj * a.x,
                rel[1] - proj * a.y,
                rel[2] - proj * a.z,
            ];
            let r_dir = normalize(radial).unwrap_or_else(|| {
                let r = cone.frame().reference().as_raw();
                [r.x, r.y, r.z]
            });
            let alpha = cone.half_angle().get();
            let ca = alpha.cos();
            let sa = alpha.sin();
            normalize([
                ca * r_dir[0] - sa * a.x,
                ca * r_dir[1] - sa * a.y,
                ca * r_dir[2] - sa * a.z,
            ])
        }
        SolvedSurfaceGeometry::Sphere(sphere) => {
            let c = sphere.center().get();
            normalize(sub(p, [c.x, c.y, c.z]))
        }
        SolvedSurfaceGeometry::Torus(torus) => {
            let c = torus.center().get();
            let a = torus.frame().axis().as_raw();
            let rel = sub(p, [c.x, c.y, c.z]);
            let proj = dot(rel, [a.x, a.y, a.z]);
            let radial = [
                rel[0] - proj * a.x,
                rel[1] - proj * a.y,
                rel[2] - proj * a.z,
            ];
            let r_dir = normalize(radial).unwrap_or_else(|| {
                let r = torus.frame().reference().as_raw();
                [r.x, r.y, r.z]
            });
            let ring_pt = [
                c.x + torus.major_radius().get() * r_dir[0],
                c.y + torus.major_radius().get() * r_dir[1],
                c.z + torus.major_radius().get() * r_dir[2],
            ];
            normalize(sub(p, ring_pt))
        }
        SolvedSurfaceGeometry::Nurbs(nurbs) => {
            // Sample a modest UV grid to find nearest surface point and estimate normal.
            let [u0, u1] = nurbs_domain_knots(
                nurbs.u_degree(),
                nurbs.u_knots().as_slice(),
                nurbs.pole_grid().u_count(),
            )?;
            let [v0, v1] = nurbs_domain_knots(
                nurbs.v_degree(),
                nurbs.v_knots().as_slice(),
                nurbs.pole_grid().v_count(),
            )?;
            let steps = 12usize;
            let mut best_u = 0.5 * (u0 + u1);
            let mut best_v = 0.5 * (v0 + v1);
            let mut best_d2 = f64::INFINITY;
            for iu in 0..=steps {
                let fu = cadmpeg_core::convert::f64_from_i64(i64::try_from(iu).unwrap_or(0))
                    .unwrap_or(0.0)
                    / cadmpeg_core::convert::f64_from_i64(i64::try_from(steps).unwrap_or(1))
                        .unwrap_or(1.0);
                let u = u0 + (u1 - u0) * fu;
                for iv in 0..=steps {
                    let fv = cadmpeg_core::convert::f64_from_i64(i64::try_from(iv).unwrap_or(0))
                        .unwrap_or(0.0)
                        / cadmpeg_core::convert::f64_from_i64(i64::try_from(steps).unwrap_or(1))
                            .unwrap_or(1.0);
                    let v = v0 + (v1 - v0) * fv;
                    if let Some(pt) = eval_nurbs_surface_3d(nurbs, u, v) {
                        let d = sub(pt, p);
                        let d2 = dot(d, d);
                        if d2 < best_d2 {
                            best_d2 = d2;
                            best_u = u;
                            best_v = v;
                        }
                    }
                }
            }
            let du = ((u1 - u0) * 1e-4).max(MIN_VECTOR_LEN);
            let dv = ((v1 - v0) * 1e-4).max(MIN_VECTOR_LEN);
            let u_lo = (best_u - du).max(u0);
            let u_hi = (best_u + du).min(u1);
            let v_lo = (best_v - dv).max(v0);
            let v_hi = (best_v + dv).min(v1);
            let p_u0 = eval_nurbs_surface_3d(nurbs, u_lo, best_v)?;
            let p_u1 = eval_nurbs_surface_3d(nurbs, u_hi, best_v)?;
            let p_v0 = eval_nurbs_surface_3d(nurbs, best_u, v_lo)?;
            let p_v1 = eval_nurbs_surface_3d(nurbs, best_u, v_hi)?;
            let tu = sub(p_u1, p_u0);
            let tv = sub(p_v1, p_v0);
            normalize(cross(tu, tv))
        }
        _ => None,
    }
}

fn nurbs_curve_domain(curve: &NurbsCurve) -> Option<[f64; 2]> {
    nurbs_domain_knots(
        curve.degree(),
        curve.knots().as_slice(),
        curve.pole_rows().count(),
    )
}

fn find_knot_span(knots: &[f64], degree: usize, pole_count: usize, t: f64) -> Option<usize> {
    if pole_count <= degree || knots.len() < pole_count.checked_add(degree)?.checked_add(1)? {
        return None;
    }
    let last = pole_count.checked_sub(1)?;
    if t >= knots[pole_count] {
        return Some(last);
    }
    if t <= knots[degree] {
        return Some(degree);
    }
    let mut lo = degree;
    let mut hi = pole_count;
    while lo.checked_add(1)? < hi {
        let mid = lo.checked_add(hi)?.checked_div(2)?;
        if t < knots[mid] {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    Some(lo)
}

fn bspline_basis(
    knots: &[f64],
    degree: usize,
    span: usize,
    t: f64,
) -> Option<[f64; MAX_BSPLINE_DEGREE + 1]> {
    if degree > MAX_BSPLINE_DEGREE {
        return None;
    }
    let mut basis = [0.0; MAX_BSPLINE_DEGREE + 1];
    basis[0] = 1.0;
    let mut left = [0.0; MAX_BSPLINE_DEGREE + 1];
    let mut right = [0.0; MAX_BSPLINE_DEGREE + 1];
    for j in 1..=degree {
        left[j] = t - knots[span.checked_add(1)?.checked_sub(j)?];
        right[j] = knots[span.checked_add(j)?] - t;
        let mut saved = 0.0;
        for r in 0..j {
            let r_next = r.checked_add(1)?;
            let denom = right[r_next] + left[j.checked_sub(r)?];
            let temp = if denom.abs() > 1e-18 {
                basis[r] / denom
            } else {
                0.0
            };
            basis[r] = saved + right[r_next] * temp;
            saved = left[j.checked_sub(r)?] * temp;
        }
        basis[j] = saved;
    }
    Some(basis)
}

fn eval_nurbs_curve_3d(curve: &NurbsCurve, t: f64) -> Option<Vec3> {
    let degree = usize::try_from(curve.degree()).ok()?;
    let poles = curve.pole_rows();
    let count = poles.count();
    let knots = curve.knots().as_slice();
    let span = find_knot_span(knots, degree, count, t)?;
    let basis = bspline_basis(knots, degree, span, t)?;
    let weights = poles.weights();
    let pole_pts = poles.raw_points();
    let mut num = [0.0, 0.0, 0.0];
    let mut den = 0.0;
    for (j, &nj) in basis.iter().take(degree.checked_add(1)?).enumerate() {
        let idx = span.checked_sub(degree)?.checked_add(j)?;
        let pt = pole_pts.get(idx)?;
        let w = weights
            .as_ref()
            .and_then(|ws| ws.get(idx))
            .copied()
            .unwrap_or(1.0);
        let coeff = nj * w;
        num[0] += coeff * pt.x;
        num[1] += coeff * pt.y;
        num[2] += coeff * pt.z;
        den += coeff;
    }
    if !den.is_finite() || den.abs() <= 1e-18 {
        return None;
    }
    let out = [num[0] / den, num[1] / den, num[2] / den];
    (out[0].is_finite() && out[1].is_finite() && out[2].is_finite()).then_some(out)
}

fn eval_nurbs_surface_3d(surface: &NurbsSurface, u: f64, v: f64) -> Option<Vec3> {
    let du = usize::try_from(surface.u_degree()).ok()?;
    let dv = usize::try_from(surface.v_degree()).ok()?;
    let grid = surface.pole_grid();
    let nu = grid.u_count();
    let nv = grid.v_count();
    let u_knots = surface.u_knots().as_slice();
    let v_knots = surface.v_knots().as_slice();
    let us = find_knot_span(u_knots, du, nu, u)?;
    let vs = find_knot_span(v_knots, dv, nv, v)?;
    let bu = bspline_basis(u_knots, du, us, u)?;
    let bv = bspline_basis(v_knots, dv, vs, v)?;
    let weights = surface.pole_weights();
    let mut num = [0.0, 0.0, 0.0];
    let mut den = 0.0;
    for (i, &ui) in bu.iter().take(du.checked_add(1)?).enumerate() {
        let pi = us.checked_sub(du)?.checked_add(i)?;
        for (j, &vj) in bv.iter().take(dv.checked_add(1)?).enumerate() {
            let pj = vs.checked_sub(dv)?.checked_add(j)?;
            let pt = surface.pole(pi, pj)?.get();
            let w_idx = pi.checked_mul(nv)?.checked_add(pj)?;
            let w = weights
                .as_ref()
                .and_then(|ws| ws.get(w_idx))
                .map_or(1.0, |r| r.get());
            let coeff = ui * vj * w;
            num[0] += coeff * pt.x;
            num[1] += coeff * pt.y;
            num[2] += coeff * pt.z;
            den += coeff;
        }
    }
    if !den.is_finite() || den.abs() <= 1e-18 {
        return None;
    }
    let out = [num[0] / den, num[1] / den, num[2] / den];
    (out[0].is_finite() && out[1].is_finite() && out[2].is_finite()).then_some(out)
}

/// Samples a `NurbsCurve` into a 3D polyline for swept directrix evaluation.
pub(crate) fn sample_nurbs_curve_3d(curve: &NurbsCurve) -> Result<Vec<Vec3>, &'static str> {
    let [t0, t1] = nurbs_curve_domain(curve).ok_or("NURBS curve has invalid parameter domain")?;
    let steps = 32usize;
    let mut pts = Vec::with_capacity(steps.checked_add(1).unwrap_or(steps));
    for i in 0..=steps {
        let f = cadmpeg_core::convert::f64_from_i64(i64::try_from(i).unwrap_or(0)).unwrap_or(0.0)
            / cadmpeg_core::convert::f64_from_i64(i64::try_from(steps).unwrap_or(1)).unwrap_or(1.0);
        let t = t0 + (t1 - t0) * f;
        let pt = eval_nurbs_curve_3d(curve, t).ok_or("NURBS curve evaluation failed")?;
        pts.push(pt);
    }
    Ok(pts)
}
