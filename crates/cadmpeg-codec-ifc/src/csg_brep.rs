// SPDX-License-Identifier: Apache-2.0
//! Exact analytic B-rep and watertight mesh primitive builders for
//! ISO 16739-1 `IFCCSGPRIMITIVE3D` subtypes.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;
use std::f64::consts::TAU;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::analytic::{
    CircleCurve, ConeSurface, CylinderSurface, LineCurve, PlaneSurface, SphereSurface,
};
use cadmpeg_ir::geometry::pcurve::{
    HarmonicPcurve, LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata,
};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, RegionId, ShellId,
    SurfaceId, VertexId,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{
    Angle, FinitePoint3, NonNegativeLength, NonZeroLength, OrthonormalFrame3, ParameterInterval,
    PositiveReal,
};
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary,
    LoopRing, PcurveUse, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::transform::Transform;

use crate::geom_math::{cross, dot, normalize, sub, RawMesh, Vec2, Vec3, CIRCLE_SEGMENTS};

const MIN_DIM_MM: f64 = 1e-9;

pub(crate) type PlanarHoleLoop<'a> = (&'a [Vec3], &'a [(EdgeId, bool)]);

pub(crate) struct ExactBrepBuilder {
    pub(crate) tag: String,
    region_id: RegionId,
    pub(crate) shell_id: ShellId,
    points: Vec<Point>,
    vertices: Vec<Vertex>,
    curves: Vec<Curve>,
    pcurves: Vec<Pcurve>,
    surfaces: Vec<Surface>,
    edges: Vec<Edge>,
    coedges: Vec<Coedge>,
    loops: Vec<Loop>,
    faces: Vec<Face>,
    shells: Vec<Shell>,
    edge_pos_by_id: BTreeMap<String, usize>,
    seq: usize,
}

impl ExactBrepBuilder {
    pub(crate) fn new(owner_id: u64, prim_id: u64, existing: &[Body]) -> Result<Self, CodecError> {
        Self::new_tagged(&format!("csg-{owner_id}-{prim_id}"), existing)
    }

    pub(crate) fn new_tagged(base: &str, existing: &[Body]) -> Result<Self, CodecError> {
        let mut tag = base.to_owned();
        let mut rseq = 1usize;
        while existing
            .iter()
            .any(|b| b.id.as_str() == format!("ifc:model:body#{tag}"))
        {
            tag = format!("{base}-r{rseq}");
            rseq = rseq.checked_add(1).unwrap_or(rseq);
        }
        let region_id = RegionId::mint(format!("ifc:model:region#{tag}"))
            .map_err(|e| CodecError::malformed(format_args!("region id: {e}")))?;
        let shell_id = ShellId::mint(format!("ifc:model:shell#{tag}"))
            .map_err(|e| CodecError::malformed(format_args!("shell id: {e}")))?;
        Ok(Self {
            tag,
            region_id: region_id.clone(),
            shell_id: shell_id.clone(),
            points: Vec::new(),
            vertices: Vec::new(),
            curves: Vec::new(),
            pcurves: Vec::new(),
            surfaces: Vec::new(),
            edges: Vec::new(),
            coedges: Vec::new(),
            loops: Vec::new(),
            faces: Vec::new(),
            shells: vec![Shell::new(shell_id, region_id)],
            edge_pos_by_id: BTreeMap::new(),
            seq: 0,
        })
    }

    pub(crate) fn next_id(&mut self) -> Result<usize, String> {
        let cur = self.seq;
        self.seq = cur
            .checked_add(1)
            .ok_or_else(|| "csg id counter overflow".to_owned())?;
        Ok(cur)
    }

    pub(crate) fn add_vertex(&mut self, p: Vec3) -> Result<VertexId, String> {
        let s = self.next_id()?;
        let pid = PointId::mint(format!("ifc:model:point#{}-{s}", self.tag))
            .map_err(|e| e.to_string())?;
        let vid = VertexId::mint(format!("ifc:model:vertex#{}-{s}", self.tag))
            .map_err(|e| e.to_string())?;
        let fp = FinitePoint3::new(Point3::new(p[0], p[1], p[2]))
            .ok_or_else(|| "non-finite csg vertex".to_owned())?;
        self.points.push(Point::new(pid.clone(), fp, None));
        self.vertices.push(Vertex::new(vid.clone(), pid));
        Ok(vid)
    }

    pub(crate) fn add_surface(
        &mut self,
        solved: SolvedSurfaceGeometry,
    ) -> Result<SurfaceId, String> {
        let s = self.next_id()?;
        let sid = SurfaceId::mint(format!("ifc:model:surface#{}-{s}", self.tag))
            .map_err(|e| e.to_string())?;
        self.surfaces
            .push(Surface::new(sid.clone(), SurfaceGeometry::Solved(solved)));
        Ok(sid)
    }

    pub(crate) fn add_line_edge(
        &mut self,
        v0: &VertexId,
        v1: &VertexId,
        p0: Vec3,
        p1: Vec3,
    ) -> Result<EdgeId, String> {
        let diff = sub(p1, p0);
        let len = dot(diff, diff).sqrt();
        let udir = normalize(diff).ok_or_else(|| "degenerate csg edge".to_owned())?;
        let s = self.next_id()?;
        let cid = CurveId::mint(format!("ifc:model:curve#{}-{s}", self.tag))
            .map_err(|e| e.to_string())?;
        let eid =
            EdgeId::mint(format!("ifc:model:edge#{}-{s}", self.tag)).map_err(|e| e.to_string())?;
        let line = LineCurve::try_new(
            Point3::new(p0[0], p0[1], p0[2]),
            Vector3::new(udir[0], udir[1], udir[2]),
        )
        .map_err(str::to_owned)?;
        self.curves.push(Curve::new(
            cid.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Line(line)),
        ));
        let interval =
            ParameterInterval::new([0.0, len]).map_err(|e| std::string::ToString::to_string(&e))?;
        let pos = self.edges.len();
        self.edge_pos_by_id.insert(eid.as_str().to_owned(), pos);
        self.edges.push(Edge {
            ends: Some(EdgeEnds::new(v0.clone(), v1.clone())),
            ..Edge::new(eid.clone(), EdgeCarrier::Bounded(cid, interval))
        });
        Ok(eid)
    }

    pub(crate) fn add_circle_edge(
        &mut self,
        v: &VertexId,
        center: Vec3,
        axis: Vec3,
        x_dir: Vec3,
        radius: f64,
    ) -> Result<EdgeId, String> {
        let s = self.next_id()?;
        let cid = CurveId::mint(format!("ifc:model:curve#{}-{s}", self.tag))
            .map_err(|e| e.to_string())?;
        let eid =
            EdgeId::mint(format!("ifc:model:edge#{}-{s}", self.tag)).map_err(|e| e.to_string())?;
        let circle = CircleCurve::try_new(
            Point3::new(center[0], center[1], center[2]),
            Vector3::new(axis[0], axis[1], axis[2]),
            Vector3::new(x_dir[0], x_dir[1], x_dir[2]),
            radius,
        )
        .map_err(str::to_owned)?;
        self.curves.push(Curve::new(
            cid.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)),
        ));
        let interval =
            ParameterInterval::new([0.0, TAU]).map_err(|e| std::string::ToString::to_string(&e))?;
        let pos = self.edges.len();
        self.edge_pos_by_id.insert(eid.as_str().to_owned(), pos);
        self.edges.push(Edge {
            ends: Some(EdgeEnds::new(v.clone(), v.clone())),
            ..Edge::new(eid.clone(), EdgeCarrier::Bounded(cid, interval))
        });
        Ok(eid)
    }

    pub(crate) fn add_pcurve_line(
        &mut self,
        uv0: Vec2,
        uv1: Vec2,
        against: bool,
    ) -> Result<PcurveUse, String> {
        let s = self.next_id()?;
        let pid = PcurveId::mint(format!("ifc:model:pcurve#{}-{s}", self.tag))
            .map_err(|e| e.to_string())?;
        let geom = PcurveGeometry::Line(
            LinePcurve::try_new(
                Point2::new(uv0[0], uv0[1]),
                Point2::new(uv1[0] - uv0[0], uv1[1] - uv0[1]),
            )
            .map_err(str::to_owned)?,
        );
        self.pcurves.push(Pcurve {
            id: pid.clone(),
            geometry: geom,
            metadata: PcurveMetadata::default(),
        });
        PcurveUse::over(pid, [0.0, 1.0], against).map_err(|e| e.to_string())
    }

    pub(crate) fn add_pcurve_circle_on_plane(
        &mut self,
        radius: f64,
        against: bool,
    ) -> Result<PcurveUse, String> {
        let s = self.next_id()?;
        let pid = PcurveId::mint(format!("ifc:model:pcurve#{}-{s}", self.tag))
            .map_err(|e| e.to_string())?;
        let geom = PcurveGeometry::Harmonic(
            HarmonicPcurve::try_new(
                Point2::new(0.0, 0.0),
                Point2::new(radius, 0.0),
                Point2::new(0.0, radius),
            )
            .map_err(str::to_owned)?,
        );
        self.pcurves.push(Pcurve {
            id: pid.clone(),
            geometry: geom,
            metadata: PcurveMetadata::default(),
        });
        PcurveUse::over(pid, [0.0, TAU], against).map_err(|e| e.to_string())
    }

    pub(crate) fn add_planar_face(
        &mut self,
        pts: &[Vec3],
        edges: &[(EdgeId, bool)],
        out_normal: Vec3,
    ) -> Result<(), String> {
        self.add_planar_face_with_holes(pts, edges, &[], out_normal)
    }

    pub(crate) fn add_planar_face_with_holes(
        &mut self,
        pts: &[Vec3],
        edges: &[(EdgeId, bool)],
        holes: &[PlanarHoleLoop<'_>],
        out_normal: Vec3,
    ) -> Result<(), String> {
        let origin = pts[0];
        let u_ax =
            normalize(sub(pts[1], origin)).ok_or_else(|| "degenerate face u axis".to_owned())?;
        let v_ax = normalize(cross(out_normal, u_ax))
            .ok_or_else(|| "degenerate face v axis".to_owned())?;
        let surf = PlaneSurface::try_new(
            Point3::new(origin[0], origin[1], origin[2]),
            Vector3::new(out_normal[0], out_normal[1], out_normal[2]),
            Vector3::new(u_ax[0], u_ax[1], u_ax[2]),
        )
        .map_err(str::to_owned)?;
        let sid = self.add_surface(SolvedSurfaceGeometry::Plane(surf))?;
        let fs = self.next_id()?;
        let fid =
            FaceId::mint(format!("ifc:model:face#{}-{fs}", self.tag)).map_err(|e| e.to_string())?;
        let outer_lid = self.add_planar_loop(&fid, origin, u_ax, v_ax, pts, edges)?;
        let mut inner_lids = Vec::with_capacity(holes.len());
        for (h_pts, h_edges) in holes {
            inner_lids.push(self.add_planar_loop(&fid, origin, u_ax, v_ax, h_pts, h_edges)?);
        }
        self.faces.push(Face::new(
            fid,
            self.shell_id.clone(),
            sid,
            Sense::Forward,
            FaceLoops::classified(outer_lid, inner_lids),
        ));
        Ok(())
    }

    fn add_planar_loop(
        &mut self,
        fid: &FaceId,
        origin: Vec3,
        u_ax: Vec3,
        v_ax: Vec3,
        pts: &[Vec3],
        edges: &[(EdgeId, bool)],
    ) -> Result<LoopId, String> {
        let ls = self.next_id()?;
        let lid =
            LoopId::mint(format!("ifc:model:loop#{}-{ls}", self.tag)).map_err(|e| e.to_string())?;
        let mut coedge_ids = Vec::with_capacity(edges.len());
        let n = edges.len();
        for i in 0..n {
            let next = i.checked_add(1).and_then(|v| v.checked_rem(n)).unwrap_or(0);
            let (ref eid, fwd) = edges[i];
            let p_a = sub(pts[i], origin);
            let p_b = sub(pts[next], origin);
            let uv_a = [dot(p_a, u_ax), dot(p_a, v_ax)];
            let uv_b = [dot(p_b, u_ax), dot(p_b, v_ax)];
            let puse = if fwd {
                self.add_pcurve_line(uv_a, uv_b, false)?
            } else {
                self.add_pcurve_line(uv_b, uv_a, true)?
            };
            let cs = self.next_id()?;
            let cid = CoedgeId::mint(format!("ifc:model:coedge#{}-{cs}", self.tag))
                .map_err(|e| e.to_string())?;
            let sense = if fwd { Sense::Forward } else { Sense::Reversed };
            let mut ce = Coedge::new(cid.clone(), lid.clone(), eid.clone(), cid.clone(), sense);
            ce.pcurves.push(puse);
            self.coedges.push(ce);
            coedge_ids.push(cid);
        }
        let ring = LoopRing::new(coedge_ids, Vec::new()).map_err(|e| e.to_string())?;
        self.loops.push(Loop {
            id: lid.clone(),
            face: fid.clone(),
            boundary: LoopBoundary::Ring(ring),
        });
        Ok(lid)
    }

    pub(crate) fn push_coedge(&mut self, coedge: Coedge) {
        self.coedges.push(coedge);
    }

    pub(crate) fn push_loop(&mut self, lp: Loop) {
        self.loops.push(lp);
    }

    pub(crate) fn push_face(&mut self, face: Face) {
        self.faces.push(face);
    }

    pub(crate) fn finish(
        mut self,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        name: Option<&str>,
    ) -> Result<BodyId, CodecError> {
        // Wire radial_next rings around each shared edge.
        let mut by_edge: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (ci, ce) in self.coedges.iter().enumerate() {
            if let Some(&ei) = self.edge_pos_by_id.get(ce.edge.as_str()) {
                by_edge.entry(ei).or_default().push(ci);
            }
        }
        for idxs in by_edge.values() {
            let len = idxs.len();
            for pos in 0..len {
                let next_pos = pos
                    .checked_add(1)
                    .and_then(|v| v.checked_rem(len))
                    .unwrap_or(0);
                let next_id = self.coedges[idxs[next_pos]].id.clone();
                self.coedges[idxs[pos]].radial_next = next_id;
            }
        }

        let total = self
            .points
            .len()
            .checked_add(self.vertices.len())
            .and_then(|v| v.checked_add(self.curves.len()))
            .and_then(|v| v.checked_add(self.pcurves.len()))
            .and_then(|v| v.checked_add(self.surfaces.len()))
            .and_then(|v| v.checked_add(self.edges.len()))
            .and_then(|v| v.checked_add(self.coedges.len()))
            .and_then(|v| v.checked_add(self.loops.len()))
            .and_then(|v| v.checked_add(self.faces.len()))
            .and_then(|v| v.checked_add(self.shells.len()))
            .and_then(|v| v.checked_add(2))
            .ok_or_else(|| CodecError::malformed("csg brep entity count overflow"))?;
        ctx.charge_entities(
            cadmpeg_core::decode::u64_from_index(total),
            "IFC CSG analytic brep topology",
        )?;

        let body_id = BodyId::mint(format!("ifc:model:body#{}", self.tag))
            .map_err(|e| CodecError::malformed(format_args!("body id: {e}")))?;
        let mut body = Body::new(body_id.clone(), BodyKind::Solid);
        body.name = name.map(str::to_owned);
        let region = Region::new(self.region_id, body_id.clone(), vec![self.shell_id]);

        ir.geometry.bodies.push(body);
        ir.geometry.regions.push(region);
        ir.geometry.shells.append(&mut self.shells);
        ir.geometry.faces.append(&mut self.faces);
        ir.geometry.loops.append(&mut self.loops);
        ir.geometry.coedges.append(&mut self.coedges);
        ir.geometry.edges.append(&mut self.edges);
        ir.geometry.vertices.append(&mut self.vertices);
        ir.geometry.points.append(&mut self.points);
        ir.geometry.surfaces.append(&mut self.surfaces);
        ir.geometry.curves.append(&mut self.curves);
        ir.geometry.pcurves.append(&mut self.pcurves);
        Ok(body_id)
    }
}

struct BlockFaceSpec {
    verts: [usize; 4],
    edges: [(usize, bool); 4],
    normal: Vec3,
}

pub(crate) fn build_block_brep(
    b: &mut ExactBrepBuilder,
    tf: Transform,
    xl: f64,
    yl: f64,
    zl: f64,
) -> Result<(), String> {
    let raw = [
        [0.0, 0.0, 0.0],
        [xl, 0.0, 0.0],
        [xl, yl, 0.0],
        [0.0, yl, 0.0],
        [0.0, 0.0, zl],
        [xl, 0.0, zl],
        [xl, yl, zl],
        [0.0, yl, zl],
    ];
    let mut pts = Vec::with_capacity(8);
    let mut vs = Vec::with_capacity(8);
    for &p in &raw {
        let wp = apply_pt(tf, p).ok_or_else(|| "non-finite block vertex".to_owned())?;
        vs.push(b.add_vertex(wp)?);
        pts.push(wp);
    }
    let e_defs = [
        (0usize, 1usize),
        (1, 2),
        (2, 3),
        (3, 0),
        (4, 5),
        (5, 6),
        (6, 7),
        (7, 4),
        (0, 4),
        (1, 5),
        (2, 6),
        (3, 7),
    ];
    let mut es = Vec::with_capacity(12);
    for &(i0, i1) in &e_defs {
        es.push(b.add_line_edge(&vs[i0], &vs[i1], pts[i0], pts[i1])?);
    }
    let faces = [
        BlockFaceSpec {
            verts: [0, 3, 2, 1],
            edges: [(3, false), (2, false), (1, false), (0, false)],
            normal: [0.0, 0.0, -1.0],
        },
        BlockFaceSpec {
            verts: [4, 5, 6, 7],
            edges: [(4, true), (5, true), (6, true), (7, true)],
            normal: [0.0, 0.0, 1.0],
        },
        BlockFaceSpec {
            verts: [0, 1, 5, 4],
            edges: [(0, true), (9, true), (4, false), (8, false)],
            normal: [0.0, -1.0, 0.0],
        },
        BlockFaceSpec {
            verts: [2, 3, 7, 6],
            edges: [(2, true), (11, true), (6, false), (10, false)],
            normal: [0.0, 1.0, 0.0],
        },
        BlockFaceSpec {
            verts: [3, 0, 4, 7],
            edges: [(3, true), (8, true), (7, false), (11, false)],
            normal: [-1.0, 0.0, 0.0],
        },
        BlockFaceSpec {
            verts: [1, 2, 6, 5],
            edges: [(1, true), (10, true), (5, false), (9, false)],
            normal: [1.0, 0.0, 0.0],
        },
    ];
    for spec in faces {
        let f_pts = spec.verts.map(|vi| pts[vi]);
        let f_es = spec.edges.map(|(ei, f)| (es[ei].clone(), f));
        let wn =
            apply_dir(tf, spec.normal).ok_or_else(|| "degenerate block face normal".to_owned())?;
        b.add_planar_face(&f_pts, &f_es, wn)?;
    }
    Ok(())
}

pub(crate) fn build_pyramid_brep(
    b: &mut ExactBrepBuilder,
    tf: Transform,
    xl: f64,
    yl: f64,
    h: f64,
) -> Result<(), String> {
    let raw = [
        [0.0, 0.0, 0.0],
        [xl, 0.0, 0.0],
        [xl, yl, 0.0],
        [0.0, yl, 0.0],
        [xl * 0.5, yl * 0.5, h],
    ];
    let mut pts = Vec::with_capacity(5);
    let mut vs = Vec::with_capacity(5);
    for &p in &raw {
        let wp = apply_pt(tf, p).ok_or_else(|| "non-finite pyramid vertex".to_owned())?;
        vs.push(b.add_vertex(wp)?);
        pts.push(wp);
    }
    let e_defs = [
        (0usize, 1usize),
        (1, 2),
        (2, 3),
        (3, 0),
        (0, 4),
        (1, 4),
        (2, 4),
        (3, 4),
    ];
    let mut es = Vec::with_capacity(8);
    for &(i0, i1) in &e_defs {
        es.push(b.add_line_edge(&vs[i0], &vs[i1], pts[i0], pts[i1])?);
    }
    // Base (-Z).
    let base_n = apply_dir(tf, [0.0, 0.0, -1.0]).ok_or_else(|| "degenerate normal".to_owned())?;
    b.add_planar_face(
        &[pts[0], pts[3], pts[2], pts[1]],
        &[
            (es[3].clone(), false),
            (es[2].clone(), false),
            (es[1].clone(), false),
            (es[0].clone(), false),
        ],
        base_n,
    )?;
    // 4 triangular sides.
    let sides = [
        (0usize, 1usize, 0usize, 5usize, 4usize),
        (1, 2, 1, 6, 5),
        (2, 3, 2, 7, 6),
        (3, 0, 3, 4, 7),
    ];
    for (i0, i1, e_base, e_up, e_down) in sides {
        let n = normalize(cross(sub(pts[i1], pts[i0]), sub(pts[4], pts[i0])))
            .ok_or_else(|| "degenerate pyramid side normal".to_owned())?;
        b.add_planar_face(
            &[pts[i0], pts[i1], pts[4]],
            &[
                (es[e_base].clone(), true),
                (es[e_up].clone(), true),
                (es[e_down].clone(), false),
            ],
            n,
        )?;
    }
    Ok(())
}

pub(crate) fn build_cylinder_brep(
    b: &mut ExactBrepBuilder,
    tf: Transform,
    h: f64,
    r: f64,
) -> Result<(), String> {
    let origin = apply_pt(tf, [0.0, 0.0, 0.0]).ok_or_else(|| "non-finite origin".to_owned())?;
    let top_c = apply_pt(tf, [0.0, 0.0, h]).ok_or_else(|| "non-finite top center".to_owned())?;
    let p_bot = apply_pt(tf, [r, 0.0, 0.0]).ok_or_else(|| "non-finite bot seam".to_owned())?;
    let p_top = apply_pt(tf, [r, 0.0, h]).ok_or_else(|| "non-finite top seam".to_owned())?;
    let x_dir = apply_dir(tf, [1.0, 0.0, 0.0]).ok_or_else(|| "degenerate x dir".to_owned())?;
    let z_dir = apply_dir(tf, [0.0, 0.0, 1.0]).ok_or_else(|| "degenerate z dir".to_owned())?;

    let v_bot = b.add_vertex(p_bot)?;
    let v_top = b.add_vertex(p_top)?;
    let e_bot = b.add_circle_edge(&v_bot, origin, z_dir, x_dir, r)?;
    let e_top = b.add_circle_edge(&v_top, top_c, z_dir, x_dir, r)?;
    let e_seam = b.add_line_edge(&v_bot, &v_top, p_bot, p_top)?;

    let cyl = CylinderSurface::try_new(
        Point3::new(origin[0], origin[1], origin[2]),
        Vector3::new(z_dir[0], z_dir[1], z_dir[2]),
        Vector3::new(x_dir[0], x_dir[1], x_dir[2]),
        r,
    )
    .map_err(str::to_owned)?;
    let bot_pl = PlaneSurface::try_new(
        Point3::new(origin[0], origin[1], origin[2]),
        Vector3::new(z_dir[0], z_dir[1], z_dir[2]),
        Vector3::new(x_dir[0], x_dir[1], x_dir[2]),
    )
    .map_err(str::to_owned)?;
    let top_pl = PlaneSurface::try_new(
        Point3::new(top_c[0], top_c[1], top_c[2]),
        Vector3::new(z_dir[0], z_dir[1], z_dir[2]),
        Vector3::new(x_dir[0], x_dir[1], x_dir[2]),
    )
    .map_err(str::to_owned)?;

    let s_cyl = b.add_surface(SolvedSurfaceGeometry::Cylinder(cyl))?;
    let s_bot = b.add_surface(SolvedSurfaceGeometry::Plane(bot_pl))?;
    let s_top = b.add_surface(SolvedSurfaceGeometry::Plane(top_pl))?;

    // Side face loop: [bot fwd (0..TAU, 0), seam fwd (TAU, 0..H), top rev (TAU..0, H), seam rev (0, H..0)].
    let fs = b.next_id()?;
    let fid = FaceId::mint(format!("ifc:model:face#{}-{fs}", b.tag)).map_err(|e| e.to_string())?;
    let lid = LoopId::mint(format!("ifc:model:loop#{}-{fs}", b.tag)).map_err(|e| e.to_string())?;
    let specs = [
        (e_bot.clone(), Sense::Forward, [0.0, 0.0], [TAU, 0.0], false),
        (e_seam.clone(), Sense::Forward, [TAU, 0.0], [TAU, h], false),
        (e_top.clone(), Sense::Reversed, [0.0, h], [TAU, h], true),
        (e_seam, Sense::Reversed, [0.0, 0.0], [0.0, h], true),
    ];
    let mut cids = Vec::with_capacity(4);
    for (eid, sense, uv0, uv1, against) in specs {
        let cs = b.next_id()?;
        let cid = CoedgeId::mint(format!("ifc:model:coedge#{}-{cs}", b.tag))
            .map_err(|e| e.to_string())?;
        let mut ce = Coedge::new(cid.clone(), lid.clone(), eid, cid.clone(), sense);
        ce.pcurves.push(b.add_pcurve_line(uv0, uv1, against)?);
        b.coedges.push(ce);
        cids.push(cid);
    }
    b.loops.push(Loop {
        id: lid.clone(),
        face: fid.clone(),
        boundary: LoopBoundary::Ring(LoopRing::new(cids, Vec::new()).map_err(|e| e.to_string())?),
    });
    b.faces.push(Face::new(
        fid,
        b.shell_id.clone(),
        s_cyl,
        Sense::Forward,
        FaceLoops::classified(lid, Vec::new()),
    ));

    // Bottom cap (-Z, reversed plane).
    let bs = b.next_id()?;
    let bfid = FaceId::mint(format!("ifc:model:face#{}-{bs}", b.tag)).map_err(|e| e.to_string())?;
    let blid = LoopId::mint(format!("ifc:model:loop#{}-{bs}", b.tag)).map_err(|e| e.to_string())?;
    let bcid =
        CoedgeId::mint(format!("ifc:model:coedge#{}-{bs}", b.tag)).map_err(|e| e.to_string())?;
    let mut bce = Coedge::new(
        bcid.clone(),
        blid.clone(),
        e_bot,
        bcid.clone(),
        Sense::Reversed,
    );
    bce.pcurves.push(b.add_pcurve_circle_on_plane(r, true)?);
    b.coedges.push(bce);
    b.loops.push(Loop {
        id: blid.clone(),
        face: bfid.clone(),
        boundary: LoopBoundary::Ring(
            LoopRing::new(vec![bcid], Vec::new()).map_err(|e| e.to_string())?,
        ),
    });
    b.faces.push(Face::new(
        bfid,
        b.shell_id.clone(),
        s_bot,
        Sense::Reversed,
        FaceLoops::classified(blid, Vec::new()),
    ));

    // Top cap (+Z, forward plane).
    let ts = b.next_id()?;
    let tfid = FaceId::mint(format!("ifc:model:face#{}-{ts}", b.tag)).map_err(|e| e.to_string())?;
    let tlid = LoopId::mint(format!("ifc:model:loop#{}-{ts}", b.tag)).map_err(|e| e.to_string())?;
    let tcid =
        CoedgeId::mint(format!("ifc:model:coedge#{}-{ts}", b.tag)).map_err(|e| e.to_string())?;
    let mut tce = Coedge::new(
        tcid.clone(),
        tlid.clone(),
        e_top,
        tcid.clone(),
        Sense::Forward,
    );
    tce.pcurves.push(b.add_pcurve_circle_on_plane(r, false)?);
    b.coedges.push(tce);
    b.loops.push(Loop {
        id: tlid.clone(),
        face: tfid.clone(),
        boundary: LoopBoundary::Ring(
            LoopRing::new(vec![tcid], Vec::new()).map_err(|e| e.to_string())?,
        ),
    });
    b.faces.push(Face::new(
        tfid,
        b.shell_id.clone(),
        s_top,
        Sense::Forward,
        FaceLoops::classified(tlid, Vec::new()),
    ));
    Ok(())
}

pub(crate) fn build_cone_brep(
    b: &mut ExactBrepBuilder,
    tf: Transform,
    h: f64,
    r: f64,
) -> Result<(), String> {
    let origin = apply_pt(tf, [0.0, 0.0, 0.0]).ok_or_else(|| "non-finite origin".to_owned())?;
    let p_base = apply_pt(tf, [r, 0.0, 0.0]).ok_or_else(|| "non-finite base seam".to_owned())?;
    let p_apex = apply_pt(tf, [0.0, 0.0, h]).ok_or_else(|| "non-finite apex".to_owned())?;
    let x_dir = apply_dir(tf, [1.0, 0.0, 0.0]).ok_or_else(|| "degenerate x dir".to_owned())?;
    let z_dir = apply_dir(tf, [0.0, 0.0, 1.0]).ok_or_else(|| "degenerate z dir".to_owned())?;

    let v_base = b.add_vertex(p_base)?;
    let v_apex = b.add_vertex(p_apex)?;
    let e_base = b.add_circle_edge(&v_base, origin, z_dir, x_dir, r)?;
    let e_seam = b.add_line_edge(&v_base, &v_apex, p_base, p_apex)?;

    let f_origin = FinitePoint3::new(Point3::new(origin[0], origin[1], origin[2]))
        .ok_or_else(|| "non-finite cone origin".to_owned())?;
    let frame = OrthonormalFrame3::new(
        Vector3::new(z_dir[0], z_dir[1], z_dir[2]),
        Vector3::new(x_dir[0], x_dir[1], x_dir[2]),
    )
    .ok_or_else(|| "invalid cone frame".to_owned())?;
    let radius = NonNegativeLength::new(r).ok_or_else(|| "invalid cone radius".to_owned())?;
    // Negative half-angle so local_radius(v) = r + v * tan(half_angle) vanishes at v = h.
    let half_angle = Angle::new(-r.atan2(h)).ok_or_else(|| "invalid cone angle".to_owned())?;
    let cone = ConeSurface::new(f_origin, frame, radius, PositiveReal::ONE, half_angle);
    let bot_pl = PlaneSurface::try_new(
        Point3::new(origin[0], origin[1], origin[2]),
        Vector3::new(z_dir[0], z_dir[1], z_dir[2]),
        Vector3::new(x_dir[0], x_dir[1], x_dir[2]),
    )
    .map_err(str::to_owned)?;
    let s_cone = b.add_surface(SolvedSurfaceGeometry::Cone(cone))?;
    let s_bot = b.add_surface(SolvedSurfaceGeometry::Plane(bot_pl))?;

    // Conical side face: [base fwd (0..TAU, 0), seam fwd (TAU, 0..H), seam rev (0, H..0)].
    let fs = b.next_id()?;
    let fid = FaceId::mint(format!("ifc:model:face#{}-{fs}", b.tag)).map_err(|e| e.to_string())?;
    let lid = LoopId::mint(format!("ifc:model:loop#{}-{fs}", b.tag)).map_err(|e| e.to_string())?;
    let specs = [
        (
            e_base.clone(),
            Sense::Forward,
            [0.0, 0.0],
            [TAU, 0.0],
            false,
        ),
        (e_seam.clone(), Sense::Forward, [TAU, 0.0], [TAU, h], false),
        (e_seam, Sense::Reversed, [0.0, 0.0], [0.0, h], true),
    ];
    let mut cids = Vec::with_capacity(3);
    for (eid, sense, uv0, uv1, against) in specs {
        let cs = b.next_id()?;
        let cid = CoedgeId::mint(format!("ifc:model:coedge#{}-{cs}", b.tag))
            .map_err(|e| e.to_string())?;
        let mut ce = Coedge::new(cid.clone(), lid.clone(), eid, cid.clone(), sense);
        ce.pcurves.push(b.add_pcurve_line(uv0, uv1, against)?);
        b.coedges.push(ce);
        cids.push(cid);
    }
    b.loops.push(Loop {
        id: lid.clone(),
        face: fid.clone(),
        boundary: LoopBoundary::Ring(LoopRing::new(cids, Vec::new()).map_err(|e| e.to_string())?),
    });
    b.faces.push(Face::new(
        fid,
        b.shell_id.clone(),
        s_cone,
        Sense::Forward,
        FaceLoops::classified(lid, Vec::new()),
    ));

    // Base cap (-Z).
    let bs = b.next_id()?;
    let bfid = FaceId::mint(format!("ifc:model:face#{}-{bs}", b.tag)).map_err(|e| e.to_string())?;
    let blid = LoopId::mint(format!("ifc:model:loop#{}-{bs}", b.tag)).map_err(|e| e.to_string())?;
    let bcid =
        CoedgeId::mint(format!("ifc:model:coedge#{}-{bs}", b.tag)).map_err(|e| e.to_string())?;
    let mut bce = Coedge::new(
        bcid.clone(),
        blid.clone(),
        e_base,
        bcid.clone(),
        Sense::Reversed,
    );
    bce.pcurves.push(b.add_pcurve_circle_on_plane(r, true)?);
    b.coedges.push(bce);
    b.loops.push(Loop {
        id: blid.clone(),
        face: bfid.clone(),
        boundary: LoopBoundary::Ring(
            LoopRing::new(vec![bcid], Vec::new()).map_err(|e| e.to_string())?,
        ),
    });
    b.faces.push(Face::new(
        bfid,
        b.shell_id.clone(),
        s_bot,
        Sense::Reversed,
        FaceLoops::classified(blid, Vec::new()),
    ));
    Ok(())
}

pub(crate) fn build_sphere_brep(
    b: &mut ExactBrepBuilder,
    tf: Transform,
    r: f64,
) -> Result<(), String> {
    let center = apply_pt(tf, [0.0, 0.0, 0.0]).ok_or_else(|| "non-finite center".to_owned())?;
    let p_eq = apply_pt(tf, [r, 0.0, 0.0]).ok_or_else(|| "non-finite equator pt".to_owned())?;
    let p_north = apply_pt(tf, [0.0, 0.0, r]).ok_or_else(|| "non-finite north pole".to_owned())?;
    let p_south = apply_pt(tf, [0.0, 0.0, -r]).ok_or_else(|| "non-finite south pole".to_owned())?;
    let x_dir = apply_dir(tf, [1.0, 0.0, 0.0]).ok_or_else(|| "degenerate x dir".to_owned())?;
    let z_dir = apply_dir(tf, [0.0, 0.0, 1.0]).ok_or_else(|| "degenerate z dir".to_owned())?;

    let v_eq = b.add_vertex(p_eq)?;
    let v_north = b.add_vertex(p_north)?;
    let v_south = b.add_vertex(p_south)?;
    let e_eq = b.add_circle_edge(&v_eq, center, z_dir, x_dir, r)?;

    let f_center = FinitePoint3::new(Point3::new(center[0], center[1], center[2]))
        .ok_or_else(|| "non-finite sphere center".to_owned())?;
    let frame = OrthonormalFrame3::new(
        Vector3::new(z_dir[0], z_dir[1], z_dir[2]),
        Vector3::new(x_dir[0], x_dir[1], x_dir[2]),
    )
    .ok_or_else(|| "invalid sphere frame".to_owned())?;
    let rad = NonZeroLength::new(r).ok_or_else(|| "invalid sphere radius".to_owned())?;
    let s_sph = b.add_surface(SolvedSurfaceGeometry::Sphere(SphereSurface::new(
        f_center, frame, rad,
    )))?;

    // North hemisphere: outer = equator fwd, inner = VertexLoop(north).
    let ns = b.next_id()?;
    let nfid = FaceId::mint(format!("ifc:model:face#{}-{ns}", b.tag)).map_err(|e| e.to_string())?;
    let n_outer =
        LoopId::mint(format!("ifc:model:loop#{}-{ns}", b.tag)).map_err(|e| e.to_string())?;
    let n_pole =
        LoopId::mint(format!("ifc:model:loop#{}-np-{ns}", b.tag)).map_err(|e| e.to_string())?;
    let ncid =
        CoedgeId::mint(format!("ifc:model:coedge#{}-{ns}", b.tag)).map_err(|e| e.to_string())?;
    let mut nce = Coedge::new(
        ncid.clone(),
        n_outer.clone(),
        e_eq.clone(),
        ncid.clone(),
        Sense::Forward,
    );
    nce.pcurves
        .push(b.add_pcurve_line([0.0, 0.0], [TAU, 0.0], false)?);
    b.coedges.push(nce);
    b.loops.push(Loop {
        id: n_outer.clone(),
        face: nfid.clone(),
        boundary: LoopBoundary::Ring(
            LoopRing::new(vec![ncid], Vec::new()).map_err(|e| e.to_string())?,
        ),
    });
    b.loops.push(Loop {
        id: n_pole.clone(),
        face: nfid.clone(),
        boundary: LoopBoundary::Vertex {
            vertex: v_north,
            pcurves: Vec::new(),
        },
    });
    b.faces.push(Face::new(
        nfid,
        b.shell_id.clone(),
        s_sph.clone(),
        Sense::Forward,
        FaceLoops::classified(n_outer, vec![n_pole]),
    ));

    // South hemisphere: outer = equator rev, inner = VertexLoop(south).
    let ss = b.next_id()?;
    let sfid = FaceId::mint(format!("ifc:model:face#{}-{ss}", b.tag)).map_err(|e| e.to_string())?;
    let s_outer =
        LoopId::mint(format!("ifc:model:loop#{}-{ss}", b.tag)).map_err(|e| e.to_string())?;
    let s_pole =
        LoopId::mint(format!("ifc:model:loop#{}-sp-{ss}", b.tag)).map_err(|e| e.to_string())?;
    let scid =
        CoedgeId::mint(format!("ifc:model:coedge#{}-{ss}", b.tag)).map_err(|e| e.to_string())?;
    let mut sce = Coedge::new(
        scid.clone(),
        s_outer.clone(),
        e_eq,
        scid.clone(),
        Sense::Reversed,
    );
    sce.pcurves
        .push(b.add_pcurve_line([0.0, 0.0], [TAU, 0.0], true)?);
    b.coedges.push(sce);
    b.loops.push(Loop {
        id: s_outer.clone(),
        face: sfid.clone(),
        boundary: LoopBoundary::Ring(
            LoopRing::new(vec![scid], Vec::new()).map_err(|e| e.to_string())?,
        ),
    });
    b.loops.push(Loop {
        id: s_pole.clone(),
        face: sfid.clone(),
        boundary: LoopBoundary::Vertex {
            vertex: v_south,
            pcurves: Vec::new(),
        },
    });
    b.faces.push(Face::new(
        sfid,
        b.shell_id.clone(),
        s_sph,
        Sense::Forward,
        FaceLoops::classified(s_outer, vec![s_pole]),
    ));
    Ok(())
}

// ============================================================================
// Closed watertight mesh generators for CSG primitives used in booleans
// ============================================================================

pub(crate) fn mesh_block(
    tf: Transform,
    xl: f64,
    yl: f64,
    zl: f64,
) -> Result<RawMesh, &'static str> {
    let raw = [
        [0.0, 0.0, 0.0],
        [xl, 0.0, 0.0],
        [xl, yl, 0.0],
        [0.0, yl, 0.0],
        [0.0, 0.0, zl],
        [xl, 0.0, zl],
        [xl, yl, zl],
        [0.0, yl, zl],
    ];
    let vertices = raw
        .iter()
        .map(|&p| tf.apply_point(Point3::new(p[0], p[1], p[2])))
        .collect::<Option<Vec<_>>>()
        .ok_or("non-finite block vertex")?;
    let triangles = vec![
        [0, 3, 2],
        [0, 2, 1],
        [4, 5, 6],
        [4, 6, 7],
        [0, 1, 5],
        [0, 5, 4],
        [2, 3, 7],
        [2, 7, 6],
        [3, 0, 4],
        [3, 4, 7],
        [1, 2, 6],
        [1, 6, 5],
    ];
    Ok(RawMesh {
        vertices,
        triangles,
        normals: None,
    })
}

pub(crate) fn mesh_pyramid(
    tf: Transform,
    xl: f64,
    yl: f64,
    h: f64,
) -> Result<RawMesh, &'static str> {
    let raw = [
        [0.0, 0.0, 0.0],
        [xl, 0.0, 0.0],
        [xl, yl, 0.0],
        [0.0, yl, 0.0],
        [xl * 0.5, yl * 0.5, h],
    ];
    let vertices = raw
        .iter()
        .map(|&p| tf.apply_point(Point3::new(p[0], p[1], p[2])))
        .collect::<Option<Vec<_>>>()
        .ok_or("non-finite pyramid vertex")?;
    let triangles = vec![
        [0, 3, 2],
        [0, 2, 1],
        [0, 1, 4],
        [1, 2, 4],
        [2, 3, 4],
        [3, 0, 4],
    ];
    Ok(RawMesh {
        vertices,
        triangles,
        normals: None,
    })
}

pub(crate) fn mesh_cylinder(tf: Transform, h: f64, r: f64) -> Result<RawMesh, &'static str> {
    let segs = usize::try_from(CIRCLE_SEGMENTS).unwrap_or(32);
    let mut vertices = Vec::with_capacity(
        segs.checked_mul(2)
            .and_then(|v| v.checked_add(2))
            .ok_or("overflow")?,
    );
    for i in 0..CIRCLE_SEGMENTS {
        let (s, c) = (TAU * f64::from(i) / f64::from(CIRCLE_SEGMENTS)).sin_cos();
        vertices.push(
            tf.apply_point(Point3::new(r * c, r * s, 0.0))
                .ok_or("non-finite cylinder vertex")?,
        );
    }
    for i in 0..CIRCLE_SEGMENTS {
        let (s, c) = (TAU * f64::from(i) / f64::from(CIRCLE_SEGMENTS)).sin_cos();
        vertices.push(
            tf.apply_point(Point3::new(r * c, r * s, h))
                .ok_or("non-finite cylinder vertex")?,
        );
    }
    let bot_c = u32::try_from(vertices.len()).map_err(|_| "overflow")?;
    vertices.push(
        tf.apply_point(Point3::new(0.0, 0.0, 0.0))
            .ok_or("non-finite")?,
    );
    let top_c = u32::try_from(vertices.len()).map_err(|_| "overflow")?;
    vertices.push(
        tf.apply_point(Point3::new(0.0, 0.0, h))
            .ok_or("non-finite")?,
    );
    let mut triangles = Vec::with_capacity(segs.checked_mul(4).ok_or("overflow")?);
    for i in 0..segs {
        let next = i
            .checked_add(1)
            .and_then(|v| v.checked_rem(segs))
            .unwrap_or(0);
        let b0 = u32::try_from(i).map_err(|_| "overflow")?;
        let b1 = u32::try_from(next).map_err(|_| "overflow")?;
        let t0 = u32::try_from(i.checked_add(segs).ok_or("overflow")?).map_err(|_| "overflow")?;
        let t1 =
            u32::try_from(next.checked_add(segs).ok_or("overflow")?).map_err(|_| "overflow")?;
        triangles.push([bot_c, b1, b0]);
        triangles.push([top_c, t0, t1]);
        triangles.push([b0, b1, t1]);
        triangles.push([b0, t1, t0]);
    }
    Ok(RawMesh {
        vertices,
        triangles,
        normals: None,
    })
}

pub(crate) fn mesh_cone(tf: Transform, h: f64, r: f64) -> Result<RawMesh, &'static str> {
    let segs = usize::try_from(CIRCLE_SEGMENTS).unwrap_or(32);
    let mut vertices = Vec::with_capacity(segs.checked_add(2).ok_or("overflow")?);
    for i in 0..CIRCLE_SEGMENTS {
        let (s, c) = (TAU * f64::from(i) / f64::from(CIRCLE_SEGMENTS)).sin_cos();
        vertices.push(
            tf.apply_point(Point3::new(r * c, r * s, 0.0))
                .ok_or("non-finite cone vertex")?,
        );
    }
    let bot_c = u32::try_from(vertices.len()).map_err(|_| "overflow")?;
    vertices.push(
        tf.apply_point(Point3::new(0.0, 0.0, 0.0))
            .ok_or("non-finite")?,
    );
    let apex = u32::try_from(vertices.len()).map_err(|_| "overflow")?;
    vertices.push(
        tf.apply_point(Point3::new(0.0, 0.0, h))
            .ok_or("non-finite")?,
    );
    let mut triangles = Vec::with_capacity(segs.checked_mul(2).ok_or("overflow")?);
    for i in 0..segs {
        let next = i
            .checked_add(1)
            .and_then(|v| v.checked_rem(segs))
            .unwrap_or(0);
        let b0 = u32::try_from(i).map_err(|_| "overflow")?;
        let b1 = u32::try_from(next).map_err(|_| "overflow")?;
        triangles.push([bot_c, b1, b0]);
        triangles.push([b0, b1, apex]);
    }
    Ok(RawMesh {
        vertices,
        triangles,
        normals: None,
    })
}

pub(crate) fn mesh_sphere(tf: Transform, r: f64) -> Result<RawMesh, &'static str> {
    let slices = 24usize;
    let stacks = 12usize;
    let mut vertices = Vec::new();
    let north = 0u32;
    vertices.push(
        tf.apply_point(Point3::new(0.0, 0.0, r))
            .ok_or("non-finite")?,
    );
    let stack_f =
        cadmpeg_core::convert::f64_from_i64(i64::try_from(stacks).map_err(|_| "overflow")?)
            .ok_or("overflow")?;
    let slice_f =
        cadmpeg_core::convert::f64_from_i64(i64::try_from(slices).map_err(|_| "overflow")?)
            .ok_or("overflow")?;
    for st in 1..stacks {
        let phi = std::f64::consts::PI
            * cadmpeg_core::convert::f64_from_i64(i64::try_from(st).map_err(|_| "overflow")?)
                .ok_or("overflow")?
            / stack_f;
        let (sp, cp) = phi.sin_cos();
        for sl in 0..slices {
            let theta = TAU
                * cadmpeg_core::convert::f64_from_i64(i64::try_from(sl).map_err(|_| "overflow")?)
                    .ok_or("overflow")?
                / slice_f;
            let (stheta, ctheta) = theta.sin_cos();
            vertices.push(
                tf.apply_point(Point3::new(r * sp * ctheta, r * sp * stheta, r * cp))
                    .ok_or("non-finite")?,
            );
        }
    }
    let south = u32::try_from(vertices.len()).map_err(|_| "overflow")?;
    vertices.push(
        tf.apply_point(Point3::new(0.0, 0.0, -r))
            .ok_or("non-finite")?,
    );

    let ring_idx = |ring: usize, sl: usize| -> Result<u32, &'static str> {
        let idx = 1usize
            .checked_add(ring.checked_mul(slices).ok_or("overflow")?)
            .and_then(|v| v.checked_add(sl))
            .ok_or("overflow")?;
        u32::try_from(idx).map_err(|_| "overflow")
    };
    let mut triangles = Vec::new();
    for sl in 0..slices {
        let ns = sl
            .checked_add(1)
            .and_then(|v| v.checked_rem(slices))
            .unwrap_or(0);
        triangles.push([north, ring_idx(0, sl)?, ring_idx(0, ns)?]);
    }
    let mid_rings = stacks.checked_sub(2).ok_or("overflow")?;
    for st in 0..mid_rings {
        let next_st = st.checked_add(1).ok_or("overflow")?;
        for sl in 0..slices {
            let ns = sl
                .checked_add(1)
                .and_then(|v| v.checked_rem(slices))
                .unwrap_or(0);
            let idx00 = ring_idx(st, sl)?;
            let idx01 = ring_idx(st, ns)?;
            let idx11 = ring_idx(next_st, ns)?;
            let idx10 = ring_idx(next_st, sl)?;
            triangles.push([idx00, idx10, idx11]);
            triangles.push([idx00, idx11, idx01]);
        }
    }
    for sl in 0..slices {
        let ns = sl
            .checked_add(1)
            .and_then(|v| v.checked_rem(slices))
            .unwrap_or(0);
        triangles.push([south, ring_idx(mid_rings, ns)?, ring_idx(mid_rings, sl)?]);
    }
    Ok(RawMesh {
        vertices,
        triangles,
        normals: None,
    })
}

pub(crate) fn valid_pos(v: f64) -> bool {
    v.is_finite() && v > MIN_DIM_MM
}

pub(crate) fn apply_pt(tf: Transform, p: Vec3) -> Option<Vec3> {
    let wp = tf.apply_point(Point3::new(p[0], p[1], p[2]))?.get();
    Some([wp.x, wp.y, wp.z])
}

pub(crate) fn apply_dir(tf: Transform, v: Vec3) -> Option<Vec3> {
    let r = tf.rows();
    normalize([
        r[0][0] * v[0] + r[0][1] * v[1] + r[0][2] * v[2],
        r[1][0] * v[0] + r[1][1] * v[1] + r[1][2] * v[2],
        r[2][0] * v[0] + r[2][1] * v[1] + r[2][2] * v[2],
    ])
}
