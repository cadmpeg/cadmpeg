// SPDX-License-Identifier: Apache-2.0
//! Lowering decoded ISO 14739-1 `FileStructureGeometry` (`306`) exact B-rep
//! bodies into neutral `cadmpeg-ir` topology and geometry arenas.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::design::units::{UnitSymbol, UnitSystem};
use cadmpeg_ir::geometry::analytic::{
    CircleCurve, ConeSurface, CylinderSurface, EllipseCurve, LineCurve, PlaneSurface,
    SphereSurface, TorusSurface,
};
use cadmpeg_ir::geometry::nurbs::{
    linear_knots, NurbsCurve, NurbsPoleGrid, NurbsPoles, NurbsSurface, NurbsSurfaceAxis,
};
use cadmpeg_ir::geometry::pcurve::{
    CirclePcurve, LinePcurve, Pcurve, PcurveGeneralForm, PcurveGeometry, PcurveMetadata,
    PcurveNurbs,
};
use cadmpeg_ir::geometry::sampled::{PolylineCurve, PolylineSamples};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    AppearanceBindingId, AppearanceId, BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId,
    PointId, ProductDefinitionId, RegionId, ShellId, SurfaceId, VertexId,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::members::NonEmptyMembers;
use cadmpeg_ir::products::{ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::scalar::{FinitePoint3, OrthonormalFrame3, PositiveLength};
use cadmpeg_ir::topology::edge_balance::kind_of_closed_parts;
use cadmpeg_ir::topology::{
    radial_rings, Body, BodyKind, Coedge, Color, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops,
    Loop, LoopBoundary, LoopRing, PcurveUse, Point, Region, Sense, Shell, ShellMember, Vertex,
};
use cadmpeg_ir::{CadIr, ExternalDocument};

use crate::geometry::{
    PrcCoEdge, PrcConnex, PrcCurve2d, PrcCurve2dData, PrcCurve3d, PrcCurve3dData, PrcFace,
    PrcGeometrySection, PrcSurface, PrcSurfaceData, PrcTopoBody, PrcWireEdge,
};
use crate::globals::PrcTransform3d;

type CurveSpan = ([f64; 2], SolvedCurveGeometry);

/// Ownership and presentation metadata resolved from an `RI_BrepModel` (`232`)
/// representation item in `FileStructureTree`.
#[derive(Debug, Clone)]
pub(crate) struct BrepOwner {
    pub(crate) part_def_id: ProductDefinitionId,
    pub(crate) name: Option<String>,
    pub(crate) color: Option<Color>,
    pub(crate) visible: Option<bool>,
    pub(crate) appearance_id: Option<AppearanceId>,
}

/// Aggregate counters returned by lowering one `FileStructureGeometry` section.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct BrepLoweredCounts {
    pub(crate) bodies: usize,
    pub(crate) faces: usize,
    pub(crate) edges: usize,
    pub(crate) vertices: usize,
}

impl BrepLoweredCounts {
    pub(crate) fn add_assign(&mut self, other: Self) -> Result<(), CodecError> {
        self.bodies = checked_add(self.bodies, other.bodies)?;
        self.faces = checked_add(self.faces, other.faces)?;
        self.edges = checked_add(self.edges, other.edges)?;
        self.vertices = checked_add(self.vertices, other.vertices)?;
        Ok(())
    }
}

/// Borrowed inputs for lowering one `FileStructureGeometry` (`306`) section.
pub(crate) struct BrepLowerInput<'a> {
    pub(crate) stream_idx: usize,
    pub(crate) fs_idx: usize,
    pub(crate) mm_per_unit: f64,
    pub(crate) geometry: &'a PrcGeometrySection,
    pub(crate) owners: &'a [BrepOwner],
    pub(crate) fallback_part_id: Option<&'a ProductDefinitionId>,
}

/// Lowers all decoded exact bodies in `input.geometry` into `ir`.
pub(crate) fn lower_geometry_section(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    input: &BrepLowerInput<'_>,
) -> Result<BrepLoweredCounts, CodecError> {
    if !input.mm_per_unit.is_finite() || input.mm_per_unit <= 0.0 {
        return Err(CodecError::Malformed(format!(
            "invalid PRC unit scale {}",
            input.mm_per_unit
        )));
    }
    let mut counts = BrepLoweredCounts::default();
    let has_any_body = input.geometry.contexts.iter().any(|c| !c.bodies.is_empty());
    if !has_any_body {
        return Ok(counts);
    }

    let mut fallback_def_id = input.fallback_part_id.cloned();
    if fallback_def_id.is_none() && input.owners.is_empty() {
        let def_id = ProductDefinitionId::mint(format!(
            "prc:model:product#s{}-fs{}-geom-root",
            input.stream_idx, input.fs_idx
        ))
        .map_err(|e| CodecError::malformed(format_args!("prc geom product id: {e}")))?;
        ctx.charge_entities(1, "PRC geometry root product")?;
        let mut def = ProductDefinition::root(def_id.clone(), ExternalDocument::default());
        def.kind = Some(ProductDefinitionKind::Part);
        def.units = unit_system_for_mm(input.mm_per_unit);
        ir.model.product_definitions.push(def);
        fallback_def_id = Some(def_id);
    }

    let mut body_ordinal = 0_usize;
    for (ctx_idx, topo_ctx) in input.geometry.contexts.iter().enumerate() {
        let scale = input.mm_per_unit * topo_ctx.scale;
        if !scale.is_finite() || scale <= 0.0 {
            return Err(CodecError::Malformed(format!(
                "invalid PRC combined geometry scale {scale}"
            )));
        }
        let ctx_tol = topo_ctx.tolerance * scale;
        let dedup_tol = if ctx_tol.is_finite() && ctx_tol > 0.0 {
            ctx_tol.max(MIN_VERTEX_DEDUP_TOL_MM)
        } else {
            DEFAULT_VERTEX_DEDUP_TOL_MM
        };
        let default_tol = PositiveLength::new(ctx_tol);

        for (local_idx, body) in topo_ctx.bodies.iter().enumerate() {
            let owner = input.owners.get(body_ordinal);
            let owner_def_id = owner
                .map(|o| o.part_def_id.clone())
                .or_else(|| fallback_def_id.clone())
                .ok_or_else(|| {
                    CodecError::Malformed("PRC B-rep body has no owning ProductDefinition".into())
                })?;

            let prefix = format!(
                "s{}-fs{}-ctx{ctx_idx}-b{local_idx}",
                input.stream_idx, input.fs_idx
            );
            let body_ctx = LowerBodyCtx {
                ctx,
                prefix: &prefix,
                owner_def_id: &owner_def_id,
                owner,
                scale,
                dedup_tol,
                default_tol,
            };
            let body_counts = match body {
                PrcTopoBody::BrepData { connexes } => lower_brep_body(&body_ctx, ir, connexes)?,
                PrcTopoBody::SingleWireBody { wire_edges } => {
                    lower_wire_body(&body_ctx, ir, wire_edges)?
                }
            };
            counts.add_assign(body_counts)?;
            body_ordinal = checked_add(body_ordinal, 1)?;
        }
    }

    Ok(counts)
}

#[derive(Clone, Copy)]
struct SurfaceUvScale {
    u: f64,
    v: f64,
}

impl SurfaceUvScale {
    const fn for_surface(data: &PrcSurfaceData, scale: f64) -> Self {
        match data {
            PrcSurfaceData::Plane => Self { u: scale, v: scale },
            PrcSurfaceData::Cylinder { .. } | PrcSurfaceData::Cone { .. } => {
                Self { u: 1.0, v: scale }
            }
            PrcSurfaceData::Sphere { .. }
            | PrcSurfaceData::Torus { .. }
            | PrcSurfaceData::Nurbs { .. } => Self { u: 1.0, v: 1.0 },
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum CurveKindKey {
    Line,
    Circle,
    Ellipse,
    Nurbs,
    PolyLine,
}

impl CurveKindKey {
    const fn of(data: &PrcCurve3dData) -> Self {
        match data {
            PrcCurve3dData::Line => Self::Line,
            PrcCurve3dData::Circle { .. } => Self::Circle,
            PrcCurve3dData::Ellipse { .. } => Self::Ellipse,
            PrcCurve3dData::Nurbs { .. } => Self::Nurbs,
            PrcCurve3dData::PolyLine { .. } => Self::PolyLine,
        }
    }
}

struct EdgeRecord {
    id: EdgeId,
    v_start: VertexId,
    v_end: VertexId,
    kind: CurveKindKey,
    midpoint: [f64; 3],
    quarter_point: [f64; 3],
}

struct BodyBuilder<'a, 'b> {
    ctx: &'a DecodeContext<'b>,
    prefix: String,
    scale: f64,
    dedup_tol: f64,
    default_tol: Option<PositiveLength>,
    points: Vec<Point>,
    vertices: Vec<Vertex>,
    vertex_coords: Vec<[f64; 3]>,
    vertex_buckets: BTreeMap<(i64, i64, i64), Vec<usize>>,
    curves: Vec<Curve>,
    edges: Vec<Edge>,
    edge_records: Vec<EdgeRecord>,
    edge_buckets: BTreeMap<(String, String), Vec<usize>>,
    surfaces: Vec<Surface>,
    faces: Vec<Face>,
    loops: Vec<Loop>,
    coedges: Vec<Coedge>,
    pcurves: Vec<Pcurve>,
}

impl<'a, 'b> BodyBuilder<'a, 'b> {
    fn new(
        ctx: &'a DecodeContext<'b>,
        prefix: String,
        scale: f64,
        dedup_tol: f64,
        default_tol: Option<PositiveLength>,
    ) -> Self {
        Self {
            ctx,
            prefix,
            scale,
            dedup_tol,
            default_tol,
            points: Vec::new(),
            vertices: Vec::new(),
            vertex_coords: Vec::new(),
            vertex_buckets: BTreeMap::new(),
            curves: Vec::new(),
            edges: Vec::new(),
            edge_records: Vec::new(),
            edge_buckets: BTreeMap::new(),
            surfaces: Vec::new(),
            faces: Vec::new(),
            loops: Vec::new(),
            coedges: Vec::new(),
            pcurves: Vec::new(),
        }
    }

    fn get_or_add_vertex(
        &mut self,
        pos: [f64; 3],
        tol: Option<PositiveLength>,
    ) -> Result<VertexId, CodecError> {
        if let Some(bucket) = quantize_bucket(pos, self.dedup_tol) {
            for dx in -1_i64..=1 {
                for dy in -1_i64..=1 {
                    for dz in -1_i64..=1 {
                        let (Some(bx), Some(by), Some(bz)) = (
                            bucket.0.checked_add(dx),
                            bucket.1.checked_add(dy),
                            bucket.2.checked_add(dz),
                        ) else {
                            continue;
                        };
                        if let Some(indices) = self.vertex_buckets.get(&(bx, by, bz)) {
                            for &idx in indices {
                                if dist3(self.vertex_coords[idx], pos) <= self.dedup_tol {
                                    return Ok(self.vertices[idx].id.clone());
                                }
                            }
                        }
                    }
                }
            }
        } else {
            for (idx, &existing) in self.vertex_coords.iter().enumerate() {
                if dist3(existing, pos) <= self.dedup_tol {
                    return Ok(self.vertices[idx].id.clone());
                }
            }
        }

        let idx = self.vertices.len();
        let pid = PointId::mint(format!("prc:geometry:point#{}-p{idx}", self.prefix))
            .map_err(|e| CodecError::malformed(format_args!("prc point id: {e}")))?;
        let vid = VertexId::mint(format!("prc:geometry:vertex#{}-v{idx}", self.prefix))
            .map_err(|e| CodecError::malformed(format_args!("prc vertex id: {e}")))?;
        let finite = FinitePoint3::new(Point3::new(pos[0], pos[1], pos[2]))
            .ok_or_else(|| CodecError::Malformed("PRC B-rep vertex position non-finite".into()))?;
        self.ctx.charge_entities(1, "PRC B-rep vertex")?;
        self.points.push(Point::new(pid.clone(), finite, None));
        let mut vertex = Vertex::new(vid.clone(), pid);
        vertex.tolerance = tol.or(self.default_tol);
        self.vertices.push(vertex);
        self.vertex_coords.push(pos);
        if let Some(bucket) = quantize_bucket(pos, self.dedup_tol) {
            self.vertex_buckets.entry(bucket).or_default().push(idx);
        }
        Ok(vid)
    }

    fn get_or_add_edge(
        &mut self,
        curve_3d: Option<&PrcCurve3d>,
        v_start: Option<([f64; 3], Option<PositiveLength>)>,
        v_end: Option<([f64; 3], Option<PositiveLength>)>,
        edge_tol: Option<PositiveLength>,
    ) -> Result<(EdgeId, bool, Option<CurveSpan>), CodecError> {
        let converted = curve_3d
            .map(|c| convert_curve_3d(c, self.scale))
            .transpose()?;

        let (p_start, p_end) = match (&v_start, &v_end, &converted) {
            (Some((ps, _)), Some((pe, _)), _) => (Some(*ps), Some(*pe)),
            (Some((ps, _)), None, _) => (Some(*ps), Some(*ps)),
            (None, Some((pe, _)), _) => (Some(*pe), Some(*pe)),
            (None, None, Some((interval, geom))) => (
                eval_curve_3d(geom, interval[0]),
                eval_curve_3d(geom, interval[1]),
            ),
            (None, None, None) => (None, None),
        };

        let vid_start = match (v_start, p_start) {
            (Some((ps, tol)), _) => Some(self.get_or_add_vertex(ps, tol)?),
            (None, Some(ps)) => Some(self.get_or_add_vertex(ps, None)?),
            (None, None) => None,
        };
        let vid_end = match (v_end, p_end) {
            (Some((pe, tol)), _) => Some(self.get_or_add_vertex(pe, tol)?),
            (None, Some(pe)) => Some(self.get_or_add_vertex(pe, None)?),
            (None, None) => None,
        };

        let (kind, midpoint, quarter_point, interval) = match (&converted, p_start, p_end) {
            (Some((iv, geom)), _, _) => {
                let t_mid = 0.5 * (iv[0] + iv[1]);
                let t_qtr = 0.25 * iv[1] + 0.75 * iv[0];
                let mid = eval_curve_3d(geom, t_mid).unwrap_or([0.0, 0.0, 0.0]);
                let qtr = eval_curve_3d(geom, t_qtr).unwrap_or(mid);
                (
                    curve_3d.map_or(CurveKindKey::Line, |c| CurveKindKey::of(&c.data)),
                    mid,
                    qtr,
                    *iv,
                )
            }
            (None, Some(ps), Some(pe)) => {
                let mid = [
                    0.5 * (ps[0] + pe[0]),
                    0.5 * (ps[1] + pe[1]),
                    0.5 * (ps[2] + pe[2]),
                ];
                (CurveKindKey::Line, mid, ps, [0.0, 1.0])
            }
            _ => (
                CurveKindKey::Line,
                [0.0, 0.0, 0.0],
                [0.0, 0.0, 0.0],
                [0.0, 1.0],
            ),
        };

        if let (Some(vs), Some(ve)) = (&vid_start, &vid_end) {
            let key = ordered_vid_pair(vs, ve);
            if let Some(candidates) = self.edge_buckets.get(&key) {
                let is_closed = vs == ve;
                for &idx in candidates {
                    let rec = &self.edge_records[idx];
                    if rec.kind != kind {
                        continue;
                    }
                    if dist3(rec.midpoint, midpoint) > self.dedup_tol {
                        continue;
                    }
                    if is_closed {
                        if dist3(rec.quarter_point, quarter_point) <= self.dedup_tol {
                            return Ok((rec.id.clone(), false, converted));
                        }
                        if let Some((_, geom)) = &converted {
                            let t_3q = 0.75 * interval[1] + 0.25 * interval[0];
                            if let Some(p_3q) = eval_curve_3d(geom, t_3q) {
                                if dist3(rec.quarter_point, p_3q) <= self.dedup_tol {
                                    return Ok((rec.id.clone(), true, converted));
                                }
                            }
                        }
                        continue;
                    }
                    if &rec.v_start == vs && &rec.v_end == ve {
                        return Ok((rec.id.clone(), false, converted));
                    }
                    if &rec.v_start == ve && &rec.v_end == vs {
                        return Ok((rec.id.clone(), true, converted));
                    }
                }
            }
        }

        let curve_id = if let Some((_, ref geom)) = converted {
            let cidx = self.curves.len();
            let cid = CurveId::mint(format!("prc:geometry:curve#{}-crv{cidx}", self.prefix))
                .map_err(|e| CodecError::malformed(format_args!("prc curve id: {e}")))?;
            self.ctx.charge_entities(1, "PRC B-rep 3D curve")?;
            self.curves
                .push(Curve::new(cid.clone(), CurveGeometry::Solved(geom.clone())));
            Some(cid)
        } else {
            None
        };

        let eidx = self.edges.len();
        let eid = EdgeId::mint(format!("prc:geometry:edge#{}-e{eidx}", self.prefix))
            .map_err(|e| CodecError::malformed(format_args!("prc edge id: {e}")))?;
        self.ctx.charge_entities(1, "PRC B-rep edge")?;
        let carrier = EdgeCarrier::new(curve_id, Some(interval))
            .map_err(|e| CodecError::Malformed(format!("invalid PRC edge carrier: {e}")))?;
        let ends = match (vid_start.clone(), vid_end.clone()) {
            (Some(s), Some(e)) => Some(EdgeEnds::new(s, e)),
            _ => None,
        };
        let mut edge = Edge::new(eid.clone(), carrier);
        edge.ends = ends;
        edge.tolerance = edge_tol.or(self.default_tol);
        self.edges.push(edge);

        if let (Some(vs), Some(ve)) = (vid_start, vid_end) {
            let key = ordered_vid_pair(&vs, &ve);
            let rec_idx = self.edge_records.len();
            self.edge_records.push(EdgeRecord {
                id: eid.clone(),
                v_start: vs,
                v_end: ve,
                kind,
                midpoint,
                quarter_point,
            });
            self.edge_buckets.entry(key).or_default().push(rec_idx);
        }

        Ok((eid, false, converted))
    }

    fn add_surface(
        &mut self,
        surf: &PrcSurface,
    ) -> Result<(SurfaceId, SolvedSurfaceGeometry), CodecError> {
        let geom = convert_surface(surf, self.scale)?;
        let sidx = self.surfaces.len();
        let sid = SurfaceId::mint(format!("prc:geometry:surface#{}-s{sidx}", self.prefix))
            .map_err(|e| CodecError::malformed(format_args!("prc surface id: {e}")))?;
        self.ctx.charge_entities(1, "PRC B-rep surface")?;
        self.surfaces.push(Surface::new(
            sid.clone(),
            SurfaceGeometry::Solved(geom.clone()),
        ));
        Ok((sid, geom))
    }

    fn add_pcurve(
        &mut self,
        support: &SurfaceId,
        geom: PcurveGeometry,
        interval: [f64; 2],
        against: bool,
    ) -> Result<PcurveUse, CodecError> {
        let pcidx = self.pcurves.len();
        let pcid = PcurveId::mint(format!("prc:geometry:pcurve#{}-pc{pcidx}", self.prefix))
            .map_err(|e| CodecError::malformed(format_args!("prc pcurve id: {e}")))?;
        let mut form = PcurveGeneralForm::default();
        form.support_surface = Some(support.clone());
        self.ctx.charge_entities(1, "PRC B-rep pcurve")?;
        self.pcurves.push(Pcurve {
            id: pcid.clone(),
            geometry: geom,
            metadata: PcurveMetadata::General { form },
        });
        PcurveUse::over(pcid, interval, against)
            .map_err(|e| CodecError::Malformed(format!("invalid PRC pcurve range: {e}")))
    }

    fn build_coedge_pcurve(
        &mut self,
        surface_id: &SurfaceId,
        surface_geom: &SolvedSurfaceGeometry,
        uv_scale: SurfaceUvScale,
        co_edge: &PrcCoEdge,
        loop_forward: bool,
        curve_opt: Option<&([f64; 2], SolvedCurveGeometry)>,
    ) -> Result<Option<PcurveUse>, CodecError> {
        if let Some(uv_curve) = &co_edge.uv_curve {
            let Some((geom, interval)) = convert_curve_2d(uv_curve, uv_scale)? else {
                return Ok(None);
            };
            let against = co_edge.orientation_uv_with_loop != loop_forward;
            let puse = self.add_pcurve(surface_id, geom, interval, against)?;
            return Ok(Some(puse));
        }
        let Some((interval, curve_geom)) = curve_opt else {
            return Ok(None);
        };
        let Some(pgeom) = project_curve_onto_surface(surface_geom, curve_geom, *interval) else {
            return Ok(None);
        };
        // `curve_geom` is the coedge's own 3D curve, so traversal order follows
        // `co_edge.orientation_with_loop` composed with the owning loop orientation.
        let against = co_edge.orientation_with_loop != loop_forward;
        let puse = self.add_pcurve(surface_id, pgeom, *interval, against)?;
        Ok(Some(puse))
    }

    fn finish(mut self, ir: &mut CadIr) -> BrepLoweredCounts {
        radial_rings::link(&mut self.coedges);
        let counts = BrepLoweredCounts {
            bodies: 1,
            faces: self.faces.len(),
            edges: self.edges.len(),
            vertices: self.vertices.len(),
        };
        ir.geometry.points.extend(self.points);
        ir.geometry.vertices.extend(self.vertices);
        ir.geometry.curves.extend(self.curves);
        ir.geometry.edges.extend(self.edges);
        ir.geometry.surfaces.extend(self.surfaces);
        ir.geometry.faces.extend(self.faces);
        ir.geometry.loops.extend(self.loops);
        ir.geometry.coedges.extend(self.coedges);
        ir.geometry.pcurves.extend(self.pcurves);
        counts
    }
}

#[derive(Clone, Copy)]
struct Frame3 {
    origin: [f64; 3],
    x_axis: [f64; 3],
    z_axis: [f64; 3],
}

#[derive(Clone, Copy)]
struct FullTransform3 {
    origin: [f64; 3],
    cols: [[f64; 3]; 3],
}

impl FullTransform3 {
    fn from_prc(tr: Option<&PrcTransform3d>, scale: f64) -> Self {
        let Some(tr) = tr else {
            return Self {
                origin: [0.0, 0.0, 0.0],
                cols: [[scale, 0.0, 0.0], [0.0, scale, 0.0], [0.0, 0.0, scale]],
            };
        };
        match tr {
            PrcTransform3d::Cartesian {
                origin,
                x_axis,
                y_axis,
                scale: s,
            } => {
                let z_axis = cross(*x_axis, *y_axis);
                Self {
                    origin: [origin[0] * scale, origin[1] * scale, origin[2] * scale],
                    cols: [
                        [
                            x_axis[0] * s[0] * scale,
                            x_axis[1] * s[0] * scale,
                            x_axis[2] * s[0] * scale,
                        ],
                        [
                            y_axis[0] * s[1] * scale,
                            y_axis[1] * s[1] * scale,
                            y_axis[2] * s[1] * scale,
                        ],
                        [
                            z_axis[0] * s[2] * scale,
                            z_axis[1] * s[2] * scale,
                            z_axis[2] * s[2] * scale,
                        ],
                    ],
                }
            }
            PrcTransform3d::General { rows } => Self {
                origin: [rows[0][3] * scale, rows[1][3] * scale, rows[2][3] * scale],
                cols: [
                    [rows[0][0] * scale, rows[1][0] * scale, rows[2][0] * scale],
                    [rows[0][1] * scale, rows[1][1] * scale, rows[2][1] * scale],
                    [rows[0][2] * scale, rows[1][2] * scale, rows[2][2] * scale],
                ],
            },
        }
    }

    fn apply_point(&self, p: [f64; 3]) -> [f64; 3] {
        [
            self.origin[0]
                + self.cols[0][0] * p[0]
                + self.cols[1][0] * p[1]
                + self.cols[2][0] * p[2],
            self.origin[1]
                + self.cols[0][1] * p[0]
                + self.cols[1][1] * p[1]
                + self.cols[2][1] * p[2],
            self.origin[2]
                + self.cols[0][2] * p[0]
                + self.cols[1][2] * p[1]
                + self.cols[2][2] * p[2],
        ]
    }
}

fn frame_from_prc(tr: Option<&PrcTransform3d>, scale: f64) -> Result<(Frame3, f64), CodecError> {
    let Some(tr) = tr else {
        return Ok((
            Frame3 {
                origin: [0.0, 0.0, 0.0],
                x_axis: [1.0, 0.0, 0.0],
                z_axis: [0.0, 0.0, 1.0],
            },
            scale,
        ));
    };
    let (origin, x_raw, y_raw, len_scale) = match tr {
        PrcTransform3d::Cartesian {
            origin,
            x_axis,
            y_axis,
            scale: s,
        } => {
            let x_len = (norm3(*x_axis) * s[0]).abs();
            let scaled = [origin[0] * scale, origin[1] * scale, origin[2] * scale];
            let eff_scale = if x_len > 0.0 { x_len * scale } else { scale };
            (scaled, *x_axis, *y_axis, eff_scale)
        }
        PrcTransform3d::General { rows } => {
            let origin = [rows[0][3] * scale, rows[1][3] * scale, rows[2][3] * scale];
            let x_col = [rows[0][0], rows[1][0], rows[2][0]];
            let y_col = [rows[0][1], rows[1][1], rows[2][1]];
            let x_len = norm3(x_col);
            let eff_scale = if x_len > 0.0 { x_len * scale } else { scale };
            (origin, x_col, y_col, eff_scale)
        }
    };
    let x_axis = normalize3(x_raw)?;
    let dot_xy = dot3(y_raw, x_axis);
    let y_orth = [
        y_raw[0] - dot_xy * x_axis[0],
        y_raw[1] - dot_xy * x_axis[1],
        y_raw[2] - dot_xy * x_axis[2],
    ];
    let y_axis = normalize3(y_orth)?;
    let z_axis = normalize3(cross(x_axis, y_axis))?;
    Ok((
        Frame3 {
            origin,
            x_axis,
            z_axis,
        },
        len_scale,
    ))
}

struct LowerBodyCtx<'a, 'b> {
    ctx: &'a DecodeContext<'b>,
    prefix: &'a str,
    owner_def_id: &'a ProductDefinitionId,
    owner: Option<&'a BrepOwner>,
    scale: f64,
    dedup_tol: f64,
    default_tol: Option<PositiveLength>,
}

fn lower_brep_body(
    bctx: &LowerBodyCtx<'_, '_>,
    ir: &mut CadIr,
    connexes: &[PrcConnex],
) -> Result<BrepLoweredCounts, CodecError> {
    let LowerBodyCtx {
        ctx,
        prefix,
        owner_def_id,
        owner,
        scale,
        dedup_tol,
        default_tol,
    } = *bctx;
    let total_shells: usize = connexes.iter().map(|c| c.shells.len()).sum();
    let closed_shells = connexes
        .iter()
        .flat_map(|c| c.shells.iter())
        .filter(|s| s.shell_is_closed)
        .count();
    let kind = kind_of_closed_parts(closed_shells, total_shells);
    let body_id = BodyId::mint(format!("prc:geometry:body#{prefix}"))
        .map_err(|e| CodecError::malformed(format_args!("prc body id: {e}")))?;
    ctx.charge_entities(1, "PRC B-rep body")?;

    let mut body = Body::new(body_id.clone(), kind);
    if let Some(o) = owner {
        body.name.clone_from(&o.name);
        body.color = o.color;
        body.visible = o.visible;
    }
    attach_body_to_part(ir, owner_def_id, &body_id, owner, prefix)?;
    ir.geometry.bodies.push(body);

    let mut builder = BodyBuilder::new(ctx, prefix.to_owned(), scale, dedup_tol, default_tol);

    for (connex_idx, connex) in connexes.iter().enumerate() {
        let region_id = RegionId::mint(format!("prc:geometry:region#{prefix}-r{connex_idx}"))
            .map_err(|e| CodecError::malformed(format_args!("prc region id: {e}")))?;
        ctx.charge_entities(1, "PRC B-rep region")?;
        let mut shell_ids = Vec::with_capacity(connex.shells.len());

        for (shell_idx, shell) in connex.shells.iter().enumerate() {
            let shell_id = ShellId::mint(format!(
                "prc:geometry:shell#{prefix}-r{connex_idx}-sh{shell_idx}"
            ))
            .map_err(|e| CodecError::malformed(format_args!("prc shell id: {e}")))?;
            ctx.charge_entities(1, "PRC B-rep shell")?;
            shell_ids.push(shell_id.clone());
            ir.geometry
                .shells
                .push(Shell::new(shell_id.clone(), region_id.clone()));

            for face in &shell.faces {
                lower_face(&mut builder, &shell_id, face)?;
            }
        }

        ir.geometry
            .regions
            .push(Region::new(region_id, body_id.clone(), shell_ids));
    }

    Ok(builder.finish(ir))
}

fn lower_face(
    builder: &mut BodyBuilder<'_, '_>,
    shell_id: &ShellId,
    face: &PrcFace,
) -> Result<(), CodecError> {
    let (surface_id, surface_geom) = builder.add_surface(&face.base_surface)?;
    let uv_scale = SurfaceUvScale::for_surface(&face.base_surface.data, builder.scale);
    let face_idx = builder.faces.len();
    let face_id = FaceId::mint(format!("prc:geometry:face#{}-f{face_idx}", builder.prefix))
        .map_err(|e| CodecError::malformed(format_args!("prc face id: {e}")))?;
    builder.ctx.charge_entities(1, "PRC B-rep face")?;

    let mut loop_ids = Vec::with_capacity(face.loops.len());
    for prc_loop in &face.loops {
        let loop_idx = builder.loops.len();
        let loop_id = LoopId::mint(format!("prc:geometry:loop#{}-l{loop_idx}", builder.prefix))
            .map_err(|e| CodecError::malformed(format_args!("prc loop id: {e}")))?;
        builder.ctx.charge_entities(1, "PRC B-rep loop")?;

        let mut coedge_ids = Vec::with_capacity(prc_loop.co_edges.len());
        for co_edge in &prc_loop.co_edges {
            let v_start = co_edge.edge.vertex_start.as_ref().map(|v| {
                let pt = [
                    v.point[0] * builder.scale,
                    v.point[1] * builder.scale,
                    v.point[2] * builder.scale,
                ];
                let tol = v
                    .tolerance
                    .and_then(|t| PositiveLength::new(t * builder.scale));
                (pt, tol)
            });
            let v_end = co_edge.edge.vertex_end.as_ref().map(|v| {
                let pt = [
                    v.point[0] * builder.scale,
                    v.point[1] * builder.scale,
                    v.point[2] * builder.scale,
                ];
                let tol = v
                    .tolerance
                    .and_then(|t| PositiveLength::new(t * builder.scale));
                (pt, tol)
            });
            let edge_tol = co_edge
                .edge
                .tolerance
                .and_then(|t| PositiveLength::new(t * builder.scale));
            let (edge_id, edge_flipped, converted_curve) = builder.get_or_add_edge(
                co_edge.edge.curve_3d.as_ref(),
                v_start,
                v_end,
                edge_tol,
            )?;
            let sense_forward =
                (co_edge.orientation_with_loop == prc_loop.orientation_with_surface) ^ edge_flipped;
            let sense = if sense_forward {
                Sense::Forward
            } else {
                Sense::Reversed
            };

            let pcurve_opt = builder.build_coedge_pcurve(
                &surface_id,
                &surface_geom,
                uv_scale,
                co_edge,
                prc_loop.orientation_with_surface,
                converted_curve.as_ref(),
            )?;

            let ce_idx = builder.coedges.len();
            let ce_id =
                CoedgeId::mint(format!("prc:geometry:coedge#{}-ce{ce_idx}", builder.prefix))
                    .map_err(|e| CodecError::malformed(format_args!("prc coedge id: {e}")))?;
            builder.ctx.charge_entities(1, "PRC B-rep coedge")?;
            let mut coedge = Coedge::new(
                ce_id.clone(),
                loop_id.clone(),
                edge_id,
                ce_id.clone(),
                sense,
            );
            if let Some(puse) = pcurve_opt {
                coedge.pcurves.push(puse);
            }
            builder.coedges.push(coedge);
            coedge_ids.push(ce_id);
        }

        if !prc_loop.orientation_with_surface {
            coedge_ids.reverse();
        }
        let ring = LoopRing::new(coedge_ids, Vec::new())
            .map_err(|e| CodecError::Malformed(format!("invalid PRC B-rep loop ring: {e}")))?;
        builder.loops.push(Loop {
            id: loop_id.clone(),
            face: face_id.clone(),
            boundary: LoopBoundary::Ring(ring),
        });
        loop_ids.push(loop_id);
    }

    let face_loops = match face
        .outer_loop_index
        .and_then(|raw| usize::try_from(raw).ok())
        .filter(|&idx| idx < loop_ids.len())
    {
        Some(outer_idx) => {
            let mut inner = loop_ids;
            let outer = inner.remove(outer_idx);
            FaceLoops::classified(outer, inner)
        }
        None => FaceLoops::Unspecified { loops: loop_ids },
    };

    let sense = if face.orientation_surface_with_shell {
        Sense::Forward
    } else {
        Sense::Reversed
    };
    let mut ir_face = Face::new(face_id, shell_id.clone(), surface_id, sense, face_loops);
    ir_face.tolerance = builder.default_tol;
    builder.faces.push(ir_face);
    Ok(())
}

fn lower_wire_body(
    bctx: &LowerBodyCtx<'_, '_>,
    ir: &mut CadIr,
    wire_edges: &[PrcWireEdge],
) -> Result<BrepLoweredCounts, CodecError> {
    let LowerBodyCtx {
        ctx,
        prefix,
        owner_def_id,
        owner,
        scale,
        dedup_tol,
        default_tol,
    } = *bctx;
    let body_id = BodyId::mint(format!("prc:geometry:body#{prefix}"))
        .map_err(|e| CodecError::malformed(format_args!("prc wire body id: {e}")))?;
    let region_id = RegionId::mint(format!("prc:geometry:region#{prefix}-r0"))
        .map_err(|e| CodecError::malformed(format_args!("prc wire region id: {e}")))?;
    let shell_id = ShellId::mint(format!("prc:geometry:shell#{prefix}-r0-sh0"))
        .map_err(|e| CodecError::malformed(format_args!("prc wire shell id: {e}")))?;
    ctx.charge_entities(1, "PRC wire body")?;

    let mut body = Body::new(body_id.clone(), BodyKind::Wire);
    if let Some(o) = owner {
        body.name.clone_from(&o.name);
        body.color = o.color;
        body.visible = o.visible;
    }
    attach_body_to_part(ir, owner_def_id, &body_id, owner, prefix)?;
    ir.geometry.bodies.push(body);

    let mut builder = BodyBuilder::new(ctx, prefix.to_owned(), scale, dedup_tol, default_tol);
    let mut shell = Shell::new(shell_id.clone(), region_id.clone());
    for wire_edge in wire_edges {
        let mut curve = wire_edge.curve_3d.clone();
        if let Some(trim) = wire_edge.trim_interval {
            curve.interval = trim;
        }
        let (edge_id, _, _) = builder.get_or_add_edge(Some(&curve), None, None, default_tol)?;
        shell.members.push(ShellMember::WireEdge { id: edge_id });
    }
    ir.geometry
        .regions
        .push(Region::new(region_id, body_id, vec![shell_id]));
    ir.geometry.shells.push(shell);
    Ok(builder.finish(ir))
}

fn attach_body_to_part(
    ir: &mut CadIr,
    owner_def_id: &ProductDefinitionId,
    body_id: &BodyId,
    owner: Option<&BrepOwner>,
    prefix: &str,
) -> Result<(), CodecError> {
    if let Some(def) = ir
        .model
        .product_definitions
        .iter_mut()
        .find(|p| &p.id == owner_def_id)
    {
        def.bodies.push(body_id.clone());
    } else {
        let mut def = ProductDefinition::new(owner_def_id.clone(), Storage::Embedded);
        def.kind = Some(ProductDefinitionKind::Part);
        def.bodies.push(body_id.clone());
        ir.model.product_definitions.push(def);
    }
    if let Some(app_id) = owner.and_then(|o| o.appearance_id.clone()) {
        let bind_id =
            AppearanceBindingId::mint(format!("prc:model:appearance-binding#{prefix}"))
                .map_err(|e| CodecError::malformed(format_args!("prc body binding id: {e}")))?;
        ir.model.appearance_bindings.push(AppearanceBinding::new(
            bind_id,
            AppearanceTarget::Body(body_id.clone()),
            app_id,
        ));
    }
    Ok(())
}

fn convert_surface(surf: &PrcSurface, scale: f64) -> Result<SolvedSurfaceGeometry, CodecError> {
    match &surf.data {
        PrcSurfaceData::Plane => {
            let (frame, _) = frame_from_prc(surf.transform.as_ref(), scale)?;
            PlaneSurface::try_new(
                Point3::new(frame.origin[0], frame.origin[1], frame.origin[2]),
                Vector3::new(frame.z_axis[0], frame.z_axis[1], frame.z_axis[2]),
                Vector3::new(frame.x_axis[0], frame.x_axis[1], frame.x_axis[2]),
            )
            .map(SolvedSurfaceGeometry::Plane)
            .map_err(|e| CodecError::Malformed(format!("invalid PRC plane surface: {e}")))
        }
        PrcSurfaceData::Cylinder { radius } => {
            let (frame, len_scale) = frame_from_prc(surf.transform.as_ref(), scale)?;
            CylinderSurface::try_new(
                Point3::new(frame.origin[0], frame.origin[1], frame.origin[2]),
                Vector3::new(frame.z_axis[0], frame.z_axis[1], frame.z_axis[2]),
                Vector3::new(frame.x_axis[0], frame.x_axis[1], frame.x_axis[2]),
                radius * len_scale,
            )
            .map(SolvedSurfaceGeometry::Cylinder)
            .map_err(|e| CodecError::Malformed(format!("invalid PRC cylinder surface: {e}")))
        }
        PrcSurfaceData::Cone { semi_angle, radius } => {
            let (frame, len_scale) = frame_from_prc(surf.transform.as_ref(), scale)?;
            ConeSurface::try_new(
                Point3::new(frame.origin[0], frame.origin[1], frame.origin[2]),
                Vector3::new(frame.z_axis[0], frame.z_axis[1], frame.z_axis[2]),
                Vector3::new(frame.x_axis[0], frame.x_axis[1], frame.x_axis[2]),
                radius * len_scale,
                1.0,
                *semi_angle,
            )
            .map(SolvedSurfaceGeometry::Cone)
            .map_err(|e| CodecError::Malformed(format!("invalid PRC cone surface: {e}")))
        }
        PrcSurfaceData::Sphere { radius } => {
            let (frame, len_scale) = frame_from_prc(surf.transform.as_ref(), scale)?;
            SphereSurface::try_new(
                Point3::new(frame.origin[0], frame.origin[1], frame.origin[2]),
                Vector3::new(frame.z_axis[0], frame.z_axis[1], frame.z_axis[2]),
                Vector3::new(frame.x_axis[0], frame.x_axis[1], frame.x_axis[2]),
                radius * len_scale,
            )
            .map(SolvedSurfaceGeometry::Sphere)
            .map_err(|e| CodecError::Malformed(format!("invalid PRC sphere surface: {e}")))
        }
        PrcSurfaceData::Torus {
            major_radius,
            minor_radius,
        } => {
            let (frame, len_scale) = frame_from_prc(surf.transform.as_ref(), scale)?;
            TorusSurface::try_new(
                Point3::new(frame.origin[0], frame.origin[1], frame.origin[2]),
                Vector3::new(frame.z_axis[0], frame.z_axis[1], frame.z_axis[2]),
                Vector3::new(frame.x_axis[0], frame.x_axis[1], frame.x_axis[2]),
                major_radius * len_scale,
                minor_radius * len_scale,
            )
            .map(SolvedSurfaceGeometry::Torus)
            .map_err(|e| CodecError::Malformed(format!("invalid PRC torus surface: {e}")))
        }
        PrcSurfaceData::Nurbs {
            u_degree,
            v_degree,
            u_knots,
            v_knots,
            control_points,
            weights,
            ..
        } => {
            let tr = FullTransform3::from_prc(surf.transform.as_ref(), scale);
            let rows: Vec<Vec<Point3>> = control_points
                .iter()
                .map(|row| {
                    row.iter()
                        .map(|&p| {
                            let w = tr.apply_point(p);
                            Point3::new(w[0], w[1], w[2])
                        })
                        .collect()
                })
                .collect();
            let grid = NurbsPoleGrid::from_lanes(rows, weights.clone()).map_err(|e| {
                CodecError::Malformed(format!("invalid PRC NURBS surface poles: {e}"))
            })?;
            NurbsSurface::new(
                NurbsSurfaceAxis::new(*u_degree, u_knots.clone(), false),
                NurbsSurfaceAxis::new(*v_degree, v_knots.clone(), false),
                grid,
                false,
            )
            .map(SolvedSurfaceGeometry::Nurbs)
            .map_err(|e| CodecError::Malformed(format!("invalid PRC NURBS surface: {e}")))
        }
    }
}

fn convert_curve_3d(
    curve: &PrcCurve3d,
    scale: f64,
) -> Result<([f64; 2], SolvedCurveGeometry), CodecError> {
    match &curve.data {
        PrcCurve3dData::Line => {
            let (frame, len_scale) = frame_from_prc(curve.transform.as_ref(), scale)?;
            let line = LineCurve::try_new(
                Point3::new(frame.origin[0], frame.origin[1], frame.origin[2]),
                Vector3::new(frame.x_axis[0], frame.x_axis[1], frame.x_axis[2]),
            )
            .map_err(|e| CodecError::Malformed(format!("invalid PRC line curve: {e}")))?;
            Ok((
                [curve.interval[0] * len_scale, curve.interval[1] * len_scale],
                SolvedCurveGeometry::Line(line),
            ))
        }
        PrcCurve3dData::Circle { radius } => {
            let (frame, len_scale) = frame_from_prc(curve.transform.as_ref(), scale)?;
            let circle = CircleCurve::try_new(
                Point3::new(frame.origin[0], frame.origin[1], frame.origin[2]),
                Vector3::new(frame.z_axis[0], frame.z_axis[1], frame.z_axis[2]),
                Vector3::new(frame.x_axis[0], frame.x_axis[1], frame.x_axis[2]),
                radius * len_scale,
            )
            .map_err(|e| CodecError::Malformed(format!("invalid PRC circle curve: {e}")))?;
            Ok((curve.interval, SolvedCurveGeometry::Circle(circle)))
        }
        PrcCurve3dData::Ellipse {
            major_radius,
            minor_radius,
        } => {
            let (frame, len_scale) = frame_from_prc(curve.transform.as_ref(), scale)?;
            let r0 = PositiveLength::new(major_radius * len_scale)
                .ok_or_else(|| CodecError::Malformed("invalid PRC ellipse major radius".into()))?;
            let r1 = PositiveLength::new(minor_radius * len_scale)
                .ok_or_else(|| CodecError::Malformed("invalid PRC ellipse minor radius".into()))?;
            let origin = FinitePoint3::new(Point3::new(
                frame.origin[0],
                frame.origin[1],
                frame.origin[2],
            ))
            .ok_or_else(|| CodecError::Malformed("invalid PRC ellipse origin".into()))?;
            let ir_frame = OrthonormalFrame3::new(
                Vector3::new(frame.z_axis[0], frame.z_axis[1], frame.z_axis[2]),
                Vector3::new(frame.x_axis[0], frame.x_axis[1], frame.x_axis[2]),
            )
            .ok_or_else(|| CodecError::Malformed("invalid PRC ellipse frame".into()))?;
            let (ellipse, shift) = EllipseCurve::from_semiaxes(origin, ir_frame, [r0, r1]);
            Ok((
                [curve.interval[0] + shift, curve.interval[1] + shift],
                SolvedCurveGeometry::Ellipse(ellipse),
            ))
        }
        PrcCurve3dData::Nurbs {
            degree,
            knots,
            control_points,
            weights,
            ..
        } => {
            let tr = FullTransform3::from_prc(curve.transform.as_ref(), scale);
            let pts: Vec<Point3> = control_points
                .iter()
                .map(|&p| {
                    let w = tr.apply_point(p);
                    Point3::new(w[0], w[1], w[2])
                })
                .collect();
            let nurbs = NurbsCurve::from_lanes(*degree, knots.clone(), pts, weights.clone(), false)
                .map_err(|e| CodecError::Malformed(format!("invalid PRC 3D NURBS curve: {e}")))?;
            Ok((curve.interval, SolvedCurveGeometry::Nurbs(nurbs)))
        }
        PrcCurve3dData::PolyLine { points } => {
            let tr = FullTransform3::from_prc(curve.transform.as_ref(), scale);
            let mut pts = Vec::with_capacity(points.len());
            for &p in points {
                let w = tr.apply_point(p);
                let fp = FinitePoint3::new(Point3::new(w[0], w[1], w[2])).ok_or_else(|| {
                    CodecError::Malformed("PRC 3D polyline point non-finite".into())
                })?;
                pts.push(fp);
            }
            let members = NonEmptyMembers::try_from(pts)
                .map_err(|e| CodecError::Malformed(format!("PRC 3D polyline empty: {e}")))?;
            let poly = PolylineCurve::from_checked_samples(
                PolylineSamples::Unparameterized { points: members },
                None,
            )
            .map_err(|e| CodecError::Malformed(format!("invalid PRC 3D polyline: {e}")))?;
            Ok((curve.interval, SolvedCurveGeometry::Polyline(poly)))
        }
    }
}

fn convert_curve_2d(
    curve: &PrcCurve2d,
    uv_scale: SurfaceUvScale,
) -> Result<Option<(PcurveGeometry, [f64; 2])>, CodecError> {
    let geom = match &curve.data {
        PrcCurve2dData::Line { origin, direction } => {
            let o = Point2::new(origin[0] * uv_scale.u, origin[1] * uv_scale.v);
            let d = Point2::new(direction[0] * uv_scale.u, direction[1] * uv_scale.v);
            let line = LinePcurve::try_new(o, d)
                .map_err(|e| CodecError::Malformed(format!("invalid PRC 2D line pcurve: {e}")))?;
            PcurveGeometry::Line(line)
        }
        PrcCurve2dData::Circle {
            center,
            x_axis,
            y_axis,
            radius,
        } => {
            if (uv_scale.u - uv_scale.v).abs()
                > UV_ISOTROPIC_SCALE_REL_TOL * uv_scale.u.max(uv_scale.v)
            {
                return Ok(None);
            }
            let c = Point2::new(center[0] * uv_scale.u, center[1] * uv_scale.v);
            let circle = CirclePcurve::try_new(
                c,
                Point2::new(x_axis[0], x_axis[1]),
                Point2::new(y_axis[0], y_axis[1]),
                radius * uv_scale.u,
            )
            .map_err(|e| CodecError::Malformed(format!("invalid PRC 2D circle pcurve: {e}")))?;
            PcurveGeometry::Circle(circle)
        }
        PrcCurve2dData::Nurbs {
            degree,
            knots,
            control_points,
            weights,
            ..
        } => {
            let pts: Vec<Point2> = control_points
                .iter()
                .map(|&p| Point2::new(p[0] * uv_scale.u, p[1] * uv_scale.v))
                .collect();
            let nurbs =
                PcurveNurbs::from_lanes(*degree, knots.clone(), pts, weights.clone(), false)
                    .map_err(|e| {
                        CodecError::Malformed(format!("invalid PRC 2D NURBS pcurve: {e}"))
                    })?;
            PcurveGeometry::Nurbs { nurbs }
        }
        PrcCurve2dData::PolyLine { points } => {
            let last_idx = points
                .len()
                .checked_sub(1)
                .filter(|&last| last >= 1)
                .ok_or_else(|| {
                    CodecError::Malformed("PRC 2D polyline pcurve has fewer than 2 points".into())
                })?;
            let pts: Vec<Point2> = points
                .iter()
                .map(|&p| Point2::new(p[0] * uv_scale.u, p[1] * uv_scale.v))
                .collect();
            let last_u32 = u32::try_from(last_idx).map_err(|_| {
                CodecError::Malformed("PRC 2D polyline pcurve point count overflow".into())
            })?;
            let knot_params = (0..=last_u32).map(f64::from);
            let knots = linear_knots(knot_params);
            let nurbs = PcurveNurbs::new(1, knots, NurbsPoles::Polynomial { points: pts }, false)
                .map_err(|e| {
                CodecError::Malformed(format!("invalid PRC 2D polyline pcurve: {e}"))
            })?;
            return Ok(Some((
                PcurveGeometry::Nurbs { nurbs },
                [0.0, f64::from(last_u32)],
            )));
        }
    };
    Ok(Some((geom, curve.interval)))
}

fn eval_curve_3d(geom: &SolvedCurveGeometry, param: f64) -> Option<[f64; 3]> {
    match geom {
        SolvedCurveGeometry::Line(line) => {
            let origin = line.origin().get();
            let dir = line.direction();
            let dir_vec = dir.as_raw();
            Some([
                origin.x + param * dir_vec.x,
                origin.y + param * dir_vec.y,
                origin.z + param * dir_vec.z,
            ])
        }
        SolvedCurveGeometry::Circle(circle) => {
            let center = circle.center().get();
            let radius = circle.radius().get();
            let axis_x = circle.frame().reference().as_raw();
            let axis_y = circle.frame().axis().as_raw().cross(*axis_x);
            let cos_t = param.cos();
            let sin_t = param.sin();
            Some([
                center.x + radius * (cos_t * axis_x.x + sin_t * axis_y.x),
                center.y + radius * (cos_t * axis_x.y + sin_t * axis_y.y),
                center.z + radius * (cos_t * axis_x.z + sin_t * axis_y.z),
            ])
        }
        SolvedCurveGeometry::Ellipse(ellipse) => {
            let center = ellipse.center().get();
            let major = ellipse.major_radius().get();
            let minor = ellipse.minor_radius().get();
            let axis_x = ellipse.frame().reference().as_raw();
            let axis_y = ellipse.frame().axis().as_raw().cross(*axis_x);
            let cos_t = param.cos();
            let sin_t = param.sin();
            Some([
                center.x + major * cos_t * axis_x.x + minor * sin_t * axis_y.x,
                center.y + major * cos_t * axis_x.y + minor * sin_t * axis_y.y,
                center.z + major * cos_t * axis_x.z + minor * sin_t * axis_y.z,
            ])
        }
        SolvedCurveGeometry::Polyline(poly) => {
            let pts: Vec<FinitePoint3> = poly.points().collect();
            let point = if param <= 0.0 {
                pts.first()
            } else if param >= 1.0 {
                pts.last()
            } else {
                pts.get(pts.len().checked_div(2).unwrap_or(0))
            };
            point.map(|pt| {
                let coords = pt.get();
                [coords.x, coords.y, coords.z]
            })
        }
        SolvedCurveGeometry::Nurbs(nurbs) => eval_nurbs_curve_3d(nurbs, param).or_else(|| {
            let pts = nurbs.control_points();
            let point = if param <= nurbs.knots().first().copied().unwrap_or(0.0) {
                pts.first()
            } else {
                pts.last()
            };
            point.map(|pt| {
                let coords = pt.get();
                [coords.x, coords.y, coords.z]
            })
        }),
        _ => None,
    }
}

fn eval_nurbs_curve_3d(nurbs: &NurbsCurve, param: f64) -> Option<[f64; 3]> {
    let degree = usize::try_from(nurbs.degree()).ok()?;
    let knots = nurbs.knots().as_slice();
    let pole_count = nurbs.pole_count();
    if pole_count == 0 || degree >= pole_count {
        return None;
    }
    let last_ctrl = pole_count.checked_sub(1)?;
    let u_min = *knots.get(degree)?;
    let u_max = *knots.get(pole_count)?;
    let clamped = param.clamp(u_min, u_max);

    let span = if clamped >= u_max {
        last_ctrl
    } else {
        let mut span_idx = degree;
        while span_idx < last_ctrl {
            let next = span_idx.checked_add(1)?;
            if clamped < *knots.get(next)? {
                break;
            }
            span_idx = next;
        }
        span_idx
    };

    let order = degree.checked_add(1)?;
    let mut work = Vec::with_capacity(order);
    for offset in 0..=degree {
        let idx = span.checked_sub(degree)?.checked_add(offset)?;
        let homog = match nurbs.pole_rows() {
            NurbsPoles::Polynomial { points } => {
                let pt = points.get(idx)?.get();
                [pt.x, pt.y, pt.z, 1.0]
            }
            NurbsPoles::Rational { points } => {
                let wp = points.get(idx)?;
                let pt = wp.point.get();
                let weight = wp.weight.get();
                [pt.x * weight, pt.y * weight, pt.z * weight, weight]
            }
        };
        work.push(homog);
    }

    for level in 1..=degree {
        let mut offset = degree;
        while offset >= level {
            let ctrl_idx = span.checked_sub(degree)?.checked_add(offset)?;
            let k_left = *knots.get(ctrl_idx)?;
            let k_right = *knots.get(ctrl_idx.checked_add(order)?.checked_sub(level)?)?;
            let denom = k_right - k_left;
            let alpha = if denom.abs() > 0.0 {
                (clamped - k_left) / denom
            } else {
                0.0
            };
            let prev = work.get(offset.checked_sub(1)?)?;
            let curr = work.get(offset)?;
            let blended = [
                (1.0 - alpha) * prev[0] + alpha * curr[0],
                (1.0 - alpha) * prev[1] + alpha * curr[1],
                (1.0 - alpha) * prev[2] + alpha * curr[2],
                (1.0 - alpha) * prev[3] + alpha * curr[3],
            ];
            if let Some(slot) = work.get_mut(offset) {
                *slot = blended;
            }
            if offset == level {
                break;
            }
            offset = offset.checked_sub(1)?;
        }
    }

    let out = work.get(degree)?;
    if !out[3].is_finite() || out[3] == 0.0 {
        return None;
    }
    Some([out[0] / out[3], out[1] / out[3], out[2] / out[3]])
}

fn project_curve_onto_surface(
    surface: &SolvedSurfaceGeometry,
    curve: &SolvedCurveGeometry,
    interval: [f64; 2],
) -> Option<PcurveGeometry> {
    let dt = interval[1] - interval[0];
    if !dt.is_finite() || dt <= 0.0 {
        return None;
    }
    match (surface, curve) {
        (SolvedSurfaceGeometry::Plane(plane), SolvedCurveGeometry::Line(line)) => {
            let (uv0, _) = plane.project(line.origin().get());
            let dir = plane.project_direction(*line.direction().as_raw());
            LinePcurve::try_new(uv0, dir).ok().map(PcurveGeometry::Line)
        }
        (SolvedSurfaceGeometry::Plane(plane), SolvedCurveGeometry::Circle(circle)) => {
            let (center, _) = plane.project(circle.center().get());
            let x_raw = *circle.frame().reference().as_raw();
            let y_raw = circle.frame().axis().as_raw().cross(x_raw);
            let x_axis = plane.project_direction(x_raw);
            let y_axis = plane.project_direction(y_raw);
            CirclePcurve::try_new(center, x_axis, y_axis, circle.radius().get())
                .ok()
                .map(PcurveGeometry::Circle)
        }
        (SolvedSurfaceGeometry::Cylinder(cyl), SolvedCurveGeometry::Line(line)) => {
            let origin = cyl.origin().get();
            let axis = *cyl.frame().axis().as_raw();
            let ref_dir = *cyl.frame().reference().as_raw();
            let trans = axis.cross(ref_dir);
            let p0 = eval_curve_3d(curve, interval[0])?;
            let rel = Vector3::new(p0[0] - origin.x, p0[1] - origin.y, p0[2] - origin.z);
            let u = normalize_angle(rel.dot(trans).atan2(rel.dot(ref_dir)));
            let v0 = rel.dot(axis);
            let dv_dt = line.direction().as_raw().dot(axis);
            LinePcurve::try_new(
                Point2::new(u, v0 - interval[0] * dv_dt),
                Point2::new(0.0, dv_dt),
            )
            .ok()
            .map(PcurveGeometry::Line)
        }
        (SolvedSurfaceGeometry::Cylinder(cyl), SolvedCurveGeometry::Circle(circle)) => {
            let origin = cyl.origin().get();
            let axis = *cyl.frame().axis().as_raw();
            let ref_dir = *cyl.frame().reference().as_raw();
            let trans = axis.cross(ref_dir);
            let p0 = eval_curve_3d(curve, interval[0])?;
            let rel = Vector3::new(p0[0] - origin.x, p0[1] - origin.y, p0[2] - origin.z);
            let u0 = normalize_angle(rel.dot(trans).atan2(rel.dot(ref_dir)));
            let v = rel.dot(axis);
            let dot_ax = circle.frame().axis().as_raw().dot(axis);
            if dot_ax.abs() <= PARALLEL_AXIS_COS_TOL {
                return None;
            }
            let sign = if dot_ax >= 0.0 { 1.0 } else { -1.0 };
            LinePcurve::try_new(
                Point2::new(u0 - sign * interval[0], v),
                Point2::new(sign, 0.0),
            )
            .ok()
            .map(PcurveGeometry::Line)
        }
        (SolvedSurfaceGeometry::Cone(cone), SolvedCurveGeometry::Circle(circle)) => {
            let origin = cone.origin().get();
            let axis = *cone.frame().axis().as_raw();
            let ref_dir = *cone.frame().reference().as_raw();
            let trans = axis.cross(ref_dir);
            let p0 = eval_curve_3d(curve, interval[0])?;
            let rel = Vector3::new(p0[0] - origin.x, p0[1] - origin.y, p0[2] - origin.z);
            let u0 = normalize_angle(rel.dot(trans).atan2(rel.dot(ref_dir)));
            let v = rel.dot(axis);
            let dot_ax = circle.frame().axis().as_raw().dot(axis);
            if dot_ax.abs() <= PARALLEL_AXIS_COS_TOL {
                return None;
            }
            let sign = if dot_ax >= 0.0 { 1.0 } else { -1.0 };
            LinePcurve::try_new(
                Point2::new(u0 - sign * interval[0], v),
                Point2::new(sign, 0.0),
            )
            .ok()
            .map(PcurveGeometry::Line)
        }
        (SolvedSurfaceGeometry::Cone(cone), SolvedCurveGeometry::Line(line)) => {
            let origin = cone.origin().get();
            let axis = *cone.frame().axis().as_raw();
            let ref_dir = *cone.frame().reference().as_raw();
            let trans = axis.cross(ref_dir);
            let p0 = eval_curve_3d(curve, interval[0])?;
            let rel = Vector3::new(p0[0] - origin.x, p0[1] - origin.y, p0[2] - origin.z);
            let u = normalize_angle(rel.dot(trans).atan2(rel.dot(ref_dir)));
            let v0 = rel.dot(axis);
            let dv_dt = line.direction().as_raw().dot(axis);
            LinePcurve::try_new(
                Point2::new(u, v0 - interval[0] * dv_dt),
                Point2::new(0.0, dv_dt),
            )
            .ok()
            .map(PcurveGeometry::Line)
        }
        (SolvedSurfaceGeometry::Sphere(sphere), SolvedCurveGeometry::Circle(circle)) => {
            let center = sphere.center().get();
            let axis = *sphere.frame().axis().as_raw();
            let ref_dir = *sphere.frame().reference().as_raw();
            let trans = axis.cross(ref_dir);
            let p0 = eval_curve_3d(curve, interval[0])?;
            let rel = Vector3::new(p0[0] - center.x, p0[1] - center.y, p0[2] - center.z);
            let r = sphere.radius().get().abs();
            let sin_v = (rel.dot(axis) / r).clamp(-1.0, 1.0);
            let v0 = sin_v.asin();
            let u0 = normalize_angle(rel.dot(trans).atan2(rel.dot(ref_dir)));
            let dot_ax = circle.frame().axis().as_raw().dot(axis);
            if dot_ax.abs() > PARALLEL_AXIS_COS_TOL {
                let sign = if dot_ax >= 0.0 { 1.0 } else { -1.0 };
                LinePcurve::try_new(
                    Point2::new(u0 - sign * interval[0], v0),
                    Point2::new(sign, 0.0),
                )
                .ok()
                .map(PcurveGeometry::Line)
            } else {
                None
            }
        }
        (SolvedSurfaceGeometry::Torus(torus), SolvedCurveGeometry::Circle(circle)) => {
            let center = torus.center().get();
            let axis = *torus.frame().axis().as_raw();
            let ref_dir = *torus.frame().reference().as_raw();
            let trans = axis.cross(ref_dir);
            let p0 = eval_curve_3d(curve, interval[0])?;
            let rel = Vector3::new(p0[0] - center.x, p0[1] - center.y, p0[2] - center.z);
            let u0 = normalize_angle(rel.dot(trans).atan2(rel.dot(ref_dir)));
            let radial = (rel.dot(ref_dir).hypot(rel.dot(trans))) - torus.major_radius().get();
            let v0 = rel.dot(axis).atan2(radial);
            let dot_ax = circle.frame().axis().as_raw().dot(axis);
            if dot_ax.abs() > PARALLEL_AXIS_COS_TOL {
                let sign = if dot_ax >= 0.0 { 1.0 } else { -1.0 };
                LinePcurve::try_new(
                    Point2::new(u0 - sign * interval[0], v0),
                    Point2::new(sign, 0.0),
                )
                .ok()
                .map(PcurveGeometry::Line)
            } else {
                None
            }
        }
        _ => None,
    }
}

fn normalize_angle(angle: f64) -> f64 {
    let mut a = angle;
    if a < 0.0 {
        a += std::f64::consts::TAU;
    }
    a
}

fn rounded_f64_to_i64(value: f64) -> Option<i64> {
    let rounded = value.round();
    if !rounded.is_finite() || rounded.abs() > 1.0e15 {
        return None;
    }
    if rounded == 0.0 {
        return Some(0);
    }
    let bits = rounded.to_bits();
    let negative = (bits >> 63) != 0;
    let exp_bits = i32::try_from((bits >> 52) & 0x7ff).ok()?;
    let exp = exp_bits.checked_sub(1023)?;
    if exp < 0 {
        return Some(0);
    }
    if exp >= 52 {
        return None;
    }
    let mantissa = (bits & 0x000f_ffff_ffff_ffff) | 0x0010_0000_0000_0000;
    let shift = u32::try_from(52_i32.checked_sub(exp)?).ok()?;
    let magnitude = i64::try_from(mantissa >> shift).ok()?;
    if negative {
        magnitude.checked_neg()
    } else {
        Some(magnitude)
    }
}

fn quantize_bucket(pos: [f64; 3], tol: f64) -> Option<(i64, i64, i64)> {
    let inv = 1.0 / (tol * 2.0);
    if !inv.is_finite() {
        return None;
    }
    Some((
        rounded_f64_to_i64(pos[0] * inv)?,
        rounded_f64_to_i64(pos[1] * inv)?,
        rounded_f64_to_i64(pos[2] * inv)?,
    ))
}

fn ordered_vid_pair(a: &VertexId, b: &VertexId) -> (String, String) {
    let sa = a.as_str();
    let sb = b.as_str();
    if sa <= sb {
        (sa.to_owned(), sb.to_owned())
    } else {
        (sb.to_owned(), sa.to_owned())
    }
}

fn dist3(a: [f64; 3], b: [f64; 3]) -> f64 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    let dz = a[2] - b[2];
    (dx * dx + dy * dy + dz * dz).sqrt()
}

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn norm3(v: [f64; 3]) -> f64 {
    dot3(v, v).sqrt()
}

fn normalize3(v: [f64; 3]) -> Result<[f64; 3], CodecError> {
    let len = norm3(v);
    if !len.is_finite() || len <= MIN_FRAME_AXIS_LEN {
        return Err(CodecError::Malformed(
            "PRC geometry frame axis is degenerate or non-finite".into(),
        ));
    }
    Ok([v[0] / len, v[1] / len, v[2] / len])
}

fn checked_add(a: usize, b: usize) -> Result<usize, CodecError> {
    a.checked_add(b)
        .ok_or_else(|| CodecError::malformed("PRC B-rep lowered count overflow"))
}

/// Minimum absolute dot product to treat two axes as coaxial.
const PARALLEL_AXIS_COS_TOL: f64 = 0.999;
/// Minimum vertex deduplication tolerance (mm) when a context specifies a positive tolerance.
const MIN_VERTEX_DEDUP_TOL_MM: f64 = 1.0e-7;
/// Default vertex deduplication tolerance (mm) when a context tolerance is zero or unset.
const DEFAULT_VERTEX_DEDUP_TOL_MM: f64 = 1.0e-6;
/// Relative tolerance for treating `(u, v)` surface metric scales as isotropic.
const UV_ISOTROPIC_SCALE_REL_TOL: f64 = 1.0e-12;
/// Minimum norm accepted for an orthonormal frame basis axis.
const MIN_FRAME_AXIS_LEN: f64 = 1.0e-12;
const UNIT_SCALE_REL_TOL: f64 = 1.0e-9;

fn unit_system_for_mm(mm_per_unit: f64) -> Option<UnitSystem> {
    const LENGTH_UNITS: &[UnitSymbol] = &[
        UnitSymbol::Nm,
        UnitSymbol::Um,
        UnitSymbol::Mm,
        UnitSymbol::Cm,
        UnitSymbol::M,
        UnitSymbol::Km,
        UnitSymbol::In,
        UnitSymbol::Ft,
        UnitSymbol::Yd,
    ];
    LENGTH_UNITS
        .iter()
        .copied()
        .find(|symbol| {
            let factor = symbol.canonical().0;
            ((mm_per_unit - factor) / factor).abs() <= UNIT_SCALE_REL_TOL
        })
        .map(UnitSystem::new)
}
