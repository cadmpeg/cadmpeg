// SPDX-License-Identifier: Apache-2.0
//! Clean-room bounded parsers for V7 ISFF 3D primitives, parametric curves,
//! point strings, B-spline surfaces, and Type 18/19 surface/solid headers.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use cadmpeg_core::decode::View;

use crate::v7::{read_me_i32, read_me_u32, vax_d_float_to_f64};

/// Element type code for ISFF Type 11 parametric (Overhauser / Catmull-Rom) curve.
pub(crate) const ELEMENT_TYPE_CURVE: u8 = 11;
/// Element type code for ISFF Type 18 3D surface complex header.
pub(crate) const ELEMENT_TYPE_SURFACE_HEADER: u8 = 18;
/// Element type code for ISFF Type 19 3D solid complex header.
pub(crate) const ELEMENT_TYPE_SOLID_HEADER: u8 = 19;
/// Element type code for ISFF Type 22 point string.
pub(crate) const ELEMENT_TYPE_POINT_STRING: u8 = 22;
/// Element type code for ISFF Type 23 truncated cone.
pub(crate) const ELEMENT_TYPE_TRUNCATED_CONE: u8 = 23;
/// Element type code for ISFF Type 24 B-spline surface complex header.
pub(crate) const ELEMENT_TYPE_BSPLINE_SURFACE_HEADER: u8 = 24;
/// Element type code for ISFF Type 25 B-spline surface trim boundary.
pub(crate) const ELEMENT_TYPE_BSPLINE_BOUNDARY: u8 = 25;

/// Byte length of the common ISFF graphic display header (18 words).
const GRAPHIC_HEADER_LEN: usize = 36;
/// Minimum byte length of an ISFF Type 23 truncated cone element.
const TRUNCATED_CONE_MIN_LEN: usize = 118;
/// Minimum byte length of an ISFF Type 24 B-spline surface header element.
const BSPLINE_SURFACE_HEADER_MIN_LEN: usize = 52;
/// Minimum byte length of an ISFF Type 18/19 surface or solid header element.
const SURFACE_HEADER_MIN_LEN: usize = 42;
/// Scale factor for 3D orientation quaternion components (`2^31 - 1`).
const QUAT_SCALE: f64 = 2_147_483_647.0;
/// Minimum non-degenerate quaternion norm accepted for 3D orientation frames.
const MIN_QUAT_NORM: f64 = 1e-12;
/// Minimum vertex count for a Type 11 Overhauser / Catmull-Rom curve.
const MIN_PARAMETRIC_CURVE_VERTS: usize = 4;
/// Maximum vertex count for a Type 11 curve or Type 22 point string.
// resource-cap: MAX_V7_SURFACE_VERTICES = 2
pub(crate) const MAX_V7_SURFACE_VERTICES: usize = 65_535;
/// Maximum pole count per axis on a Type 24 B-spline surface.
// resource-cap: MAX_V7_BSPLINE_SURF_AXIS_POLES = 2
pub(crate) const MAX_V7_BSPLINE_SURF_AXIS_POLES: usize = 512;
/// Maximum total pole count (`u * v`) on a Type 24 B-spline surface.
// resource-cap: MAX_V7_BSPLINE_SURF_TOTAL_POLES = 2
pub(crate) const MAX_V7_BSPLINE_SURF_TOTAL_POLES: usize = 16_384;
/// Maximum knot count per axis on a Type 24 B-spline surface.
// resource-cap: MAX_V7_BSPLINE_SURF_AXIS_KNOTS = 2
pub(crate) const MAX_V7_BSPLINE_SURF_AXIS_KNOTS: usize = 544;
/// Maximum declared trim boundary count on a Type 24 B-spline surface.
// resource-cap: MAX_V7_BSPLINE_SURF_BOUNDS = 1
pub(crate) const MAX_V7_BSPLINE_SURF_BOUNDS: usize = 1_024;
/// Maximum child count in a Type 18/19 surface or solid complex header.
// resource-cap: MAX_V7_SURFACE_CHILDREN = 2
pub(crate) const MAX_V7_SURFACE_CHILDREN: usize = 65_535;
/// Minimum valid B-spline order (linear).
const MIN_BSPLINE_ORDER: u8 = 2;
/// Maximum valid B-spline order accepted in surface decoding.
// resource-cap: MAX_V7_BSPLINE_ORDER = 1
const MAX_V7_BSPLINE_ORDER: u8 = 17;
/// ISFF angular scale: integer units per degree.
const ANGLE_UNITS_PER_DEG: f64 = 360_000.0;
/// Minimum non-zero revolution sweep magnitude in degrees.
const MIN_SWEEP_DEG: f64 = 1e-9;
/// Tolerance around a full 360-degree revolution sweep.
const FULL_SWEEP_DEG_TOL: f64 = 1e-6;

/// Parsed payload for an ISFF Type 23 truncated cone.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct V7TruncatedCone {
    pub(crate) cone_type: u16,
    pub(crate) is_surface: bool,
    pub(crate) frame: [[f64; 3]; 3],
    pub(crate) radius1_uor: f64,
    pub(crate) radius2_uor: f64,
    pub(crate) center1_uor: [f64; 3],
    pub(crate) center2_uor: [f64; 3],
}

/// Parsed header fields for an ISFF Type 24 B-spline surface complex.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BSplineSurfaceHeader {
    pub(crate) desc_words: u32,
    pub(crate) u_order: u8,
    pub(crate) v_order: u8,
    pub(crate) u_closed: bool,
    pub(crate) v_closed: bool,
    pub(crate) rational: bool,
    pub(crate) num_poles_u: usize,
    pub(crate) num_poles_v: usize,
    pub(crate) num_knots_u: usize,
    pub(crate) num_knots_v: usize,
    pub(crate) num_bounds: usize,
}

/// Parsed payload for an ISFF Type 24 B-spline surface complex (with child records).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct V7BSplineSurface {
    pub(crate) u_order: u8,
    pub(crate) v_order: u8,
    pub(crate) u_closed: bool,
    pub(crate) v_closed: bool,
    pub(crate) rational: bool,
    pub(crate) num_poles_u: usize,
    pub(crate) num_poles_v: usize,
    /// Grid stored as `rows[u][v]` (outer index `u`, inner index `v`).
    pub(crate) poles_uor: Vec<Vec<[f64; 3]>>,
    pub(crate) u_knots: Option<Vec<f64>>,
    pub(crate) v_knots: Option<Vec<f64>>,
    /// Rational weights stored as `weights[u][v]` when present.
    pub(crate) weights: Option<Vec<Vec<f64>>>,
    /// `Some(declared_count)` when Type 25 trim boundaries were declared or attached.
    pub(crate) trim_boundaries: Option<usize>,
}

/// Parsed header fields for an ISFF Type 18 (3D Surface) or Type 19 (3D Solid).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct V7SurfaceHeader {
    pub(crate) totlength: u16,
    pub(crate) numelems: u16,
    pub(crate) subtype: u8,
    pub(crate) bound_elems: u8,
    /// Optional explicit revolution sweep angle in radians when carried past offset `0x2A`.
    pub(crate) sweep_rad: Option<f64>,
}

/// Decodes a 3D orientation frame from four scaled middle-endian quaternion integers.
pub(crate) fn decode_quaternion_frame(raw: [i32; 4]) -> Option<[[f64; 3]; 3]> {
    let qw = f64::from(raw[0]) / QUAT_SCALE;
    let qx = f64::from(raw[1]) / QUAT_SCALE;
    let qy = f64::from(raw[2]) / QUAT_SCALE;
    let qz = f64::from(raw[3]) / QUAT_SCALE;
    let norm = (qw * qw + qx * qx + qy * qy + qz * qz).sqrt();
    if !norm.is_finite() || norm <= MIN_QUAT_NORM {
        return None;
    }
    let (qw, qx, qy, qz) = (qw / norm, qx / norm, qy / norm, qz / norm);
    let r00 = 1.0 - 2.0 * (qy * qy + qz * qz);
    let r01 = 2.0 * (qx * qy - qw * qz);
    let r02 = 2.0 * (qx * qz + qw * qy);
    let r10 = 2.0 * (qx * qy + qw * qz);
    let r11 = 1.0 - 2.0 * (qx * qx + qz * qz);
    let r12 = 2.0 * (qy * qz - qw * qx);
    let r20 = 2.0 * (qx * qz - qw * qy);
    let r21 = 2.0 * (qy * qz + qw * qx);
    let r22 = 1.0 - 2.0 * (qx * qx + qy * qy);
    let rows = [[r00, r01, r02], [r10, r11, r12], [r20, r21, r22]];
    if rows.iter().flatten().all(|v| v.is_finite()) {
        Some(rows)
    } else {
        None
    }
}

fn read_me_point(elem: &[u8], offset: usize, is_3d: bool) -> Option<[f64; 3]> {
    let x = f64::from(read_me_i32(elem, offset)?);
    let y = f64::from(read_me_i32(elem, offset.checked_add(4)?)?);
    let z = if is_3d {
        f64::from(read_me_i32(elem, offset.checked_add(8)?)?)
    } else {
        0.0
    };
    Some([x, y, z])
}

fn read_vax_point_3d(elem: &[u8], offset: usize) -> Option<[f64; 3]> {
    let x = vax_d_float_to_f64(elem, offset)?;
    let y = vax_d_float_to_f64(elem, offset.checked_add(8)?)?;
    let z = vax_d_float_to_f64(elem, offset.checked_add(16)?)?;
    Some([x, y, z])
}

/// Parses an ISFF Type 11 parametric curve vertex list (`n >= 4`).
pub(crate) fn parse_parametric_curve_vertices(elem: &[u8], is_3d: bool) -> Option<Vec<[f64; 3]>> {
    let count = usize::from(View::u16_le_at(elem, GRAPHIC_HEADER_LEN)?);
    if !(MIN_PARAMETRIC_CURVE_VERTS..=MAX_V7_SURFACE_VERTICES).contains(&count) {
        return None;
    }
    let stride = if is_3d { 12 } else { 8 };
    let data_start = GRAPHIC_HEADER_LEN.checked_add(2)?;
    let needed = data_start.checked_add(count.checked_mul(stride)?)?;
    if elem.len() < needed {
        return None;
    }
    let mut vertices = Vec::new();
    if vertices.try_reserve_exact(count).is_err() {
        return None;
    }
    let mut off = data_start;
    for _ in 0..count {
        vertices.push(read_me_point(elem, off, is_3d)?);
        off = off.checked_add(stride)?;
    }
    Some(vertices)
}

/// Parses an ISFF Type 22 point string vertex list (`n >= 1`).
///
/// Trailing per-point orientation angles (2D) or quaternions (3D) are bounds-checked
/// when present and skipped cleanly.
pub(crate) fn parse_point_string_points(elem: &[u8], is_3d: bool) -> Option<Vec<[f64; 3]>> {
    let count = usize::from(View::u16_le_at(elem, GRAPHIC_HEADER_LEN)?);
    if count == 0 || count > MAX_V7_SURFACE_VERTICES {
        return None;
    }
    let stride = if is_3d { 12 } else { 8 };
    let data_start = GRAPHIC_HEADER_LEN.checked_add(2)?;
    let points_end = data_start.checked_add(count.checked_mul(stride)?)?;
    if elem.len() < points_end {
        return None;
    }
    let mut points = Vec::new();
    if points.try_reserve_exact(count).is_err() {
        return None;
    }
    let mut off = data_start;
    for _ in 0..count {
        points.push(read_me_point(elem, off, is_3d)?);
        off = off.checked_add(stride)?;
    }
    Some(points)
}

/// Parses an ISFF Type 23 truncated cone payload.
///
/// Layout:
/// - `0x24..0x26`: `u16` LE cone type/flags (bit `0x8000` marks open surface)
/// - `0x26..0x36`: 3D quaternion (`4 ×` middle-endian `i32` scaled by `2^31 - 1`)
/// - `0x36..0x3E`: VAX D-float `radius1`
/// - `0x3E..0x46`: VAX D-float `radius2`
/// - `0x46..0x5E`: VAX D-float `center1` (`X, Y, Z`)
/// - `0x5E..0x76`: VAX D-float `center2` (`X, Y, Z`)
pub(crate) fn parse_truncated_cone(elem: &[u8]) -> Option<V7TruncatedCone> {
    if elem.len() < TRUNCATED_CONE_MIN_LEN {
        return None;
    }
    let cone_type = View::u16_le_at(elem, GRAPHIC_HEADER_LEN)?;
    let is_surface = (cone_type & 0x8000) != 0;
    let q = [
        read_me_i32(elem, 0x26)?,
        read_me_i32(elem, 0x2A)?,
        read_me_i32(elem, 0x2E)?,
        read_me_i32(elem, 0x32)?,
    ];
    let frame = decode_quaternion_frame(q)?;
    let radius1_uor = vax_d_float_to_f64(elem, 0x36)?;
    let radius2_uor = vax_d_float_to_f64(elem, 0x3E)?;
    let center1_uor = read_vax_point_3d(elem, 0x46)?;
    let center2_uor = read_vax_point_3d(elem, 0x5E)?;
    if !radius1_uor.is_finite()
        || !radius2_uor.is_finite()
        || radius1_uor < 0.0
        || radius2_uor < 0.0
    {
        return None;
    }
    Some(V7TruncatedCone {
        cone_type,
        is_surface,
        frame,
        radius1_uor,
        radius2_uor,
        center1_uor,
        center2_uor,
    })
}

/// Parses an ISFF Type 24 B-spline surface complex header.
pub(crate) fn parse_bspline_surface_header(elem: &[u8]) -> Option<BSplineSurfaceHeader> {
    if elem.len() < BSPLINE_SURFACE_HEADER_MIN_LEN {
        return None;
    }
    let desc_words = read_me_u32(elem, 0x24)?;
    let flags_u = *elem.get(0x28)?;
    let flags_v = *elem.get(0x29)?;
    let u_order = (flags_u & 0x0F).checked_add(MIN_BSPLINE_ORDER)?;
    let v_order = (flags_v & 0x0F).checked_add(MIN_BSPLINE_ORDER)?;
    if u_order > MAX_V7_BSPLINE_ORDER || v_order > MAX_V7_BSPLINE_ORDER {
        return None;
    }
    let rational = (flags_u & 0x40) != 0;
    let u_closed = (flags_u & 0x80) != 0;
    let v_closed = (flags_v & 0x80) != 0;
    let num_poles_u = usize::from(View::u16_le_at(elem, 0x2A)?);
    let num_poles_v = usize::from(View::u16_le_at(elem, 0x2C)?);
    let num_knots_u = usize::from(View::u16_le_at(elem, 0x2E)?);
    let num_knots_v = usize::from(View::u16_le_at(elem, 0x30)?);
    let num_bounds = usize::from(View::u16_le_at(elem, 0x32)?);

    if num_poles_u < usize::from(u_order)
        || num_poles_v < usize::from(v_order)
        || num_poles_u > MAX_V7_BSPLINE_SURF_AXIS_POLES
        || num_poles_v > MAX_V7_BSPLINE_SURF_AXIS_POLES
        || num_knots_u > MAX_V7_BSPLINE_SURF_AXIS_KNOTS
        || num_knots_v > MAX_V7_BSPLINE_SURF_AXIS_KNOTS
        || num_bounds > MAX_V7_BSPLINE_SURF_BOUNDS
    {
        return None;
    }
    let total_poles = num_poles_u.checked_mul(num_poles_v)?;
    if total_poles > MAX_V7_BSPLINE_SURF_TOTAL_POLES {
        return None;
    }
    Some(BSplineSurfaceHeader {
        desc_words,
        u_order,
        v_order,
        u_closed,
        v_closed,
        rational,
        num_poles_u,
        num_poles_v,
        num_knots_u,
        num_knots_v,
        num_bounds,
    })
}

/// Transposes flat ISFF pole storage (`u` varying fastest: `flat[v * num_u + u]`)
/// into CADIR row storage (`rows[u][v]`).
pub(crate) fn reshape_poles_uv<T: Copy>(
    flat: &[T],
    num_u: usize,
    num_v: usize,
) -> Option<Vec<Vec<T>>> {
    let expected = num_u.checked_mul(num_v)?;
    if flat.len() != expected {
        return None;
    }
    let mut rows = Vec::new();
    if rows.try_reserve_exact(num_u).is_err() {
        return None;
    }
    for u in 0..num_u {
        let mut row = Vec::new();
        if row.try_reserve_exact(num_v).is_err() {
            return None;
        }
        for v in 0..num_v {
            let idx = v.checked_mul(num_u)?.checked_add(u)?;
            row.push(*flat.get(idx)?);
        }
        rows.push(row);
    }
    Some(rows)
}

/// Splits raw knot chunks collected from one or two Type 26 child records into
/// `(u_knots, v_knots)`.
pub(crate) fn split_surface_knots(
    chunks: &[Vec<f64>],
    num_knots_u: usize,
    num_knots_v: usize,
) -> (Option<Vec<f64>>, Option<Vec<f64>>) {
    if chunks.is_empty() {
        return (None, None);
    }
    if chunks.len() >= 2 {
        let u = (!chunks[0].is_empty()).then(|| chunks[0].clone());
        let v = (!chunks[1].is_empty()).then(|| chunks[1].clone());
        return (u, v);
    }
    let single = &chunks[0];
    if num_knots_u > 0 && num_knots_v > 0 {
        if let Some(total) = num_knots_u.checked_add(num_knots_v) {
            if single.len() == total {
                return (
                    Some(single[..num_knots_u].to_vec()),
                    Some(single[num_knots_u..].to_vec()),
                );
            }
        }
    }
    if num_knots_u > 0 && num_knots_v == 0 && single.len() == num_knots_u {
        return (Some(single.clone()), None);
    }
    if num_knots_v > 0 && num_knots_u == 0 && single.len() == num_knots_v {
        return (None, Some(single.clone()));
    }
    (None, None)
}

/// Parses an ISFF Type 18 (3D surface) or Type 19 (3D solid) complex header.
pub(crate) fn parse_surface_or_solid_header(elem: &[u8]) -> Option<V7SurfaceHeader> {
    if elem.len() < SURFACE_HEADER_MIN_LEN {
        return None;
    }
    let totlength = View::u16_le_at(elem, GRAPHIC_HEADER_LEN)?;
    let numelems = View::u16_le_at(elem, 0x26)?;
    let subtype = *elem.get(0x28)?;
    let bound_elems = *elem.get(0x29)?;
    if usize::from(numelems) > MAX_V7_SURFACE_CHILDREN {
        return None;
    }
    let sweep_rad = if subtype == 8 && elem.len() >= 0x2E {
        read_me_i32(elem, 0x2A).and_then(|raw| {
            let deg = f64::from(raw) / ANGLE_UNITS_PER_DEG;
            if deg.is_finite()
                && deg.abs() > MIN_SWEEP_DEG
                && deg.abs() <= 360.0 + FULL_SWEEP_DEG_TOL
            {
                Some(deg.to_radians())
            } else {
                None
            }
        })
    } else {
        None
    };
    Some(V7SurfaceHeader {
        totlength,
        numelems,
        subtype,
        bound_elems,
        sweep_rad,
    })
}

/// Parses a variable-count Type 26 knot chunk when its expected count is unknown ahead of time.
pub(crate) fn parse_raw_bspline_knot_chunk(
    elem: &[u8],
    max_knots: usize,
    scale: f64,
) -> Option<Vec<f64>> {
    if elem.len() < GRAPHIC_HEADER_LEN {
        return None;
    }
    let payload_len = elem.len().checked_sub(GRAPHIC_HEADER_LEN)?;
    let count = payload_len / 4;
    if count == 0 || count > max_knots {
        return None;
    }
    let mut knots = Vec::new();
    if knots.try_reserve_exact(count).is_err() {
        return None;
    }
    let mut off = GRAPHIC_HEADER_LEN;
    for _ in 0..count {
        let raw = read_me_i32(elem, off)?;
        let k = f64::from(raw) / scale;
        if !k.is_finite() {
            return None;
        }
        knots.push(k);
        off = off.checked_add(4)?;
    }
    Some(knots)
}

/// Parses a variable-count Type 28 weight chunk from a B-spline surface child element.
pub(crate) fn parse_raw_bspline_weight_chunk(
    elem: &[u8],
    max_weights: usize,
    scale: f64,
) -> Option<Vec<f64>> {
    if elem.len() < GRAPHIC_HEADER_LEN {
        return None;
    }
    let payload_len = elem.len().checked_sub(GRAPHIC_HEADER_LEN)?;
    let count = payload_len / 4;
    if count == 0 || count > max_weights {
        return None;
    }
    let mut weights = Vec::new();
    if weights.try_reserve_exact(count).is_err() {
        return None;
    }
    let mut off = GRAPHIC_HEADER_LEN;
    for _ in 0..count {
        let raw = read_me_u32(elem, off)?;
        let w = f64::from(raw) / scale;
        if !w.is_finite() || w <= 0.0 {
            return None;
        }
        weights.push(w);
        off = off.checked_add(4)?;
    }
    Some(weights)
}
