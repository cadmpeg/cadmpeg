// SPDX-License-Identifier: Apache-2.0
//! Exact analytic CADIR B-rep solid extrusion synthesis for IDF 2.0 / 3.0 / 4.0
//! outlines (`.BOARD_OUTLINE`, `.PANEL_OUTLINE`, `.OTHER_OUTLINE`,
//! `.ELECTRICAL`, `.MECHANICAL`) and qualifying `.DRILLED_HOLES`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

mod profile;

use std::f64::consts::TAU;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::analytic::{CircleCurve, CylinderSurface, LineCurve, PlaneSurface};
use cadmpeg_ir::geometry::pcurve::{
    CirclePcurve, LinePcurve, Pcurve, PcurveGeneralForm, PcurveGeometry, PcurveMetadata,
};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, RegionId, ShellId,
    SurfaceId, VertexId,
};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary,
    LoopRing, PcurveUse, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::CadIr;

use self::profile::{
    attach_drilled_hole, build_islands, build_validated_loops, validate_loop_disjointness,
    Island2D, Loop2D, SegKind,
};
pub(crate) use self::profile::{
    group_loops, FULL_CIRCLE_ANGLE_TOL_DEG, LOOP_CLOSURE_TOL_MM, MIN_ARC_ANGLE_DEG,
    MIN_GEOMETRY_EXTENT_MM,
};
use crate::parser::{DrilledHole, OutlineVertex};

/// Maximum B-rep faces emitted for a single IDF document to keep decoding bounded.
// resource-cap: MAX_BREP_FACES = 2
const MAX_BREP_FACES: usize = 200_000;

/// Result of attempting to extrude a planar IDF outline into solid body/bodies.
pub(crate) struct ExtrusionResult {
    /// Body IDs synthesized and pushed into `ir.geometry.bodies`.
    pub(crate) body_ids: Vec<BodyId>,
    /// Number of drilled holes successfully bored into board solids.
    pub(crate) bored_holes: usize,
    /// Non-empty explanation when the outline could not be cleanly extruded.
    pub(crate) pending_reason: Option<String>,
}

/// Inputs describing a planar IDF outline extrusion request.
pub(crate) struct ExtrudeRequest<'a> {
    pub(crate) id_prefix: &'a str,
    pub(crate) body_name: &'a str,
    pub(crate) vertices: &'a [OutlineVertex],
    pub(crate) scale: f64,
    pub(crate) thickness_mm: f64,
    pub(crate) drilled_holes: &'a [DrilledHole],
}

/// Attempt to extrude an IDF outline (and optional board `.DRILLED_HOLES`) into
/// one or more closed analytic CADIR B-rep `BodyKind::Solid` bodies spanning
/// `z = 0..thickness_mm`.
pub(crate) fn extrude_outline(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    req: &ExtrudeRequest<'_>,
    emitted_faces: &mut usize,
) -> Result<ExtrusionResult, CodecError> {
    let id_prefix = req.id_prefix;
    let body_name = req.body_name;
    let vertices = req.vertices;
    let scale = req.scale;
    let thickness_mm = req.thickness_mm;
    let drilled_holes = req.drilled_holes;
    if !thickness_mm.is_finite() || thickness_mm <= MIN_GEOMETRY_EXTENT_MM {
        return Ok(ExtrusionResult {
            body_ids: Vec::new(),
            bored_holes: 0,
            pending_reason: Some(format!(
                "outline '{body_name}' has non-positive thickness/height ({thickness_mm} mm)"
            )),
        });
    }

    let mut loops = match build_validated_loops(vertices, scale) {
        Ok(loops) => loops,
        Err(reason) => {
            return Ok(ExtrusionResult {
                body_ids: Vec::new(),
                bored_holes: 0,
                pending_reason: Some(format!("outline '{body_name}': {reason}")),
            });
        }
    };

    if let Err(reason) = validate_loop_disjointness(&loops) {
        return Ok(ExtrusionResult {
            body_ids: Vec::new(),
            bored_holes: 0,
            pending_reason: Some(format!("outline '{body_name}': {reason}")),
        });
    }

    let mut islands = build_islands(&mut loops);
    if islands.is_empty() {
        return Ok(ExtrusionResult {
            body_ids: Vec::new(),
            bored_holes: 0,
            pending_reason: Some(format!(
                "outline '{body_name}' has no closed outer boundary loop"
            )),
        });
    }

    let mut bored_holes = 0usize;
    let mut skipped_holes = 0usize;
    for hole in drilled_holes {
        let cx = hole.x * scale;
        let cy = hole.y * scale;
        let r = (hole.diameter * 0.5) * scale;
        if !cx.is_finite() || !cy.is_finite() || !r.is_finite() || r <= MIN_GEOMETRY_EXTENT_MM {
            checked_inc(&mut skipped_holes, "IDF skipped hole count")?;
            continue;
        }
        if attach_drilled_hole(&mut islands, [cx, cy], r) {
            checked_inc(&mut bored_holes, "IDF bored hole count")?;
        } else {
            checked_inc(&mut skipped_holes, "IDF skipped hole count")?;
        }
    }

    let mut body_ids = Vec::with_capacity(islands.len());
    for (island_idx, island) in islands.iter().enumerate() {
        let needed_faces = estimate_face_count(island)?;
        let projected = (*emitted_faces)
            .checked_add(needed_faces)
            .ok_or_else(|| CodecError::Malformed("IDF B-rep face counter overflow".to_owned()))?;
        if projected > MAX_BREP_FACES {
            return Ok(ExtrusionResult {
                body_ids,
                bored_holes,
                pending_reason: Some(format!(
                    "outline '{body_name}' exceeded B-rep face cap ({MAX_BREP_FACES})"
                )),
            });
        }
        let island_prefix = if islands.len() == 1 {
            id_prefix.to_owned()
        } else {
            format!("{id_prefix}-i{island_idx}")
        };
        let island_name = if islands.len() == 1 {
            body_name.to_owned()
        } else {
            format!("{body_name}_{island_idx}")
        };
        let body_id =
            emit_island_solid(ctx, ir, &island_prefix, &island_name, island, thickness_mm)?;
        *emitted_faces = projected;
        body_ids.push(body_id);
    }

    let pending_reason = if skipped_holes > 0 {
        Some(format!(
            "{skipped_holes} drilled hole(s) could not be bored cleanly into '{body_name}'"
        ))
    } else {
        None
    };

    Ok(ExtrusionResult {
        body_ids,
        bored_holes,
        pending_reason,
    })
}

fn estimate_face_count(island: &Island2D) -> Result<usize, CodecError> {
    let mut faces = 2usize;
    faces = faces
        .checked_add(island.outer.segs.len())
        .ok_or_else(|| CodecError::Malformed("IDF face count overflow".to_owned()))?;
    for hole in &island.holes {
        faces = faces
            .checked_add(hole.segs.len())
            .ok_or_else(|| CodecError::Malformed("IDF face count overflow".to_owned()))?;
    }
    Ok(faces)
}

struct BrepBuilder<'a, 'ctx> {
    prefix: String,
    next_face: usize,
    next_loop: usize,
    points: Vec<Point>,
    vertices: Vec<Vertex>,
    curves: Vec<Curve>,
    edges: Vec<Edge>,
    surfaces: Vec<Surface>,
    faces: Vec<Face>,
    loops: Vec<Loop>,
    coedges: Vec<Coedge>,
    pcurves: Vec<Pcurve>,
    radial_pairs: Vec<(usize, usize)>,
    ctx: &'a DecodeContext<'ctx>,
}

impl<'a, 'ctx> BrepBuilder<'a, 'ctx> {
    fn new(ctx: &'a DecodeContext<'ctx>, prefix: &str) -> Self {
        Self {
            prefix: prefix.to_owned(),
            next_face: 0,
            next_loop: 0,
            points: Vec::new(),
            vertices: Vec::new(),
            curves: Vec::new(),
            edges: Vec::new(),
            surfaces: Vec::new(),
            faces: Vec::new(),
            loops: Vec::new(),
            coedges: Vec::new(),
            pcurves: Vec::new(),
            radial_pairs: Vec::new(),
            ctx,
        }
    }

    fn mint_next_face(&mut self) -> Result<FaceId, CodecError> {
        let idx = self.next_face;
        checked_inc(&mut self.next_face, "IDF B-rep face index")?;
        self.ctx.charge_entities(1, "idf brep face")?;
        mint_face_id(&format!("{}-f{idx}", self.prefix))
    }

    fn mint_next_loop(&mut self) -> Result<LoopId, CodecError> {
        let idx = self.next_loop;
        checked_inc(&mut self.next_loop, "IDF B-rep loop index")?;
        mint_loop_id(&format!("{}-l{idx}", self.prefix))
    }

    fn add_vertex(&mut self, pos: [f64; 3]) -> Result<VertexId, CodecError> {
        let idx = self.points.len();
        let pid = mint_point_id(&format!("{}-p{idx}", self.prefix))?;
        let vid = mint_vertex_id(&format!("{}-v{idx}", self.prefix))?;
        let pt = FinitePoint3::new(Point3::new(pos[0], pos[1], pos[2]))
            .ok_or_else(|| CodecError::Malformed("non-finite B-rep vertex position".to_owned()))?;
        self.points.push(Point::new(pid.clone(), pt, None));
        self.vertices.push(Vertex::new(vid.clone(), pid));
        self.ctx.charge_entities(1, "idf brep vertex")?;
        Ok(vid)
    }

    fn add_line_edge(
        &mut self,
        p0: [f64; 3],
        p1: [f64; 3],
        v0: &VertexId,
        v1: &VertexId,
    ) -> Result<EdgeId, CodecError> {
        let dx = p1[0] - p0[0];
        let dy = p1[1] - p0[1];
        let dz = p1[2] - p0[2];
        let len = (dx * dx + dy * dy + dz * dz).sqrt();
        if !len.is_finite() || len <= MIN_GEOMETRY_EXTENT_MM {
            return Err(CodecError::Malformed(
                "zero-length B-rep line edge".to_owned(),
            ));
        }
        let line = LineCurve::try_new(
            Point3::new(p0[0], p0[1], p0[2]),
            Vector3::new(dx / len, dy / len, dz / len),
        )
        .map_err(|e| CodecError::Malformed(format!("invalid B-rep LineCurve: {e}")))?;
        let cidx = self.curves.len();
        let cid = mint_curve_id(&format!("{}-crv{cidx}", self.prefix))?;
        self.curves.push(Curve::new(
            cid.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Line(line)),
        ));
        let eidx = self.edges.len();
        let eid = mint_edge_id(&format!("{}-e{eidx}", self.prefix))?;
        let carrier = EdgeCarrier::new(Some(cid), Some([0.0, len]))
            .map_err(|e| CodecError::Malformed(format!("invalid B-rep line edge range: {e}")))?;
        self.edges.push(Edge {
            ends: Some(EdgeEnds::new(v0.clone(), v1.clone())),
            ..Edge::new(eid.clone(), carrier)
        });
        Ok(eid)
    }

    fn add_circle_edge(
        &mut self,
        center: [f64; 3],
        ref_dir: [f64; 2],
        radius: f64,
        sweep: f64,
        v_start: &VertexId,
        v_end: &VertexId,
    ) -> Result<EdgeId, CodecError> {
        let circle = CircleCurve::try_new(
            Point3::new(center[0], center[1], center[2]),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(ref_dir[0], ref_dir[1], 0.0),
            radius,
        )
        .map_err(|e| CodecError::Malformed(format!("invalid B-rep CircleCurve: {e}")))?;
        let cidx = self.curves.len();
        let cid = mint_curve_id(&format!("{}-crv{cidx}", self.prefix))?;
        self.curves.push(Curve::new(
            cid.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)),
        ));
        let eidx = self.edges.len();
        let eid = mint_edge_id(&format!("{}-e{eidx}", self.prefix))?;
        let carrier = EdgeCarrier::new(Some(cid), Some([0.0, sweep]))
            .map_err(|e| CodecError::Malformed(format!("invalid B-rep circle edge range: {e}")))?;
        self.edges.push(Edge {
            ends: Some(EdgeEnds::new(v_start.clone(), v_end.clone())),
            ..Edge::new(eid.clone(), carrier)
        });
        Ok(eid)
    }

    fn add_plane_surface(
        &mut self,
        origin: [f64; 3],
        normal: [f64; 3],
        u_axis: [f64; 3],
    ) -> Result<SurfaceId, CodecError> {
        let plane = PlaneSurface::try_new(
            Point3::new(origin[0], origin[1], origin[2]),
            Vector3::new(normal[0], normal[1], normal[2]),
            Vector3::new(u_axis[0], u_axis[1], u_axis[2]),
        )
        .map_err(|e| CodecError::Malformed(format!("invalid B-rep PlaneSurface: {e}")))?;
        let sid = mint_surface_id(&format!("{}-s{}", self.prefix, self.surfaces.len()))?;
        self.surfaces.push(Surface::new(
            sid.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)),
        ));
        Ok(sid)
    }

    fn add_cylinder_surface(
        &mut self,
        center: [f64; 3],
        ref_dir: [f64; 2],
        radius: f64,
    ) -> Result<SurfaceId, CodecError> {
        let cyl = CylinderSurface::try_new(
            Point3::new(center[0], center[1], center[2]),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(ref_dir[0], ref_dir[1], 0.0),
            radius,
        )
        .map_err(|e| CodecError::Malformed(format!("invalid B-rep CylinderSurface: {e}")))?;
        let sid = mint_surface_id(&format!("{}-s{}", self.prefix, self.surfaces.len()))?;
        self.surfaces.push(Surface::new(
            sid.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cyl)),
        ));
        Ok(sid)
    }

    fn add_line_pcurve_use(
        &mut self,
        support: &SurfaceId,
        origin: [f64; 2],
        direction: [f64; 2],
        interval: [f64; 2],
        against: bool,
    ) -> Result<PcurveUse, CodecError> {
        let line = LinePcurve::try_new(
            Point2::new(origin[0], origin[1]),
            Point2::new(direction[0], direction[1]),
        )
        .map_err(|e| CodecError::Malformed(format!("invalid B-rep LinePcurve: {e}")))?;
        let pcid = mint_pcurve_id(&format!("{}-pc{}", self.prefix, self.pcurves.len()))?;
        let mut form = PcurveGeneralForm::default();
        form.support_surface = Some(support.clone());
        self.pcurves.push(Pcurve {
            id: pcid.clone(),
            geometry: PcurveGeometry::Line(line),
            metadata: PcurveMetadata::General { form },
        });
        PcurveUse::over(pcid, interval, against)
            .map_err(|e| CodecError::Malformed(format!("invalid B-rep LinePcurve range: {e}")))
    }

    fn add_circle_pcurve_use(
        &mut self,
        support: &SurfaceId,
        center: [f64; 2],
        ref_dir: [f64; 2],
        radius: f64,
        interval: [f64; 2],
        against: bool,
    ) -> Result<PcurveUse, CodecError> {
        let x_axis = ref_dir;
        let y_axis = [-ref_dir[1], ref_dir[0]];
        let circle = CirclePcurve::try_new(
            Point2::new(center[0], center[1]),
            Point2::new(x_axis[0], x_axis[1]),
            Point2::new(y_axis[0], y_axis[1]),
            radius,
        )
        .map_err(|e| CodecError::Malformed(format!("invalid B-rep CirclePcurve: {e}")))?;
        let pcid = mint_pcurve_id(&format!("{}-pc{}", self.prefix, self.pcurves.len()))?;
        let mut form = PcurveGeneralForm::default();
        form.support_surface = Some(support.clone());
        self.pcurves.push(Pcurve {
            id: pcid.clone(),
            geometry: PcurveGeometry::Circle(circle),
            metadata: PcurveMetadata::General { form },
        });
        PcurveUse::over(pcid, interval, against)
            .map_err(|e| CodecError::Malformed(format!("invalid B-rep CirclePcurve range: {e}")))
    }

    fn push_coedge(
        &mut self,
        owner_loop: &LoopId,
        edge: &EdgeId,
        sense: Sense,
        pcurve_use: PcurveUse,
    ) -> Result<usize, CodecError> {
        let idx = self.coedges.len();
        let cid = mint_coedge_id(&format!("{}-c{idx}", self.prefix))?;
        self.coedges.push(Coedge {
            pcurves: vec![pcurve_use],
            ..Coedge::new(cid.clone(), owner_loop.clone(), edge.clone(), cid, sense)
        });
        Ok(idx)
    }

    fn pair_radial(&mut self, a: usize, b: usize) {
        self.radial_pairs.push((a, b));
    }

    fn alloc_face_and_loop(&mut self) -> Result<(FaceId, LoopId), CodecError> {
        let fid = self.mint_next_face()?;
        let lid = self.mint_next_loop()?;
        Ok((fid, lid))
    }

    fn commit_face_with_loops(
        &mut self,
        fid: FaceId,
        shell_id: &ShellId,
        surface_id: &SurfaceId,
        sense: Sense,
        outer: LoopId,
        inner: Vec<LoopId>,
    ) {
        self.faces.push(Face::new(
            fid,
            shell_id.clone(),
            surface_id.clone(),
            sense,
            FaceLoops::classified(outer, inner),
        ));
    }

    fn commit_loop(
        &mut self,
        lid: LoopId,
        fid: &FaceId,
        coedge_indices: &[usize],
    ) -> Result<(), CodecError> {
        let ids: Vec<CoedgeId> = coedge_indices
            .iter()
            .map(|&idx| self.coedges[idx].id.clone())
            .collect();
        let ring = LoopRing::new(ids, Vec::new())
            .map_err(|e| CodecError::Malformed(format!("invalid B-rep loop ring: {e}")))?;
        self.loops.push(Loop {
            id: lid,
            face: fid.clone(),
            boundary: LoopBoundary::Ring(ring),
        });
        Ok(())
    }

    fn finish(
        mut self,
        ir: &mut CadIr,
        body_id: BodyId,
        region_id: RegionId,
        shell_id: ShellId,
        body_name: &str,
    ) {
        for (a, b) in self.radial_pairs {
            let id_a = self.coedges[a].id.clone();
            let id_b = self.coedges[b].id.clone();
            self.coedges[a].radial_next = id_b;
            self.coedges[b].radial_next = id_a;
        }
        let mut body = Body::new(body_id.clone(), BodyKind::Solid);
        body.name = Some(body_name.to_owned());
        ir.geometry.bodies.push(body);
        ir.geometry.regions.push(Region::new(
            region_id.clone(),
            body_id,
            vec![shell_id.clone()],
        ));
        ir.geometry.shells.push(Shell::new(shell_id, region_id));
        ir.geometry.faces.extend(self.faces);
        ir.geometry.loops.extend(self.loops);
        ir.geometry.coedges.extend(self.coedges);
        ir.geometry.edges.extend(self.edges);
        ir.geometry.vertices.extend(self.vertices);
        ir.geometry.points.extend(self.points);
        ir.geometry.surfaces.extend(self.surfaces);
        ir.geometry.curves.extend(self.curves);
        ir.geometry.pcurves.extend(self.pcurves);
    }
}

struct LoopCapTargets<'a> {
    shell_id: &'a ShellId,
    bot_fid: &'a FaceId,
    top_fid: &'a FaceId,
    bot_surf: &'a SurfaceId,
    top_surf: &'a SurfaceId,
    thickness_mm: f64,
}

fn emit_island_solid(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    prefix: &str,
    body_name: &str,
    island: &Island2D,
    thickness_mm: f64,
) -> Result<BodyId, CodecError> {
    let body_id = mint_body_id(prefix)?;
    let region_id = mint_region_id(prefix)?;
    let shell_id = mint_shell_id(prefix)?;

    let mut b = BrepBuilder::new(ctx, prefix);

    // Bottom plane at z = 0 (u = x, v = y, normal = +Z, face sense = Reversed -> outward -Z).
    let bot_surf = b.add_plane_surface([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])?;
    // Top plane at z = thickness_mm (u = x, v = y, normal = +Z, face sense = Forward -> outward +Z).
    let top_surf =
        b.add_plane_surface([0.0, 0.0, thickness_mm], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])?;

    let bot_fid = b.mint_next_face()?;
    let top_fid = b.mint_next_face()?;
    let caps = LoopCapTargets {
        shell_id: &shell_id,
        bot_fid: &bot_fid,
        top_fid: &top_fid,
        bot_surf: &bot_surf,
        top_surf: &top_surf,
        thickness_mm,
    };

    let (bot_outer_lid, top_outer_lid) = emit_extruded_loop(&mut b, &caps, &island.outer, true)?;

    let mut bot_inner_lids = Vec::with_capacity(island.holes.len());
    let mut top_inner_lids = Vec::with_capacity(island.holes.len());
    for hole in &island.holes {
        let (blid, tlid) = emit_extruded_loop(&mut b, &caps, hole, false)?;
        bot_inner_lids.push(blid);
        top_inner_lids.push(tlid);
    }

    b.commit_face_with_loops(
        bot_fid,
        &shell_id,
        &bot_surf,
        Sense::Reversed,
        bot_outer_lid,
        bot_inner_lids,
    );
    b.commit_face_with_loops(
        top_fid,
        &shell_id,
        &top_surf,
        Sense::Forward,
        top_outer_lid,
        top_inner_lids,
    );

    b.finish(ir, body_id.clone(), region_id, shell_id, body_name);
    Ok(body_id)
}

fn emit_extruded_loop(
    b: &mut BrepBuilder<'_, '_>,
    caps: &LoopCapTargets<'_>,
    lp: &Loop2D,
    is_outer: bool,
) -> Result<(LoopId, LoopId), CodecError> {
    let shell_id = caps.shell_id;
    let bot_fid = caps.bot_fid;
    let top_fid = caps.top_fid;
    let bot_surf = caps.bot_surf;
    let top_surf = caps.top_surf;
    let thickness_mm = caps.thickness_mm;

    let bot_lid = b.mint_next_loop()?;
    let top_lid = b.mint_next_loop()?;

    // Full-circle single-segment loop (3 edges: bottom circle, top circle, seam).
    if let Some((center, radius, _)) = lp.is_full_circle() {
        let seam_x = center[0] + radius;
        let seam_y = center[1];
        let v_bot = b.add_vertex([seam_x, seam_y, 0.0])?;
        let v_top = b.add_vertex([seam_x, seam_y, thickness_mm])?;
        let e_bot = b.add_circle_edge(
            [center[0], center[1], 0.0],
            [1.0, 0.0],
            radius,
            TAU,
            &v_bot,
            &v_bot,
        )?;
        let e_top = b.add_circle_edge(
            [center[0], center[1], thickness_mm],
            [1.0, 0.0],
            radius,
            TAU,
            &v_top,
            &v_top,
        )?;
        let e_seam = b.add_line_edge(
            [seam_x, seam_y, 0.0],
            [seam_x, seam_y, thickness_mm],
            &v_bot,
            &v_top,
        )?;
        let cyl_surf = b.add_cylinder_surface([center[0], center[1], 0.0], [1.0, 0.0], radius)?;
        let side_sense = if is_outer {
            Sense::Forward
        } else {
            Sense::Reversed
        };
        let (cyl_fid, cyl_lid) = b.alloc_face_and_loop()?;

        let (top_sense, top_against, bot_sense, bot_against) = if is_outer {
            (Sense::Forward, false, Sense::Reversed, true)
        } else {
            (Sense::Reversed, true, Sense::Forward, false)
        };
        let top_pc = b.add_circle_pcurve_use(
            top_surf,
            center,
            [1.0, 0.0],
            radius,
            [0.0, TAU],
            top_against,
        )?;
        let bot_pc = b.add_circle_pcurve_use(
            bot_surf,
            center,
            [1.0, 0.0],
            radius,
            [0.0, TAU],
            bot_against,
        )?;
        let top_ce = b.push_coedge(&top_lid, &e_top, top_sense, top_pc)?;
        let bot_ce = b.push_coedge(&bot_lid, &e_bot, bot_sense, bot_pc)?;

        let (c_bot, c_seam_up, c_top, c_seam_down) = if is_outer {
            let p_bot =
                b.add_line_pcurve_use(&cyl_surf, [0.0, 0.0], [1.0, 0.0], [0.0, TAU], false)?;
            let p_su = b.add_line_pcurve_use(
                &cyl_surf,
                [TAU, 0.0],
                [0.0, 1.0],
                [0.0, thickness_mm],
                false,
            )?;
            let p_top = b.add_line_pcurve_use(
                &cyl_surf,
                [0.0, thickness_mm],
                [1.0, 0.0],
                [0.0, TAU],
                true,
            )?;
            let p_sd = b.add_line_pcurve_use(
                &cyl_surf,
                [0.0, 0.0],
                [0.0, 1.0],
                [0.0, thickness_mm],
                true,
            )?;
            (
                b.push_coedge(&cyl_lid, &e_bot, Sense::Forward, p_bot)?,
                b.push_coedge(&cyl_lid, &e_seam, Sense::Forward, p_su)?,
                b.push_coedge(&cyl_lid, &e_top, Sense::Reversed, p_top)?,
                b.push_coedge(&cyl_lid, &e_seam, Sense::Reversed, p_sd)?,
            )
        } else {
            let p_bot =
                b.add_line_pcurve_use(&cyl_surf, [0.0, 0.0], [1.0, 0.0], [0.0, TAU], true)?;
            let p_su = b.add_line_pcurve_use(
                &cyl_surf,
                [0.0, 0.0],
                [0.0, 1.0],
                [0.0, thickness_mm],
                false,
            )?;
            let p_top = b.add_line_pcurve_use(
                &cyl_surf,
                [0.0, thickness_mm],
                [1.0, 0.0],
                [0.0, TAU],
                false,
            )?;
            let p_sd = b.add_line_pcurve_use(
                &cyl_surf,
                [TAU, 0.0],
                [0.0, 1.0],
                [0.0, thickness_mm],
                true,
            )?;
            (
                b.push_coedge(&cyl_lid, &e_bot, Sense::Reversed, p_bot)?,
                b.push_coedge(&cyl_lid, &e_seam, Sense::Forward, p_su)?,
                b.push_coedge(&cyl_lid, &e_top, Sense::Forward, p_top)?,
                b.push_coedge(&cyl_lid, &e_seam, Sense::Reversed, p_sd)?,
            )
        };

        b.pair_radial(bot_ce, c_bot);
        b.pair_radial(top_ce, c_top);
        b.pair_radial(c_seam_up, c_seam_down);

        b.commit_loop(bot_lid.clone(), bot_fid, &[bot_ce])?;
        b.commit_loop(top_lid.clone(), top_fid, &[top_ce])?;
        b.commit_loop(
            cyl_lid.clone(),
            &cyl_fid,
            &[c_bot, c_seam_up, c_top, c_seam_down],
        )?;
        b.commit_face_with_loops(
            cyl_fid,
            shell_id,
            &cyl_surf,
            side_sense,
            cyl_lid,
            Vec::new(),
        );
        return Ok((bot_lid, top_lid));
    }

    // Multi-segment loop of lines and/or circular arcs.
    let n = lp.segs.len();
    let mut v_bot = Vec::with_capacity(n);
    let mut v_top = Vec::with_capacity(n);
    let mut e_vert = Vec::with_capacity(n);
    for seg in &lp.segs {
        let vb = b.add_vertex([seg.p0[0], seg.p0[1], 0.0])?;
        let vt = b.add_vertex([seg.p0[0], seg.p0[1], thickness_mm])?;
        let ev = b.add_line_edge(
            [seg.p0[0], seg.p0[1], 0.0],
            [seg.p0[0], seg.p0[1], thickness_mm],
            &vb,
            &vt,
        )?;
        v_bot.push(vb);
        v_top.push(vt);
        e_vert.push(ev);
    }

    let mut top_coedges = Vec::with_capacity(n);
    let mut bot_coedges_fwd = Vec::with_capacity(n);
    let mut side_left_coedges = Vec::with_capacity(n);
    let mut side_right_coedges = Vec::with_capacity(n);

    for (i, &seg) in lp.segs.iter().enumerate() {
        let next = match i.checked_add(1) {
            Some(v) if v < n => v,
            _ => 0,
        };
        match seg.kind {
            SegKind::Line => {
                let dx = seg.p1[0] - seg.p0[0];
                let dy = seg.p1[1] - seg.p0[1];
                let len = dx.portable_hypot(dy);
                let tx = dx / len;
                let ty = dy / len;
                let e_bot = b.add_line_edge(
                    [seg.p0[0], seg.p0[1], 0.0],
                    [seg.p1[0], seg.p1[1], 0.0],
                    &v_bot[i],
                    &v_bot[next],
                )?;
                let e_top = b.add_line_edge(
                    [seg.p0[0], seg.p0[1], thickness_mm],
                    [seg.p1[0], seg.p1[1], thickness_mm],
                    &v_top[i],
                    &v_top[next],
                )?;
                // Side plane: u_axis = tangent, normal = outward = (ty, -tx, 0), v_axis = +Z.
                let side_surf = b.add_plane_surface(
                    [seg.p0[0], seg.p0[1], 0.0],
                    [ty, -tx, 0.0],
                    [tx, ty, 0.0],
                )?;
                let (side_fid, side_lid) = b.alloc_face_and_loop()?;

                let top_pc =
                    b.add_line_pcurve_use(top_surf, seg.p0, [dx, dy], [0.0, 1.0], false)?;
                let bot_pc = b.add_line_pcurve_use(bot_surf, seg.p0, [dx, dy], [0.0, 1.0], true)?;
                let top_ce = b.push_coedge(&top_lid, &e_top, Sense::Forward, top_pc)?;
                let bot_ce = b.push_coedge(&bot_lid, &e_bot, Sense::Reversed, bot_pc)?;

                let p_sb =
                    b.add_line_pcurve_use(&side_surf, [0.0, 0.0], [1.0, 0.0], [0.0, len], false)?;
                let p_sr = b.add_line_pcurve_use(
                    &side_surf,
                    [len, 0.0],
                    [0.0, 1.0],
                    [0.0, thickness_mm],
                    false,
                )?;
                let p_st = b.add_line_pcurve_use(
                    &side_surf,
                    [0.0, thickness_mm],
                    [1.0, 0.0],
                    [0.0, len],
                    true,
                )?;
                let p_sl = b.add_line_pcurve_use(
                    &side_surf,
                    [0.0, 0.0],
                    [0.0, 1.0],
                    [0.0, thickness_mm],
                    true,
                )?;
                let c_sb = b.push_coedge(&side_lid, &e_bot, Sense::Forward, p_sb)?;
                let c_sr = b.push_coedge(&side_lid, &e_vert[next], Sense::Forward, p_sr)?;
                let c_st = b.push_coedge(&side_lid, &e_top, Sense::Reversed, p_st)?;
                let c_sl = b.push_coedge(&side_lid, &e_vert[i], Sense::Reversed, p_sl)?;

                b.pair_radial(bot_ce, c_sb);
                b.pair_radial(top_ce, c_st);
                b.commit_loop(side_lid.clone(), &side_fid, &[c_sb, c_sr, c_st, c_sl])?;
                b.commit_face_with_loops(
                    side_fid,
                    shell_id,
                    &side_surf,
                    Sense::Forward,
                    side_lid,
                    Vec::new(),
                );

                top_coedges.push(top_ce);
                bot_coedges_fwd.push(bot_ce);
                side_left_coedges.push(c_sl);
                side_right_coedges.push(c_sr);
            }
            SegKind::Arc {
                center,
                radius,
                start_angle,
                sweep,
            } => {
                let abs_sweep = sweep.abs();
                let a_min = if sweep > 0.0 {
                    start_angle
                } else {
                    start_angle + sweep
                };
                let (sin_a, cos_a) = a_min.portable_sin_cos();
                let ref_dir = [cos_a, sin_a];
                let (v_b_start, v_b_end, v_t_start, v_t_end) = if sweep > 0.0 {
                    (&v_bot[i], &v_bot[next], &v_top[i], &v_top[next])
                } else {
                    (&v_bot[next], &v_bot[i], &v_top[next], &v_top[i])
                };
                let e_bot = b.add_circle_edge(
                    [center[0], center[1], 0.0],
                    ref_dir,
                    radius,
                    abs_sweep,
                    v_b_start,
                    v_b_end,
                )?;
                let e_top = b.add_circle_edge(
                    [center[0], center[1], thickness_mm],
                    ref_dir,
                    radius,
                    abs_sweep,
                    v_t_start,
                    v_t_end,
                )?;
                let cyl_surf =
                    b.add_cylinder_surface([center[0], center[1], 0.0], ref_dir, radius)?;
                let side_sense = if sweep > 0.0 {
                    Sense::Forward
                } else {
                    Sense::Reversed
                };
                let (side_fid, side_lid) = b.alloc_face_and_loop()?;

                let (top_sense, top_against, bot_sense, bot_against) = if sweep > 0.0 {
                    (Sense::Forward, false, Sense::Reversed, true)
                } else {
                    (Sense::Reversed, true, Sense::Forward, false)
                };
                let top_pc = b.add_circle_pcurve_use(
                    top_surf,
                    center,
                    ref_dir,
                    radius,
                    [0.0, abs_sweep],
                    top_against,
                )?;
                let bot_pc = b.add_circle_pcurve_use(
                    bot_surf,
                    center,
                    ref_dir,
                    radius,
                    [0.0, abs_sweep],
                    bot_against,
                )?;
                let top_ce = b.push_coedge(&top_lid, &e_top, top_sense, top_pc)?;
                let bot_ce = b.push_coedge(&bot_lid, &e_bot, bot_sense, bot_pc)?;

                let (c_sb, c_sr, c_st, c_sl) = if sweep > 0.0 {
                    let p_sb = b.add_line_pcurve_use(
                        &cyl_surf,
                        [0.0, 0.0],
                        [1.0, 0.0],
                        [0.0, abs_sweep],
                        false,
                    )?;
                    let p_sr = b.add_line_pcurve_use(
                        &cyl_surf,
                        [abs_sweep, 0.0],
                        [0.0, 1.0],
                        [0.0, thickness_mm],
                        false,
                    )?;
                    let p_st = b.add_line_pcurve_use(
                        &cyl_surf,
                        [0.0, thickness_mm],
                        [1.0, 0.0],
                        [0.0, abs_sweep],
                        true,
                    )?;
                    let p_sl = b.add_line_pcurve_use(
                        &cyl_surf,
                        [0.0, 0.0],
                        [0.0, 1.0],
                        [0.0, thickness_mm],
                        true,
                    )?;
                    (
                        b.push_coedge(&side_lid, &e_bot, Sense::Forward, p_sb)?,
                        b.push_coedge(&side_lid, &e_vert[next], Sense::Forward, p_sr)?,
                        b.push_coedge(&side_lid, &e_top, Sense::Reversed, p_st)?,
                        b.push_coedge(&side_lid, &e_vert[i], Sense::Reversed, p_sl)?,
                    )
                } else {
                    let p_sb = b.add_line_pcurve_use(
                        &cyl_surf,
                        [0.0, 0.0],
                        [1.0, 0.0],
                        [0.0, abs_sweep],
                        true,
                    )?;
                    let p_sr = b.add_line_pcurve_use(
                        &cyl_surf,
                        [0.0, 0.0],
                        [0.0, 1.0],
                        [0.0, thickness_mm],
                        false,
                    )?;
                    let p_st = b.add_line_pcurve_use(
                        &cyl_surf,
                        [0.0, thickness_mm],
                        [1.0, 0.0],
                        [0.0, abs_sweep],
                        false,
                    )?;
                    let p_sl = b.add_line_pcurve_use(
                        &cyl_surf,
                        [abs_sweep, 0.0],
                        [0.0, 1.0],
                        [0.0, thickness_mm],
                        true,
                    )?;
                    (
                        b.push_coedge(&side_lid, &e_bot, Sense::Reversed, p_sb)?,
                        b.push_coedge(&side_lid, &e_vert[next], Sense::Forward, p_sr)?,
                        b.push_coedge(&side_lid, &e_top, Sense::Forward, p_st)?,
                        b.push_coedge(&side_lid, &e_vert[i], Sense::Reversed, p_sl)?,
                    )
                };

                b.pair_radial(bot_ce, c_sb);
                b.pair_radial(top_ce, c_st);
                b.commit_loop(side_lid.clone(), &side_fid, &[c_sb, c_sr, c_st, c_sl])?;
                b.commit_face_with_loops(
                    side_fid,
                    shell_id,
                    &cyl_surf,
                    side_sense,
                    side_lid,
                    Vec::new(),
                );

                top_coedges.push(top_ce);
                bot_coedges_fwd.push(bot_ce);
                side_left_coedges.push(c_sl);
                side_right_coedges.push(c_sr);
            }
            SegKind::FullCircle { .. } => {
                return Err(CodecError::Malformed(
                    "unexpected FullCircle inside multi-segment IDF loop".to_owned(),
                ));
            }
        }
    }

    // Wire vertical radial pairs: side[i].right <-> side[(i + 1) % n].left.
    for (i, &right_ce) in side_right_coedges.iter().enumerate() {
        let next = match i.checked_add(1) {
            Some(v) if v < n => v,
            _ => 0,
        };
        b.pair_radial(right_ce, side_left_coedges[next]);
    }

    // Bottom face loop traverses edges in reverse order of top face.
    bot_coedges_fwd.reverse();
    b.commit_loop(bot_lid.clone(), bot_fid, &bot_coedges_fwd)?;
    b.commit_loop(top_lid.clone(), top_fid, &top_coedges)?;
    Ok((bot_lid, top_lid))
}

fn checked_inc(counter: &mut usize, context: &'static str) -> Result<(), CodecError> {
    let next = (*counter)
        .checked_add(1)
        .ok_or_else(|| CodecError::Malformed(format!("{context} overflow")))?;
    *counter = next;
    Ok(())
}

fn mint_body_id(key: &str) -> Result<BodyId, CodecError> {
    BodyId::mint(format!("idf:model:body#{key}"))
        .map_err(|err| CodecError::Malformed(format!("invalid body id: {err}")))
}

fn mint_region_id(key: &str) -> Result<RegionId, CodecError> {
    RegionId::mint(format!("idf:model:region#{key}"))
        .map_err(|err| CodecError::Malformed(format!("invalid region id: {err}")))
}

fn mint_shell_id(key: &str) -> Result<ShellId, CodecError> {
    ShellId::mint(format!("idf:model:shell#{key}"))
        .map_err(|err| CodecError::Malformed(format!("invalid shell id: {err}")))
}

fn mint_face_id(key: &str) -> Result<FaceId, CodecError> {
    FaceId::mint(format!("idf:model:face#{key}"))
        .map_err(|err| CodecError::Malformed(format!("invalid face id: {err}")))
}

fn mint_loop_id(key: &str) -> Result<LoopId, CodecError> {
    LoopId::mint(format!("idf:model:loop#{key}"))
        .map_err(|err| CodecError::Malformed(format!("invalid loop id: {err}")))
}

fn mint_coedge_id(key: &str) -> Result<CoedgeId, CodecError> {
    CoedgeId::mint(format!("idf:model:coedge#{key}"))
        .map_err(|err| CodecError::Malformed(format!("invalid coedge id: {err}")))
}

fn mint_edge_id(key: &str) -> Result<EdgeId, CodecError> {
    EdgeId::mint(format!("idf:model:edge#{key}"))
        .map_err(|err| CodecError::Malformed(format!("invalid edge id: {err}")))
}

fn mint_vertex_id(key: &str) -> Result<VertexId, CodecError> {
    VertexId::mint(format!("idf:model:vertex#{key}"))
        .map_err(|err| CodecError::Malformed(format!("invalid vertex id: {err}")))
}

fn mint_point_id(key: &str) -> Result<PointId, CodecError> {
    PointId::mint(format!("idf:model:point#{key}"))
        .map_err(|err| CodecError::Malformed(format!("invalid point id: {err}")))
}

fn mint_surface_id(key: &str) -> Result<SurfaceId, CodecError> {
    SurfaceId::mint(format!("idf:model:surface#{key}"))
        .map_err(|err| CodecError::Malformed(format!("invalid surface id: {err}")))
}

fn mint_curve_id(key: &str) -> Result<CurveId, CodecError> {
    CurveId::mint(format!("idf:model:curve#{key}"))
        .map_err(|err| CodecError::Malformed(format!("invalid curve id: {err}")))
}

fn mint_pcurve_id(key: &str) -> Result<PcurveId, CodecError> {
    PcurveId::mint(format!("idf:model:pcurve#{key}"))
        .map_err(|err| CodecError::Malformed(format!("invalid pcurve id: {err}")))
}
