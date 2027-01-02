// SPDX-License-Identifier: Apache-2.0
//! Cached `SolveSpace` `.slvs` rational Bézier `Surface` and `Curve` lowering
//! into neutral `cadmpeg-ir` B-rep topology (`Body`, `Shell`, `Face`, `Loop`,
//! `Coedge`, `Edge`, `Vertex`, `Surface`, `Curve`, `Pcurve`).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_ir::design::regions::nesting::outer_of_all;
use cadmpeg_ir::numeric::planar::encloses;
use cadmpeg_ir::numeric::planar::rings::ChordLoop;
use std::collections::{BTreeMap, BTreeSet};
use std::convert::Infallible;

use cadmpeg_core::convert::f64_from_index;
use cadmpeg_core::decode::{ArenaClass, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::disjoint_set;
use cadmpeg_ir::geometry::nurbs::crossings::PlanarSpans;
use cadmpeg_ir::geometry::nurbs::{
    KnotVector, NurbsCurve, NurbsPoleGrid, NurbsPoles, NurbsSurface, NurbsSurfaceAxis,
};
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbs};
use cadmpeg_ir::geometry::sampled::{PolylineCurve, PolylineSamples};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    AppearanceBindingId, AppearanceId, BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId,
    PointId, RegionId, ShellId, SurfaceId, VertexId,
};
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::members::NonEmptyMembers;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{
    DirectedParameterRange, FinitePoint2, FinitePoint3, IncreasingParameterInterval,
};
use cadmpeg_ir::topology::shell_volume::ShellVolume;
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Color, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop,
    LoopBoundary, LoopRing, PcurveUse, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};
use cadmpeg_ir::CadIr;

use crate::loss::SlvsLossCode;
use crate::parser::{CurveRecord, ParsedSlvs, SurfaceRecord, SurfaceTrim};

/// Maximum rational Bézier degree accepted for cached surfaces and curves.
// resource-cap: MAX_BEZIER_DEGREE = 2
const MAX_BEZIER_DEGREE: u32 = 2;
/// Minimum weight tolerance for detecting non-rational (unit-weight) patches.
const UNIT_WEIGHT_TOL: f64 = 1.0e-12;
/// Minimum UV area accepted for a non-degenerate trim loop.
const MIN_UV_AREA: f64 = 1.0e-10;
/// Relative residual tolerance for stopping UV closest-point Newton refinement.
const UV_NEWTON_POS_TOL: f64 = 1.0e-11;
/// Diagonal damping added to the 2x2 Gauss-Newton normal matrix for stability.
const UV_NEWTON_DAMPING: f64 = 1.0e-12;
/// Parameter-step tolerance for stopping UV closest-point Newton refinement.
const UV_NEWTON_STEP_TOL: f64 = 1.0e-11;
/// Minimum absolute enclosed volume required to promote a closed shell to solid.
const MIN_SOLID_VOLUME: f64 = 1.0e-9;
/// Minimum non-degenerate parameter interval span for a partial trim segment.
const MIN_TRIM_INTERVAL: f64 = 1.0e-9;
/// Maximum chord deviation in UV space for simplifying a pcurve to degree 1.
const PCURVE_LINEAR_UV_TOL: f64 = 1.0e-6;
/// Samples generated per edge when projecting trim curves onto UV space.
const CURVE_SAMPLE_STEPS: usize = 8;
/// The chords by which a loop is tested for a crossing leave their curve by at
/// most this part of the parameter square.
const CHORD_ERROR: f64 = 1.0e-4;
// resource-cap: MAX_SEGMENT_CHORDS = 4
const MAX_SEGMENT_CHORDS: usize = 4096;
/// The part of the patch size by which an affine patch can differ from its
/// parallelogram.
const EPS_AFFINE: f64 = 1.0e-9;
/// Initial grid resolution used to seed closest-point UV projection.
const UV_SEED_GRID: usize = 10;
/// Maximum damped Gauss-Newton iterations for UV closest-point projection.
const UV_NEWTON_ITERS: usize = 20;

/// Summary returned to `decode.rs` after lowering cached B-rep sections.
#[derive(Debug, Default)]
pub(crate) struct BrepLoweringSummary {
    pub(crate) lowered_surfaces: usize,
    pub(crate) lowered_curves: usize,
    pub(crate) trimmed_faces: usize,
    pub(crate) stitched_edges: usize,
    pub(crate) solid_bodies: usize,
    pub(crate) sheet_bodies: usize,
    pub(crate) pending_surfaces: usize,
    pub(crate) pending_curves: usize,
}

#[derive(Debug, Clone)]
enum LoweredCurveKind {
    Bezier {
        degree: usize,
        positions: Vec<[f64; 3]>,
        weights: Vec<f64>,
    },
    Polyline {
        points: Vec<[f64; 3]>,
    },
}

#[derive(Debug, Clone)]
struct LoweredCurve {
    handle: u32,
    curve_id: CurveId,
    kind: LoweredCurveKind,
    p_start: [f64; 3],
    p_end: [f64; 3],
    t_domain: [f64; 2],
    is_rational_nurbs: bool,
}

impl LoweredCurve {
    fn eval(&self, t: f64) -> [f64; 3] {
        match &self.kind {
            LoweredCurveKind::Bezier {
                degree,
                positions,
                weights,
            } => eval_bezier_curve(*degree, positions, weights, t),
            LoweredCurveKind::Polyline { points } => eval_polyline(points, t),
        }
    }
}

#[derive(Debug, Clone)]
struct LoweredSurfacePatch {
    deg_m: usize,
    deg_n: usize,
    positions: Vec<Vec<[f64; 3]>>,
    weights: Vec<Vec<f64>>,
    bbox_diag: f64,
}

impl LoweredSurfacePatch {
    fn eval(&self, u: f64, v: f64) -> ([f64; 3], [f64; 3], [f64; 3]) {
        eval_bezier_surface_with_partials(
            self.deg_m,
            self.deg_n,
            &self.positions,
            &self.weights,
            u,
            v,
        )
    }

    fn project_point(&self, target: [f64; 3], seed: Option<[f64; 2]>) -> ([f64; 2], f64) {
        let mut best_uv = seed.unwrap_or([0.5, 0.5]);
        let (p0, _, _) = self.eval(best_uv[0], best_uv[1]);
        let mut best_dist = dist3(p0, target);

        if seed.is_none() || best_dist > 1.0e-4 * self.bbox_diag.max(1.0) {
            let denom = f64_from_index(UV_SEED_GRID).unwrap_or(1.0);
            for iu in 0..=UV_SEED_GRID {
                let u = f64_from_index(iu).unwrap_or(0.0) / denom;
                for iv in 0..=UV_SEED_GRID {
                    let v = f64_from_index(iv).unwrap_or(0.0) / denom;
                    let (pt, _, _) = self.eval(u, v);
                    let d = dist3(pt, target);
                    if d < best_dist {
                        best_dist = d;
                        best_uv = [u, v];
                    }
                }
            }
        }

        let mut u = best_uv[0];
        let mut v = best_uv[1];
        let mut cur_dist = best_dist;
        for _ in 0..UV_NEWTON_ITERS {
            let (p, du, dv) = self.eval(u, v);
            let r = [p[0] - target[0], p[1] - target[1], p[2] - target[2]];
            cur_dist = norm3(r);
            if cur_dist <= UV_NEWTON_POS_TOL * self.bbox_diag.max(1.0) {
                break;
            }
            let a00 = dot3(du, du) + UV_NEWTON_DAMPING;
            let a01 = dot3(du, dv);
            let a11 = dot3(dv, dv) + UV_NEWTON_DAMPING;
            let b0 = -dot3(du, r);
            let b1 = -dot3(dv, r);
            let det = a00 * a11 - a01 * a01;
            if det.abs() <= 1.0e-24 {
                break;
            }
            let step_u = (a11 * b0 - a01 * b1) / det;
            let step_v = (-a01 * b0 + a00 * b1) / det;
            if !step_u.is_finite() || !step_v.is_finite() {
                break;
            }
            let mut alpha = 1.0;
            let mut improved = false;
            for _ in 0..6 {
                let nu = (u + alpha * step_u).clamp(0.0, 1.0);
                let nv = (v + alpha * step_v).clamp(0.0, 1.0);
                let (np, _, _) = self.eval(nu, nv);
                let nd = dist3(np, target);
                if nd < cur_dist {
                    u = nu;
                    v = nv;
                    cur_dist = nd;
                    improved = true;
                    break;
                }
                alpha *= 0.5;
            }
            if !improved || (step_u.abs() < UV_NEWTON_STEP_TOL && step_v.abs() < UV_NEWTON_STEP_TOL)
            {
                break;
            }
        }
        ([u, v], cur_dist)
    }
}

struct PreparedTrimSeg {
    curve_handle: u32,
    is_full_curve: bool,
    sense: Sense,
    p_start: [f64; 3],
    p_end: [f64; 3],
    t_range: [f64; 2],
    uv_samples: Vec<[f64; 2]>,
    /// The segment as chords with their distance from its curve, by which a
    /// crossing is proved. `None` where that distance is not known.
    chords: Option<(Vec<Point2>, f64)>,
}

impl PreparedTrimSeg {
    fn reversed(mut self) -> Self {
        std::mem::swap(&mut self.p_start, &mut self.p_end);
        self.sense = flip_sense(self.sense);
        self.uv_samples.reverse();
        if let Some((points, _)) = &mut self.chords {
            points.reverse();
        }
        self
    }
}

struct PreparedLoop {
    segments: Vec<PreparedTrimSeg>,
    uv_polygon: Vec<[f64; 2]>,
    signed_area: f64,
    /// The loop as chords. `None` where a segment has no such form.
    chords: Option<ChordLoop>,
}

impl PreparedLoop {
    fn reverse(&mut self) {
        self.segments.reverse();
        let old = std::mem::take(&mut self.segments);
        self.segments = old.into_iter().map(PreparedTrimSeg::reversed).collect();
        self.uv_polygon.reverse();
        self.signed_area = -self.signed_area;
    }
}

struct FaceBuildMeta {
    face_id: FaceId,
    body_id: BodyId,
    region_id: RegionId,
    shell_id: ShellId,
    loop_ids: Vec<LoopId>,
    interior_uv: [f64; 2],
    patch: LoweredSurfacePatch,
}

struct EdgeBuildMeta {
    edge_id: EdgeId,
    curve_handle: u32,
    coedges: Vec<(usize, CoedgeId)>,
}

struct VertexCluster {
    positions: Vec<[f64; 3]>,
    vertex_ids: Vec<Option<VertexId>>,
    tol: f64,
}

impl VertexCluster {
    fn new(tol: f64) -> Self {
        Self {
            positions: Vec::new(),
            vertex_ids: Vec::new(),
            tol,
        }
    }

    fn intern(&mut self, pos: [f64; 3], ir: &mut CadIr) -> Result<VertexId, CodecError> {
        for (known_pos, vid_opt) in self.positions.iter().zip(self.vertex_ids.iter()) {
            if dist3(*known_pos, pos) <= self.tol {
                if let Some(vid) = vid_opt.clone() {
                    return Ok(vid);
                }
            }
        }
        let idx = self.positions.len();
        self.positions.push(pos);
        let point_id = PointId::mint(format!("slvs:geometry:point#v{idx:06x}"))
            .map_err(|e| CodecError::Malformed(format!("invalid point id: {e}")))?;
        let vertex_id = VertexId::mint(format!("slvs:geometry:vertex#v{idx:06x}"))
            .map_err(|e| CodecError::Malformed(format!("invalid vertex id: {e}")))?;
        let finite = FinitePoint3::new(Point3::new(pos[0], pos[1], pos[2]))
            .ok_or_else(|| CodecError::Malformed("non-finite vertex position".to_owned()))?;
        ir.geometry
            .points
            .push(Point::new(point_id.clone(), finite, None));
        ir.geometry
            .vertices
            .push(Vertex::new(vertex_id.clone(), point_id));
        self.vertex_ids.push(Some(vertex_id.clone()));
        Ok(vertex_id)
    }
}

/// Lowers parsed `Surface` and `Curve` records into neutral `cadmpeg-ir`
/// B-rep topology and appends honest pending losses for any unsupported,
/// malformed, or unattached records.
pub(crate) fn lower_cached_brep(
    ctx: &DecodeContext<'_>,
    parsed: &ParsedSlvs,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<BrepLoweringSummary, CodecError> {
    let mut summary = BrepLoweringSummary::default();
    if parsed.surfaces.is_empty() && parsed.curves.is_empty() {
        return Ok(summary);
    }

    let mut lowered_curves: BTreeMap<u32, (LoweredCurve, Curve)> = BTreeMap::new();
    let mut pending_curve_reasons: Vec<String> = Vec::new();
    for (idx, rec) in parsed.curves.iter().enumerate() {
        match lower_curve_record(idx, rec) {
            Ok((info, curve)) => {
                if let std::collections::btree_map::Entry::Vacant(slot) =
                    lowered_curves.entry(info.handle)
                {
                    slot.insert((info, curve));
                    summary.lowered_curves =
                        summary.lowered_curves.checked_add(1).ok_or_else(|| {
                            CodecError::Malformed("curve counter overflow".to_owned())
                        })?;
                } else {
                    summary.pending_curves =
                        summary.pending_curves.checked_add(1).ok_or_else(|| {
                            CodecError::Malformed("curve counter overflow".to_owned())
                        })?;
                    pending_curve_reasons
                        .push(format!("duplicate curve handle {:08x}", info.handle));
                }
            }
            Err(reason) => {
                summary.pending_curves = summary
                    .pending_curves
                    .checked_add(1)
                    .ok_or_else(|| CodecError::Malformed("curve counter overflow".to_owned()))?;
                if pending_curve_reasons.len() < 4 {
                    pending_curve_reasons.push(reason);
                }
            }
        }
    }

    let mut pending_surface_reasons: Vec<String> = Vec::new();
    let mut face_metas: Vec<FaceBuildMeta> = Vec::new();
    let mut full_edge_map: BTreeMap<u32, usize> = BTreeMap::new();
    let mut edges_meta: Vec<EdgeBuildMeta> = Vec::new();
    let mut used_curve_handles: BTreeSet<u32> = BTreeSet::new();
    let mut next_edge_ord: usize = 0;
    let mut next_loop_ord: usize = 0;
    let mut next_coedge_ord: usize = 0;
    let mut next_pcurve_ord: usize = 0;
    let mut appearances_by_rgb: BTreeMap<u32, AppearanceId> = BTreeMap::new();

    // Estimate global model scale from curve bounds for vertex welding.
    let mut global_min = [f64::INFINITY; 3];
    let mut global_max = [f64::NEG_INFINITY; 3];
    for (c, _) in lowered_curves.values() {
        for p in [c.p_start, c.p_end] {
            global_min = [
                global_min[0].min(p[0]),
                global_min[1].min(p[1]),
                global_min[2].min(p[2]),
            ];
            global_max = [
                global_max[0].max(p[0]),
                global_max[1].max(p[1]),
                global_max[2].max(p[2]),
            ];
        }
    }
    let global_diag = if global_min[0].is_finite() {
        dist3(global_min, global_max)
    } else {
        1.0
    };
    let weld_tol = (1.0e-4 * global_diag).max(1.0e-5);
    let mut vertices = VertexCluster::new(weld_tol);

    for (surf_idx, srec) in parsed.surfaces.iter().enumerate() {
        let (surf_handle, patch, nurbs_surface) = match lower_surface_patch(srec) {
            Ok(ok) => ok,
            Err(reason) => {
                summary.pending_surfaces = summary
                    .pending_surfaces
                    .checked_add(1)
                    .ok_or_else(|| CodecError::Malformed("surface counter overflow".to_owned()))?;
                if pending_surface_reasons.len() < 4 {
                    pending_surface_reasons.push(reason);
                }
                continue;
            }
        };

        let surf_outcome = ctx.run_part(|| {
            let surf_id = SurfaceId::mint(format!(
                "slvs:geometry:surface#s{surf_handle:08x}_{surf_idx}"
            ))
            .map_err(|e| CodecError::Malformed(format!("invalid surface id: {e}")))?;

            let loops = match build_surface_loops(&patch, &srec.trims, &lowered_curves) {
                Ok(loops) => loops,
                Err(reason) => {
                    return Ok(Err(format!("surface {surf_handle:08x}: {reason}")));
                }
            };

            let Some(ClassifiedLoops {
                outer: outer_idx,
                interior_uv,
                hole_in_hole,
            }) = classify_loops(&loops)
            else {
                return Ok(Err(format!(
                    "surface {surf_handle:08x}: could not classify outer/inner trim loops"
                )));
            };

            let face_idx = face_metas.len();
            let face_id = FaceId::mint(format!("slvs:geometry:face#f{surf_handle:08x}_{surf_idx}"))
                .map_err(|e| CodecError::Malformed(format!("invalid face id: {e}")))?;
            let shell_id = ShellId::mint(format!("slvs:geometry:shell#sh{surf_idx:06x}"))
                .map_err(|e| CodecError::Malformed(format!("invalid shell id: {e}")))?;
            let region_id = RegionId::mint(format!("slvs:geometry:region#r{surf_idx:06x}"))
                .map_err(|e| CodecError::Malformed(format!("invalid region id: {e}")))?;
            let body_id = BodyId::mint(format!("slvs:geometry:body#b{surf_idx:06x}"))
                .map_err(|e| CodecError::Malformed(format!("invalid body id: {e}")))?;

            let mut loop_ids = Vec::new();
            let mut outer_loop_id = None;
            let mut inner_loop_ids = Vec::new();

            for (lp_idx, mut ploop) in loops.into_iter().enumerate() {
                // Ensure outer loop is CCW (positive UV area) and inner hole loops are CW.
                let is_outer = lp_idx == outer_idx;
                if (is_outer && ploop.signed_area < 0.0) || (!is_outer && ploop.signed_area > 0.0) {
                    ploop.reverse();
                }

                let loop_id = LoopId::mint(format!("slvs:geometry:loop#l{next_loop_ord:06x}"))
                    .map_err(|e| CodecError::Malformed(format!("invalid loop id: {e}")))?;
                next_loop_ord = next_loop_ord
                    .checked_add(1)
                    .ok_or_else(|| CodecError::Malformed("loop counter overflow".to_owned()))?;

                let mut coedge_ids = Vec::new();
                for seg in ploop.segments {
                    let Some((curve_info, _)) = lowered_curves.get(&seg.curve_handle) else {
                        return Ok(Err(format!(
                            "surface {surf_handle:08x}: missing curve {:08x}",
                            seg.curve_handle
                        )));
                    };
                    used_curve_handles.insert(seg.curve_handle);

                    let edge_meta_idx = if seg.is_full_curve {
                        if let Some(&existing_idx) = full_edge_map.get(&seg.curve_handle) {
                            existing_idx
                        } else {
                            let e_idx = create_edge(
                                ir,
                                &mut vertices,
                                &EdgeCreateSpec {
                                    curve_info,
                                    t_range: seg.t_range,
                                    p_start: curve_info.p_start,
                                    p_end: curve_info.p_end,
                                },
                                &mut next_edge_ord,
                                &mut edges_meta,
                            )?;
                            full_edge_map.insert(seg.curve_handle, e_idx);
                            e_idx
                        }
                    } else {
                        let (v_start_pos, v_end_pos) = if seg.sense == Sense::Forward {
                            (seg.p_start, seg.p_end)
                        } else {
                            (seg.p_end, seg.p_start)
                        };
                        create_edge(
                            ir,
                            &mut vertices,
                            &EdgeCreateSpec {
                                curve_info,
                                t_range: seg.t_range,
                                p_start: v_start_pos,
                                p_end: v_end_pos,
                            },
                            &mut next_edge_ord,
                            &mut edges_meta,
                        )?
                    };

                    let edge_id = edges_meta
                        .get(edge_meta_idx)
                        .ok_or_else(|| {
                            CodecError::Malformed("edge meta index out of range".to_owned())
                        })?
                        .edge_id
                        .clone();
                    let coedge_id =
                        CoedgeId::mint(format!("slvs:geometry:coedge#c{next_coedge_ord:06x}"))
                            .map_err(|e| {
                                CodecError::Malformed(format!("invalid coedge id: {e}"))
                            })?;
                    next_coedge_ord = next_coedge_ord.checked_add(1).ok_or_else(|| {
                        CodecError::Malformed("coedge counter overflow".to_owned())
                    })?;

                    let pcurve_id =
                        PcurveId::mint(format!("slvs:geometry:pcurve#p{next_pcurve_ord:06x}"))
                            .map_err(|e| {
                                CodecError::Malformed(format!("invalid pcurve id: {e}"))
                            })?;
                    next_pcurve_ord = next_pcurve_ord.checked_add(1).ok_or_else(|| {
                        CodecError::Malformed("pcurve counter overflow".to_owned())
                    })?;

                    let pcurve_nurbs = build_pcurve_nurbs(&seg.uv_samples)?;
                    ir.geometry.pcurves.push(Pcurve {
                        id: pcurve_id.clone(),
                        geometry: PcurveGeometry::Nurbs {
                            nurbs: pcurve_nurbs,
                        },
                        metadata: PcurveMetadata::default(),
                    });
                    let pcurve_use = PcurveUse::over(pcurve_id, [0.0, 1.0], false)
                        .map_err(|e| CodecError::Malformed(format!("invalid pcurve use: {e}")))?;

                    ir.geometry.coedges.push(Coedge {
                        pcurves: vec![pcurve_use],
                        ..Coedge::new(
                            coedge_id.clone(),
                            loop_id.clone(),
                            edge_id,
                            coedge_id.clone(),
                            seg.sense,
                        )
                    });
                    if let Some(edge_meta) = edges_meta.get_mut(edge_meta_idx) {
                        edge_meta.coedges.push((face_idx, coedge_id.clone()));
                    }
                    coedge_ids.push(coedge_id);
                }

                let ring = LoopRing::new(coedge_ids, Vec::new())
                    .map_err(|e| CodecError::Malformed(format!("invalid loop ring: {e}")))?;
                ir.geometry.loops.push(Loop {
                    id: loop_id.clone(),
                    face: face_id.clone(),
                    boundary: LoopBoundary::Ring(ring),
                });
                loop_ids.push(loop_id.clone());
                if is_outer {
                    outer_loop_id = Some(loop_id);
                } else {
                    inner_loop_ids.push(loop_id);
                }
            }

            let Some(outer) = outer_loop_id else {
                return Err(CodecError::Malformed("missing outer loop".to_owned()));
            };

            ir.geometry.surfaces.push(Surface::new(
                surf_id.clone(),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs_surface)),
            ));
            ir.geometry.faces.push(Face {
                name: srec.face_id.map(|fid| format!("face_{fid:08x}")),
                ..Face::new(
                    face_id.clone(),
                    shell_id.clone(),
                    surf_id,
                    Sense::Forward,
                    FaceLoops::Classified {
                        outer,
                        inner: inner_loop_ids,
                    },
                )
            });
            ir.geometry
                .shells
                .push(Shell::new(shell_id.clone(), region_id.clone()));
            ir.geometry.regions.push(Region::new(
                region_id.clone(),
                body_id.clone(),
                vec![shell_id.clone()],
            ));
            ir.geometry
                .bodies
                .push(Body::new(body_id.clone(), BodyKind::Sheet));

            // Attach surface color as an AppearanceBinding on the face when specified.
            if let Some(raw_color) = srec.color {
                let rgb = raw_color & 0x00ff_ffff;
                let app_id = if let Some(existing) = appearances_by_rgb.get(&rgb) {
                    existing.clone()
                } else {
                    let id = AppearanceId::mint(format!("slvs:model:appearance#rgb{rgb:06x}"))
                        .map_err(|e| {
                            CodecError::Malformed(format!("invalid appearance id: {e}"))
                        })?;
                    let r = u8::try_from(rgb & 0xff).unwrap_or(0);
                    let g = u8::try_from((rgb >> 8) & 0xff).unwrap_or(0);
                    let b = u8::try_from((rgb >> 16) & 0xff).unwrap_or(0);
                    ir.model.appearances.push(Appearance::of_color(
                        id.clone(),
                        "slvs_color",
                        Color::from_rgba8(r, g, b, 255),
                    ));
                    appearances_by_rgb.insert(rgb, id.clone());
                    id
                };
                let bind_id = AppearanceBindingId::mint(format!(
                    "slvs:model:binding#f{surf_handle:08x}_{surf_idx}"
                ))
                .map_err(|e| CodecError::Malformed(format!("invalid binding id: {e}")))?;
                ir.model.appearance_bindings.push(AppearanceBinding::new(
                    bind_id,
                    AppearanceTarget::Face(face_id.clone()),
                    app_id,
                ));
            }

            face_metas.push(FaceBuildMeta {
                face_id,
                body_id,
                region_id,
                shell_id,
                loop_ids,
                interior_uv,
                patch,
            });
            if hole_in_hole {
                losses.push(SlvsLossCode::HoleInsideHole.note(format!(
                    "surface {surf_handle:08x} has a hole inside another hole; both are kept as \
                     holes of the face"
                )));
            }
            Ok(Ok(()))
        })?;
        match surf_outcome {
            Ok(Ok(())) => {}
            Ok(Err(reason)) => {
                summary.pending_surfaces = summary
                    .pending_surfaces
                    .checked_add(1)
                    .ok_or_else(|| CodecError::Malformed("surface counter overflow".to_owned()))?;
                if pending_surface_reasons.len() < 4 {
                    pending_surface_reasons.push(reason);
                }
                continue;
            }
            Err(error) => {
                summary.pending_surfaces = summary
                    .pending_surfaces
                    .checked_add(1)
                    .ok_or_else(|| CodecError::Malformed("surface counter overflow".to_owned()))?;
                if pending_surface_reasons.len() < 4 {
                    pending_surface_reasons.push(format!("surface {surf_handle:08x}: {error}"));
                }
                let part = Part::at("slvs", "surface", 0, &[], [ArenaClass::Model])
                    .named(format!("s{surf_handle:08x}"))
                    .digest_only();
                given_up.push(ctx.give_up_part(part, Cause::Unreadable, error)?);
                continue;
            }
        }
        summary.lowered_surfaces = summary
            .lowered_surfaces
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("surface counter overflow".to_owned()))?;
        summary.trimmed_faces = summary
            .trimmed_faces
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("face counter overflow".to_owned()))?;
    }

    // Link radial_next rings on shared edges.
    for em in &edges_meta {
        if em.coedges.len() > 1 {
            summary.stitched_edges = summary
                .stitched_edges
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("edge counter overflow".to_owned()))?;
        }
    }
    cadmpeg_ir::topology::radial_rings::link(&mut ir.geometry.coedges);

    // Group faces into connected components across 2-manifold shared edges.
    let mut face_parent: Vec<usize> = (0..face_metas.len()).collect();
    let mut adj: BTreeMap<usize, Vec<(usize, CoedgeId, CoedgeId)>> = BTreeMap::new();
    for em in &edges_meta {
        if let [(f1, ref c1), (f2, ref c2)] = em.coedges.as_slice() {
            let (f1, f2) = (*f1, *f2);
            if f1 != f2 {
                disjoint_set::union(&mut face_parent, f1, f2);
                adj.entry(f1)
                    .or_default()
                    .push((f2, c1.clone(), c2.clone()));
                adj.entry(f2)
                    .or_default()
                    .push((f1, c2.clone(), c1.clone()));
            }
        }
    }

    let mut components: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for idx in 0..face_metas.len() {
        let root = disjoint_set::root(&mut face_parent, idx);
        components.entry(root).or_default().push(idx);
    }

    let mut dropped_bodies: BTreeSet<BodyId> = BTreeSet::new();
    let mut dropped_regions: BTreeSet<RegionId> = BTreeSet::new();
    let mut dropped_shells: BTreeSet<ShellId> = BTreeSet::new();

    for member_indices in components.into_values() {
        let Some(&canon_idx) = member_indices.first() else {
            continue;
        };
        let Some(canon_meta) = face_metas.get(canon_idx) else {
            continue;
        };
        let canon_body = canon_meta.body_id.clone();
        let canon_shell = canon_meta.shell_id.clone();
        for &idx in &member_indices {
            if idx != canon_idx {
                let Some(meta) = face_metas.get(idx) else {
                    continue;
                };
                dropped_bodies.insert(meta.body_id.clone());
                dropped_regions.insert(meta.region_id.clone());
                dropped_shells.insert(meta.shell_id.clone());
                if let Some(face) = ir.geometry.faces.iter_mut().find(|f| f.id == meta.face_id) {
                    face.shell = canon_shell.clone();
                }
            }
        }

        let coedge_sense: BTreeMap<CoedgeId, Sense> = ir
            .geometry
            .coedges
            .iter()
            .map(|c| (c.id.clone(), c.sense))
            .collect();

        let mut unstated = false;
        let pairs: Vec<(usize, usize, bool)> = member_indices
            .iter()
            .enumerate()
            .flat_map(|(local, u)| adj.get(u).into_iter().flatten().map(move |n| (local, n)))
            .filter_map(|(local, (v, cu, cv))| {
                let other = member_indices.binary_search(v).ok()?;
                let (Some(su), Some(sv)) = (coedge_sense.get(cu), coedge_sense.get(cv)) else {
                    unstated = true;
                    return None;
                };
                let along = |sense: &Sense| *sense == Sense::Forward;
                disjoint_set::opposed_pair([(local, along(su)), (other, along(sv))])
            })
            .collect();
        let seeds: Vec<Option<bool>> = member_indices.iter().map(|_| None).collect();
        let flips = disjoint_set::flips(&seeds, pairs);
        let orientable = !unstated && flips.conflicts.is_empty();

        let mut is_solid = false;
        if orientable {
            for (&f_idx, &should_flip) in member_indices.iter().zip(&flips.flipped) {
                if should_flip {
                    if let Some(meta) = face_metas.get(f_idx) {
                        flip_face_orientation(ir, &meta.face_id);
                    }
                }
            }

            let mut edge_uses: BTreeMap<EdgeId, Vec<Sense>> = BTreeMap::new();
            for &f_idx in &member_indices {
                let Some(meta) = face_metas.get(f_idx) else {
                    continue;
                };
                for lp_id in &meta.loop_ids {
                    if let Some(lp) = ir.geometry.loops.iter().find(|l| &l.id == lp_id) {
                        for cid in lp.coedges() {
                            if let Some(co) = ir.geometry.coedges.iter().find(|c| &c.id == cid) {
                                edge_uses.entry(co.edge.clone()).or_default().push(co.sense);
                            }
                        }
                    }
                }
            }
            let closed_manifold = !edge_uses.is_empty()
                && edge_uses
                    .values()
                    .all(|senses| matches!(senses.as_slice(), [s0, s1] if s0 != s1));

            if closed_manifold {
                if let Some(vol) = compute_shell_signed_volume(
                    ir,
                    &face_metas,
                    &member_indices,
                    &edges_meta,
                    &lowered_curves,
                ) {
                    if vol.abs() > MIN_SOLID_VOLUME {
                        if vol < 0.0 {
                            for &f_idx in &member_indices {
                                if let Some(meta) = face_metas.get(f_idx) {
                                    flip_face_orientation(ir, &meta.face_id);
                                }
                            }
                        }
                        if let Some(body) =
                            ir.geometry.bodies.iter_mut().find(|b| b.id == canon_body)
                        {
                            body.kind = BodyKind::Solid;
                            is_solid = true;
                        }
                    }
                }
            }
        }

        if is_solid {
            summary.solid_bodies = summary
                .solid_bodies
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("solid counter overflow".to_owned()))?;
        } else {
            summary.sheet_bodies = summary
                .sheet_bodies
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("sheet counter overflow".to_owned()))?;
        }
    }

    ir.geometry
        .bodies
        .retain(|b| !dropped_bodies.contains(&b.id));
    ir.geometry
        .regions
        .retain(|r| !dropped_regions.contains(&r.id));
    ir.geometry
        .shells
        .retain(|s| !dropped_shells.contains(&s.id));

    // Emit only curves actually referenced by lowered edges (avoid orphan carriers).
    let mut unattached_curves: usize = 0;
    for (handle, (_, curve)) in lowered_curves {
        if used_curve_handles.contains(&handle) {
            ir.geometry.curves.push(curve);
        } else {
            unattached_curves = unattached_curves
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("curve counter overflow".to_owned()))?;
        }
    }

    if summary.pending_surfaces > 0 {
        let detail = if pending_surface_reasons.is_empty() {
            String::new()
        } else {
            format!(" ({})", pending_surface_reasons.join("; "))
        };
        losses.push(SlvsLossCode::SurfacePending.note(format!(
            "{} cached Surface record(s) could not be fully lowered into trimmed B-rep faces{detail}",
            summary.pending_surfaces
        )));
    }
    if summary.pending_curves > 0 || unattached_curves > 0 {
        let detail = if pending_curve_reasons.is_empty() {
            String::new()
        } else {
            format!(" ({})", pending_curve_reasons.join("; "))
        };
        losses.push(SlvsLossCode::CurvePending.note(format!(
            "{} cached Curve record(s) unsupported/malformed and {} lowered curve(s) unattached to any trimmed face{detail}",
            summary.pending_curves, unattached_curves
        )));
    }

    Ok(summary)
}

struct EdgeCreateSpec<'a> {
    curve_info: &'a LoweredCurve,
    t_range: [f64; 2],
    p_start: [f64; 3],
    p_end: [f64; 3],
}

fn create_edge(
    ir: &mut CadIr,
    vertices: &mut VertexCluster,
    spec: &EdgeCreateSpec<'_>,
    next_edge_ord: &mut usize,
    edges_meta: &mut Vec<EdgeBuildMeta>,
) -> Result<usize, CodecError> {
    let start_vtx = vertices.intern(spec.p_start, ir)?;
    let end_vtx = vertices.intern(spec.p_end, ir)?;
    let edge_id = EdgeId::mint(format!("slvs:geometry:edge#e{next_edge_ord:06x}"))
        .map_err(|e| CodecError::Malformed(format!("invalid edge id: {e}")))?;
    *next_edge_ord = next_edge_ord
        .checked_add(1)
        .ok_or_else(|| CodecError::Malformed("edge counter overflow".to_owned()))?;
    let param_range = if spec.curve_info.is_rational_nurbs {
        Some(spec.t_range)
    } else {
        None
    };
    let carrier = EdgeCarrier::new(Some(spec.curve_info.curve_id.clone()), param_range)
        .map_err(CodecError::malformed)?;
    ir.geometry.edges.push(Edge {
        ends: Some(EdgeEnds::new(start_vtx, end_vtx)),
        ..Edge::new(edge_id.clone(), carrier)
    });
    let idx = edges_meta.len();
    edges_meta.push(EdgeBuildMeta {
        edge_id,
        curve_handle: spec.curve_info.handle,
        coedges: Vec::new(),
    });
    Ok(idx)
}

fn lower_curve_record(idx: usize, rec: &CurveRecord) -> Result<(LoweredCurve, Curve), String> {
    let handle = rec
        .handle
        .ok_or_else(|| format!("curve[{idx}] missing handle"))?;
    if rec.malformed_count > 0 {
        return Err(format!(
            "curve {handle:08x} has {} malformed control/point row(s)",
            rec.malformed_count
        ));
    }
    let is_exact = rec
        .is_exact
        .ok_or_else(|| format!("curve {handle:08x} missing is_exact flag"))?;
    let curve_id = CurveId::mint(format!("slvs:geometry:curve#c{handle:08x}_{idx}"))
        .map_err(|e| format!("invalid curve id: {e}"))?;

    if is_exact {
        let degree = rec
            .degree
            .ok_or_else(|| format!("curve {handle:08x} missing degree"))?;
        if degree == 0 || degree > MAX_BEZIER_DEGREE {
            return Err(format!("curve {handle:08x} unsupported degree {degree}"));
        }
        let expected = usize::try_from(degree)
            .ok()
            .and_then(|d| d.checked_add(1))
            .ok_or_else(|| format!("curve {handle:08x} degree overflow"))?;
        if rec.ctrl_count != expected || rec.ctrls.len() != expected {
            return Err(format!(
                "curve {handle:08x} expected {expected} CCtrl row(s), got {}",
                rec.ctrls.len()
            ));
        }
        let mut slots: Vec<Option<([f64; 3], f64)>> = (0..expected).map(|_| None).collect();
        for ctrl in &rec.ctrls {
            let ci = usize::try_from(ctrl.i)
                .map_err(|_| format!("curve {handle:08x} CCtrl index overflow"))?;
            let Some(slot) = slots.get_mut(ci) else {
                return Err(format!("curve {handle:08x} invalid CCtrl index {}", ctrl.i));
            };
            if slot.is_some() {
                return Err(format!(
                    "curve {handle:08x} duplicate CCtrl index {}",
                    ctrl.i
                ));
            }
            if ctrl.weight <= 0.0 || !ctrl.weight.is_finite() {
                return Err(format!("curve {handle:08x} non-positive weight"));
            }
            *slot = Some((ctrl.pos, ctrl.weight));
        }
        let mut positions = Vec::new();
        let mut weights = Vec::new();
        let mut all_unit = true;
        for slot in slots {
            let (p, w) = slot.ok_or_else(|| format!("curve {handle:08x} missing CCtrl index"))?;
            if (w - 1.0).abs() > UNIT_WEIGHT_TOL {
                all_unit = false;
            }
            positions.push(p);
            weights.push(w);
        }
        let points: Vec<Point3> = positions
            .iter()
            .map(|p| Point3::new(p[0], p[1], p[2]))
            .collect();
        let knots = clamped_bezier_knots(expected);
        let weight_opt = (!all_unit).then_some(weights.clone());
        let poles = NurbsPoles::from_lanes(points, weight_opt)
            .map_err(|e| format!("curve {handle:08x} invalid poles: {e}"))?;
        let nurbs = NurbsCurve::new(degree, knots, poles, false)
            .map_err(|e| format!("curve {handle:08x} invalid NURBS: {e}"))?;
        let p_start = *positions
            .first()
            .ok_or_else(|| format!("curve {handle:08x} has no control points"))?;
        let p_end = *positions
            .last()
            .ok_or_else(|| format!("curve {handle:08x} has no control points"))?;
        let deg_usize = usize::try_from(degree).unwrap_or(1);
        let info = LoweredCurve {
            handle,
            curve_id: curve_id.clone(),
            kind: LoweredCurveKind::Bezier {
                degree: deg_usize,
                positions,
                weights,
            },
            p_start,
            p_end,
            t_domain: [0.0, 1.0],
            is_rational_nurbs: true,
        };
        let curve = Curve {
            parameter_range: IncreasingParameterInterval::new([0.0, 1.0]),
            ..Curve::new(
                curve_id,
                CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)),
            )
        };
        Ok((info, curve))
    } else {
        if rec.point_count < 2 || rec.points.len() != rec.point_count {
            return Err(format!(
                "curve {handle:08x} polyline requires at least 2 valid CurvePt rows"
            ));
        }
        let pts: Vec<[f64; 3]> = rec.points.iter().map(|p| p.pos).collect();
        let finite_pts: Vec<Point3> = pts.iter().map(|p| Point3::new(p[0], p[1], p[2])).collect();
        let non_empty_pts = NonEmptyMembers::try_from(finite_pts)
            .map_err(|_| format!("curve {handle:08x} polyline requires points"))?;
        let polyline = PolylineCurve::new(
            PolylineSamples::Unparameterized {
                points: non_empty_pts,
            },
            0.0,
        )
        .map_err(|e| format!("curve {handle:08x} invalid polyline: {e}"))?;
        let p_start = *pts
            .first()
            .ok_or_else(|| format!("curve {handle:08x} has no polyline points"))?;
        let p_end = *pts
            .last()
            .ok_or_else(|| format!("curve {handle:08x} has no polyline points"))?;
        let info = LoweredCurve {
            handle,
            curve_id: curve_id.clone(),
            kind: LoweredCurveKind::Polyline { points: pts },
            p_start,
            p_end,
            t_domain: [0.0, 1.0],
            is_rational_nurbs: false,
        };
        let curve = Curve::new(
            curve_id,
            CurveGeometry::Solved(SolvedCurveGeometry::Polyline(polyline)),
        );
        Ok((info, curve))
    }
}

type CtrlSlot = Option<([f64; 3], f64)>;

fn lower_surface_patch(
    rec: &SurfaceRecord,
) -> Result<(u32, LoweredSurfacePatch, NurbsSurface), String> {
    let handle = rec
        .handle
        .ok_or_else(|| "surface missing handle".to_owned())?;
    if rec.malformed_count > 0 {
        return Err(format!(
            "surface {handle:08x} has {} malformed SCtrl/TrimBy row(s)",
            rec.malformed_count
        ));
    }
    let deg_m = rec
        .deg_m
        .ok_or_else(|| format!("surface {handle:08x} missing deg_m"))?;
    let deg_n = rec
        .deg_n
        .ok_or_else(|| format!("surface {handle:08x} missing deg_n"))?;
    if deg_m == 0 || deg_n == 0 || deg_m > MAX_BEZIER_DEGREE || deg_n > MAX_BEZIER_DEGREE {
        return Err(format!(
            "surface {handle:08x} unsupported degree ({deg_m}, {deg_n})"
        ));
    }
    let nu = usize::try_from(deg_m)
        .ok()
        .and_then(|d| d.checked_add(1))
        .ok_or_else(|| format!("surface {handle:08x} deg_m overflow"))?;
    let nv = usize::try_from(deg_n)
        .ok()
        .and_then(|d| d.checked_add(1))
        .ok_or_else(|| format!("surface {handle:08x} deg_n overflow"))?;
    let expected = nu
        .checked_mul(nv)
        .ok_or_else(|| format!("surface {handle:08x} control grid overflow"))?;
    if rec.ctrl_count != expected || rec.ctrls.len() != expected {
        return Err(format!(
            "surface {handle:08x} expected {expected} SCtrl row(s), got {}",
            rec.ctrls.len()
        ));
    }

    let mut grid: Vec<Vec<CtrlSlot>> = (0..nu).map(|_| (0..nv).map(|_| None).collect()).collect();
    for ctrl in &rec.ctrls {
        let i = usize::try_from(ctrl.i)
            .map_err(|_| format!("surface {handle:08x} SCtrl i overflow"))?;
        let j = usize::try_from(ctrl.j)
            .map_err(|_| format!("surface {handle:08x} SCtrl j overflow"))?;
        let Some(slot) = grid.get_mut(i).and_then(|r| r.get_mut(j)) else {
            return Err(format!(
                "surface {handle:08x} invalid SCtrl ({}, {})",
                ctrl.i, ctrl.j
            ));
        };
        if slot.is_some() {
            return Err(format!(
                "surface {handle:08x} duplicate SCtrl ({}, {})",
                ctrl.i, ctrl.j
            ));
        }
        if ctrl.weight <= 0.0 || !ctrl.weight.is_finite() {
            return Err(format!("surface {handle:08x} non-positive weight"));
        }
        *slot = Some((ctrl.pos, ctrl.weight));
    }

    let mut positions = Vec::new();
    let mut point_grid = Vec::new();
    let mut weights = Vec::new();
    let mut all_unit = true;
    let mut bmin = [f64::INFINITY; 3];
    let mut bmax = [f64::NEG_INFINITY; 3];
    for row in grid {
        let mut p_row = Vec::new();
        let mut pt_row = Vec::new();
        let mut w_row = Vec::new();
        for slot in row {
            let (p, w) = slot.ok_or_else(|| format!("surface {handle:08x} missing SCtrl entry"))?;
            if (w - 1.0).abs() > UNIT_WEIGHT_TOL {
                all_unit = false;
            }
            bmin = [bmin[0].min(p[0]), bmin[1].min(p[1]), bmin[2].min(p[2])];
            bmax = [bmax[0].max(p[0]), bmax[1].max(p[1]), bmax[2].max(p[2])];
            p_row.push(p);
            pt_row.push(Point3::new(p[0], p[1], p[2]));
            w_row.push(w);
        }
        positions.push(p_row);
        point_grid.push(pt_row);
        weights.push(w_row);
    }

    let u_knots = clamped_bezier_knots(nu);
    let v_knots = clamped_bezier_knots(nv);
    let weight_opt = (!all_unit).then_some(weights.clone());
    let pole_grid = NurbsPoleGrid::from_lanes(point_grid, weight_opt)
        .map_err(|e| format!("surface {handle:08x} invalid pole grid: {e}"))?;
    let nurbs = NurbsSurface::new(
        NurbsSurfaceAxis::new(deg_m, u_knots, false),
        NurbsSurfaceAxis::new(deg_n, v_knots, false),
        pole_grid,
        false,
    )
    .map_err(|e| format!("surface {handle:08x} invalid NURBS: {e}"))?;

    let bbox_diag = dist3(bmin, bmax).max(1.0);
    let patch = LoweredSurfacePatch {
        deg_m: usize::try_from(deg_m).unwrap_or(1),
        deg_n: usize::try_from(deg_n).unwrap_or(1),
        positions,
        weights,
        bbox_diag,
    };
    Ok((handle, patch, nurbs))
}

fn build_surface_loops(
    patch: &LoweredSurfacePatch,
    trims: &[SurfaceTrim],
    curves: &BTreeMap<u32, (LoweredCurve, Curve)>,
) -> Result<Vec<PreparedLoop>, String> {
    if trims.is_empty() {
        return Err("no TrimBy loop segments".to_owned());
    }
    let tol_3d = (1.0e-3 * patch.bbox_diag).max(1.0e-4);
    let mut segs = Vec::new();

    for trim in trims {
        let curve = &curves
            .get(&trim.curve_handle)
            .ok_or_else(|| format!("TrimBy references unknown curve {:08x}", trim.curve_handle))?
            .0;

        let d_s0 = dist3(trim.start, curve.p_start);
        let d_s1 = dist3(trim.start, curve.p_end);
        let d_f0 = dist3(trim.finish, curve.p_start);
        let d_f1 = dist3(trim.finish, curve.p_end);

        let (sense, is_full_curve, t_range, p_start, p_end) = if d_s0 <= tol_3d && d_f1 <= tol_3d {
            let s = if trim.backwards {
                Sense::Reversed
            } else {
                Sense::Forward
            };
            let (ps, pf) = if s == Sense::Forward {
                (curve.p_start, curve.p_end)
            } else {
                (curve.p_end, curve.p_start)
            };
            (s, true, curve.t_domain, ps, pf)
        } else if d_s1 <= tol_3d && d_f0 <= tol_3d {
            let s = if trim.backwards {
                Sense::Forward
            } else {
                Sense::Reversed
            };
            let (ps, pf) = if s == Sense::Forward {
                (curve.p_start, curve.p_end)
            } else {
                (curve.p_end, curve.p_start)
            };
            (s, true, curve.t_domain, ps, pf)
        } else {
            // Partial trim: locate parameters closest to start and finish along the curve.
            let ts = project_point_on_curve(curve, trim.start);
            let tf = project_point_on_curve(curve, trim.finish);
            if dist3(curve.eval(ts), trim.start) > tol_3d
                || dist3(curve.eval(tf), trim.finish) > tol_3d
            {
                return Err(format!(
                    "TrimBy endpoints for curve {:08x} do not lie on curve",
                    trim.curve_handle
                ));
            }
            let (t_lo, t_hi) = if ts <= tf { (ts, tf) } else { (tf, ts) };
            if t_hi - t_lo <= MIN_TRIM_INTERVAL {
                return Err(format!(
                    "TrimBy interval for curve {:08x} is degenerate",
                    trim.curve_handle
                ));
            }
            let natural_rev = ts > tf;
            let s = if natural_rev ^ trim.backwards {
                Sense::Reversed
            } else {
                Sense::Forward
            };
            let (ps, pf) = if s == Sense::Forward {
                (curve.eval(t_lo), curve.eval(t_hi))
            } else {
                (curve.eval(t_hi), curve.eval(t_lo))
            };
            (s, false, [t_lo, t_hi], ps, pf)
        };

        let [t_lo, t_hi] = t_range;
        let denom = f64_from_index(CURVE_SAMPLE_STEPS).unwrap_or(1.0);
        let mut uv_samples = Vec::new();
        let mut seed = None;
        for step in 0..=CURVE_SAMPLE_STEPS {
            let u = f64_from_index(step).unwrap_or(0.0) / denom;
            let frac = if sense == Sense::Forward { u } else { 1.0 - u };
            let t = t_lo + (t_hi - t_lo) * frac;
            let pt = if step == 0 {
                p_start
            } else if step == CURVE_SAMPLE_STEPS {
                p_end
            } else {
                curve.eval(t)
            };
            let (uv, residual) = patch.project_point(pt, seed);
            if residual > tol_3d {
                return Err(format!(
                    "TrimBy curve {:08x} deviates from surface by {residual:.4e}",
                    trim.curve_handle
                ));
            }
            seed = Some(uv);
            uv_samples.push(uv);
        }

        segs.push(PreparedTrimSeg {
            curve_handle: trim.curve_handle,
            is_full_curve,
            sense,
            p_start,
            p_end,
            t_range,
            uv_samples,
            chords: uv_chords(patch, curve, t_range, sense),
        });
    }

    // Chain segments into closed loops by matching p_end to p_start.
    let mut loops = Vec::new();
    let mut seg_slots: Vec<Option<PreparedTrimSeg>> = segs.into_iter().map(Some).collect();

    while let Some(start_idx) = seg_slots.iter().position(Option::is_some) {
        let first = seg_slots
            .get_mut(start_idx)
            .and_then(Option::take)
            .ok_or_else(|| "internal trim chain error".to_owned())?;
        let loop_start_pt = first.p_start;
        let mut cur_end_pt = first.p_end;
        let mut chain = vec![first];

        loop {
            if dist3(cur_end_pt, loop_start_pt) <= tol_3d && chain.len() >= 2 {
                break;
            }
            let mut next_match = None;
            let mut best_d = tol_3d;
            for (cand_idx, slot) in seg_slots.iter().enumerate() {
                let Some(cand) = slot.as_ref() else {
                    continue;
                };
                let d_fwd = dist3(cur_end_pt, cand.p_start);
                if d_fwd <= best_d {
                    best_d = d_fwd;
                    next_match = Some((cand_idx, false));
                }
                let d_rev = dist3(cur_end_pt, cand.p_end);
                if d_rev < best_d {
                    best_d = d_rev;
                    next_match = Some((cand_idx, true));
                }
            }
            let Some((chosen_idx, needs_rev)) = next_match else {
                if dist3(cur_end_pt, loop_start_pt) <= tol_3d && chain.len() == 1 {
                    break;
                }
                return Err("TrimBy segments do not form closed loop(s)".to_owned());
            };
            let mut next_seg = seg_slots
                .get_mut(chosen_idx)
                .and_then(Option::take)
                .ok_or_else(|| "internal trim chain error".to_owned())?;
            if needs_rev {
                next_seg = next_seg.reversed();
            }
            cur_end_pt = next_seg.p_end;
            chain.push(next_seg);
        }

        // Verify UV closure and compute signed UV area.
        let mut uv_polygon = Vec::new();
        for i in 0..chain.len() {
            let next_i = i
                .checked_add(1)
                .map_or(0, |v| if v == chain.len() { 0 } else { v });
            let Some(seg_i) = chain.get(i) else {
                return Err("trim loop index out of range".to_owned());
            };
            let Some(seg_next) = chain.get(next_i) else {
                return Err("trim loop next index out of range".to_owned());
            };
            let seg_end_uv = *seg_i
                .uv_samples
                .last()
                .ok_or_else(|| "empty trim uv samples".to_owned())?;
            let next_start_uv = *seg_next
                .uv_samples
                .first()
                .ok_or_else(|| "empty trim uv samples".to_owned())?;
            if uv_dist(seg_end_uv, next_start_uv) > 1.0e-2 {
                return Err("TrimBy loop is discontinuous in UV space".to_owned());
            }
            let sample_count = seg_i.uv_samples.len();
            if let Some(prefix_len) = sample_count.checked_sub(1) {
                if prefix_len > 0 {
                    if let Some(prefix) = seg_i.uv_samples.get(..prefix_len) {
                        uv_polygon.extend_from_slice(prefix);
                    }
                }
            }
        }
        let area = signed_polygon_area_uv(&uv_polygon);
        if area.abs() <= MIN_UV_AREA {
            return Err("TrimBy loop has near-zero UV area".to_owned());
        }
        let chords = chain
            .iter()
            .map(|segment| segment.chords.clone())
            .collect::<Option<Vec<_>>>()
            .map(|runs| ChordLoop::new(&runs));
        if chords
            .as_ref()
            .is_some_and(|chords| chords.crosses_itself(PCURVE_LINEAR_UV_TOL))
        {
            return Err("TrimBy loop crosses itself".to_owned());
        }
        loops.push(PreparedLoop {
            chords,
            segments: chain,
            uv_polygon,
            signed_area: area,
        });
    }

    Ok(loops)
}

/// The chords of `curve` over `t_range` in the parameters of `patch`, in the
/// direction of `sense`. Only an affine patch keeps the form of a curve, and
/// only a Bezier curve states it between its points.
fn uv_chords(
    patch: &LoweredSurfacePatch,
    curve: &LoweredCurve,
    t_range: [f64; 2],
    sense: Sense,
) -> Option<(Vec<Point2>, f64)> {
    let LoweredCurveKind::Bezier {
        degree,
        positions,
        weights,
    } = &curve.kind
    else {
        return None;
    };
    let [origin, along_u, along_v, across] =
        [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]].map(|[u, v]| patch.eval(u, v).0);
    let difference =
        |to: [f64; 3], from: [f64; 3]| [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let (a, b) = (difference(along_u, origin), difference(along_v, origin));
    let opposite = [along_u[0] + b[0], along_u[1] + b[1], along_u[2] + b[2]];
    let mut pole_weights = patch.weights.iter().flatten();
    let first_weight = *pole_weights.next()?;
    if patch.deg_m != 1
        || patch.deg_n != 1
        || dist3(across, opposite) > EPS_AFFINE * patch.bbox_diag.max(1.0)
        || pole_weights.any(|&weight| weight != first_weight)
    {
        return None;
    }
    let (aa, ab, bb) = (dot(a, a), dot(a, b), dot(b, b));
    let determinant = aa * bb - ab * ab;
    let poles: Vec<Point2> = positions
        .iter()
        .map(|&position| {
            let offset = difference(position, origin);
            let (pa, pb) = (dot(offset, a), dot(offset, b));
            Point2::new(
                (pa * bb - pb * ab) / determinant,
                (pb * aa - pa * ab) / determinant,
            )
        })
        .collect();
    let order = degree.checked_add(1)?;
    let knots: Vec<f64> = [0.0, 1.0]
        .into_iter()
        .flat_map(|knot| (0..order).map(move |_| knot))
        .collect();
    let pcurve = PcurveNurbs::from_lanes(
        u32::try_from(*degree).ok()?,
        knots,
        poles,
        Some(weights.clone()),
        false,
    )
    .ok()?;
    PlanarSpans::build(&pcurve)?.chord_run(
        Some(t_range),
        CHORD_ERROR,
        MAX_SEGMENT_CHORDS,
        sense == Sense::Reversed,
    )
}

/// The outer trim loop of a face and a point in it.
struct ClassifiedLoops {
    outer: usize,
    interior_uv: [f64; 2],
    /// A hole of the face lies inside another of its holes.
    hole_in_hole: bool,
}

/// The loop of the largest area where each other loop starts inside it and no
/// two loops are proved to cross.
fn classify_loops(loops: &[PreparedLoop]) -> Option<ClassifiedLoops> {
    let cross = |first: usize, second: usize| {
        let chords = |at: usize| loops.get(at)?.chords.as_ref();
        chords(first)
            .zip(chords(second))
            .is_some_and(|(chords, others)| chords.crosses(others, PCURVE_LINEAR_UV_TOL))
    };
    let holds = |outer: usize, inner: usize| {
        loops
            .get(outer)
            .zip(loops.get(inner).and_then(|inner| inner.uv_polygon.first()))
            .is_some_and(|(outer, &first)| encloses(outer.uv_polygon.iter().copied(), first))
    };
    let areas: Vec<f64> = loops.iter().map(|lp| lp.signed_area).collect();
    let Ok(outer) = outer_of_all(
        &areas,
        |inner, outer| Ok::<_, Infallible>(holds(outer, inner) && !cross(inner, outer)),
        |first, second| Ok(cross(first, second)),
    );
    let outer = outer?;
    let holes = || (0..loops.len()).filter(|&at| at != outer);
    Some(ClassifiedLoops {
        outer,
        interior_uv: mean_uv(&loops.get(outer)?.uv_polygon),
        hole_in_hole: holes()
            .any(|first| holes().any(|other| other != first && holds(first, other))),
    })
}

fn build_pcurve_nurbs(uv_samples: &[[f64; 2]]) -> Result<PcurveNurbs, CodecError> {
    if uv_samples.len() < 2 {
        return Err(CodecError::Malformed(
            "pcurve requires at least two UV samples".to_owned(),
        ));
    }
    let first = *uv_samples.first().ok_or_else(|| {
        CodecError::Malformed("pcurve requires at least two UV samples".to_owned())
    })?;
    let last = *uv_samples.last().ok_or_else(|| {
        CodecError::Malformed("pcurve requires at least two UV samples".to_owned())
    })?;
    let is_linear = uv_samples
        .iter()
        .all(|&pt| point_to_segment_dist_uv(pt, first, last) <= PCURVE_LINEAR_UV_TOL);

    let (pts, knots): (Vec<FinitePoint2>, Vec<f64>) = if is_linear {
        let p0 = FinitePoint2::new(Point2::new(first[0], first[1]))
            .ok_or_else(|| CodecError::Malformed("non-finite pcurve point".to_owned()))?;
        let p1 = FinitePoint2::new(Point2::new(last[0], last[1]))
            .ok_or_else(|| CodecError::Malformed("non-finite pcurve point".to_owned()))?;
        (vec![p0, p1], vec![0.0, 0.0, 1.0, 1.0])
    } else {
        let n = uv_samples.len();
        let denom = f64_from_index(n.checked_sub(1).unwrap_or(1)).unwrap_or(1.0);
        let mut pts = Vec::new();
        for &[u, v] in uv_samples {
            pts.push(
                FinitePoint2::new(Point2::new(u, v))
                    .ok_or_else(|| CodecError::Malformed("non-finite pcurve point".to_owned()))?,
            );
        }
        let mut knots = Vec::new();
        knots.push(0.0);
        for i in 0..n {
            knots.push(f64_from_index(i).unwrap_or(0.0) / denom);
        }
        knots.push(1.0);
        (pts, knots)
    };

    let knot_vec = KnotVector::new(knots)
        .map_err(|e| CodecError::Malformed(format!("invalid pcurve knots: {e}")))?;
    let poles = cadmpeg_ir::geometry::nurbs::NurbsPoles::from_finite_lanes(pts, None)
        .map_err(|e| CodecError::Malformed(format!("invalid pcurve poles: {e}")))?;
    PcurveNurbs::new(1, knot_vec, poles, false)
        .map_err(|e| CodecError::Malformed(format!("invalid pcurve: {e}")))
}

fn flip_face_orientation(ir: &mut CadIr, face_id: &FaceId) {
    let Some(face) = ir.geometry.faces.iter_mut().find(|f| &f.id == face_id) else {
        return;
    };
    face.sense = flip_sense(face.sense);
    let loop_ids: Vec<LoopId> = face.loops.stated().cloned().collect();
    let mut coedge_ids_to_flip = Vec::new();
    for lp_id in &loop_ids {
        if let Some(lp) = ir.geometry.loops.iter_mut().find(|l| &l.id == lp_id) {
            if let LoopBoundary::Ring(ref ring) = lp.boundary {
                let mut rev_coedges: Vec<CoedgeId> = ring.coedges().to_vec();
                rev_coedges.reverse();
                coedge_ids_to_flip.extend(rev_coedges.iter().cloned());
                let vertex_uses = ring.vertex_uses().to_vec();
                if let Ok(new_ring) = LoopRing::new(rev_coedges, vertex_uses) {
                    lp.boundary = LoopBoundary::Ring(new_ring);
                }
            }
        }
    }
    for cid in &coedge_ids_to_flip {
        if let Some(coedge) = ir.geometry.coedges.iter_mut().find(|c| &c.id == cid) {
            coedge.sense = flip_sense(coedge.sense);
            coedge.pcurves.reverse();
            for pcu in &mut coedge.pcurves {
                if let Some(range) = pcu.parameter_range {
                    let [a, b] = range.endpoints();
                    if let Ok(swapped) = DirectedParameterRange::new([b, a]) {
                        pcu.parameter_range = Some(swapped);
                    }
                }
            }
        }
    }
}

fn compute_shell_signed_volume(
    ir: &CadIr,
    face_metas: &[FaceBuildMeta],
    member_indices: &[usize],
    edges_meta: &[EdgeBuildMeta],
    curves: &BTreeMap<u32, (LoweredCurve, Curve)>,
) -> Option<f64> {
    let edge_curve_map: BTreeMap<&EdgeId, u32> = edges_meta
        .iter()
        .map(|em| (&em.edge_id, em.curve_handle))
        .collect();
    let mut volume = ShellVolume::default();
    for &f_idx in member_indices {
        let fm = face_metas.get(f_idx)?;
        let (inside_arr, _, _) = fm.patch.eval(fm.interior_uv[0], fm.interior_uv[1]);
        let inside = Point3::new(inside_arr[0], inside_arr[1], inside_arr[2]);
        let mut rings = Vec::new();
        for lp_id in &fm.loop_ids {
            let lp = ir.geometry.loops.iter().find(|l| &l.id == lp_id)?;
            let mut ring_pts = Vec::new();
            for cid in lp.coedges() {
                let co = ir.geometry.coedges.iter().find(|c| &c.id == cid)?;
                let curve_handle = *edge_curve_map.get(&co.edge)?;
                let curve = &curves.get(&curve_handle)?.0;
                let steps = 4usize;
                let denom = f64_from_index(steps).unwrap_or(1.0);
                for s in 0..steps {
                    let u = f64_from_index(s).unwrap_or(0.0) / denom;
                    let t = if co.sense == Sense::Forward {
                        u
                    } else {
                        1.0 - u
                    };
                    let pt = curve.eval(t);
                    ring_pts.push(Point3::new(pt[0], pt[1], pt[2]));
                }
            }
            if ring_pts.len() < 3 {
                return None;
            }
            rings.push(ring_pts);
        }
        volume.add_face(&rings, Some(inside))?;
    }
    volume.signed()
}

fn flip_sense(sense: Sense) -> Sense {
    match sense {
        Sense::Forward => Sense::Reversed,
        Sense::Reversed => Sense::Forward,
    }
}

fn clamped_bezier_knots(ctrl_count: usize) -> Vec<f64> {
    let mut knots = Vec::new();
    knots.extend((0..ctrl_count).map(|_| 0.0));
    knots.extend((0..ctrl_count).map(|_| 1.0));
    knots
}

fn bernstein(deg: usize, i: usize, t: f64) -> f64 {
    let om = 1.0 - t;
    match (deg, i) {
        (1, 0) => om,
        (1, 1) => t,
        (2, 0) => om * om,
        (2, 1) => 2.0 * om * t,
        (2, 2) => t * t,
        _ => 0.0,
    }
}

fn bernstein_deriv(deg: usize, i: usize, t: f64) -> f64 {
    match (deg, i) {
        (1, 0) => -1.0,
        (1, 1) => 1.0,
        (2, 0) => -2.0 * (1.0 - t),
        (2, 1) => 2.0 * (1.0 - 2.0 * t),
        (2, 2) => 2.0 * t,
        _ => 0.0,
    }
}

fn eval_bezier_curve(degree: usize, positions: &[[f64; 3]], weights: &[f64], t: f64) -> [f64; 3] {
    let mut num = [0.0; 3];
    let mut den = 0.0;
    let count = degree.checked_add(1).unwrap_or(degree);
    for (i, (pos, &weight)) in positions.iter().zip(weights.iter()).enumerate().take(count) {
        let bw = bernstein(degree, i, t) * weight;
        num[0] += bw * pos[0];
        num[1] += bw * pos[1];
        num[2] += bw * pos[2];
        den += bw;
    }
    if den.abs() <= 1.0e-15 {
        positions.first().copied().unwrap_or([0.0; 3])
    } else {
        [num[0] / den, num[1] / den, num[2] / den]
    }
}

fn eval_polyline(points: &[[f64; 3]], param: f64) -> [f64; 3] {
    let Some(first) = points.first().copied() else {
        return [0.0; 3];
    };
    let Some(last) = points.last().copied() else {
        return first;
    };
    let Some(last_idx) = points.len().checked_sub(1) else {
        return first;
    };
    if last_idx == 0 || param <= 0.0 {
        return first;
    }
    if param >= 1.0 {
        return last;
    }
    let seg_f = param * f64_from_index(last_idx).unwrap_or(1.0);
    let mut idx = 0usize;
    while idx < last_idx {
        let next_f = f64_from_index(idx.checked_add(1).unwrap_or(last_idx)).unwrap_or(1.0);
        if seg_f <= next_f {
            break;
        }
        idx = idx.checked_add(1).unwrap_or(last_idx);
    }
    let i_f = f64_from_index(idx).unwrap_or(0.0);
    let alpha = (seg_f - i_f).clamp(0.0, 1.0);
    let start_pt = points.get(idx).copied().unwrap_or(first);
    let end_pt = points
        .get(idx.checked_add(1).unwrap_or(last_idx).min(last_idx))
        .copied()
        .unwrap_or(last);
    [
        start_pt[0] + alpha * (end_pt[0] - start_pt[0]),
        start_pt[1] + alpha * (end_pt[1] - start_pt[1]),
        start_pt[2] + alpha * (end_pt[2] - start_pt[2]),
    ]
}

fn project_point_on_curve(curve: &LoweredCurve, target: [f64; 3]) -> f64 {
    let samples = 64usize;
    let denom = f64_from_index(samples).unwrap_or(1.0);
    let mut best_t = 0.0;
    let mut best_d = dist3(curve.eval(0.0), target);
    for i in 1..=samples {
        let t = f64_from_index(i).unwrap_or(0.0) / denom;
        let d = dist3(curve.eval(t), target);
        if d < best_d {
            best_d = d;
            best_t = t;
        }
    }
    let mut lo = (best_t - 1.0 / denom).max(0.0);
    let mut hi = (best_t + 1.0 / denom).min(1.0);
    for _ in 0..24 {
        let m1 = lo + (hi - lo) / 3.0;
        let m2 = hi - (hi - lo) / 3.0;
        if dist3(curve.eval(m1), target) < dist3(curve.eval(m2), target) {
            hi = m2;
        } else {
            lo = m1;
        }
    }
    0.5 * (lo + hi)
}

fn eval_bezier_surface_with_partials(
    deg_m: usize,
    deg_n: usize,
    positions: &[Vec<[f64; 3]>],
    weights: &[Vec<f64>],
    u: f64,
    v: f64,
) -> ([f64; 3], [f64; 3], [f64; 3]) {
    let mut num = [0.0; 3];
    let mut dnum_u = [0.0; 3];
    let mut dnum_v = [0.0; 3];
    let mut den = 0.0;
    let mut dden_u = 0.0;
    let mut dden_v = 0.0;

    for i in 0..=deg_m {
        let bu = bernstein(deg_m, i, u);
        let dbu = bernstein_deriv(deg_m, i, u);
        let (Some(p_row), Some(w_row)) = (positions.get(i), weights.get(i)) else {
            continue;
        };
        for j in 0..=deg_n {
            let bv = bernstein(deg_n, j, v);
            let dbv = bernstein_deriv(deg_n, j, v);
            let (Some(&p), Some(&w)) = (p_row.get(j), w_row.get(j)) else {
                continue;
            };
            let bw = bu * bv * w;
            let bw_u = dbu * bv * w;
            let bw_v = bu * dbv * w;
            num[0] += bw * p[0];
            num[1] += bw * p[1];
            num[2] += bw * p[2];
            dnum_u[0] += bw_u * p[0];
            dnum_u[1] += bw_u * p[1];
            dnum_u[2] += bw_u * p[2];
            dnum_v[0] += bw_v * p[0];
            dnum_v[1] += bw_v * p[1];
            dnum_v[2] += bw_v * p[2];
            den += bw;
            dden_u += bw_u;
            dden_v += bw_v;
        }
    }
    if den.abs() <= 1.0e-15 {
        let fallback = positions
            .first()
            .and_then(|row| row.first().copied())
            .unwrap_or([0.0; 3]);
        return (fallback, [0.0; 3], [0.0; 3]);
    }
    let pt = [num[0] / den, num[1] / den, num[2] / den];
    let du = [
        (dnum_u[0] - pt[0] * dden_u) / den,
        (dnum_u[1] - pt[1] * dden_u) / den,
        (dnum_u[2] - pt[2] * dden_u) / den,
    ];
    let dv = [
        (dnum_v[0] - pt[0] * dden_v) / den,
        (dnum_v[1] - pt[1] * dden_v) / den,
        (dnum_v[2] - pt[2] * dden_v) / den,
    ];
    (pt, du, dv)
}

fn signed_polygon_area_uv(poly: &[[f64; 2]]) -> f64 {
    let n = poly.len();
    if n < 3 {
        return 0.0;
    }
    let mut sum = 0.0;
    for i in 0..n {
        let next = i.checked_add(1).map_or(0, |v| if v == n { 0 } else { v });
        if let (Some(&[xi, yi]), Some(&[xn, yn])) = (poly.get(i), poly.get(next)) {
            sum += xi * yn - xn * yi;
        }
    }
    0.5 * sum
}

fn mean_uv(poly: &[[f64; 2]]) -> [f64; 2] {
    if poly.is_empty() {
        return [0.5, 0.5];
    }
    let mut su = 0.0;
    let mut sv = 0.0;
    for p in poly {
        su += p[0];
        sv += p[1];
    }
    let n = f64_from_index(poly.len()).unwrap_or(1.0);
    [su / n, sv / n]
}

fn point_to_segment_dist_uv(pt: [f64; 2], seg_start: [f64; 2], seg_end: [f64; 2]) -> f64 {
    let dx = seg_end[0] - seg_start[0];
    let dy = seg_end[1] - seg_start[1];
    let len2 = dx * dx + dy * dy;
    let param = if len2 <= 1.0e-24 {
        0.0
    } else {
        (((pt[0] - seg_start[0]) * dx + (pt[1] - seg_start[1]) * dy) / len2).clamp(0.0, 1.0)
    };
    let proj = [seg_start[0] + param * dx, seg_start[1] + param * dy];
    uv_dist(pt, proj)
}

fn uv_dist(a: [f64; 2], b: [f64; 2]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

fn dist3(a: [f64; 3], b: [f64; 3]) -> f64 {
    norm3([a[0] - b[0], a[1] - b[1], a[2] - b[2]])
}

fn norm3(v: [f64; 3]) -> f64 {
    dot3(v, v).sqrt()
}

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
