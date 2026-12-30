// SPDX-License-Identifier: Apache-2.0
//! 2D curve, clip-region, and matrix decoding for HOOPS drawing segments.
//!
//! Stream lengths are metres; every coordinate leaving this module is in
//! millimetres.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::f64::consts::TAU;

use cadmpeg_core::convert::{f32_from_f64, f64_from_index};
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::drawings::{
    CurveSource, CurveVisibility, DrawingCurve, DrawingCurveGeometry, SheetSize,
};
use cadmpeg_ir::geometry::nurbs::KnotVector;
use cadmpeg_ir::geometry::pcurve::{PcurveNurbs, PcurveNurbsPoles, WeightedPole2};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::numeric::planar::circle;
use cadmpeg_ir::scalar::{Angle, PositiveLength};
use cadmpeg_ir::scalar::{FinitePoint2, FiniteVector, UnitVector2};
use cadmpeg_ir::transform::Transform2;

use super::super::mesh_decode::{dequantize_code, read_quantized_code};
use super::super::shape::MILLIMETRES_PER_METRE;
use super::super::tree::SegmentTree;
use super::super::walk::{AxisQuantization, PolyPolyline, Record};

const ORTHO_TOLERANCE: f64 = 1.0e-6;
const RECT_TOLERANCE: f64 = 1.0e-6;
const MIN_LENGTH_SQ: f64 = 1.0e-24;
const MIN_SPAN_RAD: f64 = 1.0e-12;
const POINT_EQ_TOL: f64 = 1.0e-12;
pub(super) const RETAIN_DRAWING: &str = "edrawings_drawing";
const CURVE_POINT_BYTES: u64 = 16;
pub(super) const CURVE_BYTES: u64 = 64;
const KNOT_BYTES: u64 = 8;
const POLE_BYTES: u64 = 24;
// resource-cap: MAX_POLY_POLYLINE_POINTS = 2
const MAX_POLY_POLYLINE_POINTS: u64 = 1 << 24;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Affine2D {
    transform: Transform2,
}

impl Default for Affine2D {
    fn default() -> Self {
        Self::identity()
    }
}

impl Affine2D {
    pub(super) fn identity() -> Self {
        Self {
            transform: Transform2::identity(),
        }
    }

    pub(super) fn from_hsf(matrix: &[f32; 12]) -> Option<Self> {
        let m = matrix.map(f64::from);
        Transform2::affine([[m[0], m[3], m[9]], [m[1], m[4], m[10]]])
            .map(|transform| Self { transform })
    }

    pub(super) fn then(self, outer: Self) -> Option<Self> {
        outer
            .transform
            .compose(self.transform)
            .ok()
            .map(|transform| Self { transform })
    }

    pub(super) fn point_mm(self, px_in: f64, py_in: f64) -> Option<[f64; 2]> {
        let p = self.transform.apply_point(Point2::new(px_in, py_in));
        millimetres([p.u, p.v])
    }

    pub(super) fn vector_mm(self, dx_in: f64, dy_in: f64) -> Option<[f64; 2]> {
        let v = self.transform.apply_vector(Point2::new(dx_in, dy_in));
        millimetres([v.u, v.v])
    }

    pub(super) fn linear_only(self) -> Option<Self> {
        let [[a, c, _], [b, d, _]] = self.transform.affine_rows();
        Transform2::affine([[a, c, 0.0], [b, d, 0.0]]).map(|transform| Self { transform })
    }

    pub(super) fn translation_mm(self) -> Option<[f64; 2]> {
        let [[_, _, tx], [_, _, ty]] = self.transform.affine_rows();
        millimetres([tx, ty])
    }

    pub(super) fn decompose_view(self) -> Option<(f64, Option<f64>, [f64; 2])> {
        let similarity = self.transform.similarity(ORTHO_TOLERANCE)?;
        if similarity.mirrored {
            return None;
        }
        let [[a, _, _], [b, _, _]] = self.transform.affine_rows();
        let pos = self.translation_mm()?;
        let rot = b.atan2(a);
        let rotation = (rot.is_finite() && rot.abs() > MIN_SPAN_RAD).then_some(rot);
        Some((similarity.scale.get(), rotation, pos))
    }

    pub(super) fn is_uniform_similarity(self) -> bool {
        self.transform.similarity(ORTHO_TOLERANCE).is_some()
    }
}

fn millimetres(metres: [f64; 2]) -> Option<[f64; 2]> {
    let scaled = metres.map(|value| value * MILLIMETRES_PER_METRE);
    scaled
        .iter()
        .all(|value| value.is_finite())
        .then_some(scaled)
}

#[derive(Debug, Clone, Copy)]
pub(super) struct DecodedClip {
    pub(super) center_mm: [f64; 2],
    pub(super) size: SheetSize,
    pub(super) approximated: bool,
}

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
    let Some(Record::ClipRegion { count, points, .. }) = tree.parse_record(span) else {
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
    let open = match (pts.first(), pts.last(), pts.len().checked_sub(1)) {
        (Some(&first), Some(&last), Some(end)) if pts.len() >= 2 && points_close(first, last) => {
            pts.get(..end).unwrap_or(&pts)
        }
        _ => &pts[..],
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

pub(super) fn points_close(a: [f64; 2], b: [f64; 2]) -> bool {
    let scale = a[0]
        .abs()
        .max(a[1].abs())
        .max(b[0].abs())
        .max(b[1].abs())
        .max(1.0);
    f64::hypot(a[0] - b[0], a[1] - b[1]) <= POINT_EQ_TOL * scale
}

pub(super) fn make_curve(
    geometry: DrawingCurveGeometry,
    visibility: Option<CurveVisibility>,
    source: Option<CurveSource>,
) -> DrawingCurve {
    DrawingCurve {
        visibility,
        source,
        ..DrawingCurve::new(geometry)
    }
}

pub(super) fn decode_line(bytes: &[u8], transform: Affine2D) -> Option<DrawingCurveGeometry> {
    let pts = read_xy_f32(bytes)?;
    if pts.len() != 2 {
        return None;
    }
    let start = transform.point_mm(pts[0][0], pts[0][1])?;
    let end = transform.point_mm(pts[1][0], pts[1][1])?;
    line_geometry(start, end)
}

pub(super) fn decode_poly_record(
    ctx: &DecodeContext<'_>,
    tree: &SegmentTree<'_>,
    span: super::super::tree::Span,
    transform: Affine2D,
) -> Result<Option<DrawingCurveGeometry>, CodecError> {
    let Some(record) = tree.parse_record(span) else {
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
    let Some(cap) = raw.len().checked_add(usize::from(closed)) else {
        return Ok(None);
    };
    let mut pts = Vec::with_capacity(cap);
    for [x, y] in raw {
        let Some(p) = transform.point_mm(x, y) else {
            return Ok(None);
        };
        pts.push(p);
    }
    Ok(polyline_geometry(pts, closed))
}

/// Splits a poly-polyline (`0x10`) batch into exact `Line` and `Polyline`
/// geometries, and counts the parts that hold no line.
/// Returns `Ok(None)` if the batch payload is malformed or unsupported.
pub(super) fn decode_poly_polyline(
    ctx: &DecodeContext<'_>,
    tree: &SegmentTree<'_>,
    span: super::super::tree::Span,
    transform: Affine2D,
) -> Result<Option<(Vec<DrawingCurveGeometry>, usize)>, CodecError> {
    let Some(Record::PolyPolyline(batch)) = tree.parse_record(span) else {
        return Ok(None);
    };
    decode_poly_polyline_batch(ctx, &batch, transform)
}

fn unpack_sample(bytes: &[u8], i: u64, width: u8, bits: u8, bounds: [f32; 2]) -> Option<f32> {
    let code = read_quantized_code(bytes, i, bits, width)?;
    let [lo, hi] = bounds;
    let value = f32_from_f64(dequantize_code(code, bits, f64::from(lo), f64::from(hi))?)?;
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
    let expected_corners = n.checked_mul(2)?;
    if corners.len() != expected_corners {
        return None;
    }
    let dims_u64 = u64::from(dims);
    let total = count.checked_mul(dims_u64)?;
    let mut values = Vec::with_capacity(usize::try_from(total).ok()?);
    for i in 0..total {
        let axis = usize::try_from(i.checked_rem(dims_u64)?).ok()?;
        let lo = *corners.get(axis)?;
        let hi = *corners.get(axis.checked_add(n)?)?;
        values.push(unpack_sample(bytes, i, dims, quant.bits, [lo, hi])?);
    }
    Some(values)
}

pub(in crate::hsf) type PolyPolylinePoints3d = (Vec<Vec<[f64; 3]>>, usize);

pub(in crate::hsf) fn decode_poly_polyline_points_3d(
    ctx: &DecodeContext<'_>,
    batch: &PolyPolyline<'_>,
) -> Result<Option<PolyPolylinePoints3d>, CodecError> {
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
    let axes: [u16; 3] = [
        (batch.flags >> 8) & 3,
        (batch.flags >> 10) & 3,
        (batch.flags >> 12) & 3,
    ];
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
    let parts = lengths.len();
    let mut polylines = Vec::with_capacity(parts);
    for (part, length) in lengths.into_iter().enumerate() {
        let mut pts = Vec::with_capacity(length);
        for _ in 0..length {
            let mut coord = [0.0_f64; 3];
            for (axis_idx, slot) in coord.iter_mut().enumerate() {
                *slot = match axes[axis_idx] {
                    0 => match val_iter.next() {
                        Some(v) => f64::from(v),
                        None => return Ok(None),
                    },
                    1 => 0.0,
                    2 => match axis_slices[axis_idx].first() {
                        Some(&v) => f64::from(v),
                        None => return Ok(None),
                    },
                    _ => match axis_slices[axis_idx].get(part) {
                        Some(&v) => f64::from(v),
                        None => return Ok(None),
                    },
                };
            }
            pts.push(coord);
        }
        polylines.push(pts);
    }
    Ok(Some((polylines, parts)))
}

pub(super) fn decode_poly_polyline_batch(
    ctx: &DecodeContext<'_>,
    batch: &PolyPolyline<'_>,
    transform: Affine2D,
) -> Result<Option<(Vec<DrawingCurveGeometry>, usize)>, CodecError> {
    let Some((polylines, parts)) = decode_poly_polyline_points_3d(ctx, batch)? else {
        return Ok(None);
    };
    let mut geometries = Vec::with_capacity(parts);
    for raw_pts in polylines {
        let mut pts = Vec::with_capacity(raw_pts.len());
        for [x, y, _] in raw_pts {
            let Some(pt) = transform.point_mm(x, y) else {
                return Ok(None);
            };
            pts.push(pt);
        }
        if let Some(geom) = polyline_geometry(pts, false) {
            geometries.push(geom);
        }
    }
    let Some(dropped) = parts.checked_sub(geometries.len()) else {
        return Ok(None);
    };
    Ok(Some((geometries, dropped)))
}

/// Decodes a `Circle` (`C`) or `CircularArc` (`c`) record as the circle through
/// the three stored boundary points.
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
    let [a, b, c] = [p0, p1, p2].map(Point2::from);
    let (center, radius) = circle::through(a, b, c)?;
    let center_v = FiniteVector::new(<[f64; 2]>::from(center.get()))?;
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
    }) = tree.parse_record(span)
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
        let Some(order) = deg_usize.checked_add(1) else {
            return Ok(None);
        };
        let Some(interior) = n.checked_sub(order).and_then(|v| v.checked_add(1)) else {
            return Ok(None);
        };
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
        let Some(pt) = FinitePoint2::new(Point2 { u: px, v: py }) else {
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

fn polyline_geometry(mut pts: Vec<[f64; 2]>, closed: bool) -> Option<DrawingCurveGeometry> {
    if pts.len() < 2 {
        return None;
    }
    if closed {
        if let (Some(&first), Some(&last)) = (pts.first(), pts.last()) {
            if !points_close(first, last) {
                pts.push(first);
            }
        }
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

pub(super) fn nonzero_angle(rad: f64) -> Option<Angle> {
    (rad.is_finite() && rad.abs() > MIN_SPAN_RAD)
        .then(|| Angle::new(rad))
        .flatten()
}
