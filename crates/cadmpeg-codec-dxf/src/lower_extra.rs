// SPDX-License-Identifier: Apache-2.0
//! Pure geometry and annotation helpers for lowering DXF `DIMENSION`,
//! `LEADER`, `HATCH`, `RAY`, and `XLINE` entities.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::f64::consts::TAU;

use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::pmi::{PmiDimensionKind, PmiQuantity};
use cadmpeg_ir::scalar::FiniteVector;

use crate::space;

/// Minimum vector magnitude accepted when computing dimension angles.
const MIN_VECTOR_NORM: f64 = 1.0e-12;
/// Angular inclusion tolerance for choosing minor vs reflex 3-point angle sweep.
const ANGLE_SWEEP_TOL: f64 = 1.0e-9;
/// Minimum 2D cross-product denominator accepted for line intersection.
const MIN_CROSS_DENOM: f64 = 1.0e-12;

/// Parsed geometry inputs for computing a DXF `DIMENSION` measurement.
pub(crate) struct DimMeasureInput {
    pub(crate) dim_type: i64,
    pub(crate) def_pt: [f64; 3],
    pub(crate) pt13: [f64; 3],
    pub(crate) pt14: [f64; 3],
    pub(crate) pt15: [f64; 3],
    pub(crate) pt16: [f64; 3],
    pub(crate) rotation_deg: f64,
    pub(crate) extrusion: [f64; 3],
}

/// Maps DXF `DIMENSION` group code `70` low 3 bits to neutral kind, quantity, and label.
pub(crate) const fn dimension_kind_and_quantity(
    dim_type: i64,
) -> (PmiDimensionKind, PmiQuantity, &'static str) {
    match dim_type & 0x07 {
        0 => (PmiDimensionKind::Linear, PmiQuantity::Length, "LINEAR"),
        1 => (PmiDimensionKind::Linear, PmiQuantity::Length, "ALIGNED"),
        2 => (PmiDimensionKind::Angular, PmiQuantity::Angle, "ANG2LN"),
        3 => (PmiDimensionKind::Diameter, PmiQuantity::Length, "DIAMETER"),
        4 => (PmiDimensionKind::Radius, PmiQuantity::Length, "RADIUS"),
        5 => (PmiDimensionKind::Angular, PmiQuantity::Angle, "ANG3PT"),
        6 => (PmiDimensionKind::Ordinate, PmiQuantity::Length, "ORDINATE"),
        _ => (PmiDimensionKind::Linear, PmiQuantity::Length, "LINEAR"),
    }
}

/// Computes nominal measurement from DXF `DIMENSION` definition points in its OCS plane.
/// Returns length in drawing units, or angle in radians for angular dimensions.
pub(crate) fn compute_dimension_measurement(input: &DimMeasureInput) -> Option<f64> {
    let (ax, ay, _az) = space::arbitrary_axis_frame(input.extrusion)?;
    let p2 = |pt: [f64; 3]| -> [f64; 2] {
        [
            pt[0] * ax[0] + pt[1] * ax[1] + pt[2] * ax[2],
            pt[0] * ay[0] + pt[1] * ay[1] + pt[2] * ay[2],
        ]
    };
    let val = match input.dim_type & 0x07 {
        0 => {
            // Rotated / horizontal / vertical linear dimension.
            let a = p2(input.pt13);
            let b = p2(input.pt14);
            let rot = input.rotation_deg.to_radians();
            let (s, c) = rot.portable_sin_cos();
            ((b[0] - a[0]) * c + (b[1] - a[1]) * s).abs()
        }
        1 => {
            // Aligned linear dimension.
            let a = p2(input.pt13);
            let b = p2(input.pt14);
            (b[0] - a[0]).portable_hypot(b[1] - a[1])
        }
        2 => {
            // Angular 2-line dimension: lines (pt13->pt14) and (pt15->def_pt), arc pt16.
            let a1 = p2(input.pt13);
            let a2 = p2(input.pt14);
            let b1 = p2(input.pt15);
            let b2 = p2(input.def_pt);
            let d1 = [a2[0] - a1[0], a2[1] - a1[1]];
            let d2 = [b2[0] - b1[0], b2[1] - b1[1]];
            let center = line_intersect_2d(a1, d1, b1, d2)?;
            let arc = p2(input.pt16);
            let ref_v = [arc[0] - center[0], arc[1] - center[1]];
            let s1 = if d1[0] * ref_v[0] + d1[1] * ref_v[1] >= 0.0 {
                d1
            } else {
                [-d1[0], -d1[1]]
            };
            let s2 = if d2[0] * ref_v[0] + d2[1] * ref_v[1] >= 0.0 {
                d2
            } else {
                [-d2[0], -d2[1]]
            };
            angle_between_2d(s1, s2)?
        }
        3 | 4 => {
            // Diameter (3) or radius (4): chord endpoints def_pt and pt15.
            let d = p2(input.def_pt);
            let f = p2(input.pt15);
            (f[0] - d[0]).portable_hypot(f[1] - d[1])
        }
        5 => {
            // Angular 3-point dimension: vertex pt15, rays pt13 & pt14, arc point def_pt.
            let c = p2(input.pt15);
            let a = p2(input.pt13);
            let b = p2(input.pt14);
            let d = p2(input.def_pt);
            let v1 = [a[0] - c[0], a[1] - c[1]];
            let v2 = [b[0] - c[0], b[1] - c[1]];
            let vd = [d[0] - c[0], d[1] - c[1]];
            let n1 = v1[0].portable_hypot(v1[1]);
            let n2 = v2[0].portable_hypot(v2[1]);
            let nd = vd[0].portable_hypot(vd[1]);
            if n1 < MIN_VECTOR_NORM || n2 < MIN_VECTOR_NORM || !n1.is_finite() || !n2.is_finite() {
                return None;
            }
            if nd >= MIN_VECTOR_NORM && nd.is_finite() {
                let t1 = v1[1].portable_atan2(v1[0]);
                let t2 = v2[1].portable_atan2(v2[0]);
                let td = vd[1].portable_atan2(vd[0]);
                let span = (t2 - t1).rem_euclid(TAU);
                let dp = (td - t1).rem_euclid(TAU);
                if dp <= span + ANGLE_SWEEP_TOL {
                    span
                } else {
                    TAU - span
                }
            } else {
                angle_between_2d(v1, v2)?
            }
        }
        6 => {
            // Ordinate dimension: bit 6 (0x40) marks X-type, else Y-type.
            let origin = p2(input.pt13);
            let leader = p2(input.pt14);
            if (input.dim_type & 0x40) != 0 {
                (leader[0] - origin[0]).abs()
            } else {
                (leader[1] - origin[1]).abs()
            }
        }
        _ => return None,
    };
    val.is_finite().then_some(val)
}

/// Projects a 3D WCS point into the 2D OCS frame anchored at `origin` with normal `extrusion`.
pub(crate) fn project_wcs_to_frame(
    pt: [f64; 3],
    origin: [f64; 3],
    extrusion: [f64; 3],
    mm_per_unit: f64,
) -> Option<FiniteVector<2>> {
    let (ax, ay, _az) = space::arbitrary_axis_frame(extrusion)?;
    let d = [
        (pt[0] - origin[0]) * mm_per_unit,
        (pt[1] - origin[1]) * mm_per_unit,
        (pt[2] - origin[2]) * mm_per_unit,
    ];
    let u = d[0] * ax[0] + d[1] * ax[1] + d[2] * ax[2];
    let v = d[0] * ay[0] + d[1] * ay[1] + d[2] * ay[2];
    FiniteVector::new([u, v])
}

/// Splits a dimension text template at `"<>"` into optional `(prefix, suffix)`.
pub(crate) fn split_dim_affixes(template: &str) -> (Option<String>, Option<String>) {
    let Some((pre, post)) = template.split_once("<>") else {
        return (None, None);
    };
    let prefix = (!pre.is_empty()).then(|| pre.to_owned());
    let suffix = (!post.is_empty()).then(|| post.to_owned());
    (prefix, suffix)
}

fn angle_between_2d(v1: [f64; 2], v2: [f64; 2]) -> Option<f64> {
    let n1 = v1[0].portable_hypot(v1[1]);
    let n2 = v2[0].portable_hypot(v2[1]);
    if n1 < MIN_VECTOR_NORM || n2 < MIN_VECTOR_NORM || !n1.is_finite() || !n2.is_finite() {
        return None;
    }
    let dot = ((v1[0] * v2[0] + v1[1] * v2[1]) / (n1 * n2)).clamp(-1.0, 1.0);
    Some(dot.acos())
}

fn line_intersect_2d(p1: [f64; 2], d1: [f64; 2], p2: [f64; 2], d2: [f64; 2]) -> Option<[f64; 2]> {
    let denom = d1[0] * d2[1] - d1[1] * d2[0];
    if denom.abs() < MIN_CROSS_DENOM || !denom.is_finite() {
        return None;
    }
    let dx = p2[0] - p1[0];
    let dy = p2[1] - p1[1];
    let t = (dx * d2[1] - dy * d2[0]) / denom;
    Some([p1[0] + t * d1[0], p1[1] + t * d1[1]])
}
