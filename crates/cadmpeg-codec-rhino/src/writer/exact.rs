// SPDX-License-Identifier: Apache-2.0
//! Exact rational B-spline forms of the carriers 3DM does not hold.
//!
//! 3DM holds rational NURBS curves and surfaces. A conic curve, an analytic
//! surface, and the clamped piece of a periodic or partly used NURBS carrier
//! each have a rational B-spline that equals it, which this module builds.
//! A conic's rational form is not parameterized by angle: [`RationalArc`] maps
//! between the analytic parameter and the NURBS one, and a pcurve on an
//! analytic surface is carried through that map ([`composed_pcurve`]).

use std::cmp::Ordering;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_ir::geometry::nurbs::arc::RationalArc;
use cadmpeg_ir::geometry::nurbs::homogeneous::{HomogeneousSpline, RANGE_ROUNDING};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Point3, Vector3};

/// Relative slack within which a range end counts as a knot-domain end.
pub(super) const DOMAIN_END_SLACK: f64 = 1e-12;
/// Relative spread within which a pcurve coordinate counts as constant.
const CONSTANT_COORDINATE_SPREAD: f64 = 1e-12;
/// Relative distance within which a rebuilt conic pcurve meets its source.
const REBUILT_PCURVE_TOLERANCE: f64 = 1e-9;
/// Relative distance within which two curve pieces meet end to end.
pub(super) const JOIN_GAP: f64 = 1e-9;
/// Most arcs one parameter range is split into.
// resource-cap: MAX_ARCS = N
pub(super) const MAX_ARCS: u32 = 4096;

/// `previous` continued by `next`, a clamped spline of the same degree that
/// starts where `previous` ends and moves to start at the end of its domain.
pub(super) fn joined(
    mut previous: HomogeneousSpline,
    next: HomogeneousSpline,
) -> Result<HomogeneousSpline, String> {
    if previous.degree() != next.degree() {
        return Err("the pieces have different degrees".into());
    }
    let (Some(last), Some(first)) = (previous.points().next_back(), next.points().next()) else {
        return Err("a piece has no control point".into());
    };
    let largest = |lanes: [f64; 3]| {
        lanes
            .into_iter()
            .fold(0.0_f64, |most, lane| most.max(lane.abs()))
    };
    let gap = largest([last.x - first.x, last.y - first.y, last.z - first.z]);
    let size = largest([last.x, last.y, last.z]).max(1.0);
    if !matches!(
        gap.partial_cmp(&(JOIN_GAP * size)),
        Some(Ordering::Less | Ordering::Equal)
    ) {
        return Err(format!("the pieces are {gap} apart where they meet"));
    }
    previous
        .append(next)
        .ok_or("the joined control points leave the finite range")?;
    Ok(previous)
}

/// Whether a parameter width is more than one `period`, beyond the slack of
/// a domain end: the bound of every written periodic patch and trim.
pub(super) fn exceeds_one_period(width: f64, period: f64) -> bool {
    width > period * (1.0 + DOMAIN_END_SLACK)
}

/// The rational arcs of `(cos t, sin t)`, or of `(cosh t, sinh t)` when
/// `hyperbolic`, over `range`, with knots at the parameter values that begin
/// and end each arc.
pub(super) fn conic_arcs(range: [f64; 2], hyperbolic: bool) -> Result<RationalArc, String> {
    let [lo, hi] = range;
    let width = hi - lo;
    if !(width > 0.0 && width.is_finite()) {
        return Err(format!("the parameter range [{lo}, {hi}] is empty"));
    }
    if !hyperbolic && exceeds_one_period(width, std::f64::consts::TAU) {
        return Err(format!(
            "the angular range [{lo}, {hi}] exceeds one revolution"
        ));
    }
    let arcs = if hyperbolic {
        RationalArc::hyperbolic(range, range)
    } else {
        RationalArc::circular(range, range)
    };
    arcs.filter(|arcs| arcs.spans() <= MAX_ARCS).ok_or_else(|| {
        format!(
            "the parameter range [{lo}, {hi}] needs more arcs than the writer's limit of \
             {MAX_ARCS}"
        )
    })
}

/// The rational NURBS curve that equals `center + x cos t + y sin t`, or
/// `center + x cosh t + y sinh t`, over `range`.
pub(super) fn trigonometric_curve(
    center: Point3,
    x: Vector3,
    y: Vector3,
    hyperbolic: bool,
    range: [f64; 2],
) -> Result<NurbsCurve, String> {
    conic_arcs(range, hyperbolic)?
        .curve(center, x, y)
        .map_err(|error| error.to_string())
}

/// How an analytic surface parameter maps onto its NURBS parameter.
#[derive(Clone, Copy, Debug)]
pub(super) enum ParameterMap {
    Identity,
    Arc(RationalArc),
}

impl ParameterMap {
    pub(super) fn apply(&self, value: f64) -> f64 {
        match self {
            Self::Identity => value,
            Self::Arc(arcs) => {
                let [lo, hi] = arcs.range();
                arcs.parameter(value.clamp(lo, hi))
            }
        }
    }
}

/// One direction of an analytic surface: its knots, weights, and the
/// `(radial, axial)` lanes of its poles, or the `(cos, sin)` lanes of its
/// angular direction.
struct Direction {
    degree: u32,
    knots: Vec<f64>,
    lanes: Vec<[f64; 2]>,
    weights: Vec<f64>,
    map: ParameterMap,
}

impl Direction {
    fn arc(range: [f64; 2]) -> Result<Self, String> {
        let arcs = conic_arcs(range, false)?;
        Ok(Self {
            degree: 2,
            knots: arcs.knots(),
            lanes: arcs.poles().map(|pole| [pole.x, pole.y]).collect(),
            weights: arcs.poles().map(|pole| pole.weight.get()).collect(),
            map: ParameterMap::Arc(arcs),
        })
    }

    fn linear(range: [f64; 2], lane: impl Fn(f64) -> [f64; 2]) -> Result<Self, String> {
        let [lo, hi] = range;
        if !(lo < hi && (hi - lo).is_finite()) {
            return Err(format!("the parameter range [{lo}, {hi}] is empty"));
        }
        Ok(Self {
            degree: 1,
            knots: vec![lo, lo, hi, hi],
            lanes: vec![lane(lo), lane(hi)],
            weights: vec![1.0, 1.0],
            map: ParameterMap::Identity,
        })
    }

    fn mapped(self, lane: impl Fn([f64; 2]) -> [f64; 2]) -> Self {
        Self {
            lanes: self.lanes.iter().copied().map(lane).collect(),
            ..self
        }
    }
}

/// The rational NURBS patch that equals an analytic surface over a
/// parameter box, with the maps from the analytic to the NURBS parameters.
pub(super) struct AnalyticPatch {
    pub(super) surface: NurbsSurface,
    pub(super) u: ParameterMap,
    pub(super) v: ParameterMap,
}

/// The NURBS patch of the cylinder, cone, sphere, or torus `surface` over
/// `u × v`, in its own parameterization (spec carrier table): the angular
/// directions are rational quadratic arcs and the axial ones degree 1.
pub(super) fn analytic_patch(
    surface: &SolvedSurfaceGeometry,
    u: [f64; 2],
    v: [f64; 2],
) -> Result<AnalyticPatch, String> {
    let (origin, frame, ratio, along) = match surface {
        SolvedSurfaceGeometry::Cylinder(cylinder) => {
            let radius = cylinder.radius().get();
            (
                cylinder.origin().get(),
                *cylinder.frame(),
                1.0,
                Direction::linear(v, |value| [radius, value])?,
            )
        }
        SolvedSurfaceGeometry::Cone(cone) => {
            let radius = cone.radius().get();
            let slope = cone.half_angle().get().portable_tan();
            if !slope.is_finite() {
                return Err("the cone half angle has no finite slope".into());
            }
            (
                cone.origin().get(),
                *cone.frame(),
                cone.ratio().get(),
                Direction::linear(v, |value| [radius + value * slope, value])?,
            )
        }
        SolvedSurfaceGeometry::Sphere(sphere) => {
            let radius = sphere.radius().get();
            (
                sphere.center().get(),
                *sphere.frame(),
                1.0,
                Direction::arc(v)?.mapped(|[c, s]| [radius * c, radius * s]),
            )
        }
        SolvedSurfaceGeometry::Torus(torus) => {
            // A reversed parameter frame places the point at azimuth `u + π`
            // and latitude `π − v`, which is the point at `(u, v)` of the
            // profile circle centred at the negated major radius.
            let major = if torus.parameter_frame_reversed() {
                -torus.major_radius().get()
            } else {
                torus.major_radius().get()
            };
            let minor = torus.minor_radius().get();
            (
                torus.center().get(),
                *torus.frame(),
                1.0,
                Direction::arc(v)?.mapped(|[c, s]| [major + minor * c, minor * s]),
            )
        }
        _ => return Err("the surface is not a cylinder, cone, sphere, or torus".into()),
    };
    let around = Direction::arc(u)?;
    let axis = *frame.axis().as_raw();
    let reference = *frame.reference().as_raw();
    let binormal = *frame.binormal().as_raw();
    let mut rows = Vec::with_capacity(around.lanes.len());
    let mut weight_rows = Vec::with_capacity(around.lanes.len());
    for ([c, s], u_weight) in around.lanes.iter().zip(&around.weights) {
        let radial_direction = Vector3::new(
            reference.x * c + binormal.x * ratio * s,
            reference.y * c + binormal.y * ratio * s,
            reference.z * c + binormal.z * ratio * s,
        );
        rows.push(
            along
                .lanes
                .iter()
                .map(|[radial, axial]| {
                    origin + radial_direction.scale(*radial) + axis.scale(*axial)
                })
                .collect::<Vec<_>>(),
        );
        weight_rows.push(
            along
                .weights
                .iter()
                .map(|weight| u_weight * weight)
                .collect(),
        );
    }
    let surface = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(around.degree, around.knots, false),
        NurbsSurfaceAxis::new(along.degree, along.knots, false),
        NurbsSurfaceLanes::new(rows, Some(weight_rows)),
        false,
    )
    .map_err(|error| error.to_string())?;
    Ok(AnalyticPatch {
        surface,
        u: around.map,
        v: along.map,
    })
}

/// The bilinear NURBS patch of the plane `origin + u x + v y` over `u × v`,
/// in the plane's own parameters.
pub(super) fn plane_patch(
    origin: Point3,
    x: Vector3,
    y: Vector3,
    u: [f64; 2],
    v: [f64; 2],
) -> Result<NurbsSurface, String> {
    let rows = u
        .iter()
        .map(|u| {
            v.iter()
                .map(|v| origin + x.scale(*u) + y.scale(*v))
                .collect()
        })
        .collect();
    NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(1, vec![u[0], u[0], u[1], u[1]], false),
        NurbsSurfaceAxis::new(1, vec![v[0], v[0], v[1], v[1]], false),
        NurbsSurfaceLanes::new(rows, None),
        false,
    )
    .map_err(|error| error.to_string())
}

/// The point of the pcurve `geometry` at `parameter`.
fn pcurve_point(
    ctx: &DecodeContext<'_>,
    geometry: &PcurveGeometry,
    parameter: f64,
) -> Result<Point2, String> {
    match cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::pcurve_uv(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Write(ctx),
        geometry,
        parameter,
    )) {
        Ok(Some(point)) => Ok(point.get()),
        Ok(None) => Err(format!("the pcurve has no finite point at {parameter}")),
        Err(limit) => Err(format!(
            "the evaluation of the pcurve at {parameter} is refused: {limit:?}"
        )),
    }
}

/// The clamped 2D spline (in x and y) that equals the pcurve `geometry`
/// over `range`, a range in its own parameter that may run backward.
pub(super) fn pcurve_spline(
    ctx: &DecodeContext<'_>,
    geometry: &PcurveGeometry,
    range: [f64; 2],
) -> Result<HomogeneousSpline, String> {
    let forward = [range[0].min(range[1]), range[0].max(range[1])];
    if forward[0].partial_cmp(&forward[1]) != Some(Ordering::Less) {
        return Err("the pcurve's parameter interval is empty".into());
    }
    let lift = |point: Point2| Point3::new(point.u, point.v, 0.0);
    let vector = |point: Point2| Vector3::new(point.u, point.v, 0.0);
    let spline = match geometry {
        PcurveGeometry::Line(_) => HomogeneousSpline::line(
            lift(pcurve_point(ctx, geometry, forward[0])?),
            lift(pcurve_point(ctx, geometry, forward[1])?),
            forward,
        ),
        PcurveGeometry::Nurbs { nurbs } => HomogeneousSpline::from(nurbs)
            .restricted(nurbs.periodic(), forward, RANGE_ROUNDING)
            .map_err(|error| error.to_string())?,
        PcurveGeometry::Circle(_) | PcurveGeometry::Ellipse(_) | PcurveGeometry::Harmonic(_) => {
            // center + x cos t + y sin t, read from its points at 0, pi/2, pi.
            let at_zero = pcurve_point(ctx, geometry, 0.0)?;
            let at_quarter = pcurve_point(ctx, geometry, std::f64::consts::FRAC_PI_2)?;
            let at_half = pcurve_point(ctx, geometry, std::f64::consts::PI)?;
            let center = Point2::new(0.5 * (at_zero.u + at_half.u), 0.5 * (at_zero.v + at_half.v));
            let x = Point2::new(at_zero.u - center.u, at_zero.v - center.v);
            let y = Point2::new(at_quarter.u - center.u, at_quarter.v - center.v);
            let curve = trigonometric_curve(lift(center), vector(x), vector(y), false, forward)?;
            HomogeneousSpline::from(&curve)
        }
        PcurveGeometry::Parabola(_) => {
            // vertex + x t^2 + y t, read from its points at -1, 0, 1.
            let before = pcurve_point(ctx, geometry, -1.0)?;
            let vertex = pcurve_point(ctx, geometry, 0.0)?;
            let after = pcurve_point(ctx, geometry, 1.0)?;
            let x = Point2::new(
                0.5 * (after.u + before.u) - vertex.u,
                0.5 * (after.v + before.v) - vertex.v,
            );
            let y = Point2::new(0.5 * (after.u - before.u), 0.5 * (after.v - before.v));
            HomogeneousSpline::parabola(lift(vertex), vector(x), vector(y).scale(0.5), forward)
        }
        PcurveGeometry::Hyperbola(_) => {
            // center + x cosh t + y sinh t, read from its points at -1, 0, 1.
            let before = pcurve_point(ctx, geometry, -1.0)?;
            let at_zero = pcurve_point(ctx, geometry, 0.0)?;
            let after = pcurve_point(ctx, geometry, 1.0)?;
            let (cosh, sinh) = (1.0_f64.portable_cosh(), 1.0_f64.portable_sinh());
            let even = Point2::new(0.5 * (after.u + before.u), 0.5 * (after.v + before.v));
            let x = Point2::new(
                (even.u - at_zero.u) / (cosh - 1.0),
                (even.v - at_zero.v) / (cosh - 1.0),
            );
            let center = Point2::new(at_zero.u - x.u, at_zero.v - x.v);
            let y = Point2::new(
                0.5 * (after.u - before.u) / sinh,
                0.5 * (after.v - before.v) / sinh,
            );
            let curve = trigonometric_curve(lift(center), vector(x), vector(y), true, forward)?;
            HomogeneousSpline::from(&curve)
        }
        _ => return Err("the pcurve kind has no rational form the writer builds".into()),
    };
    // A rebuilt pcurve must agree with the source at its ends and middle.
    if !matches!(geometry, PcurveGeometry::Nurbs { .. }) {
        check_pcurve_ends(ctx, geometry, &spline, forward)?;
    }
    Ok(if range[0] > range[1] {
        spline.reversed()
    } else {
        spline
    })
}

fn check_pcurve_ends(
    ctx: &DecodeContext<'_>,
    geometry: &PcurveGeometry,
    spline: &HomogeneousSpline,
    range: [f64; 2],
) -> Result<(), String> {
    let ends = [
        (range[0], spline.points().next()),
        (range[1], spline.points().next_back()),
    ];
    for (parameter, pole) in ends {
        let expected = pcurve_point(ctx, geometry, parameter)?;
        let pole = pole.ok_or("the rebuilt pcurve has no control point")?;
        let scale = 1.0 + expected.u.abs().max(expected.v.abs());
        let tolerance = REBUILT_PCURVE_TOLERANCE * scale;
        if (pole.x - expected.u).abs() > tolerance || (pole.y - expected.v).abs() > tolerance {
            return Err("the rebuilt pcurve does not meet its source at its ends".into());
        }
    }
    Ok(())
}

/// The pcurve `spline` carried into the parameters of an analytic surface's
/// NURBS patch by `u` and `v`.
///
/// An angular coordinate that stays constant maps to a constant. Where one
/// angular coordinate varies, monotonically, and the other coordinate is
/// constant, the image is the straight segment between the mapped ends:
/// the same image under another parameter over the same interval. Any other
/// composition has no exact NURBS form.
pub(super) fn composed_pcurve(
    mut spline: HomogeneousSpline,
    u: &ParameterMap,
    v: &ParameterMap,
) -> Result<PcurveGeometry, String> {
    let points = spline.points().collect::<Vec<_>>();
    let lane = |point: &Point3, axis: usize| if axis == 0 { point.x } else { point.y };
    let constant = |axis: usize| {
        let first = lane(&points[0], axis);
        let scale = 1.0 + first.abs();
        points
            .iter()
            .all(|point| (lane(point, axis) - first).abs() <= CONSTANT_COORDINATE_SPREAD * scale)
            .then_some(first)
    };
    let maps = [u, v];
    let constants = [constant(0), constant(1)];
    let varying_arcs = (0..2)
        .filter(|axis| matches!(maps[*axis], ParameterMap::Arc(_)) && constants[*axis].is_none())
        .collect::<Vec<_>>();
    match varying_arcs.as_slice() {
        [] => {
            for axis in 0..2 {
                if let (ParameterMap::Arc(_), Some(value)) = (maps[axis], constants[axis]) {
                    let mapped = maps[axis].apply(value);
                    for pole in spline.poles_mut() {
                        pole[axis] = mapped * pole[3];
                    }
                }
            }
        }
        [axis] => {
            let other = 1 - axis;
            if constants[other].is_none() {
                return Err(
                    "the pcurve moves along both parameters of a surface with an angular \
                     parameter, and its image in the NURBS parameters has no exact NURBS form"
                        .into(),
                );
            }
            let values = points
                .iter()
                .map(|point| lane(point, *axis))
                .collect::<Vec<_>>();
            let rising = values.windows(2).all(|pair| pair[1] >= pair[0]);
            let falling = values.windows(2).all(|pair| pair[1] <= pair[0]);
            if !(rising || falling) {
                return Err(
                    "the pcurve turns back along an angular parameter, and its image in the \
                     NURBS parameters has no exact NURBS form the writer builds"
                        .into(),
                );
            }
            let (first, last) = (points[0], points[points.len() - 1]);
            let map =
                |point: Point3| Point3::new(maps[0].apply(point.x), maps[1].apply(point.y), 0.0);
            spline = HomogeneousSpline::line(map(first), map(last), spline.domain());
        }
        _ => {
            return Err(
                "the pcurve moves along two angular parameters, and its image in the NURBS \
                 parameters has no exact NURBS form"
                    .into(),
            )
        }
    }
    pcurve_geometry(spline)
}

/// The pcurve `spline` as NURBS pcurve geometry, unchanged.
pub(super) fn pcurve_geometry(spline: HomogeneousSpline) -> Result<PcurveGeometry, String> {
    let nurbs = spline.into_pcurve().map_err(|error| error.to_string())?;
    Ok(PcurveGeometry::Nurbs { nurbs })
}

pub(super) mod projected;

#[cfg(test)]
mod tests;
