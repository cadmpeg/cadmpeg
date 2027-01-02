// SPDX-License-Identifier: Apache-2.0
//! Clean-room DIN 66301-2 (`VDA-FS 2.0`) trimmed `FACE` loop reconstruction
//! from `CONS` parameter-space curves (`VDA-01`) and `TOP` face-adjacency
//! stitching / shell closure (`VDA-02`).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_ir::design::regions::nesting::outer_of_all;
use cadmpeg_ir::numeric::planar::encloses;
use cadmpeg_ir::numeric::planar::rings::ChordLoop;
use std::collections::{BTreeMap, BTreeSet};
use std::convert::Infallible;

use cadmpeg_core::convert::f64_from_index;
use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::disjoint_set;
use cadmpeg_ir::eval::decode::{nurbs_curve_point_at, nurbs_surface_point};
use cadmpeg_ir::geometry::nurbs::crossings::PlanarSpans;
use cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain;
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbs};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PointId, RegionId, ShellId, SurfaceId,
    VertexId,
};
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{DirectedParameterRange, FinitePoint3, PositiveLength, PositiveReal};
use cadmpeg_ir::topology::shell_volume::{mean_and_spread, ShellVolume};
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary,
    LoopRing, PcurveUse, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use crate::ids;
use crate::loss::VdaLossCode;
use crate::parser::{ConsCurvePartner, FaceLoopSegment, TopPair, VdaEntity, VdaEntityRecord};
use crate::polynomial::{self, PolyConsSegment, PolyCurveSegment, SurfEvalRef};

const LOOP_SAMPLE_STEPS: usize = 16;
/// The chords by which a loop is tested for a crossing leave their curve by at
/// most this part of the parameter span of the surface.
const CHORD_ERROR: f64 = 1.0e-4;
// resource-cap: MAX_SEGMENT_CHORDS = 4
const MAX_SEGMENT_CHORDS: usize = 4096;
const EDGE_VOLUME_STEPS: usize = 4;
const EPS_PARAM_MATCH: f64 = 1.0e-5;
const EPS_MIN_INTERVAL: f64 = 1.0e-12;
const EPS_MIN_AREA: f64 = 1.0e-12;
const TARGET_COMPOSE_TOL_SCALE: f64 = 0.05;
const TARGET_COMPOSE_TOL_MIN: f64 = 1.0e-6;
const TARGET_COMPOSE_TOL_MAX: f64 = 1.0e-4;
const EPS_PARTNER_SAMPLES: [f64; 5] = [0.0, 0.25, 0.5, 0.75, 1.0];

pub(crate) struct ConsEntry<'a> {
    pub(crate) surf_name: &'a str,
    pub(crate) partner: Option<&'a ConsCurvePartner>,
    pub(crate) knots: &'a [f64],
    pub(crate) segments: &'a [PolyConsSegment],
}

pub(crate) struct CurveEntry<'a> {
    pub(crate) knots: &'a [f64],
    pub(crate) segments: &'a [PolyCurveSegment],
}

pub(crate) struct TrimmedFaceInput<'a> {
    pub(crate) face_record: &'a VdaEntityRecord,
    pub(crate) surf_name: &'a str,
    pub(crate) surf_ref: &'a SurfEvalRef<'a>,
    pub(crate) loops: &'a [Vec<FaceLoopSegment>],
    pub(crate) cons_by_name: &'a BTreeMap<String, ConsEntry<'a>>,
    pub(crate) curve_by_name: &'a BTreeMap<String, CurveEntry<'a>>,
    pub(crate) pre_transform: Option<Transform>,
    pub(crate) body_ord: usize,
    pub(crate) tolerance: f64,
}

#[derive(Debug, Clone)]
pub(crate) struct TrimmedCoedgeInfo {
    pub(crate) cons_name: String,
    pub(crate) t_min: f64,
    pub(crate) t_max: f64,
    pub(crate) coedge_id: CoedgeId,
    pub(crate) edge_id: EdgeId,
    pub(crate) mid_pt: Point3,
}

#[derive(Debug, Clone)]
pub(crate) struct TrimmedFaceInfo {
    pub(crate) face_name: String,
    pub(crate) face_id: FaceId,
    pub(crate) body_id: BodyId,
    pub(crate) region_id: RegionId,
    pub(crate) shell_id: ShellId,
    pub(crate) surface_id: SurfaceId,
    pub(crate) loop_ids: Vec<LoopId>,
    pub(crate) interior_uv: [f64; 2],
    /// A hole of the face lies inside another of its holes.
    pub(crate) hole_in_hole: bool,
    pub(crate) coedges: Vec<TrimmedCoedgeInfo>,
}

struct PreparedSegment {
    cons_name: String,
    t_start: f64,
    t_end: f64,
    t_min: f64,
    t_max: f64,
    pcurve: PcurveNurbs,
    uv_start: [f64; 2],
    uv_end: [f64; 2],
    p_start: Point3,
    p_end: Point3,
    p_mid: Point3,
    uv_samples: Vec<[f64; 2]>,
}

impl PreparedSegment {
    fn reversed(mut self) -> Self {
        std::mem::swap(&mut self.t_start, &mut self.t_end);
        std::mem::swap(&mut self.uv_start, &mut self.uv_end);
        std::mem::swap(&mut self.p_start, &mut self.p_end);
        self.uv_samples.reverse();
        self
    }
}

struct PreparedLoop {
    segments: Vec<PreparedSegment>,
    signed_area: f64,
    polygon_uv: Vec<Point2>,
    /// The loop as chords, by which a crossing is proved. `None` where a
    /// segment has no such form.
    chords: Option<ChordLoop>,
    /// The widest gap that closes the loop.
    contact: f64,
}

impl PreparedLoop {
    fn reverse(&mut self) {
        self.segments.reverse();
        for seg in &mut self.segments {
            let owned = std::mem::replace(
                seg,
                PreparedSegment {
                    cons_name: String::new(),
                    t_start: 0.0,
                    t_end: 0.0,
                    t_min: 0.0,
                    t_max: 0.0,
                    pcurve: seg.pcurve.clone(),
                    uv_start: [0.0, 0.0],
                    uv_end: [0.0, 0.0],
                    p_start: Point3::new(0.0, 0.0, 0.0),
                    p_end: Point3::new(0.0, 0.0, 0.0),
                    p_mid: Point3::new(0.0, 0.0, 0.0),
                    uv_samples: Vec::new(),
                },
            );
            *seg = owned.reversed();
        }
        self.polygon_uv.reverse();
        self.signed_area = -self.signed_area;
    }
}

fn transform_point(tf: Option<Transform>, p: Point3) -> Point3 {
    match tf {
        Some(t) => {
            let r = t.rows();
            Point3::new(
                r[0][0] * p.x + r[0][1] * p.y + r[0][2] * p.z + r[0][3],
                r[1][0] * p.x + r[1][1] * p.y + r[1][2] * p.z + r[1][3],
                r[2][0] * p.x + r[2][1] * p.y + r[2][2] * p.z + r[2][3],
            )
        }
        None => p,
    }
}

fn signed_polygon_area_uv(poly: &[[f64; 2]]) -> f64 {
    let n = poly.len();
    if n < 3 {
        return 0.0;
    }
    let mut sum = 0.0_f64;
    for i in 0..n {
        let next = i.checked_add(1).map_or(0, |v| if v == n { 0 } else { v });
        if let (Some(&[xi, yi]), Some(&[xn, yn])) = (poly.get(i), poly.get(next)) {
            sum += xi * yn - xn * yi;
        }
    }
    0.5 * sum
}

fn mean_uv(poly: &[Point2]) -> [f64; 2] {
    if poly.is_empty() {
        return [0.0, 0.0];
    }
    let mut su = 0.0;
    let mut sv = 0.0;
    for p in poly {
        su += p.u;
        sv += p.v;
    }
    let count = f64_from_index(poly.len()).unwrap_or(1.0);
    [su / count, sv / count]
}

fn uv_distance(a: [f64; 2], b: [f64; 2]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

fn validate_and_prepare_loops(input: &TrimmedFaceInput<'_>) -> Result<Vec<PreparedLoop>, String> {
    if input.loops.is_empty() {
        return Err("FACE declares no trimming loops".to_owned());
    }
    let surf = input.surf_ref;
    let u_lo = *surf
        .u_knots
        .first()
        .ok_or_else(|| "surface u_knots empty".to_owned())?;
    let u_hi = *surf
        .u_knots
        .get(surf.nu)
        .ok_or_else(|| "surface u_knots missing upper bound".to_owned())?;
    let v_lo = *surf
        .v_knots
        .first()
        .ok_or_else(|| "surface v_knots empty".to_owned())?;
    let v_hi = *surf
        .v_knots
        .get(surf.nv)
        .ok_or_else(|| "surface v_knots missing upper bound".to_owned())?;
    let uv_bounds = [[u_lo, u_hi], [v_lo, v_hi]];
    let uv_span = (u_hi - u_lo).max(v_hi - v_lo).max(1.0);
    let uv_domain_tol = 1.0e-5 * uv_span;
    let uv_close_tol = (1.0e-4 * uv_span).max(1.0e-5);
    let p3_close_tol = input.tolerance.max(1.0e-4);

    let mut prepared_loops = Vec::new();
    for (lp_idx, loop_segs) in input.loops.iter().enumerate() {
        if loop_segs.is_empty() {
            return Err(format!("loop {lp_idx} is empty"));
        }
        let mut prepared = Vec::new();
        let mut runs = Some(Vec::new());
        for seg_spec in loop_segs {
            let cons = input
                .cons_by_name
                .get(&seg_spec.cons_name)
                .ok_or_else(|| format!("unknown CONS '{}'", seg_spec.cons_name))?;
            if cons.surf_name != input.surf_name {
                return Err(format!(
                    "CONS '{}' belongs to SURF '{}', not '{}'",
                    seg_spec.cons_name, cons.surf_name, input.surf_name
                ));
            }
            if !seg_spec.t_start.is_finite() || !seg_spec.t_end.is_finite() {
                return Err(format!(
                    "CONS '{}' has non-finite trim interval",
                    seg_spec.cons_name
                ));
            }
            let t_span = (seg_spec.t_end - seg_spec.t_start).abs();
            if t_span <= EPS_MIN_INTERVAL {
                return Err(format!(
                    "CONS '{}' has degenerate trim interval",
                    seg_spec.cons_name
                ));
            }
            let t_min = seg_spec.t_start.min(seg_spec.t_end);
            let t_max = seg_spec.t_start.max(seg_spec.t_end);
            let pcurve = polynomial::cons_to_nurbs_trimmed(
                cons.knots,
                cons.segments,
                t_min,
                t_max,
                uv_bounds,
                uv_domain_tol,
            )?;

            let (uv_start, _) =
                polynomial::eval_cons_and_deriv(cons.knots, cons.segments, seg_spec.t_start)?;
            let (uv_end, _) =
                polynomial::eval_cons_and_deriv(cons.knots, cons.segments, seg_spec.t_end)?;
            let t_mid = seg_spec.t_start.midpoint(seg_spec.t_end);
            let (uv_mid, _) = polynomial::eval_cons_and_deriv(cons.knots, cons.segments, t_mid)?;
            let (p_start, _, _) =
                polynomial::eval_surf_and_partials(surf, uv_start[0], uv_start[1])?;
            let (p_end, _, _) = polynomial::eval_surf_and_partials(surf, uv_end[0], uv_end[1])?;
            let (p_mid, _, _) = polynomial::eval_surf_and_partials(surf, uv_mid[0], uv_mid[1])?;

            let mut uv_samples = Vec::new();
            let denom = f64_from_index(LOOP_SAMPLE_STEPS).unwrap_or(1.0);
            for step in 0..LOOP_SAMPLE_STEPS {
                let step = f64_from_index(step).unwrap_or(0.0);
                let parameter =
                    seg_spec.t_start + (seg_spec.t_end - seg_spec.t_start) * (step / denom);
                let (uv, _) =
                    polynomial::eval_cons_and_deriv(cons.knots, cons.segments, parameter)?;
                uv_samples.push(uv);
            }

            let run = PlanarSpans::build(&pcurve).and_then(|spans| {
                spans.chord_run(
                    None,
                    CHORD_ERROR * uv_span,
                    MAX_SEGMENT_CHORDS,
                    seg_spec.t_start > seg_spec.t_end,
                )
            });
            match (&mut runs, run) {
                (Some(runs), Some(run)) => runs.push(run),
                _ => runs = None,
            }

            prepared.push(PreparedSegment {
                cons_name: seg_spec.cons_name.clone(),
                t_start: seg_spec.t_start,
                t_end: seg_spec.t_end,
                t_min,
                t_max,
                pcurve,
                uv_start,
                uv_end,
                p_start,
                p_end,
                p_mid,
                uv_samples,
            });
        }

        // Verify loop closure in both UV and 3D space.
        let count = prepared.len();
        for i in 0..count {
            let next_i = i
                .checked_add(1)
                .map_or(0, |v| if v == count { 0 } else { v });
            let (Some(curr_seg), Some(next_seg)) = (prepared.get(i), prepared.get(next_i)) else {
                return Err(format!("loop {lp_idx} segment index out of range"));
            };
            let uv_gap = uv_distance(curr_seg.uv_end, next_seg.uv_start);
            if uv_gap > uv_close_tol {
                return Err(format!(
                    "loop {lp_idx} is open in UV space between segment {i} and {next_i} (gap {uv_gap:.6})"
                ));
            }
            let p3_gap = curr_seg.p_end.distance(next_seg.p_start);
            if p3_gap > p3_close_tol {
                return Err(format!(
                    "loop {lp_idx} is open in 3D space between segment {i} and {next_i} (gap {p3_gap:.6})"
                ));
            }
        }

        let mut polygon_uv = Vec::new();
        for seg in &prepared {
            polygon_uv.extend_from_slice(&seg.uv_samples);
        }
        let signed_area = signed_polygon_area_uv(&polygon_uv);
        if !signed_area.is_finite() || signed_area.abs() <= EPS_MIN_AREA * uv_span * uv_span {
            return Err(format!("loop {lp_idx} has degenerate zero UV area"));
        }
        let polygon_uv: Vec<Point2> = polygon_uv.into_iter().map(Point2::from).collect();
        let chords = runs.map(|runs| ChordLoop::new(&runs));
        if chords
            .as_ref()
            .is_some_and(|chords| chords.crosses_itself(uv_close_tol))
        {
            return Err(format!("loop {lp_idx} crosses itself"));
        }
        prepared_loops.push(PreparedLoop {
            segments: prepared,
            signed_area,
            polygon_uv,
            chords,
            contact: uv_close_tol,
        });
    }

    Ok(prepared_loops)
}

fn try_partner_3d_curve(
    cons: &ConsEntry<'_>,
    curve_by_name: &BTreeMap<String, CurveEntry<'_>>,
    surf: &SurfEvalRef<'_>,
    t_start: f64,
    t_end: f64,
    tolerance: f64,
) -> Option<(cadmpeg_ir::geometry::nurbs::NurbsCurve, [f64; 2])> {
    let partner = cons.partner?;
    let curve = curve_by_name.get(&partner.curve_name)?;
    let c_lo = *cons.knots.first()?;
    let c_hi = *cons.knots.get(cons.segments.len())?;
    let c_span = c_hi - c_lo;
    if !c_span.is_finite() || c_span <= EPS_MIN_INTERVAL {
        return None;
    }
    let s_start = partner.s1 + ((t_start - c_lo) / c_span) * (partner.s2 - partner.s1);
    let s_end = partner.s1 + ((t_end - c_lo) / c_span) * (partner.s2 - partner.s1);
    if !s_start.is_finite() || !s_end.is_finite() || (s_end - s_start).abs() <= EPS_MIN_INTERVAL {
        return None;
    }

    // Verify partner 3D curve matches S(u(t), v(t)) across sample points.
    for frac in EPS_PARTNER_SAMPLES {
        let t = t_start + (t_end - t_start) * frac;
        let s = s_start + (s_end - s_start) * frac;
        let (uv, _) = polynomial::eval_cons_and_deriv(cons.knots, cons.segments, t).ok()?;
        let (ps, _, _) = polynomial::eval_surf_and_partials(surf, uv[0], uv[1]).ok()?;
        let pc = polynomial::eval_curve_point(curve.knots, curve.segments, s, surf.scale).ok()?;
        if ps.distance(pc) > tolerance {
            return None;
        }
    }

    let reverse = s_end < s_start;
    let s_min = s_start.min(s_end);
    let s_max = s_start.max(s_end);
    polynomial::curve_to_nurbs_trimmed(
        curve.knots,
        curve.segments,
        s_min,
        s_max,
        reverse,
        surf.scale,
        tolerance,
    )
    .ok()
}

fn flip_sense(sense: Sense) -> Sense {
    match sense {
        Sense::Forward => Sense::Reversed,
        Sense::Reversed => Sense::Forward,
    }
}

fn transform_nurbs_surface(
    mut nurbs: cadmpeg_ir::geometry::nurbs::NurbsSurface,
    tf: Transform,
) -> Result<cadmpeg_ir::geometry::nurbs::NurbsSurface, String> {
    nurbs.try_map_control_points(|_, p| {
        let mapped = transform_point(Some(tf), p.get());
        FinitePoint3::new(mapped).ok_or_else(|| "transformed surface pole is non-finite".to_owned())
    })?;
    Ok(nurbs)
}

fn transform_nurbs_curve(
    mut nurbs: cadmpeg_ir::geometry::nurbs::NurbsCurve,
    tf: Transform,
) -> Result<cadmpeg_ir::geometry::nurbs::NurbsCurve, String> {
    nurbs.try_map_control_points(|_, p| {
        let mapped = transform_point(Some(tf), p.get());
        FinitePoint3::new(mapped).ok_or_else(|| "transformed curve pole is non-finite".to_owned())
    })?;
    Ok(nurbs)
}

/// Attempt to reconstruct a trimmed CADIR `Face` (with outer/inner loops,
/// 2D `Pcurve`s, 3D `Curve`s, `Edge`s, `Coedge`s, and shared corner `Vertex`es)
/// from a DIN 66301-2 `FACE` entity.
pub(crate) fn try_lower_trimmed_face(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    input: &TrimmedFaceInput<'_>,
) -> Result<Result<TrimmedFaceInfo, String>, CodecError> {
    let surf_conv = match polynomial::surf_to_nurbs(
        input.surf_ref.u_knots,
        input.surf_ref.v_knots,
        input.surf_ref.nu,
        input.surf_ref.nv,
        input.surf_ref.patches,
        input.surf_ref.scale,
        input.tolerance,
    ) {
        Ok(conv) => conv,
        Err(err) => return Ok(Err(err)),
    };
    if surf_conv.discontinuous_seams > 0 || surf_conv.surfaces.len() != 1 {
        return Ok(Err(
            "underlying SURF has discontinuous patch seams".to_owned()
        ));
    }
    let mut prepared_loops = match validate_and_prepare_loops(input) {
        Ok(lps) => lps,
        Err(err) => return Ok(Err(err)),
    };

    // The outer loop has the largest |signed area|. Each other loop starts
    // inside it, and no two loops are proved to cross.
    let cross = |first: usize, second: usize| {
        let of = |at: usize| {
            let prepared = prepared_loops.get(at)?;
            Some((prepared.chords.as_ref()?, prepared.contact))
        };
        of(first)
            .zip(of(second))
            .is_some_and(|((chords, contact), (others, _))| chords.crosses(others, contact))
    };
    let holds = |outer: usize, inner: usize| {
        prepared_loops
            .get(outer)
            .zip(
                prepared_loops
                    .get(inner)
                    .and_then(|inner| inner.polygon_uv.first()),
            )
            .is_some_and(|(outer, &first)| encloses(outer.polygon_uv.iter().copied(), first))
    };
    let areas: Vec<f64> = prepared_loops.iter().map(|lp| lp.signed_area).collect();
    let Ok(outer) = outer_of_all(
        &areas,
        |inner, outer| Ok::<_, Infallible>(holds(outer, inner) && !cross(inner, outer)),
        |first, second| Ok(cross(first, second)),
    );
    let Some(outer_idx) = outer else {
        return Ok(Err(
            "the loops are not one outer loop with holes inside it, or two loops cross".to_owned(),
        ));
    };
    let holes = || (0..areas.len()).filter(|&at| at != outer_idx);
    let hole_in_hole =
        holes().any(|outer| holes().any(|inner| inner != outer && holds(outer, inner)));

    // Orient outer loop CCW (signed area > 0) and inner loops CW (< 0).
    for (idx, lp) in prepared_loops.iter_mut().enumerate() {
        if idx == outer_idx {
            if lp.signed_area < 0.0 {
                lp.reverse();
            }
        } else if lp.signed_area > 0.0 {
            lp.reverse();
        }
    }

    // Build 3D edge curves (partner CURVE when valid, else adaptive Hermite composition).
    let target_tol = (input.tolerance * TARGET_COMPOSE_TOL_SCALE)
        .clamp(TARGET_COMPOSE_TOL_MIN, TARGET_COMPOSE_TOL_MAX);
    let mut built_curves: Vec<Vec<(cadmpeg_ir::geometry::nurbs::NurbsCurve, [f64; 2])>> =
        Vec::new();
    for lp in &prepared_loops {
        let mut loop_curves = Vec::new();
        for seg in &lp.segments {
            let Some(cons) = input.cons_by_name.get(&seg.cons_name) else {
                return Ok(Err(format!("missing CONS '{}'", seg.cons_name)));
            };
            let built = if let Some(partner_curve) = try_partner_3d_curve(
                cons,
                input.curve_by_name,
                input.surf_ref,
                seg.t_start,
                seg.t_end,
                input.tolerance,
            ) {
                partner_curve
            } else {
                match polynomial::compose_cons_on_surf_to_nurbs(
                    input.surf_ref,
                    cons.knots,
                    cons.segments,
                    seg.t_start,
                    seg.t_end,
                    target_tol,
                    input.tolerance,
                ) {
                    Ok(c) => c,
                    Err(err) => return Ok(Err(err)),
                }
            };
            let final_curve = if let Some(tf) = input.pre_transform {
                match transform_nurbs_curve(built.0, tf) {
                    Ok(c) => (c, built.1),
                    Err(err) => return Ok(Err(err)),
                }
            } else {
                built
            };
            loop_curves.push(final_curve);
        }
        built_curves.push(loop_curves);
    }

    let Some(raw_surface) = surf_conv.surfaces.into_iter().next() else {
        return Ok(Err("missing reconstructed surface".to_owned()));
    };
    let final_surface = if let Some(tf) = input.pre_transform {
        match transform_nurbs_surface(raw_surface, tf) {
            Ok(s) => s,
            Err(err) => return Ok(Err(err)),
        }
    } else {
        raw_surface
    };

    let body_ord = input.body_ord;
    let body_id = ids::body(body_ord, "")?;
    let region_id = ids::region(body_ord, "")?;
    let shell_id = ids::shell(body_ord, "")?;
    let surf_id = ids::surface(body_ord, "trim")?;
    let face_id = ids::face(body_ord, "trim")?;

    let mut total_segs = 0_usize;
    for lp in &prepared_loops {
        total_segs = total_segs
            .checked_add(lp.segments.len())
            .ok_or_else(|| CodecError::malformed("VDA trimmed face segment count overflow"))?;
    }
    let charge = total_segs
        .checked_mul(7)
        .and_then(|v| v.checked_add(5))
        .ok_or_else(|| CodecError::malformed("VDA trimmed face charge overflow"))?;
    ctx.charge_entities(u64_from_index(charge), "vda_trimmed_face")?;

    let mut loop_ids = Vec::new();
    let mut outer_loop_id: Option<LoopId> = None;
    let mut inner_loop_ids = Vec::new();
    let mut coedge_infos = Vec::new();
    let mut global_seg_ord = 0_usize;

    let interior_uv = prepared_loops
        .get(outer_idx)
        .map_or([0.0, 0.0], |lp| mean_uv(&lp.polygon_uv));

    for (lp_idx, (lp, lp_curves)) in prepared_loops.into_iter().zip(built_curves).enumerate() {
        let lp_ord = body_ord
            .checked_mul(1024)
            .and_then(|v| v.checked_add(lp_idx))
            .ok_or_else(|| CodecError::malformed("VDA loop ordinal overflow"))?;
        let loop_id = ids::loop_id(lp_ord, "loop")?;
        let seg_count = lp.segments.len();

        // Create shared corner vertices for this loop.
        let mut corner_vtx_ids = Vec::new();
        for i in 0..seg_count {
            let prev_i = if i == 0 {
                seg_count
                    .checked_sub(1)
                    .ok_or_else(|| CodecError::malformed("VDA loop has zero segments"))?
            } else {
                i.checked_sub(1)
                    .ok_or_else(|| CodecError::malformed("VDA loop index underflow"))?
            };
            let (Some(prev_seg), Some(curr_seg)) = (lp.segments.get(prev_i), lp.segments.get(i))
            else {
                return Err(CodecError::malformed("VDA loop segment index out of range"));
            };
            let a = transform_point(input.pre_transform, prev_seg.p_end);
            let b = transform_point(input.pre_transform, curr_seg.p_start);
            let avg = Point3::new(0.5 * (a.x + b.x), 0.5 * (a.y + b.y), 0.5 * (a.z + b.z));
            let Some(fp) = FinitePoint3::new(avg) else {
                return Ok(Err("corner vertex is non-finite".to_owned()));
            };
            let vtx_ord = body_ord
                .checked_mul(65536)
                .and_then(|v| v.checked_add(global_seg_ord))
                .and_then(|v| v.checked_add(i))
                .ok_or_else(|| CodecError::malformed("VDA vertex ordinal overflow"))?;
            let pt_id = ids::point(vtx_ord, "trim")?;
            let vtx_id = ids::vertex(vtx_ord, "trim")?;
            ir.geometry.points.push(Point::new(pt_id.clone(), fp, None));
            ir.geometry
                .vertices
                .push(Vertex::new(vtx_id.clone(), pt_id));
            corner_vtx_ids.push(vtx_id);
        }

        let mut coedge_ids = Vec::new();
        for (i, (seg, (nurbs_3d, range_3d))) in lp.segments.into_iter().zip(lp_curves).enumerate() {
            let seg_ord = body_ord
                .checked_mul(65536)
                .and_then(|v| v.checked_add(global_seg_ord))
                .ok_or_else(|| CodecError::malformed("VDA segment ordinal overflow"))?;
            global_seg_ord = global_seg_ord
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("VDA segment counter overflow"))?;

            let curve_id = ids::curve(seg_ord, "trim")?;
            let edge_id = ids::edge(seg_ord, "trim")?;
            let pcurve_id = ids::pcurve(seg_ord, "trim")?;
            let coedge_id = ids::coedge(seg_ord, "trim")?;

            let start_vtx = corner_vtx_ids
                .get(i)
                .cloned()
                .ok_or_else(|| CodecError::malformed("VDA corner vertex missing"))?;
            let next_i = i
                .checked_add(1)
                .map_or(0, |v| if v == seg_count { 0 } else { v });
            let end_vtx = corner_vtx_ids
                .get(next_i)
                .cloned()
                .ok_or_else(|| CodecError::malformed("VDA corner vertex missing"))?;

            ir.geometry.curves.push(Curve {
                source_object: Some(ids::source_object(
                    input.face_record.ordinal,
                    &input.face_record.name,
                )?),
                ..Curve::new(
                    curve_id.clone(),
                    CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs_3d)),
                )
            });
            ir.geometry.edges.push(Edge {
                ends: Some(EdgeEnds::new(start_vtx, end_vtx)),
                ..Edge::new(
                    edge_id.clone(),
                    EdgeCarrier::new(Some(curve_id), Some(range_3d))
                        .map_err(CodecError::malformed)?,
                )
            });
            ir.geometry.pcurves.push(Pcurve {
                id: pcurve_id.clone(),
                geometry: PcurveGeometry::Nurbs { nurbs: seg.pcurve },
                metadata: PcurveMetadata::default(),
            });
            let against = seg.t_end < seg.t_start;
            let pcurve_use = PcurveUse::over(pcurve_id, [seg.t_min, seg.t_max], against)
                .map_err(|err| CodecError::malformed(format!("invalid pcurve range: {err}")))?;
            ir.geometry.coedges.push(Coedge {
                pcurves: vec![pcurve_use],
                ..Coedge::new(
                    coedge_id.clone(),
                    loop_id.clone(),
                    edge_id.clone(),
                    coedge_id.clone(),
                    Sense::Forward,
                )
            });
            coedge_ids.push(coedge_id.clone());
            coedge_infos.push(TrimmedCoedgeInfo {
                cons_name: seg.cons_name,
                t_min: seg.t_min,
                t_max: seg.t_max,
                coedge_id,
                edge_id,
                mid_pt: transform_point(input.pre_transform, seg.p_mid),
            });
        }

        let ring = LoopRing::new(coedge_ids, Vec::new())
            .map_err(|err| CodecError::malformed(format!("invalid loop ring: {err}")))?;
        ir.geometry.loops.push(Loop {
            id: loop_id.clone(),
            face: face_id.clone(),
            boundary: LoopBoundary::Ring(ring),
        });
        loop_ids.push(loop_id.clone());
        if lp_idx == outer_idx {
            outer_loop_id = Some(loop_id);
        } else {
            inner_loop_ids.push(loop_id);
        }
    }

    let Some(outer) = outer_loop_id else {
        return Ok(Err("missing outer loop".to_owned()));
    };

    ir.geometry.surfaces.push(Surface {
        source_object: Some(ids::source_object(
            input.face_record.ordinal,
            &input.face_record.name,
        )?),
        ..Surface::new(
            surf_id.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(final_surface)),
        )
    });
    ir.geometry.faces.push(Face {
        name: Some(input.face_record.name.clone()),
        ..Face::new(
            face_id.clone(),
            shell_id.clone(),
            surf_id.clone(),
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
    let mut body = Body::new(body_id.clone(), BodyKind::Sheet);
    body.name = Some(input.face_record.name.clone());
    ir.geometry.bodies.push(body);

    Ok(Ok(TrimmedFaceInfo {
        face_name: input.face_record.name.clone(),
        face_id,
        body_id,
        region_id,
        shell_id,
        surface_id: surf_id,
        loop_ids,
        interior_uv,
        hole_in_hole,
        coedges: coedge_infos,
    }))
}

fn find_matching_coedge(
    face: &TrimmedFaceInfo,
    cons_name: &str,
    t_a: f64,
    t_b: f64,
) -> Option<usize> {
    let t_min = t_a.min(t_b);
    let t_max = t_a.max(t_b);
    let span = (t_max - t_min).max(1.0);
    let tol = EPS_PARAM_MATCH * span;
    face.coedges.iter().position(|c| {
        c.cons_name == cons_name && (c.t_min - t_min).abs() <= tol && (c.t_max - t_max).abs() <= tol
    })
}

fn vertex_position(ir: &CadIr, vtx_id: &VertexId) -> Option<Point3> {
    let vtx = ir.geometry.vertices.iter().find(|v| &v.id == vtx_id)?;
    let pt = ir.geometry.points.iter().find(|p| p.id == vtx.point)?;
    Some(pt.position().get())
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

fn sample_edge_points(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    edge_id: &EdgeId,
    sense: Sense,
) -> Result<Option<Vec<Point3>>, CodecError> {
    let Some(edge) = ir.geometry.edges.iter().find(|e| &e.id == edge_id) else {
        return Ok(None);
    };
    let Some(ends) = edge.ends.as_ref() else {
        return Ok(None);
    };
    let (start_vtx, _) = ends.along(sense);
    let Some(p_start) = vertex_position(ir, start_vtx) else {
        return Ok(None);
    };
    let mut pts = Vec::new();
    pts.push(p_start);
    if let Some(curve_id) = edge.curve() {
        if let Some(curve) = ir.geometry.curves.iter().find(|c| &c.id == curve_id) {
            if let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(ref nurbs)) = curve.geometry {
                let range = edge
                    .param_range()
                    .map(cadmpeg_ir::scalar::FiniteVector::get)
                    .or_else(|| {
                        nurbs_curve_parameter_domain(nurbs)
                            .map(cadmpeg_ir::scalar::IncreasingParameterInterval::endpoints)
                    });
                if let Some([t0, t1]) = range {
                    let [ta, tb] = sense.along([t0, t1]);
                    let denom = f64_from_index(EDGE_VOLUME_STEPS).unwrap_or(1.0);
                    for step in 1..EDGE_VOLUME_STEPS {
                        let frac = f64_from_index(step).unwrap_or(0.0) / denom;
                        let t = ta + (tb - ta) * frac;
                        match nurbs_curve_point_at(ctx, nurbs, t) {
                            Ok(pt) => pts.push(pt.get()),
                            Err(failure) => {
                                failure.non_finite().map(|_| ())?;
                            }
                        }
                    }
                }
            }
        }
    }
    Ok(Some(pts))
}

fn compute_shell_signed_volume(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    faces: &[&TrimmedFaceInfo],
) -> Result<Option<f64>, CodecError> {
    let mut volume = ShellVolume::default();
    for tf in faces {
        let mut inside = None;
        if let Some(surface) = ir.geometry.surfaces.iter().find(|s| s.id == tf.surface_id) {
            if let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) = &surface.geometry
            {
                match nurbs_surface_point(ctx, nurbs, tf.interior_uv[0], tf.interior_uv[1]) {
                    Ok(pt) => inside = Some(pt.get()),
                    Err(failure) => {
                        failure.non_finite().map(|_| ())?;
                    }
                }
            }
        }
        let mut rings = Vec::new();
        for lp_id in &tf.loop_ids {
            let Some(lp) = ir.geometry.loops.iter().find(|l| &l.id == lp_id) else {
                return Ok(None);
            };
            let mut ring_pts = Vec::new();
            for cid in lp.coedges() {
                let Some(coedge) = ir.geometry.coedges.iter().find(|c| &c.id == cid) else {
                    return Ok(None);
                };
                match sample_edge_points(ctx, ir, &coedge.edge, coedge.sense)? {
                    Some(mut seg_pts) => ring_pts.append(&mut seg_pts),
                    None => return Ok(None),
                }
            }
            if ring_pts.len() < 3 {
                return Ok(None);
            }
            rings.push(ring_pts);
        }
        if volume.add_face(&rings, inside).is_none() {
            return Ok(None);
        }
    }
    Ok(volume.signed())
}

struct TopStitchOutcome {
    pair_ref: (usize, usize, usize, usize),
    reverse_second: bool,
    keep_edge_id: EdgeId,
    drop_edge_id: EdgeId,
    vertex_merges: [(VertexId, VertexId); 2],
}

pub(crate) struct TopStitchInput<'a> {
    pub(crate) top_records: &'a [&'a VdaEntityRecord],
    pub(crate) trimmed_faces: &'a [TrimmedFaceInfo],
    pub(crate) scale: f64,
    pub(crate) tolerance: f64,
}

/// Stitch valid DIN 66301-2 `TOP` records across reconstructed trimmed `FACE`s,
/// unifying shared edges and vertices, linking radial coedge twins, grouping
/// connected faces into shells, propagating consistent orientation, and
/// promoting closed manifold shells with positive enclosed volume to
/// `BodyKind::Solid`.
pub(crate) fn stitch_top_records(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
    input: &TopStitchInput<'_>,
    bodies_by_name: &mut BTreeMap<String, Vec<BodyId>>,
) -> Result<(), CodecError> {
    let TopStitchInput {
        top_records,
        trimmed_faces,
        scale,
        tolerance,
    } = *input;
    if top_records.is_empty() {
        return Ok(());
    }
    let face_idx_by_name: BTreeMap<&str, usize> = trimmed_faces
        .iter()
        .enumerate()
        .map(|(i, tf)| (tf.face_name.as_str(), i))
        .collect();

    let mut used_coedges: BTreeSet<(usize, usize)> = BTreeSet::new();
    let mut stitched: Vec<TopStitchOutcome> = Vec::new();
    let mut face_parents: Vec<usize> = (0..trimmed_faces.len()).collect();

    // Build edge lookup index for fast endpoint checks.
    let edge_ends_map: BTreeMap<EdgeId, EdgeEnds> = ir
        .geometry
        .edges
        .iter()
        .filter_map(|e| e.ends.clone().map(|ends| (e.id.clone(), ends)))
        .collect();

    for rec in top_records {
        let VdaEntity::Top { pair, refs } = &rec.kind else {
            continue;
        };
        let Some(TopPair {
            face1,
            cons1,
            t1_start,
            t1_end,
            face2,
            cons2,
            t2_start,
            t2_end,
            tol,
        }) = pair
        else {
            losses.push(VdaLossCode::TopAdjacencyNotTransferred.note(format!(
                "TOP '{}' referencing {} entity/entities does not match standard 8/9-parameter pair form",
                rec.name,
                refs.len()
            )));
            continue;
        };
        if face1 == face2 {
            losses.push(VdaLossCode::TopAdjacencyNotTransferred.note(format!(
                "TOP '{}' references the same face '{face1}' on both sides",
                rec.name
            )));
            continue;
        }
        let (Some(&f1_idx), Some(&f2_idx)) = (
            face_idx_by_name.get(face1.as_str()),
            face_idx_by_name.get(face2.as_str()),
        ) else {
            losses.push(VdaLossCode::TopAdjacencyNotTransferred.note(format!(
                "TOP '{}' references untrimmed or unknown face ('{face1}', '{face2}')",
                rec.name
            )));
            continue;
        };
        let (Some(f1), Some(f2)) = (trimmed_faces.get(f1_idx), trimmed_faces.get(f2_idx)) else {
            continue;
        };
        let (Some(c1_idx), Some(c2_idx)) = (
            find_matching_coedge(f1, cons1, *t1_start, *t1_end),
            find_matching_coedge(f2, cons2, *t2_start, *t2_end),
        ) else {
            losses.push(VdaLossCode::TopAdjacencyNotTransferred.note(format!(
                "TOP '{}' could not resolve matching CONS intervals ('{face1}.{cons1}', '{face2}.{cons2}')",
                rec.name
            )));
            continue;
        };
        if used_coedges.contains(&(f1_idx, c1_idx)) || used_coedges.contains(&(f2_idx, c2_idx)) {
            losses.push(VdaLossCode::TopAdjacencyNotTransferred.note(format!(
                "TOP '{}' creates a non-manifold join on an already-stitched edge",
                rec.name
            )));
            continue;
        }
        let (Some(c1), Some(c2)) = (f1.coedges.get(c1_idx), f2.coedges.get(c2_idx)) else {
            continue;
        };
        let (Some(e1), Some(e2)) = (
            edge_ends_map.get(&c1.edge_id),
            edge_ends_map.get(&c2.edge_id),
        ) else {
            losses.push(
                VdaLossCode::TopAdjacencyNotTransferred
                    .note(format!("TOP '{}' references vertexless edge", rec.name)),
            );
            continue;
        };
        let (Some(a0), Some(a1), Some(b0), Some(b1)) = (
            vertex_position(ir, &e1.start),
            vertex_position(ir, &e1.end),
            vertex_position(ir, &e2.start),
            vertex_position(ir, &e2.end),
        ) else {
            losses.push(VdaLossCode::TopAdjacencyNotTransferred.note(format!(
                "TOP '{}' missing corner vertex positions",
                rec.name
            )));
            continue;
        };

        let top_tol = tol.map_or(tolerance, |t| (t * scale).max(tolerance));
        let mid_gap = c1.mid_pt.distance(c2.mid_pt);
        let anti_gap = a0.distance(b1).max(a1.distance(b0));
        let para_gap = a0.distance(b0).max(a1.distance(b1));

        let (reverse_second, vertex_merges) = if mid_gap <= top_tol && anti_gap <= top_tol {
            (
                true,
                [
                    (e1.start.clone(), e2.end.clone()),
                    (e1.end.clone(), e2.start.clone()),
                ],
            )
        } else if mid_gap <= top_tol && para_gap <= top_tol {
            (
                false,
                [
                    (e1.start.clone(), e2.start.clone()),
                    (e1.end.clone(), e2.end.clone()),
                ],
            )
        } else {
            losses.push(VdaLossCode::TopAdjacencyNotTransferred.note(format!(
                "TOP '{}' boundary gap exceeds tolerance {top_tol:.6} (mid={mid_gap:.6}, anti={anti_gap:.6}, para={para_gap:.6})",
                rec.name
            )));
            continue;
        };

        used_coedges.insert((f1_idx, c1_idx));
        used_coedges.insert((f2_idx, c2_idx));
        disjoint_set::union(&mut face_parents, f1_idx, f2_idx);
        stitched.push(TopStitchOutcome {
            pair_ref: (f1_idx, c1_idx, f2_idx, c2_idx),
            reverse_second,
            keep_edge_id: c1.edge_id.clone(),
            drop_edge_id: c2.edge_id.clone(),
            vertex_merges,
        });
    }

    if stitched.is_empty() {
        return Ok(());
    }

    // Build vertex Union-Find and canonical vertex map.
    let vtx_idx_by_id: BTreeMap<VertexId, usize> = ir
        .geometry
        .vertices
        .iter()
        .enumerate()
        .map(|(i, v)| (v.id.clone(), i))
        .collect();
    let mut vtx_parents: Vec<usize> = (0..ir.geometry.vertices.len()).collect();
    for outcome in &stitched {
        for (keep, drop) in &outcome.vertex_merges {
            if let (Some(&ki), Some(&di)) = (vtx_idx_by_id.get(keep), vtx_idx_by_id.get(drop)) {
                disjoint_set::union(&mut vtx_parents, ki, di);
            }
        }
    }
    let mut vtx_canon: BTreeMap<VertexId, VertexId> = BTreeMap::new();
    for (i, v) in ir.geometry.vertices.iter().enumerate() {
        let root = disjoint_set::root(&mut vtx_parents, i);
        if root != i {
            if let Some(root_vtx) = ir.geometry.vertices.get(root) {
                vtx_canon.insert(v.id.clone(), root_vtx.id.clone());
            }
        }
    }

    // A joined vertex lies at the mean of the corners that it joins, and
    // states the distance to the farthest one where that exceeds the
    // tolerance of the document.
    let point_slots: BTreeMap<&PointId, usize> = ir
        .geometry
        .points
        .iter()
        .enumerate()
        .map(|(slot, point)| (&point.id, slot))
        .collect();
    let mut corners: BTreeMap<usize, Vec<Point3>> = BTreeMap::new();
    let mut vertex_slots: BTreeMap<usize, usize> = BTreeMap::new();
    for (i, vertex) in ir.geometry.vertices.iter().enumerate() {
        let root = disjoint_set::root(&mut vtx_parents, i);
        if let Some(&slot) = point_slots.get(&vertex.point) {
            if let Some(pt) = ir.geometry.points.get(slot) {
                corners.entry(root).or_default().push(pt.position().get());
                if root == i {
                    vertex_slots.insert(root, slot);
                }
            }
        }
    }
    drop(point_slots);
    for (root, joined) in corners.into_iter().filter(|(_, joined)| joined.len() > 1) {
        let Some((mean, spread)) = mean_and_spread(&joined) else {
            continue;
        };
        if let (Some(&slot), Some(mean)) = (vertex_slots.get(&root), FinitePoint3::new(mean)) {
            if let Some(point) = ir.geometry.points.get_mut(slot) {
                *point = Point::new(point.id.clone(), mean, None);
            }
        }
        if spread > ir.tolerances.linear.get() {
            if let Some(vertex) = ir.geometry.vertices.get_mut(root) {
                vertex.tolerance =
                    PositiveReal::new(spread).map(PositiveLength::from_assigned_positive_real);
            }
        }
    }

    // Apply edge unification and radial twin links.
    let mut dropped_edges: BTreeSet<EdgeId> = BTreeSet::new();
    for outcome in &stitched {
        let (f1_idx, c1_idx, f2_idx, c2_idx) = outcome.pair_ref;
        let (Some(c1_id), Some(c2_id)) = (
            trimmed_faces
                .get(f1_idx)
                .and_then(|f| f.coedges.get(c1_idx))
                .map(|c| &c.coedge_id),
            trimmed_faces
                .get(f2_idx)
                .and_then(|f| f.coedges.get(c2_idx))
                .map(|c| &c.coedge_id),
        ) else {
            continue;
        };
        dropped_edges.insert(outcome.drop_edge_id.clone());

        if let Some(co1) = ir.geometry.coedges.iter_mut().find(|c| &c.id == c1_id) {
            co1.radial_next = c2_id.clone();
        }
        if let Some(co2) = ir.geometry.coedges.iter_mut().find(|c| &c.id == c2_id) {
            co2.edge = outcome.keep_edge_id.clone();
            co2.radial_next = c1_id.clone();
            if outcome.reverse_second {
                co2.sense = flip_sense(co2.sense);
            }
        }
    }

    // Rewrite vertex ids on surviving edges.
    for edge in &mut ir.geometry.edges {
        if let Some(ends) = edge.ends.as_mut() {
            if let Some(c) = vtx_canon.get(&ends.start) {
                ends.start = c.clone();
            }
            if let Some(c) = vtx_canon.get(&ends.end) {
                ends.end = c.clone();
            }
        }
    }

    // Remove dropped edges, their orphaned curves, and orphaned vertices/points.
    let mut dropped_curves: BTreeSet<CurveId> = BTreeSet::new();
    ir.geometry.edges.retain(|e| {
        if dropped_edges.contains(&e.id) {
            if let Some(cid) = e.curve() {
                dropped_curves.insert(cid.clone());
            }
            false
        } else {
            true
        }
    });
    let used_curves: BTreeSet<CurveId> = ir
        .geometry
        .edges
        .iter()
        .filter_map(|e| e.curve().cloned())
        .collect();
    ir.geometry
        .curves
        .retain(|c| !dropped_curves.contains(&c.id) || used_curves.contains(&c.id));

    let used_vertices: BTreeSet<VertexId> = ir
        .geometry
        .edges
        .iter()
        .flat_map(|e| e.vertices().cloned())
        .collect();
    let mut dropped_points: BTreeSet<PointId> = BTreeSet::new();
    ir.geometry.vertices.retain(|v| {
        if vtx_canon.contains_key(&v.id) && !used_vertices.contains(&v.id) {
            dropped_points.insert(v.point.clone());
            false
        } else {
            true
        }
    });
    let used_points: BTreeSet<PointId> = ir
        .geometry
        .vertices
        .iter()
        .map(|v| v.point.clone())
        .collect();
    ir.geometry
        .points
        .retain(|p| !dropped_points.contains(&p.id) || used_points.contains(&p.id));

    // Group connected stitched faces into components.
    let mut components: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for i in 0..trimmed_faces.len() {
        let root = disjoint_set::root(&mut face_parents, i);
        components.entry(root).or_default().push(i);
    }

    let mut dropped_bodies: BTreeSet<BodyId> = BTreeSet::new();
    let mut dropped_regions: BTreeSet<RegionId> = BTreeSet::new();
    let mut dropped_shells: BTreeSet<ShellId> = BTreeSet::new();
    let mut body_remap: BTreeMap<BodyId, BodyId> = BTreeMap::new();

    for member_indices in components.into_values() {
        if member_indices.len() <= 1 {
            continue;
        }
        let member_set: BTreeSet<usize> = member_indices.iter().copied().collect();
        let Some(&canon_idx) = member_indices.first() else {
            continue;
        };
        let Some(canon_face) = trimmed_faces.get(canon_idx) else {
            continue;
        };
        let canon_body = canon_face.body_id.clone();
        let canon_shell = canon_face.shell_id.clone();

        for &idx in &member_indices {
            let Some(tf) = trimmed_faces.get(idx) else {
                continue;
            };
            if idx != canon_idx {
                dropped_bodies.insert(tf.body_id.clone());
                body_remap.insert(tf.body_id.clone(), canon_body.clone());
                dropped_regions.insert(tf.region_id.clone());
                dropped_shells.insert(tf.shell_id.clone());
                if let Some(face) = ir.geometry.faces.iter_mut().find(|f| f.id == tf.face_id) {
                    face.shell = canon_shell.clone();
                }
            }
            bodies_by_name.insert(tf.face_name.clone(), vec![canon_body.clone()]);
        }

        // Propagate consistent orientation across stitched edges via BFS.
        let mut adj: BTreeMap<usize, Vec<(usize, CoedgeId, CoedgeId)>> = BTreeMap::new();
        for outcome in &stitched {
            let (f1, c1, f2, c2) = outcome.pair_ref;
            if member_set.contains(&f1) && member_set.contains(&f2) {
                let (Some(c1_id), Some(c2_id)) = (
                    trimmed_faces
                        .get(f1)
                        .and_then(|f| f.coedges.get(c1))
                        .map(|c| c.coedge_id.clone()),
                    trimmed_faces
                        .get(f2)
                        .and_then(|f| f.coedges.get(c2))
                        .map(|c| c.coedge_id.clone()),
                ) else {
                    continue;
                };
                adj.entry(f1)
                    .or_default()
                    .push((f2, c1_id.clone(), c2_id.clone()));
                adj.entry(f2).or_default().push((f1, c2_id, c1_id));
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

        if orientable {
            for (&f_idx, &should_flip) in member_indices.iter().zip(&flips.flipped) {
                if should_flip {
                    if let Some(tf) = trimmed_faces.get(f_idx) {
                        flip_face_orientation(ir, &tf.face_id);
                    }
                }
            }

            // Check whether every edge in the shell is 2-manifold and oppositely oriented.
            let mut edge_uses: BTreeMap<EdgeId, Vec<Sense>> = BTreeMap::new();
            for &f_idx in &member_indices {
                let Some(tf) = trimmed_faces.get(f_idx) else {
                    continue;
                };
                for lp_id in &tf.loop_ids {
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
                let comp_faces: Vec<&TrimmedFaceInfo> = member_indices
                    .iter()
                    .filter_map(|&i| trimmed_faces.get(i))
                    .collect();
                if let Some(vol) = compute_shell_signed_volume(ctx, ir, &comp_faces)? {
                    if vol < 0.0 {
                        for &f_idx in &member_indices {
                            if let Some(tf) = trimmed_faces.get(f_idx) {
                                flip_face_orientation(ir, &tf.face_id);
                            }
                        }
                    }
                    if let Some(body) = ir.geometry.bodies.iter_mut().find(|b| b.id == canon_body) {
                        body.kind = BodyKind::Solid;
                    }
                }
            }
        }
    }

    if !body_remap.is_empty() {
        for ids in bodies_by_name.values_mut() {
            for id in ids.iter_mut() {
                if let Some(canon) = body_remap.get(id) {
                    *id = canon.clone();
                }
            }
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

    Ok(())
}
