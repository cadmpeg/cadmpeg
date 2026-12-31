// SPDX-License-Identifier: Apache-2.0
//! W3C SVG `<textPath>` reference resolution and guide-curve extraction for
//! CADIR `TextLayout::Path`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;
use std::f64::consts::TAU;

use cadmpeg_core::decode::WorkBudget;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::numeric::planar::segment::on_circle;
use roxmltree::{Document, Node, NodeId};

use crate::loops::LoweredCurve;
use crate::path::{parse_path_data, PathSegment};
use crate::transform::{
    parse_transform_list, transform_conic, Affine2, TransformedConic, MIN_CURVE_EXTENT,
};
use crate::units::{parse_length, LengthResolveError, LengthUnit};
use crate::xml_scan::{SVG_NS, XLINK_NS};

/// Maximum curve segments inspected while resolving a `<textPath>` guide curve.
// resource-cap: MAX_TEXT_PATH_SEGMENTS = 1
const MAX_TEXT_PATH_SEGMENTS: usize = 64;

/// Resolved `<textPath>` guide geometry ready for CADIR `TextLayout::Path`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LoweredTextPath {
    /// Referenced SVG element `id` (without leading `#`).
    pub(crate) ref_id: String,
    /// Supporting guide curve transformed into CAD XY millimeters (used as a
    /// construction entity when `ref_id` is not already emitted in the sketch).
    pub(crate) curve: LoweredCurve,
    /// Whether text runs opposite to the CADIR curve parameterization
    /// (combines SVG `side="right"` with any orientation flip from transforms).
    pub(crate) reversed: Option<bool>,
    /// Start-offset anchor point along the guide curve in CAD XY millimeters.
    pub(crate) anchor: [f64; 2],
}

/// Optional diagnostics returned while resolving a `<textPath>` element.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TextPathDiagnostics {
    pub(crate) path_malformed: usize,
    pub(crate) transform_malformed: usize,
    pub(crate) attribute_malformed: usize,
    pub(crate) unit_unresolved: usize,
    pub(crate) work_capped: bool,
}

/// Parsed `startOffset` value from `<textPath startOffset="...">`.
#[derive(Debug, Clone, Copy, PartialEq)]
enum StartOffset {
    Fraction(f64),
    UserUnits(f64),
}

/// Resolves a `<textPath>` element's `#id` reference, `startOffset`, and `side`
/// against `doc` and `id_map`.
///
/// Returns `Some(LoweredTextPath)` only when the reference targets a valid SVG
/// `<path>` producing at least one non-degenerate curve segment. Otherwise
/// returns `None` so callers keep emitting `svg/text.not-transferred`.
pub(crate) fn resolve_text_path(
    node: Node<'_, '_>,
    doc: &Document<'_>,
    id_map: &BTreeMap<&str, NodeId>,
    text_matrix: Affine2,
    work: &WorkBudget,
    diags: &mut TextPathDiagnostics,
) -> Option<LoweredTextPath> {
    let href = node
        .attribute("href")
        .or_else(|| node.attribute((XLINK_NS, "href")))
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    let target_id = href.strip_prefix('#')?;
    if target_id.is_empty() {
        return None;
    }

    let &target_node_id = id_map.get(target_id)?;
    let target_node = doc.get_node(target_node_id)?;
    if let Some(ns) = target_node.tag_name().namespace() {
        if !ns.is_empty() && ns != SVG_NS {
            return None;
        }
    }
    if target_node.tag_name().name() != "path" {
        return None;
    }
    let d_attr = target_node.attribute("d")?;

    let side_right = parse_side(node, diags);
    let start_offset = parse_start_offset(node, diags);

    let path_matrix = if let Some(raw_tf) = target_node.attribute("transform") {
        match parse_transform_list(raw_tf) {
            Ok(tf) => text_matrix.concat(tf),
            Err(_) => {
                diags.transform_malformed = diags
                    .transform_malformed
                    .checked_add(1)
                    .unwrap_or(diags.transform_malformed);
                text_matrix
            }
        }
    } else {
        text_matrix
    };

    let parsed = parse_path_data(d_attr, work);
    if parsed.malformed {
        diags.path_malformed = diags
            .path_malformed
            .checked_add(1)
            .unwrap_or(diags.path_malformed);
    }
    if parsed.capped {
        diags.work_capped = true;
    }

    let mut first_curve: Option<(LoweredCurve, bool)> = None;
    let mut inspected = 0usize;
    'outer: for subpath in parsed.subpaths {
        for segment in subpath.segments {
            if inspected >= MAX_TEXT_PATH_SEGMENTS {
                diags.work_capped = true;
                break 'outer;
            }
            inspected = inspected.checked_add(1).unwrap_or(inspected);
            if let Some(lowered) = segment_to_curve(path_matrix, segment) {
                first_curve = Some(lowered);
                break 'outer;
            }
        }
    }

    let (curve, seg_reversed) = first_curve?;
    let frac = match start_offset {
        StartOffset::Fraction(f) => f.clamp(0.0, 1.0),
        StartOffset::UserUnits(offset_user) => {
            let scale = path_matrix
                .apply_vec([1.0, 0.0])
                .map_or(1.0, |v| v[0].portable_hypot(v[1]));
            let offset_mm = offset_user * scale;
            let len_mm = approx_curve_length(&curve);
            if len_mm > MIN_CURVE_EXTENT && len_mm.is_finite() && offset_mm.is_finite() {
                (offset_mm / len_mm).clamp(0.0, 1.0)
            } else {
                0.0
            }
        }
    };
    let effective_t = if seg_reversed { 1.0 - frac } else { frac };
    let anchor = eval_curve_point(&curve, effective_t)?;
    let reversed = if side_right ^ seg_reversed {
        Some(true)
    } else {
        None
    };

    Some(LoweredTextPath {
        ref_id: target_id.to_owned(),
        curve,
        reversed,
        anchor,
    })
}

fn parse_side(node: Node<'_, '_>, diags: &mut TextPathDiagnostics) -> bool {
    let Some(raw) = node.attribute("side").map(str::trim) else {
        return false;
    };
    if raw.eq_ignore_ascii_case("right") {
        true
    } else if raw.eq_ignore_ascii_case("left") {
        false
    } else {
        diags.attribute_malformed = diags
            .attribute_malformed
            .checked_add(1)
            .unwrap_or(diags.attribute_malformed);
        false
    }
}

fn parse_start_offset(node: Node<'_, '_>, diags: &mut TextPathDiagnostics) -> StartOffset {
    let Some(raw) = node.attribute("startOffset").map(str::trim) else {
        return StartOffset::Fraction(0.0);
    };
    let Some(len) = parse_length(raw) else {
        diags.attribute_malformed = diags
            .attribute_malformed
            .checked_add(1)
            .unwrap_or(diags.attribute_malformed);
        return StartOffset::Fraction(0.0);
    };
    if len.unit == LengthUnit::Percent {
        return StartOffset::Fraction(len.value / 100.0);
    }
    match len.to_user_units(None) {
        Ok(val) => StartOffset::UserUnits(val),
        Err(LengthResolveError::UnresolvedUnit) => {
            diags.unit_unresolved = diags
                .unit_unresolved
                .checked_add(1)
                .unwrap_or(diags.unit_unresolved);
            StartOffset::Fraction(0.0)
        }
        Err(LengthResolveError::NonFinite) => {
            diags.attribute_malformed = diags
                .attribute_malformed
                .checked_add(1)
                .unwrap_or(diags.attribute_malformed);
            StartOffset::Fraction(0.0)
        }
    }
}

fn segment_to_curve(matrix: Affine2, segment: PathSegment) -> Option<(LoweredCurve, bool)> {
    match segment {
        PathSegment::Line { start, end } => {
            let s = matrix.apply_point(start)?;
            let e = matrix.apply_point(end)?;
            if (e[0] - s[0]).portable_hypot(e[1] - s[1]) <= MIN_CURVE_EXTENT {
                return None;
            }
            Some((LoweredCurve::Line { start: s, end: e }, false))
        }
        PathSegment::Quadratic { p0, p1, p2 } => {
            let q0 = matrix.apply_point(p0)?;
            let q1 = matrix.apply_point(p1)?;
            let q2 = matrix.apply_point(p2)?;
            let chord = (q1[0] - q0[0]).portable_hypot(q1[1] - q0[1])
                + (q2[0] - q1[0]).portable_hypot(q2[1] - q1[1]);
            if chord <= MIN_CURVE_EXTENT {
                return None;
            }
            Some((
                LoweredCurve::QuadraticBezier {
                    poles: [q0, q1, q2],
                },
                false,
            ))
        }
        PathSegment::Cubic { p0, p1, p2, p3 } => {
            let q0 = matrix.apply_point(p0)?;
            let q1 = matrix.apply_point(p1)?;
            let q2 = matrix.apply_point(p2)?;
            let q3 = matrix.apply_point(p3)?;
            let chord = (q1[0] - q0[0]).portable_hypot(q1[1] - q0[1])
                + (q2[0] - q1[0]).portable_hypot(q2[1] - q1[1])
                + (q3[0] - q2[0]).portable_hypot(q3[1] - q2[1]);
            if chord <= MIN_CURVE_EXTENT {
                return None;
            }
            Some((
                LoweredCurve::CubicBezier {
                    poles: [q0, q1, q2, q3],
                },
                false,
            ))
        }
        PathSegment::EllipticalArc {
            center,
            rx,
            ry,
            x_axis_rotation_rad,
            theta1,
            delta_theta,
        } => match transform_conic(
            matrix,
            center,
            rx,
            ry,
            x_axis_rotation_rad,
            Some((theta1, delta_theta)),
        ) {
            TransformedConic::Circle { center, radius } => {
                Some((LoweredCurve::Circle { center, radius }, false))
            }
            TransformedConic::Arc {
                center,
                radius,
                start,
                end,
                reversed,
            } => Some((
                LoweredCurve::Arc {
                    center,
                    radius,
                    start,
                    end,
                },
                reversed,
            )),
            TransformedConic::Ellipse {
                center,
                major,
                radii,
                range,
                reversed,
            } => Some((
                LoweredCurve::Ellipse {
                    center,
                    major,
                    radii,
                    range,
                },
                reversed,
            )),
            TransformedConic::Line { start, end } => {
                Some((LoweredCurve::Line { start, end }, false))
            }
            TransformedConic::Degenerate => None,
        },
    }
}

fn eval_curve_point(curve: &LoweredCurve, t_raw: f64) -> Option<[f64; 2]> {
    let t = t_raw.clamp(0.0, 1.0);
    let pt = match *curve {
        LoweredCurve::Line { start, end } => [
            start[0] + (end[0] - start[0]) * t,
            start[1] + (end[1] - start[1]) * t,
        ],
        LoweredCurve::Circle { center, radius } => {
            let point = on_circle(Point2::new(center[0], center[1]), radius, t * TAU);
            [point.u, point.v]
        }
        LoweredCurve::Arc {
            center,
            radius,
            start,
            end,
        } => {
            let t0 = f64::rem_euclid(start, TAU);
            let span = f64::rem_euclid(end - start, TAU);
            let span = if span > 0.0 { span } else { TAU };
            let (s, c) = (t0 + t * span).portable_sin_cos();
            [center[0] + radius * c, center[1] + radius * s]
        }
        LoweredCurve::Ellipse {
            center,
            major,
            radii,
            range,
        } => {
            let minor = [-major[1], major[0]];
            let (t0, span) = match range {
                None => (0.0, TAU),
                Some([a, b]) => {
                    let s0 = f64::rem_euclid(a, TAU);
                    let sp = f64::rem_euclid(b - a, TAU);
                    (s0, if sp > 0.0 { sp } else { TAU })
                }
            };
            let (s, c) = (t0 + t * span).portable_sin_cos();
            [
                center[0] + radii[0] * c * major[0] + radii[1] * s * minor[0],
                center[1] + radii[0] * c * major[1] + radii[1] * s * minor[1],
            ]
        }
        LoweredCurve::QuadraticBezier { poles } => {
            let mt = 1.0 - t;
            [
                mt * mt * poles[0][0] + 2.0 * mt * t * poles[1][0] + t * t * poles[2][0],
                mt * mt * poles[0][1] + 2.0 * mt * t * poles[1][1] + t * t * poles[2][1],
            ]
        }
        LoweredCurve::CubicBezier { poles } => {
            let mt = 1.0 - t;
            let mt2 = mt * mt;
            let t2 = t * t;
            [
                mt2 * mt * poles[0][0]
                    + 3.0 * mt2 * t * poles[1][0]
                    + 3.0 * mt * t2 * poles[2][0]
                    + t2 * t * poles[3][0],
                mt2 * mt * poles[0][1]
                    + 3.0 * mt2 * t * poles[1][1]
                    + 3.0 * mt * t2 * poles[2][1]
                    + t2 * t * poles[3][1],
            ]
        }
    };
    (pt[0].is_finite() && pt[1].is_finite()).then_some(pt)
}

fn approx_curve_length(curve: &LoweredCurve) -> f64 {
    match *curve {
        LoweredCurve::Line { start, end } => (end[0] - start[0]).portable_hypot(end[1] - start[1]),
        LoweredCurve::Circle { radius, .. } => TAU * radius,
        LoweredCurve::Arc {
            radius, start, end, ..
        } => {
            let span = f64::rem_euclid(end - start, TAU);
            let span = if span > 0.0 { span } else { TAU };
            radius * span
        }
        LoweredCurve::Ellipse { .. }
        | LoweredCurve::QuadraticBezier { .. }
        | LoweredCurve::CubicBezier { .. } => {
            let steps = 16u32;
            let mut total = 0.0;
            let Some(mut prev) = eval_curve_point(curve, 0.0) else {
                return 0.0;
            };
            for k in 1..=steps {
                let frac = f64::from(k) / f64::from(steps);
                let Some(next) = eval_curve_point(curve, frac) else {
                    break;
                };
                total += (next[0] - prev[0]).portable_hypot(next[1] - prev[1]);
                prev = next;
            }
            total
        }
    }
}
