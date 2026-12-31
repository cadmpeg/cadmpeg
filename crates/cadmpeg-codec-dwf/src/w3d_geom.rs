// SPDX-License-Identifier: Apache-2.0
//! Extended HOOPS Stream Format (`.w3d`) geometry, quantization, analytic
//! primitive, marker point-cloud, and camera parsing and CADIR lowering.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::f64::consts::{PI, TAU};

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::geometry::analytic::{
    CircleCurve, CylinderSurface, EllipseCurve, LineCurve, PlaneSurface, SphereSurface,
};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    AppearanceBindingId, AppearanceId, BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId,
    PointCloudId, PointId, ProductDefinitionId, RegionId, SavedViewId, ShellId, SurfaceId,
    VertexId,
};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::point_cloud::PointCloud;
use cadmpeg_ir::scalar::{
    FinitePoint3, InteriorAngle, ParameterInterval, PositiveLength, UnitVector3,
};
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Color, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop,
    LoopBoundary, LoopRing, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::views::{SavedView, ViewCamera, ViewProjection};
use cadmpeg_ir::CadIr;

use crate::planar::{Rgba, MIN_CURVE_EXTENT};

// resource-cap: MAX_W3D_SHELL_VERTICES = 2
pub(crate) const MAX_W3D_SHELL_VERTICES: usize = 250_000;

// resource-cap: MAX_W3D_SHELL_TRIANGLES = 2
pub(crate) const MAX_W3D_SHELL_TRIANGLES: usize = 500_000;

// resource-cap: MAX_W3D_POLY_POINTS = 2
pub(crate) const MAX_W3D_POLY_POINTS: usize = 65_536;

// resource-cap: MAX_W3D_MESH_DIM = 4
pub(crate) const MAX_W3D_MESH_DIM: usize = 4_096;

/// Parsed shell geometry with optional normals and per-vertex/per-face colors.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ParsedShellData {
    pub(crate) positions: Vec<[f64; 3]>,
    pub(crate) triangles: Vec<[u32; 3]>,
    pub(crate) normals: Vec<[f64; 3]>,
    pub(crate) vertex_colors: Vec<Rgba>,
    pub(crate) face_colors: Vec<Rgba>,
}

/// Wireframe / analytic curve primitive from HSF (`L`, `P`, `C`, `A`, `E`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum W3dCurveKind {
    Line([f64; 3], [f64; 3]),
    Polyline(Vec<[f64; 3]>),
    Circle {
        start: [f64; 3],
        mid: [f64; 3],
        end: [f64; 3],
    },
    Arc {
        start: [f64; 3],
        mid: [f64; 3],
        end: [f64; 3],
    },
    Ellipse {
        center: [f64; 3],
        major: [f64; 3],
        minor: [f64; 3],
    },
}

/// Wireframe primitive with segment metadata.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct W3dWire {
    pub(crate) name: String,
    pub(crate) kind: W3dCurveKind,
    pub(crate) matrix: Option<[f32; 12]>,
    pub(crate) color: Option<Rgba>,
    pub(crate) node_id: Option<String>,
    pub(crate) visible: Option<bool>,
}

/// Planar polygon primitive (`G`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct W3dPolygon {
    pub(crate) name: String,
    pub(crate) points: Vec<[f64; 3]>,
    pub(crate) matrix: Option<[f32; 12]>,
    pub(crate) color: Option<Rgba>,
    pub(crate) node_id: Option<String>,
    pub(crate) visible: Option<bool>,
}

/// Marker point-cloud primitive (`M`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct W3dMarkerCloud {
    pub(crate) name: String,
    pub(crate) positions: Vec<[f64; 3]>,
    pub(crate) matrix: Option<[f32; 12]>,
    pub(crate) color: Option<Rgba>,
    pub(crate) node_id: Option<String>,
    pub(crate) visible: Option<bool>,
}

/// Analytic cylinder primitive (`c`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct W3dCylinder {
    pub(crate) name: String,
    pub(crate) base: [f64; 3],
    pub(crate) apex: [f64; 3],
    pub(crate) radius: f64,
    pub(crate) caps: u8,
    pub(crate) matrix: Option<[f32; 12]>,
    pub(crate) color: Option<Rgba>,
    pub(crate) node_id: Option<String>,
    pub(crate) visible: Option<bool>,
}

/// Analytic sphere primitive (`s`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct W3dSphere {
    pub(crate) name: String,
    pub(crate) center: [f64; 3],
    pub(crate) radius: f64,
    pub(crate) matrix: Option<[f32; 12]>,
    pub(crate) color: Option<Rgba>,
    pub(crate) node_id: Option<String>,
    pub(crate) visible: Option<bool>,
}

/// Saved camera view (`K`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct W3dCamera {
    pub(crate) name: String,
    pub(crate) eye: [f64; 3],
    pub(crate) target: [f64; 3],
    pub(crate) up: [f64; 3],
    pub(crate) field_w: f64,
    pub(crate) field_h: f64,
    pub(crate) perspective: bool,
}

/// Segment include instance (`Y`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct W3dInclude {
    pub(crate) target_segment: String,
    pub(crate) matrix: Option<[f32; 12]>,
    pub(crate) node_id: Option<String>,
    pub(crate) visible: Option<bool>,
}

/// Reads an HSF `Shell` (`S`) supporting raw points, uniform bbox quantization
/// (`compression == 1`), per-vertex normals, and per-vertex/per-face colors.
pub(crate) fn read_shell_extended(
    view: &mut View<'_>,
    version: (u16, u16),
    precision_byte_version: (u16, u16),
) -> Result<ParsedShellData, &'static str> {
    if version >= precision_byte_version {
        match view.u8() {
            Some(0) => {}
            _ => return Err("unsupported HSF shell precision"),
        }
    }
    let flags = view.u8().ok_or("truncated HSF shell flags")?;
    if flags & 0x40 != 0 {
        return Err("Edgebreaker-connected HSF shell is not decoded");
    }
    if flags & (0x80 | 0x20) != 0 {
        return Err("unsupported HSF shell extended flags");
    }
    let quantized = (flags & 0x01) != 0;
    let has_normals = (flags & 0x02) != 0;
    let has_vertex_colors = (flags & 0x04) != 0;
    let has_face_colors = (flags & 0x08) != 0;
    if has_vertex_colors && has_face_colors {
        return Err("HSF shell with both vertex and face colors is not supported");
    }

    if flags & 0x10 == 0 && view.u32_le().is_none() {
        return Err("truncated HSF shell refinement index");
    }
    let _subop = view.u8().ok_or("truncated HSF shell sub-opcode")?;
    let vertex_count_u32 = view.u32_le().ok_or("truncated HSF shell vertex count")?;
    let vertex_count =
        usize::try_from(vertex_count_u32).map_err(|_| "HSF vertex count overflow")?;
    if vertex_count > MAX_W3D_SHELL_VERTICES {
        return Err("HSF shell vertex count exceeded MAX_W3D_SHELL_VERTICES");
    }

    let positions = if quantized {
        read_quantized_points(view, vertex_count)?
    } else {
        read_raw_points(view, vertex_count)?
    };

    let face_encoding = view.u8().ok_or("truncated HSF shell face encoding")?;
    if face_encoding != 1 {
        return Err("unsupported HSF shell face encoding");
    }
    let face_len_u32 = view
        .u32_le()
        .ok_or("truncated HSF shell face list length")?;
    let face_len = usize::try_from(face_len_u32).map_err(|_| "HSF face length overflow")?;
    let face_bytes = view.take(face_len).ok_or("truncated HSF shell face list")?;
    let triangles = decode_face_list(face_bytes, vertex_count_u32)?;

    if positions.is_empty() || triangles.is_empty() {
        return Err("HSF shell has no valid triangles");
    }

    let normals = if has_normals {
        read_unit_normals(view, vertex_count)?
    } else {
        Vec::new()
    };
    let vertex_colors = if has_vertex_colors {
        read_color_lane(view, vertex_count)?
    } else {
        Vec::new()
    };
    let face_colors = if has_face_colors {
        read_color_lane(view, triangles.len())?
    } else {
        Vec::new()
    };

    Ok(ParsedShellData {
        positions,
        triangles,
        normals,
        vertex_colors,
        face_colors,
    })
}

fn read_raw_points(view: &mut View<'_>, count: usize) -> Result<Vec<[f64; 3]>, &'static str> {
    let needed = count
        .checked_mul(12)
        .ok_or("HSF vertex byte size overflow")?;
    if needed > view.remaining() {
        return Err("truncated HSF shell vertex data");
    }
    let mut positions = Vec::with_capacity(count);
    for _ in 0..count {
        positions.push(read_vec3_f32(view).ok_or("truncated or non-finite HSF shell vertex")?);
    }
    Ok(positions)
}

fn read_quantized_points(view: &mut View<'_>, count: usize) -> Result<Vec<[f64; 3]>, &'static str> {
    let compression = view.u8().ok_or("truncated HSF shell compression byte")?;
    if compression != 1 {
        return Err("unsupported HSF shell quantization compression mode");
    }
    let bits = view
        .u8()
        .ok_or("truncated HSF shell quantization bit width")?;
    if bits == 0 || bits > 32 {
        return Err("invalid HSF shell quantization bit width");
    }
    let min_p = read_vec3_f32(view).ok_or("truncated HSF quantization bbox min")?;
    let max_p = read_vec3_f32(view).ok_or("truncated HSF quantization bbox max")?;
    let span = [
        max_p[0] - min_p[0],
        max_p[1] - min_p[1],
        max_p[2] - min_p[2],
    ];
    let denom = if bits == 32 {
        f64::from(u32::MAX)
    } else {
        let shift = u32::from(bits);
        let max_q = (1_u32
            .checked_shl(shift)
            .ok_or("quantization shift overflow")?)
        .checked_sub(1)
        .ok_or("quantization denom underflow")?;
        f64::from(max_q)
    };
    if denom <= 0.0 || !denom.is_finite() {
        return Err("invalid HSF quantization denominator");
    }

    let mut positions = Vec::with_capacity(count);
    match bits {
        8 => {
            for _ in 0..count {
                let (Some(qx), Some(qy), Some(qz)) = (view.u8(), view.u8(), view.u8()) else {
                    return Err("truncated 8-bit quantized HSF vertices");
                };
                positions.push(dequantize_point(
                    min_p,
                    span,
                    [f64::from(qx), f64::from(qy), f64::from(qz)],
                    denom,
                ));
            }
        }
        16 => {
            for _ in 0..count {
                let (Some(qx), Some(qy), Some(qz)) = (view.u16_le(), view.u16_le(), view.u16_le())
                else {
                    return Err("truncated 16-bit quantized HSF vertices");
                };
                positions.push(dequantize_point(
                    min_p,
                    span,
                    [f64::from(qx), f64::from(qy), f64::from(qz)],
                    denom,
                ));
            }
        }
        32 => {
            for _ in 0..count {
                let (Some(qx), Some(qy), Some(qz)) = (view.u32_le(), view.u32_le(), view.u32_le())
                else {
                    return Err("truncated 32-bit quantized HSF vertices");
                };
                positions.push(dequantize_point(
                    min_p,
                    span,
                    [f64::from(qx), f64::from(qy), f64::from(qz)],
                    denom,
                ));
            }
        }
        other => {
            let total_bits = count
                .checked_mul(3)
                .and_then(|v| v.checked_mul(usize::from(other)))
                .ok_or("quantized HSF bitstream size overflow")?;
            let total_bytes = total_bits
                .checked_add(7)
                .and_then(|v| v.checked_div(8))
                .ok_or("quantized HSF byte count overflow")?;
            let raw = view
                .take(total_bytes)
                .ok_or("truncated bit-packed quantized HSF vertices")?;
            let mut br = BitReader::new(raw);
            for _ in 0..count {
                let (Some(qx), Some(qy), Some(qz)) = (
                    br.read_bits(other),
                    br.read_bits(other),
                    br.read_bits(other),
                ) else {
                    return Err("truncated bit-packed quantized HSF coordinate");
                };
                positions.push(dequantize_point(
                    min_p,
                    span,
                    [f64::from(qx), f64::from(qy), f64::from(qz)],
                    denom,
                ));
            }
        }
    }
    Ok(positions)
}

fn dequantize_point(min_p: [f64; 3], span: [f64; 3], q: [f64; 3], denom: f64) -> [f64; 3] {
    [
        min_p[0] + (q[0] / denom) * span[0],
        min_p[1] + (q[1] / denom) * span[1],
        min_p[2] + (q[2] / denom) * span[2],
    ]
}

struct BitReader<'a> {
    bytes: &'a [u8],
    bit_pos: usize,
}

impl<'a> BitReader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, bit_pos: 0 }
    }

    fn read_bits(&mut self, width: u8) -> Option<u32> {
        let mut out: u32 = 0;
        for shift in 0..u32::from(width) {
            let byte_idx = self.bit_pos.checked_div(8)?;
            let bit_idx = u32::try_from(self.bit_pos.checked_rem(8)?).ok()?;
            let byte = *self.bytes.get(byte_idx)?;
            let shifted = byte.checked_shr(bit_idx)?;
            let bit = u32::from(shifted & 1);
            out |= bit.checked_shl(shift)?;
            self.bit_pos = self.bit_pos.checked_add(1)?;
        }
        Some(out)
    }
}

fn decode_face_list(
    face_bytes: &[u8],
    vertex_count_u32: u32,
) -> Result<Vec<[u32; 3]>, &'static str> {
    let (&width, values) = face_bytes
        .split_first()
        .ok_or("empty HSF shell face list")?;
    let stride = match width {
        8 => 1_usize,
        16 => 2_usize,
        32 => 4_usize,
        _ => return Err("unsupported HSF face index width"),
    };
    if values.len().checked_rem(stride) != Some(0) {
        return Err("misaligned HSF face list");
    }
    let mut fv = View::over_retained(values);
    let mut remaining = values
        .len()
        .checked_div(stride)
        .ok_or("HSF face stride division error")?;
    let mut triangles = Vec::new();
    let mut strip = Vec::new();

    while remaining > 0 {
        let count_u32 = read_face_int(&mut fv, width).ok_or("truncated HSF face count")?;
        remaining = remaining
            .checked_sub(1)
            .ok_or("HSF face remaining underflow")?;
        let count = usize::try_from(count_u32).map_err(|_| "HSF face count overflow")?;
        if count > remaining {
            return Err("truncated HSF face strip");
        }
        strip.clear();
        for _ in 0..count {
            let idx = read_face_int(&mut fv, width).ok_or("truncated HSF face index")?;
            if idx >= vertex_count_u32 {
                return Err("HSF face index out of bounds");
            }
            strip.push(idx);
        }
        remaining = remaining
            .checked_sub(count)
            .ok_or("HSF face remaining underflow")?;
        for (i, window) in strip.windows(3).enumerate() {
            if triangles.len() >= MAX_W3D_SHELL_TRIANGLES {
                return Err("HSF shell triangle count exceeded MAX_W3D_SHELL_TRIANGLES");
            }
            if let [a, b, c] = *window {
                triangles.push(if i.is_multiple_of(2) {
                    [a, b, c]
                } else {
                    [b, a, c]
                });
            }
        }
    }
    Ok(triangles)
}

fn read_unit_normals(view: &mut View<'_>, count: usize) -> Result<Vec<[f64; 3]>, &'static str> {
    let needed = count
        .checked_mul(12)
        .ok_or("HSF normal byte size overflow")?;
    if needed > view.remaining() {
        return Err("truncated HSF shell normal data");
    }
    let mut normals = Vec::with_capacity(count);
    for _ in 0..count {
        let raw = read_vec3_f32(view).ok_or("truncated or non-finite HSF shell normal")?;
        let len = (raw[0] * raw[0] + raw[1] * raw[1] + raw[2] * raw[2]).sqrt();
        if !len.is_finite() || len <= MIN_CURVE_EXTENT {
            normals.push([0.0, 0.0, 1.0]);
        } else {
            normals.push([raw[0] / len, raw[1] / len, raw[2] / len]);
        }
    }
    Ok(normals)
}

fn read_color_lane(view: &mut View<'_>, count: usize) -> Result<Vec<Rgba>, &'static str> {
    let channels = view.u8().ok_or("truncated HSF shell color channel count")?;
    if channels != 3 && channels != 4 {
        return Err("unsupported HSF shell color channel count");
    }
    let needed = count
        .checked_mul(usize::from(channels))
        .ok_or("HSF color lane overflow")?;
    if needed > view.remaining() {
        return Err("truncated HSF shell color lane");
    }
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let (Some(r), Some(g), Some(b)) = (view.u8(), view.u8(), view.u8()) else {
            return Err("truncated HSF shell color entry");
        };
        let a = if channels == 4 {
            view.u8().ok_or("truncated HSF shell color alpha")?
        } else {
            255
        };
        out.push(Rgba::with_alpha(r, g, b, a));
    }
    Ok(out)
}

fn read_face_int(view: &mut View<'_>, width: u8) -> Option<u32> {
    match width {
        8 => view.u8().map(u32::from),
        16 => view.u16_le().map(u32::from),
        32 => view.u32_le(),
        _ => None,
    }
}

pub(crate) fn read_vec3_f32(view: &mut View<'_>) -> Option<[f64; 3]> {
    let (Some(x), Some(y), Some(z)) = (view.f32_le(), view.f32_le(), view.f32_le()) else {
        return None;
    };
    if !x.is_finite() || !y.is_finite() || !z.is_finite() {
        return None;
    }
    Some([f64::from(x), f64::from(y), f64::from(z)])
}

pub(crate) fn read_point_list_f32(
    view: &mut View<'_>,
    max_pts: usize,
) -> Result<Vec<[f64; 3]>, &'static str> {
    let count_u32 = view.u32_le().ok_or("truncated HSF point list count")?;
    let count = usize::try_from(count_u32).map_err(|_| "HSF point list count overflow")?;
    if count > max_pts {
        return Err("HSF point list count exceeded cap");
    }
    let needed = count
        .checked_mul(12)
        .ok_or("HSF point list byte overflow")?;
    if needed > view.remaining() {
        return Err("truncated HSF point list bytes");
    }
    let mut pts = Vec::with_capacity(count);
    for _ in 0..count {
        pts.push(read_vec3_f32(view).ok_or("non-finite HSF point")?);
    }
    Ok(pts)
}

/// Reads an HSF `TKE_Mesh` (`m`): `rows: u32, cols: u32, rows*cols * [f32; 3]`.
pub(crate) fn read_mesh_grid(view: &mut View<'_>) -> Result<ParsedShellData, &'static str> {
    let (Some(rows_u32), Some(cols_u32)) = (view.u32_le(), view.u32_le()) else {
        return Err("truncated HSF mesh dimensions");
    };
    let rows = usize::try_from(rows_u32).map_err(|_| "HSF mesh rows overflow")?;
    let cols = usize::try_from(cols_u32).map_err(|_| "HSF mesh cols overflow")?;
    if rows < 2 || cols < 2 {
        return Err("HSF mesh requires at least 2x2 vertices");
    }
    if rows > MAX_W3D_MESH_DIM || cols > MAX_W3D_MESH_DIM {
        return Err("HSF mesh dimension exceeded MAX_W3D_MESH_DIM");
    }
    let total = rows
        .checked_mul(cols)
        .ok_or("HSF mesh vertex count overflow")?;
    if total > MAX_W3D_SHELL_VERTICES {
        return Err("HSF mesh vertex count exceeded MAX_W3D_SHELL_VERTICES");
    }
    let positions = read_raw_points(view, total)?;
    let row_segs = rows.checked_sub(1).ok_or("HSF mesh rows underflow")?;
    let col_segs = cols.checked_sub(1).ok_or("HSF mesh cols underflow")?;
    let mut triangles = Vec::new();
    for r in 0..row_segs {
        for c in 0..col_segs {
            let r_next = r.checked_add(1).ok_or("HSF mesh index overflow")?;
            let c_next = c.checked_add(1).ok_or("HSF mesh index overflow")?;
            let i00 = u32::try_from(
                r.checked_mul(cols)
                    .and_then(|v| v.checked_add(c))
                    .ok_or("HSF mesh index overflow")?,
            )
            .map_err(|_| "HSF mesh index overflow")?;
            let i01 = u32::try_from(
                r.checked_mul(cols)
                    .and_then(|v| v.checked_add(c_next))
                    .ok_or("HSF mesh index overflow")?,
            )
            .map_err(|_| "HSF mesh index overflow")?;
            let i10 = u32::try_from(
                r_next
                    .checked_mul(cols)
                    .and_then(|v| v.checked_add(c))
                    .ok_or("HSF mesh index overflow")?,
            )
            .map_err(|_| "HSF mesh index overflow")?;
            let i11 = u32::try_from(
                r_next
                    .checked_mul(cols)
                    .and_then(|v| v.checked_add(c_next))
                    .ok_or("HSF mesh index overflow")?,
            )
            .map_err(|_| "HSF mesh index overflow")?;
            if triangles.len() >= MAX_W3D_SHELL_TRIANGLES {
                return Err("HSF mesh triangle count exceeded MAX_W3D_SHELL_TRIANGLES");
            }
            triangles.push([i00, i10, i11]);
            if triangles.len() >= MAX_W3D_SHELL_TRIANGLES {
                return Err("HSF mesh triangle count exceeded MAX_W3D_SHELL_TRIANGLES");
            }
            triangles.push([i00, i11, i01]);
        }
    }
    Ok(ParsedShellData {
        positions,
        triangles,
        normals: Vec::new(),
        vertex_colors: Vec::new(),
        face_colors: Vec::new(),
    })
}

/// Mutable ID counters for emitting W3D B-rep, wire, point-cloud, and view records.
#[derive(Debug, Default)]
pub(crate) struct W3dEmitCounters {
    pub(crate) body: usize,
    pub(crate) surface: usize,
    pub(crate) face: usize,
    pub(crate) loop_id: usize,
    pub(crate) coedge: usize,
    pub(crate) curve: usize,
    pub(crate) vertex: usize,
    pub(crate) point_cloud: usize,
    pub(crate) saved_view: usize,
    pub(crate) binding: usize,
}

fn transform_point(p: [f64; 3], mat: Option<[f32; 12]>, scale_to_mm: f64) -> [f64; 3] {
    if let Some(m) = mat {
        let f = m.map(f64::from);
        [
            (f[0] * p[0] + f[3] * p[1] + f[6] * p[2] + f[9]) * scale_to_mm,
            (f[1] * p[0] + f[4] * p[1] + f[7] * p[2] + f[10]) * scale_to_mm,
            (f[2] * p[0] + f[5] * p[1] + f[8] * p[2] + f[11]) * scale_to_mm,
        ]
    } else {
        [p[0] * scale_to_mm, p[1] * scale_to_mm, p[2] * scale_to_mm]
    }
}

fn transform_dir_and_scale(mat: Option<[f32; 12]>, scale_to_mm: f64) -> f64 {
    if let Some(m) = mat {
        let f = m.map(f64::from);
        let sx = (f[0] * f[0] + f[1] * f[1] + f[2] * f[2]).sqrt();
        if sx.is_finite() && sx > MIN_CURVE_EXTENT {
            sx * scale_to_mm
        } else {
            scale_to_mm
        }
    } else {
        scale_to_mm
    }
}

fn vec_sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn vec_add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn vec_scale(a: [f64; 3], s: f64) -> [f64; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

fn vec_dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn vec_cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn vec_norm(a: [f64; 3]) -> f64 {
    vec_dot(a, a).sqrt()
}

fn vec_unit(a: [f64; 3]) -> Option<[f64; 3]> {
    let n = vec_norm(a);
    if !n.is_finite() || n <= MIN_CURVE_EXTENT {
        return None;
    }
    Some([a[0] / n, a[1] / n, a[2] / n])
}

fn any_perp(axis: [f64; 3]) -> [f64; 3] {
    let ref_v = if axis[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let d = vec_dot(ref_v, axis);
    let proj = vec_sub(ref_v, vec_scale(axis, d));
    vec_unit(proj).unwrap_or([1.0, 0.0, 0.0])
}

fn to_pt3(p: [f64; 3]) -> Point3 {
    Point3::new(p[0], p[1], p[2])
}

fn to_v3(v: [f64; 3]) -> Vector3 {
    Vector3::new(v[0], v[1], v[2])
}

type ThreePointCircle = ([f64; 3], [f64; 3], [f64; 3], f64, f64);

fn three_point_circle(p0: [f64; 3], p1: [f64; 3], p2: [f64; 3]) -> Option<ThreePointCircle> {
    let a = vec_sub(p1, p0);
    let b = vec_sub(p2, p0);
    let axb = vec_cross(a, b);
    let axb2 = vec_dot(axb, axb);
    if !axb2.is_finite() || axb2 <= 1e-18 {
        return None;
    }
    let a2 = vec_dot(a, a);
    let b2 = vec_dot(b, b);
    let num = vec_sub(
        vec_scale(vec_cross(axb, a), b2),
        vec_scale(vec_cross(axb, b), a2),
    );
    let center = vec_add(p0, vec_scale(num, 1.0 / (2.0 * axb2)));
    let normal = vec_unit(axb)?;
    let r_vec = vec_sub(p0, center);
    let radius = vec_norm(r_vec);
    if !radius.is_finite() || radius <= MIN_CURVE_EXTENT {
        return None;
    }
    let u_axis = vec_unit(r_vec)?;
    let v_axis = vec_cross(normal, u_axis);
    let mid_r = vec_sub(p1, center);
    let end_r = vec_sub(p2, center);
    let mid_ang = f64::rem_euclid(
        f64::portable_atan2(vec_dot(mid_r, v_axis), vec_dot(mid_r, u_axis)),
        TAU,
    );
    let end_ang = f64::rem_euclid(
        f64::portable_atan2(vec_dot(end_r, v_axis), vec_dot(end_r, u_axis)),
        TAU,
    );
    let sweep = if mid_ang <= end_ang {
        end_ang
    } else {
        // Flip normal so the CCW arc from 0 passes through mid to end.
        return Some((
            center,
            vec_scale(normal, -1.0),
            u_axis,
            radius,
            TAU - end_ang,
        ));
    };
    Some((center, normal, u_axis, radius, sweep))
}

fn emit_vertex(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    counters: &mut W3dEmitCounters,
    stream_idx: usize,
    pos: [f64; 3],
) -> Result<VertexId, CodecError> {
    let num = counters.vertex;
    counters.vertex = counters
        .vertex
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed("W3D vertex count overflow"))?;
    let point_id = PointId::mint(format!("dwf:geometry:point#w3d-{stream_idx}-{num}"))
        .map_err(|e| CodecError::malformed(format!("invalid W3D point id: {e}")))?;
    let vertex_id = VertexId::mint(format!("dwf:geometry:vertex#w3d-{stream_idx}-{num}"))
        .map_err(|e| CodecError::malformed(format!("invalid W3D vertex id: {e}")))?;
    let finite = FinitePoint3::new(to_pt3(pos))
        .ok_or_else(|| CodecError::malformed("non-finite W3D vertex coordinate"))?;
    ctx.charge_entities(2, "W3D vertex and point")?;
    ir.geometry
        .points
        .push(Point::new(point_id.clone(), finite, None));
    ir.geometry
        .vertices
        .push(Vertex::new(vertex_id.clone(), point_id));
    Ok(vertex_id)
}

fn bind_body_color(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    counters: &mut W3dEmitCounters,
    stream_idx: usize,
    body_id: BodyId,
    app_id: AppearanceId,
) -> Result<(), CodecError> {
    let bnum = counters.binding;
    counters.binding = counters
        .binding
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed("W3D binding overflow"))?;
    let bid = AppearanceBindingId::mint(format!(
        "dwf:model:appearance-binding#w3d-g-{stream_idx}-{bnum}"
    ))
    .map_err(|e| CodecError::malformed(format!("invalid W3D binding id: {e}")))?;
    ctx.charge_entities(1, "W3D body appearance binding")?;
    ir.model.appearance_bindings.push(AppearanceBinding::new(
        bid,
        AppearanceTarget::Body(body_id),
        app_id,
    ));
    Ok(())
}

/// Emits a wire `Body` for an HSF `L`/`P`/`C`/`A`/`E` primitive (already in world mm).
pub(crate) fn emit_wire_body(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    counters: &mut W3dEmitCounters,
    stream_idx: usize,
    wire: &W3dWire,
    scale_to_mm: f64,
    app_id: Option<AppearanceId>,
) -> Result<Option<BodyId>, CodecError> {
    let mut edges: Vec<EdgeId> = Vec::new();
    match &wire.kind {
        W3dCurveKind::Line(p0, p1) => {
            let a = transform_point(*p0, wire.matrix, scale_to_mm);
            let b = transform_point(*p1, wire.matrix, scale_to_mm);
            if let Some(eid) = emit_line_edge(ctx, ir, counters, stream_idx, a, b)? {
                edges.push(eid);
            }
        }
        W3dCurveKind::Polyline(pts) => {
            let mapped: Vec<[f64; 3]> = pts
                .iter()
                .map(|&p| transform_point(p, wire.matrix, scale_to_mm))
                .collect();
            for pair in mapped.windows(2) {
                if let Some(eid) = emit_line_edge(ctx, ir, counters, stream_idx, pair[0], pair[1])?
                {
                    edges.push(eid);
                }
            }
        }
        W3dCurveKind::Circle { start, mid, end } | W3dCurveKind::Arc { start, mid, end } => {
            let is_arc = matches!(wire.kind, W3dCurveKind::Arc { .. });
            let p0 = transform_point(*start, wire.matrix, scale_to_mm);
            let p1 = transform_point(*mid, wire.matrix, scale_to_mm);
            let p2 = transform_point(*end, wire.matrix, scale_to_mm);
            if let Some((center, normal, u_axis, radius, sweep)) = three_point_circle(p0, p1, p2) {
                let Ok(circle) =
                    CircleCurve::try_new(to_pt3(center), to_v3(normal), to_v3(u_axis), radius)
                else {
                    return Ok(None);
                };
                let cnum = counters.curve;
                counters.curve = counters
                    .curve
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("W3D curve overflow"))?;
                let cid = CurveId::mint(format!("dwf:geometry:curve#w3d-{stream_idx}-{cnum}"))
                    .map_err(|e| CodecError::malformed(format!("invalid W3D curve id: {e}")))?;
                let eid = EdgeId::mint(format!("dwf:geometry:edge#w3d-{stream_idx}-{cnum}"))
                    .map_err(|e| CodecError::malformed(format!("invalid W3D edge id: {e}")))?;
                let (carrier, ends) = if is_arc && sweep > MIN_CURVE_EXTENT {
                    let Ok(interval) = ParameterInterval::new([0.0, sweep]) else {
                        return Ok(None);
                    };
                    let v0 = emit_vertex(ctx, ir, counters, stream_idx, p0)?;
                    let v1 = emit_vertex(ctx, ir, counters, stream_idx, p2)?;
                    (
                        EdgeCarrier::Bounded(cid.clone(), interval),
                        Some(EdgeEnds::new(v0, v1)),
                    )
                } else {
                    (EdgeCarrier::unbounded(Some(cid.clone())), None)
                };
                ctx.charge_entities(2, "W3D circle/arc curve and edge")?;
                ir.geometry.curves.push(Curve::new(
                    cid,
                    CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)),
                ));
                ir.geometry.edges.push(Edge {
                    ends,
                    ..Edge::new(eid.clone(), carrier)
                });
                edges.push(eid);
            }
        }
        W3dCurveKind::Ellipse {
            center,
            major,
            minor,
        } => {
            let c = transform_point(*center, wire.matrix, scale_to_mm);
            let maj_end = transform_point(vec_add(*center, *major), wire.matrix, scale_to_mm);
            let min_end = transform_point(vec_add(*center, *minor), wire.matrix, scale_to_mm);
            let u_vec = vec_sub(maj_end, c);
            let v_vec = vec_sub(min_end, c);
            let r_u = vec_norm(u_vec);
            let r_v = vec_norm(v_vec);
            let (Some(u_unit), Some(n_raw)) = (vec_unit(u_vec), vec_unit(vec_cross(u_vec, v_vec)))
            else {
                return Ok(None);
            };
            let (r_maj, r_min, u_axis) = if r_u >= r_v {
                (r_u, r_v, u_unit)
            } else if let Some(v_unit) = vec_unit(v_vec) {
                (r_v, r_u, v_unit)
            } else {
                return Ok(None);
            };
            let Ok(ellipse) =
                EllipseCurve::try_new(to_pt3(c), to_v3(n_raw), to_v3(u_axis), r_maj, r_min)
            else {
                return Ok(None);
            };
            let cnum = counters.curve;
            counters.curve = counters
                .curve
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("W3D curve overflow"))?;
            let cid = CurveId::mint(format!("dwf:geometry:curve#w3d-{stream_idx}-{cnum}"))
                .map_err(|e| CodecError::malformed(format!("invalid W3D curve id: {e}")))?;
            let eid = EdgeId::mint(format!("dwf:geometry:edge#w3d-{stream_idx}-{cnum}"))
                .map_err(|e| CodecError::malformed(format!("invalid W3D edge id: {e}")))?;
            ctx.charge_entities(2, "W3D ellipse curve and edge")?;
            ir.geometry.curves.push(Curve::new(
                cid.clone(),
                CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse)),
            ));
            ir.geometry
                .edges
                .push(Edge::new(eid.clone(), EdgeCarrier::unbounded(Some(cid))));
            edges.push(eid);
        }
    }
    if edges.is_empty() {
        return Ok(None);
    }

    let bnum = counters.body;
    counters.body = counters
        .body
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed("W3D body overflow"))?;
    let body_id = BodyId::mint(format!("dwf:geometry:body#w3d-{stream_idx}-{bnum}"))
        .map_err(|e| CodecError::malformed(format!("invalid W3D body id: {e}")))?;
    let region_id = RegionId::mint(format!("dwf:geometry:region#w3d-{stream_idx}-{bnum}"))
        .map_err(|e| CodecError::malformed(format!("invalid W3D region id: {e}")))?;
    let shell_id = ShellId::mint(format!("dwf:geometry:shell#w3d-{stream_idx}-{bnum}"))
        .map_err(|e| CodecError::malformed(format!("invalid W3D shell id: {e}")))?;
    ctx.charge_entities(3, "W3D wire body topology")?;
    ir.geometry.bodies.push(Body {
        name: NonBlankString::new(wire.name.clone()).map(|s| s.as_str().to_owned()),
        visible: wire.visible,
        ..Body::new(body_id.clone(), BodyKind::Wire)
    });
    ir.geometry.regions.push(Region::new(
        region_id.clone(),
        body_id.clone(),
        vec![shell_id.clone()],
    ));
    ir.geometry
        .shells
        .push(Shell::with_members(shell_id, region_id, edges, Vec::new()));
    if let (Some(_), Some(aid)) = (wire.color, app_id) {
        bind_body_color(ctx, ir, counters, stream_idx, body_id.clone(), aid)?;
    }
    Ok(Some(body_id))
}

fn emit_line_edge(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    counters: &mut W3dEmitCounters,
    stream_idx: usize,
    a: [f64; 3],
    b: [f64; 3],
) -> Result<Option<EdgeId>, CodecError> {
    let d = vec_sub(b, a);
    let len = vec_norm(d);
    if !len.is_finite() || len <= MIN_CURVE_EXTENT {
        return Ok(None);
    }
    let dir = vec_scale(d, 1.0 / len);
    let Ok(line) = LineCurve::try_new(to_pt3(a), to_v3(dir)) else {
        return Ok(None);
    };
    let Ok(interval) = ParameterInterval::new([0.0, len]) else {
        return Ok(None);
    };
    let cnum = counters.curve;
    counters.curve = counters
        .curve
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed("W3D curve overflow"))?;
    let cid = CurveId::mint(format!("dwf:geometry:curve#w3d-{stream_idx}-{cnum}"))
        .map_err(|e| CodecError::malformed(format!("invalid W3D curve id: {e}")))?;
    let eid = EdgeId::mint(format!("dwf:geometry:edge#w3d-{stream_idx}-{cnum}"))
        .map_err(|e| CodecError::malformed(format!("invalid W3D edge id: {e}")))?;
    let v0 = emit_vertex(ctx, ir, counters, stream_idx, a)?;
    let v1 = emit_vertex(ctx, ir, counters, stream_idx, b)?;
    ctx.charge_entities(2, "W3D line curve and edge")?;
    ir.geometry.curves.push(Curve::new(
        cid.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Line(line)),
    ));
    ir.geometry.edges.push(Edge {
        ends: Some(EdgeEnds::new(v0, v1)),
        ..Edge::new(eid.clone(), EdgeCarrier::Bounded(cid, interval))
    });
    Ok(Some(eid))
}

/// Emits a planar `BodyKind::Sheet` for an HSF polygon (`G`).
pub(crate) fn emit_polygon_body(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    counters: &mut W3dEmitCounters,
    stream_idx: usize,
    poly: &W3dPolygon,
    scale_to_mm: f64,
    app_id: Option<AppearanceId>,
) -> Result<Option<BodyId>, CodecError> {
    if poly.points.len() < 3 {
        return Ok(None);
    }
    let mapped: Vec<[f64; 3]> = poly
        .points
        .iter()
        .map(|&p| transform_point(p, poly.matrix, scale_to_mm))
        .collect();
    let Some(normal) = newell_normal(&mapped) else {
        return Ok(None);
    };
    let u_axis = any_perp(normal);
    let Ok(plane) = PlaneSurface::try_new(to_pt3(mapped[0]), to_v3(normal), to_v3(u_axis)) else {
        return Ok(None);
    };

    let bnum = counters.body;
    counters.body = counters
        .body
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed("W3D body overflow"))?;
    let snum = counters.surface;
    counters.surface = counters
        .surface
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed("W3D surface overflow"))?;
    let fnum = counters.face;
    counters.face = counters
        .face
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed("W3D face overflow"))?;
    let lnum = counters.loop_id;
    counters.loop_id = counters
        .loop_id
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed("W3D loop overflow"))?;

    let body_id = BodyId::mint(format!("dwf:geometry:body#w3d-{stream_idx}-{bnum}"))
        .map_err(|e| CodecError::malformed(format!("invalid W3D body id: {e}")))?;
    let region_id = RegionId::mint(format!("dwf:geometry:region#w3d-{stream_idx}-{bnum}"))
        .map_err(|e| CodecError::malformed(format!("invalid W3D region id: {e}")))?;
    let shell_id = ShellId::mint(format!("dwf:geometry:shell#w3d-{stream_idx}-{bnum}"))
        .map_err(|e| CodecError::malformed(format!("invalid W3D shell id: {e}")))?;
    let surf_id = SurfaceId::mint(format!("dwf:geometry:surface#w3d-{stream_idx}-{snum}"))
        .map_err(|e| CodecError::malformed(format!("invalid W3D surface id: {e}")))?;
    let face_id = FaceId::mint(format!("dwf:geometry:face#w3d-{stream_idx}-{fnum}"))
        .map_err(|e| CodecError::malformed(format!("invalid W3D face id: {e}")))?;
    let loop_id = LoopId::mint(format!("dwf:geometry:loop#w3d-{stream_idx}-{lnum}"))
        .map_err(|e| CodecError::malformed(format!("invalid W3D loop id: {e}")))?;

    let mut vert_ids = Vec::with_capacity(mapped.len());
    for &p in &mapped {
        vert_ids.push(emit_vertex(ctx, ir, counters, stream_idx, p)?);
    }
    let mut coedge_ids = Vec::with_capacity(mapped.len());
    for i in 0..mapped.len() {
        let next_i = i
            .checked_add(1)
            .and_then(|v| v.checked_rem(mapped.len()))
            .ok_or_else(|| CodecError::malformed("W3D polygon index overflow"))?;
        let d = vec_sub(mapped[next_i], mapped[i]);
        let len = vec_norm(d);
        if !len.is_finite() || len <= MIN_CURVE_EXTENT {
            continue;
        }
        let Ok(line) = LineCurve::try_new(to_pt3(mapped[i]), to_v3(vec_scale(d, 1.0 / len))) else {
            continue;
        };
        let Ok(interval) = ParameterInterval::new([0.0, len]) else {
            continue;
        };
        let cnum = counters.curve;
        counters.curve = counters
            .curve
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("W3D curve overflow"))?;
        let enum_ce = counters.coedge;
        counters.coedge = counters
            .coedge
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("W3D coedge overflow"))?;
        let cid = CurveId::mint(format!("dwf:geometry:curve#w3d-{stream_idx}-{cnum}"))
            .map_err(|e| CodecError::malformed(format!("invalid W3D curve id: {e}")))?;
        let eid = EdgeId::mint(format!("dwf:geometry:edge#w3d-{stream_idx}-{cnum}"))
            .map_err(|e| CodecError::malformed(format!("invalid W3D edge id: {e}")))?;
        let ce_id = CoedgeId::mint(format!("dwf:geometry:coedge#w3d-{stream_idx}-{enum_ce}"))
            .map_err(|e| CodecError::malformed(format!("invalid W3D coedge id: {e}")))?;
        ctx.charge_entities(3, "W3D polygon curve, edge, coedge")?;
        ir.geometry.curves.push(Curve::new(
            cid.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Line(line)),
        ));
        ir.geometry.edges.push(Edge {
            ends: Some(EdgeEnds::new(vert_ids[i].clone(), vert_ids[next_i].clone())),
            ..Edge::new(eid.clone(), EdgeCarrier::Bounded(cid, interval))
        });
        ir.geometry.coedges.push(Coedge::new(
            ce_id.clone(),
            loop_id.clone(),
            eid,
            ce_id.clone(),
            Sense::Forward,
        ));
        coedge_ids.push(ce_id);
    }
    let Ok(ring) = LoopRing::new(coedge_ids, Vec::new()) else {
        return Ok(None);
    };
    ctx.charge_entities(6, "W3D polygon sheet topology")?;
    ir.geometry.surfaces.push(Surface::new(
        surf_id.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)),
    ));
    ir.geometry.loops.push(Loop {
        id: loop_id.clone(),
        face: face_id.clone(),
        boundary: LoopBoundary::Ring(ring),
    });
    ir.geometry.faces.push(Face::new(
        face_id.clone(),
        shell_id.clone(),
        surf_id,
        Sense::Forward,
        FaceLoops::classified(loop_id, Vec::new()),
    ));
    ir.geometry.bodies.push(Body {
        name: NonBlankString::new(poly.name.clone()).map(|s| s.as_str().to_owned()),
        visible: poly.visible,
        ..Body::new(body_id.clone(), BodyKind::Sheet)
    });
    ir.geometry.regions.push(Region::new(
        region_id.clone(),
        body_id.clone(),
        vec![shell_id.clone()],
    ));
    ir.geometry.shells.push(Shell::new(shell_id, region_id));
    if let (Some(_), Some(aid)) = (poly.color, app_id) {
        bind_body_color(ctx, ir, counters, stream_idx, body_id.clone(), aid)?;
    }
    Ok(Some(body_id))
}

fn newell_normal(pts: &[[f64; 3]]) -> Option<[f64; 3]> {
    let mut n = [0.0_f64; 3];
    let &last = pts.last()?;
    let mut prev = last;
    for &cur in pts {
        n[0] += (prev[1] - cur[1]) * (prev[2] + cur[2]);
        n[1] += (prev[2] - cur[2]) * (prev[0] + cur[0]);
        n[2] += (prev[0] - cur[0]) * (prev[1] + cur[1]);
        prev = cur;
    }
    vec_unit(n)
}

/// Emits an exact `CylinderSurface` B-rep (`BodyKind::Solid` when `caps == 3`, else `Sheet`).
/// Built as two half-cylinder faces + optional planar cap faces so every manifold
/// edge has exactly two oppositely-oriented coedges without seam self-loops.
pub(crate) fn emit_cylinder_body(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    counters: &mut W3dEmitCounters,
    stream_idx: usize,
    cyl: &W3dCylinder,
    scale_to_mm: f64,
    app_id: Option<AppearanceId>,
) -> Result<Option<BodyId>, CodecError> {
    let base = transform_point(cyl.base, cyl.matrix, scale_to_mm);
    let apex = transform_point(cyl.apex, cyl.matrix, scale_to_mm);
    let axis_raw = vec_sub(apex, base);
    let height = vec_norm(axis_raw);
    let radius = cyl.radius * transform_dir_and_scale(cyl.matrix, scale_to_mm);
    if !height.is_finite()
        || height <= MIN_CURVE_EXTENT
        || !radius.is_finite()
        || radius <= MIN_CURVE_EXTENT
    {
        return Ok(None);
    }
    let axis = vec_scale(axis_raw, 1.0 / height);
    let u_axis = any_perp(axis);
    let Ok(cyl_surf) = CylinderSurface::try_new(to_pt3(base), to_v3(axis), to_v3(u_axis), radius)
    else {
        return Ok(None);
    };

    let bnum = counters.body;
    counters.body = counters
        .body
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed("W3D body overflow"))?;
    let body_id = BodyId::mint(format!("dwf:geometry:body#w3d-{stream_idx}-{bnum}"))
        .map_err(|e| CodecError::malformed(format!("invalid W3D body id: {e}")))?;
    let region_id = RegionId::mint(format!("dwf:geometry:region#w3d-{stream_idx}-{bnum}"))
        .map_err(|e| CodecError::malformed(format!("invalid W3D region id: {e}")))?;
    let shell_id = ShellId::mint(format!("dwf:geometry:shell#w3d-{stream_idx}-{bnum}"))
        .map_err(|e| CodecError::malformed(format!("invalid W3D shell id: {e}")))?;

    let p_b0 = vec_add(base, vec_scale(u_axis, radius));
    let p_b1 = vec_sub(base, vec_scale(u_axis, radius));
    let p_t0 = vec_add(apex, vec_scale(u_axis, radius));
    let p_t1 = vec_sub(apex, vec_scale(u_axis, radius));
    let v_b0 = emit_vertex(ctx, ir, counters, stream_idx, p_b0)?;
    let v_b1 = emit_vertex(ctx, ir, counters, stream_idx, p_b1)?;
    let v_t0 = emit_vertex(ctx, ir, counters, stream_idx, p_t0)?;
    let v_t1 = emit_vertex(ctx, ir, counters, stream_idx, p_t1)?;

    let e_b0 = emit_circle_arc_edge(
        ctx,
        ir,
        counters,
        stream_idx,
        &ArcEdgeSpec {
            center: base,
            axis,
            u_axis,
            radius,
            bounds: [0.0, PI],
            v0: &v_b0,
            v1: &v_b1,
        },
    )?;
    let e_b1 = emit_circle_arc_edge(
        ctx,
        ir,
        counters,
        stream_idx,
        &ArcEdgeSpec {
            center: base,
            axis,
            u_axis,
            radius,
            bounds: [PI, TAU],
            v0: &v_b1,
            v1: &v_b0,
        },
    )?;
    let e_t0 = emit_circle_arc_edge(
        ctx,
        ir,
        counters,
        stream_idx,
        &ArcEdgeSpec {
            center: apex,
            axis,
            u_axis,
            radius,
            bounds: [0.0, PI],
            v0: &v_t0,
            v1: &v_t1,
        },
    )?;
    let e_t1 = emit_circle_arc_edge(
        ctx,
        ir,
        counters,
        stream_idx,
        &ArcEdgeSpec {
            center: apex,
            axis,
            u_axis,
            radius,
            bounds: [PI, TAU],
            v0: &v_t1,
            v1: &v_t0,
        },
    )?;
    let e_s0 = emit_bounded_line_with_verts(
        ctx,
        ir,
        counters,
        stream_idx,
        &LineEdgeSpec {
            origin: p_b0,
            dir: axis,
            len: height,
            v0: &v_b0,
            v1: &v_t0,
        },
    )?;
    let e_s1 = emit_bounded_line_with_verts(
        ctx,
        ir,
        counters,
        stream_idx,
        &LineEdgeSpec {
            origin: p_b1,
            dir: axis,
            len: height,
            v0: &v_b1,
            v1: &v_t1,
        },
    )?;
    let (Some(e_b0), Some(e_b1), Some(e_t0), Some(e_t1), Some(e_s0), Some(e_s1)) =
        (e_b0, e_b1, e_t0, e_t1, e_s0, e_s1)
    else {
        return Ok(None);
    };

    let s_cyl = emit_surface(
        ctx,
        ir,
        counters,
        stream_idx,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cyl_surf)),
    )?;
    let (f1_id, l1_id) = alloc_face_and_loop(counters, stream_idx)?;
    let (f2_id, l2_id) = alloc_face_and_loop(counters, stream_idx)?;

    let ce_f1_b0 = alloc_coedge_id(counters, stream_idx)?;
    let ce_f1_s1 = alloc_coedge_id(counters, stream_idx)?;
    let ce_f1_t0 = alloc_coedge_id(counters, stream_idx)?;
    let ce_f1_s0 = alloc_coedge_id(counters, stream_idx)?;

    let ce_f2_b1 = alloc_coedge_id(counters, stream_idx)?;
    let ce_f2_s0 = alloc_coedge_id(counters, stream_idx)?;
    let ce_f2_t1 = alloc_coedge_id(counters, stream_idx)?;
    let ce_f2_s1 = alloc_coedge_id(counters, stream_idx)?;

    let has_bot = (cyl.caps & 1) != 0;
    let has_top = (cyl.caps & 2) != 0;

    let (ce_bot_b1, ce_bot_b0, bot_face_loop) = if has_bot {
        let (fb, lb) = alloc_face_and_loop(counters, stream_idx)?;
        (
            alloc_coedge_id(counters, stream_idx)?,
            alloc_coedge_id(counters, stream_idx)?,
            Some((fb, lb)),
        )
    } else {
        (ce_f2_b1.clone(), ce_f1_b0.clone(), None)
    };
    let (ce_top_t0, ce_top_t1, top_face_loop) = if has_top {
        let (ft, lt) = alloc_face_and_loop(counters, stream_idx)?;
        (
            alloc_coedge_id(counters, stream_idx)?,
            alloc_coedge_id(counters, stream_idx)?,
            Some((ft, lt)),
        )
    } else {
        (ce_f1_t0.clone(), ce_f2_t1.clone(), None)
    };

    ctx.charge_entities(8, "W3D cylinder face coedges")?;
    ir.geometry.coedges.push(Coedge::new(
        ce_f1_b0.clone(),
        l1_id.clone(),
        e_b0.clone(),
        ce_bot_b0.clone(),
        Sense::Forward,
    ));
    ir.geometry.coedges.push(Coedge::new(
        ce_f1_s1.clone(),
        l1_id.clone(),
        e_s1.clone(),
        ce_f2_s1.clone(),
        Sense::Forward,
    ));
    ir.geometry.coedges.push(Coedge::new(
        ce_f1_t0.clone(),
        l1_id.clone(),
        e_t0.clone(),
        ce_top_t0.clone(),
        Sense::Reversed,
    ));
    ir.geometry.coedges.push(Coedge::new(
        ce_f1_s0.clone(),
        l1_id.clone(),
        e_s0.clone(),
        ce_f2_s0.clone(),
        Sense::Reversed,
    ));

    ir.geometry.coedges.push(Coedge::new(
        ce_f2_b1.clone(),
        l2_id.clone(),
        e_b1.clone(),
        ce_bot_b1.clone(),
        Sense::Forward,
    ));
    ir.geometry.coedges.push(Coedge::new(
        ce_f2_s0.clone(),
        l2_id.clone(),
        e_s0,
        ce_f1_s0.clone(),
        Sense::Forward,
    ));
    ir.geometry.coedges.push(Coedge::new(
        ce_f2_t1.clone(),
        l2_id.clone(),
        e_t1.clone(),
        ce_top_t1.clone(),
        Sense::Reversed,
    ));
    ir.geometry.coedges.push(Coedge::new(
        ce_f2_s1.clone(),
        l2_id.clone(),
        e_s1,
        ce_f1_s1.clone(),
        Sense::Reversed,
    ));

    push_face_with_ring(
        ctx,
        ir,
        f1_id,
        shell_id.clone(),
        s_cyl.clone(),
        l1_id,
        vec![ce_f1_b0.clone(), ce_f1_s1, ce_f1_t0.clone(), ce_f1_s0],
    )?;
    push_face_with_ring(
        ctx,
        ir,
        f2_id,
        shell_id.clone(),
        s_cyl,
        l2_id,
        vec![ce_f2_b1.clone(), ce_f2_s0, ce_f2_t1.clone(), ce_f2_s1],
    )?;

    if let Some((fb, lb)) = bot_face_loop {
        if let Ok(bot_plane) =
            PlaneSurface::try_new(to_pt3(base), to_v3(vec_scale(axis, -1.0)), to_v3(u_axis))
        {
            let s_bot = emit_surface(
                ctx,
                ir,
                counters,
                stream_idx,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(bot_plane)),
            )?;
            ctx.charge_entities(2, "W3D cylinder bottom cap coedges")?;
            ir.geometry.coedges.push(Coedge::new(
                ce_bot_b1.clone(),
                lb.clone(),
                e_b1,
                ce_f2_b1,
                Sense::Reversed,
            ));
            ir.geometry.coedges.push(Coedge::new(
                ce_bot_b0.clone(),
                lb.clone(),
                e_b0,
                ce_f1_b0,
                Sense::Reversed,
            ));
            push_face_with_ring(
                ctx,
                ir,
                fb,
                shell_id.clone(),
                s_bot,
                lb,
                vec![ce_bot_b1, ce_bot_b0],
            )?;
        }
    }
    if let Some((ft, lt)) = top_face_loop {
        if let Ok(top_plane) = PlaneSurface::try_new(to_pt3(apex), to_v3(axis), to_v3(u_axis)) {
            let s_top = emit_surface(
                ctx,
                ir,
                counters,
                stream_idx,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(top_plane)),
            )?;
            ctx.charge_entities(2, "W3D cylinder top cap coedges")?;
            ir.geometry.coedges.push(Coedge::new(
                ce_top_t0.clone(),
                lt.clone(),
                e_t0,
                ce_f1_t0,
                Sense::Forward,
            ));
            ir.geometry.coedges.push(Coedge::new(
                ce_top_t1.clone(),
                lt.clone(),
                e_t1,
                ce_f2_t1,
                Sense::Forward,
            ));
            push_face_with_ring(
                ctx,
                ir,
                ft,
                shell_id.clone(),
                s_top,
                lt,
                vec![ce_top_t0, ce_top_t1],
            )?;
        }
    }

    let kind = if has_bot && has_top {
        BodyKind::Solid
    } else {
        BodyKind::Sheet
    };
    ctx.charge_entities(3, "W3D cylinder body topology")?;
    ir.geometry.bodies.push(Body {
        name: NonBlankString::new(cyl.name.clone()).map(|s| s.as_str().to_owned()),
        visible: cyl.visible,
        ..Body::new(body_id.clone(), kind)
    });
    ir.geometry.regions.push(Region::new(
        region_id.clone(),
        body_id.clone(),
        vec![shell_id.clone()],
    ));
    ir.geometry.shells.push(Shell::new(shell_id, region_id));
    if let (Some(_), Some(aid)) = (cyl.color, app_id) {
        bind_body_color(ctx, ir, counters, stream_idx, body_id.clone(), aid)?;
    }
    Ok(Some(body_id))
}

/// Emits an exact closed `SphereSurface` `BodyKind::Solid`.
pub(crate) fn emit_sphere_body(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    counters: &mut W3dEmitCounters,
    stream_idx: usize,
    sphere: &W3dSphere,
    scale_to_mm: f64,
    app_id: Option<AppearanceId>,
) -> Result<Option<BodyId>, CodecError> {
    let center = transform_point(sphere.center, sphere.matrix, scale_to_mm);
    let radius = sphere.radius * transform_dir_and_scale(sphere.matrix, scale_to_mm);
    if !radius.is_finite() || radius <= MIN_CURVE_EXTENT {
        return Ok(None);
    }
    let Ok(surf) = SphereSurface::try_new(
        to_pt3(center),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        radius,
    ) else {
        return Ok(None);
    };
    let bnum = counters.body;
    counters.body = counters
        .body
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed("W3D body overflow"))?;
    let fnum = counters.face;
    counters.face = counters
        .face
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed("W3D face overflow"))?;
    let body_id = BodyId::mint(format!("dwf:geometry:body#w3d-{stream_idx}-{bnum}"))
        .map_err(|e| CodecError::malformed(format!("invalid W3D body id: {e}")))?;
    let region_id = RegionId::mint(format!("dwf:geometry:region#w3d-{stream_idx}-{bnum}"))
        .map_err(|e| CodecError::malformed(format!("invalid W3D region id: {e}")))?;
    let shell_id = ShellId::mint(format!("dwf:geometry:shell#w3d-{stream_idx}-{bnum}"))
        .map_err(|e| CodecError::malformed(format!("invalid W3D shell id: {e}")))?;
    let face_id = FaceId::mint(format!("dwf:geometry:face#w3d-{stream_idx}-{fnum}"))
        .map_err(|e| CodecError::malformed(format!("invalid W3D face id: {e}")))?;
    let surf_id = emit_surface(
        ctx,
        ir,
        counters,
        stream_idx,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(surf)),
    )?;
    ctx.charge_entities(4, "W3D sphere solid body topology")?;
    ir.geometry.faces.push(Face::new(
        face_id.clone(),
        shell_id.clone(),
        surf_id,
        Sense::Forward,
        FaceLoops::unspecified(Vec::new()),
    ));
    ir.geometry.bodies.push(Body {
        name: NonBlankString::new(sphere.name.clone()).map(|s| s.as_str().to_owned()),
        visible: sphere.visible,
        ..Body::new(body_id.clone(), BodyKind::Solid)
    });
    ir.geometry.regions.push(Region::new(
        region_id.clone(),
        body_id.clone(),
        vec![shell_id.clone()],
    ));
    ir.geometry.shells.push(Shell::new(shell_id, region_id));
    if let (Some(_), Some(aid)) = (sphere.color, app_id) {
        bind_body_color(ctx, ir, counters, stream_idx, body_id.clone(), aid)?;
    }
    Ok(Some(body_id))
}

/// Emits a `PointCloud` record for HSF marker geometry (`M`).
pub(crate) fn emit_point_cloud(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    counters: &mut W3dEmitCounters,
    stream_idx: usize,
    def_id: &ProductDefinitionId,
    cloud: &W3dMarkerCloud,
    scale_to_mm: f64,
) -> Result<(), CodecError> {
    if cloud.positions.is_empty() {
        return Ok(());
    }
    let positions: Vec<FinitePoint3> = cloud
        .positions
        .iter()
        .map(|&p| {
            let world = transform_point(p, cloud.matrix, scale_to_mm);
            FinitePoint3::new(to_pt3(world))
                .ok_or_else(|| CodecError::malformed("non-finite W3D marker position"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let pc_num = counters.point_cloud;
    counters.point_cloud = counters
        .point_cloud
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed("W3D point cloud overflow"))?;
    let pc_id = PointCloudId::mint(format!("dwf:model:point-cloud#w3d-{stream_idx}-{pc_num}"))
        .map_err(|e| CodecError::malformed(format!("invalid W3D point cloud id: {e}")))?;
    let color = cloud.color.map(|c| Color::from_rgba8(c.r, c.g, c.b, c.a));
    let mut pc = PointCloud {
        positions,
        ..PointCloud::new(pc_id, def_id.clone())
    };
    pc.name = NonBlankString::new(cloud.name.clone());
    pc.color = color;
    pc.visible = cloud.visible;
    let bytes = u64_from_index(cloud.positions.len())
        .checked_mul(24)
        .ok_or_else(|| CodecError::malformed("W3D marker byte overflow"))?;
    ctx.retain_bytes(bytes, "retain W3D marker point cloud")?;
    ctx.charge_entities(1, "W3D point cloud")?;
    ir.model.point_clouds.push(pc);
    Ok(())
}

/// Emits a `SavedView` record for an HSF `TKE_Camera` (`K`).
pub(crate) fn emit_saved_view(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    counters: &mut W3dEmitCounters,
    stream_idx: usize,
    root_def_id: &ProductDefinitionId,
    cam: &W3dCamera,
    scale_to_mm: f64,
) -> Result<(), CodecError> {
    let eye = vec_scale(cam.eye, scale_to_mm);
    let target = vec_scale(cam.target, scale_to_mm);
    let fwd_raw = vec_sub(target, eye);
    let dist = vec_norm(fwd_raw);
    if !dist.is_finite() || dist <= MIN_CURVE_EXTENT {
        return Ok(());
    }
    let fwd = vec_scale(fwd_raw, 1.0 / dist);
    let up_proj = vec_sub(cam.up, vec_scale(fwd, vec_dot(cam.up, fwd)));
    let up_unit = vec_unit(up_proj).unwrap_or_else(|| any_perp(fwd));
    let (Some(eye_pt), Some(target_pt), Some(up_vec)) = (
        FinitePoint3::new(to_pt3(eye)),
        FinitePoint3::new(to_pt3(target)),
        UnitVector3::new(to_v3(up_unit)),
    ) else {
        return Ok(());
    };
    let field_h_mm = cam.field_h * scale_to_mm;
    let projection = if cam.perspective {
        let fov = 2.0 * f64::portable_atan2(field_h_mm, 2.0 * dist);
        let Some(angle) = InteriorAngle::new(fov) else {
            return Ok(());
        };
        ViewProjection::Perspective {
            field_of_view: angle,
        }
    } else {
        let Some(height) = PositiveLength::new(field_h_mm) else {
            return Ok(());
        };
        ViewProjection::Orthographic { height }
    };
    let vnum = counters.saved_view;
    counters.saved_view = counters
        .saved_view
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed("W3D saved view overflow"))?;
    let view_id = SavedViewId::mint(format!("dwf:model:saved-view#w3d-{stream_idx}-{vnum}"))
        .map_err(|e| CodecError::malformed(format!("invalid W3D saved view id: {e}")))?;
    let mut sv = SavedView::new(view_id, vnum == 0);
    sv.definition = Some(root_def_id.clone());
    sv.name = (!cam.name.trim().is_empty()).then(|| cam.name.clone());
    sv.camera = Some(ViewCamera {
        eye: eye_pt,
        target: target_pt,
        up: up_vec,
        projection,
    });
    ctx.charge_entities(1, "W3D saved camera view")?;
    ir.model.saved_views.push(sv);
    Ok(())
}

/// Ensures an appearance asset exists for `rgba` inside `appearances`.
pub(crate) fn ensure_w3d_appearance(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    appearances: &mut std::collections::BTreeMap<Rgba, AppearanceId>,
    rgba: Rgba,
) -> Result<AppearanceId, CodecError> {
    if let Some(existing) = appearances.get(&rgba) {
        return Ok(existing.clone());
    }
    let id = AppearanceId::mint(format!(
        "dwf:model:appearance#w3d-rgba-{:02x}{:02x}{:02x}{:02x}",
        rgba.r, rgba.g, rgba.b, rgba.a
    ))
    .map_err(|e| CodecError::malformed(format!("invalid W3D appearance id: {e}")))?;
    let mut app = Appearance::of_color(
        id.clone(),
        "dwf.w3d",
        Color::from_rgba8(rgba.r, rgba.g, rgba.b, rgba.a),
    );
    app.name = Some(format!("#{:02x}{:02x}{:02x}", rgba.r, rgba.g, rgba.b));
    ctx.charge_entities(1, "W3D appearance asset")?;
    ir.model.appearances.push(app);
    appearances.insert(rgba, id.clone());
    Ok(id)
}

fn emit_surface(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    counters: &mut W3dEmitCounters,
    stream_idx: usize,
    geom: SurfaceGeometry,
) -> Result<SurfaceId, CodecError> {
    let snum = counters.surface;
    counters.surface = counters
        .surface
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed("W3D surface overflow"))?;
    let id = SurfaceId::mint(format!("dwf:geometry:surface#w3d-{stream_idx}-{snum}"))
        .map_err(|e| CodecError::malformed(format!("invalid W3D surface id: {e}")))?;
    ctx.charge_entities(1, "W3D surface")?;
    ir.geometry.surfaces.push(Surface::new(id.clone(), geom));
    Ok(id)
}

fn alloc_face_and_loop(
    counters: &mut W3dEmitCounters,
    stream_idx: usize,
) -> Result<(FaceId, LoopId), CodecError> {
    let fnum = counters.face;
    counters.face = counters
        .face
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed("W3D face overflow"))?;
    let lnum = counters.loop_id;
    counters.loop_id = counters
        .loop_id
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed("W3D loop overflow"))?;
    let fid = FaceId::mint(format!("dwf:geometry:face#w3d-{stream_idx}-{fnum}"))
        .map_err(|e| CodecError::malformed(format!("invalid W3D face id: {e}")))?;
    let lid = LoopId::mint(format!("dwf:geometry:loop#w3d-{stream_idx}-{lnum}"))
        .map_err(|e| CodecError::malformed(format!("invalid W3D loop id: {e}")))?;
    Ok((fid, lid))
}

fn alloc_coedge_id(
    counters: &mut W3dEmitCounters,
    stream_idx: usize,
) -> Result<CoedgeId, CodecError> {
    let cnum = counters.coedge;
    counters.coedge = counters
        .coedge
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed("W3D coedge overflow"))?;
    CoedgeId::mint(format!("dwf:geometry:coedge#w3d-{stream_idx}-{cnum}"))
        .map_err(|e| CodecError::malformed(format!("invalid W3D coedge id: {e}")))
}

fn push_face_with_ring(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    face_id: FaceId,
    shell_id: ShellId,
    surf_id: SurfaceId,
    loop_id: LoopId,
    coedges: Vec<CoedgeId>,
) -> Result<(), CodecError> {
    let ring = LoopRing::new(coedges, Vec::new())
        .map_err(|_| CodecError::malformed("invalid W3D face loop ring"))?;
    ctx.charge_entities(2, "W3D face and loop")?;
    ir.geometry.loops.push(Loop {
        id: loop_id.clone(),
        face: face_id.clone(),
        boundary: LoopBoundary::Ring(ring),
    });
    ir.geometry.faces.push(Face::new(
        face_id,
        shell_id,
        surf_id,
        Sense::Forward,
        FaceLoops::classified(loop_id, Vec::new()),
    ));
    Ok(())
}

struct ArcEdgeSpec<'a> {
    center: [f64; 3],
    axis: [f64; 3],
    u_axis: [f64; 3],
    radius: f64,
    bounds: [f64; 2],
    v0: &'a VertexId,
    v1: &'a VertexId,
}

fn emit_circle_arc_edge(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    counters: &mut W3dEmitCounters,
    stream_idx: usize,
    spec: &ArcEdgeSpec<'_>,
) -> Result<Option<EdgeId>, CodecError> {
    let Ok(circle) = CircleCurve::try_new(
        to_pt3(spec.center),
        to_v3(spec.axis),
        to_v3(spec.u_axis),
        spec.radius,
    ) else {
        return Ok(None);
    };
    let Ok(interval) = ParameterInterval::new(spec.bounds) else {
        return Ok(None);
    };
    let cnum = counters.curve;
    counters.curve = counters
        .curve
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed("W3D curve overflow"))?;
    let cid = CurveId::mint(format!("dwf:geometry:curve#w3d-{stream_idx}-{cnum}"))
        .map_err(|e| CodecError::malformed(format!("invalid W3D curve id: {e}")))?;
    let eid = EdgeId::mint(format!("dwf:geometry:edge#w3d-{stream_idx}-{cnum}"))
        .map_err(|e| CodecError::malformed(format!("invalid W3D edge id: {e}")))?;
    ctx.charge_entities(2, "W3D arc curve and edge")?;
    ir.geometry.curves.push(Curve::new(
        cid.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)),
    ));
    ir.geometry.edges.push(Edge {
        ends: Some(EdgeEnds::new(spec.v0.clone(), spec.v1.clone())),
        ..Edge::new(eid.clone(), EdgeCarrier::Bounded(cid, interval))
    });
    Ok(Some(eid))
}

struct LineEdgeSpec<'a> {
    origin: [f64; 3],
    dir: [f64; 3],
    len: f64,
    v0: &'a VertexId,
    v1: &'a VertexId,
}

fn emit_bounded_line_with_verts(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    counters: &mut W3dEmitCounters,
    stream_idx: usize,
    spec: &LineEdgeSpec<'_>,
) -> Result<Option<EdgeId>, CodecError> {
    let Ok(line) = LineCurve::try_new(to_pt3(spec.origin), to_v3(spec.dir)) else {
        return Ok(None);
    };
    let Ok(interval) = ParameterInterval::new([0.0, spec.len]) else {
        return Ok(None);
    };
    let cnum = counters.curve;
    counters.curve = counters
        .curve
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed("W3D curve overflow"))?;
    let cid = CurveId::mint(format!("dwf:geometry:curve#w3d-{stream_idx}-{cnum}"))
        .map_err(|e| CodecError::malformed(format!("invalid W3D curve id: {e}")))?;
    let eid = EdgeId::mint(format!("dwf:geometry:edge#w3d-{stream_idx}-{cnum}"))
        .map_err(|e| CodecError::malformed(format!("invalid W3D edge id: {e}")))?;
    ctx.charge_entities(2, "W3D cylinder seam line")?;
    ir.geometry.curves.push(Curve::new(
        cid.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Line(line)),
    ));
    ir.geometry.edges.push(Edge {
        ends: Some(EdgeEnds::new(spec.v0.clone(), spec.v1.clone())),
        ..Edge::new(eid.clone(), EdgeCarrier::Bounded(cid, interval))
    });
    Ok(Some(eid))
}
