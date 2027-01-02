// SPDX-License-Identifier: Apache-2.0
//! Bounded parsers and watertight closed `CornerShadedList` tessellation
//! lowering for extended BRL-CAD v5 analytic quadric and swept primitives:
//! `ID_RPC`, `ID_RHC`, `ID_EPA`, `ID_EHY`, `ID_ETO`, and `ID_PIPE`.
//!
//! All coordinates and dimensions are big-endian IEEE-754 `f64` values in
//! millimeters.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use std::f64::consts::{PI, TAU};

use cadmpeg_core::decode::{index_from_u32, DecodeContext, View, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};
use cadmpeg_ir::tessellation::ShadedTriangle;
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::CadIr;

use crate::csg_geom::{
    frame_from_axis, frame_from_axis_ref, pt3, v_add, v_cross, v_dot, v_len, v_neg, v_norm,
    v_scale, v_sub, vec3, ANALYTIC_REL_TOL, MIN_GEOM_EPS,
};
use crate::csg_mesh::emit_shaded_tessellation;
use crate::loss::BrlcadLossCode;

/// Exact byte length of an `ID_RPC` v5 body (10 x `f64`: `V`, `H`, `B`, `r`).
pub(crate) const RPC_BODY_BYTES: usize = 80;

/// Exact byte length of an `ID_RHC` v5 body (11 x `f64`: `V`, `H`, `B`, `r`, `c`).
pub(crate) const RHC_BODY_BYTES: usize = 88;

/// Exact byte length of an `ID_EPA` v5 body (11 x `f64`: `V`, `H`, `Au`, `r1`, `r2`).
pub(crate) const EPA_BODY_BYTES: usize = 88;

/// Exact byte length of an `ID_EHY` v5 body (12 x `f64`: `V`, `H`, `Au`, `r1`, `r2`, `c`).
pub(crate) const EHY_BODY_BYTES: usize = 96;

/// Exact byte length of an `ID_ETO` v5 body (11 x `f64`: `V`, `N`, `C`, `r`, `rd`).
pub(crate) const ETO_BODY_BYTES: usize = 88;

/// Maximum control points admitted per `ID_PIPE` primitive.
// resource-cap: MAX_PIPE_POINTS = 2
pub(crate) const MAX_PIPE_POINTS: usize = 1_024;

/// Maximum swept centerline stations emitted when tessellating one `ID_PIPE`.
// resource-cap: MAX_PIPE_STATIONS = 2
const MAX_PIPE_STATIONS: usize = 4_096;

/// Byte length of one `ID_PIPE` point record (6 x `f64`).
const PIPE_POINT_BYTES: usize = 48;

#[derive(Debug, Clone, Copy)]
pub(crate) struct ParsedRpc {
    pub(crate) v: [f64; 3],
    pub(crate) h: [f64; 3],
    pub(crate) b: [f64; 3],
    pub(crate) r: f64,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ParsedRhc {
    pub(crate) v: [f64; 3],
    pub(crate) h: [f64; 3],
    pub(crate) b: [f64; 3],
    pub(crate) r: f64,
    pub(crate) c: f64,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ParsedEpa {
    pub(crate) v: [f64; 3],
    pub(crate) h: [f64; 3],
    pub(crate) au: [f64; 3],
    pub(crate) r1: f64,
    pub(crate) r2: f64,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ParsedEhy {
    pub(crate) v: [f64; 3],
    pub(crate) h: [f64; 3],
    pub(crate) au: [f64; 3],
    pub(crate) r1: f64,
    pub(crate) r2: f64,
    pub(crate) c: f64,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ParsedEto {
    pub(crate) v: [f64; 3],
    pub(crate) n: [f64; 3],
    pub(crate) c: [f64; 3],
    pub(crate) r: f64,
    pub(crate) rd: f64,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct PipePoint {
    pub(crate) point: [f64; 3],
    pub(crate) id: f64,
    pub(crate) od: f64,
    pub(crate) bend_radius: f64,
}

#[derive(Debug, Clone)]
pub(crate) struct ParsedPipe {
    pub(crate) points: Vec<PipePoint>,
}

#[derive(Debug, Clone)]
pub(crate) enum ParsedExtendedPrimitive {
    Rpc(ParsedRpc),
    Rhc(ParsedRhc),
    Epa(ParsedEpa),
    Ehy(ParsedEhy),
    Eto(ParsedEto),
    Pipe(ParsedPipe),
}

impl ParsedExtendedPrimitive {
    pub(crate) const fn label(&self) -> &'static str {
        match self {
            Self::Rpc(_) => "ID_RPC",
            Self::Rhc(_) => "ID_RHC",
            Self::Epa(_) => "ID_EPA",
            Self::Ehy(_) => "ID_EHY",
            Self::Eto(_) => "ID_ETO",
            Self::Pipe(_) => "ID_PIPE",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExtendedPrimitiveKind {
    Rpc,
    Rhc,
    Epa,
    Ehy,
    Eto,
    Pipe,
}

impl ExtendedPrimitiveKind {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Rpc => "ID_RPC",
            Self::Rhc => "ID_RHC",
            Self::Epa => "ID_EPA",
            Self::Ehy => "ID_EHY",
            Self::Eto => "ID_ETO",
            Self::Pipe => "ID_PIPE",
        }
    }
}

pub(crate) fn parse_extended_primitive(
    kind: ExtendedPrimitiveKind,
    view: View<'_>,
    name: &str,
    budget: &WorkBudget,
    losses: &mut Vec<LossNote>,
) -> Option<ParsedExtendedPrimitive> {
    if !budget.charge() {
        losses.push(BrlcadLossCode::ScanCapped.note(format!(
            "BRL-CAD {} `{name}` exceeded work budget",
            kind.label()
        )));
        return None;
    }
    match kind {
        ExtendedPrimitiveKind::Rpc => parse_rpc(view).map(ParsedExtendedPrimitive::Rpc),
        ExtendedPrimitiveKind::Rhc => parse_rhc(view).map(ParsedExtendedPrimitive::Rhc),
        ExtendedPrimitiveKind::Epa => parse_epa(view).map(ParsedExtendedPrimitive::Epa),
        ExtendedPrimitiveKind::Ehy => parse_ehy(view).map(ParsedExtendedPrimitive::Ehy),
        ExtendedPrimitiveKind::Eto => parse_eto(view).map(ParsedExtendedPrimitive::Eto),
        ExtendedPrimitiveKind::Pipe => {
            parse_pipe(view, name, budget, losses).map(ParsedExtendedPrimitive::Pipe)
        }
    }
}

fn read_vec3_be(view: &mut View<'_>) -> Option<[f64; 3]> {
    let x = view.f64_be()?;
    let y = view.f64_be()?;
    let z = view.f64_be()?;
    if x.is_finite() && y.is_finite() && z.is_finite() {
        Some([x, y, z])
    } else {
        None
    }
}

fn read_f64_finite_be(view: &mut View<'_>) -> Option<f64> {
    let v = view.f64_be()?;
    v.is_finite().then_some(v)
}

fn parse_rpc(mut view: View<'_>) -> Option<ParsedRpc> {
    if view.remaining() != RPC_BODY_BYTES {
        return None;
    }
    let v = read_vec3_be(&mut view)?;
    let h = read_vec3_be(&mut view)?;
    let b = read_vec3_be(&mut view)?;
    let r = read_f64_finite_be(&mut view)?;
    if r <= MIN_GEOM_EPS || v_len(h) <= MIN_GEOM_EPS || v_len(b) <= MIN_GEOM_EPS {
        return None;
    }
    Some(ParsedRpc { v, h, b, r })
}

fn parse_rhc(mut view: View<'_>) -> Option<ParsedRhc> {
    if view.remaining() != RHC_BODY_BYTES {
        return None;
    }
    let vertex = read_vec3_be(&mut view)?;
    let height = read_vec3_be(&mut view)?;
    let breadth = read_vec3_be(&mut view)?;
    let half_width = read_f64_finite_be(&mut view)?;
    let asymptote = read_f64_finite_be(&mut view)?;
    if half_width <= MIN_GEOM_EPS
        || asymptote <= MIN_GEOM_EPS
        || v_len(height) <= MIN_GEOM_EPS
        || v_len(breadth) <= MIN_GEOM_EPS
    {
        return None;
    }
    Some(ParsedRhc {
        v: vertex,
        h: height,
        b: breadth,
        r: half_width,
        c: asymptote,
    })
}

fn parse_epa(mut view: View<'_>) -> Option<ParsedEpa> {
    if view.remaining() != EPA_BODY_BYTES {
        return None;
    }
    let v = read_vec3_be(&mut view)?;
    let h = read_vec3_be(&mut view)?;
    let au = read_vec3_be(&mut view)?;
    let r1 = read_f64_finite_be(&mut view)?;
    let r2 = read_f64_finite_be(&mut view)?;
    if r1 <= MIN_GEOM_EPS
        || r2 <= MIN_GEOM_EPS
        || v_len(h) <= MIN_GEOM_EPS
        || v_len(au) <= MIN_GEOM_EPS
    {
        return None;
    }
    Some(ParsedEpa { v, h, au, r1, r2 })
}

fn parse_ehy(mut view: View<'_>) -> Option<ParsedEhy> {
    if view.remaining() != EHY_BODY_BYTES {
        return None;
    }
    let v = read_vec3_be(&mut view)?;
    let h = read_vec3_be(&mut view)?;
    let au = read_vec3_be(&mut view)?;
    let r1 = read_f64_finite_be(&mut view)?;
    let r2 = read_f64_finite_be(&mut view)?;
    let c = read_f64_finite_be(&mut view)?;
    if r1 <= MIN_GEOM_EPS
        || r2 <= MIN_GEOM_EPS
        || c <= MIN_GEOM_EPS
        || v_len(h) <= MIN_GEOM_EPS
        || v_len(au) <= MIN_GEOM_EPS
    {
        return None;
    }
    Some(ParsedEhy {
        v,
        h,
        au,
        r1,
        r2,
        c,
    })
}

fn parse_eto(mut view: View<'_>) -> Option<ParsedEto> {
    if view.remaining() != ETO_BODY_BYTES {
        return None;
    }
    let v = read_vec3_be(&mut view)?;
    let n = read_vec3_be(&mut view)?;
    let c = read_vec3_be(&mut view)?;
    let r = read_f64_finite_be(&mut view)?;
    let rd = read_f64_finite_be(&mut view)?;
    if r <= MIN_GEOM_EPS
        || rd <= MIN_GEOM_EPS
        || v_len(n) <= MIN_GEOM_EPS
        || v_len(c) <= MIN_GEOM_EPS
    {
        return None;
    }
    Some(ParsedEto { v, n, c, r, rd })
}

fn parse_pipe(
    mut view: View<'_>,
    name: &str,
    budget: &WorkBudget,
    losses: &mut Vec<LossNote>,
) -> Option<ParsedPipe> {
    let count_u32 = view.u32_be()?;
    let count = index_from_u32(count_u32);
    if count < 2 {
        return None;
    }
    if count > MAX_PIPE_POINTS {
        losses.push(BrlcadLossCode::ScanCapped.note(format!(
            "BRL-CAD ID_PIPE `{name}` point count ({count}) exceeds cap ({MAX_PIPE_POINTS})"
        )));
        return None;
    }
    let needed = count.checked_mul(PIPE_POINT_BYTES)?;
    if view.remaining() != needed {
        return None;
    }
    if !budget.charge_by(count) {
        losses.push(BrlcadLossCode::ScanCapped.note(format!(
            "BRL-CAD ID_PIPE `{name}` exceeded work budget ({count} points)"
        )));
        return None;
    }
    let mut points = Vec::new();
    if points.try_reserve_exact(count).is_err() {
        return None;
    }
    for _ in 0..count {
        let point = read_vec3_be(&mut view)?;
        let id = read_f64_finite_be(&mut view)?;
        let od = read_f64_finite_be(&mut view)?;
        let bend_radius = read_f64_finite_be(&mut view)?;
        if od <= MIN_GEOM_EPS || id < 0.0 || id >= od || bend_radius < 0.0 {
            return None;
        }
        points.push(PipePoint {
            point,
            id,
            od,
            bend_radius,
        });
    }
    Some(ParsedPipe { points })
}

/// Lowers a parsed extended v5 primitive into a watertight closed
/// `CornerShadedList` tessellation. Returns `Ok(false)` when degenerate or
/// self-intersecting so the caller emits `brlcad/csg.primitive-decode-pending`.
pub(crate) fn lower_extended_primitive(
    ctx: &DecodeContext<'_>,
    obj_idx: usize,
    name: &str,
    color: Option<Color>,
    prim: &ParsedExtendedPrimitive,
    ir: &mut CadIr,
) -> Result<bool, CodecError> {
    match prim {
        ParsedExtendedPrimitive::Rpc(rpc) => lower_rpc(ctx, obj_idx, name, color, rpc, ir),
        ParsedExtendedPrimitive::Rhc(rhc) => lower_rhc(ctx, obj_idx, name, color, rhc, ir),
        ParsedExtendedPrimitive::Epa(epa) => lower_epa(ctx, obj_idx, name, color, epa, ir),
        ParsedExtendedPrimitive::Ehy(ehy) => lower_ehy(ctx, obj_idx, name, color, ehy, ir),
        ParsedExtendedPrimitive::Eto(eto) => lower_eto(ctx, obj_idx, name, color, eto, ir),
        ParsedExtendedPrimitive::Pipe(pipe) => lower_pipe(ctx, obj_idx, name, color, pipe, ir),
    }
}

fn push_fp(vertices: &mut Vec<FinitePoint3>, p: [f64; 3]) -> Option<u32> {
    let idx = u32::try_from(vertices.len()).ok()?;
    let fp = FinitePoint3::new(pt3(p))?;
    vertices.push(fp);
    Some(idx)
}

fn unit_fv(raw: [f64; 3]) -> Option<FiniteVector3> {
    FiniteVector3::new(vec3(v_norm(raw)?))
}

fn push_shaded_tri(
    out: &mut Vec<ShadedTriangle<FiniteVector3>>,
    corners: [u32; 3],
    normals: [FiniteVector3; 3],
) {
    out.push(ShadedTriangle { corners, normals });
}

#[derive(Clone, Copy)]
struct ProfilePrismSpec<'a> {
    origin: [f64; 3],
    height_raw: [f64; 3],
    breadth_raw: [f64; 3],
    profile: &'a [([f64; 2], [f64; 2])],
}

fn lower_profile_prism(
    ctx: &DecodeContext<'_>,
    obj_idx: usize,
    name: &str,
    color: Option<Color>,
    spec: ProfilePrismSpec<'_>,
    ir: &mut CadIr,
) -> Result<bool, CodecError> {
    let ProfilePrismSpec {
        origin,
        height_raw,
        breadth_raw,
        profile,
    } = spec;
    let h_len = v_len(height_raw);
    let b_len = v_len(breadth_raw);
    let Some((h_hat, u_hat, v_hat)) = frame_from_axis_ref(height_raw, breadth_raw) else {
        return Ok(false);
    };
    let n_pts = profile.len();
    if n_pts < 3 || b_len <= MIN_GEOM_EPS {
        return Ok(false);
    }
    let Some(n_u32) = u32::try_from(n_pts).ok() else {
        return Ok(false);
    };
    let Some(bot_n) = unit_fv(v_neg(h_hat)) else {
        return Ok(false);
    };
    let Some(top_n) = unit_fv(h_hat) else {
        return Ok(false);
    };
    let Some(back_n) = unit_fv(v_neg(u_hat)) else {
        return Ok(false);
    };

    let mut vertices = Vec::new();
    let v_cap = n_pts
        .checked_mul(2)
        .and_then(|c| c.checked_add(2))
        .unwrap_or(0);
    if vertices.try_reserve_exact(v_cap).is_err() {
        return Ok(false);
    }
    let mut curve_normals = Vec::new();
    if curve_normals.try_reserve_exact(n_pts).is_err() {
        return Ok(false);
    }

    // Place cap fan centers strictly inside the cross-section so the back-face
    // cap triangle is non-degenerate.
    let cap_inset = v_scale(u_hat, b_len * 0.25);
    let Some(bot_center) = push_fp(&mut vertices, v_add(origin, cap_inset)) else {
        return Ok(false);
    };
    let top_origin = v_add(origin, v_scale(h_hat, h_len));
    let Some(top_center) = push_fp(&mut vertices, v_add(top_origin, cap_inset)) else {
        return Ok(false);
    };

    for &([u, v], [nu, nv]) in profile {
        let p = v_add(origin, v_add(v_scale(u_hat, u), v_scale(v_hat, v)));
        if push_fp(&mut vertices, p).is_none() {
            return Ok(false);
        }
        let n_world = v_add(v_scale(u_hat, nu), v_scale(v_hat, nv));
        let Some(fv) = unit_fv(n_world) else {
            return Ok(false);
        };
        curve_normals.push(fv);
    }
    for &([u, v], _) in profile {
        let p = v_add(top_origin, v_add(v_scale(u_hat, u), v_scale(v_hat, v)));
        if push_fp(&mut vertices, p).is_none() {
            return Ok(false);
        }
    }

    let mut triangles = Vec::new();
    let bot_base = 2_u32;
    let Some(top_base) = bot_base.checked_add(n_u32) else {
        return Ok(false);
    };
    let Some(last_i) = n_pts.checked_sub(1) else {
        return Ok(false);
    };

    // Profile sweeps from (0, -r) through (b, 0) to (0, +r): tangent goes +v near apex.
    // Outward winding around (bot_center -> b_i -> b_{i+1}) gives normal = -h_hat.
    for i in 0..last_i {
        let (Some(i_u32), Some(next_i)) = (u32::try_from(i).ok(), i.checked_add(1)) else {
            return Ok(false);
        };
        let Some(next_u32) = u32::try_from(next_i).ok() else {
            return Ok(false);
        };
        let (Some(b0), Some(b1), Some(t0), Some(t1)) = (
            bot_base.checked_add(i_u32),
            bot_base.checked_add(next_u32),
            top_base.checked_add(i_u32),
            top_base.checked_add(next_u32),
        ) else {
            return Ok(false);
        };
        let n0 = curve_normals[i];
        let n1 = curve_normals[next_i];
        // Bottom cap (-h_hat), top cap (+h_hat), curved wall.
        push_shaded_tri(&mut triangles, [bot_center, b1, b0], [bot_n, bot_n, bot_n]);
        push_shaded_tri(&mut triangles, [top_center, t0, t1], [top_n, top_n, top_n]);
        push_shaded_tri(&mut triangles, [b0, b1, t1], [n0, n1, n1]);
        push_shaded_tri(&mut triangles, [b0, t1, t0], [n0, n1, n0]);
    }

    // Flat back face closes index last_i back to index 0 (normal = -u_hat).
    let Some(last_u32) = u32::try_from(last_i).ok() else {
        return Ok(false);
    };
    let (Some(b_last), Some(t_last)) = (
        bot_base.checked_add(last_u32),
        top_base.checked_add(last_u32),
    ) else {
        return Ok(false);
    };
    let b_first = bot_base;
    let t_first = top_base;
    push_shaded_tri(
        &mut triangles,
        [bot_center, b_first, b_last],
        [bot_n, bot_n, bot_n],
    );
    push_shaded_tri(
        &mut triangles,
        [top_center, t_last, t_first],
        [top_n, top_n, top_n],
    );
    push_shaded_tri(
        &mut triangles,
        [b_last, b_first, t_first],
        [back_n, back_n, back_n],
    );
    push_shaded_tri(
        &mut triangles,
        [b_last, t_first, t_last],
        [back_n, back_n, back_n],
    );

    emit_shaded_tessellation(ctx, obj_idx, name, color, vertices, triangles, ir)
}

fn lower_rpc(
    ctx: &DecodeContext<'_>,
    obj_idx: usize,
    name: &str,
    color: Option<Color>,
    rpc: &ParsedRpc,
    ir: &mut CadIr,
) -> Result<bool, CodecError> {
    const SEGMENTS: usize = 24;
    let b_len = v_len(rpc.b);
    let mut profile = Vec::new();
    if profile
        .try_reserve_exact(SEGMENTS.checked_add(1).unwrap_or(0))
        .is_err()
    {
        return Ok(false);
    }
    let seg_f = f64::from(u32::try_from(SEGMENTS).unwrap_or(1));
    for i in 0..=SEGMENTS {
        let t = -1.0 + 2.0 * (f64::from(u32::try_from(i).unwrap_or(0)) / seg_f);
        let u = b_len * (1.0 - t * t);
        let v = rpc.r * t;
        let nu = rpc.r;
        let nv = 2.0 * b_len * t;
        profile.push(([u, v], [nu, nv]));
    }
    lower_profile_prism(
        ctx,
        obj_idx,
        name,
        color,
        ProfilePrismSpec {
            origin: rpc.v,
            height_raw: rpc.h,
            breadth_raw: rpc.b,
            profile: &profile,
        },
        ir,
    )
}

fn lower_rhc(
    ctx: &DecodeContext<'_>,
    obj_idx: usize,
    name: &str,
    color: Option<Color>,
    rhc: &ParsedRhc,
    ir: &mut CadIr,
) -> Result<bool, CodecError> {
    const SEGMENTS: usize = 24;
    let b_len = v_len(rhc.b);
    let k = (b_len * b_len + 2.0 * b_len * rhc.c) / (rhc.c * rhc.c);
    if !k.is_finite() || k <= 0.0 {
        return Ok(false);
    }
    let mut profile = Vec::new();
    if profile
        .try_reserve_exact(SEGMENTS.checked_add(1).unwrap_or(0))
        .is_err()
    {
        return Ok(false);
    }
    let seg_f = f64::from(u32::try_from(SEGMENTS).unwrap_or(1));
    for i in 0..=SEGMENTS {
        let t = -1.0 + 2.0 * (f64::from(u32::try_from(i).unwrap_or(0)) / seg_f);
        let root = (1.0 + k * t * t).sqrt();
        let u = b_len + rhc.c - rhc.c * root;
        let v = rhc.r * t;
        let nu = rhc.r;
        let nv = rhc.c * k * t / root;
        profile.push(([u, v], [nu, nv]));
    }
    lower_profile_prism(
        ctx,
        obj_idx,
        name,
        color,
        ProfilePrismSpec {
            origin: rhc.v,
            height_raw: rhc.h,
            breadth_raw: rhc.b,
            profile: &profile,
        },
        ir,
    )
}

#[derive(Clone, Copy)]
struct DomeSpec {
    base_center: [f64; 3],
    height_raw: [f64; 3],
    au_raw: [f64; 3],
    r1: f64,
    r2: f64,
    c_opt: Option<f64>,
}

fn lower_dome(
    ctx: &DecodeContext<'_>,
    obj_idx: usize,
    name: &str,
    color: Option<Color>,
    spec: DomeSpec,
    ir: &mut CadIr,
) -> Result<bool, CodecError> {
    const RINGS: usize = 12;
    const SLICES: usize = 32;

    let DomeSpec {
        base_center,
        height_raw,
        au_raw,
        r1,
        r2,
        c_opt,
    } = spec;

    let h_len = v_len(height_raw);
    let Some((h_hat, u_hat, v_hat)) = frame_from_axis_ref(height_raw, au_raw) else {
        return Ok(false);
    };
    let Some(bot_n) = unit_fv(v_neg(h_hat)) else {
        return Ok(false);
    };
    let Some(apex_n) = unit_fv(h_hat) else {
        return Ok(false);
    };

    let hyp_k = match c_opt {
        Some(asymptote) => (h_len * h_len + 2.0 * h_len * asymptote) / (asymptote * asymptote),
        None => 0.0,
    };

    let mut vertices = Vec::new();
    let mut ring_normals = Vec::new();

    // Index 0: base center, Index 1: apex.
    let Some(base_idx) = push_fp(&mut vertices, base_center) else {
        return Ok(false);
    };
    let apex_pos = v_add(base_center, v_scale(h_hat, h_len));
    let Some(apex_idx) = push_fp(&mut vertices, apex_pos) else {
        return Ok(false);
    };

    let rings_f = f64::from(u32::try_from(RINGS).unwrap_or(1));
    let slices_u32 = u32::try_from(SLICES).unwrap_or(1);
    let slices_f = f64::from(slices_u32);

    // Rings rho = 1/RINGS ..= 1.0 (ring index RINGS-1 is the base rim).
    for r_idx in 1..=RINGS {
        let rho = f64::from(u32::try_from(r_idx).unwrap_or(0)) / rings_f;
        let axial_z = match c_opt {
            Some(asymptote) => h_len + asymptote - asymptote * (1.0 + hyp_k * rho * rho).sqrt(),
            None => h_len * (1.0 - rho * rho),
        };
        for s_idx in 0..SLICES {
            let theta = TAU * (f64::from(u32::try_from(s_idx).unwrap_or(0)) / slices_f);
            let (st, ct) = theta.sin_cos();
            let local_u = r1 * rho * ct;
            let local_v = r2 * rho * st;
            let pos = v_add(
                base_center,
                v_add(
                    v_scale(u_hat, local_u),
                    v_add(v_scale(v_hat, local_v), v_scale(h_hat, axial_z)),
                ),
            );
            if push_fp(&mut vertices, pos).is_none() {
                return Ok(false);
            }
            let (nu, nv, nz) = match c_opt {
                Some(asymptote) => (
                    2.0 * hyp_k * rho * ct / r1,
                    2.0 * hyp_k * rho * st / r2,
                    2.0 * (h_len + asymptote - axial_z) / (asymptote * asymptote),
                ),
                None => (2.0 * rho * ct / r1, 2.0 * rho * st / r2, 1.0 / h_len),
            };
            let n_world = v_add(
                v_scale(u_hat, nu),
                v_add(v_scale(v_hat, nv), v_scale(h_hat, nz)),
            );
            let Some(fv) = unit_fv(n_world) else {
                return Ok(false);
            };
            ring_normals.push(fv);
        }
    }

    let mut triangles = Vec::new();
    let ring_base = 2_u32;

    // Apex fan to first ring (ring 0).
    for s in 0..slices_u32 {
        let next_s = if s.checked_add(1) == Some(slices_u32) {
            0
        } else {
            s.checked_add(1).unwrap_or(0)
        };
        let Some(v0) = ring_base.checked_add(s) else {
            return Ok(false);
        };
        let Some(v1) = ring_base.checked_add(next_s) else {
            return Ok(false);
        };
        let n0 = ring_normals[usize::try_from(s).unwrap_or(0)];
        let n1 = ring_normals[usize::try_from(next_s).unwrap_or(0)];
        push_shaded_tri(&mut triangles, [apex_idx, v0, v1], [apex_n, n0, n1]);
    }

    // Side bands between ring r and ring r+1.
    let Some(band_count) = RINGS.checked_sub(1) else {
        return Ok(false);
    };
    for r in 0..band_count {
        let Some(r_u32) = u32::try_from(r).ok() else {
            return Ok(false);
        };
        let Some(off0) = r_u32.checked_mul(slices_u32) else {
            return Ok(false);
        };
        let Some(off1) = off0.checked_add(slices_u32) else {
            return Ok(false);
        };
        for s in 0..slices_u32 {
            let next_s = if s.checked_add(1) == Some(slices_u32) {
                0
            } else {
                s.checked_add(1).unwrap_or(0)
            };
            let (Some(a0), Some(a1), Some(b0), Some(b1)) = (
                ring_base.checked_add(off0).and_then(|x| x.checked_add(s)),
                ring_base
                    .checked_add(off0)
                    .and_then(|x| x.checked_add(next_s)),
                ring_base.checked_add(off1).and_then(|x| x.checked_add(s)),
                ring_base
                    .checked_add(off1)
                    .and_then(|x| x.checked_add(next_s)),
            ) else {
                return Ok(false);
            };
            let (Some(i_a0), Some(i_a1), Some(i_b0), Some(i_b1)) = (
                usize::try_from(off0.checked_add(s).unwrap_or(0)).ok(),
                usize::try_from(off0.checked_add(next_s).unwrap_or(0)).ok(),
                usize::try_from(off1.checked_add(s).unwrap_or(0)).ok(),
                usize::try_from(off1.checked_add(next_s).unwrap_or(0)).ok(),
            ) else {
                return Ok(false);
            };
            let (na0, na1, nb0, nb1) = (
                ring_normals[i_a0],
                ring_normals[i_a1],
                ring_normals[i_b0],
                ring_normals[i_b1],
            );
            push_shaded_tri(&mut triangles, [a0, b0, b1], [na0, nb0, nb1]);
            push_shaded_tri(&mut triangles, [a0, b1, a1], [na0, nb1, na1]);
        }
    }

    // Flat base cap on last ring (normal = -h_hat).
    let Some(last_r_u32) = u32::try_from(band_count).ok() else {
        return Ok(false);
    };
    let Some(last_off) = last_r_u32.checked_mul(slices_u32) else {
        return Ok(false);
    };
    for s in 0..slices_u32 {
        let next_s = if s.checked_add(1) == Some(slices_u32) {
            0
        } else {
            s.checked_add(1).unwrap_or(0)
        };
        let (Some(v0), Some(v1)) = (
            ring_base
                .checked_add(last_off)
                .and_then(|x| x.checked_add(s)),
            ring_base
                .checked_add(last_off)
                .and_then(|x| x.checked_add(next_s)),
        ) else {
            return Ok(false);
        };
        push_shaded_tri(&mut triangles, [base_idx, v1, v0], [bot_n, bot_n, bot_n]);
    }

    emit_shaded_tessellation(ctx, obj_idx, name, color, vertices, triangles, ir)
}

fn lower_epa(
    ctx: &DecodeContext<'_>,
    obj_idx: usize,
    name: &str,
    color: Option<Color>,
    epa: &ParsedEpa,
    ir: &mut CadIr,
) -> Result<bool, CodecError> {
    lower_dome(
        ctx,
        obj_idx,
        name,
        color,
        DomeSpec {
            base_center: epa.v,
            height_raw: epa.h,
            au_raw: epa.au,
            r1: epa.r1,
            r2: epa.r2,
            c_opt: None,
        },
        ir,
    )
}

fn lower_ehy(
    ctx: &DecodeContext<'_>,
    obj_idx: usize,
    name: &str,
    color: Option<Color>,
    ehy: &ParsedEhy,
    ir: &mut CadIr,
) -> Result<bool, CodecError> {
    lower_dome(
        ctx,
        obj_idx,
        name,
        color,
        DomeSpec {
            base_center: ehy.v,
            height_raw: ehy.h,
            au_raw: ehy.au,
            r1: ehy.r1,
            r2: ehy.r2,
            c_opt: Some(ehy.c),
        },
        ir,
    )
}

fn lower_eto(
    ctx: &DecodeContext<'_>,
    obj_idx: usize,
    name: &str,
    color: Option<Color>,
    eto: &ParsedEto,
    ir: &mut CadIr,
) -> Result<bool, CodecError> {
    const U_SLICES: usize = 32;
    const V_SEGS: usize = 20;

    let Some((n_hat, x_hat, _)) = frame_from_axis(eto.n) else {
        return Ok(false);
    };
    let c_len = v_len(eto.c);
    let c_proj_xy = v_sub(eto.c, v_scale(n_hat, v_dot(eto.c, n_hat)));
    let c_r_raw = v_len(c_proj_xy);
    let c_z = v_dot(eto.c, n_hat);
    // Align meridian plane with the radial component of C (or x_hat if purely axial).
    let (u0_hat, c_r) = if c_r_raw > MIN_GEOM_EPS {
        (v_scale(c_proj_xy, 1.0 / c_r_raw), c_r_raw)
    } else {
        (x_hat, 0.0)
    };
    let t0_hat = v_cross(n_hat, u0_hat);
    let d_r = (-c_z / c_len) * eto.rd;
    let d_z = (c_r / c_len) * eto.rd;

    // Ensure revolved ellipse stays strictly outside the revolution axis.
    let max_radial_reach = (c_r * c_r + d_r * d_r).sqrt();
    if max_radial_reach >= eto.r * (1.0 - ANALYTIC_REL_TOL) {
        return Ok(false);
    }

    let u_u32 = u32::try_from(U_SLICES).unwrap_or(1);
    let v_u32 = u32::try_from(V_SEGS).unwrap_or(1);
    let u_f = f64::from(u_u32);
    let v_f = f64::from(v_u32);

    let total_verts = U_SLICES.checked_mul(V_SEGS).unwrap_or(0);
    let mut vertices = Vec::new();
    let mut normals = Vec::new();
    if vertices.try_reserve_exact(total_verts).is_err()
        || normals.try_reserve_exact(total_verts).is_err()
    {
        return Ok(false);
    }

    for iu in 0..U_SLICES {
        let theta = TAU * (f64::from(u32::try_from(iu).unwrap_or(0)) / u_f);
        let (st, ct) = theta.sin_cos();
        let u_hat = v_add(v_scale(u0_hat, ct), v_scale(t0_hat, st));
        let t_hat = v_add(v_scale(u0_hat, -st), v_scale(t0_hat, ct));
        let ell_center = v_add(eto.v, v_scale(u_hat, eto.r));
        for iv in 0..V_SEGS {
            let phi = TAU * (f64::from(u32::try_from(iv).unwrap_or(0)) / v_f);
            let (sp, cp) = phi.sin_cos();
            let rad = eto.r + c_r * cp + d_r * sp;
            let z = c_z * cp + d_z * sp;
            let p = v_add(eto.v, v_add(v_scale(u_hat, rad), v_scale(n_hat, z)));
            if push_fp(&mut vertices, p).is_none() {
                return Ok(false);
            }
            let dp_dphi = v_add(
                v_scale(u_hat, -c_r * sp + d_r * cp),
                v_scale(n_hat, -c_z * sp + d_z * cp),
            );
            let mut n_raw = v_cross(t_hat, dp_dphi);
            if v_dot(n_raw, v_sub(p, ell_center)) < 0.0 {
                n_raw = v_neg(n_raw);
            }
            let Some(fv) = unit_fv(n_raw) else {
                return Ok(false);
            };
            normals.push(fv);
        }
    }

    // Verify triangle winding against vertex normal at (0, 0).
    let flip = if let (Some(p0), Some(p1), Some(p2), Some(n0)) = (
        vertices.first(),
        vertices.get(1),
        vertices.get(V_SEGS),
        normals.first(),
    ) {
        let a = p0.get();
        let b = p1.get();
        let c = p2.get();
        let tri_n = v_cross(
            v_sub([b.x, b.y, b.z], [a.x, a.y, a.z]),
            v_sub([c.x, c.y, c.z], [a.x, a.y, a.z]),
        );
        let nv = n0.get();
        v_dot(tri_n, [nv.x, nv.y, nv.z]) < 0.0
    } else {
        false
    };

    let mut triangles = Vec::new();
    if triangles
        .try_reserve_exact(total_verts.checked_mul(2).unwrap_or(0))
        .is_err()
    {
        return Ok(false);
    }
    for iu in 0..u_u32 {
        let next_u = if iu.checked_add(1) == Some(u_u32) {
            0
        } else {
            iu.checked_add(1).unwrap_or(0)
        };
        let (Some(row0), Some(row1)) = (iu.checked_mul(v_u32), next_u.checked_mul(v_u32)) else {
            return Ok(false);
        };
        for iv in 0..v_u32 {
            let next_v = if iv.checked_add(1) == Some(v_u32) {
                0
            } else {
                iv.checked_add(1).unwrap_or(0)
            };
            let (Some(a), Some(b), Some(c), Some(d)) = (
                row0.checked_add(iv),
                row0.checked_add(next_v),
                row1.checked_add(next_v),
                row1.checked_add(iv),
            ) else {
                return Ok(false);
            };
            let (Some(ia), Some(ib), Some(ic), Some(id)) = (
                usize::try_from(a).ok(),
                usize::try_from(b).ok(),
                usize::try_from(c).ok(),
                usize::try_from(d).ok(),
            ) else {
                return Ok(false);
            };
            if flip {
                push_shaded_tri(
                    &mut triangles,
                    [a, c, b],
                    [normals[ia], normals[ic], normals[ib]],
                );
                push_shaded_tri(
                    &mut triangles,
                    [a, d, c],
                    [normals[ia], normals[id], normals[ic]],
                );
            } else {
                push_shaded_tri(
                    &mut triangles,
                    [a, b, c],
                    [normals[ia], normals[ib], normals[ic]],
                );
                push_shaded_tri(
                    &mut triangles,
                    [a, c, d],
                    [normals[ia], normals[ic], normals[id]],
                );
            }
        }
    }

    emit_shaded_tessellation(ctx, obj_idx, name, color, vertices, triangles, ir)
}

#[derive(Clone, Copy)]
struct PipeStation {
    center: [f64; 3],
    tangent: [f64; 3],
    r_in: f64,
    r_out: f64,
}

fn build_pipe_stations(points: &[PipePoint]) -> Option<Vec<PipeStation>> {
    const BEND_SEGS: usize = 12;
    let n = points.len();
    if n < 2 {
        return None;
    }
    let last = n.checked_sub(1)?;
    let mut stations = Vec::new();

    let first_dir = v_norm(v_sub(points[1].point, points[0].point))?;
    stations.push(PipeStation {
        center: points[0].point,
        tangent: first_dir,
        r_in: points[0].id * 0.5,
        r_out: points[0].od * 0.5,
    });

    for i in 1..last {
        let prev = points[i.checked_sub(1)?];
        let curr = points[i];
        let next = points[i.checked_add(1)?];
        let v_in_raw = v_sub(curr.point, prev.point);
        let v_out_raw = v_sub(next.point, curr.point);
        let len_in = v_len(v_in_raw);
        let len_out = v_len(v_out_raw);
        let (Some(d_in), Some(d_out)) = (v_norm(v_in_raw), v_norm(v_out_raw)) else {
            return None;
        };
        let cos_a = v_dot(d_in, d_out).clamp(-1.0, 1.0);
        let alpha = cos_a.acos();

        if curr.bend_radius > MIN_GEOM_EPS && alpha > 1.0e-4 && alpha < PI - 1.0e-4 {
            let trim = curr.bend_radius * (alpha * 0.5).tan();
            if trim > len_in * 0.99 || trim > len_out * 0.99 {
                return None;
            }
            let p_start = v_sub(curr.point, v_scale(d_in, trim));
            let in_normal_raw = v_sub(d_out, v_scale(d_in, cos_a));
            let in_normal = v_norm(in_normal_raw)?;
            let arc_center = v_add(p_start, v_scale(in_normal, curr.bend_radius));
            let seg_f = f64::from(u32::try_from(BEND_SEGS).unwrap_or(1));
            for s in 0..=BEND_SEGS {
                if stations.len() >= MAX_PIPE_STATIONS {
                    return None;
                }
                let theta = alpha * (f64::from(u32::try_from(s).unwrap_or(0)) / seg_f);
                let (st, ct) = theta.sin_cos();
                let center = v_add(
                    arc_center,
                    v_add(
                        v_scale(in_normal, -curr.bend_radius * ct),
                        v_scale(d_in, curr.bend_radius * st),
                    ),
                );
                let tangent = v_norm(v_add(v_scale(d_in, ct), v_scale(in_normal, st)))?;
                stations.push(PipeStation {
                    center,
                    tangent,
                    r_in: curr.id * 0.5,
                    r_out: curr.od * 0.5,
                });
            }
        } else {
            if stations.len() >= MAX_PIPE_STATIONS {
                return None;
            }
            let avg_t = v_norm(v_add(d_in, d_out)).unwrap_or(d_in);
            stations.push(PipeStation {
                center: curr.point,
                tangent: avg_t,
                r_in: curr.id * 0.5,
                r_out: curr.od * 0.5,
            });
        }
    }

    let last_dir = v_norm(v_sub(
        points[last].point,
        points[last.checked_sub(1)?].point,
    ))?;
    if stations.len() >= MAX_PIPE_STATIONS {
        return None;
    }
    stations.push(PipeStation {
        center: points[last].point,
        tangent: last_dir,
        r_in: points[last].id * 0.5,
        r_out: points[last].od * 0.5,
    });
    Some(stations)
}

fn lower_pipe(
    ctx: &DecodeContext<'_>,
    obj_idx: usize,
    name: &str,
    color: Option<Color>,
    pipe: &ParsedPipe,
    ir: &mut CadIr,
) -> Result<bool, CodecError> {
    const SLICES: usize = 24;
    let is_hollow = pipe.points.iter().any(|p| p.id > MIN_GEOM_EPS);
    if is_hollow && pipe.points.iter().any(|p| p.id <= MIN_GEOM_EPS) {
        return Ok(false);
    }

    let Some(stations) = build_pipe_stations(&pipe.points) else {
        return Ok(false);
    };
    let n_st = stations.len();
    if n_st < 2 {
        return Ok(false);
    }

    let slices_u32 = u32::try_from(SLICES).unwrap_or(1);
    let slices_f = f64::from(slices_u32);

    // Parallel-transport (Bishop) frame propagation along centerline.
    let Some((_, mut u_hat, mut v_hat)) = frame_from_axis(stations[0].tangent) else {
        return Ok(false);
    };

    let mut vertices = Vec::new();
    let ring_cap = n_st.checked_mul(SLICES).unwrap_or(0);
    let mut outer_normals = Vec::new();
    if outer_normals.try_reserve_exact(ring_cap).is_err() {
        return Ok(false);
    }
    let mut inner_normals = Vec::new();
    if is_hollow && inner_normals.try_reserve_exact(ring_cap).is_err() {
        return Ok(false);
    }

    let mut outer_ring_starts = Vec::new();
    let mut inner_ring_starts = Vec::new();
    if outer_ring_starts.try_reserve_exact(n_st).is_err()
        || inner_ring_starts.try_reserve_exact(n_st).is_err()
    {
        return Ok(false);
    }

    for (st_idx, st) in stations.iter().enumerate() {
        if st_idx > 0 {
            let proj = v_sub(u_hat, v_scale(st.tangent, v_dot(u_hat, st.tangent)));
            if let Some(new_u) = v_norm(proj) {
                u_hat = new_u;
                v_hat = v_cross(st.tangent, u_hat);
            }
        }
        let Ok(o_start) = u32::try_from(vertices.len()) else {
            return Ok(false);
        };
        outer_ring_starts.push(o_start);
        for k in 0..SLICES {
            let theta = TAU * (f64::from(u32::try_from(k).unwrap_or(0)) / slices_f);
            let (sk, ck) = theta.sin_cos();
            let rad_dir = v_add(v_scale(u_hat, ck), v_scale(v_hat, sk));
            let p_out = v_add(st.center, v_scale(rad_dir, st.r_out));
            if push_fp(&mut vertices, p_out).is_none() {
                return Ok(false);
            }
            let Some(fn_out) = unit_fv(rad_dir) else {
                return Ok(false);
            };
            outer_normals.push(fn_out);
        }
        if is_hollow {
            let Ok(i_start) = u32::try_from(vertices.len()) else {
                return Ok(false);
            };
            inner_ring_starts.push(i_start);
            for k in 0..SLICES {
                let theta = TAU * (f64::from(u32::try_from(k).unwrap_or(0)) / slices_f);
                let (sk, ck) = theta.sin_cos();
                let rad_dir = v_add(v_scale(u_hat, ck), v_scale(v_hat, sk));
                let p_in = v_add(st.center, v_scale(rad_dir, st.r_in));
                if push_fp(&mut vertices, p_in).is_none() {
                    return Ok(false);
                }
                let Some(fn_in) = unit_fv(v_neg(rad_dir)) else {
                    return Ok(false);
                };
                inner_normals.push(fn_in);
            }
        }
    }

    let mut triangles = Vec::new();
    let Some(last_st) = n_st.checked_sub(1) else {
        return Ok(false);
    };

    for s in 0..last_st {
        let Some(s_next) = s.checked_add(1) else {
            return Ok(false);
        };
        let o0 = outer_ring_starts[s];
        let o1 = outer_ring_starts[s_next];
        let Some(no0) = s.checked_mul(SLICES) else {
            return Ok(false);
        };
        let Some(no1) = s_next.checked_mul(SLICES) else {
            return Ok(false);
        };
        for k in 0..slices_u32 {
            let next_k = if k.checked_add(1) == Some(slices_u32) {
                0
            } else {
                k.checked_add(1).unwrap_or(0)
            };
            let (Some(a0), Some(a1), Some(b0), Some(b1)) = (
                o0.checked_add(k),
                o0.checked_add(next_k),
                o1.checked_add(k),
                o1.checked_add(next_k),
            ) else {
                return Ok(false);
            };
            let (Some(ku), Some(nku)) = (usize::try_from(k).ok(), usize::try_from(next_k).ok())
            else {
                return Ok(false);
            };
            let (Some(i_a0), Some(i_a1), Some(i_b0), Some(i_b1)) = (
                no0.checked_add(ku),
                no0.checked_add(nku),
                no1.checked_add(ku),
                no1.checked_add(nku),
            ) else {
                return Ok(false);
            };
            push_shaded_tri(
                &mut triangles,
                [a0, a1, b1],
                [
                    outer_normals[i_a0],
                    outer_normals[i_a1],
                    outer_normals[i_b1],
                ],
            );
            push_shaded_tri(
                &mut triangles,
                [a0, b1, b0],
                [
                    outer_normals[i_a0],
                    outer_normals[i_b1],
                    outer_normals[i_b0],
                ],
            );
        }

        if is_hollow {
            let i0 = inner_ring_starts[s];
            let i1 = inner_ring_starts[s_next];
            for k in 0..slices_u32 {
                let next_k = if k.checked_add(1) == Some(slices_u32) {
                    0
                } else {
                    k.checked_add(1).unwrap_or(0)
                };
                let (Some(a0), Some(a1), Some(b0), Some(b1)) = (
                    i0.checked_add(k),
                    i0.checked_add(next_k),
                    i1.checked_add(k),
                    i1.checked_add(next_k),
                ) else {
                    return Ok(false);
                };
                let (Some(ku), Some(nku)) = (usize::try_from(k).ok(), usize::try_from(next_k).ok())
                else {
                    return Ok(false);
                };
                let (Some(i_a0), Some(i_a1), Some(i_b0), Some(i_b1)) = (
                    no0.checked_add(ku),
                    no0.checked_add(nku),
                    no1.checked_add(ku),
                    no1.checked_add(nku),
                ) else {
                    return Ok(false);
                };
                // Reversed winding with inward normals.
                push_shaded_tri(
                    &mut triangles,
                    [a0, b1, a1],
                    [
                        inner_normals[i_a0],
                        inner_normals[i_b1],
                        inner_normals[i_a1],
                    ],
                );
                push_shaded_tri(
                    &mut triangles,
                    [a0, b0, b1],
                    [
                        inner_normals[i_a0],
                        inner_normals[i_b0],
                        inner_normals[i_b1],
                    ],
                );
            }
        }
    }

    let Some(start_n) = unit_fv(v_neg(stations[0].tangent)) else {
        return Ok(false);
    };
    let Some(end_n) = unit_fv(stations[last_st].tangent) else {
        return Ok(false);
    };

    if is_hollow {
        let o_start = outer_ring_starts[0];
        let i_start = inner_ring_starts[0];
        let o_end = outer_ring_starts[last_st];
        let i_end = inner_ring_starts[last_st];
        for k in 0..slices_u32 {
            let next_k = if k.checked_add(1) == Some(slices_u32) {
                0
            } else {
                k.checked_add(1).unwrap_or(0)
            };
            let (Some(os0), Some(os1), Some(is0), Some(is1)) = (
                o_start.checked_add(k),
                o_start.checked_add(next_k),
                i_start.checked_add(k),
                i_start.checked_add(next_k),
            ) else {
                return Ok(false);
            };
            push_shaded_tri(&mut triangles, [is0, os1, os0], [start_n, start_n, start_n]);
            push_shaded_tri(&mut triangles, [is0, is1, os1], [start_n, start_n, start_n]);

            let (Some(oe0), Some(oe1), Some(ie0), Some(ie1)) = (
                o_end.checked_add(k),
                o_end.checked_add(next_k),
                i_end.checked_add(k),
                i_end.checked_add(next_k),
            ) else {
                return Ok(false);
            };
            push_shaded_tri(&mut triangles, [ie0, oe0, oe1], [end_n, end_n, end_n]);
            push_shaded_tri(&mut triangles, [ie0, oe1, ie1], [end_n, end_n, end_n]);
        }
    } else {
        let Some(c_start) = push_fp(&mut vertices, stations[0].center) else {
            return Ok(false);
        };
        let Some(c_end) = push_fp(&mut vertices, stations[last_st].center) else {
            return Ok(false);
        };
        let o_start = outer_ring_starts[0];
        let o_end = outer_ring_starts[last_st];
        for k in 0..slices_u32 {
            let next_k = if k.checked_add(1) == Some(slices_u32) {
                0
            } else {
                k.checked_add(1).unwrap_or(0)
            };
            let (Some(os0), Some(os1), Some(oe0), Some(oe1)) = (
                o_start.checked_add(k),
                o_start.checked_add(next_k),
                o_end.checked_add(k),
                o_end.checked_add(next_k),
            ) else {
                return Ok(false);
            };
            push_shaded_tri(
                &mut triangles,
                [c_start, os1, os0],
                [start_n, start_n, start_n],
            );
            push_shaded_tri(&mut triangles, [c_end, oe0, oe1], [end_n, end_n, end_n]);
        }
    }

    emit_shaded_tessellation(ctx, obj_idx, name, color, vertices, triangles, ir)
}
