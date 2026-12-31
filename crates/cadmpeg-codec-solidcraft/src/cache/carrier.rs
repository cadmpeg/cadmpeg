// SPDX-License-Identifier: Apache-2.0
//! Neutral carriers of native B-rep curves, surfaces, and pcurves.
//!
//! The analytic kinds share the neutral parameterizations: a frame's x axis
//! is the reference direction and x × y the axis, the angle runs about the
//! axis, and a plane's v direction is its normal × u. So a cylinder, cone,
//! sphere, or torus face keeps its pcurves as they are (a torus shifts v by
//! its tube start), and a plane face maps them by the linear map from its
//! stored axes to its orthonormal frame. A line becomes a unit-speed line,
//! and its interval the arc lengths of its vertices.
//!
//! A circle, ellipse, or line edge that carries a NURBS form has its
//! interval in that form's parameter: its neutral interval is the angles, or
//! arc lengths, of its vertices, in the turning sense that the form's middle
//! point shows. An analytic face that carries a NURBS form has its loops in
//! that form's (u, v): the face keeps its analytic carrier, its pcurves are
//! omitted, and its sense compares the form's normal with the carrier's.

use cadmpeg_ir::math::array::cross;
use std::convert::Infallible;
use std::f64::consts::TAU;

use cadmpeg_ir::eval::edge_range::{arc_runs_forward, canonical_conic_range, seam_allowance};
use cadmpeg_ir::eval::fraction_agreement::agree_at_fractions;
use cadmpeg_ir::eval::SpanBasis;
use cadmpeg_ir::geometry::analytic::{
    CircleCurve, ConeSurface, CylinderSurface, EllipseCurve, LineCurve, PlaneSurface,
    SphereSurface, TorusSurface,
};
use cadmpeg_ir::geometry::nurbs::{
    index_knots, NurbsCurve, NurbsPoleGrid, NurbsPoles3, NurbsSurface, NurbsSurfaceAxis,
};
use cadmpeg_ir::geometry::pcurve::{
    PcurveGeometry, PcurveNurbs, PcurveNurbsPoles, PolarPcurveNurbs,
};
use cadmpeg_ir::geometry::revolved::RevolvedForm;
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{FinitePoint2, IncreasingParameterInterval};
use cadmpeg_lower::parameter_line::ParameterLine;

use super::brep::{Curve, Curve2, Edge, Face, Frame, Surface};
use crate::loss::SolidcraftLossCode;

pub(super) type V3 = [f64; 3];

const DIFFERENCE_STEP: f64 = 1.0e-6;
const ANALYTIC_PCURVE_FIT_TOLERANCE: f64 = 1.0e-5;
const ANALYTIC_PCURVE_AXIS_EPSILON: f64 = 1.0e-9;
const ANALYTIC_PCURVE_RADIAL_FLOOR: f64 = 1.0e-6;
const SEAM_SNAP_TOLERANCE: f64 = 1.0e-10;
const SEAM_DEDUP_EPSILON: f64 = 1.0e-12;
const SEAM_BISECTION_EPSILON: f64 = 1.0e-13;
// resource-cap: MAX_POLAR_PIECES = 2
const MAX_POLAR_PIECES: usize = 32;

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scale(a: V3, factor: f64) -> V3 {
    [a[0] * factor, a[1] * factor, a[2] * factor]
}

fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn norm(a: V3) -> f64 {
    dot(a, a).sqrt()
}

fn unit(a: V3) -> Option<V3> {
    let length = norm(a);
    (length > 0.0 && length.is_finite()).then(|| scale(a, 1.0 / length))
}

fn point(a: V3) -> Point3 {
    Point3::new(a[0], a[1], a[2])
}

fn vector(a: V3) -> Vector3 {
    Vector3::new(a[0], a[1], a[2])
}

fn frame_axis(frame: &Frame) -> V3 {
    cross(frame.x_axis, frame.y_axis)
}

fn angle(offset: V3, reference: V3, transverse: V3, radii: [f64; 2]) -> f64 {
    cadmpeg_ir::numeric::planar::planar_angle_turn(
        dot(offset, reference) / radii[0],
        dot(offset, transverse) / radii[1],
    )
}

fn projected([x, y, z, weight]: [f64; 4]) -> Option<V3> {
    (weight != 0.0).then(|| [x / weight, y / weight, z / weight])
}

fn curve_point(curve: &Curve, t: f64) -> Option<V3> {
    match curve {
        Curve::Spline { knots, points } => {
            SpanBasis::at(knots, points.len(), t)?.blend(|pole| points.get(pole).copied())
        }
        Curve::RationalSpline { knots, homogeneous } => projected(
            SpanBasis::at(knots, homogeneous.len(), t)?
                .blend(|pole| homogeneous.get(pole).copied())?,
        ),
        _ => None,
    }
}

fn blended<const D: usize>(
    [u_knots, v_knots]: [&[f64]; 2],
    rows: &[Vec<[f64; D]>],
    [u, v]: [f64; 2],
) -> Option<[f64; D]> {
    let u_basis = SpanBasis::at(u_knots, rows.len(), u)?;
    let v_basis = SpanBasis::at(v_knots, rows.first()?.len(), v)?;
    u_basis.blend(|row| {
        let row = rows.get(row)?;
        v_basis.blend(|pole| row.get(pole).copied())
    })
}

fn surface_point(surface: &Surface, u: f64, v: f64) -> Option<V3> {
    match surface {
        Surface::Spline {
            u_knots,
            v_knots,
            points,
        } => blended([u_knots, v_knots], points, [u, v]),
        Surface::RationalSpline {
            u_knots,
            v_knots,
            homogeneous,
        } => projected(blended([u_knots, v_knots], homogeneous, [u, v])?),
        _ => None,
    }
}

fn surface_normal(surface: &Surface, [u, v]: [f64; 2], steps: [f64; 2]) -> Option<(V3, V3)> {
    let at = |u, v| surface_point(surface, u, v);
    let du = sub(at(u + steps[0], v)?, at(u - steps[0], v)?);
    let dv = sub(at(u, v + steps[1])?, at(u, v - steps[1])?);
    Some((at(u, v)?, cross(du, dv)))
}

pub(super) struct CurveCarrier {
    pub(super) geometry: SolvedCurveGeometry,
    pub(super) interval: [f64; 2],
    pub(super) approximated: bool,
}

pub(super) type Refusal = &'static str;

fn nurbs_curve(curve: &Curve) -> Result<SolvedCurveGeometry, Refusal> {
    let (knots, points, weights) = match curve {
        Curve::Spline { knots, points } => (
            knots.clone(),
            points.iter().copied().map(point).collect::<Vec<_>>(),
            None,
        ),
        Curve::RationalSpline { knots, homogeneous } => {
            let mut points = Vec::with_capacity(homogeneous.len());
            let mut weights = Vec::with_capacity(homogeneous.len());
            for row in homogeneous {
                if row[3] == 0.0 {
                    return Err("a rational spline pole has weight zero");
                }
                points.push(Point3::new(
                    row[0] / row[3],
                    row[1] / row[3],
                    row[2] / row[3],
                ));
                weights.push(row[3]);
            }
            (knots.clone(), points, Some(weights))
        }
        Curve::Polyline { points } => {
            let count = points.len();
            if count < 2 {
                return Err("a polyline has fewer than two points");
            }
            // Segment i spans [i, i + 1].
            let knots = index_knots(count);
            (knots, points.iter().copied().map(point).collect(), None)
        }
        _ => return Err("the curve is not a spline"),
    };
    let degree = points
        .len()
        .checked_add(1)
        .and_then(|min_knots| knots.len().checked_sub(min_knots))
        .and_then(|degree| u32::try_from(degree).ok())
        .ok_or("a spline has more control points than its knots allow")?;
    let poles =
        NurbsPoles3::from_lanes(points, weights).map_err(|_| "a spline pole is not admitted")?;
    NurbsCurve::new(degree, knots, poles, false)
        .map(SolvedCurveGeometry::Nurbs)
        .map_err(|_| "a spline is not an admitted NURBS curve")
}

pub(super) fn edge_carrier(
    edge: &Edge,
    ends: [V3; 2],
    closed: bool,
) -> Result<CurveCarrier, Refusal> {
    let form = edge
        .nurbs
        .as_ref()
        .filter(|form| matches!(form, Curve::Spline { .. } | Curve::RationalSpline { .. }));
    let middle =
        || form.and_then(|form| curve_point(form, 0.5 * (edge.interval[0] + edge.interval[1])));
    let carrier = |geometry, interval| CurveCarrier {
        geometry,
        interval,
        approximated: false,
    };
    let conic = |geometry, interval| {
        canonical_conic_range(interval, seam_allowance(IncreasingParameterInterval::TURN))
            .map(|interval| carrier(geometry, interval))
            .ok_or("a conic edge has no finite angle range")
    };
    match &edge.curve {
        Curve::Line { start, end } => {
            let direction = unit(sub(*end, *start)).ok_or("a line has equal ends")?;
            let interval = [
                dot(sub(ends[0], *start), direction),
                dot(sub(ends[1], *start), direction),
            ];
            let line = LineCurve::try_new(point(*start), vector(direction))?;
            Ok(carrier(SolvedCurveGeometry::Line(line), interval))
        }
        Curve::Circle { frame, radius } => {
            let axis = frame_axis(frame);
            if form.is_none() {
                let circle = CircleCurve::try_new(
                    point(frame.origin),
                    vector(axis),
                    vector(frame.x_axis),
                    *radius,
                )?;
                return conic(SolvedCurveGeometry::Circle(circle), edge.interval);
            }
            let middle = middle().ok_or("a circle's NURBS form does not evaluate")?;
            let reference =
                unit(sub(ends[0], frame.origin)).ok_or("a circle edge starts at its centre")?;
            let plane = Turn {
                axis,
                reference,
                centre: frame.origin,
                radii: [*radius; 2],
            };
            let (axis, sweep) = plane
                .through(0.0, middle, ends[1], closed)
                .ok_or("a circle edge's middle point is off its plane")?;
            let circle = CircleCurve::try_new(
                point(frame.origin),
                vector(axis),
                vector(reference),
                *radius,
            )?;
            conic(SolvedCurveGeometry::Circle(circle), [0.0, sweep])
        }
        Curve::Ellipse { frame, radii } => {
            let axis = frame_axis(frame);
            let (ellipse, shift) = EllipseCurve::try_from_semiaxes(
                point(frame.origin),
                vector(axis),
                vector(frame.x_axis),
                *radii,
            )?;
            if form.is_none() {
                return conic(
                    SolvedCurveGeometry::Ellipse(ellipse),
                    edge.interval.map(|end| end + shift),
                );
            }
            let middle = middle().ok_or("an ellipse's NURBS form does not evaluate")?;
            let major: V3 = (*ellipse.frame().reference().as_raw()).into();
            let radii = [ellipse.major_radius().get(), ellipse.minor_radius().get()];
            let start = angle(sub(ends[0], frame.origin), major, cross(axis, major), radii);
            let plane = Turn {
                axis,
                reference: major,
                centre: frame.origin,
                radii,
            };
            let (axis, sweep) = plane
                .through(start, middle, ends[1], closed)
                .ok_or("an ellipse edge's middle point is off its plane")?;
            let start = angle(sub(ends[0], frame.origin), major, cross(axis, major), radii);
            let ellipse = EllipseCurve::try_new(
                point(frame.origin),
                vector(axis),
                vector(major),
                radii[0],
                radii[1],
            )?;
            conic(
                SolvedCurveGeometry::Ellipse(ellipse),
                [start, start + sweep],
            )
        }
        Curve::Polyline { .. } | Curve::Spline { .. } | Curve::RationalSpline { .. } => {
            Ok(carrier(nurbs_curve(&edge.curve)?, edge.interval))
        }
        Curve::SurfaceIntersection { leader, .. } => match leader.as_ref() {
            Curve::Polyline { .. } | Curve::Spline { .. } | Curve::RationalSpline { .. } => {
                Ok(CurveCarrier {
                    geometry: nurbs_curve(leader)?,
                    interval: edge.interval,
                    approximated: true,
                })
            }
            _ => Err("a surface intersection's leader is not a spline or polyline"),
        },
    }
}

struct Turn {
    axis: V3,
    reference: V3,
    centre: V3,
    radii: [f64; 2],
}

impl Turn {
    /// The axis and sweep of the turn from angle `start` through `middle`
    /// to `end`: the axis is this plane's or its reverse, whichever the turn
    /// runs counterclockwise about.
    fn through(&self, start: f64, middle: V3, end: V3, closed: bool) -> Option<(V3, f64)> {
        // A full turn makes `arc_runs_forward` see a sweep of zero.
        const SLACK: f64 = 1.0e-12;
        let axis = unit(self.axis)?;
        let transverse = cross(axis, self.reference);
        let relative = |p: V3| {
            cadmpeg_ir::numeric::planar::wrap_angle_tau(
                angle(sub(p, self.centre), self.reference, transverse, self.radii) - start,
            )
        };
        let middle_turn = relative(middle);
        let mut end_turn = relative(end);
        let full = closed || end_turn == 0.0;
        if full {
            end_turn = TAU;
        }
        let forward = if full {
            (middle_turn > SLACK && middle_turn < TAU - SLACK).then_some(true)
        } else {
            arc_runs_forward(0.0, end_turn, middle_turn, SLACK)
        };
        match forward {
            Some(true) => Some((axis, end_turn)),
            Some(false) => {
                let sweep = TAU - end_turn;
                (sweep > 0.0).then_some((scale(axis, -1.0), sweep))
            }
            None => None,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) enum Transfer {
    Map([[f64; 2]; 2], [f64; 2]),
    Omit,
}

const IDENTITY: Transfer = Transfer::Map([[1.0, 0.0], [0.0, 1.0]], [0.0, 0.0]);

pub(super) struct SurfaceCarrier {
    pub(super) geometry: SolvedSurfaceGeometry,
    pub(super) transfer: Transfer,
    pub(super) agrees: bool,
    pub(super) reduced: Option<SolidcraftLossCode>,
}

fn nurbs_surface(surface: &Surface) -> Result<SolvedSurfaceGeometry, Refusal> {
    let (u_knots, v_knots, rows, weights) = match surface {
        Surface::Spline {
            u_knots,
            v_knots,
            points,
        } => (
            u_knots.clone(),
            v_knots.clone(),
            points
                .iter()
                .map(|row| row.iter().copied().map(point).collect::<Vec<_>>())
                .collect::<Vec<_>>(),
            None,
        ),
        Surface::RationalSpline {
            u_knots,
            v_knots,
            homogeneous,
        } => {
            let mut rows = Vec::with_capacity(homogeneous.len());
            let mut weights = Vec::with_capacity(homogeneous.len());
            for row in homogeneous {
                let mut points = Vec::with_capacity(row.len());
                let mut lane = Vec::with_capacity(row.len());
                for pole in row {
                    if pole[3] == 0.0 {
                        return Err("a rational spline pole has weight zero");
                    }
                    points.push(Point3::new(
                        pole[0] / pole[3],
                        pole[1] / pole[3],
                        pole[2] / pole[3],
                    ));
                    lane.push(pole[3]);
                }
                rows.push(points);
                weights.push(lane);
            }
            (u_knots.clone(), v_knots.clone(), rows, Some(weights))
        }
        _ => return Err("the surface is not a spline"),
    };
    let columns = rows.first().map_or(0, Vec::len);
    let degree = |knots: &[f64], count: usize| {
        count
            .checked_add(1)
            .and_then(|min_knots| knots.len().checked_sub(min_knots))
            .and_then(|degree| u32::try_from(degree).ok())
            .ok_or("a spline surface has more control points than its knots allow")
    };
    let u = NurbsSurfaceAxis::new(degree(&u_knots, rows.len())?, u_knots, false);
    let v = NurbsSurfaceAxis::new(degree(&v_knots, columns)?, v_knots, false);
    let poles = NurbsPoleGrid::from_lanes(rows, weights)
        .map_err(|_| "a spline surface pole is not admitted")?;
    NurbsSurface::new(u, v, poles, false)
        .map(SolvedSurfaceGeometry::Nurbs)
        .map_err(|_| "a spline surface is not an admitted NURBS surface")
}

/// The normal `∂u × ∂v` of an analytic carrier at one of its points. It turns
/// from the outward side where a parameter circle has a negative radius.
fn parametric_normal(surface: &SolvedSurfaceGeometry, at: V3) -> Option<V3> {
    let outward: V3 = (*surface.normal_at(point(at))?.as_raw()).into();
    let inward = match surface {
        SolvedSurfaceGeometry::Sphere(sphere) => sphere.radius().get() < 0.0,
        SolvedSurfaceGeometry::Torus(torus) => {
            let offset = sub(at, torus.center().get().into());
            let height = dot(offset, (*torus.frame().axis().as_raw()).into());
            let across = (dot(offset, offset) - height * height).max(0.0).sqrt();
            let (major, minor) = (torus.major_radius().get(), torus.minor_radius().get().abs());
            let off = |centre: f64| ((across - centre).portable_hypot(height) - minor).abs();
            minor > major && off(-major) < off(major)
        }
        _ => false,
    };
    Some(scale(outward, if inward { -1.0 } else { 1.0 }))
}

fn form_agrees(
    surface: &SolvedSurfaceGeometry,
    form: &Surface,
    domain: [[f64; 2]; 2],
) -> Option<bool> {
    let steps = [
        DIFFERENCE_STEP * (domain[0][1] - domain[0][0]).abs().max(1.0),
        DIFFERENCE_STEP * (domain[1][1] - domain[1][0]).abs().max(1.0),
    ];
    let mut votes = 0_i32;
    for [a, b] in [
        [0.5, 0.5],
        [0.25, 0.25],
        [0.75, 0.25],
        [0.25, 0.75],
        [0.75, 0.75],
    ] {
        let u = domain[0][0] + a * (domain[0][1] - domain[0][0]);
        let v = domain[1][0] + b * (domain[1][1] - domain[1][0]);
        let Some((at, normal)) = surface_normal(form, [u, v], steps) else {
            continue;
        };
        let Some(analytic) = parametric_normal(surface, at) else {
            continue;
        };
        let agreement = dot(normal, analytic);
        if agreement > 0.0 {
            votes = votes.checked_add(1)?;
        } else if agreement < 0.0 {
            votes = votes.checked_sub(1)?;
        }
    }
    (votes != 0).then_some(votes > 0)
}

fn plane(origin: V3, u_axis: V3, v_axis: V3) -> Result<SurfaceCarrier, Refusal> {
    let normal = unit(cross(u_axis, v_axis)).ok_or("a plane's axes are parallel")?;
    let reference = unit(u_axis).ok_or("a plane's u axis is zero")?;
    let transverse = cross(normal, reference);
    let geometry = SolvedSurfaceGeometry::Plane(PlaneSurface::try_new(
        point(origin),
        vector(normal),
        vector(reference),
    )?);
    let map = [
        [dot(u_axis, reference), dot(v_axis, reference)],
        [dot(u_axis, transverse), dot(v_axis, transverse)],
    ];
    Ok(SurfaceCarrier {
        geometry,
        transfer: Transfer::Map(map, [0.0, 0.0]),
        agrees: true,
        reduced: None,
    })
}

pub(super) fn face_carrier(face: &Face) -> Result<SurfaceCarrier, Refusal> {
    let analytic = |geometry| SurfaceCarrier {
        geometry,
        transfer: IDENTITY,
        agrees: true,
        reduced: None,
    };
    let reduced = |code| {
        let form = face
            .nurbs
            .as_ref()
            .ok_or("the surface has no neutral form and the face carries no NURBS form")?;
        Ok(SurfaceCarrier {
            reduced: Some(code),
            ..analytic(nurbs_surface(form)?)
        })
    };
    let mut carrier = match &face.surface {
        Surface::Plane {
            origin,
            u_axis,
            v_axis,
        } => plane(*origin, *u_axis, *v_axis)?,
        Surface::PlaneThrough {
            origin,
            u_point,
            v_point,
        } => plane(*origin, sub(*u_point, *origin), sub(*v_point, *origin))?,
        Surface::Cylinder { frame, radius } => {
            analytic(SolvedSurfaceGeometry::Cylinder(CylinderSurface::try_new(
                point(frame.origin),
                vector(frame_axis(frame)),
                vector(frame.x_axis),
                *radius,
            )?))
        }
        Surface::Cone {
            frame,
            radius_at_origin,
            half_angle,
        } => analytic(SolvedSurfaceGeometry::Cone(ConeSurface::try_new(
            point(frame.origin),
            vector(frame_axis(frame)),
            vector(frame.x_axis),
            *radius_at_origin,
            1.0,
            *half_angle,
        )?)),
        Surface::Sphere { frame, radius } => {
            analytic(SolvedSurfaceGeometry::Sphere(SphereSurface::try_new(
                point(frame.origin),
                vector(frame_axis(frame)),
                vector(frame.x_axis),
                *radius,
            )?))
        }
        Surface::Torus {
            frame,
            major_radius,
            minor_radius,
            tube_start,
        } => SurfaceCarrier {
            transfer: Transfer::Map([[1.0, 0.0], [0.0, 1.0]], [0.0, *tube_start]),
            ..analytic(SolvedSurfaceGeometry::Torus(TorusSurface::try_new(
                point(frame.origin),
                vector(frame_axis(frame)),
                vector(frame.x_axis),
                *major_radius,
                *minor_radius,
            )?))
        },
        Surface::Spline { .. } | Surface::RationalSpline { .. } => {
            let mut carrier = analytic(nurbs_surface(&face.surface)?);
            if face.nurbs.is_some() {
                carrier.transfer = Transfer::Omit;
            }
            return Ok(carrier);
        }
        Surface::BallPatch { .. } => return reduced(SolidcraftLossCode::BallPatchReduced),
        Surface::Blend { .. } => return reduced(SolidcraftLossCode::BlendReduced),
        Surface::Sweep { .. } => return reduced(SolidcraftLossCode::SweepReduced),
        Surface::PlacedRevolution { .. } => return reduced(SolidcraftLossCode::RevolutionReduced),
    };
    if let Some(form) = &face.nurbs {
        carrier.transfer = Transfer::Omit;
        carrier.agrees = form_agrees(&carrier.geometry, form, face.domain)
            .ok_or("the face's NURBS form gives no normal to compare")?;
    }
    Ok(carrier)
}

fn snap_seam_endpoints(polar: &PolarPcurveNurbs) -> Option<PolarPcurveNurbs> {
    let mut poles = polar.poles();
    let last = poles.len().checked_sub(1)?;
    if last == 0 {
        return None;
    }
    let mut changed = false;
    for index in [0, last] {
        let p = poles[index].radial.get();
        if p.u < 0.0 && p.v.abs() <= SEAM_SNAP_TOLERANCE && p.v != 0.0 {
            poles[index].radial = FinitePoint2::new(Point2::new(p.u, 0.0))?;
            changed = true;
        }
    }
    if !changed {
        return Some(polar.clone());
    }
    let below = poles.iter().any(|pole| pole.radial.get().v < 0.0);
    let above = poles.iter().any(|pole| pole.radial.get().v > 0.0);
    let side = if below && !above { -0.0 } else { 0.0 };
    for pole in &mut poles {
        let p = pole.radial.get();
        if p.v == 0.0 && p.u <= 0.0 {
            pole.radial = FinitePoint2::new(Point2::new(p.u, side))?;
        }
    }
    PolarPcurveNurbs::from_checked_lanes(
        polar.degree(),
        polar.knots().clone(),
        poles,
        polar.weights(),
        polar.periodic(),
    )
    .ok()
}

fn find_seam_splits(
    knots: &[f64],
    [t0, t1]: [f64; 2],
    native_edge_curve: &Curve,
    origin: V3,
    ref_axis: V3,
    trans_axis: V3,
) -> Vec<f64> {
    const SUB_STEPS: u32 = 4;
    let radial_xy = |t: f64| -> Option<(f64, f64)> {
        let rel = sub(curve_point(native_edge_curve, t)?, origin);
        Some((dot(rel, ref_axis), dot(rel, trans_axis)))
    };
    let mut breaks = vec![t0];
    for &k in knots {
        if k > t0 && k < t1 && breaks.last().is_none_or(|&last| k > last) {
            breaks.push(k);
        }
    }
    breaks.push(t1);
    let mut splits: Vec<f64> = Vec::new();
    let dedup_eps = SEAM_DEDUP_EPSILON * (1.0 + t0.abs().max(t1.abs()));
    for span in breaks.windows(2) {
        let [s0, s1] = [span[0], span[1]];
        for step in 0..SUB_STEPS {
            let a = s0 + (f64::from(step) / f64::from(SUB_STEPS)) * (s1 - s0);
            let b = s0 + ((f64::from(step) + 1.0) / f64::from(SUB_STEPS)) * (s1 - s0);
            let (Some((ax, ay)), Some((_, by))) = (radial_xy(a), radial_xy(b)) else {
                continue;
            };
            let crosses = (ay < 0.0 && by > 0.0) || (ay > 0.0 && by < 0.0);
            if !crosses {
                if ay == 0.0
                    && ax < 0.0
                    && a > t0
                    && a < t1
                    && splits.last().is_none_or(|&last| a - last > dedup_eps)
                {
                    splits.push(a);
                }
                continue;
            }
            let (mut lo, mut hi, mut lo_y) = (a, b, ay);
            for _ in 0..64 {
                let mid = 0.5 * (lo + hi);
                if hi - lo <= SEAM_BISECTION_EPSILON * (1.0 + mid.abs()) {
                    break;
                }
                let Some((_, my)) = radial_xy(mid) else {
                    break;
                };
                if my == 0.0 {
                    lo = mid;
                    hi = mid;
                    break;
                }
                if (lo_y < 0.0 && my < 0.0) || (lo_y > 0.0 && my > 0.0) {
                    lo = mid;
                    lo_y = my;
                } else {
                    hi = mid;
                }
            }
            let t_cross = 0.5 * (lo + hi);
            let Some((cx, _)) = radial_xy(t_cross) else {
                continue;
            };
            if cx < 0.0
                && t_cross > t0
                && t_cross < t1
                && splits.last().is_none_or(|&last| t_cross - last > dedup_eps)
            {
                splits.push(t_cross);
            }
        }
    }
    splits
}

/// The parameter line of a parallel or a meridian of a sphere or a torus.
fn circle_on_revolved(
    surface: &SolvedSurfaceGeometry,
    curve: &SolvedCurveGeometry,
    interval: [f64; 2],
) -> Option<Vec<(PcurveGeometry, [f64; 2])>> {
    let [t0, t1] = interval;
    if !matches!(curve, SolvedCurveGeometry::Circle(_))
        || !t0.is_finite()
        || !t1.is_finite()
        || t0 >= t1
    {
        return None;
    }
    let form = RevolvedForm::of(surface)?;
    let (line, departure) = ParameterLine::on_revolved(&form, curve, interval)?;
    if departure.offset >= ANALYTIC_PCURVE_FIT_TOLERANCE
        || departure.radius >= ANALYTIC_PCURVE_FIT_TOLERANCE
    {
        return None;
    }
    let nurbs = line.spline()?;
    Some(vec![(PcurveGeometry::Nurbs { nurbs }, interval)])
}

pub(super) fn analytic_pcurves(
    surface: &SolvedSurfaceGeometry,
    curve: &SolvedCurveGeometry,
    interval: [f64; 2],
    native_edge_curve: &Curve,
) -> Option<Vec<(PcurveGeometry, [f64; 2])>> {
    enum Axial {
        Cylinder(f64),
        Cone { radius: f64, slope: f64 },
    }
    let (origin, ref_axis, trans_axis, axis, axial): (V3, V3, V3, V3, Axial) = match surface {
        SolvedSurfaceGeometry::Cylinder(cylinder) => {
            let axis: V3 = (*cylinder.frame().axis().as_raw()).into();
            let ref_axis: V3 = (*cylinder.frame().reference().as_raw()).into();
            (
                cylinder.origin().get().into(),
                ref_axis,
                cross(axis, ref_axis),
                axis,
                Axial::Cylinder(cylinder.radius().get()),
            )
        }
        SolvedSurfaceGeometry::Cone(cone) => {
            let axis: V3 = (*cone.frame().axis().as_raw()).into();
            let ref_axis: V3 = (*cone.frame().reference().as_raw()).into();
            (
                cone.origin().get().into(),
                ref_axis,
                cross(axis, ref_axis),
                axis,
                Axial::Cone {
                    radius: cone.radius().get(),
                    slope: cone.half_angle().get().portable_tan(),
                },
            )
        }
        SolvedSurfaceGeometry::Sphere(_) | SolvedSurfaceGeometry::Torus(_) => {
            return circle_on_revolved(surface, curve, interval);
        }
        _ => return None,
    };
    let [t0, t1] = interval;
    if !t0.is_finite() || !t1.is_finite() || t0 >= t1 {
        return None;
    }
    let radius_at = |v: f64| match axial {
        Axial::Cylinder(r) => r,
        Axial::Cone { radius, slope } => radius + v * slope,
    };
    let eval_surface = |u: f64, v: f64| -> V3 {
        let radius = radius_at(v);
        let (cu, su) = (u.portable_cos(), u.portable_sin());
        [
            origin[0] + v * axis[0] + radius * (cu * ref_axis[0] + su * trans_axis[0]),
            origin[1] + v * axis[1] + radius * (cu * ref_axis[1] + su * trans_axis[1]),
            origin[2] + v * axis[2] + radius * (cu * ref_axis[2] + su * trans_axis[2]),
        ]
    };
    let angle_of = |pt: V3| -> Option<(f64, f64)> {
        let rel = sub(pt, origin);
        let px = dot(rel, ref_axis);
        let py = dot(rel, trans_axis);
        let rad = px.hypot(py);
        if rad <= ANALYTIC_PCURVE_RADIAL_FLOOR {
            return None;
        }
        let mut angle = py.portable_atan2(px);
        if angle < 0.0 {
            angle += TAU;
        }
        Some((angle, rad))
    };
    let linear_pcurve = |p0: Point2, p1: Point2| -> Option<PcurveGeometry> {
        let poles = PcurveNurbsPoles::from_lanes(vec![p0, p1], None).ok()?;
        PcurveNurbs::new(1, vec![t0, t0, t1, t1], poles, false)
            .ok()
            .map(|nurbs| PcurveGeometry::Nurbs { nurbs })
    };
    let eval_edge: Option<[V3; 3]> = match curve {
        SolvedCurveGeometry::Line(line) => {
            let lo: V3 = line.origin().get().into();
            let ld: V3 = (*line.direction().as_raw()).into();
            let eval = |t: f64| [lo[0] + t * ld[0], lo[1] + t * ld[1], lo[2] + t * ld[2]];
            Some([eval(t0), eval(0.5 * (t0 + t1)), eval(t1)])
        }
        SolvedCurveGeometry::Nurbs(_) => match native_edge_curve {
            Curve::Spline { knots, points }
                if points.len() == 2
                    && knots.len() == 4
                    && knots[0] == knots[1]
                    && knots[2] == knots[3]
                    && knots[2] > knots[0] =>
            {
                let [k0, k1] = [knots[0], knots[2]];
                let span = k1 - k0;
                let [start, end] = [points[0], points[1]];
                let eval = |param: f64| {
                    let frac = (param - k0) / span;
                    [
                        start[0] + frac * (end[0] - start[0]),
                        start[1] + frac * (end[1] - start[1]),
                        start[2] + frac * (end[2] - start[2]),
                    ]
                };
                Some([eval(t0), eval(0.5 * (t0 + t1)), eval(t1)])
            }
            _ => None,
        },
        _ => None,
    };
    if let Some([p0, pm, p1]) = eval_edge {
        let u0 = [p0, pm, p1]
            .into_iter()
            .filter_map(angle_of)
            .max_by(|first, second| first.1.total_cmp(&second.1))?
            .0;
        let v0 = dot(sub(p0, origin), axis);
        let v1 = dot(sub(p1, origin), axis);
        for (sample, height) in [(p0, v0), (pm, 0.5 * (v0 + v1)), (p1, v1)] {
            if norm(sub(eval_surface(u0, height), sample)) >= ANALYTIC_PCURVE_FIT_TOLERANCE {
                return None;
            }
        }
        return linear_pcurve(Point2::new(u0, v0), Point2::new(u0, v1))
            .map(|geometry| vec![(geometry, interval)]);
    }
    if let SolvedCurveGeometry::Circle(circle) = curve {
        let c_origin: V3 = circle.center().get().into();
        let c_z: V3 = (*circle.frame().axis().as_raw()).into();
        let c_x: V3 = (*circle.frame().reference().as_raw()).into();
        let c_y = cross(c_z, c_x);
        let c_r = circle.radius().get();
        let axis_dot = dot(c_z, axis);
        if axis_dot.abs() > 1.0 - ANALYTIC_PCURVE_AXIS_EPSILON {
            let sign = if axis_dot >= 0.0 { 1.0 } else { -1.0 };
            let delta = sub(c_origin, origin);
            let v0 = dot(delta, axis);
            let perp = sub(delta, scale(axis, v0));
            let expected_r = radius_at(v0);
            if norm(perp) < ANALYTIC_PCURVE_FIT_TOLERANCE
                && expected_r > ANALYTIC_PCURVE_RADIAL_FLOOR
                && (c_r - expected_r).abs() < ANALYTIC_PCURVE_FIT_TOLERANCE
            {
                let eval_edge = |param: f64| -> V3 {
                    let (ct, st) = (param.portable_cos(), param.portable_sin());
                    [
                        c_origin[0] + c_r * (ct * c_x[0] + st * c_y[0]),
                        c_origin[1] + c_r * (ct * c_x[1] + st * c_y[1]),
                        c_origin[2] + c_r * (ct * c_x[2] + st * c_y[2]),
                    ]
                };
                let (u0, _) = angle_of(eval_edge(t0))?;
                let u1 = u0 + sign * (t1 - t0);
                let fits = agree_at_fractions(
                    |frac| {
                        let angle = u0 + sign * frac * (t1 - t0);
                        Ok::<_, Infallible>(Some(point(eval_surface(angle, v0))))
                    },
                    |frac| Ok(Some(point(eval_edge(t0 + frac * (t1 - t0))))),
                    ANALYTIC_PCURVE_FIT_TOLERANCE,
                );
                if fits == Ok(Some(true)) {
                    return linear_pcurve(Point2::new(u0, v0), Point2::new(u1, v0))
                        .map(|geometry| vec![(geometry, interval)]);
                }
            }
        }
        return None;
    }
    let form = RevolvedForm::of(surface)?;
    match curve {
        SolvedCurveGeometry::Ellipse(ellipse) => {
            let image = form.image(curve, t0)?;
            if image.departure.offset >= ANALYTIC_PCURVE_FIT_TOLERANCE
                || image.departure.radius >= ANALYTIC_PCURVE_FIT_TOLERANCE
                || image.departure.tilt >= ANALYTIC_PCURVE_FIT_TOLERANCE
            {
                return None;
            }
            let PcurveGeometry::PolarHarmonic(harmonic) = &image.pcurve else {
                return None;
            };
            let rc = harmonic.radial_center().get();
            let rcos = harmonic.radial_cos().get();
            let rsin = harmonic.radial_sin().get();
            let ao = harmonic.axial_origin().get();
            let acos = harmonic.axial_cos().get();
            let asin = harmonic.axial_sin().get();
            let e_origin: V3 = ellipse.center().get().into();
            let e_x: V3 = (*ellipse.frame().reference().as_raw()).into();
            let e_y = cross((*ellipse.frame().axis().as_raw()).into(), e_x);
            let e_a = ellipse.major_radius().get();
            let e_b = ellipse.minor_radius().get();
            let lifted = |frac: f64| {
                let (ct, st) = {
                    let param = t0 + frac * (t1 - t0);
                    (param.portable_cos(), param.portable_sin())
                };
                let rx = rc.u + rcos.u * ct + rsin.u * st;
                let ry = rc.v + rcos.v * ct + rsin.v * st;
                if rx.portable_hypot(ry) <= ANALYTIC_PCURVE_RADIAL_FLOOR {
                    return Ok::<_, Infallible>(None);
                }
                let u = ry.portable_atan2(rx);
                let v = ao + acos * ct + asin * st;
                Ok(Some(point(eval_surface(u, v))))
            };
            let on_ellipse = |frac: f64| {
                let param = t0 + frac * (t1 - t0);
                let (ct, st) = (param.portable_cos(), param.portable_sin());
                Ok(Some(point([
                    e_origin[0] + e_a * ct * e_x[0] + e_b * st * e_y[0],
                    e_origin[1] + e_a * ct * e_x[1] + e_b * st * e_y[1],
                    e_origin[2] + e_a * ct * e_x[2] + e_b * st * e_y[2],
                ])))
            };
            if agree_at_fractions(lifted, on_ellipse, ANALYTIC_PCURVE_FIT_TOLERANCE)
                != Ok(Some(true))
            {
                return None;
            }
            Some(vec![(image.pcurve, interval)])
        }
        SolvedCurveGeometry::Nurbs(nurbs) => {
            let convex = nurbs
                .weights()
                .is_none_or(|weights| weights.into_iter().all(|w| w.get() > 0.0));
            if !convex {
                return None;
            }
            let fits_piece = |[lo, hi]: [f64; 2]| -> bool {
                let on_edge = |frac: f64| {
                    let param = lo + frac * (hi - lo);
                    Ok::<_, Infallible>(curve_point(native_edge_curve, param).map(point))
                };
                let on_surface = |frac: f64| {
                    let param = lo + frac * (hi - lo);
                    Ok(curve_point(native_edge_curve, param).and_then(|pt| {
                        let (u, _) = angle_of(pt)?;
                        Some(point(eval_surface(u, dot(sub(pt, origin), axis))))
                    }))
                };
                agree_at_fractions(on_edge, on_surface, ANALYTIC_PCURVE_FIT_TOLERANCE)
                    == Ok(Some(true))
            };
            let polar = form.spline_image(nurbs).ok()??;
            if !polar.meets_half_turn() {
                if !fits_piece(interval) {
                    return None;
                }
                return Some(vec![(
                    PcurveGeometry::PolarNurbs { nurbs: polar },
                    interval,
                )]);
            }
            // Split seam-crossing splines into exact seam-free PolarNurbs pieces
            // via curve restriction at the -X half-turn crossings (bisecting any
            // piece whose control polygon still straddles the ray).
            let splits = find_seam_splits(
                nurbs.knots(),
                interval,
                native_edge_curve,
                origin,
                ref_axis,
                trans_axis,
            );
            let mut stack: Vec<[f64; 2]> = Vec::new();
            let mut bounds = Vec::with_capacity(splits.len().checked_add(2)?);
            bounds.push(t0);
            bounds.extend(splits);
            bounds.push(t1);
            for window in bounds.windows(2).rev() {
                stack.push([window[0], window[1]]);
            }
            let mut pieces = Vec::new();
            while let Some([lo, hi]) = stack.pop() {
                if pieces.len() >= MAX_POLAR_PIECES {
                    return None;
                }
                let sub_curve = nurbs.restricted([lo, hi], 0.0).ok()?;
                let raw_polar = form.spline_image(&sub_curve).ok()??;
                let piece_polar = snap_seam_endpoints(&raw_polar)?;
                if piece_polar.meets_half_turn() {
                    let mid = 0.5 * (lo + hi);
                    let projected = pieces.len().checked_add(stack.len())?.checked_add(2)?;
                    if !(lo < mid && mid < hi) || projected > MAX_POLAR_PIECES {
                        return None;
                    }
                    stack.push([mid, hi]);
                    stack.push([lo, mid]);
                    continue;
                }
                if !fits_piece([lo, hi]) {
                    return None;
                }
                pieces.push((PcurveGeometry::PolarNurbs { nurbs: piece_polar }, [lo, hi]));
            }
            (!pieces.is_empty()).then_some(pieces)
        }
        _ => None,
    }
}

pub(super) fn pcurve(
    pcurve: &Curve2,
    map: [[f64; 2]; 2],
    offset: [f64; 2],
) -> Result<PcurveGeometry, Refusal> {
    let mapped = |u: f64, v: f64| {
        Point2::new(
            map[0][0] * u + map[0][1] * v + offset[0],
            map[1][0] * u + map[1][1] * v + offset[1],
        )
    };
    let (knots, points, weights) = match pcurve {
        Curve2::Spline { knots, points } => (
            knots.clone(),
            points
                .iter()
                .map(|p| mapped(p[0], p[1]))
                .collect::<Vec<_>>(),
            None,
        ),
        Curve2::RationalSpline { knots, homogeneous } => {
            let mut points = Vec::with_capacity(homogeneous.len());
            let mut weights = Vec::with_capacity(homogeneous.len());
            for row in homogeneous {
                if row[2] == 0.0 {
                    return Err("a rational pcurve pole has weight zero");
                }
                points.push(mapped(row[0] / row[2], row[1] / row[2]));
                weights.push(row[2]);
            }
            (knots.clone(), points, Some(weights))
        }
    };
    let degree = points
        .len()
        .checked_add(1)
        .and_then(|min_knots| knots.len().checked_sub(min_knots))
        .and_then(|degree| u32::try_from(degree).ok())
        .ok_or("a pcurve has more control points than its knots allow")?;
    let poles = PcurveNurbsPoles::from_lanes(points, weights)
        .map_err(|_| "a pcurve pole is not admitted")?;
    PcurveNurbs::new(degree, knots, poles, false)
        .map(|nurbs| PcurveGeometry::Nurbs { nurbs })
        .map_err(|_| "a pcurve is not an admitted NURBS curve")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn procedural_faces_transfer_their_saved_net() {
        for (surface, expected) in [
            (
                cadmpeg_core::json!({"kind": "blend", "definition": {"offset": {"distance": 2.0, "bound": 0.01, "base": {}, "map": {}}}}),
                SolidcraftLossCode::BlendReduced,
            ),
            (
                cadmpeg_core::json!({"kind": "blend", "definition": {"blend_offset": {"distance": 2.0, "net_bound": 0.01, "blend": {}}}}),
                SolidcraftLossCode::BlendReduced,
            ),
            (
                cadmpeg_core::json!({"kind": "sweep", "definition": {}}),
                SolidcraftLossCode::SweepReduced,
            ),
            (
                cadmpeg_core::json!({"kind": "ball_patch", "center": [0.0, 0.0, 0.0], "radius": 2.0}),
                SolidcraftLossCode::BallPatchReduced,
            ),
            (
                cadmpeg_core::json!({"kind": "placed_revolution", "profile": {},
                    "origin": [0.0, 0.0, 0.0], "axis": [0.0, 0.0, 1.0],
                    "matrix": [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0],
                        [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]], "forward": true}),
                SolidcraftLossCode::RevolutionReduced,
            ),
        ] {
            let face: Face = cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
                "surface": surface,
                "nurbs": {"kind": "spline", "u_knots": [0.0, 0.0, 1.0, 1.0],
                    "v_knots": [0.0, 0.0, 1.0, 1.0],
                    "points": [[[0.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
                               [[1.0, 0.0, 0.0], [1.0, 1.0, 0.0]]]},
                "domain": [[0.0, 1.0], [0.0, 1.0]], "loops": []
            }))
            .unwrap();
            let carrier = face_carrier(&face).unwrap();
            assert!(matches!(carrier.geometry, SolvedSurfaceGeometry::Nurbs(_)));
            assert_eq!(carrier.reduced, Some(expected));
        }
    }

    #[test]
    fn a_parallel_of_a_sphere_has_its_parameter_line() {
        let surface = SolvedSurfaceGeometry::Sphere(
            SphereSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                2.0,
            )
            .unwrap(),
        );
        let radius = 3.0_f64.sqrt();
        let circle = SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(0.0, 0.0, 1.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                radius,
            )
            .unwrap(),
        );
        let native = Curve::Circle {
            frame: Frame {
                origin: [0.0, 0.0, 1.0],
                x_axis: [1.0, 0.0, 0.0],
                y_axis: [0.0, 1.0, 0.0],
            },
            radius,
        };
        let pieces = analytic_pcurves(&surface, &circle, [0.0, 1.0], &native).unwrap();
        let PcurveGeometry::Nurbs { nurbs } = &pieces[0].0 else {
            panic!("expected NURBS pcurve");
        };
        let [start, end] = nurbs.end_poles().unwrap();
        for (pole, u) in [(start, 0.0), (end, 1.0)] {
            assert!((pole.get().u - u).abs() < 1e-12);
            assert!((pole.get().v - std::f64::consts::FRAC_PI_6).abs() < 1e-12);
        }
    }

    #[test]
    fn a_quarter_arc_form_evaluates_on_its_circle() {
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let form = Curve::RationalSpline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            homogeneous: vec![[1.0, 0.0, 0.0, 1.0], [s, s, 0.0, s], [0.0, 1.0, 0.0, 1.0]],
        };
        let middle = curve_point(&form, 0.5).unwrap();
        assert!((norm(middle) - 1.0).abs() < 1e-12);
        assert!((middle[0] - middle[1]).abs() < 1e-12);
    }

    fn ellipse_range(ends: [V3; 2], middle: V3) -> [f64; 2] {
        let edge: Edge = cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
            "curve": {"kind": "ellipse", "radii": [2.0, 1.0],
                "frame": {"origin": [0.0, 0.0, 0.0], "x_axis": [1.0, 0.0, 0.0],
                    "y_axis": [0.0, 1.0, 0.0]}},
            "nurbs": {"kind": "spline", "knots": [0.0, 0.0, 1.0, 2.0, 2.0],
                "points": [ends[0], middle, ends[1]]},
            "interval": [0.0, 2.0], "vertices": [0, 1], "tolerance": 0.0, "uses": []
        }))
        .unwrap();
        edge_carrier(&edge, ends, false).unwrap().interval
    }

    #[test]
    fn an_ellipse_edge_that_starts_just_below_the_seam_starts_at_zero() {
        let quarter = std::f64::consts::FRAC_PI_2;
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let middle = [2.0 * s, s, 0.0];
        for below in [1.0e-17, 1.0e-12] {
            let [start, end] = ellipse_range([[2.0, -below, 0.0], [0.0, 1.0, 0.0]], middle);
            assert_eq!(start, 0.0);
            assert!((end - quarter).abs() < 1.0e-9);
        }
    }

    #[test]
    fn a_circle_interval_across_the_seam_starts_within_the_first_turn() {
        for (interval, expected) in [
            ([-1.0, 1.0], [TAU - 1.0, TAU + 1.0]),
            ([7.0, 8.0], [7.0 - TAU, 8.0 - TAU]),
            ([1.0, 2.0], [1.0, 2.0]),
            ([-1.0, TAU - 1.0], [-1.0, TAU - 1.0]),
        ] {
            let edge: Edge = cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
                "curve": {"kind": "circle", "radius": 1.0,
                    "frame": {"origin": [0.0, 0.0, 0.0], "x_axis": [1.0, 0.0, 0.0],
                        "y_axis": [0.0, 1.0, 0.0]}},
                "interval": interval, "vertices": [0, 1], "tolerance": 0.0, "uses": []
            }))
            .unwrap();
            let at = |t: f64| [t.cos(), t.sin(), 0.0];
            let found = edge_carrier(&edge, interval.map(at), false)
                .unwrap()
                .interval;
            assert!(
                (found[0] - expected[0]).abs() < 1.0e-12
                    && (found[1] - expected[1]).abs() < 1.0e-12,
                "{found:?} expected {expected:?}"
            );
        }
    }

    #[test]
    fn a_turn_against_the_axis_reverses_it() {
        let axis = [0.0, 0.0, 1.0];
        let reference = [1.0, 0.0, 0.0];
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let plane = Turn {
            axis,
            reference,
            centre: [0.0; 3],
            radii: [1.0; 2],
        };
        let (turned, sweep) = plane
            .through(0.0, [s, -s, 0.0], [-1.0, 0.0, 0.0], false)
            .unwrap();
        assert_eq!(turned, [0.0, 0.0, -1.0]);
        assert!((sweep - std::f64::consts::PI).abs() < 1e-12);
        let (turned, sweep) = plane
            .through(0.0, [0.0, 1.0, 0.0], [0.0, -1.0, 0.0], false)
            .unwrap();
        assert_eq!(turned, axis);
        assert!((sweep - 1.5 * std::f64::consts::PI).abs() < 1e-12);
    }

    #[test]
    fn a_witness_at_the_start_of_a_turn_is_refused() {
        let plane = Turn {
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            centre: [0.0; 3],
            radii: [1.0; 2],
        };
        assert_eq!(
            plane.through(0.0, [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], false),
            None
        );
    }

    fn bilinear_patch(flip: bool) -> Surface {
        let points = if flip {
            vec![
                vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]],
                vec![[0.0, 1.0, 0.0], [1.0, 1.0, 0.0]],
            ]
        } else {
            vec![
                vec![[0.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
                vec![[1.0, 0.0, 0.0], [1.0, 1.0, 0.0]],
            ]
        };
        Surface::Spline {
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            points,
        }
    }

    #[test]
    fn plane_face_with_nurbs_form_keeps_plane_and_checks_normal() {
        for (flip, expected_agrees) in [(false, true), (true, false)] {
            let face = Face {
                surface: Surface::Plane {
                    origin: [0.0, 0.0, 0.0],
                    u_axis: [1.0, 0.0, 0.0],
                    v_axis: [0.0, 1.0, 0.0],
                },
                nurbs: Some(bilinear_patch(flip)),
                domain: [[0.0, 1.0], [0.0, 1.0]],
                loops: Vec::new(),
            };
            let carrier = face_carrier(&face).unwrap();
            assert!(matches!(carrier.geometry, SolvedSurfaceGeometry::Plane(_)));
            assert!(matches!(carrier.transfer, Transfer::Omit));
            assert_eq!(carrier.agrees, expected_agrees);
        }
        let through = Face {
            surface: Surface::PlaneThrough {
                origin: [0.0, 0.0, 0.0],
                u_point: [1.0, 0.0, 0.0],
                v_point: [0.0, 1.0, 0.0],
            },
            nurbs: Some(bilinear_patch(false)),
            domain: [[0.0, 1.0], [0.0, 1.0]],
            loops: Vec::new(),
        };
        let carrier = face_carrier(&through).unwrap();
        assert!(matches!(carrier.geometry, SolvedSurfaceGeometry::Plane(_)));
        assert!(matches!(carrier.transfer, Transfer::Omit));
        assert!(carrier.agrees);
    }

    /// A quarter of a revolved surface as a form that runs in the carrier's u and v.
    fn revolved_form(meridian: [[f64; 2]; 2]) -> Surface {
        let points = [[1.0, 0.0], [0.0, 1.0]].map(|[x, y]| {
            meridian
                .map(|[across, height]| [across * x, across * y, height])
                .to_vec()
        });
        Surface::Spline {
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            points: points.to_vec(),
        }
    }

    #[test]
    fn a_form_in_the_parameters_of_its_carrier_agrees_on_every_sheet() {
        let frame = || Frame {
            origin: [0.0; 3],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        };
        let torus = |major: f64, minor: f64, v: [f64; 2]| {
            let form = v.map(|v| [major + minor * v.cos(), minor * v.sin()]);
            let surface = Surface::Torus {
                frame: frame(),
                major_radius: major,
                minor_radius: minor,
                tube_start: 0.0,
            };
            (surface, form)
        };
        let cone = |half_angle: f64, v: [f64; 2]| {
            let form = v.map(|v| [2.0 + v * half_angle.tan(), v]);
            let surface = Surface::Cone {
                frame: frame(),
                radius_at_origin: 2.0,
                half_angle,
            };
            (surface, form)
        };
        for (surface, form) in [
            cone(1.2, [0.0, 1.0]),
            cone(1.2, [-3.0, -2.0]),
            cone(0.3, [-9.0, -8.0]),
            torus(1.0, 2.0, [-0.4, 0.4]),
            torus(1.0, 2.0, [2.9, 3.4]),
            torus(3.0, 1.0, [2.9, 3.4]),
        ] {
            let face = Face {
                surface,
                nurbs: Some(revolved_form(form)),
                domain: [[0.0, 1.0], [0.0, 1.0]],
                loops: Vec::new(),
            };
            assert!(face_carrier(&face).unwrap().agrees, "{form:?}");
        }
    }

    #[test]
    fn analytic_pcurve_projects_rulings_and_coaxial_circles_on_cylinders_and_cones() {
        let cylinder = SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                5.0,
            )
            .unwrap(),
        );
        let ruling = SolvedCurveGeometry::Line(
            LineCurve::try_new(Point3::new(0.0, 5.0, 2.0), Vector3::new(0.0, 0.0, 1.0)).unwrap(),
        );
        let native_line = Curve::Line {
            start: [0.0, 5.0, 2.0],
            end: [0.0, 5.0, 12.0],
        };
        let pieces = analytic_pcurves(&cylinder, &ruling, [0.0, 10.0], &native_line).unwrap();
        assert_eq!(pieces.len(), 1);
        let PcurveGeometry::Nurbs { nurbs } = &pieces[0].0 else {
            panic!("expected NURBS pcurve");
        };
        let [p0, p1] = nurbs.end_poles().unwrap();
        assert!((p0.get().u - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
        assert!((p0.get().v - 2.0).abs() < 1e-12);
        assert!((p1.get().v - 12.0).abs() < 1e-12);

        // Coaxial circle with opposed axis sweeps negatively in surface u.
        let circle = SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(0.0, 0.0, 3.0),
                Vector3::new(0.0, 0.0, -1.0),
                Vector3::new(1.0, 0.0, 0.0),
                5.0,
            )
            .unwrap(),
        );
        let native_circle = Curve::Circle {
            frame: Frame {
                origin: [0.0, 0.0, 3.0],
                x_axis: [1.0, 0.0, 0.0],
                y_axis: [0.0, -1.0, 0.0],
            },
            radius: 5.0,
        };
        let pieces = analytic_pcurves(
            &cylinder,
            &circle,
            [0.0, std::f64::consts::FRAC_PI_2],
            &native_circle,
        )
        .unwrap();
        assert_eq!(pieces.len(), 1);
        let PcurveGeometry::Nurbs { nurbs } = &pieces[0].0 else {
            panic!("expected NURBS pcurve");
        };
        let [p0, p1] = nurbs.end_poles().unwrap();
        assert!((p0.get().u - 0.0).abs() < 1e-12);
        assert!((p1.get().u + std::f64::consts::FRAC_PI_2).abs() < 1e-12);
        assert!((p0.get().v - 3.0).abs() < 1e-12);

        // Non-coaxial ellipse lying on cylinder (major axis along the tilted
        // meridian direction, minor axis perpendicular to cylinder axis)
        // projects to a polar harmonic pcurve.
        let ellipse = SolvedCurveGeometry::Ellipse(
            EllipseCurve::try_new(
                Point3::new(0.0, 0.0, 3.0),
                Vector3::new(
                    0.0,
                    std::f64::consts::FRAC_1_SQRT_2,
                    std::f64::consts::FRAC_1_SQRT_2,
                ),
                Vector3::new(
                    0.0,
                    -std::f64::consts::FRAC_1_SQRT_2,
                    std::f64::consts::FRAC_1_SQRT_2,
                ),
                5.0 * std::f64::consts::SQRT_2,
                5.0,
            )
            .unwrap(),
        );
        let pieces = analytic_pcurves(&cylinder, &ellipse, [0.0, 1.0], &native_line).unwrap();
        assert_eq!(pieces.len(), 1);
        assert!(matches!(pieces[0].0, PcurveGeometry::PolarHarmonic(_)));

        // Tilted ellipse whose major axis lies perpendicular to the cylinder
        // axis protrudes outside the cylinder and is refused.
        let bad_ellipse = SolvedCurveGeometry::Ellipse(
            EllipseCurve::try_new(
                Point3::new(0.0, 0.0, 3.0),
                Vector3::new(
                    0.0,
                    std::f64::consts::FRAC_1_SQRT_2,
                    std::f64::consts::FRAC_1_SQRT_2,
                ),
                Vector3::new(1.0, 0.0, 0.0),
                5.0 * std::f64::consts::SQRT_2,
                5.0,
            )
            .unwrap(),
        );
        assert!(analytic_pcurves(&cylinder, &bad_ellipse, [0.0, 1.0], &native_line).is_none());

        // Rational quadratic quarter-circle arc on cylinder (not crossing -X seam)
        // projects to an exact polar NURBS pcurve.
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let qarc = Curve::RationalSpline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            homogeneous: vec![
                [5.0, 0.0, 2.0, 1.0],
                [5.0 * w, 5.0 * w, 2.0 * w, w],
                [0.0, 5.0, 2.0, 1.0],
            ],
        };
        let qarc_curve = nurbs_curve(&qarc).unwrap();
        let pieces = analytic_pcurves(&cylinder, &qarc_curve, [0.0, 1.0], &qarc).unwrap();
        assert_eq!(pieces.len(), 1);
        assert!(matches!(pieces[0].0, PcurveGeometry::PolarNurbs { .. }));

        // Rational quadratic arc crossing the -X half-turn seam splits into
        // two exact seam-free PolarNurbs pieces covering [0, 1].
        let seam_arc = Curve::RationalSpline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            homogeneous: vec![
                [-5.0 * w, 5.0 * w, 2.0, 1.0],
                [-5.0, 0.0, 2.0 * w, w],
                [-5.0 * w, -5.0 * w, 2.0, 1.0],
            ],
        };
        let seam_curve = nurbs_curve(&seam_arc).unwrap();
        let seam_pieces = analytic_pcurves(&cylinder, &seam_curve, [0.0, 1.0], &seam_arc).unwrap();
        assert_eq!(seam_pieces.len(), 2);
        assert_eq!(seam_pieces[0].1[0], 0.0);
        assert!((seam_pieces[0].1[1] - 0.5).abs() < 1e-12);
        assert_eq!(seam_pieces[0].1[1], seam_pieces[1].1[0]);
        assert_eq!(seam_pieces[1].1[1], 1.0);
        for (geom, _) in &seam_pieces {
            let PcurveGeometry::PolarNurbs { nurbs } = geom else {
                panic!("expected PolarNurbs piece");
            };
            assert!(!nurbs.meets_half_turn());
        }

        // Rational quadratic curve off the cylinder surface is refused.
        let off_arc = Curve::RationalSpline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            homogeneous: vec![
                [6.0, 0.0, 2.0, 1.0],
                [6.0 * w, 6.0 * w, 2.0 * w, w],
                [0.0, 6.0, 2.0, 1.0],
            ],
        };
        let off_curve = nurbs_curve(&off_arc).unwrap();
        assert!(analytic_pcurves(&cylinder, &off_curve, [0.0, 1.0], &off_arc).is_none());

        // Rational quadratic seam-crossing arc off the cylinder surface is refused.
        let off_seam_arc = Curve::RationalSpline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            homogeneous: vec![
                [-6.0 * w, 6.0 * w, 2.0, 1.0],
                [-6.0 * w, 0.0, 2.0 * w, w],
                [-6.0 * w, -6.0 * w, 2.0, 1.0],
            ],
        };
        let off_seam_curve = nurbs_curve(&off_seam_arc).unwrap();
        assert!(analytic_pcurves(&cylinder, &off_seam_curve, [0.0, 1.0], &off_seam_arc).is_none());

        // Degree-1 2-point spline ruling on a 45-degree cone.
        let cone = SolvedSurfaceGeometry::Cone(
            ConeSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                2.0,
                1.0,
                std::f64::consts::FRAC_PI_4,
            )
            .unwrap(),
        );
        let native_spline = Curve::Spline {
            knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vec![[2.0, 0.0, 0.0], [4.0, 0.0, 2.0]],
        };
        let spline_curve = nurbs_curve(&native_spline).unwrap();
        let pieces = analytic_pcurves(&cone, &spline_curve, [0.0, 1.0], &native_spline).unwrap();
        assert_eq!(pieces.len(), 1);
        let PcurveGeometry::Nurbs { nurbs } = &pieces[0].0 else {
            panic!("expected NURBS pcurve");
        };
        let [p0, p1] = nurbs.end_poles().unwrap();
        assert!((p0.get().u - 0.0).abs() < 1e-12);
        assert!((p0.get().v - 0.0).abs() < 1e-12);
        assert!((p1.get().v - 2.0).abs() < 1e-12);
    }
}
