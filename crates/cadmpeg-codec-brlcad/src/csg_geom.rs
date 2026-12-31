// SPDX-License-Identifier: Apache-2.0
//! Shared 3D vector helpers and deterministic `cadmpeg-ir` B-rep builder for
//! BRL-CAD v5 analytic CSG primitive lowering.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::f64::consts::PI;

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::pcurve::{
    CirclePcurve, LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata,
};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, RegionId, ShellId, SurfaceId, VertexId,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{FinitePoint3, ParameterInterval};
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Color, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop,
    LoopBoundary, LoopRing, PcurveUse, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use std::collections::{BTreeMap, BTreeSet};

use crate::ids;

/// Relative tolerance for orthogonality and equal-radius classification checks.
pub(crate) const ANALYTIC_REL_TOL: f64 = 1.0e-5;

/// Absolute lower bound on non-degenerate lengths and cross products.
pub(crate) const MIN_GEOM_EPS: f64 = 1.0e-9;

/// Homogeneous bottom-row tolerance when validating BRL-CAD 4x4 matrices.
const AFFINE_HOMOGENEOUS_TOL: f64 = 1.0e-6;

/// Converts a BRL-CAD row-major 4x4 homogeneous matrix `m[0..16]` (operating on
/// column vectors `v' = M * v`, with `m[15]` as uniform inverse scale) into a
/// CADIR affine [`Transform`].
pub(crate) fn convert_brlcad_matrix(m: [f64; 16]) -> Option<Transform> {
    if !m.iter().all(|v| v.is_finite()) {
        return None;
    }
    if m[12].abs() > AFFINE_HOMOGENEOUS_TOL
        || m[13].abs() > AFFINE_HOMOGENEOUS_TOL
        || m[14].abs() > AFFINE_HOMOGENEOUS_TOL
        || m[15].abs() <= AFFINE_HOMOGENEOUS_TOL
    {
        return None;
    }
    let inv_w = 1.0 / m[15];
    if !inv_w.is_finite() {
        return None;
    }
    let rows = [
        [m[0] * inv_w, m[1] * inv_w, m[2] * inv_w, m[3] * inv_w],
        [m[4] * inv_w, m[5] * inv_w, m[6] * inv_w, m[7] * inv_w],
        [m[8] * inv_w, m[9] * inv_w, m[10] * inv_w, m[11] * inv_w],
    ];
    Transform::affine(rows)
}

/// Returns `true` when adding `proposed_parent -> proposed_child` would create
/// a cycle in `edges`.
pub(crate) fn would_create_cycle(
    edges: &BTreeMap<usize, Vec<usize>>,
    proposed_parent: usize,
    proposed_child: usize,
) -> bool {
    if proposed_parent == proposed_child {
        return true;
    }
    let mut stack = vec![proposed_child];
    let mut visited = BTreeSet::new();
    while let Some(curr) = stack.pop() {
        if !visited.insert(curr) {
            continue;
        }
        if let Some(children) = edges.get(&curr) {
            for &next in children {
                if next == proposed_parent {
                    return true;
                }
                stack.push(next);
            }
        }
    }
    false
}

// ---------------------------------------------------------------------------
// 3D vector helpers
// ---------------------------------------------------------------------------

pub(crate) fn v_add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub(crate) fn v_sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub(crate) fn v_scale(a: [f64; 3], s: f64) -> [f64; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

pub(crate) fn v_neg(a: [f64; 3]) -> [f64; 3] {
    [-a[0], -a[1], -a[2]]
}

pub(crate) fn v_dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(crate) fn v_cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

pub(crate) fn v_len(a: [f64; 3]) -> f64 {
    v_dot(a, a).sqrt()
}

pub(crate) fn v_norm(a: [f64; 3]) -> Option<[f64; 3]> {
    let len = v_len(a);
    if !len.is_finite() || len <= MIN_GEOM_EPS {
        return None;
    }
    Some(v_scale(a, 1.0 / len))
}

pub(crate) fn v_dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    v_len(v_sub(a, b))
}

pub(crate) fn pt3(p: [f64; 3]) -> Point3 {
    Point3::new(p[0], p[1], p[2])
}

pub(crate) fn vec3(v: [f64; 3]) -> Vector3 {
    Vector3::new(v[0], v[1], v[2])
}

/// Builds a right-handed orthonormal frame `(axis, ref_dir, transverse)` from
/// an arbitrary nonzero axis vector.
pub(crate) fn frame_from_axis(axis_raw: [f64; 3]) -> Option<([f64; 3], [f64; 3], [f64; 3])> {
    let axis = v_norm(axis_raw)?;
    let seed = if axis[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let ref_dir = v_norm(v_cross(axis, seed))?;
    let transverse = v_cross(axis, ref_dir);
    Some((axis, ref_dir, transverse))
}

/// Completes a right-handed orthonormal frame `(axis, ref_dir, transverse)`
/// using the given orthogonal `ref_raw` hint.
pub(crate) fn frame_from_axis_ref(
    axis_raw: [f64; 3],
    ref_raw: [f64; 3],
) -> Option<([f64; 3], [f64; 3], [f64; 3])> {
    let axis = v_norm(axis_raw)?;
    let ref_unit = v_norm(ref_raw)?;
    if v_dot(axis, ref_unit).abs() > ANALYTIC_REL_TOL {
        return None;
    }
    let transverse = v_norm(v_cross(axis, ref_unit))?;
    let ref_dir = v_cross(transverse, axis);
    Some((axis, ref_dir, transverse))
}

// ---------------------------------------------------------------------------
// Deterministic B-rep builder
// ---------------------------------------------------------------------------

pub(crate) struct BrepBuilder {
    obj_idx: usize,
    body_id: BodyId,
    region_id: RegionId,
    shell_id: ShellId,
    points: Vec<Point>,
    vertices: Vec<Vertex>,
    curves: Vec<Curve>,
    edges: Vec<Edge>,
    surfaces: Vec<Surface>,
    pcurves: Vec<Pcurve>,
    faces: Vec<Face>,
    pub(crate) loops: Vec<Loop>,
    coedges: Vec<Coedge>,
}

impl BrepBuilder {
    pub(crate) fn new(obj_idx: usize) -> Self {
        Self {
            obj_idx,
            body_id: ids::brep_body(obj_idx),
            region_id: ids::brep_region(obj_idx),
            shell_id: ids::brep_shell(obj_idx),
            points: Vec::new(),
            vertices: Vec::new(),
            curves: Vec::new(),
            edges: Vec::new(),
            surfaces: Vec::new(),
            pcurves: Vec::new(),
            faces: Vec::new(),
            loops: Vec::new(),
            coedges: Vec::new(),
        }
    }

    pub(crate) fn add_vertex(&mut self, pos: [f64; 3]) -> Option<VertexId> {
        let fp = FinitePoint3::new(pt3(pos))?;
        let idx = self.vertices.len();
        let pid = ids::brep_point(self.obj_idx, idx);
        let vid = ids::brep_vertex(self.obj_idx, idx);
        self.points.push(Point::new(pid.clone(), fp, None));
        self.vertices.push(Vertex::new(vid.clone(), pid));
        Some(vid)
    }

    pub(crate) fn add_surface(&mut self, geom: SolvedSurfaceGeometry) -> SurfaceId {
        let sid = ids::brep_surface(self.obj_idx, self.surfaces.len());
        self.surfaces
            .push(Surface::new(sid.clone(), SurfaceGeometry::Solved(geom)));
        sid
    }

    fn add_curve(&mut self, geom: SolvedCurveGeometry) -> CurveId {
        let cid = ids::brep_curve(self.obj_idx, self.curves.len());
        self.curves
            .push(Curve::new(cid.clone(), CurveGeometry::Solved(geom)));
        cid
    }

    pub(crate) fn add_edge_bounded(
        &mut self,
        curve: SolvedCurveGeometry,
        range: [f64; 2],
        start: VertexId,
        end: VertexId,
    ) -> Option<EdgeId> {
        let interval = ParameterInterval::new(range).ok()?;
        let cid = self.add_curve(curve);
        let eid = ids::brep_edge(self.obj_idx, self.edges.len());
        let mut edge = Edge::new(eid.clone(), EdgeCarrier::Bounded(cid, interval));
        edge.ends = Some(EdgeEnds::new(start, end));
        self.edges.push(edge);
        Some(eid)
    }

    pub(crate) fn add_edge_closed(&mut self, curve: SolvedCurveGeometry) -> EdgeId {
        let cid = self.add_curve(curve);
        let eid = ids::brep_edge(self.obj_idx, self.edges.len());
        self.edges
            .push(Edge::new(eid.clone(), EdgeCarrier::Curve(cid)));
        eid
    }

    pub(crate) fn add_pcurve_line(
        &mut self,
        _surface: SurfaceId,
        origin: [f64; 2],
        direction: [f64; 2],
        interval: [f64; 2],
    ) -> Option<PcurveUse> {
        let line = LinePcurve::try_new(
            Point2::new(origin[0], origin[1]),
            Point2::new(direction[0], direction[1]),
        )
        .ok()?;
        let pc_id = ids::brep_pcurve(self.obj_idx, self.pcurves.len());
        self.pcurves.push(Pcurve {
            id: pc_id.clone(),
            geometry: PcurveGeometry::Line(line),
            metadata: PcurveMetadata::default(),
        });
        PcurveUse::over(pc_id, interval, false).ok()
    }

    pub(crate) fn add_pcurve_circle(
        &mut self,
        _surface: SurfaceId,
        x_axis: [f64; 2],
        y_axis: [f64; 2],
        radius: f64,
    ) -> Option<PcurveUse> {
        let circ = CirclePcurve::try_new(
            Point2::new(0.0, 0.0),
            Point2::new(x_axis[0], x_axis[1]),
            Point2::new(y_axis[0], y_axis[1]),
            radius,
        )
        .ok()?;
        let pc_id = ids::brep_pcurve(self.obj_idx, self.pcurves.len());
        self.pcurves.push(Pcurve {
            id: pc_id.clone(),
            geometry: PcurveGeometry::Circle(circ),
            metadata: PcurveMetadata::default(),
        });
        PcurveUse::over(pc_id, [0.0, PI], false).ok()
    }

    pub(crate) fn alloc_face_id(&self) -> FaceId {
        ids::brep_face(self.obj_idx, self.faces.len())
    }

    pub(crate) fn alloc_loop_id(&self) -> LoopId {
        ids::brep_loop(self.obj_idx, self.loops.len())
    }

    pub(crate) fn add_coedge(
        &mut self,
        owner_loop: LoopId,
        edge: EdgeId,
        sense: Sense,
        pcurve: PcurveUse,
    ) -> (usize, CoedgeId) {
        let idx = self.coedges.len();
        let cid = ids::brep_coedge(self.obj_idx, idx);
        let mut coedge = Coedge::new(cid.clone(), owner_loop, edge, cid.clone(), sense);
        coedge.pcurves.push(pcurve);
        self.coedges.push(coedge);
        (idx, cid)
    }

    pub(crate) fn pair_coedges(&mut self, a: usize, b: usize) {
        if let (Some(id_a), Some(id_b)) = (
            self.coedges.get(a).map(|c| c.id.clone()),
            self.coedges.get(b).map(|c| c.id.clone()),
        ) {
            if let Some(ca) = self.coedges.get_mut(a) {
                ca.radial_next = id_b;
            }
            if let Some(cb) = self.coedges.get_mut(b) {
                cb.radial_next = id_a;
            }
        }
    }

    pub(crate) fn add_ring_loop(&mut self, face: FaceId, coedges: Vec<CoedgeId>) -> Option<LoopId> {
        let lid = self.alloc_loop_id();
        let ring = LoopRing::new(coedges, Vec::new()).ok()?;
        self.loops.push(Loop {
            id: lid.clone(),
            face,
            boundary: LoopBoundary::Ring(ring),
        });
        Some(lid)
    }

    pub(crate) fn add_vertex_loop(&mut self, face: FaceId, vertex: VertexId) -> LoopId {
        let lid = self.alloc_loop_id();
        self.loops.push(Loop {
            id: lid.clone(),
            face,
            boundary: LoopBoundary::Vertex {
                vertex,
                pcurves: Vec::new(),
            },
        });
        lid
    }

    pub(crate) fn add_face(
        &mut self,
        id: FaceId,
        surface: SurfaceId,
        outer: LoopId,
        inner: Vec<LoopId>,
    ) {
        self.faces.push(Face::new(
            id,
            self.shell_id.clone(),
            surface,
            Sense::Forward,
            FaceLoops::Classified { outer, inner },
        ));
    }

    pub(crate) fn finish(
        self,
        ctx: &DecodeContext<'_>,
        name: &str,
        color: Option<Color>,
        ir: &mut CadIr,
    ) -> Result<BodyId, CodecError> {
        let total = 3_usize
            .checked_add(self.points.len())
            .and_then(|n| n.checked_add(self.vertices.len()))
            .and_then(|n| n.checked_add(self.curves.len()))
            .and_then(|n| n.checked_add(self.edges.len()))
            .and_then(|n| n.checked_add(self.surfaces.len()))
            .and_then(|n| n.checked_add(self.pcurves.len()))
            .and_then(|n| n.checked_add(self.faces.len()))
            .and_then(|n| n.checked_add(self.loops.len()))
            .and_then(|n| n.checked_add(self.coedges.len()))
            .ok_or_else(|| CodecError::Malformed("BRL-CAD B-rep entity count overflow".into()))?;
        ctx.charge_entities(u64_from_index(total), "BRL-CAD CSG B-rep solid")?;

        let mut body = Body::new(self.body_id.clone(), BodyKind::Solid);
        if !name.trim().is_empty() {
            body.name = Some(name.to_owned());
        }
        body.color = color;
        let region = Region::new(
            self.region_id.clone(),
            self.body_id.clone(),
            vec![self.shell_id.clone()],
        );
        let shell = Shell::new(self.shell_id.clone(), self.region_id.clone());

        ir.geometry.bodies.push(body);
        ir.geometry.regions.push(region);
        ir.geometry.shells.push(shell);
        ir.geometry.points.extend(self.points);
        ir.geometry.vertices.extend(self.vertices);
        ir.geometry.curves.extend(self.curves);
        ir.geometry.edges.extend(self.edges);
        ir.geometry.surfaces.extend(self.surfaces);
        ir.geometry.pcurves.extend(self.pcurves);
        ir.geometry.faces.extend(self.faces);
        ir.geometry.loops.extend(self.loops);
        ir.geometry.coedges.extend(self.coedges);
        Ok(self.body_id)
    }
}
