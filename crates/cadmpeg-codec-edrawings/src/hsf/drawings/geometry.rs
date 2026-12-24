// SPDX-License-Identifier: Apache-2.0
//! 2D curve, clip-region, and matrix decoding for HOOPS drawing segments.
//!
//! Stream lengths are metres; every coordinate leaving this module is in
//! millimetres.

use std::f64::consts::TAU;

use cadmpeg_core::convert::{f32_from_f64, f64_from_index, f64_from_u64};
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::drawings::{
    CurveSource, CurveVisibility, DrawingCurve, DrawingCurveGeometry, SheetSize,
};
use cadmpeg_ir::geometry::nurbs::KnotVector;
use cadmpeg_ir::geometry::pcurve::{PcurveNurbs, PcurveNurbsPoles, WeightedPole2};
use cadmpeg_ir::scalar::{Angle, PositiveLength};
use cadmpeg_ir::units::{FinitePoint2, FiniteVector, UnitVector2};

use super::super::shape::MILLIMETRES_PER_METRE;
use super::super::tree::SegmentTree;
use super::super::walk::{AxisQuantization, PolyPolyline, Record, Walker};

/// Relative tolerance for circumcircle radius agreement across the three points
/// of a circle or circular arc record.
const CONIC_RADIUS_TOLERANCE: f64 = 1.0e-7;
/// Relative tolerance for testing orthogonality of stored ellipse axes.
const ORTHO_TOLERANCE: f64 = 1.0e-6;
/// Tolerance for testing axis alignment of a clip polygon edge (metres).
const RECT_TOLERANCE: f64 = 1.0e-6;
/// Minimum length squared of a non-degenerate segment vector (mm^2).
const MIN_LENGTH_SQ: f64 = 1.0e-24;
/// Minimum positive angle difference (radians) for an arc or ellipse range.
const MIN_SPAN_RAD: f64 = 1.0e-12;
/// Relative tolerance comparing two 2D points for equality.
const POINT_EQ_TOL: f64 = 1.0e-12;
/// Relative tolerance for testing collinearity of three circle/arc points.
const COLLINEAR_TOLERANCE: f64 = 1.0e-12;
/// Minimum bit width allowed for quantized poly-polyline unpacking.
const LOWEST_QUANT_BITS: u8 = 2;
/// Maximum bit width allowed for quantized poly-polyline unpacking.
const HIGHEST_QUANT_BITS: u8 = 31;
/// Operation name for retained drawing curve allocations.
const RETAIN_DRAWING: &str = "edrawings_drawing";
/// Retained bytes charged per 2D curve point (`FiniteVector<2>`).
const CURVE_POINT_BYTES: u64 = 16;
/// Retained bytes charged per drawing curve record.
const CURVE_BYTES: u64 = 64;
/// Retained bytes charged per NURBS knot value (`f64`).
const KNOT_BYTES: u64 = 8;
/// Retained bytes charged per NURBS control point (`WeightedPole2`).
const POLE_BYTES: u64 = 24;
/// Maximum points allowed in one poly-polyline batch.
// resource-cap: MAX_POLY_POLYLINE_POINTS = 2
const MAX_POLY_POLYLINE_POINTS: u64 = 1 << 24;

/// Row-vector 2D affine `[a, b, c, d, tx, ty]` in metres:
/// `x' = x * a + y * c + tx`, `y' = x * b + y * d + ty`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Affine2D {
    pub(super) m: [f64; 6],
}

impl Default for Affine2D {
    fn default() -> Self {
        Self::identity()
    }
}

impl Affine2D {
    pub(super) const fn identity() -> Self {
        Self {
            m: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        }
    }

    /// Extracts the XY row-vector affine from a 12-float HSF modelling matrix.
    pub(super) fn from_hsf(matrix: &[f32; 12]) -> Option<Self> {
        let m = matrix.map(f64::from);
        let out = [m[0], m[1], m[3], m[4], m[9], m[10]];
        out.iter().all(|v| v.is_finite()).then_some(Self { m: out })
    }

    /// Returns `self` followed by `outer` (`p * self * outer`).
    pub(super) fn then(self, outer: Self) -> Self {
        let [a0, b0, c0, d0, tx0, ty0] = self.m;
        let [a1, b1, c1, d1, tx1, ty1] = outer.m;
        Self {
            m: [
                a0 * a1 + b0 * c1,
                a0 * b1 + b0 * d1,
                c0 * a1 + d0 * c1,
                c0 * b1 + d0 * d1,
                tx0 * a1 + ty0 * c1 + tx1,
                tx0 * b1 + ty0 * d1 + ty1,
            ],
        }
    }

    /// Transforms a 2D point in metres to millimetres.
    pub(super) fn point_mm(self, px_in: f64, py_in: f64) -> Option<[f64; 2]> {
        let [xx, xy, yx, yy, tx, ty] = self.m;
        let px = (px_in * xx + py_in * yx + tx) * MILLIMETRES_PER_METRE;
        let py = (px_in * xy + py_in * yy + ty) * MILLIMETRES_PER_METRE;
        (px.is_finite() && py.is_finite()).then_some([px, py])
    }

    /// Transforms a 2D displacement vector in metres to millimetres.
    pub(super) fn vector_mm(self, dx_in: f64, dy_in: f64) -> Option<[f64; 2]> {
        let [xx, xy, yx, yy, _, _] = self.m;
        let vx = (dx_in * xx + dy_in * yx) * MILLIMETRES_PER_METRE;
        let vy = (dx_in * xy + dy_in * yy) * MILLIMETRES_PER_METRE;
        (vx.is_finite() && vy.is_finite()).then_some([vx, vy])
    }

    /// Returns a copy with translation cleared (`tx = 0, ty = 0`).
    pub(super) const fn linear_only(self) -> Self {
        let [a, b, c, d, _, _] = self.m;
        Self {
            m: [a, b, c, d, 0.0, 0.0],
        }
    }

    /// Returns the translation component in millimetres when finite.
    pub(super) fn translation_mm(self) -> Option<[f64; 2]> {
        let px = self.m[4] * MILLIMETRES_PER_METRE;
        let py = self.m[5] * MILLIMETRES_PER_METRE;
        (px.is_finite() && py.is_finite()).then_some([px, py])
    }

    /// Returns `(scale, rotation_rad, position_mm)` if the linear part is a
    /// positive uniform similarity.
    pub(super) fn decompose_view(self) -> Option<(f64, Option<f64>, [f64; 2])> {
        if !self.is_uniform_similarity() {
            return None;
        }
        let [a, b, _, _, _, _] = self.m;
        let scale = f64::hypot(a, b);
        if !scale.is_finite() || scale <= 0.0 {
            return None;
        }
        let pos = self.translation_mm()?;
        let rot = b.atan2(a);
        let rotation = (rot.is_finite() && rot.abs() > MIN_SPAN_RAD).then_some(rot);
        Some((scale, rotation, pos))
    }

    /// Returns true if the linear part is a uniform similarity (equal column
    /// lengths and orthogonal axes, positive determinant).
    pub(super) fn is_uniform_similarity(self) -> bool {
        let [a, b, c, d, _, _] = self.m;
        let sx = f64::hypot(a, b);
        let sy = f64::hypot(c, d);
        if sx <= 0.0 || sy <= 0.0 {
            return false;
        }
        let det = a * d - b * c;
        let dot = (a * c + b * d).abs();
        det > 0.0 && (sx - sy).abs() <= sx * ORTHO_TOLERANCE && dot <= sx * sy * ORTHO_TOLERANCE
    }
}

/// Decoded clip region classification in sheet millimetres.
#[derive(Debug, Clone, Copy)]
pub(super) struct DecodedClip {
    pub(super) center_mm: [f64; 2],
    pub(super) size: SheetSize,
    pub(super) approximated: bool,
}

/// Re-parses a single bulk record span with the stream's walker.
pub(super) fn rewalk<'a>(
    tree: &SegmentTree<'a>,
    span: super::super::tree::Span,
) -> Option<Record<'a>> {
    let slice = tree.stream.get(span.start..span.end).unwrap_or(&[]);
    Walker::new(View::over_retained(slice), tree.grammar)
        .next()
        .ok()
}

/// Reads an array of `f32` XYZ triples from `bytes` as `[f64; 2]` XY pairs in metres.
pub(super) fn read_xy_f32(bytes: &[u8]) -> Option<Vec<[f64; 2]>> {
    if !bytes.len().is_multiple_of(12) {
        return None;
    }
    let mut view = View::over_retained(bytes);
    let mut points = Vec::with_capacity(bytes.len() / 12);
    while let (Some(x), Some(y), Some(z)) = (view.f32_le(), view.f32_le(), view.f32_le()) {
        if !x.is_finite() || !y.is_finite() || !z.is_finite() {
            return None;
        }
        points.push([f64::from(x), f64::from(y)]);
    }
    Some(points)
}

/// Classifies an HSF clip region polygon (`O`) into a rectangular sheet clip
/// or its axis-aligned bounding box (flagged `approximated`).
pub(super) fn decode_clip(
    ctx: &DecodeContext<'_>,
    tree: &SegmentTree<'_>,
    span: super::super::tree::Span,
    transform: Affine2D,
) -> Result<Option<DecodedClip>, CodecError> {
    let Some(Record::ClipRegion { count, points, .. }) = rewalk(tree, span) else {
        return Ok(None);
    };
    if count < 3 {
        return Ok(None);
    }
    let Some(charge) = u64::from(count).checked_mul(CURVE_POINT_BYTES) else {
        return Ok(None);
    };
    ctx.retain_bytes(charge, RETAIN_DRAWING)?;
    let Some(raw) = read_xy_f32(points) else {
        return Ok(None);
    };
    let mut pts = Vec::with_capacity(raw.len());
    for [x, y] in raw {
        let Some(p) = transform.point_mm(x, y) else {
            return Ok(None);
        };
        pts.push(p);
    }
    // Drop repeated closing vertex for classification.
    let open = if pts.len() >= 2 && points_close(pts[0], pts[pts.len() - 1]) {
        &pts[..pts.len() - 1]
    } else {
        &pts[..]
    };
    if open.len() < 3 {
        return Ok(None);
    }
    let (mut min_x, mut max_x) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut min_y, mut max_y) = (f64::INFINITY, f64::NEG_INFINITY);
    for &[x, y] in open {
        min_x = min_x.min(x);
        max_x = max_x.max(x);
        min_y = min_y.min(y);
        max_y = max_y.max(y);
    }
    let (Some(width), Some(height)) = (
        PositiveLength::new(max_x - min_x),
        PositiveLength::new(max_y - min_y),
    ) else {
        return Ok(None);
    };
    let tol = RECT_TOLERANCE * MILLIMETRES_PER_METRE;
    let is_rect = open.len() == 4
        && open.iter().all(|&[x, y]| {
            ((x - min_x).abs() <= tol || (x - max_x).abs() <= tol)
                && ((y - min_y).abs() <= tol || (y - max_y).abs() <= tol)
        });
    Ok(Some(DecodedClip {
        center_mm: [0.5 * (min_x + max_x), 0.5 * (min_y + max_y)],
        size: SheetSize { width, height },
        approximated: !is_rect,
    }))
}

/// Checks if two 2D millimetre points coincide within floating tolerance.
pub(super) fn points_close(a: [f64; 2], b: [f64; 2]) -> bool {
    let scale = a[0]
        .abs()
        .max(a[1].abs())
        .max(b[0].abs())
        .max(b[1].abs())
        .max(1.0);
    f64::hypot(a[0] - b[0], a[1] - b[1]) <= POINT_EQ_TOL * scale
}

/// Builds a [`DrawingCurve`] from geometry and optional style classification.
pub(super) fn make_curve(
    geometry: DrawingCurveGeometry,
    visibility: Option<CurveVisibility>,
    source: Option<CurveSource>,
) -> DrawingCurve {
    DrawingCurve {
        geometry,
        visibility,
        displayed: None,
        source,
    }
}

/// Converts a 2-point line (`l`) record payload.
pub(super) fn decode_line(bytes: &[u8], transform: Affine2D) -> Option<DrawingCurveGeometry> {
    let pts = read_xy_f32(bytes)?;
    if pts.len() != 2 {
        return None;
    }
    let start = transform.point_mm(pts[0][0], pts[0][1])?;
    let end = transform.point_mm(pts[1][0], pts[1][1])?;
    line_geometry(start, end)
}

/// Converts a polyline (`L`) or polygon (`G`) into a `Line` or `Polyline`.
pub(super) fn decode_poly_record(
    ctx: &DecodeContext<'_>,
    tree: &SegmentTree<'_>,
    span: super::super::tree::Span,
    transform: Affine2D,
) -> Result<Option<DrawingCurveGeometry>, CodecError> {
    let Some(record) = rewalk(tree, span) else {
        return Ok(None);
    };
    let (points, closed) = match record {
        Record::Polyline { points, .. } => (points, false),
        Record::Polygon { points, .. } => (points, true),
        _ => return Ok(None),
    };
    if !points.len().is_multiple_of(12) {
        return Ok(None);
    }
    let Ok(count) = u64::try_from(points.len() / 12) else {
        return Ok(None);
    };
    let Some(charge) = count
        .checked_mul(CURVE_POINT_BYTES)
        .and_then(|b| b.checked_add(CURVE_BYTES))
    else {
        return Ok(None);
    };
    ctx.retain_bytes(charge, RETAIN_DRAWING)?;
    let Some(raw) = read_xy_f32(points) else {
        return Ok(None);
    };
    let mut pts = Vec::with_capacity(raw.len() + usize::from(closed));
    for [x, y] in raw {
        let Some(p) = transform.point_mm(x, y) else {
            return Ok(None);
        };
        pts.push(p);
    }
    Ok(polyline_geometry(pts, closed))
}

/// Splits a poly-polyline (`0x10`) batch into exact `Line` and `Polyline` geometries.
/// Returns `Ok(None)` if the batch payload is malformed or unsupported.
pub(super) fn decode_poly_polyline(
    ctx: &DecodeContext<'_>,
    tree: &SegmentTree<'_>,
    span: super::super::tree::Span,
    transform: Affine2D,
) -> Result<Option<Vec<DrawingCurveGeometry>>, CodecError> {
    let Some(Record::PolyPolyline(batch)) = rewalk(tree, span) else {
        return Ok(None);
    };
    decode_poly_polyline_batch(ctx, &batch, transform)
}

/// Unpacks one quantized coordinate sample matching HSF 32-bit LE MSB-first packing.
fn unpack_sample(bytes: &[u8], i: u64, width: u8, bits: u8, bounds: [f32; 2]) -> Option<f32> {
    if !(LOWEST_QUANT_BITS..=HIGHEST_QUANT_BITS).contains(&bits) {
        return None;
    }
    let max = (1_u64 << bits) - 1;
    let code = if width == 3 && bits == 8 {
        u64::from(*bytes.get(usize::try_from(i).ok()?)?)
    } else {
        let pos = i.checked_mul(u64::from(bits))?;
        let at = usize::try_from((pos / 32) * 4).ok()?;
        let offset = u32::try_from(pos % 32).ok()?;
        let word = u64::from(View::u32_le_at(bytes, at)?);
        if offset + u32::from(bits) <= 32 {
            (word >> (32 - offset - u32::from(bits))) & max
        } else {
            let tail = offset + u32::from(bits) - 32;
            let next = u64::from(View::u32_le_at(bytes, at + 4)?);
            ((word << tail) | (next >> (32 - tail))) & max
        }
    };
    let [lo, hi] = bounds;
    let value = if code == 0 {
        lo
    } else if code == max {
        hi
    } else {
        let frac = f64_from_u64(code)? / f64_from_u64(max)?;
        f32_from_f64(f64::from(lo) + (f64::from(hi) - f64::from(lo)) * frac)?
    };
    value.is_finite().then_some(value)
}

fn read_f32_vec(bytes: &[u8]) -> Option<Vec<f32>> {
    if !bytes.len().is_multiple_of(4) {
        return None;
    }
    let mut view = View::over_retained(bytes);
    let mut out = Vec::with_capacity(bytes.len() / 4);
    while let Some(v) = view.f32_le() {
        if !v.is_finite() {
            return None;
        }
        out.push(v);
    }
    Some(out)
}

fn decode_quantized_values(
    bytes: &[u8],
    count: u64,
    dims: u8,
    quant: &AxisQuantization<'_>,
) -> Option<Vec<f32>> {
    let corners = read_f32_vec(quant.bounds)?;
    let n = usize::from(dims);
    if corners.len() != n * 2 {
        return None;
    }
    let total = count.checked_mul(u64::from(dims))?;
    let mut values = Vec::with_capacity(usize::try_from(total).ok()?);
    for i in 0..total {
        let axis = usize::try_from(i % u64::from(dims)).ok()?;
        let lo = *corners.get(axis)?;
        let hi = *corners.get(axis + n)?;
        values.push(unpack_sample(bytes, i, dims, quant.bits, [lo, hi])?);
    }
    Some(values)
}

pub(super) fn decode_poly_polyline_batch(
    ctx: &DecodeContext<'_>,
    batch: &PolyPolyline<'_>,
    transform: Affine2D,
) -> Result<Option<Vec<DrawingCurveGeometry>>, CodecError> {
    let total_points = u64::from(batch.point_count);
    let prim_count = u64::from(batch.primitive_count);
    if total_points > MAX_POLY_POLYLINE_POINTS {
        return Ok(None);
    }
    let Some(charge) = total_points
        .checked_mul(CURVE_POINT_BYTES)
        .and_then(|pts| prim_count.checked_mul(CURVE_BYTES)?.checked_add(pts))
    else {
        return Ok(None);
    };
    ctx.retain_bytes(charge, RETAIN_DRAWING)?;

    let mut len_view = View::over_retained(batch.lengths);
    let Ok(prim_cap) = usize::try_from(batch.primitive_count) else {
        return Ok(None);
    };
    let mut lengths = Vec::with_capacity(prim_cap);
    let mut sum_lengths = 0_u64;
    for _ in 0..batch.primitive_count {
        let Some(len_u32) = len_view.u32_le() else {
            return Ok(None);
        };
        let Some(next_sum) = sum_lengths.checked_add(u64::from(len_u32)) else {
            return Ok(None);
        };
        if next_sum > total_points {
            return Ok(None);
        }
        sum_lengths = next_sum;
        let Ok(len) = usize::try_from(len_u32) else {
            return Ok(None);
        };
        lengths.push(len);
    }
    if sum_lengths != total_points {
        return Ok(None);
    }
    let values = match &batch.point_quantization {
        Some(q) => decode_quantized_values(batch.points, total_points, batch.dimensions, q),
        None => read_f32_vec(batch.points),
    };
    let Some(values) = values else {
        return Ok(None);
    };
    let axes: [u16; 3] = std::array::from_fn(|a| (batch.flags >> (8 + 2 * a)) & 3);
    let leftover_count: u64 = axes
        .iter()
        .map(|&mode| match mode {
            2 => 1_u64,
            3 => prim_count,
            _ => 0,
        })
        .sum();
    let leftovers = match &batch.leftover_quantization {
        Some(q) => decode_quantized_values(batch.leftovers, leftover_count, 1, q),
        None => read_f32_vec(batch.leftovers),
    };
    let Some(leftovers) = leftovers else {
        return Ok(None);
    };
    let mut offset = 0_usize;
    let mut axis_slices: [&[f32]; 3] = [&[], &[], &[]];
    for (axis_idx, &mode) in axes.iter().enumerate() {
        let count = match mode {
            2 => 1_usize,
            3 => prim_cap,
            _ => 0,
        };
        let Some(end) = offset.checked_add(count) else {
            return Ok(None);
        };
        let Some(slice) = leftovers.get(offset..end) else {
            return Ok(None);
        };
        axis_slices[axis_idx] = slice;
        offset = end;
    }
    let mut val_iter = values.into_iter();
    let mut geometries = Vec::with_capacity(lengths.len());
    for (part, length) in lengths.into_iter().enumerate() {
        let mut pts = Vec::with_capacity(length);
        for _ in 0..length {
            let x = match axes[0] {
                0 => match val_iter.next() {
                    Some(v) => f64::from(v),
                    None => return Ok(None),
                },
                1 => 0.0,
                2 => match axis_slices[0].first() {
                    Some(&v) => f64::from(v),
                    None => return Ok(None),
                },
                _ => match axis_slices[0].get(part) {
                    Some(&v) => f64::from(v),
                    None => return Ok(None),
                },
            };
            let y = match axes[1] {
                0 => match val_iter.next() {
                    Some(v) => f64::from(v),
                    None => return Ok(None),
                },
                1 => 0.0,
                2 => match axis_slices[1].first() {
                    Some(&v) => f64::from(v),
                    None => return Ok(None),
                },
                _ => match axis_slices[1].get(part) {
                    Some(&v) => f64::from(v),
                    None => return Ok(None),
                },
            };
            if axes[2] == 0 && val_iter.next().is_none() {
                return Ok(None);
            }
            let Some(pt) = transform.point_mm(x, y) else {
                return Ok(None);
            };
            pts.push(pt);
        }
        if let Some(geom) = polyline_geometry(pts, false) {
            geometries.push(geom);
        }
    }
    Ok(Some(geometries))
}

/// Decodes a `Circle` (`C`) or `CircularArc` (`c`) record via exact 2D `f64`
/// circumcircle computation through the three stored boundary points.
pub(super) fn decode_circle_or_arc(
    points: &[u8],
    is_arc: bool,
    transform: Affine2D,
) -> Option<DrawingCurveGeometry> {
    let raw = read_xy_f32(points)?;
    if raw.len() != 3 {
        return None;
    }
    let p0 = transform.point_mm(raw[0][0], raw[0][1])?;
    let p1 = transform.point_mm(raw[1][0], raw[1][1])?;
    let p2 = transform.point_mm(raw[2][0], raw[2][1])?;
    let (center, radius) = circumcircle_2d(p0, p1, p2)?;
    let center_v = FiniteVector::new(center)?;
    let rad = PositiveLength::new(radius)?;
    if !is_arc {
        return Some(DrawingCurveGeometry::Circle {
            center: center_v,
            radius: rad,
        });
    }
    let geom = DrawingCurveGeometry::Arc {
        center: center_v,
        radius: rad,
        start: FiniteVector::new(p0)?,
        middle: FiniteVector::new(p1)?,
        end: FiniteVector::new(p2)?,
    };
    geom.is_valid().then_some(geom)
}

/// Computes the exact 2D circumcircle of three non-collinear points.
fn circumcircle_2d(p0: [f64; 2], p1: [f64; 2], p2: [f64; 2]) -> Option<([f64; 2], f64)> {
    let ax = p1[0] - p0[0];
    let ay = p1[1] - p0[1];
    let bx = p2[0] - p0[0];
    let by = p2[1] - p0[1];
    let d = 2.0 * (ax * by - ay * bx);
    let scale = f64::hypot(ax, ay) * f64::hypot(bx, by);
    if !d.is_finite() || scale <= 0.0 || d.abs() <= scale * COLLINEAR_TOLERANCE {
        return None;
    }
    let a2 = ax * ax + ay * ay;
    let b2 = bx * bx + by * by;
    let cx = p0[0] + (by * a2 - ay * b2) / d;
    let cy = p0[1] + (ax * b2 - bx * a2) / d;
    let r0 = f64::hypot(p0[0] - cx, p0[1] - cy);
    let r1 = f64::hypot(p1[0] - cx, p1[1] - cy);
    let r2 = f64::hypot(p2[0] - cx, p2[1] - cy);
    let radius = (r0 + r1 + r2) / 3.0;
    if !radius.is_finite() || radius <= 0.0 {
        return None;
    }
    let max_err = (r0 - radius)
        .abs()
        .max((r1 - radius).abs())
        .max((r2 - radius).abs());
    (max_err <= radius * CONIC_RADIUS_TOLERANCE).then_some(([cx, cy], radius))
}

/// Decodes an `Ellipse` (`E`) or `EllipticalArc` (`e`) record using orthogonal
/// axes stored as `[center, axis1_point, axis2_point]` and optional `[0..1]`
/// parametric limits.
pub(super) fn decode_ellipse(
    points: &[u8],
    limits: Option<&[u8]>,
    transform: Affine2D,
) -> Option<DrawingCurveGeometry> {
    let raw = read_xy_f32(points)?;
    if raw.len() != 3 {
        return None;
    }
    let c = transform.point_mm(raw[0][0], raw[0][1])?;
    let v1 = transform.vector_mm(raw[1][0] - raw[0][0], raw[1][1] - raw[0][1])?;
    let v2 = transform.vector_mm(raw[2][0] - raw[0][0], raw[2][1] - raw[0][1])?;
    let l1 = f64::hypot(v1[0], v1[1]);
    let l2 = f64::hypot(v2[0], v2[1]);
    if l1 <= 0.0 || l2 <= 0.0 {
        return None;
    }
    let dot = (v1[0] * v2[0] + v1[1] * v2[1]).abs();
    if dot > l1 * l2 * ORTHO_TOLERANCE {
        return None;
    }
    let raw_range = match limits {
        Some(bytes) => {
            let mut view = View::over_retained(bytes);
            let s = f64::from(view.f32_le()?);
            let e = f64::from(view.f32_le()?);
            if !s.is_finite() || !e.is_finite() || (e - s).abs() * TAU <= MIN_SPAN_RAD {
                return None;
            }
            Some([s * TAU, e * TAU])
        }
        None => None,
    };
    let (major_vec, major_len, minor_len, mapped_range) = if l1 >= l2 {
        let cross = v1[0] * v2[1] - v1[1] * v2[0];
        let range = raw_range.map(|[u0, u1]| if cross >= 0.0 { [u0, u1] } else { [-u0, -u1] });
        ([v1[0] / l1, v1[1] / l1], l1, l2, range)
    } else {
        let cross = v2[0] * v1[1] - v2[1] * v1[0];
        let half_pi = std::f64::consts::FRAC_PI_2;
        let range = raw_range.map(|[u0, u1]| {
            if cross >= 0.0 {
                [half_pi - u0, half_pi - u1]
            } else {
                [u0 - half_pi, u1 - half_pi]
            }
        });
        ([v2[0] / l2, v2[1] / l2], l2, l1, range)
    };
    let geom = DrawingCurveGeometry::conic_piece(
        FiniteVector::new(c)?,
        UnitVector2::new(major_vec)?,
        [
            PositiveLength::new(major_len)?,
            PositiveLength::new(minor_len)?,
        ],
        mapped_range,
    )?;
    geom.is_valid().then_some(geom)
}

/// Decodes a `NurbsCurve` (`N`) record into a 2D [`DrawingCurveGeometry::Nurbs`].
pub(super) fn decode_nurbs_curve(
    ctx: &DecodeContext<'_>,
    tree: &SegmentTree<'_>,
    span: super::super::tree::Span,
    transform: Affine2D,
) -> Result<Option<DrawingCurveGeometry>, CodecError> {
    let Some(Record::NurbsCurve {
        options,
        degree,
        count,
        control_points,
        rest,
    }) = rewalk(tree, span)
    else {
        return Ok(None);
    };
    let deg = u32::from(degree);
    let Ok(deg_usize) = usize::try_from(deg) else {
        return Ok(None);
    };
    let Ok(n) = usize::try_from(count) else {
        return Ok(None);
    };
    if deg == 0 || n <= deg_usize {
        return Ok(None);
    }
    let Some(knot_count) = n.checked_add(deg_usize).and_then(|v| v.checked_add(1)) else {
        return Ok(None);
    };
    let Some(charge) = u64::try_from(n)
        .ok()
        .and_then(|c| c.checked_mul(POLE_BYTES))
        .and_then(|p| {
            u64::try_from(knot_count)
                .ok()?
                .checked_mul(KNOT_BYTES)?
                .checked_add(p)?
                .checked_add(CURVE_BYTES)
        })
    else {
        return Ok(None);
    };
    ctx.retain_bytes(charge, RETAIN_DRAWING)?;
    let Some(raw_pts) = read_xy_f32(control_points) else {
        return Ok(None);
    };
    if raw_pts.len() != n {
        return Ok(None);
    }
    let mut rest_view = View::over_retained(rest);
    let weights = if options & 1 != 0 {
        let mut ws = Vec::with_capacity(n);
        for _ in 0..n {
            let Some(raw_w) = rest_view.f32_le() else {
                return Ok(None);
            };
            let w = f64::from(raw_w);
            if !w.is_finite() || w <= 0.0 {
                return Ok(None);
            }
            ws.push(w);
        }
        Some(ws)
    } else {
        None
    };
    let knot_values = if options & 2 != 0 {
        let mut ks = Vec::with_capacity(knot_count);
        for _ in 0..knot_count {
            let Some(k) = rest_view.f32_le() else {
                return Ok(None);
            };
            ks.push(f64::from(k));
        }
        ks
    } else {
        let mut ks = Vec::with_capacity(knot_count);
        let order = deg_usize + 1;
        let interior = n - order + 1;
        ks.extend(std::iter::repeat_n(0.0, order));
        let Some(denom) = f64_from_index(interior) else {
            return Ok(None);
        };
        for i in 1..interior {
            let Some(num) = f64_from_index(i) else {
                return Ok(None);
            };
            ks.push(num / denom);
        }
        ks.extend(std::iter::repeat_n(1.0, order));
        ks
    };
    if options & 0x0c != 0 {
        return Ok(None);
    }
    let Ok(knots) = KnotVector::new(knot_values) else {
        return Ok(None);
    };
    let mut pts_mm = Vec::with_capacity(n);
    for [x, y] in raw_pts {
        let Some([px, py]) = transform.point_mm(x, y) else {
            return Ok(None);
        };
        let Some(pt) = FinitePoint2::new(cadmpeg_ir::math::Point2 { u: px, v: py }) else {
            return Ok(None);
        };
        pts_mm.push(pt);
    }
    let nurbs = match weights {
        Some(ws) => {
            let Some(poles) = pts_mm
                .into_iter()
                .zip(ws)
                .map(|(point, weight)| {
                    Some(WeightedPole2 {
                        point,
                        weight: cadmpeg_ir::scalar::PositiveReal::new(weight)?.into(),
                    })
                })
                .collect::<Option<Vec<_>>>()
            else {
                return Ok(None);
            };
            let Ok(nurbs) = PcurveNurbs::new(
                deg,
                knots,
                PcurveNurbsPoles::Rational { points: poles },
                false,
            ) else {
                return Ok(None);
            };
            nurbs
        }
        None => {
            let Ok(nurbs) = PcurveNurbs::new(
                deg,
                knots,
                PcurveNurbsPoles::Polynomial { points: pts_mm },
                false,
            ) else {
                return Ok(None);
            };
            nurbs
        }
    };
    let geom = DrawingCurveGeometry::Nurbs { nurbs };
    Ok(geom.is_valid().then_some(geom))
}

/// Converts a sequence of 2D millimetre points into `Line` (2 distinct points)
/// or `Polyline` (3+ points), optionally closing the loop for polygons.
fn polyline_geometry(mut pts: Vec<[f64; 2]>, closed: bool) -> Option<DrawingCurveGeometry> {
    if pts.len() < 2 {
        return None;
    }
    if closed && !points_close(pts[0], pts[pts.len() - 1]) {
        pts.push(pts[0]);
    }
    if pts.len() == 2 {
        return line_geometry(pts[0], pts[1]);
    }
    let vectors: Vec<FiniteVector<2>> = pts
        .into_iter()
        .map(FiniteVector::new)
        .collect::<Option<Vec<_>>>()?;
    let geom = DrawingCurveGeometry::Polyline { points: vectors };
    geom.is_valid().then_some(geom)
}

fn line_geometry(start: [f64; 2], end: [f64; 2]) -> Option<DrawingCurveGeometry> {
    let dx = end[0] - start[0];
    let dy = end[1] - start[1];
    if dx * dx + dy * dy <= MIN_LENGTH_SQ {
        return None;
    }
    Some(DrawingCurveGeometry::Line {
        start: FiniteVector::new(start)?,
        end: FiniteVector::new(end)?,
    })
}

/// Converts an angle in radians to a CADIR [`Angle`] if nonzero.
pub(super) fn nonzero_angle(rad: f64) -> Option<Angle> {
    (rad.is_finite() && rad.abs() > MIN_SPAN_RAD)
        .then(|| Angle::new(rad))
        .flatten()
}
