// SPDX-License-Identifier: Apache-2.0
//! Proxy-graphics vector stream decoder (`CommonEntityData.preview`) emitting
//! neutral CADIR wire bodies, tessellated meshes/shells, and presentation text.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::bytes::take_at;
use std::collections::BTreeMap;

use cadmpeg_ir::geometry::analytic::{CircleCurve, EllipseCurve, LineCurve};
use cadmpeg_ir::geometry::sampled::{PolylineCurve, PolylineSamples};
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::{CurveId, EdgeId, ProductDefinitionId, VertexId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::members::NonEmptyMembers;
use cadmpeg_ir::pmi::{
    Placement, PmiAnnotation, PmiDefinition, Presentation, PresentationForm, TextStyle,
};
use cadmpeg_ir::scalar::{FinitePoint3, PositiveLength};
use cadmpeg_ir::tessellation::{fan_indices, Meshed, Tessellation, TessellationMesh};
use cadmpeg_ir::topology::{
    Body, BodyKind, Color, Edge, EdgeCarrier, EdgeEnds, Point, Region, Shell, Vertex,
};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use crate::bits::BitReader;
use crate::dialect::DwgVersion;
use crate::ids::{self, ObjectKey};
use crate::looks::palette::aci_rgb;

/// Maximum chunk count admitted inside one proxy-graphics stream.
// resource-cap: MAX_PG_CHUNKS = 1
const MAX_PG_CHUNKS: usize = 65_536;

/// Maximum nesting depth of `PUSH_MODELXFORM` / `POP_MODELXFORM`.
// resource-cap: MAX_XFORM_DEPTH = 1
const MAX_XFORM_DEPTH: usize = 32;

/// Maximum vertices admitted in one proxy-graphics polyline, polygon, mesh, or shell.
// resource-cap: MAX_PG_VERTS = 1
const MAX_PG_VERTS: usize = 65_536;

/// Maximum face-list entries admitted in one proxy-graphics shell chunk.
// resource-cap: MAX_PG_FACE_LIST = 1
const MAX_PG_FACE_LIST: usize = MAX_PG_VERTS * 4;

/// Segment count used when sampling fallback arcs and ellipses.
const CURVE_SAMPLE_SEGS: usize = 24;
/// Vertex count for a sampled fallback arc or ellipse (`CURVE_SAMPLE_SEGS + 1`).
const CURVE_SAMPLE_PTS: usize = CURVE_SAMPLE_SEGS + 1;

/// Maximum segments generated when tessellating a single `LWPOLYLINE` bulge arc.
// resource-cap: MAX_BULGE_SEGS = 1
const MAX_BULGE_SEGS: usize = 24;

/// Maximum merged polygon ring vertices passed to planar ear clipping.
// resource-cap: MAX_EAR_CLIP_VERTS = 2
const MAX_EAR_CLIP_VERTS: usize = 4_096;

/// Minimum vector magnitude treated as non-degenerate.
const DIR_NORM_EPS: f64 = 1e-12;
/// Minimum linear radius, distance, or chord length treated as non-degenerate.
const GEOM_LEN_EPS: f64 = 1e-9;
/// Minimum angular or bulge magnitude treated as nonzero.
const ANGLE_EPS: f64 = 1e-6;
/// Tolerance for verifying uniform scaling / orthogonality under transforms.
const UNIFORM_SCALE_TOL: f64 = 1e-6;
/// Minimum squared cross-product norm for a non-collinear 3-point circle.
const CIRCLE_DENOM_EPS: f64 = 1e-18;

/// Tolerance used for 2D polygon ear-clipping and ray-crossing checks.
const POLY_EPS: f64 = 1e-12;

/// Summary produced when decoding one entity's proxy-graphics stream.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ProxyGraphicsSummary {
    pub(crate) chunk_count: usize,
    pub(crate) wires_emitted: usize,
    pub(crate) meshes_emitted: usize,
    pub(crate) texts_emitted: usize,
    pub(crate) rays_seen: usize,
    pub(crate) malformed: bool,
    /// A UTF-16 text chunk holds an unpaired surrogate.
    pub(crate) replaced_text: bool,
    /// Faces with triangles outside their outline.
    pub(crate) off_outline: usize,
    pub(crate) unsupported_opcodes: BTreeMap<u32, usize>,
}

#[derive(Debug, Clone, Default)]
struct SubentState {
    default_rgb: Option<[u8; 3]>,
    rgb: Option<[u8; 3]>,
    layer_id: Option<u64>,
    ltype_id: Option<u64>,
    material_id: Option<u64>,
    linewt: Option<i32>,
    fill_on: Option<bool>,
}

impl SubentState {
    fn color(&self) -> Option<Color> {
        self.rgb
            .or(self.default_rgb)
            .map(|[r, g, b]| Color::from_rgba8(r, g, b, 0xFF))
    }
}

struct EmitCtx<'a> {
    entity_key: ObjectKey,
    unit_scale: f64,
    owner_def: ProductDefinitionId,
    label: Option<&'a str>,
    wire_ord: u32,
    mesh_ord: u32,
    text_ord: u32,
    summary: ProxyGraphicsSummary,
}

const IDENTITY_4X4: [f64; 16] = [
    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
];

fn mul_4x4(a: &[f64; 16], b: &[f64; 16]) -> [f64; 16] {
    let mut out = [0.0; 16];
    for (a_row, out_row) in a.chunks_exact(4).zip(out.chunks_exact_mut(4)) {
        for (c, slot) in out_row.iter_mut().enumerate() {
            let mut sum = 0.0;
            for (a_val, b_row) in a_row.iter().zip(b.chunks_exact(4)) {
                if let Some(b_val) = b_row.get(c) {
                    sum += a_val * b_val;
                }
            }
            *slot = sum;
        }
    }
    out
}

fn xform_pt(mat: &[f64; 16], pt: [f64; 3], scale: f64) -> [f64; 3] {
    let out_x = mat[0] * pt[0] + mat[1] * pt[1] + mat[2] * pt[2] + mat[3];
    let out_y = mat[4] * pt[0] + mat[5] * pt[1] + mat[6] * pt[2] + mat[7];
    let out_z = mat[8] * pt[0] + mat[9] * pt[1] + mat[10] * pt[2] + mat[11];
    [out_x * scale, out_y * scale, out_z * scale]
}

fn xform_vec(m: &[f64; 16], v: [f64; 3]) -> [f64; 3] {
    [
        m[0] * v[0] + m[1] * v[1] + m[2] * v[2],
        m[4] * v[0] + m[5] * v[1] + m[6] * v[2],
        m[8] * v[0] + m[9] * v[1] + m[10] * v[2],
    ]
}

fn read_u32_le(bytes: &[u8], off: usize) -> Option<u32> {
    let arr: [u8; 4] = bytes.get(off..off.checked_add(4)?)?.try_into().ok()?;
    // endian-exception: reconstructed-scalar
    Some(u32::from_le_bytes(arr))
}

fn read_i32_le(bytes: &[u8], off: usize) -> Option<i32> {
    let arr: [u8; 4] = bytes.get(off..off.checked_add(4)?)?.try_into().ok()?;
    // endian-exception: reconstructed-scalar
    Some(i32::from_le_bytes(arr))
}

fn read_f64_le(bytes: &[u8], off: usize) -> Option<f64> {
    let arr: [u8; 8] = bytes.get(off..off.checked_add(8)?)?.try_into().ok()?;
    // endian-exception: reconstructed-scalar
    let val = f64::from_le_bytes(arr);
    val.is_finite().then_some(val)
}

fn read_pt3(bytes: &[u8], off: usize) -> Option<[f64; 3]> {
    Some([
        read_f64_le(bytes, off)?,
        read_f64_le(bytes, off.checked_add(8)?)?,
        read_f64_le(bytes, off.checked_add(16)?)?,
    ])
}

fn vec_norm(v: [f64; 3]) -> f64 {
    libm::sqrt(v[0] * v[0] + v[1] * v[1] + v[2] * v[2])
}

fn normalize(v: [f64; 3]) -> Option<[f64; 3]> {
    let n = vec_norm(v);
    (n.is_finite() && n > DIR_NORM_EPS).then_some([v[0] / n, v[1] / n, v[2] / n])
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn arbitrary_x_axis(normal: [f64; 3]) -> Option<[f64; 3]> {
    normalize(normal)?;
    Some(crate::space::arbitrary_axis_frame(normal).0)
}

/// Input bundle for [`decode_proxy_graphics`].
pub(crate) struct ProxyGraphicsInput<'a> {
    pub(crate) entity_key: ObjectKey,
    pub(crate) preview: &'a [u8],
    pub(crate) version: DwgVersion,
    pub(crate) codepage: u16,
    pub(crate) unit_scale: f64,
    pub(crate) owner_def: ProductDefinitionId,
    pub(crate) label: Option<&'a str>,
    pub(crate) default_color: Option<Color>,
    pub(crate) work: &'a cadmpeg_core::decode::WorkBudget,
}

/// Decodes `preview` proxy graphics for `entity_key` and emits wire bodies,
/// tessellations, and presentation texts into `ir` scaled by `unit_scale`.
pub(crate) fn decode_proxy_graphics(
    input: ProxyGraphicsInput<'_>,
    ir: &mut CadIr,
) -> ProxyGraphicsSummary {
    let ProxyGraphicsInput {
        entity_key,
        preview,
        version,
        codepage,
        unit_scale,
        owner_def,
        label,
        default_color,
        work,
    } = input;
    let mut emit = EmitCtx {
        entity_key,
        unit_scale,
        owner_def,
        label,
        wire_ord: 0,
        mesh_ord: 0,
        text_ord: 0,
        summary: ProxyGraphicsSummary::default(),
    };
    if preview.len() < 8 {
        emit.summary.malformed = true;
        return emit.summary;
    }
    let (Some(total_size), Some(chunk_count_u32)) =
        (read_u32_le(preview, 0), read_u32_le(preview, 4))
    else {
        emit.summary.malformed = true;
        return emit.summary;
    };
    let (Ok(total_len), Ok(chunk_count)) = (
        usize::try_from(total_size),
        usize::try_from(chunk_count_u32),
    ) else {
        emit.summary.malformed = true;
        return emit.summary;
    };
    if total_len != preview.len() || chunk_count > MAX_PG_CHUNKS {
        emit.summary.malformed = true;
        return emit.summary;
    }

    let mut xform_stack = vec![IDENTITY_4X4];
    let default_rgb = default_color.map(|c| {
        let [r, g, b, _] = c.to_rgba8();
        [r, g, b]
    });
    let mut state = SubentState {
        default_rgb,
        ..SubentState::default()
    };
    let mut offset: usize = 8;

    for _ in 0..chunk_count {
        let (Some(chunk_size_u32), Some(opcode)) = (
            read_u32_le(preview, offset),
            offset.checked_add(4).and_then(|o| read_u32_le(preview, o)),
        ) else {
            emit.summary.malformed = true;
            break;
        };
        let Ok(chunk_size) = usize::try_from(chunk_size_u32) else {
            emit.summary.malformed = true;
            break;
        };
        let Some(payload_len) = chunk_size.checked_sub(8) else {
            emit.summary.malformed = true;
            break;
        };
        let Some(mut chunk_end) = offset.checked_add(8) else {
            emit.summary.malformed = true;
            break;
        };
        let Some(payload) = take_at(preview, &mut chunk_end, payload_len) else {
            emit.summary.malformed = true;
            break;
        };
        offset = chunk_end;
        let Some(next_chunks) = emit.summary.chunk_count.checked_add(1) else {
            emit.summary.malformed = true;
            break;
        };
        emit.summary.chunk_count = next_chunks;

        let cur_xform = xform_stack.last().copied().unwrap_or(IDENTITY_4X4);
        match opcode {
            2 => {
                if let (Some(c), Some(r), Some(n)) = (
                    read_pt3(payload, 0),
                    read_f64_le(payload, 24),
                    read_pt3(payload, 32),
                ) {
                    emit_circle_or_arc(
                        &mut emit,
                        &cur_xform,
                        &CircleArcSpec {
                            center: c,
                            radius: r,
                            normal: n,
                            arc: None,
                        },
                        state.color(),
                        ir,
                    );
                }
            }
            3 => {
                if let (Some(p1), Some(p2), Some(p3)) = (
                    read_pt3(payload, 0),
                    read_pt3(payload, 24),
                    read_pt3(payload, 48),
                ) {
                    if let Some((center, radius, normal)) = circle_from_3pt(p1, p2, p3) {
                        emit_circle_or_arc(
                            &mut emit,
                            &cur_xform,
                            &CircleArcSpec {
                                center,
                                radius,
                                normal,
                                arc: None,
                            },
                            state.color(),
                            ir,
                        );
                    }
                }
            }
            4 => {
                if let (Some(c), Some(r), Some(n), Some(sv), Some(sweep)) = (
                    read_pt3(payload, 0),
                    read_f64_le(payload, 24),
                    read_pt3(payload, 32),
                    read_pt3(payload, 56),
                    read_f64_le(payload, 80),
                ) {
                    emit_circle_or_arc(
                        &mut emit,
                        &cur_xform,
                        &CircleArcSpec {
                            center: c,
                            radius: r,
                            normal: n,
                            arc: Some((sv, sweep)),
                        },
                        state.color(),
                        ir,
                    );
                }
            }
            5 => {
                if let (Some(p1), Some(p2), Some(p3)) = (
                    read_pt3(payload, 0),
                    read_pt3(payload, 24),
                    read_pt3(payload, 48),
                ) {
                    let pts = sample_arc_3pt(p1, p2, p3, 24)
                        .into_iter()
                        .map(|p| xform_pt(&cur_xform, p, emit.unit_scale))
                        .collect::<Vec<_>>();
                    emit_polyline_wire(&mut emit, pts, false, state.color(), ir);
                }
            }
            6 => {
                if let Some(pts) = read_point_list(payload, 0, &cur_xform, emit.unit_scale) {
                    emit_polyline_wire(&mut emit, pts, false, state.color(), ir);
                }
            }
            7 => {
                if let Some(pts) = read_point_list(payload, 0, &cur_xform, emit.unit_scale) {
                    emit_polyline_wire(&mut emit, pts, true, state.color(), ir);
                }
            }
            8 => {
                if let (Some(rows_u32), Some(cols_u32)) =
                    (read_u32_le(payload, 0), read_u32_le(payload, 4))
                {
                    if let (Ok(rows), Ok(cols)) =
                        (usize::try_from(rows_u32), usize::try_from(cols_u32))
                    {
                        if rows >= 2 && cols >= 2 {
                            if let Some(count) = rows.checked_mul(cols) {
                                if count <= MAX_PG_VERTS {
                                    emit_grid_mesh(
                                        &mut emit,
                                        GridSpec {
                                            payload,
                                            offset: 8,
                                            rows,
                                            cols,
                                        },
                                        &cur_xform,
                                        state.color(),
                                        ir,
                                    );
                                }
                            }
                        }
                    }
                }
            }
            9 => {
                emit_shell_mesh(&mut emit, payload, &cur_xform, state.color(), work, ir);
            }
            10 | 11 | 36 | 38 => {
                let is_utf16 = matches!(opcode, 36 | 38);
                let is_v2 = matches!(opcode, 11 | 38);
                if let Some((text, pos, normal, dir, height)) = decode_text_chunk(
                    payload,
                    is_utf16,
                    is_v2,
                    codepage,
                    &mut emit.summary.replaced_text,
                ) {
                    let world_pos = xform_pt(&cur_xform, pos, emit.unit_scale);
                    let world_dir = normalize(xform_vec(&cur_xform, dir));
                    let world_normal = normalize(xform_vec(&cur_xform, normal));
                    let scaled_h = height * emit.unit_scale;
                    emit_text_annotation(
                        &mut emit,
                        &text,
                        world_pos,
                        world_normal,
                        world_dir,
                        scaled_h,
                        ir,
                    );
                }
            }
            12 | 13 => {
                let Some(next_rays) = emit.summary.rays_seen.checked_add(1) else {
                    emit.summary.malformed = true;
                    break;
                };
                emit.summary.rays_seen = next_rays;
            }
            14 => {
                if let Some(code) = read_u32_le(payload, 0) {
                    let masked = code & 0xFFFF;
                    if masked == 0 || masked == 256 {
                        state.rgb = None;
                    } else if let Ok(idx) = u8::try_from(masked & 0xFF) {
                        state.rgb = Some(aci_rgb(idx));
                    }
                }
            }
            16 => {
                state.layer_id = read_u32_le(payload, 0).map(u64::from);
            }
            18 => {
                state.ltype_id = read_u32_le(payload, 0).map(u64::from);
            }
            19 | 24 | 26 | 27 | 28 => {}
            20 => {
                state.fill_on = read_u32_le(payload, 0).map(|v| v != 0);
            }
            22 => {
                if let Some(word) = read_u32_le(payload, 0) {
                    let b = word.to_le_bytes();
                    state.rgb = Some([b[2], b[1], b[0]]);
                }
            }
            23 => {
                state.linewt = read_i32_le(payload, 0);
            }
            25 => {}
            29 | 30 => {
                if payload.len() >= 128 && xform_stack.len() < MAX_XFORM_DEPTH {
                    let mut m = [0.0; 16];
                    let mut ok = true;
                    for (chunk, slot) in payload.chunks_exact(8).zip(m.iter_mut()) {
                        match read_f64_le(chunk, 0) {
                            Some(v) => *slot = v,
                            None => {
                                ok = false;
                                break;
                            }
                        }
                    }
                    if ok {
                        xform_stack.push(mul_4x4(&cur_xform, &m));
                    }
                }
            }
            31 => {
                if xform_stack.len() > 1 {
                    xform_stack.pop();
                }
            }
            32 => {
                if let Some(pts) = read_point_list(payload, 24, &cur_xform, emit.unit_scale) {
                    emit_polyline_wire(&mut emit, pts, false, state.color(), ir);
                }
            }
            33 => {
                if let Some(blen_u32) = read_u32_le(payload, 0) {
                    if let Ok(blen) = usize::try_from(blen_u32) {
                        if let Some(stream) =
                            4_usize.checked_add(blen).and_then(|e| payload.get(4..e))
                        {
                            if let Some((pts, closed)) =
                                decode_embedded_lwpolyline(stream, version, codepage)
                            {
                                let world_pts = pts
                                    .into_iter()
                                    .map(|p| xform_pt(&cur_xform, p, emit.unit_scale))
                                    .collect::<Vec<_>>();
                                emit_polyline_wire(&mut emit, world_pts, closed, state.color(), ir);
                            }
                        }
                    }
                }
            }
            34 => {
                if let Some(arr) = payload.get(..8).and_then(|s| <[u8; 8]>::try_from(s).ok()) {
                    // endian-exception: reconstructed-scalar
                    state.material_id = Some(u64::from_le_bytes(arr));
                }
            }
            44 => {
                if payload.len() >= 92 {
                    if let (Some(c), Some(n), Some(major), Some(minor), Some(sa), Some(ea)) = (
                        read_pt3(payload, 0),
                        read_pt3(payload, 24),
                        read_f64_le(payload, 48),
                        read_f64_le(payload, 56),
                        read_f64_le(payload, 64),
                        read_f64_le(payload, 72),
                    ) {
                        emit_ellipse_wire(
                            &mut emit,
                            &cur_xform,
                            EllipseSpec {
                                center: c,
                                normal: n,
                                major,
                                minor,
                                start_angle: sa,
                                end_angle: ea,
                            },
                            state.color(),
                            ir,
                        );
                    }
                }
            }
            other => {
                let count = emit.summary.unsupported_opcodes.entry(other).or_insert(0);
                let Some(next_count) = count.checked_add(1) else {
                    emit.summary.malformed = true;
                    break;
                };
                *count = next_count;
            }
        }
    }
    emit.summary
}

fn read_point_list(
    payload: &[u8],
    offset: usize,
    m: &[f64; 16],
    unit_scale: f64,
) -> Option<Vec<[f64; 3]>> {
    let count_u32 = read_u32_le(payload, offset)?;
    let count = usize::try_from(count_u32).ok()?;
    if count == 0 || count > MAX_PG_VERTS {
        return None;
    }
    let start = offset.checked_add(4)?;
    let mut out = Vec::with_capacity(count.min(64));
    for i in 0..count {
        let p = read_pt3(payload, start.checked_add(i.checked_mul(24)?)?)?;
        out.push(xform_pt(m, p, unit_scale));
    }
    Some(out)
}

fn circle_from_3pt(p1: [f64; 3], p2: [f64; 3], p3: [f64; 3]) -> Option<([f64; 3], f64, [f64; 3])> {
    let a = sub(p2, p1);
    let b = sub(p3, p1);
    let axb = cross(a, b);
    let denom = 2.0 * dot(axb, axb);
    if denom <= CIRCLE_DENOM_EPS || !denom.is_finite() {
        return None;
    }
    let aa = dot(a, a);
    let bb = dot(b, b);
    let term1 = cross(axb, a);
    let term2 = cross(b, axb);
    let cx = (term1[0] * bb + term2[0] * aa) / denom;
    let cy = (term1[1] * bb + term2[1] * aa) / denom;
    let cz = (term1[2] * bb + term2[2] * aa) / denom;
    let center = add(p1, [cx, cy, cz]);
    let radius = vec_norm(sub(p1, center));
    let normal = normalize(axb)?;
    (radius.is_finite() && radius > GEOM_LEN_EPS).then_some((center, radius, normal))
}

fn sample_arc_3pt(p1: [f64; 3], p2: [f64; 3], p3: [f64; 3], segs: usize) -> Vec<[f64; 3]> {
    let Some((center, radius, normal)) = circle_from_3pt(p1, p2, p3) else {
        return vec![p1, p2, p3];
    };
    let Some(axis_u) = normalize(sub(p1, center)) else {
        return vec![p1, p2, p3];
    };
    let axis_v = cross(normal, axis_u);
    let angle_of = |pt: [f64; 3]| {
        let delta = sub(pt, center);
        let mut ang = libm::atan2(dot(delta, axis_v), dot(delta, axis_u));
        if ang < 0.0 {
            ang += core::f64::consts::TAU;
        }
        ang
    };
    let a2 = angle_of(p2);
    let a3 = angle_of(p3);
    let sweep = if a2 <= a3 {
        a3
    } else {
        a3 - core::f64::consts::TAU
    };
    let Some(cap) = segs.checked_add(1) else {
        return vec![p1, p2, p3];
    };
    let mut pts = Vec::with_capacity(cap);
    for i in 0..=segs {
        let param =
            f64::from(u32::try_from(i).unwrap_or(0)) / f64::from(u32::try_from(segs).unwrap_or(1));
        let ang = sweep * param;
        let (sin_a, cos_a) = (libm::sin(ang), libm::cos(ang));
        pts.push([
            center[0] + radius * (cos_a * axis_u[0] + sin_a * axis_v[0]),
            center[1] + radius * (cos_a * axis_u[1] + sin_a * axis_v[1]),
            center[2] + radius * (cos_a * axis_u[2] + sin_a * axis_v[2]),
        ]);
    }
    pts
}

struct CircleArcSpec {
    center: [f64; 3],
    radius: f64,
    normal: [f64; 3],
    arc: Option<([f64; 3], f64)>,
}

fn emit_circle_or_arc(
    emit: &mut EmitCtx<'_>,
    m: &[f64; 16],
    spec: &CircleArcSpec,
    color: Option<Color>,
    ir: &mut CadIr,
) {
    let CircleArcSpec {
        center,
        radius,
        normal,
        arc,
    } = *spec;
    if !radius.is_finite() || radius <= GEOM_LEN_EPS {
        return;
    }
    let Some(u0) = arc
        .and_then(|(sv, _)| normalize(sv))
        .or_else(|| arbitrary_x_axis(normal))
    else {
        return;
    };
    let Some(n0) = normalize(normal) else {
        return;
    };
    let v0 = cross(n0, u0);
    let world_u = xform_vec(m, u0);
    let world_v = xform_vec(m, v0);
    let su = vec_norm(world_u);
    let sv = vec_norm(world_v);
    let uniform = (su - sv).abs() <= UNIFORM_SCALE_TOL * su.max(sv).max(1.0)
        && dot(world_u, world_v).abs() <= UNIFORM_SCALE_TOL * su * sv;

    if uniform && su > GEOM_LEN_EPS {
        let wc = xform_pt(m, center, emit.unit_scale);
        let (Some(ux), Some(uz)) = (normalize(world_u), normalize(cross(world_u, world_v))) else {
            return;
        };
        let world_rad = radius * su * emit.unit_scale;
        let Ok(circle) = CircleCurve::try_new(
            Point3::new(wc[0], wc[1], wc[2]),
            Vector3::new(uz[0], uz[1], uz[2]),
            Vector3::new(ux[0], ux[1], ux[2]),
            world_rad,
        ) else {
            return;
        };
        let ord = emit.wire_ord;
        let (Some(next_ord), Some(v_s_ord)) = (ord.checked_add(1), ord.checked_mul(2)) else {
            return;
        };
        let Some(v_e_ord) = v_s_ord.checked_add(1) else {
            return;
        };
        emit.wire_ord = next_ord;
        let curve_id = ids::curve_id(emit.entity_key, ord);
        ir.geometry.curves.push(Curve::new(
            curve_id.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)),
        ));
        let (param_range, ends) = match arc {
            Some((_, sweep))
                if sweep.is_finite()
                    && sweep.abs() > GEOM_LEN_EPS
                    && sweep.abs() < core::f64::consts::TAU - ANGLE_EPS =>
            {
                let (s, e) = if sweep >= 0.0 {
                    (0.0, sweep)
                } else {
                    (sweep, 0.0)
                };
                let uy = cross(uz, ux);
                let p_start = [
                    wc[0] + world_rad * (libm::cos(s) * ux[0] + libm::sin(s) * uy[0]),
                    wc[1] + world_rad * (libm::cos(s) * ux[1] + libm::sin(s) * uy[1]),
                    wc[2] + world_rad * (libm::cos(s) * ux[2] + libm::sin(s) * uy[2]),
                ];
                let p_end = [
                    wc[0] + world_rad * (libm::cos(e) * ux[0] + libm::sin(e) * uy[0]),
                    wc[1] + world_rad * (libm::cos(e) * ux[1] + libm::sin(e) * uy[1]),
                    wc[2] + world_rad * (libm::cos(e) * ux[2] + libm::sin(e) * uy[2]),
                ];
                let v_s = push_vertex(emit.entity_key, v_s_ord, p_start, ir);
                let v_e = push_vertex(emit.entity_key, v_e_ord, p_end, ir);
                (
                    Some([s, e]),
                    v_s.zip(v_e).map(|(start, end)| EdgeEnds { start, end }),
                )
            }
            _ => (None, None),
        };
        if push_wire_edge(
            &emit.entity_key,
            ord,
            WireEdgeSpec {
                curve_id,
                param_range,
                ends,
                color,
                label: emit.label,
                owner_def: &emit.owner_def,
            },
            ir,
        ) {
            if let Some(next_wires) = emit.summary.wires_emitted.checked_add(1) {
                emit.summary.wires_emitted = next_wires;
            } else {
                emit.summary.malformed = true;
            }
        }
        return;
    }

    let sweep = arc.map_or(core::f64::consts::TAU, |(_, sw)| sw);
    let mut pts = Vec::with_capacity(CURVE_SAMPLE_PTS);
    for i in 0..=CURVE_SAMPLE_SEGS {
        let t = f64::from(u32::try_from(i).unwrap_or(0))
            / f64::from(u32::try_from(CURVE_SAMPLE_SEGS).unwrap_or(1));
        let ang = sweep * t;
        let (s, c) = (libm::sin(ang), libm::cos(ang));
        let lp = [
            center[0] + radius * (c * u0[0] + s * v0[0]),
            center[1] + radius * (c * u0[1] + s * v0[1]),
            center[2] + radius * (c * u0[2] + s * v0[2]),
        ];
        pts.push(xform_pt(m, lp, emit.unit_scale));
    }
    emit_polyline_wire(emit, pts, arc.is_none(), color, ir);
}

#[derive(Clone, Copy)]
struct EllipseSpec {
    center: [f64; 3],
    normal: [f64; 3],
    major: f64,
    minor: f64,
    start_angle: f64,
    end_angle: f64,
}

fn emit_ellipse_wire(
    emit: &mut EmitCtx<'_>,
    m: &[f64; 16],
    spec: EllipseSpec,
    color: Option<Color>,
    ir: &mut CadIr,
) {
    let EllipseSpec {
        center,
        normal,
        major,
        minor,
        start_angle,
        end_angle,
    } = spec;
    if !major.is_finite() || !minor.is_finite() || major <= GEOM_LEN_EPS || minor <= GEOM_LEN_EPS {
        return;
    }
    let (Some(ux0), Some(n0)) = (arbitrary_x_axis(normal), normalize(normal)) else {
        return;
    };
    let uy0 = cross(n0, ux0);
    let wu = xform_vec(m, ux0);
    let wv = xform_vec(m, uy0);
    if let (Some(rx), Some(rz)) = (normalize(wu), normalize(cross(wu, wv))) {
        let su = vec_norm(wu);
        let sv = vec_norm(wv);
        if (su - sv).abs() <= UNIFORM_SCALE_TOL * su.max(sv).max(1.0) {
            let wc = xform_pt(m, center, emit.unit_scale);
            if let Ok((ellipse, shift)) = EllipseCurve::try_from_semiaxes(
                Point3::new(wc[0], wc[1], wc[2]),
                Vector3::new(rz[0], rz[1], rz[2]),
                Vector3::new(rx[0], rx[1], rx[2]),
                [major, minor].map(|radius| radius * su * emit.unit_scale),
            ) {
                let ord = emit.wire_ord;
                let Some(next_ord) = ord.checked_add(1) else {
                    return;
                };
                emit.wire_ord = next_ord;
                let curve_id = ids::curve_id(emit.entity_key, ord);
                ir.geometry.curves.push(Curve::new(
                    curve_id.clone(),
                    CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse)),
                ));
                let range = (start_angle.is_finite()
                    && end_angle.is_finite()
                    && end_angle > start_angle
                    && end_angle - start_angle < core::f64::consts::TAU - ANGLE_EPS)
                    .then_some([start_angle + shift, end_angle + shift]);
                if push_wire_edge(
                    &emit.entity_key,
                    ord,
                    WireEdgeSpec {
                        curve_id,
                        param_range: range,
                        ends: None,
                        color,
                        label: emit.label,
                        owner_def: &emit.owner_def,
                    },
                    ir,
                ) {
                    if let Some(next_wires) = emit.summary.wires_emitted.checked_add(1) {
                        emit.summary.wires_emitted = next_wires;
                    } else {
                        emit.summary.malformed = true;
                    }
                }
                return;
            }
        }
    }

    let span = end_angle - start_angle;
    let mut pts = Vec::with_capacity(CURVE_SAMPLE_PTS);
    for i in 0..=CURVE_SAMPLE_SEGS {
        let t = f64::from(u32::try_from(i).unwrap_or(0))
            / f64::from(u32::try_from(CURVE_SAMPLE_SEGS).unwrap_or(1));
        let ang = start_angle + span * t;
        let (s, c) = (libm::sin(ang), libm::cos(ang));
        let lp = [
            center[0] + major * c * ux0[0] + minor * s * uy0[0],
            center[1] + major * c * ux0[1] + minor * s * uy0[1],
            center[2] + major * c * ux0[2] + minor * s * uy0[2],
        ];
        pts.push(xform_pt(m, lp, emit.unit_scale));
    }
    emit_polyline_wire(emit, pts, false, color, ir);
}

fn emit_polyline_wire(
    emit: &mut EmitCtx<'_>,
    mut pts: Vec<[f64; 3]>,
    closed: bool,
    color: Option<Color>,
    ir: &mut CadIr,
) {
    if closed && pts.len() >= 3 {
        if let (Some(&first), Some(&last)) = (pts.first(), pts.last()) {
            if vec_norm(sub(first, last)) > GEOM_LEN_EPS {
                pts.push(first);
            }
        }
    }
    if pts.len() < 2 {
        return;
    }
    let ord = emit.wire_ord;
    let (Some(next_ord), Some(v_s_ord)) = (ord.checked_add(1), ord.checked_mul(2)) else {
        return;
    };
    let Some(v_e_ord) = v_s_ord.checked_add(1) else {
        return;
    };
    emit.wire_ord = next_ord;
    let curve_id: CurveId = ids::curve_id(emit.entity_key, ord);
    let geometry = if pts.len() == 2 {
        let d = sub(pts[1], pts[0]);
        let len = vec_norm(d);
        if len <= DIR_NORM_EPS {
            return;
        }
        let Ok(line) = LineCurve::try_new(
            Point3::new(pts[0][0], pts[0][1], pts[0][2]),
            Vector3::new(d[0] / len, d[1] / len, d[2] / len),
        ) else {
            return;
        };
        ir.geometry.curves.push(Curve::new(
            curve_id.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Line(line)),
        ));
        let vs = push_vertex(emit.entity_key, v_s_ord, pts[0], ir);
        let ve = push_vertex(emit.entity_key, v_e_ord, pts[1], ir);
        let ends = vs.zip(ve).map(|(start, end)| EdgeEnds { start, end });
        if push_wire_edge(
            &emit.entity_key,
            ord,
            WireEdgeSpec {
                curve_id,
                param_range: Some([0.0, len]),
                ends,
                color,
                label: emit.label,
                owner_def: &emit.owner_def,
            },
            ir,
        ) {
            if let Some(next_wires) = emit.summary.wires_emitted.checked_add(1) {
                emit.summary.wires_emitted = next_wires;
            } else {
                emit.summary.malformed = true;
            }
        }
        return;
    } else {
        let raw_pts = pts
            .iter()
            .map(|p| Point3::new(p[0], p[1], p[2]))
            .collect::<Vec<_>>();
        let Some((first, rest)) = raw_pts.split_first() else {
            return;
        };
        let mut members = NonEmptyMembers::one(*first);
        for p in rest {
            members.push(*p);
        }
        let Ok(poly) =
            PolylineCurve::new(PolylineSamples::Unparameterized { points: members }, 0.0)
        else {
            return;
        };
        CurveGeometry::Solved(SolvedCurveGeometry::Polyline(poly))
    };

    ir.geometry
        .curves
        .push(Curve::new(curve_id.clone(), geometry));
    let ends = if closed {
        None
    } else {
        let vs = push_vertex(emit.entity_key, v_s_ord, pts[0], ir);
        let ve = pts
            .last()
            .copied()
            .and_then(|last_pt| push_vertex(emit.entity_key, v_e_ord, last_pt, ir));
        vs.zip(ve).map(|(start, end)| EdgeEnds { start, end })
    };
    if push_wire_edge(
        &emit.entity_key,
        ord,
        WireEdgeSpec {
            curve_id,
            param_range: None,
            ends,
            color,
            label: emit.label,
            owner_def: &emit.owner_def,
        },
        ir,
    ) {
        if let Some(next_wires) = emit.summary.wires_emitted.checked_add(1) {
            emit.summary.wires_emitted = next_wires;
        } else {
            emit.summary.malformed = true;
        }
    }
}

fn push_vertex(entity_key: ObjectKey, v_ord: u32, p: [f64; 3], ir: &mut CadIr) -> Option<VertexId> {
    let fp = FinitePoint3::new(Point3::new(p[0], p[1], p[2]))?;
    let pt_id = ids::point_id(entity_key, v_ord);
    let vid = ids::vertex_id(entity_key, v_ord);
    ir.geometry.points.push(Point::new(pt_id.clone(), fp, None));
    ir.geometry.vertices.push(Vertex::new(vid.clone(), pt_id));
    Some(vid)
}

struct WireEdgeSpec<'a> {
    curve_id: CurveId,
    param_range: Option<[f64; 2]>,
    ends: Option<EdgeEnds>,
    color: Option<Color>,
    label: Option<&'a str>,
    owner_def: &'a ProductDefinitionId,
}

fn push_wire_edge(
    entity_key: &ObjectKey,
    ord: u32,
    spec: WireEdgeSpec<'_>,
    ir: &mut CadIr,
) -> bool {
    let WireEdgeSpec {
        curve_id,
        param_range,
        ends,
        color,
        label,
        owner_def,
    } = spec;
    let entity_key = *entity_key;
    let Ok(carrier) = EdgeCarrier::new(Some(curve_id), param_range) else {
        return false;
    };
    let eid: EdgeId = ids::edge_id(entity_key, ord);
    let sid = ids::shell_id(entity_key, ord);
    let rid = ids::region_id(entity_key, ord);
    let bid = ids::pg_body_id(entity_key, ord);
    ir.geometry.edges.push(Edge {
        ends,
        ..Edge::new(eid.clone(), carrier)
    });
    ir.geometry
        .shells
        .push(Shell::with_wire_edge(sid.clone(), rid.clone(), eid));
    ir.geometry
        .regions
        .push(Region::new(rid, bid.clone(), vec![sid]));
    ir.geometry.bodies.push(Body {
        color,
        name: label.map(str::to_owned),
        ..Body::new(bid.clone(), BodyKind::Wire)
    });
    if let Some(def) = ir
        .model
        .product_definitions
        .iter_mut()
        .find(|d| d.id == *owner_def)
    {
        def.bodies.push(bid);
    }
    true
}

#[derive(Clone, Copy)]
struct GridSpec<'a> {
    payload: &'a [u8],
    offset: usize,
    rows: usize,
    cols: usize,
}

fn emit_grid_mesh(
    emit: &mut EmitCtx<'_>,
    grid: GridSpec<'_>,
    m: &[f64; 16],
    color: Option<Color>,
    ir: &mut CadIr,
) {
    let GridSpec {
        payload,
        offset,
        rows,
        cols,
    } = grid;
    let Some(count) = rows.checked_mul(cols) else {
        return;
    };
    let mut vertices = Vec::with_capacity(count.min(256));
    for i in 0..count {
        let Some(off) = i.checked_mul(24).and_then(|v| offset.checked_add(v)) else {
            return;
        };
        let Some(p) = read_pt3(payload, off) else {
            return;
        };
        let wp = xform_pt(m, p, emit.unit_scale);
        vertices.push(Point3::new(wp[0], wp[1], wp[2]));
    }
    let (Some(row_pairs), Some(col_pairs)) = (rows.checked_sub(1), cols.checked_sub(1)) else {
        return;
    };
    let mut triangles = Vec::new();
    for r in 0..row_pairs {
        let Some(r_base) = r.checked_mul(cols) else {
            return;
        };
        let Some(r_next_base) = r_base.checked_add(cols) else {
            return;
        };
        for c in 0..col_pairs {
            let Some(v0) = r_base.checked_add(c) else {
                return;
            };
            let Some(v1) = v0.checked_add(1) else {
                return;
            };
            let Some(v3) = r_next_base.checked_add(c) else {
                return;
            };
            let Some(v2) = v3.checked_add(1) else {
                return;
            };
            let (Ok(i0), Ok(i1), Ok(i2), Ok(i3)) = (
                u32::try_from(v0),
                u32::try_from(v1),
                u32::try_from(v2),
                u32::try_from(v3),
            ) else {
                return;
            };
            triangles.extend(fan_indices([i0, i1, i2, i3]));
        }
    }
    push_tessellation(emit, vertices, triangles, color, ir);
}

fn emit_shell_mesh(
    emit: &mut EmitCtx<'_>,
    payload: &[u8],
    m: &[f64; 16],
    color: Option<Color>,
    work: &cadmpeg_core::decode::WorkBudget,
    ir: &mut CadIr,
) {
    let Some(nv_u32) = read_u32_le(payload, 0) else {
        return;
    };
    let Ok(nv) = usize::try_from(nv_u32) else {
        return;
    };
    if !(3..=MAX_PG_VERTS).contains(&nv) {
        return;
    }
    let mut off = 4_usize;
    let mut vertices = Vec::with_capacity(nv.min(256));
    for _ in 0..nv {
        let Some(p) = read_pt3(payload, off) else {
            return;
        };
        let Some(next_off) = off.checked_add(24) else {
            return;
        };
        off = next_off;
        let wp = xform_pt(m, p, emit.unit_scale);
        vertices.push(Point3::new(wp[0], wp[1], wp[2]));
    }
    let Some(nf_u32) = read_u32_le(payload, off) else {
        return;
    };
    let Some(next_off) = off.checked_add(4) else {
        return;
    };
    off = next_off;
    let Ok(nf) = usize::try_from(nf_u32) else {
        return;
    };
    if nf == 0 || nf > MAX_PG_FACE_LIST {
        return;
    }
    let mut face_list = Vec::with_capacity(nf.min(256));
    for _ in 0..nf {
        let Some(val) = read_i32_le(payload, off) else {
            return;
        };
        let Some(next_off) = off.checked_add(4) else {
            return;
        };
        off = next_off;
        face_list.push(val);
    }

    let mut triangles = Vec::new();
    let mut pos = 0_usize;
    while let Some(&raw_count) = face_list.get(pos) {
        let Some(next_pos) = pos.checked_add(1) else {
            emit.summary.malformed = true;
            break;
        };
        pos = next_pos;
        if raw_count < 3 {
            let Ok(skip) = usize::try_from(raw_count.unsigned_abs()) else {
                emit.summary.malformed = true;
                break;
            };
            let Some(skip_end) = pos.checked_add(skip) else {
                emit.summary.malformed = true;
                break;
            };
            if skip_end > face_list.len() {
                emit.summary.malformed = true;
                break;
            }
            pos = skip_end;
            continue;
        }
        let Ok(n) = usize::try_from(raw_count) else {
            emit.summary.malformed = true;
            break;
        };
        let Some(outer_slice) = take_at(&face_list, &mut pos, n) else {
            emit.summary.malformed = true;
            break;
        };
        let mut outer = Vec::new();
        if outer.try_reserve_exact(n).is_err() {
            emit.summary.malformed = true;
            break;
        }
        for &idx in outer_slice {
            if let Ok(u) = u32::try_from(idx) {
                if usize::try_from(u).is_ok_and(|ui| ui < nv) {
                    outer.push(u);
                }
            }
        }
        let mut holes: Vec<Vec<u32>> = Vec::new();
        let mut truncated = false;
        while let Some(&raw_hole) = face_list.get(pos) {
            if raw_hole >= 0 {
                break;
            }
            let Ok(hlen) = usize::try_from(raw_hole.unsigned_abs()) else {
                emit.summary.malformed = true;
                truncated = true;
                break;
            };
            let Some(next_pos) = pos.checked_add(1) else {
                emit.summary.malformed = true;
                truncated = true;
                break;
            };
            pos = next_pos;
            let Some(hole_slice) = take_at(&face_list, &mut pos, hlen) else {
                emit.summary.malformed = true;
                truncated = true;
                break;
            };
            let mut hole = Vec::new();
            if hole.try_reserve_exact(hlen).is_err() {
                emit.summary.malformed = true;
                truncated = true;
                break;
            }
            for &idx in hole_slice {
                if let Ok(u) = u32::try_from(idx) {
                    if usize::try_from(u).is_ok_and(|ui| ui < nv) {
                        hole.push(u);
                    }
                }
            }
            if hole.len() >= 3 {
                holes.push(hole);
            }
        }
        if outer.len() >= 3 {
            let off_outline = &mut emit.summary.off_outline;
            triangulate_face_with_holes(
                &vertices,
                &outer,
                &holes,
                work,
                &mut triangles,
                off_outline,
            );
        }
        if truncated {
            break;
        }
    }

    push_tessellation(emit, vertices, triangles, color, ir);
}

fn pt_arr(p: Point3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

fn signed_area_2d(pts: &[[f64; 2]]) -> f64 {
    let Some((&first, _)) = pts.split_first() else {
        return 0.0;
    };
    let mut sum = 0.0;
    for pair in pts.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        sum += a[0] * b[1] - b[0] * a[1];
    }
    if let Some(&last) = pts.last() {
        sum += last[0] * first[1] - first[0] * last[1];
    }
    0.5 * sum
}

fn orient_2d(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

fn point_in_triangle_2d(p: [f64; 2], a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> bool {
    let o1 = orient_2d(a, b, p);
    let o2 = orient_2d(b, c, p);
    let o3 = orient_2d(c, a, p);
    o1 >= -POLY_EPS && o2 >= -POLY_EPS && o3 >= -POLY_EPS
}

fn push_polygon(
    vertices: &[Point3],
    outer: &[u32],
    out: &mut Vec<[u32; 3]>,
    off_outline: &mut usize,
) {
    let mut ring: Vec<cadmpeg_ir::math::Point3> = Vec::with_capacity(outer.len());
    for &raw in outer {
        let Ok(idx) = usize::try_from(raw) else {
            return;
        };
        let Some(&v) = vertices.get(idx) else {
            return;
        };
        let p = pt_arr(v);
        ring.push(cadmpeg_ir::math::Point3::new(p[0], p[1], p[2]));
    }
    let mut local: Vec<[usize; 3]> = Vec::new();
    if !cadmpeg_tessellate::polygon(&ring, cadmpeg_tessellate::POLYGON_EAR_LIMIT, &mut local) {
        if let Some(next) = off_outline.checked_add(1) {
            *off_outline = next;
        }
    }
    for [a, b, c] in local {
        out.push([outer[a], outer[b], outer[c]]);
    }
}

fn triangulate_face_with_holes(
    vertices: &[Point3],
    outer: &[u32],
    holes: &[Vec<u32>],
    work: &cadmpeg_core::decode::WorkBudget,
    out: &mut Vec<[u32; 3]>,
    off_outline: &mut usize,
) {
    if holes.is_empty() {
        if outer.len() == 3 {
            out.push([outer[0], outer[1], outer[2]]);
        } else if work.charge_by(outer.len()) {
            push_polygon(vertices, outer, out, off_outline);
        }
        return;
    }
    let Some(total_ring_verts) = holes.iter().try_fold(outer.len(), |acc, h| {
        acc.checked_add(h.len()).and_then(|v| v.checked_add(2))
    }) else {
        return;
    };
    // A face whose holes make the ring too long to cut is cut without them,
    // and reported.
    if total_ring_verts > MAX_EAR_CLIP_VERTS {
        if work.charge_by(outer.len()) {
            let counted = off_outline.checked_add(1).unwrap_or(*off_outline);
            push_polygon(vertices, outer, out, off_outline);
            *off_outline = counted;
        }
        return;
    }
    // Newell normal on outer loop to choose a stable projection plane.
    let mut normal = [0.0; 3];
    let Some((&first_outer, _)) = outer.split_first() else {
        return;
    };
    let Some(&last_outer) = outer.last() else {
        return;
    };
    for (raw_a, raw_b) in outer
        .windows(2)
        .map(|w| (w[0], w[1]))
        .chain(core::iter::once((last_outer, first_outer)))
    {
        let (Ok(ia), Ok(ib)) = (usize::try_from(raw_a), usize::try_from(raw_b)) else {
            return;
        };
        let a = pt_arr(vertices[ia]);
        let b = pt_arr(vertices[ib]);
        normal[0] += (a[1] - b[1]) * (a[2] + b[2]);
        normal[1] += (a[2] - b[2]) * (a[0] + b[0]);
        normal[2] += (a[0] - b[0]) * (a[1] + b[1]);
    }
    let Some(n) = normalize(normal) else {
        push_polygon(vertices, outer, out, off_outline);
        return;
    };
    let Some(ax_u) = arbitrary_x_axis(n) else {
        push_polygon(vertices, outer, out, off_outline);
        return;
    };
    let ax_v = cross(n, ax_u);
    let Ok(base_i) = usize::try_from(outer[0]) else {
        return;
    };
    let base = pt_arr(vertices[base_i]);
    let proj = |idx: u32| -> [f64; 2] {
        let p = sub(pt_arr(vertices[usize::try_from(idx).unwrap_or(0)]), base);
        [dot(p, ax_u), dot(p, ax_v)]
    };

    // The projected corners, the outline's and then those of each hole.
    let mut ids = outer.to_vec();
    let mut points: Vec<[f64; 2]> = ids.iter().copied().map(proj).collect();
    if signed_area_2d(&points) < 0.0 {
        ids.reverse();
        points.reverse();
    }
    let outline: Vec<usize> = (0..ids.len()).collect();
    let mut joined_len = outline.len();
    let mut hole_rings: Vec<Vec<usize>> = Vec::with_capacity(holes.len());
    for hole in holes {
        let mut h_idx = hole.clone();
        let mut h_2d: Vec<[f64; 2]> = h_idx.iter().copied().map(proj).collect();
        let area = signed_area_2d(&h_2d);
        if area.abs() <= POLY_EPS {
            continue;
        }
        if area > 0.0 {
            h_idx.reverse();
            h_2d.reverse();
        }
        let Some(len) = joined_len
            .checked_add(h_idx.len())
            .and_then(|len| len.checked_add(2))
        else {
            return;
        };
        joined_len = len;
        if !work.charge_by(joined_len) {
            return;
        }
        let base = points.len();
        points.append(&mut h_2d);
        ids.append(&mut h_idx);
        hole_rings.push((base..points.len()).collect());
    }
    // A face with a hole that the outline cannot be joined to is cut without
    // its holes, and reported.
    let Ok(joined) = cadmpeg_tessellate::bridge_holes(&points, outline, hole_rings) else {
        let counted = off_outline.checked_add(1).unwrap_or(*off_outline);
        push_polygon(vertices, outer, out, off_outline);
        *off_outline = counted;
        return;
    };
    let poly_idx: Vec<u32> = joined.iter().map(|&at| ids[at]).collect();
    let poly_2d: Vec<[f64; 2]> = joined.iter().map(|&at| points[at]).collect();

    let start_len = out.len();
    ear_clip_2d(&poly_idx, &poly_2d, work, out);
    if out.len() == start_len {
        push_polygon(vertices, outer, out, off_outline);
    }
}

fn ear_clip_2d(
    indices: &[u32],
    pts: &[[f64; 2]],
    work: &cadmpeg_core::decode::WorkBudget,
    out: &mut Vec<[u32; 3]>,
) {
    let total = pts.len();
    if !(3..=MAX_EAR_CLIP_VERTS).contains(&total) {
        return;
    }
    let Some(last_i) = total.checked_sub(1) else {
        return;
    };
    let mut prev = Vec::with_capacity(total);
    let mut next = Vec::with_capacity(total);
    for i in 0..total {
        prev.push(if i == 0 {
            last_i
        } else {
            let Some(p) = i.checked_sub(1) else {
                return;
            };
            p
        });
        let Some(n) = i.checked_add(1) else {
            return;
        };
        next.push(if n == total { 0 } else { n });
    }
    let mut alive = total;
    let mut cur = 0_usize;
    let mut skipped = 0_usize;

    while alive > 3 && skipped < alive {
        if !work.charge() {
            return;
        }
        let ia = prev[cur];
        let ib = cur;
        let ic = next[cur];
        let (a, b, c) = (pts[ia], pts[ib], pts[ic]);
        if orient_2d(a, b, c) > POLY_EPS {
            let mut empty = true;
            let mut probe = next[ic];
            while probe != ia {
                if !work.charge() {
                    return;
                }
                if indices[probe] != indices[ia]
                    && indices[probe] != indices[ib]
                    && indices[probe] != indices[ic]
                    && point_in_triangle_2d(pts[probe], a, b, c)
                {
                    empty = false;
                    break;
                }
                probe = next[probe];
            }
            if empty {
                out.push([indices[ia], indices[ib], indices[ic]]);
                next[ia] = ic;
                prev[ic] = ia;
                cur = ic;
                let Some(next_alive) = alive.checked_sub(1) else {
                    return;
                };
                alive = next_alive;
                skipped = 0;
                continue;
            }
        }
        cur = ic;
        let Some(next_skipped) = skipped.checked_add(1) else {
            return;
        };
        skipped = next_skipped;
    }
    if alive == 3 {
        out.push([indices[prev[cur]], indices[cur], indices[next[cur]]]);
    }
}

fn push_tessellation(
    emit: &mut EmitCtx<'_>,
    vertices: Vec<Point3>,
    triangles: Vec<[u32; 3]>,
    color: Option<Color>,
    ir: &mut CadIr,
) {
    if triangles.is_empty() || vertices.len() < 3 {
        return;
    }
    let ord = emit.mesh_ord;
    let Some(next_ord) = ord.checked_add(1) else {
        return;
    };
    emit.mesh_ord = next_ord;
    let tid = ids::pg_tess_id(emit.entity_key, ord);
    let mesh = TessellationMesh::List {
        vertices,
        triangles,
    };
    if let Ok(tess) = Tessellation::new(tid, mesh, Vec::new()) {
        let of = Meshed::Definition {
            definition: emit.owner_def.clone(),
            name: emit
                .label
                .and_then(|s| cadmpeg_core::text::NonBlankString::new(s.to_owned())),
            color,
            visible: None,
        };
        ir.model.tessellations.push(tess.with_of(of));
        if let Some(next_meshes) = emit.summary.meshes_emitted.checked_add(1) {
            emit.summary.meshes_emitted = next_meshes;
        } else {
            emit.summary.malformed = true;
        }
    }
}

type DecodedTextChunk = (String, [f64; 3], [f64; 3], [f64; 3], f64);

fn decode_text_chunk(
    payload: &[u8],
    is_utf16: bool,
    is_v2: bool,
    codepage: u16,
    replaced_text: &mut bool,
) -> Option<DecodedTextChunk> {
    let pos = read_pt3(payload, 0)?;
    let normal = read_pt3(payload, 24)?;
    let dir = read_pt3(payload, 48)?;
    let mut off = 72_usize;
    let text = if is_utf16 {
        let tail = payload.get(off..)?;
        let mut end = 0_usize;
        let mut units = 0_usize;
        let mut saw_nul = false;
        for chunk in tail.chunks_exact(2) {
            if chunk[0] == 0 && chunk[1] == 0 {
                saw_nul = true;
                break;
            }
            end = end.checked_add(2)?;
            units = units.checked_add(1)?;
        }
        if !saw_nul {
            return None;
        }
        let raw = tail.get(..end)?;
        *replaced_text |= cadmpeg_core::decode::utf16le_text(raw, units, true).is_err();
        let s = cadmpeg_core::decode::utf16le_lossy_text(raw, units, true).ok()?;
        let padded = end.checked_add(2)?.checked_add(3)? & !3;
        off = off.checked_add(padded)?;
        s
    } else {
        let tail = payload.get(off..)?;
        let end = tail.iter().position(|&b| b == 0)?;
        let s = crate::bits::decode_codepage_bytes(tail.get(..end)?, codepage);
        let raw_len = end.checked_add(1)?.min(tail.len());
        let padded = raw_len.checked_add(3)? & !3;
        off = off.checked_add(padded)?;
        s
    };
    if is_v2 {
        off = off.checked_add(8)?;
    }
    let height = read_f64_le(payload, off)?;
    (!text.trim().is_empty() && height.is_finite() && height > 0.0)
        .then_some((text, pos, normal, dir, height))
}

fn emit_text_annotation(
    emit: &mut EmitCtx<'_>,
    text: &str,
    pos: [f64; 3],
    normal: Option<[f64; 3]>,
    dir: Option<[f64; 3]>,
    height: f64,
    ir: &mut CadIr,
) {
    let ord = emit.text_ord;
    let Some(next_ord) = ord.checked_add(1) else {
        return;
    };
    emit.text_ord = next_ord;
    let id = ids::pmi_id(&format!("pg-text-{ord}"), emit.entity_key);
    let placement = match (normal, dir) {
        (Some(n), Some(d)) => {
            if let Some(yn) = normalize(cross(n, d)) {
                Transform::affine([
                    [d[0], yn[0], n[0], pos[0]],
                    [d[1], yn[1], n[1], pos[1]],
                    [d[2], yn[2], n[2], pos[2]],
                ])
                .map(Placement::plane)
                .or_else(|| {
                    FinitePoint3::new(Point3::new(pos[0], pos[1], pos[2])).map(Placement::Point)
                })
            } else {
                FinitePoint3::new(Point3::new(pos[0], pos[1], pos[2])).map(Placement::Point)
            }
        }
        _ => FinitePoint3::new(Point3::new(pos[0], pos[1], pos[2])).map(Placement::Point),
    };
    let text_style = PositiveLength::new(height).map(|h| TextStyle {
        height: Some(h),
        ..TextStyle::default()
    });
    let pres = Presentation {
        form: Some(PresentationForm::Note),
        text: Some(text.to_owned()),
        placement,
        anchor: None,
        text_style,
        semantics: Vec::new(),
        curves: Vec::new(),
        assets: Vec::new(),
    };
    ir.model.pmi.push(PmiAnnotation::new(
        id,
        vec![cadmpeg_ir::references::InstanceTarget::new(
            cadmpeg_ir::pmi::PmiTarget::Product {
                product: emit.owner_def.clone(),
            },
        )],
        PmiDefinition::Presentation(pres),
    ));
    if let Some(next_texts) = emit.summary.texts_emitted.checked_add(1) {
        emit.summary.texts_emitted = next_texts;
    } else {
        emit.summary.malformed = true;
    }
}

/// Decodes an embedded `LWPOLYLINE` bit-stream (`opcode 33`), expanding bulge
/// segments into sampled 3D points.
fn decode_embedded_lwpolyline(
    stream: &[u8],
    version: DwgVersion,
    codepage: u16,
) -> Option<(Vec<[f64; 3]>, bool)> {
    let mut r = BitReader::new(stream, version, codepage).ok()?;
    let flags = r.read_bs().ok()?;
    let _const_width = if (flags & 4) != 0 {
        r.read_bd().ok()?
    } else {
        0.0
    };
    let elevation = if (flags & 8) != 0 {
        r.read_bd().ok()?
    } else {
        0.0
    };
    let _thickness = if (flags & 2) != 0 {
        r.read_bd().ok()?
    } else {
        0.0
    };
    let extrusion = if (flags & 1) != 0 {
        r.read_3bd().ok()?
    } else {
        [0.0, 0.0, 1.0]
    };
    let num_pts = usize::try_from(r.read_bl().ok()?).ok()?;
    if !(2..=MAX_PG_VERTS).contains(&num_pts) {
        return None;
    }
    let num_bulges = if (flags & 16) != 0 {
        usize::try_from(r.read_bl().ok()?).ok()?
    } else {
        0
    };
    let num_vertexids = if version.is_at_least_r2010() && (flags & 1024) != 0 {
        usize::try_from(r.read_bl().ok()?).ok()?
    } else {
        0
    };
    let num_widths = if (flags & 32) != 0 {
        usize::try_from(r.read_bl().ok()?).ok()?
    } else {
        0
    };
    if num_bulges > MAX_PG_VERTS || num_vertexids > MAX_PG_VERTS || num_widths > MAX_PG_VERTS {
        return None;
    }

    let mut pts_2d = Vec::with_capacity(num_pts.min(64));
    let mut prev = [0.0; 2];
    for i in 0..num_pts {
        let pt = if i == 0 || !version.is_at_least_r2000() {
            r.read_2rd().ok()?
        } else {
            [r.read_dd(prev[0]).ok()?, r.read_dd(prev[1]).ok()?]
        };
        prev = pt;
        pts_2d.push(pt);
    }
    let mut bulges = Vec::with_capacity(num_bulges.min(64));
    for _ in 0..num_bulges {
        bulges.push(r.read_bd().ok()?);
    }
    let closed = (flags & 512) != 0;

    let ax_z = normalize(extrusion).unwrap_or([0.0, 0.0, 1.0]);
    let ax_x = arbitrary_x_axis(ax_z).unwrap_or([1.0, 0.0, 0.0]);
    let ax_y = cross(ax_z, ax_x);
    let to_3d = |p: [f64; 2]| -> [f64; 3] {
        [
            p[0] * ax_x[0] + p[1] * ax_y[0] + elevation * ax_z[0],
            p[0] * ax_x[1] + p[1] * ax_y[1] + elevation * ax_z[1],
            p[0] * ax_x[2] + p[1] * ax_y[2] + elevation * ax_z[2],
        ]
    };

    let seg_count = if closed {
        num_pts
    } else {
        num_pts.checked_sub(1)?
    };
    let mut out = Vec::new();
    for i in 0..seg_count {
        let p0 = pts_2d[i];
        let next_i = i.checked_add(1).map(|n| if n == num_pts { 0 } else { n })?;
        let p1 = pts_2d[next_i];
        let bulge = bulges.get(i).copied().unwrap_or(0.0);
        if i == 0 {
            out.push(to_3d(p0));
        }
        if bulge.is_finite() && bulge.abs() > ANGLE_EPS {
            let dx = p1[0] - p0[0];
            let dy = p1[1] - p0[1];
            let chord = libm::hypot(dx, dy);
            if chord > GEOM_LEN_EPS {
                let sweep = 4.0 * libm::atan(bulge);
                let dist = chord * (1.0 - bulge * bulge) / (4.0 * bulge);
                let mx = (p0[0] + p1[0]) * 0.5;
                let my = (p0[1] + p1[1]) * 0.5;
                let cx = mx - dy * dist / chord;
                let cy = my + dx * dist / chord;
                let r = libm::hypot(p0[0] - cx, p0[1] - cy);
                let a0 = libm::atan2(p0[1] - cy, p0[0] - cx);
                let segs = (sweep.abs() / (core::f64::consts::PI / 12.0))
                    .ceil()
                    .clamp(2.0, f64::from(u32::try_from(MAX_BULGE_SEGS).unwrap_or(24)));
                let mut n = 2_usize;
                while f64::from(u32::try_from(n).unwrap_or(2)) < segs && n < MAX_BULGE_SEGS {
                    let Some(next_n) = n.checked_add(1) else {
                        break;
                    };
                    n = next_n;
                }
                for step in 1..=n {
                    let t = f64::from(u32::try_from(step).unwrap_or(0))
                        / f64::from(u32::try_from(n).unwrap_or(1));
                    let ang = a0 + sweep * t;
                    out.push(to_3d([cx + r * libm::cos(ang), cy + r * libm::sin(ang)]));
                }
                continue;
            }
        }
        out.push(to_3d(p1));
    }
    Some((out, closed))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push_pt(buf: &mut Vec<u8>, p: [f64; 3]) {
        for v in p {
            buf.extend_from_slice(&v.to_le_bytes());
        }
    }

    fn build_stream(chunks: &[(u32, Vec<u8>)]) -> Vec<u8> {
        let mut body = Vec::new();
        for (op, payload) in chunks {
            let sz = u32::try_from(8 + payload.len()).expect("fits u32");
            body.extend_from_slice(&sz.to_le_bytes());
            body.extend_from_slice(&op.to_le_bytes());
            body.extend_from_slice(payload);
        }
        let total = u32::try_from(8 + body.len()).expect("fits u32");
        let count = u32::try_from(chunks.len()).expect("fits u32");
        let mut out = Vec::with_capacity(8 + body.len());
        out.extend_from_slice(&total.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&body);
        out
    }

    #[test]
    fn decodes_xform_polyline_shell_and_utext2() {
        let mut xform = Vec::new();
        let mut m = IDENTITY_4X4;
        m[3] = 10.0;
        for v in m {
            xform.extend_from_slice(&v.to_le_bytes());
        }
        let mut poly = Vec::new();
        poly.extend_from_slice(&2_u32.to_le_bytes());
        push_pt(&mut poly, [0.0, 0.0, 0.0]);
        push_pt(&mut poly, [5.0, 0.0, 0.0]);

        let mut shell = Vec::new();
        shell.extend_from_slice(&4_u32.to_le_bytes());
        push_pt(&mut shell, [0.0, 0.0, 0.0]);
        push_pt(&mut shell, [1.0, 0.0, 0.0]);
        push_pt(&mut shell, [1.0, 1.0, 0.0]);
        push_pt(&mut shell, [0.0, 1.0, 0.0]);
        shell.extend_from_slice(&5_u32.to_le_bytes());
        for v in [4_i32, 0, 1, 2, 3] {
            shell.extend_from_slice(&v.to_le_bytes());
        }

        let mut text = Vec::new();
        push_pt(&mut text, [1.0, 2.0, 3.0]);
        push_pt(&mut text, [0.0, 0.0, 1.0]);
        push_pt(&mut text, [1.0, 0.0, 0.0]);
        let s = "Hi\0";
        for cu in s.encode_utf16() {
            text.extend_from_slice(&cu.to_le_bytes());
        }
        while text.len() % 4 != 0 {
            text.push(0);
        }
        text.extend_from_slice(&2_u32.to_le_bytes());
        text.extend_from_slice(&0_u32.to_le_bytes());
        text.extend_from_slice(&2.5_f64.to_le_bytes());

        let mut color = Vec::new();
        color.extend_from_slice(&0x00FF_0080_u32.to_le_bytes());

        let stream = build_stream(&[
            (22, color),
            (29, xform),
            (6, poly),
            (9, shell),
            (38, text),
            (31, Vec::new()),
            (999, vec![0; 4]),
        ]);
        let mut ir = CadIr::empty();
        let work = cadmpeg_core::decode::WorkBudget::new(100_000);
        let sum = decode_proxy_graphics(
            ProxyGraphicsInput {
                entity_key: ObjectKey::Handle(0x42),
                preview: &stream,
                version: DwgVersion::Ac1027,
                codepage: 30,
                unit_scale: 1.0,
                owner_def: ids::root_definition_id(),
                label: Some("CustomWall"),
                default_color: None,
                work: &work,
            },
            &mut ir,
        );
        assert!(!sum.malformed);
        assert_eq!(sum.wires_emitted, 1);
        assert_eq!(sum.meshes_emitted, 1);
        assert_eq!(sum.texts_emitted, 1);
        assert_eq!(sum.unsupported_opcodes.get(&999), Some(&1));
        assert_eq!(ir.geometry.bodies.len(), 1);
        assert_eq!(ir.model.tessellations.len(), 1);
        assert_eq!(ir.model.pmi.len(), 1);
        assert_eq!(ir.geometry.points[0].position().get().x, 10.0);
    }

    #[test]
    fn an_ellipse_with_the_larger_second_radius_keeps_its_points() {
        let mut ellipse = Vec::new();
        push_pt(&mut ellipse, [0.0, 0.0, 0.0]);
        push_pt(&mut ellipse, [0.0, 0.0, 1.0]);
        for value in [1.0, 3.0, 0.0, core::f64::consts::FRAC_PI_2] {
            ellipse.extend_from_slice(&f64::to_le_bytes(value));
        }
        ellipse.resize(92, 0);
        let stream = build_stream(&[(44, ellipse)]);
        let mut ir = CadIr::empty();
        let work = cadmpeg_core::decode::WorkBudget::new(100_000);
        decode_proxy_graphics(
            ProxyGraphicsInput {
                entity_key: ObjectKey::Handle(0x42),
                preview: &stream,
                version: DwgVersion::Ac1027,
                codepage: 30,
                unit_scale: 1.0,
                owner_def: ids::root_definition_id(),
                label: None,
                default_color: None,
                work: &work,
            },
            &mut ir,
        );
        let CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(curve)) =
            &ir.geometry.curves[0].geometry
        else {
            panic!("ellipse curve");
        };
        let reference = curve.frame().reference().as_raw();
        let binormal = curve.frame().axis().as_raw().cross(*reference);
        let ends = ir.geometry.edges[0].param_range().expect("arc").get();
        for (t, want) in ends.into_iter().zip([[1.0, 0.0], [0.0, 3.0]]) {
            let (along, across) = (
                curve.major_radius().get() * libm::cos(t),
                curve.minor_radius().get() * libm::sin(t),
            );
            assert!((reference.x * along + binormal.x * across - want[0]).abs() < 1e-12);
            assert!((reference.y * along + binormal.y * across - want[1]).abs() < 1e-12);
        }
    }

    #[test]
    fn triangulates_shell_face_with_interior_hole_preserving_area() {
        let vertices = vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(10.0, 0.0, 0.0),
            Point3::new(10.0, 10.0, 0.0),
            Point3::new(0.0, 10.0, 0.0),
            Point3::new(3.0, 3.0, 0.0),
            Point3::new(7.0, 3.0, 0.0),
            Point3::new(7.0, 7.0, 0.0),
            Point3::new(3.0, 7.0, 0.0),
        ];
        let mut tris = Vec::new();
        let work = cadmpeg_core::decode::WorkBudget::new(100_000);
        triangulate_face_with_holes(
            &vertices,
            &[0, 1, 2, 3],
            &[vec![4, 5, 6, 7]],
            &work,
            &mut tris,
            &mut 0,
        );
        let mut area = 0.0;
        for [i0, i1, i2] in tris {
            let a = pt_arr(vertices[usize::try_from(i0).expect("i0")]);
            let b = pt_arr(vertices[usize::try_from(i1).expect("i1")]);
            let c = pt_arr(vertices[usize::try_from(i2).expect("i2")]);
            area += 0.5 * vec_norm(cross(sub(b, a), sub(c, a)));
        }
        assert!((area - 84.0).abs() < 1e-6, "expected area 84, got {area}");
    }

    #[test]
    fn triangulates_a_shell_face_whose_holes_hide_each_other_from_the_outline() {
        let corners = [
            [0.0, 0.0],
            [41.0, 0.0],
            [41.0, 41.0],
            [0.0, 41.0],
            [28.0, 34.0],
            [25.0, 36.0],
            [29.0, 35.0],
            [5.0, 34.0],
            [1.0, 33.0],
            [1.0, 35.0],
            [12.0, 33.0],
            [14.0, 34.0],
            [19.0, 35.0],
        ];
        let vertices: Vec<Point3> = corners.map(|[x, y]| Point3::new(x, y, 0.0)).to_vec();
        let mut tris = Vec::new();
        let work = cadmpeg_core::decode::WorkBudget::new(100_000);
        triangulate_face_with_holes(
            &vertices,
            &[0, 1, 2, 3],
            &[vec![4, 5, 6], vec![7, 8, 9], vec![10, 11, 12]],
            &work,
            &mut tris,
            &mut 0,
        );
        let mut area = 0.0;
        for [i0, i1, i2] in tris {
            let a = pt_arr(vertices[usize::try_from(i0).expect("i0")]);
            let b = pt_arr(vertices[usize::try_from(i1).expect("i1")]);
            let c = pt_arr(vertices[usize::try_from(i2).expect("i2")]);
            area += 0.5 * vec_norm(cross(sub(b, a), sub(c, a)));
        }
        assert!(
            (area - 1673.0).abs() < 1e-6,
            "expected area 1673, got {area}"
        );
    }

    #[test]
    fn ear_clipper_caps_oversized_rings_and_honors_work_budget_and_checks_len_overflow() {
        let oversized = MAX_EAR_CLIP_VERTS + 1;
        let verts: Vec<Point3> = (0..oversized)
            .map(|i| {
                let ang = 2.0 * core::f64::consts::PI * f64::from(u32::try_from(i).expect("idx"))
                    / f64::from(u32::try_from(oversized).expect("len"));
                Point3::new(libm::cos(ang), libm::sin(ang), 0.0)
            })
            .collect();
        let outer: Vec<u32> = (0..oversized).map(|i| u32::try_from(i).unwrap()).collect();
        let mut tris = Vec::new();
        let tiny_work = cadmpeg_core::decode::WorkBudget::new(16);
        triangulate_face_with_holes(&verts, &outer, &[], &tiny_work, &mut tris, &mut 0);
        assert!(tris.is_empty());

        // Opcode 33 with blen = u32::MAX must not panic/overflow on 32-bit or 64-bit.
        let stream = build_stream(&[(33, u32::MAX.to_le_bytes().to_vec())]);
        let mut ir = CadIr::empty();
        let work = cadmpeg_core::decode::WorkBudget::new(100);
        let sum = decode_proxy_graphics(
            ProxyGraphicsInput {
                entity_key: ObjectKey::Handle(0x99),
                preview: &stream,
                version: DwgVersion::Ac1027,
                codepage: 30,
                unit_scale: 1.0,
                owner_def: ids::root_definition_id(),
                label: None,
                default_color: None,
                work: &work,
            },
            &mut ir,
        );
        assert_eq!(sum.wires_emitted, 0);
    }

    #[test]
    fn a_face_with_more_corners_than_the_ear_clipper_takes_keeps_its_triangles() {
        let count = MAX_EAR_CLIP_VERTS + 1;
        let verts: Vec<Point3> = (0..count)
            .map(|i| {
                let ang = 2.0 * core::f64::consts::PI * f64::from(u32::try_from(i).expect("idx"))
                    / f64::from(u32::try_from(count).expect("len"));
                Point3::new(libm::cos(ang), libm::sin(ang), 0.0)
            })
            .collect();
        let outer: Vec<u32> = (0..count).map(|i| u32::try_from(i).unwrap()).collect();
        let mut tris = Vec::new();
        let work = cadmpeg_core::decode::WorkBudget::new(1_000_000);
        triangulate_face_with_holes(&verts, &outer, &[], &work, &mut tris, &mut 0);
        assert_eq!(tris.len(), count - 2);
    }

    #[test]
    fn shell_face_list_flags_malformed_on_i32_min_or_truncated_counts() {
        for face_counts in [
            vec![i32::MIN],
            vec![3_i32, 0, 1],
            vec![3_i32, 0, 1, 2, i32::MIN],
        ] {
            let mut shell = Vec::new();
            shell.extend_from_slice(&3_u32.to_le_bytes());
            push_pt(&mut shell, [0.0, 0.0, 0.0]);
            push_pt(&mut shell, [1.0, 0.0, 0.0]);
            push_pt(&mut shell, [0.0, 1.0, 0.0]);
            let nf = u32::try_from(face_counts.len()).expect("len fits u32");
            shell.extend_from_slice(&nf.to_le_bytes());
            for v in face_counts {
                shell.extend_from_slice(&v.to_le_bytes());
            }
            let stream = build_stream(&[(9, shell)]);
            let mut ir = CadIr::empty();
            let work = cadmpeg_core::decode::WorkBudget::new(1000);
            let sum = decode_proxy_graphics(
                ProxyGraphicsInput {
                    entity_key: ObjectKey::Handle(0xA1),
                    preview: &stream,
                    version: DwgVersion::Ac1027,
                    codepage: 30,
                    unit_scale: 1.0,
                    owner_def: ids::root_definition_id(),
                    label: None,
                    default_color: None,
                    work: &work,
                },
                &mut ir,
            );
            assert!(sum.malformed);
        }
    }

    #[test]
    fn a_self_crossing_shell_face_keeps_its_triangles_and_is_counted() {
        let mut shell = Vec::new();
        shell.extend_from_slice(&4_u32.to_le_bytes());
        for p in [
            [0.0, 0.0, 0.0],
            [4.0, 4.0, 0.0],
            [4.0, 0.0, 0.0],
            [0.0, 2.0, 0.0],
        ] {
            push_pt(&mut shell, p);
        }
        shell.extend_from_slice(&5_u32.to_le_bytes());
        for v in [4_i32, 0, 1, 2, 3] {
            shell.extend_from_slice(&v.to_le_bytes());
        }
        let stream = build_stream(&[(9, shell)]);
        let mut ir = CadIr::empty();
        let work = cadmpeg_core::decode::WorkBudget::new(1000);
        let sum = decode_proxy_graphics(
            ProxyGraphicsInput {
                entity_key: ObjectKey::Handle(0xB0),
                preview: &stream,
                version: DwgVersion::Ac1027,
                codepage: 30,
                unit_scale: 1.0,
                owner_def: ids::root_definition_id(),
                label: None,
                default_color: None,
                work: &work,
            },
            &mut ir,
        );
        assert_eq!(sum.meshes_emitted, 1);
        assert_eq!(sum.off_outline, 1);
    }
}
