// SPDX-License-Identifier: Apache-2.0
//! Reusable exact 2D shape curve reader for `Vectorworks` record trees.
//!
//! Reads line (`2`), rectangle (`3`), oval (`4`), polygon (`5`), arc (`6`),
//! rounded rectangle (`13`), 2D locus (`17`), and polyline (`21`, including
//! corner, quadratic Bezier, quadratic B-spline control-point, arc-fillet, and
//! point-on-arc vertices, hidden sides, and child polyline holes) into exact
//! geometric primitives with zero IR side effects.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{View, WorkBudget};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::drawings::DrawingCurveGeometry;
use cadmpeg_ir::geometry::analytic::{CircleCurve, EllipseCurve, LineCurve};
use cadmpeg_ir::geometry::nurbs::{KnotVector, NurbsCurve, NurbsPoles3};
use cadmpeg_ir::geometry::pcurve::{PcurveNurbs, PcurveNurbsPoles};
use cadmpeg_ir::geometry::InlineCurve;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::numeric::planar::segment::on_circle;
use cadmpeg_ir::scalar::IncreasingParameterInterval;
use cadmpeg_ir::scalar::{Angle, PositiveLength};
use cadmpeg_ir::scalar::{
    FinitePoint2, FinitePoint3, FiniteVector, OrthonormalFrame3, UnitVector2,
};

use crate::records::{kind, Record, RecordTree};

/// Maximum nesting depth when recursively reading child polyline holes.
// resource-cap: MAX_HOLE_DEPTH = 1
const MAX_HOLE_DEPTH: usize = 4;
/// Relative tolerance for treating an ellipse as an exact circle.
const CIRCLE_REL_TOL: f64 = 1e-9;
/// Absolute tolerance for skipping degenerate zero-length segments.
const DEGENERATE_LEN_TOL: f64 = 1e-9;
/// Absolute tolerance for bridging gaps between adjacent polyline pieces.
const GAP_BRIDGE_TOL: f64 = 1e-9;
/// Relative tolerance for treating an arc sweep as a full turn.
const FULL_TURN_DEG_TOL: f64 = 1e-6;
/// Tolerance for collinear corner detection on fillet / circumcircle vertices.
const COLLINEAR_TOL: f64 = 1e-7;
/// Minimum non-degenerate rectangle/oval direction vector length.
const DIR_LEN_TOL: f64 = 1e-12;

/// Common payload offset (`ab_rel`) immediately after the `0x18`-byte drawn
/// header, the `0x20`-byte 2D plan box, and the version-dependent box trailer.
#[must_use]
pub(crate) const fn body_offset_rel(format_version: u32) -> usize {
    if format_version >= 210 {
        0x3c
    } else {
        0x38
    }
}

/// Errors returned when decoding one 2D shape record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShapeError {
    /// Record payload length does not match the expected layout.
    LengthMismatch { expected: usize, actual: usize },
    /// A coordinate or dimension is non-finite.
    NonFinite,
    /// A shape is degenerate (zero length, zero radius, or too few vertices).
    Degenerate,
    /// A polygon or polyline uses an unverified flag or vertex kind byte.
    UnsupportedVariant(u8),
    /// Nested polyline holes exceeded [`MAX_HOLE_DEPTH`].
    HoleDepthExceeded,
    /// Decode work budget exhausted while reading vertices.
    BudgetExceeded,
}

/// Exact 2D curve segment decoded from a `Vectorworks` shape record.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Curve2d {
    /// Finite line segment in millimetres.
    Line { start: [f64; 2], end: [f64; 2] },
    /// Complete circle.
    Circle { center: [f64; 2], radius: f64 },
    /// Counterclockwise circular arc with `end_rad > start_rad`.
    Arc {
        center: [f64; 2],
        radius: f64,
        start_rad: f64,
        end_rad: f64,
    },
    /// Complete ellipse or counterclockwise elliptical arc.
    ///
    /// Points satisfy `center + radii[0]*cos(t)*major + radii[1]*sin(t)*perp(major)`
    /// with `radii[0] >= radii[1] > 0`.
    Ellipse {
        center: [f64; 2],
        major: [f64; 2],
        radii: [f64; 2],
        range: Option<[f64; 2]>,
    },
    /// Exact degree-2 Bezier curve with control points `(p0, p1, p2)`.
    QuadBezier {
        p0: [f64; 2],
        p1: [f64; 2],
        p2: [f64; 2],
    },
}

/// One curve segment paired with its side-visibility flag.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ShapeSegment {
    /// Exact curve geometry.
    pub(crate) curve: Curve2d,
    /// `true` when the segment is drawn; `false` for a hidden polyline side.
    pub(crate) visible: bool,
}

/// Bit flags recording unverified 2D shape variants on [`Shape2d`].
pub(crate) const UNVERIFIED_POLY_FLAG_GT1: u8 = 1 << 0;
pub(crate) const UNVERIFIED_PLINE_B1_OPEN: u8 = 1 << 1;
pub(crate) const UNVERIFIED_PLINE_CNT2_LAST_VIS: u8 = 1 << 2;
pub(crate) const UNVERIFIED_PLINE_FLAG_040: u8 = 1 << 3;
pub(crate) const UNVERIFIED_ARC_NEG_SWEEP: u8 = 1 << 4;

/// Exact 2D geometry decoded from a single `Vectorworks` shape record.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Shape2d {
    /// Outer boundary segments in record order (empty for a point locus).
    pub(crate) segments: Vec<ShapeSegment>,
    /// Child polyline holes in record order.
    pub(crate) holes: Vec<Shape2d>,
    /// `true` when the outer boundary closes on itself.
    pub(crate) is_closed: bool,
    /// Set for a 2D locus (`kind::LOCUS`).
    pub(crate) point: Option<[f64; 2]>,
    /// Original polygon/polyline edge count before gap-bridging (for diagnostics).
    pub(crate) raw_vertex_count: usize,
    /// Bitmask of `UNVERIFIED_*` flags encountered while reading this shape.
    pub(crate) unverified_flags: u8,
}

#[cfg(test)]
impl Shape2d {
    /// Signed area of the outer boundary minus hole areas (millimetres squared).
    #[must_use]
    pub(crate) fn net_signed_area(&self) -> f64 {
        let outer: f64 = self
            .segments
            .iter()
            .map(|seg| seg.curve.signed_area_term())
            .sum();
        let holes: f64 = self
            .holes
            .iter()
            .map(|hole| hole.net_signed_area().abs())
            .sum();
        if outer >= 0.0 {
            (outer - holes).max(0.0)
        } else {
            outer + holes
        }
    }

    /// Absolute enclosed area (millimetres squared) when closed.
    #[must_use]
    #[cfg(test)]
    pub(crate) fn area(&self) -> f64 {
        self.net_signed_area().abs()
    }
}

impl Curve2d {
    /// Whether the curve closes on itself with no distinct endpoints.
    #[must_use]
    pub(crate) const fn is_closed(&self) -> bool {
        matches!(
            self,
            Self::Circle { .. } | Self::Ellipse { range: None, .. }
        )
    }

    /// Start and end points for an open curve, or `None` for closed curves.
    #[must_use]
    #[cfg(test)]
    pub(crate) fn endpoints(&self) -> Option<([f64; 2], [f64; 2])> {
        match *self {
            Self::Line { start, end } => Some((start, end)),
            Self::Circle { .. } | Self::Ellipse { range: None, .. } => None,
            Self::Arc {
                center,
                radius,
                start_rad,
                end_rad,
            } => Some((
                circle_pt(center, radius, start_rad),
                circle_pt(center, radius, end_rad),
            )),
            Self::Ellipse {
                center,
                major,
                radii,
                range: Some([t0, t1]),
            } => Some((
                ellipse_pt(center, major, radii, t0),
                ellipse_pt(center, major, radii, t1),
            )),
            Self::QuadBezier { p0, p2, .. } => Some((p0, p2)),
        }
    }

    /// Contribution to Green's theorem integral `0.5 * ∫(x dy - y dx)`.
    #[must_use]
    #[cfg(test)]
    pub(crate) fn signed_area_term(&self) -> f64 {
        match *self {
            Self::Line { start, end } => 0.5 * (start[0] * end[1] - end[0] * start[1]),
            Self::Circle { radius, .. } => std::f64::consts::PI * radius * radius,
            Self::Arc {
                center: [cx, cy],
                radius: r,
                start_rad: t0,
                end_rad: t1,
            } => {
                let dt = t1 - t0;
                0.5 * (r * r * dt + cx * r * (t1.portable_sin() - t0.portable_sin())
                    - cy * r * (t1.portable_cos() - t0.portable_cos()))
            }
            Self::Ellipse {
                center: [cx, cy],
                major: [ux, uy],
                radii: [a, b],
                range,
            } => match range {
                None => std::f64::consts::PI * a * b,
                Some([t0, t1]) => {
                    let dt = t1 - t0;
                    let (vx, vy) = (-uy, ux);
                    let dx = a * ux * (t1.portable_cos() - t0.portable_cos())
                        + b * vx * (t1.portable_sin() - t0.portable_sin());
                    let dy = a * uy * (t1.portable_cos() - t0.portable_cos())
                        + b * vy * (t1.portable_sin() - t0.portable_sin());
                    0.5 * (a * b * dt + cx * dy - cy * dx)
                }
            },
            Self::QuadBezier { p0, p1, p2 } => {
                // Exact integral for quadratic Bezier using degree-2 cross terms.
                let cross = |a: [f64; 2], b: [f64; 2]| a[0] * b[1] - a[1] * b[0];
                (2.0 * cross(p0, p1) + cross(p0, p2) + 2.0 * cross(p1, p2)) / 6.0
            }
        }
    }

    /// Converts this curve to a CADIR planar sketch curve.
    #[must_use]
    pub(crate) fn to_planar_curve(self) -> Option<PlanarCurve> {
        match self {
            Self::Line { start, end } => Some(PlanarCurve::Line {
                start: FinitePoint2::new(Point2::new(start[0], start[1]))?,
                end: FinitePoint2::new(Point2::new(end[0], end[1]))?,
            }),
            Self::Circle { center, radius } => Some(PlanarCurve::Circle {
                center: FinitePoint2::new(Point2::new(center[0], center[1]))?,
                radius: PositiveLength::new(radius)?,
            }),
            Self::Arc {
                center,
                radius,
                start_rad,
                end_rad,
            } => Some(PlanarCurve::Arc {
                center: FinitePoint2::new(Point2::new(center[0], center[1]))?,
                radius: PositiveLength::new(radius)?,
                start: Angle::new(start_rad)?,
                end: Angle::new(end_rad)?,
            }),
            Self::Ellipse {
                center,
                major,
                radii,
                range,
            } => {
                let r0 = PositiveLength::new(radii[0])?;
                let r1 = PositiveLength::new(radii[1])?;
                let range = match range {
                    None => None,
                    Some([t0, t1]) => Some([Angle::new(t0)?, Angle::new(t1)?]),
                };
                Some(PlanarCurve::Ellipse {
                    center: FinitePoint2::new(Point2::new(center[0], center[1]))?,
                    major: UnitVector2::new(major)?,
                    radii: [r0, r1],
                    range,
                })
            }
            Self::QuadBezier { p0, p1, p2 } => {
                let poles = PcurveNurbsPoles::from_lanes(
                    vec![
                        Point2::new(p0[0], p0[1]),
                        Point2::new(p1[0], p1[1]),
                        Point2::new(p2[0], p2[1]),
                    ],
                    None,
                )
                .ok()?;
                let knots = KnotVector::new(vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]).ok()?;
                Some(PlanarCurve::Nurbs(
                    PcurveNurbs::new(2, knots, poles, false).ok()?,
                ))
            }
        }
    }

    /// Converts this curve to a CADIR drawing curve geometry.
    #[must_use]
    pub(crate) fn to_drawing_curve(self) -> Option<DrawingCurveGeometry> {
        match self {
            Self::Line { start, end } => Some(DrawingCurveGeometry::Line {
                start: FiniteVector::new(start)?,
                end: FiniteVector::new(end)?,
            }),
            Self::Circle { center, radius } => Some(DrawingCurveGeometry::Circle {
                center: FiniteVector::new(center)?,
                radius: PositiveLength::new(radius)?,
            }),
            Self::Arc {
                center,
                radius,
                start_rad,
                end_rad,
            } => {
                let mid_rad = 0.5 * (start_rad + end_rad);
                Some(DrawingCurveGeometry::Arc {
                    center: FiniteVector::new(center)?,
                    radius: PositiveLength::new(radius)?,
                    start: FiniteVector::new(circle_pt(center, radius, start_rad))?,
                    middle: FiniteVector::new(circle_pt(center, radius, mid_rad))?,
                    end: FiniteVector::new(circle_pt(center, radius, end_rad))?,
                })
            }
            Self::Ellipse {
                center,
                major,
                radii,
                range,
            } => DrawingCurveGeometry::conic_piece(
                FiniteVector::new(center)?,
                UnitVector2::new(major)?,
                [
                    PositiveLength::new(radii[0])?,
                    PositiveLength::new(radii[1])?,
                ],
                range,
            ),
            Self::QuadBezier { p0, p1, p2 } => {
                let poles = PcurveNurbsPoles::from_lanes(
                    vec![
                        Point2::new(p0[0], p0[1]),
                        Point2::new(p1[0], p1[1]),
                        Point2::new(p2[0], p2[1]),
                    ],
                    None,
                )
                .ok()?;
                let knots = KnotVector::new(vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]).ok()?;
                Some(DrawingCurveGeometry::Nurbs {
                    nurbs: PcurveNurbs::new(2, knots, poles, false).ok()?,
                })
            }
        }
    }

    /// Converts this curve into an exact 3D [`InlineCurve`] placed on `z`,
    /// returning `(curve, parameter_range, endpoints, is_closed)`.
    #[must_use]
    pub(crate) fn to_inline_curve_3d(
        self,
        z: f64,
    ) -> Option<(
        InlineCurve,
        Option<IncreasingParameterInterval>,
        Option<[FinitePoint3; 2]>,
    )> {
        if !z.is_finite() {
            return None;
        }
        match self {
            Self::Line { start, end } => {
                let dx = end[0] - start[0];
                let dy = end[1] - start[1];
                let len = dx.hypot(dy);
                if !(len > DEGENERATE_LEN_TOL && len.is_finite()) {
                    return None;
                }
                let line = LineCurve::try_new(
                    Point3::new(start[0], start[1], z),
                    Vector3::new(dx / len, dy / len, 0.0),
                )
                .ok()?;
                let range = IncreasingParameterInterval::new([0.0, len])?;
                let p0 = FinitePoint3::new(Point3::new(start[0], start[1], z))?;
                let p1 = FinitePoint3::new(Point3::new(end[0], end[1], z))?;
                Some((InlineCurve::Line(line), Some(range), Some([p0, p1])))
            }
            Self::Circle { center, radius } => {
                let circle = CircleCurve::try_new(
                    Point3::new(center[0], center[1], z),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    radius,
                )
                .ok()?;
                Some((InlineCurve::Circle(circle), None, None))
            }
            Self::Arc {
                center,
                radius,
                start_rad,
                end_rad,
            } => {
                let circle = CircleCurve::try_new(
                    Point3::new(center[0], center[1], z),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    radius,
                )
                .ok()?;
                let s0 = f64::rem_euclid(start_rad, std::f64::consts::TAU);
                let e0 = s0 + (end_rad - start_rad);
                let range = IncreasingParameterInterval::new([s0, e0])?;
                let s = circle_pt(center, radius, s0);
                let e = circle_pt(center, radius, e0);
                let p0 = FinitePoint3::new(Point3::new(s[0], s[1], z))?;
                let p1 = FinitePoint3::new(Point3::new(e[0], e[1], z))?;
                Some((InlineCurve::Circle(circle), Some(range), Some([p0, p1])))
            }
            Self::Ellipse {
                center,
                major,
                radii,
                range,
            } => {
                let c = FinitePoint3::new(Point3::new(center[0], center[1], z))?;
                let frame = OrthonormalFrame3::new(
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(major[0], major[1], 0.0),
                )?;
                let r0 = PositiveLength::new(radii[0])?;
                let r1 = PositiveLength::new(radii[1])?;
                let ellipse = EllipseCurve::try_from_parts(c, frame, r0, r1).ok()?;
                match range {
                    None => Some((InlineCurve::Ellipse(ellipse), None, None)),
                    Some([t0, t1]) => {
                        let s0 = f64::rem_euclid(t0, std::f64::consts::TAU);
                        let e0 = s0 + (t1 - t0);
                        let interval = IncreasingParameterInterval::new([s0, e0])?;
                        let s = ellipse_pt(center, major, radii, s0);
                        let e = ellipse_pt(center, major, radii, e0);
                        let p0 = FinitePoint3::new(Point3::new(s[0], s[1], z))?;
                        let p1 = FinitePoint3::new(Point3::new(e[0], e[1], z))?;
                        Some((
                            InlineCurve::Ellipse(ellipse),
                            Some(interval),
                            Some([p0, p1]),
                        ))
                    }
                }
            }
            Self::QuadBezier { p0, p1, p2 } => {
                let poles = NurbsPoles3::from_lanes(
                    vec![
                        Point3::new(p0[0], p0[1], z),
                        Point3::new(p1[0], p1[1], z),
                        Point3::new(p2[0], p2[1], z),
                    ],
                    None,
                )
                .ok()?;
                let knots = KnotVector::new(vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]).ok()?;
                let nurbs = NurbsCurve::new(2, knots, poles, false).ok()?;
                let interval = IncreasingParameterInterval::new([0.0, 1.0])?;
                let s = FinitePoint3::new(Point3::new(p0[0], p0[1], z))?;
                let e = FinitePoint3::new(Point3::new(p2[0], p2[1], z))?;
                Some((InlineCurve::Nurbs(nurbs), Some(interval), Some([s, e])))
            }
        }
    }
}

/// Returns `true` when `rec_type` is a 2D shape record handled by [`read_shape_2d`].
#[must_use]
pub(crate) const fn is_shape_2d(rec_type: u8) -> bool {
    matches!(
        rec_type,
        kind::LINE
            | kind::RECTANGLE
            | kind::OVAL
            | kind::POLYGON
            | kind::ARC
            | kind::ROUNDED_RECTANGLE
            | kind::LOCUS
            | kind::POLYLINE
    )
}

/// Reads a single 2D shape record into exact curves through `tree` and `work`.
///
/// Returns `Ok(None)` when `rec` is not a supported 2D shape record type.
/// Child polyline holes are attached to [`Shape2d::holes`].
pub(crate) fn read_shape_2d(
    tree: &RecordTree<'_>,
    rec: Record<'_>,
    format_version: u32,
    work: &WorkBudget,
) -> Result<Option<Shape2d>, ShapeError> {
    read_shape_2d_depth(tree, rec, format_version, work, 0)
}

fn read_shape_2d_depth(
    tree: &RecordTree<'_>,
    rec: Record<'_>,
    format_version: u32,
    work: &WorkBudget,
    depth: usize,
) -> Result<Option<Shape2d>, ShapeError> {
    if !is_shape_2d(rec.rec_type()) {
        return Ok(None);
    }
    if !work.charge() {
        return Err(ShapeError::BudgetExceeded);
    }
    let payload = rec.payload();
    let ab = body_offset_rel(format_version);
    let shape = match rec.rec_type() {
        kind::LINE => read_line(payload)?,
        kind::LOCUS => read_locus(payload)?,
        kind::RECTANGLE => read_rectangle(payload, ab)?,
        kind::OVAL => read_oval(payload, ab)?,
        kind::ROUNDED_RECTANGLE => read_rounded_rectangle(payload, ab)?,
        kind::POLYGON => read_polygon(payload, ab, work)?,
        kind::ARC => read_arc(payload, ab)?,
        kind::POLYLINE => read_polyline_with_holes(tree, rec, format_version, work, depth)?,
        _ => return Ok(None),
    };
    Ok(Some(shape))
}

fn check_len(actual: usize, expected: usize) -> Result<(), ShapeError> {
    if actual == expected {
        Ok(())
    } else {
        Err(ShapeError::LengthMismatch { expected, actual })
    }
}

fn add_off(actual: usize, base: usize, delta: usize) -> Result<usize, ShapeError> {
    base.checked_add(delta).ok_or(ShapeError::LengthMismatch {
        expected: usize::MAX,
        actual,
    })
}

fn read_f64(payload: &[u8], offset: usize) -> Result<f64, ShapeError> {
    let expected = add_off(payload.len(), offset, 8)?;
    let value = View::f64_le_at(payload, offset).ok_or(ShapeError::LengthMismatch {
        expected,
        actual: payload.len(),
    })?;
    if value.is_finite() {
        Ok(value)
    } else {
        Err(ShapeError::NonFinite)
    }
}

/// Reads a `(y, x)` `f64` LE pair and returns `[x, y]`.
fn read_yx(payload: &[u8], offset: usize) -> Result<[f64; 2], ShapeError> {
    let y = read_f64(payload, offset)?;
    let x = read_f64(payload, add_off(payload.len(), offset, 8)?)?;
    Ok([x, y])
}

fn read_line(payload: &[u8]) -> Result<Shape2d, ShapeError> {
    check_len(payload.len(), 0x3c)?;
    let start = read_yx(payload, 0x18)?;
    let end = read_yx(payload, 0x28)?;
    if dist(start, end) <= DEGENERATE_LEN_TOL {
        return Err(ShapeError::Degenerate);
    }
    Ok(Shape2d {
        segments: vec![ShapeSegment {
            curve: Curve2d::Line { start, end },
            visible: true,
        }],
        holes: Vec::new(),
        is_closed: false,
        point: None,
        raw_vertex_count: 2,
        unverified_flags: 0,
    })
}

fn read_locus(payload: &[u8]) -> Result<Shape2d, ShapeError> {
    check_len(payload.len(), 0x28)?;
    let pt = read_yx(payload, 0x18)?;
    Ok(Shape2d {
        segments: Vec::new(),
        holes: Vec::new(),
        is_closed: false,
        point: Some(pt),
        raw_vertex_count: 1,
        unverified_flags: 0,
    })
}

struct RectFrame {
    origin: [f64; 2],
    x_axis: [f64; 2],
    y_axis: [f64; 2],
    width: f64,
    height: f64,
}

fn read_rect_frame(payload: &[u8], ab: usize) -> Result<RectFrame, ShapeError> {
    let origin = read_yx(payload, ab)?;
    let dir = read_yx(payload, add_off(payload.len(), ab, 0x10)?)?;
    let width = read_f64(payload, add_off(payload.len(), ab, 0x20)?)?;
    let height = read_f64(payload, add_off(payload.len(), ab, 0x28)?)?;
    let dlen = dir[0].hypot(dir[1]);
    if !(dlen > DIR_LEN_TOL && dlen.is_finite()) {
        return Err(ShapeError::Degenerate);
    }
    let ux = dir[0] / dlen;
    let uy = dir[1] / dlen;
    // Verified right-handed orientation: local +Y is (-ux_y, ux_x).
    let y_axis = [-uy, ux];
    Ok(RectFrame {
        origin,
        x_axis: [ux, uy],
        y_axis,
        width,
        height,
    })
}

impl RectFrame {
    /// Shifts the origin to the minimum corner for negative extents while keeping
    /// the right-handed axes (`det = +1`) unchanged so corners match `[0, w] x [0, h]`.
    fn normalized_positive_ccw(&self) -> Self {
        let mut origin = self.origin;
        let mut width = self.width;
        let mut height = self.height;
        if width < 0.0 {
            origin = add(origin, scale(self.x_axis, width));
            width = -width;
        }
        if height < 0.0 {
            origin = add(origin, scale(self.y_axis, height));
            height = -height;
        }
        Self {
            origin,
            x_axis: self.x_axis,
            y_axis: self.y_axis,
            width,
            height,
        }
    }

    fn point(&self, lx: f64, ly: f64) -> [f64; 2] {
        [
            self.origin[0] + lx * self.x_axis[0] + ly * self.y_axis[0],
            self.origin[1] + lx * self.x_axis[1] + ly * self.y_axis[1],
        ]
    }
}

fn read_rectangle(payload: &[u8], ab: usize) -> Result<Shape2d, ShapeError> {
    check_len(payload.len(), add_off(payload.len(), ab, 0x30)?)?;
    let frame = read_rect_frame(payload, ab)?;
    let norm = frame.normalized_positive_ccw();
    if norm.width <= DEGENERATE_LEN_TOL || norm.height <= DEGENERATE_LEN_TOL {
        return Err(ShapeError::Degenerate);
    }
    let p0 = norm.point(0.0, 0.0);
    let p1 = norm.point(norm.width, 0.0);
    let p2 = norm.point(norm.width, norm.height);
    let p3 = norm.point(0.0, norm.height);
    let corners = [p0, p1, p2, p3];
    let segments = [(0_usize, 1_usize), (1, 2), (2, 3), (3, 0)]
        .into_iter()
        .map(|(i, j)| ShapeSegment {
            curve: Curve2d::Line {
                start: corners[i],
                end: corners[j],
            },
            visible: true,
        })
        .collect();
    Ok(Shape2d {
        segments,
        holes: Vec::new(),
        is_closed: true,
        point: None,
        raw_vertex_count: 4,
        unverified_flags: 0,
    })
}

fn read_oval(payload: &[u8], ab: usize) -> Result<Shape2d, ShapeError> {
    check_len(payload.len(), add_off(payload.len(), ab, 0x30)?)?;
    let frame = read_rect_frame(payload, ab)?;
    let rx = 0.5 * frame.width.abs();
    let ry = 0.5 * frame.height.abs();
    if rx <= DEGENERATE_LEN_TOL || ry <= DEGENERATE_LEN_TOL {
        return Err(ShapeError::Degenerate);
    }
    let center = frame.point(0.5 * frame.width, 0.5 * frame.height);
    let curve = if (rx - ry).abs() <= CIRCLE_REL_TOL * rx.max(ry) {
        Curve2d::Circle {
            center,
            radius: 0.5 * (rx + ry),
        }
    } else if rx >= ry {
        Curve2d::Ellipse {
            center,
            major: frame.x_axis,
            radii: [rx, ry],
            range: None,
        }
    } else {
        Curve2d::Ellipse {
            center,
            major: frame.y_axis,
            radii: [ry, rx],
            range: None,
        }
    };
    Ok(Shape2d {
        segments: vec![ShapeSegment {
            curve,
            visible: true,
        }],
        holes: Vec::new(),
        is_closed: true,
        point: None,
        raw_vertex_count: 1,
        unverified_flags: 0,
    })
}

fn read_rounded_rectangle(payload: &[u8], ab: usize) -> Result<Shape2d, ShapeError> {
    check_len(payload.len(), add_off(payload.len(), ab, 0x40)?)?;
    let frame = read_rect_frame(payload, ab)?;
    // Stored y-first: corner height (y-diameter) precedes corner width (x-diameter).
    let ch_diam = read_f64(payload, add_off(payload.len(), ab, 0x30)?)?;
    let cw_diam = read_f64(payload, add_off(payload.len(), ab, 0x38)?)?;
    let norm = frame.normalized_positive_ccw();
    if norm.width <= DEGENERATE_LEN_TOL || norm.height <= DEGENERATE_LEN_TOL {
        return Err(ShapeError::Degenerate);
    }
    let rx = (0.5 * cw_diam.max(0.0)).min(0.5 * norm.width);
    let ry = (0.5 * ch_diam.max(0.0)).min(0.5 * norm.height);
    if rx <= DEGENERATE_LEN_TOL || ry <= DEGENERATE_LEN_TOL {
        let rect_end = add_off(payload.len(), ab, 0x30)?;
        let rect_bytes = payload.get(..rect_end).ok_or(ShapeError::LengthMismatch {
            expected: rect_end,
            actual: payload.len(),
        })?;
        return read_rectangle(rect_bytes, ab);
    }

    let w = norm.width;
    let h = norm.height;
    let mut segments = Vec::new();
    let push_line = |segs: &mut Vec<ShapeSegment>, a: [f64; 2], b: [f64; 2]| {
        if dist(a, b) > DEGENERATE_LEN_TOL {
            segs.push(ShapeSegment {
                curve: Curve2d::Line { start: a, end: b },
                visible: true,
            });
        }
    };
    let push_corner = |segs: &mut Vec<ShapeSegment>, cx: f64, cy: f64, t0: f64, t1: f64| {
        let center = norm.point(cx, cy);
        let curve = if (rx - ry).abs() <= CIRCLE_REL_TOL * rx.max(ry) {
            let base = norm.x_axis[1].portable_atan2(norm.x_axis[0]);
            Curve2d::Arc {
                center,
                radius: 0.5 * (rx + ry),
                start_rad: base + t0,
                end_rad: base + t1,
            }
        } else if rx >= ry {
            Curve2d::Ellipse {
                center,
                major: norm.x_axis,
                radii: [rx, ry],
                range: Some([t0, t1]),
            }
        } else {
            Curve2d::Ellipse {
                center,
                major: norm.y_axis,
                radii: [ry, rx],
                range: Some([
                    t0 - std::f64::consts::FRAC_PI_2,
                    t1 - std::f64::consts::FRAC_PI_2,
                ]),
            }
        };
        segs.push(ShapeSegment {
            curve,
            visible: true,
        });
    };

    let pi = std::f64::consts::PI;
    let hp = std::f64::consts::FRAC_PI_2;
    push_line(&mut segments, norm.point(rx, 0.0), norm.point(w - rx, 0.0));
    push_corner(&mut segments, w - rx, ry, -hp, 0.0);
    push_line(&mut segments, norm.point(w, ry), norm.point(w, h - ry));
    push_corner(&mut segments, w - rx, h - ry, 0.0, hp);
    push_line(&mut segments, norm.point(w - rx, h), norm.point(rx, h));
    push_corner(&mut segments, rx, h - ry, hp, pi);
    push_line(&mut segments, norm.point(0.0, h - ry), norm.point(0.0, ry));
    push_corner(&mut segments, rx, ry, pi, 1.5 * pi);

    Ok(Shape2d {
        segments,
        holes: Vec::new(),
        is_closed: true,
        point: None,
        raw_vertex_count: 8,
        unverified_flags: 0,
    })
}

fn read_polygon(payload: &[u8], ab: usize, work: &WorkBudget) -> Result<Shape2d, ShapeError> {
    let hdr_end = add_off(payload.len(), ab, 4)?;
    if payload.len() < hdr_end {
        return Err(ShapeError::LengthMismatch {
            expected: hdr_end,
            actual: payload.len(),
        });
    }
    let closed_flag = payload[add_off(payload.len(), ab, 1)?];
    let count = usize::from(
        View::u16_le_at(payload, add_off(payload.len(), ab, 2)?).ok_or(
            ShapeError::LengthMismatch {
                expected: hdr_end,
                actual: payload.len(),
            },
        )?,
    );
    let expected = count
        .checked_mul(16)
        .and_then(|bytes| hdr_end.checked_add(bytes))
        .ok_or(ShapeError::LengthMismatch {
            expected: usize::MAX,
            actual: payload.len(),
        })?;
    check_len(payload.len(), expected)?;
    if count < 2 {
        return Err(ShapeError::Degenerate);
    }
    if closed_flag > 1 && count > 2 {
        return Err(ShapeError::UnsupportedVariant(closed_flag));
    }
    let unverified_flags = if closed_flag > 1 {
        UNVERIFIED_POLY_FLAG_GT1
    } else {
        0
    };
    let mut pts = Vec::new();
    for i in 0..count {
        if !work.charge() {
            return Err(ShapeError::BudgetExceeded);
        }
        let off = i
            .checked_mul(16)
            .and_then(|rel| hdr_end.checked_add(rel))
            .ok_or(ShapeError::LengthMismatch {
                expected: usize::MAX,
                actual: payload.len(),
            })?;
        pts.push(read_yx(payload, off)?);
    }
    let is_closed = closed_flag == 1 && count >= 3;
    let edge_count = if is_closed {
        count
    } else {
        count.checked_sub(1).ok_or(ShapeError::Degenerate)?
    };
    let mut segments = Vec::new();
    for i in 0..edge_count {
        let a = pts[i];
        let next_i = i
            .checked_add(1)
            .and_then(|v| v.checked_rem(count))
            .ok_or(ShapeError::Degenerate)?;
        let b = pts[next_i];
        if dist(a, b) > DEGENERATE_LEN_TOL {
            segments.push(ShapeSegment {
                curve: Curve2d::Line { start: a, end: b },
                visible: true,
            });
        }
    }
    if segments.is_empty() {
        return Err(ShapeError::Degenerate);
    }
    Ok(Shape2d {
        segments,
        holes: Vec::new(),
        is_closed,
        point: None,
        raw_vertex_count: count,
        unverified_flags,
    })
}

fn read_arc(payload: &[u8], ab: usize) -> Result<Shape2d, ShapeError> {
    check_len(payload.len(), add_off(payload.len(), ab, 0x46)?)?;
    let start_pt = read_yx(payload, add_off(payload.len(), ab, 4)?)?;
    let end_pt = read_yx(payload, add_off(payload.len(), ab, 0x14)?)?;
    let center = read_yx(payload, add_off(payload.len(), ab, 0x24)?)?;
    let angle_deg = read_f64(payload, add_off(payload.len(), ab, 0x34)?)?;
    let sweep_deg = read_f64(payload, add_off(payload.len(), ab, 0x3c)?)?;

    let r1 = dist(start_pt, center);
    let r2 = dist(end_pt, center);
    let radius = 0.5 * (r1 + r2);
    if !(radius > DEGENERATE_LEN_TOL && radius.is_finite()) {
        return Err(ShapeError::Degenerate);
    }
    if sweep_deg.abs() <= FULL_TURN_DEG_TOL {
        return Err(ShapeError::Degenerate);
    }

    let is_full = sweep_deg.abs() >= 360.0 - FULL_TURN_DEG_TOL;
    let unverified_flags = if !is_full && sweep_deg < 0.0 {
        UNVERIFIED_ARC_NEG_SWEEP
    } else {
        0
    };
    let curve = if is_full {
        Curve2d::Circle { center, radius }
    } else {
        // Verified angle convention relative to +X counterclockwise:
        // start_ccw = 90 - (angle_deg + sweep_deg), end_ccw = 90 - angle_deg.
        let (raw_start_deg, sweep_abs) = if sweep_deg > 0.0 {
            (90.0 - (angle_deg + sweep_deg), sweep_deg)
        } else {
            (90.0 - angle_deg, -sweep_deg)
        };
        let start_rad = wrap_angle_rad(raw_start_deg.to_radians());
        let end_rad = start_rad + sweep_abs.to_radians();
        Curve2d::Arc {
            center,
            radius,
            start_rad,
            end_rad,
        }
    };
    Ok(Shape2d {
        segments: vec![ShapeSegment {
            curve,
            visible: true,
        }],
        holes: Vec::new(),
        is_closed: is_full,
        point: None,
        raw_vertex_count: if is_full { 1 } else { 2 },
        unverified_flags,
    })
}

#[derive(Clone, Copy)]
struct PolyVertex {
    pos: [f64; 2],
    kind: u8,
    visible: bool,
    rad: f64,
    aux: [f64; 2],
}

fn read_polyline_with_holes(
    tree: &RecordTree<'_>,
    rec: Record<'_>,
    format_version: u32,
    work: &WorkBudget,
    depth: usize,
) -> Result<Shape2d, ShapeError> {
    if depth > MAX_HOLE_DEPTH {
        return Err(ShapeError::HoleDepthExceeded);
    }
    let ab = body_offset_rel(format_version);
    let mut shape = read_polyline_payload(rec.payload(), ab, work)?;
    for child_idx in tree.children(rec.index()) {
        let Some(child) = tree.get(child_idx) else {
            continue;
        };
        if child.rec_type() == kind::POLYLINE {
            let next_depth = depth.checked_add(1).ok_or(ShapeError::HoleDepthExceeded)?;
            if let Some(hole) = read_shape_2d_depth(tree, child, format_version, work, next_depth)?
            {
                shape.holes.push(hole);
            }
        }
    }
    Ok(shape)
}

struct Piece {
    entry: [f64; 2],
    exit: [f64; 2],
    curve: Option<Curve2d>,
    curve_vis: bool,
    exit_vis: bool,
}

fn read_polyline_payload(
    payload: &[u8],
    ab: usize,
    work: &WorkBudget,
) -> Result<Shape2d, ShapeError> {
    let hdr_end = add_off(payload.len(), ab, 4)?;
    if payload.len() < hdr_end {
        return Err(ShapeError::LengthMismatch {
            expected: hdr_end,
            actual: payload.len(),
        });
    }
    let b1 = payload[add_off(payload.len(), ab, 1)?];
    let count = usize::from(
        View::u16_le_at(payload, add_off(payload.len(), ab, 2)?).ok_or(
            ShapeError::LengthMismatch {
                expected: hdr_end,
                actual: payload.len(),
            },
        )?,
    );
    let expected = count
        .checked_mul(36)
        .and_then(|bytes| hdr_end.checked_add(bytes))
        .ok_or(ShapeError::LengthMismatch {
            expected: usize::MAX,
            actual: payload.len(),
        })?;
    check_len(payload.len(), expected)?;
    if count < 2 {
        return Err(ShapeError::Degenerate);
    }

    let mut verts = Vec::new();
    let mut unverified_flags = 0_u8;
    for i in 0..count {
        if !work.charge() {
            return Err(ShapeError::BudgetExceeded);
        }
        let base = i
            .checked_mul(36)
            .and_then(|rel| hdr_end.checked_add(rel))
            .ok_or(ShapeError::LengthMismatch {
                expected: usize::MAX,
                actual: payload.len(),
            })?;
        let pos = read_yx(payload, base)?;
        let flags_off = add_off(payload.len(), base, 16)?;
        let flags = View::u32_le_at(payload, flags_off).ok_or(ShapeError::LengthMismatch {
            expected: add_off(payload.len(), base, 20)?,
            actual: payload.len(),
        })?;
        let Ok(vkind) = u8::try_from((flags >> 8) & 0xff) else {
            return Err(ShapeError::UnsupportedVariant(0xff));
        };
        if vkind > 4 {
            return Err(ShapeError::UnsupportedVariant(vkind));
        }
        if (flags & 0x40) != 0 {
            unverified_flags |= UNVERIFIED_PLINE_FLAG_040;
        }
        let visible = (flags & 0x80) != 0;
        let (rad, aux) = match vkind {
            2 => {
                // Cubic vertices store the quadratic B-spline control point in aux (y first).
                let aux_y = read_f64(payload, add_off(payload.len(), base, 20)?)?;
                let aux_x = read_f64(payload, add_off(payload.len(), base, 28)?)?;
                (aux_y, [aux_x, aux_y])
            }
            3 => (
                read_f64(payload, add_off(payload.len(), base, 20)?)?,
                [0.0, 0.0],
            ),
            _ => (0.0, [0.0, 0.0]),
        };
        verts.push(PolyVertex {
            pos,
            kind: vkind,
            visible,
            rad,
            aux,
        });
    }

    let last_idx = count.checked_sub(1).ok_or(ShapeError::Degenerate)?;
    let last_vis = verts.last().ok_or(ShapeError::Degenerate)?.visible;
    if (b1 & 1) != 0 && !last_vis {
        unverified_flags |= UNVERIFIED_PLINE_B1_OPEN;
    }
    if count == 2 && last_vis {
        unverified_flags |= UNVERIFIED_PLINE_CNT2_LAST_VIS;
    }
    let is_closed = count >= 3 && last_vis;

    // Precompute exact anchor piece at each vertex so transitions between
    // mixed vertex kinds (including arc-fillet -> Bezier gaps) stay exact.
    let mut pieces = Vec::new();
    for i in 0..count {
        let cur = verts[i];
        let is_start_end = !is_closed && i == 0;
        let is_final_end = !is_closed && i == last_idx;
        if is_start_end || is_final_end {
            pieces.push(Piece {
                entry: cur.pos,
                exit: cur.pos,
                curve: None,
                curve_vis: cur.visible,
                exit_vis: cur.visible,
            });
            continue;
        }
        let prev_i = if i == 0 {
            last_idx
        } else {
            i.checked_sub(1).ok_or(ShapeError::Degenerate)?
        };
        let next_i = i
            .checked_add(1)
            .and_then(|v| v.checked_rem(count))
            .ok_or(ShapeError::Degenerate)?;
        let prev = verts[prev_i];
        let next = verts[next_i];
        let piece = match cur.kind {
            0 => Piece {
                entry: cur.pos,
                exit: cur.pos,
                curve: None,
                curve_vis: cur.visible,
                exit_vis: cur.visible,
            },
            1 => {
                let p0 = anchor_prev(prev, cur);
                let p2 = anchor_next(cur, next);
                Piece {
                    entry: p0,
                    exit: p2,
                    curve: Some(Curve2d::QuadBezier {
                        p0,
                        p1: cur.pos,
                        p2,
                    }),
                    curve_vis: prev.visible || cur.visible,
                    exit_vis: cur.visible,
                }
            }
            2 => {
                // Cubic vertex stores the exact quadratic B-spline control point in aux (y first).
                let p0 = anchor_prev(prev, cur);
                let p2 = anchor_next(cur, next);
                Piece {
                    entry: p0,
                    exit: p2,
                    curve: Some(Curve2d::QuadBezier {
                        p0,
                        p1: cur.aux,
                        p2,
                    }),
                    curve_vis: prev.visible || cur.visible,
                    exit_vis: cur.visible,
                }
            }
            3 => match fillet_arc(prev, cur, next) {
                Some((p_start, p_end, arc)) => Piece {
                    entry: p_start,
                    exit: p_end,
                    curve: Some(arc),
                    curve_vis: prev.visible || cur.visible,
                    exit_vis: cur.visible,
                },
                None => Piece {
                    entry: cur.pos,
                    exit: cur.pos,
                    curve: None,
                    curve_vis: cur.visible,
                    exit_vis: cur.visible,
                },
            },
            4 => match circumcircle_arc(anchor_prev(prev, cur), cur.pos, anchor_next(cur, next)) {
                Some((p_start, p_end, curve)) => Piece {
                    entry: p_start,
                    exit: p_end,
                    curve: Some(curve),
                    curve_vis: prev.visible || cur.visible,
                    exit_vis: cur.visible,
                },
                None => {
                    let p0 = anchor_prev(prev, cur);
                    let p2 = anchor_next(cur, next);
                    let curve = (dist(p0, p2) > DEGENERATE_LEN_TOL)
                        .then_some(Curve2d::Line { start: p0, end: p2 });
                    Piece {
                        entry: p0,
                        exit: p2,
                        curve,
                        curve_vis: prev.visible || cur.visible,
                        exit_vis: cur.visible,
                    }
                }
            },
            other => return Err(ShapeError::UnsupportedVariant(other)),
        };
        pieces.push(piece);
    }

    let mut segments = Vec::new();
    let edge_count = if is_closed { count } else { last_idx };
    for i in 0..count {
        if let Some(curve) = pieces[i].curve {
            segments.push(ShapeSegment {
                curve,
                visible: pieces[i].curve_vis,
            });
        }
        if i < edge_count {
            let next_i = i
                .checked_add(1)
                .and_then(|v| v.checked_rem(count))
                .ok_or(ShapeError::Degenerate)?;
            let a = pieces[i].exit;
            let b = pieces[next_i].entry;
            if dist(a, b) > GAP_BRIDGE_TOL {
                segments.push(ShapeSegment {
                    curve: Curve2d::Line { start: a, end: b },
                    visible: pieces[i].exit_vis,
                });
            }
        }
    }

    if segments.is_empty() {
        return Err(ShapeError::Degenerate);
    }
    Ok(Shape2d {
        segments,
        holes: Vec::new(),
        is_closed,
        point: None,
        raw_vertex_count: count,
        unverified_flags,
    })
}

fn anchor_prev(prev: PolyVertex, cur: PolyVertex) -> [f64; 2] {
    if prev.kind == 2 && cur.kind == 2 {
        mid(prev.aux, cur.aux)
    } else if prev.kind == 0 {
        prev.pos
    } else {
        mid(prev.pos, cur.pos)
    }
}

fn anchor_next(cur: PolyVertex, next: PolyVertex) -> [f64; 2] {
    if cur.kind == 2 && next.kind == 2 {
        mid(cur.aux, next.aux)
    } else if next.kind == 0 {
        next.pos
    } else {
        mid(cur.pos, next.pos)
    }
}

fn fillet_arc(
    prev: PolyVertex,
    cur: PolyVertex,
    next: PolyVertex,
) -> Option<([f64; 2], [f64; 2], Curve2d)> {
    let v_in = sub(prev.pos, cur.pos);
    let v_out = sub(next.pos, cur.pos);
    let d_in = v_in[0].hypot(v_in[1]);
    let d_out = v_out[0].hypot(v_out[1]);
    if d_in <= DEGENERATE_LEN_TOL || d_out <= DEGENERATE_LEN_TOL {
        return None;
    }
    let u_in = [v_in[0] / d_in, v_in[1] / d_in];
    let u_out = [v_out[0] / d_out, v_out[1] / d_out];
    let dot = (u_in[0] * u_out[0] + u_in[1] * u_out[1]).clamp(-1.0, 1.0);
    let half_angle = 0.5 * dot.portable_acos();
    let (sin_h, cos_h) = half_angle.portable_sin_cos();
    if sin_h < COLLINEAR_TOL || cos_h < COLLINEAR_TOL {
        return None;
    }
    let tan_h = sin_h / cos_h;
    let lim_in = if prev.kind == 0 { d_in } else { 0.5 * d_in };
    let lim_out = if next.kind == 0 { d_out } else { 0.5 * d_out };
    let t_max = lim_in.min(lim_out);
    let t_want = if cur.rad > 0.0 {
        cur.rad / tan_h
    } else {
        t_max
    };
    let t = t_want.min(t_max);
    let radius = t * tan_h;
    if !(radius > DEGENERATE_LEN_TOL && radius.is_finite()) {
        return None;
    }
    let p_start = add(cur.pos, scale(u_in, t));
    let p_end = add(cur.pos, scale(u_out, t));
    let bis = add(u_in, u_out);
    let bis_len = bis[0].hypot(bis[1]);
    if bis_len <= COLLINEAR_TOL {
        return None;
    }
    let center = add(cur.pos, scale(bis, (radius / sin_h) / bis_len));
    let a0 = (p_start[1] - center[1]).portable_atan2(p_start[0] - center[0]);
    let a1 = (p_end[1] - center[1]).portable_atan2(p_end[0] - center[0]);
    let ccw_delta = positive_delta(a0, a1);
    let (start_rad, end_rad) = if ccw_delta <= std::f64::consts::PI {
        (a0, a0 + ccw_delta)
    } else {
        let rev = std::f64::consts::TAU - ccw_delta;
        (a1, a1 + rev)
    };
    Some((
        p_start,
        p_end,
        Curve2d::Arc {
            center,
            radius,
            start_rad,
            end_rad,
        },
    ))
}

fn circumcircle_arc(
    p0: [f64; 2],
    pm: [f64; 2],
    p2: [f64; 2],
) -> Option<([f64; 2], [f64; 2], Curve2d)> {
    let ax = p0[0] - pm[0];
    let ay = p0[1] - pm[1];
    let bx = p2[0] - pm[0];
    let by = p2[1] - pm[1];
    let denom = 2.0 * (ax * by - ay * bx);
    let scale_ref = ax.hypot(ay) * bx.hypot(by);
    if !(scale_ref > 0.0 && scale_ref.is_finite()) || denom.abs() <= COLLINEAR_TOL * scale_ref {
        return None;
    }
    let a2 = ax * ax + ay * ay;
    let b2 = bx * bx + by * by;
    let cx = pm[0] + (a2 * by - b2 * ay) / denom;
    let cy = pm[1] + (ax * b2 - bx * a2) / denom;
    let center = [cx, cy];
    let radius = dist(p0, center);
    if !(radius > DEGENERATE_LEN_TOL && radius.is_finite()) {
        return None;
    }
    let a0 = (p0[1] - cy).atan2(p0[0] - cx);
    let am = (pm[1] - cy).atan2(pm[0] - cx);
    let a2_ang = (p2[1] - cy).atan2(p2[0] - cx);
    let dm = positive_delta(a0, am);
    let d2 = positive_delta(a0, a2_ang);
    let (start_rad, end_rad) = if dm < d2 {
        (a0, a0 + d2)
    } else {
        let rev = std::f64::consts::TAU - d2;
        (a2_ang, a2_ang + rev)
    };
    Some((
        p0,
        p2,
        Curve2d::Arc {
            center,
            radius,
            start_rad,
            end_rad,
        },
    ))
}

fn positive_delta(a0: f64, a1: f64) -> f64 {
    let tau = std::f64::consts::TAU;
    let d = f64::rem_euclid(a1 - a0, tau);
    if d == 0.0 {
        tau
    } else {
        d
    }
}

fn wrap_angle_rad(angle: f64) -> f64 {
    let pi = std::f64::consts::PI;
    let tau = std::f64::consts::TAU;
    let mut a = f64::rem_euclid(angle + pi, tau) - pi;
    if a <= -pi {
        a += tau;
    }
    a
}

pub(crate) fn circle_pt(center: [f64; 2], radius: f64, angle: f64) -> [f64; 2] {
    let point = on_circle(Point2::new(center[0], center[1]), radius, angle);
    [point.u, point.v]
}

fn ellipse_pt(center: [f64; 2], major: [f64; 2], radii: [f64; 2], t: f64) -> [f64; 2] {
    let perp = [-major[1], major[0]];
    let c = radii[0] * t.portable_cos();
    let s = radii[1] * t.portable_sin();
    [
        center[0] + c * major[0] + s * perp[0],
        center[1] + c * major[1] + s * perp[1],
    ]
}

fn dist(a: [f64; 2], b: [f64; 2]) -> f64 {
    (b[0] - a[0]).hypot(b[1] - a[1])
}

fn sub(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

fn add(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] + b[0], a[1] + b[1]]
}

fn mid(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1])]
}

fn scale(v: [f64; 2], s: f64) -> [f64; 2] {
    [v[0] * s, v[1] * s]
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, WorkBudget};

    use crate::records::{RecordHeaderLayout, RecordTree};
    use crate::test_support::build_record;

    fn parse_one(rec_type: u8, payload: &[u8], format_version: u32) -> Shape2d {
        let layout = RecordHeaderLayout::for_format_version(format_version).unwrap();
        let bytes = build_record(layout, rec_type, 1, 0, 0x1000, [1; 16], payload);
        let arena = DecodeArena::new();
        let (ctx, view) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default()).unwrap();
        let work = WorkBudget::new(1024);
        let tree = RecordTree::parse(&ctx, view, layout, &work).unwrap();
        let rec = tree.get(0).unwrap();
        let shape = read_shape_2d(&tree, rec, format_version, &work)
            .unwrap()
            .unwrap();
        ctx.finish_session().unwrap();
        shape
    }

    fn push_yx(out: &mut Vec<u8>, x: f64, y: f64) {
        out.extend_from_slice(&y.to_le_bytes());
        out.extend_from_slice(&x.to_le_bytes());
    }

    #[test]
    fn line_and_locus_decode_y_first() {
        let mut line = vec![0_u8; 0x18];
        push_yx(&mut line, 10.0, 20.0);
        push_yx(&mut line, 40.0, 60.0);
        line.extend_from_slice(&0_u32.to_le_bytes());
        let s = parse_one(kind::LINE, &line, 210);
        assert!(!s.is_closed);
        assert!(!s.segments[0].curve.is_closed());
        assert_eq!(
            s.segments[0].curve,
            Curve2d::Line {
                start: [10.0, 20.0],
                end: [40.0, 60.0]
            }
        );

        let mut locus = vec![0_u8; 0x18];
        push_yx(&mut locus, -5.5, 12.25);
        let p = parse_one(kind::LOCUS, &locus, 203);
        assert_eq!(p.point, Some([-5.5, 12.25]));
    }

    #[test]
    fn rect_normalizes_dir_and_negative_extents() {
        let ab = body_offset_rel(210);
        let mut p = vec![0_u8; ab];
        push_yx(&mut p, 10.0, 5.0);
        // Non-unit direction (length 90) along +Y
        push_yx(&mut p, 0.0, 90.0);
        p.extend_from_slice(&(-20.0_f64).to_le_bytes());
        p.extend_from_slice(&10.0_f64.to_le_bytes());
        let s = parse_one(kind::RECTANGLE, &p, 210);
        assert!(s.is_closed);
        assert_eq!(s.unverified_flags, 0);
        assert!((s.net_signed_area() - 200.0).abs() < 1e-9);
        assert_eq!(s.segments.len(), 4);
        let expected_corners = [[10.0, -15.0], [10.0, 5.0], [0.0, 5.0], [0.0, -15.0]];
        for (i, seg) in s.segments.iter().enumerate() {
            let (st, en) = seg.curve.endpoints().unwrap();
            let ex_s = expected_corners[i];
            let ex_e = expected_corners[(i + 1) % 4];
            assert!(dist(st, ex_s) < 1e-9, "seg {i} start {st:?} != {ex_s:?}");
            assert!(dist(en, ex_e) < 1e-9, "seg {i} end {en:?} != {ex_e:?}");
        }
    }

    #[test]
    fn rounded_rect_reads_corner_height_before_width() {
        let ab = body_offset_rel(210);
        let mut p = vec![0_u8; ab];
        push_yx(&mut p, 0.0, 0.0);
        push_yx(&mut p, 1.0, 0.0);
        p.extend_from_slice(&40.0_f64.to_le_bytes()); // width
        p.extend_from_slice(&20.0_f64.to_le_bytes()); // height
        p.extend_from_slice(&4.0_f64.to_le_bytes()); // corner_h (y-diameter)
        p.extend_from_slice(&8.0_f64.to_le_bytes()); // corner_w (x-diameter)
        let s = parse_one(kind::ROUNDED_RECTANGLE, &p, 210);
        assert!(s.is_closed);
        assert_eq!(s.segments.len(), 8);
        // Expected area: 40*20 - (4*8 - pi*2*4) = 800 - (32 - 8*pi)
        let expected_area = 800.0 - (32.0 - 8.0 * std::f64::consts::PI);
        assert!((s.area() - expected_area).abs() < 1e-6);
        // Every consecutive pair of segments must meet continuously.
        for i in 0..s.segments.len() {
            let (_, e) = s.segments[i].curve.endpoints().unwrap();
            let (st, _) = s.segments[(i + 1) % s.segments.len()]
                .curve
                .endpoints()
                .unwrap();
            assert!(dist(e, st) < 1e-9, "gap at {i}: {e:?} vs {st:?}");
        }
    }

    #[test]
    fn arc_follows_verified_angle_convention() {
        let ab = body_offset_rel(210);
        let r = 10.0_f64;
        let angle_deg = -160.75_f64;
        let sweep_deg = 233.25_f64;
        let s_ang = (90.0 - (angle_deg + sweep_deg)).to_radians();
        let e_ang = (90.0 - angle_deg).to_radians();
        let mut p = vec![0_u8; ab + 4];
        push_yx(&mut p, r * s_ang.cos(), r * s_ang.sin());
        push_yx(&mut p, r * e_ang.cos(), r * e_ang.sin());
        push_yx(&mut p, 0.0, 0.0);
        p.extend_from_slice(&angle_deg.to_le_bytes());
        p.extend_from_slice(&sweep_deg.to_le_bytes());
        p.extend_from_slice(&[0x03, 0x80]);
        let s = parse_one(kind::ARC, &p, 210);
        assert!(!s.is_closed);
        match s.segments[0].curve {
            Curve2d::Arc {
                start_rad, end_rad, ..
            } => {
                let d_sweep = (end_rad - start_rad).to_degrees();
                assert!((d_sweep - sweep_deg).abs() < 1e-9);
                let pt = circle_pt([0.0, 0.0], r, start_rad);
                assert!(dist(pt, [r * s_ang.cos(), r * s_ang.sin()]) < 1e-9);
            }
            other => panic!("expected arc, got {other:?}"),
        }
    }

    #[test]
    fn polyline_k2_uses_aux_control_point_and_k3_k1_bridges_gap() {
        let ab = body_offset_rel(210);
        let mut p = vec![0_u8; ab];
        p.extend_from_slice(&[0, 0]);
        p.extend_from_slice(&4_u16.to_le_bytes());
        let push_v = |out: &mut Vec<u8>, x: f64, y: f64, k: u8, vis: bool, rad: f64, ax: f64| {
            push_yx(out, x, y);
            let fl = ((u32::from(k)) << 8) | if vis { 0x80 } else { 0 };
            out.extend_from_slice(&fl.to_le_bytes());
            out.extend_from_slice(&rad.to_le_bytes());
            out.extend_from_slice(&ax.to_le_bytes());
        };
        // Closed polyline mixing corner (with stale rad), arc fillet (k=3), Bezier (k=1), and cubic (k=2).
        push_v(&mut p, 0.0, 0.0, 0, true, 3.25, 0.0);
        push_v(&mut p, 20.0, 0.0, 3, true, 2.0, 0.0);
        push_v(&mut p, 20.0, 20.0, 1, true, 0.0, 0.0);
        push_v(&mut p, 0.0, 20.0, 2, true, 12.0, -5.0);
        let s = parse_one(kind::POLYLINE, &p, 210);
        assert!(s.is_closed);
        let has_bezier_aux = s.segments.iter().any(|seg| {
            matches!(
                seg.curve,
                Curve2d::QuadBezier { p1, .. } if (p1[0] - (-5.0)).abs() < 1e-9 && (p1[1] - 12.0).abs() < 1e-9
            )
        });
        assert!(has_bezier_aux, "k=2 vertex must use aux control point");
        let has_arc = s
            .segments
            .iter()
            .any(|seg| matches!(seg.curve, Curve2d::Arc { .. }));
        assert!(has_arc, "k=3 vertex must emit an exact arc");
        // Verify exact continuity across every consecutive pair including the k=3 -> k=1 bridge.
        for i in 0..s.segments.len() {
            let (_, e) = s.segments[i].curve.endpoints().unwrap();
            let (st, _) = s.segments[(i + 1) % s.segments.len()]
                .curve
                .endpoints()
                .unwrap();
            assert!(dist(e, st) < 1e-9, "gap at {i}: {e:?} vs {st:?}");
        }
        let bridge_idx = s
            .segments
            .iter()
            .position(|seg| matches!(seg.curve, Curve2d::Arc { .. }))
            .unwrap()
            + 1;
        match s.segments[bridge_idx].curve {
            Curve2d::Line { start, end } => {
                assert!(dist(start, [20.0, 2.0]) < 1e-9, "bridge start {start:?}");
                assert!(dist(end, [20.0, 10.0]) < 1e-9, "bridge end {end:?}");
            }
            other => panic!("expected k=3 -> k=1 bridge line, got {other:?}"),
        }
        for seg in &s.segments {
            assert!(seg.curve.to_planar_curve().is_some());
            assert!(seg.curve.to_drawing_curve().is_some());
            assert!(seg.curve.to_inline_curve_3d(0.0).is_some());
        }
    }

    #[test]
    fn polyline_corner_ignores_nan_in_unused_aux_fields() {
        let ab = body_offset_rel(195);
        let mut p = vec![0_u8; ab];
        p.extend_from_slice(&[0, 0]);
        p.extend_from_slice(&3_u16.to_le_bytes());
        let push_v = |out: &mut Vec<u8>, x: f64, y: f64, rad: f64, ax: f64| {
            push_yx(out, x, y);
            out.extend_from_slice(&0x80_u32.to_le_bytes());
            out.extend_from_slice(&rad.to_le_bytes());
            out.extend_from_slice(&ax.to_le_bytes());
        };
        push_v(&mut p, 0.0, 0.0, 0.0, f64::NAN);
        push_v(&mut p, 10.0, 0.0, f64::NAN, 0.0);
        push_v(&mut p, 10.0, 10.0, 0.0, f64::INFINITY);
        let s = parse_one(kind::POLYLINE, &p, 195);
        assert!(s.is_closed);
        assert_eq!(s.segments.len(), 3);
    }

    #[test]
    fn polyline_open_b1_and_two_vertex_stay_open_and_flag_unverified() {
        let ab = body_offset_rel(210);
        let push_v =
            |out: &mut Vec<u8>, x: f64, y: f64, k: u8, flags_lo: u32, rad: f64, ax: f64| {
                push_yx(out, x, y);
                let fl = (u32::from(k) << 8) | flags_lo;
                out.extend_from_slice(&fl.to_le_bytes());
                out.extend_from_slice(&rad.to_le_bytes());
                out.extend_from_slice(&ax.to_le_bytes());
            };

        let mut two_b1 = vec![0_u8; ab];
        two_b1.extend_from_slice(&[0, 1]);
        two_b1.extend_from_slice(&2_u16.to_le_bytes());
        push_v(&mut two_b1, 0.0, 0.0, 0, 0x80, 0.0, 0.0);
        push_v(&mut two_b1, 15.0, 0.0, 0, 0x00, 0.0, 0.0);
        let s = parse_one(kind::POLYLINE, &two_b1, 210);
        assert!(!s.is_closed);
        assert_eq!(s.segments.len(), 1);
        assert_eq!(
            s.segments[0].curve,
            Curve2d::Line {
                start: [0.0, 0.0],
                end: [15.0, 0.0]
            }
        );
        assert_ne!(s.unverified_flags & UNVERIFIED_PLINE_B1_OPEN, 0);

        let mut four_alt = vec![0_u8; ab];
        four_alt.extend_from_slice(&[0, 1]);
        four_alt.extend_from_slice(&4_u16.to_le_bytes());
        push_v(&mut four_alt, 0.0, 0.0, 0, 0xc0, 0.0, 0.0);
        push_v(&mut four_alt, 10.0, 0.0, 0, 0x00, 0.0, 0.0);
        push_v(&mut four_alt, 20.0, 0.0, 0, 0x80, 0.0, 0.0);
        push_v(&mut four_alt, 30.0, 0.0, 0, 0x00, 0.0, 0.0);
        let s_alt = parse_one(kind::POLYLINE, &four_alt, 210);
        assert!(!s_alt.is_closed);
        assert_eq!(s_alt.segments.len(), 3);
        assert_ne!(s_alt.unverified_flags & UNVERIFIED_PLINE_B1_OPEN, 0);
        assert_ne!(s_alt.unverified_flags & UNVERIFIED_PLINE_FLAG_040, 0);

        let mut two_vis = vec![0_u8; ab];
        two_vis.extend_from_slice(&[0, 0]);
        two_vis.extend_from_slice(&2_u16.to_le_bytes());
        push_v(&mut two_vis, 0.0, 0.0, 0, 0x80, 0.0, 0.0);
        push_v(&mut two_vis, 5.0, 0.0, 0, 0x80, 0.0, 0.0);
        let s_tv = parse_one(kind::POLYLINE, &two_vis, 210);
        assert!(!s_tv.is_closed);
        assert_eq!(s_tv.segments.len(), 1);
        assert_ne!(s_tv.unverified_flags & UNVERIFIED_PLINE_CNT2_LAST_VIS, 0);
    }

    #[test]
    fn polyline_k4_collinear_bridges_line_and_small_arc_stays_arc() {
        let ab = body_offset_rel(210);
        let push_v = |out: &mut Vec<u8>, x: f64, y: f64, k: u8, vis: bool, rad: f64, ax: f64| {
            push_yx(out, x, y);
            let fl = (u32::from(k) << 8) | if vis { 0x80 } else { 0 };
            out.extend_from_slice(&fl.to_le_bytes());
            out.extend_from_slice(&rad.to_le_bytes());
            out.extend_from_slice(&ax.to_le_bytes());
        };

        let mut collinear = vec![0_u8; ab];
        collinear.extend_from_slice(&[0, 0]);
        collinear.extend_from_slice(&3_u16.to_le_bytes());
        push_v(&mut collinear, 0.0, 0.0, 0, true, 0.0, 0.0);
        push_v(&mut collinear, 5.0, 0.0, 4, true, 0.0, 0.0);
        push_v(&mut collinear, 10.0, 0.0, 0, false, 0.0, 0.0);
        let s = parse_one(kind::POLYLINE, &collinear, 210);
        assert_eq!(s.segments.len(), 1);
        assert_eq!(
            s.segments[0].curve,
            Curve2d::Line {
                start: [0.0, 0.0],
                end: [10.0, 0.0]
            }
        );

        let mut tiny_arc = vec![0_u8; ab];
        tiny_arc.extend_from_slice(&[0, 0]);
        tiny_arc.extend_from_slice(&3_u16.to_le_bytes());
        push_v(&mut tiny_arc, 0.0, 0.0, 0, true, 0.0, 0.0);
        push_v(&mut tiny_arc, 0.001, 0.001, 4, true, 0.0, 0.0);
        push_v(&mut tiny_arc, 0.002, 0.0, 0, false, 0.0, 0.0);
        let s_tiny = parse_one(kind::POLYLINE, &tiny_arc, 210);
        assert_eq!(s_tiny.segments.len(), 1);
        assert!(
            matches!(s_tiny.segments[0].curve, Curve2d::Arc { radius, .. } if (radius - 0.001).abs() < 1e-9)
        );
    }

    #[test]
    fn polyline_ignores_nonfinite_unused_radius_on_corner_only() {
        let ab = body_offset_rel(210);
        let layout = RecordHeaderLayout::for_format_version(210).unwrap();
        let make = |k: u8, rad: f64, ax: f64| {
            let mut p = vec![0_u8; ab];
            p.extend_from_slice(&[0, 0]);
            p.extend_from_slice(&2_u16.to_le_bytes());
            push_yx(&mut p, 0.0, 0.0);
            p.extend_from_slice(&(u32::from(k) << 8 | 0x80).to_le_bytes());
            p.extend_from_slice(&rad.to_le_bytes());
            p.extend_from_slice(&ax.to_le_bytes());
            push_yx(&mut p, 10.0, 0.0);
            p.extend_from_slice(&0_u32.to_le_bytes());
            p.extend_from_slice(&0.0_f64.to_le_bytes());
            p.extend_from_slice(&0.0_f64.to_le_bytes());
            let bytes = build_record(layout, kind::POLYLINE, 1, 0, 0x1000, [1; 16], &p);
            let arena = DecodeArena::new();
            let (ctx, view) =
                DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default()).unwrap();
            let work = WorkBudget::new(1024);
            let tree = RecordTree::parse(&ctx, view, layout, &work).unwrap();
            let res = read_shape_2d(&tree, tree.get(0).unwrap(), 210, &work);
            ctx.finish_session().unwrap();
            res
        };
        assert!(make(0, f64::NAN, f64::INFINITY).unwrap().is_some());
        assert_eq!(make(3, f64::NAN, 0.0), Err(ShapeError::NonFinite));
        assert_eq!(make(2, 0.0, f64::NAN), Err(ShapeError::NonFinite));
    }

    #[test]
    fn polygon_flag_gt1_and_arc_negative_sweep_set_unverified_flags() {
        let ab = body_offset_rel(210);
        let mut poly = vec![0_u8; ab];
        poly.extend_from_slice(&[0, 20]);
        poly.extend_from_slice(&2_u16.to_le_bytes());
        push_yx(&mut poly, 0.0, 0.0);
        push_yx(&mut poly, 5.0, 0.0);
        let sp = parse_one(kind::POLYGON, &poly, 210);
        assert!(!sp.is_closed);
        assert_ne!(sp.unverified_flags & UNVERIFIED_POLY_FLAG_GT1, 0);

        let r = 10.0_f64;
        let angle_deg = 0.0_f64;
        let sweep_deg = -90.0_f64;
        let mut arc = vec![0_u8; ab + 4];
        push_yx(&mut arc, 0.0, r);
        push_yx(&mut arc, -r, 0.0);
        push_yx(&mut arc, 0.0, 0.0);
        arc.extend_from_slice(&angle_deg.to_le_bytes());
        arc.extend_from_slice(&sweep_deg.to_le_bytes());
        arc.extend_from_slice(&[0x03, 0x80]);
        let sa = parse_one(kind::ARC, &arc, 210);
        assert_ne!(sa.unverified_flags & UNVERIFIED_ARC_NEG_SWEEP, 0);
    }
}
