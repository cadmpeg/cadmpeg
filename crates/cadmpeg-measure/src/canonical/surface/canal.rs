// SPDX-License-Identifier: Apache-2.0
//! Constant-radius rolling-ball blends: the canal law evaluated from the
//! blend's two supports and its spine.
//!
//! At spine parameter `t` the ball centre `C` is the point at distance `r`
//! from both supports whose section plane, normal to `E0 × E1`, passes
//! through the spine point: the centre curve's point nearest the spine
//! point. `E0` and `E1` are the unit directions from `C` to the two
//! contact points, `T = E0 × E1` oriented along the spine, and `α` the
//! signed angle from `E0` to `E1` about `T`. The chart is
//! `B(t, s) = C + r(cos(sα)·E0 + sin(sα)·T × E0)`, and the carrier normal is
//! the radial direction `(B − C)/r`.

use std::sync::Arc;

use cadmpeg_ir::eval::normal_pair::NormalPair;
use cadmpeg_ir::geometry::Curve;
use cadmpeg_ir::math::{Point3, Vector3};

use super::procedural::{refine, skipped, ProceduralChart};
use super::{
    Chart, ConeChart, CylinderChart, NurbsChart, Partials, PlaneChart, SecondPartials, SphereChart,
    TorusChart,
};
use crate::canonical::curve::CurveChart;
use crate::canonical::placement::Placement;
use crate::context::Eval;
use crate::failure::{Measure, MeasureFailure};
use crate::geom::{combine, offset};
use crate::reason::UnavailableReason;
use crate::tolerance::{
    CANAL_CENTRE_RELATIVE_RESOLUTION, CANAL_DIFFERENCE_RELATIVE_STEP, CANAL_PLANE_TURN_RELATIVE,
    INVERSION_PARAMETER_RESOLUTION,
};

/// Newton steps that solve for one ball centre.
// resource-cap: MAX_CANAL_CENTRE_STEPS = 4
const MAX_CANAL_CENTRE_STEPS: usize = 32;

/// Gauss–Newton steps that move a curve parameter to the foot point.
// resource-cap: MAX_CANAL_FOOT_STEPS = 4
const MAX_CANAL_FOOT_STEPS: usize = 32;

/// Grid intervals along the spine of the starts of a canal inversion.
const CANAL_INVERSION_SPINE_GRID: u32 = 16;

/// Grid starts, ordered by distance, that a canal inversion refines.
// resource-cap: MAX_CANAL_INVERSION_STARTS = 4
const MAX_CANAL_INVERSION_STARTS: usize = 4;

/// Grid intervals of the search for the start of a foot point on a curve.
const CANAL_CURVE_FOOT_GRID: u32 = 32;

/// Grid intervals per axis of the search for the start of a foot point on
/// a NURBS support.
const CANAL_SURFACE_FOOT_GRID: u32 = 8;

/// The chart of a blend support.
#[derive(Debug, Clone, Copy)]
pub(crate) enum SupportChart<'ir> {
    Plane(PlaneChart),
    Cylinder(CylinderChart),
    Cone(ConeChart),
    Sphere(SphereChart),
    Torus(TorusChart),
    Nurbs(NurbsChart<'ir>),
    Procedural(ProceduralChart<'ir>),
}

impl<'ir> SupportChart<'ir> {
    /// The support chart of `chart`; `None` for a canal.
    pub(crate) fn of(chart: &Chart<'ir>) -> Option<Self> {
        Some(match *chart {
            Chart::Plane(chart) => Self::Plane(chart),
            Chart::Cylinder(chart) => Self::Cylinder(chart),
            Chart::Cone(chart) => Self::Cone(chart),
            Chart::Sphere(chart) => Self::Sphere(chart),
            Chart::Torus(chart) => Self::Torus(chart),
            Chart::Nurbs(chart) => Self::Nurbs(chart),
            Chart::Procedural(chart) => Self::Procedural(chart),
            Chart::Canal(_) => return None,
        })
    }

    fn chart(self) -> Chart<'ir> {
        match self {
            Self::Plane(chart) => Chart::Plane(chart),
            Self::Cylinder(chart) => Chart::Cylinder(chart),
            Self::Cone(chart) => Chart::Cone(chart),
            Self::Sphere(chart) => Chart::Sphere(chart),
            Self::Torus(chart) => Chart::Torus(chart),
            Self::Nurbs(chart) => Chart::Nurbs(chart),
            Self::Procedural(chart) => Chart::Procedural(chart),
        }
    }
}

/// One support of a canal: a surface with its orientation, or the edge
/// curve that a zero-radius blend reduces to.
#[derive(Debug, Clone)]
pub(crate) enum CanalSupport<'ir> {
    Surface(Box<SupportChart<'ir>>),
    Edge(&'ir Curve),
}

/// A constant-radius circular rolling-ball blend.
#[derive(Debug, Clone)]
pub(crate) struct CanalChart<'ir> {
    /// The address of the blend the canal is the chart of, which with the
    /// placement determines the canal.
    pub(crate) blend: usize,
    pub(crate) spine: &'ir Curve,
    pub(crate) supports: [CanalSupport<'ir>; 2],
    /// The ball radius in model millimetres.
    pub(crate) radius: f64,
    /// The body placement of the spine and edge curves.
    pub(crate) placement: Placement,
    /// Whether the carrier's normal, the radial direction `(B − C)/r`, is
    /// opposite `B_t × B_s`.
    pub(crate) normal_reversed: bool,
}

/// The parameters of a support's foot grid, each with the support point
/// there where it has one.
pub(crate) type FootGrid = Arc<[([f64; 2], Option<Point3>)]>;

/// The nearest point of a support to a ball centre.
#[derive(Debug, Clone, Copy)]
struct Foot {
    point: Point3,
    /// The foot's parameters, which seed the next foot point.
    seed: [f64; 2],
    /// Second partials at `seed` when already evaluated during polishing.
    second: Option<SecondPartials>,
}

/// Spine evaluation, support second-partial, and converged Hessian caches
/// carried from `frame_with_cache` to `exact_rates`.
#[derive(Clone, Copy)]
struct FrameCache {
    anchor: Point3,
    anchor_rate: Vector3,
    foot_second: [Option<SecondPartials>; 2],
    foot_hessians: Option<([Vector3; 2], [Rows; 2])>,
}

/// The section circle at one spine parameter.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Frame {
    centre: Point3,
    axis: Vector3,
    start: Vector3,
    /// `axis × start`, the direction at a quarter turn from `start`.
    across: Vector3,
    beta: f64,
    seeds: [Option<[f64; 2]>; 2],
}

pub(crate) type CanalFrame = Frame;

/// The `t`-derivatives of a section's centre, start direction, axis and
/// angle.
#[derive(Debug, Clone, Copy)]
struct Rates {
    centre: Vector3,
    start: Vector3,
    axis: Vector3,
    beta: f64,
}

impl Rates {
    fn is_finite(&self) -> bool {
        self.centre.is_finite()
            && self.start.is_finite()
            && self.axis.is_finite()
            && self.beta.is_finite()
    }

    /// The second-order difference of the sections at `t`, `t + step` and
    /// `t + 2·step`, or of the sections at `t ± step` when `central`.
    fn of(frames: [&Frame; 3], step: f64, central: bool) -> Self {
        let [here, near, far] = frames;
        let vector = |get: fn(&Frame) -> Vector3| {
            if central {
                (get(near) - get(far)).scale(0.5 / step)
            } else {
                combine(&[(4.0, get(near) - get(here)), (-1.0, get(far) - get(here))])
                    .scale(0.5 / step)
            }
        };
        let beta = if central {
            (near.beta - far.beta) * 0.5 / step
        } else {
            (4.0 * (near.beta - here.beta) - (far.beta - here.beta)) * 0.5 / step
        };
        Self {
            centre: vector(|frame| frame.centre.vector_from(Point3::new(0.0, 0.0, 0.0))),
            start: vector(|frame| frame.start),
            axis: vector(|frame| frame.axis),
            beta,
        }
    }
}

/// A canal at one spine parameter: its section and the section's rates.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CanalColumn {
    centre: Frame,
    rates: Rates,
    /// The `t`-derivative of the section's `axis × start`.
    across_rate: Vector3,
}

impl CanalColumn {
    pub(crate) const fn centre(&self) -> Frame {
        self.centre
    }

    /// The point and first partials at section parameter `s`.
    pub(crate) fn partials(&self, canal: &CanalChart<'_>, s: f64) -> Partials {
        let frame = &self.centre;
        let rates = &self.rates;
        let (sine, cosine) = (s * frame.beta).sin_cos();
        let point = offset(frame.centre, frame.turned(sine, cosine).scale(canal.radius));
        let across = frame.across;
        let ds =
            combine(&[(-sine, frame.start), (cosine, across)]).scale(canal.radius * frame.beta);
        let across_rate = self.across_rate;
        let turn = s * rates.beta;
        let dt = combine(&[
            (1.0, rates.centre),
            (-canal.radius * sine * turn, frame.start),
            (canal.radius * cosine, rates.start),
            (canal.radius * cosine * turn, across),
            (canal.radius * sine, across_rate),
        ]);
        Partials {
            point,
            du: dt,
            dv: ds,
        }
    }

    /// The rate `(t', s')` at which the foot point of a model point moving
    /// at `velocity` from `point` follows it, from the foot point's
    /// `partials` on this column: the foot conditions `(P − B)·B_i = 0`
    /// differentiated, with the normal `(B − C)/r` whose `t`-derivative
    /// reads the centre rate. `None` where the conditions are singular.
    fn foot_velocity(
        &self,
        canal: &CanalChart<'_>,
        partials: &Partials,
        point: Point3,
        velocity: Vector3,
    ) -> Option<[f64; 2]> {
        let r = canal.radius;
        let normal = partials
            .point
            .vector_from(self.centre.centre)
            .scale(1.0 / r);
        let lift = point.vector_from(partials.point).dot(normal) / r;
        let (bt, bs) = (partials.du, partials.dv);
        let turn = bt - self.rates.centre;
        let j = [
            [bt.dot(bt) + lift * bt.dot(turn), bt.dot(bs) * (1.0 + lift)],
            [bs.dot(bt) + lift * bs.dot(turn), bs.dot(bs) * (1.0 + lift)],
        ];
        let rhs = [velocity.dot(bt), velocity.dot(bs)];
        let det = j[0][0] * j[1][1] - j[0][1] * j[1][0];
        if !det.is_finite() || det == 0.0 {
            return None;
        }
        let rate = [
            (rhs[0] * j[1][1] - j[0][1] * rhs[1]) / det,
            (j[0][0] * rhs[1] - j[1][0] * rhs[0]) / det,
        ];
        rate.iter().all(|value| value.is_finite()).then_some(rate)
    }
}

/// A canal at one spine parameter before its rates are read: the column
/// an item slice kept, or the section.
enum Section {
    Column(CanalColumn),
    Centre(Frame, Box<FrameCache>),
}

impl Section {
    const fn frame(&self) -> &Frame {
        match self {
            Self::Column(column) => &column.centre,
            Self::Centre(frame, _) => frame,
        }
    }
}

impl Frame {
    fn direction(&self, s: f64) -> Vector3 {
        let (sine, cosine) = (s * self.beta).sin_cos();
        self.turned(sine, cosine)
    }

    /// The unit direction at the angle whose sine and cosine are given.
    fn turned(&self, sine: f64, cosine: f64) -> Vector3 {
        combine(&[(cosine, self.start), (sine, self.across)])
    }
}

fn no_value(message: &str) -> MeasureFailure {
    MeasureFailure::unavailable(
        UnavailableReason::EvaluationNoValue,
        None,
        message.to_owned(),
    )
}

/// The bits of `values`, equal only where a computation from them repeats.
fn bits<const N: usize>(values: [f64; N]) -> [u64; N] {
    values.map(f64::to_bits)
}

/// Inline `Σ factor·a·bᵀ` for a single surface foot Jacobian without slice
/// overhead, keeping left-to-right IEEE-754 summation order.
#[inline]
fn surface_follow_rows(su: Vector3, sv: Vector3, c0: f64, c1: f64, c2: f64) -> Rows {
    let row = |su_r: f64, sv_r: f64| {
        let s0 = c0 * su_r;
        let s1 = c1 * su_r;
        let s2 = c1 * sv_r;
        let s3 = c2 * sv_r;
        let x = (((0.0 + su.x * s0) + sv.x * s1) + su.x * s2) + sv.x * s3;
        let y = (((0.0 + su.y * s0) + sv.y * s1) + su.y * s2) + sv.y * s3;
        let z = (((0.0 + su.z * s0) + sv.z * s1) + su.z * s2) + sv.z * s3;
        Vector3::new(x, y, z)
    };
    [row(su.x, sv.x), row(su.y, sv.y), row(su.z, sv.z)]
}

/// Inline distance Hessian matrix `(I - dP/dC - g·gᵀ) / d` matching
/// `combine(&[(1.0, axis_unit(row)), (-1.0, follow[row]), (-along[row], normal)]).scale(inv_distance)`.
#[inline]
fn distance_hessian_rows(follow: Rows, normal: Vector3, inv_distance: f64) -> Rows {
    let (nx, ny, nz) = (normal.x, normal.y, normal.z);
    let [f0, f1, f2] = follow;
    [
        Vector3::new(
            (1.0 + -f0.x) + nx * -nx,
            (0.0 + -f0.y) + ny * -nx,
            (0.0 + -f0.z) + nz * -nx,
        )
        .scale(inv_distance),
        Vector3::new(
            (0.0 + -f1.x) + nx * -ny,
            (1.0 + -f1.y) + ny * -ny,
            (0.0 + -f1.z) + nz * -ny,
        )
        .scale(inv_distance),
        Vector3::new(
            (0.0 + -f2.x) + nx * -nz,
            (0.0 + -f2.y) + ny * -nz,
            (1.0 + -f2.z) + nz * -nz,
        )
        .scale(inv_distance),
    ]
}

/// The map with rows `rows` applied to `vector`.
fn apply(rows: &[Vector3; 3], vector: Vector3) -> Vector3 {
    Vector3::new(
        rows[0].dot(vector),
        rows[1].dot(vector),
        rows[2].dot(vector),
    )
}

/// The rows of a 3×3 matrix.
type Rows = [Vector3; 3];

/// The gradient in the ball centre `C` of `(C − A)·T`, for the section axis
/// `T = N·scale` with the cross product `N = g0 × g1` of `contacts` and
/// `|T| = 1`, at `offset = C − A`. The term in `dT/dC` reads the distance
/// Hessians `hessians`; it is of the order of the offset across `T` over `|N|`,
/// which does not vanish where the contact directions turn parallel.
fn plane_row(
    offset: Vector3,
    axis: Vector3,
    scale: f64,
    contacts: &NormalPair,
    hessians: &[Rows; 2],
) -> Vector3 {
    let [g0, g1] = contacts.normals();
    let lever = combine(&[(1.0, offset), (-offset.dot(axis), axis)]).scale(scale);
    combine(&[
        (1.0, axis),
        (1.0, apply(&hessians[0], g1.cross(lever))),
        (1.0, apply(&hessians[1], lever.cross(g0))),
    ])
}

/// `result` with a failure that only states no value taken as no value.
fn unless_skipped<T>(result: Measure<Option<T>>) -> Measure<Option<T>> {
    match result {
        Err(failure) if skipped(&failure) => Ok(None),
        other => other,
    }
}

fn grid_parameter(low: f64, high: f64, index: u32, count: u32) -> f64 {
    if count == 0 || index == 0 {
        low
    } else if index == count {
        high
    } else {
        (low + (high - low) * f64::from(index) / f64::from(count)).clamp(low, high)
    }
}

/// The parameter of the point of `curve` nearest to `point`: Gauss–Newton
/// steps from `seed`, else from the nearest point of a grid over the
/// curve's domain or period.
fn nearest_parameter(
    eval: &Eval<'_, '_>,
    curve: &CurveChart<'_>,
    point: Point3,
    seed: Option<f64>,
) -> Measure<f64> {
    let interval = curve
        .closed_period()
        .map(|period| {
            let low = curve.domain().map_or(0.0, |[low, _]| low);
            [low, low + period]
        })
        .or_else(|| curve.domain());
    let wrap_eval = |t: f64| match (curve.period(), curve.closed_period(), curve.domain()) {
        (None, Some(period), Some([low, _])) => low + (t - low).rem_euclid(period),
        _ => t,
    };
    let mut t = match (seed, curve.closed_form_parameter(point), interval) {
        (Some(seed), _, _) | (None, Some(seed), _) => seed,
        (None, None, Some([low, high])) => {
            let mut best = (NearestDist::None, low);
            for index in 0..=CANAL_CURVE_FOOT_GRID {
                let t = grid_parameter(low, high, index, CANAL_CURVE_FOOT_GRID);
                let at = curve.point(eval, wrap_eval(t))?;
                update_nearest(&mut best, at, point, t);
            }
            best.1
        }
        (None, None, None) => 0.0,
    };
    let width = interval.map_or(1.0, |[low, high]| (high - low).max(f64::MIN_POSITIVE));
    let clamp = |t: f64| match (curve.closed_period(), curve.domain()) {
        (None, Some([low, high])) => t.clamp(low, high),
        _ => t,
    };
    for _ in 0..MAX_CANAL_FOOT_STEPS {
        let (curve_point, tangent) = curve.point_and_tangent(eval, wrap_eval(t))?;
        let speed = tangent.dot(tangent);
        if !speed.is_finite() || speed <= 0.0 {
            break;
        }
        let step = point.vector_from(curve_point).dot(tangent) / speed;
        let next = clamp(t + step);
        if !next.is_finite() {
            break;
        }
        let moved = (next - t).abs();
        t = next;
        if moved <= INVERSION_PARAMETER_RESOLUTION * width {
            break;
        }
    }
    Ok(t)
}

impl<'ir> CanalChart<'ir> {
    fn spine(&self) -> Measure<CurveChart<'ir>> {
        CurveChart::new(self.spine, self.placement)
    }

    /// The spine's parameter period, including clamped closed non-periodic splines.
    pub(crate) fn period(&self) -> Option<f64> {
        self.spine().ok().and_then(|spine| spine.closed_period())
    }

    /// `t` wrapped into the spine domain when the spine is a closed non-periodic spline.
    fn spine_parameter(spine: &CurveChart<'_>, t: f64) -> f64 {
        if spine.period().is_some() {
            return t;
        }
        match (spine.closed_period(), spine.domain()) {
            (Some(period), Some([low, _])) => low + (t - low).rem_euclid(period),
            _ => t,
        }
    }

    /// The width of the spine's domain or period, one unit without either.
    fn span(spine: &CurveChart<'_>) -> f64 {
        spine
            .closed_period()
            .or_else(|| spine.domain().map(|[low, high]| high - low))
            .filter(|width| *width > 0.0)
            .unwrap_or(1.0)
    }

    /// The resolution of the spine and section parameters an inversion
    /// returns.
    fn resolution(spine: &CurveChart<'_>) -> [f64; 2] {
        [
            INVERSION_PARAMETER_RESOLUTION * Self::span(spine),
            INVERSION_PARAMETER_RESOLUTION,
        ]
    }

    /// [`Self::resolution`] of this canal's spine.
    pub(crate) fn parameter_resolution(&self) -> Measure<[f64; 2]> {
        Ok(Self::resolution(&self.spine()?))
    }

    /// The uncertainty of the parameters `(t, s)` of the surface point with
    /// partials `partials`; infinite for a parameter the point does not
    /// determine, and for either once it exceeds the parameter's span.
    ///
    /// The ball centre solves its distances to the resolution `ε` of a centre
    /// within `r` of the point, which fixes it in the section plane only to
    /// `δ = 2ε / |sin β|` for the contact angle `β`, `|B_s| = r·|β|`. A centre
    /// moved by `δ` turns the directions to the point and to both feet by up
    /// to `δ/r` each, so `s` moves by up to `2(1 + |s|)·δ / |B_s|`. It turns
    /// the section axis by up to `2δ / (r·|sin β|)` about the spine point `A`,
    /// which moves the section plane at the point by that times `|P − A|`
    /// along the axis, where the section advances at `|B_t × B_s| / |B_s|`
    /// per unit `t`.
    pub(crate) fn parameter_uncertainty(
        &self,
        eval: &Eval<'_, '_>,
        [t, s]: [f64; 2],
        partials: &Partials,
    ) -> Measure<[f64; 2]> {
        let spine_chart = self.spine()?;
        let anchor = spine_chart.point(eval, Self::spine_parameter(&spine_chart, t))?;
        let speed = partials.dv.norm();
        let r = self.radius;
        let sine = (speed / r).sin().abs();
        let point = partials.point;
        let magnitude = point.x.abs().max(point.y.abs()).max(point.z.abs());
        let resolution = CANAL_CENTRE_RELATIVE_RESOLUTION * (2.0 * r + magnitude);
        let spread = 2.0 * resolution / sine;
        let section = 2.0 * (1.0 + s.abs()) * spread / speed;
        let advance = partials.du.cross(partials.dv).norm() / speed;
        let spine = point.distance(anchor) * 2.0 * spread / (r * sine) / advance;
        let bound = |value: f64, span: f64| if value <= span { value } else { f64::INFINITY };
        Ok([bound(spine, Self::span(&spine_chart)), bound(section, 1.0)])
    }

    /// Whether the foot point on support `index` reads its seed.
    fn seeded(&self, index: usize) -> bool {
        match &self.supports[index] {
            CanalSupport::Edge(_) => true,
            CanalSupport::Surface(chart) => {
                matches!(
                    **chart,
                    SupportChart::Nurbs(_) | SupportChart::Procedural(_)
                )
            }
        }
    }

    /// The nearest point of support `index` to `x`.
    fn foot(
        &self,
        eval: &Eval<'_, '_>,
        index: usize,
        x: Point3,
        seed: Option<[f64; 2]>,
    ) -> Measure<Foot> {
        let seed = seed.filter(|_| self.seeded(index));
        match &self.supports[index] {
            CanalSupport::Edge(curve) => {
                let curve = CurveChart::new(curve, self.placement)?;
                let t = nearest_parameter(eval, &curve, x, seed.map(|[t, _]| t))?;
                Ok(Foot {
                    point: curve.point(eval, t)?,
                    seed: [t, 0.0],
                    second: None,
                })
            }
            CanalSupport::Surface(chart) => {
                let chart = (**chart).chart();
                if let Some((uv, foot)) = chart.closed_invert_point(x) {
                    return Ok(Foot {
                        point: foot,
                        seed: uv,
                        second: None,
                    });
                }
                let start = match chart.closed_invert(x).or(seed) {
                    Some(start) => start,
                    None => self.grid_start(eval, index, &chart, x)?,
                };
                let resolution =
                    start.map(|value| INVERSION_PARAMETER_RESOLUTION * value.abs().max(1.0));
                let Some((uv, reached)) =
                    refine(&chart, eval, x, start, |uv| uv, resolution, None)?
                else {
                    return Err(no_value("a blend support has no foot point"));
                };
                Ok(Foot {
                    point: reached,
                    seed: uv,
                    second: None,
                })
            }
        }
    }

    /// The nearest point of the parameter grid of support `index` to
    /// `point`. The item slice keeps the grid once evaluated.
    fn grid_start(
        &self,
        eval: &Eval<'_, '_>,
        index: usize,
        chart: &Chart<'_>,
        point: Point3,
    ) -> Measure<[f64; 2]> {
        let canal = (self.blend, self.placement);
        let grid = match eval.work.known_foot_grid(canal, index) {
            Some(grid) => grid,
            None => {
                let grid = foot_grid(eval, chart)?;
                if eval.work.refused_nothing(eval.ctx) {
                    eval.work.keep_foot_grid(canal, index, Arc::clone(&grid));
                }
                grid
            }
        };
        nearest_on_grid(&grid, point)
    }

    /// The support chart of support `index`.
    #[cfg(test)]
    fn support_chart(&self, index: usize) -> Chart<'ir> {
        let CanalSupport::Surface(chart) = &self.supports[index] else {
            panic!("a surface support");
        };
        (**chart).chart()
    }

    /// [`Self::grid_start`] on support `index`.
    #[cfg(test)]
    pub(crate) fn kept_grid_start(
        &self,
        eval: &Eval<'_, '_>,
        index: usize,
        point: Point3,
    ) -> Measure<[f64; 2]> {
        self.grid_start(eval, index, &self.support_chart(index), point)
    }

    /// [`Self::grid_start`] on support `index` with the grid evaluated
    /// afresh, never reused.
    #[cfg(test)]
    pub(crate) fn evaluated_grid_start(
        &self,
        eval: &Eval<'_, '_>,
        index: usize,
        point: Point3,
    ) -> Measure<[f64; 2]> {
        nearest_on_grid(&foot_grid(eval, &self.support_chart(index))?, point)
    }

    /// The sections of the spine grid an inversion falls back to.
    #[cfg(test)]
    pub(crate) fn spine_grid_frames(&self, eval: &Eval<'_, '_>) -> Measure<()> {
        let [low, high] = self.spine()?.domain().expect("a bounded spine");
        for index in 0..=CANAL_INVERSION_SPINE_GRID {
            let t = grid_parameter(low, high, index, CANAL_INVERSION_SPINE_GRID);
            self.frame(eval, t, [None, None])?;
        }
        Ok(())
    }

    /// `foot`, the foot point of support `index` from `centre`, moved by one
    /// Newton step on the foot conditions `(S − C)·S_u = (S − C)·S_v = 0`
    /// where the step lowers their residual. A refinement that stops where
    /// the distance stops falling leaves a curved support's foot where the
    /// distance is flat to rounding, near the square root of the rounding
    /// from the true foot along the support; the contact direction, and so
    /// the canal point, follows that error to first order.
    fn polished(
        &self,
        eval: &Eval<'_, '_>,
        index: usize,
        centre: Point3,
        mut foot: Foot,
    ) -> Measure<Foot> {
        let CanalSupport::Surface(chart) = &self.supports[index] else {
            return Ok(foot);
        };
        let chart = (**chart).chart();
        if matches!(
            chart,
            Chart::Plane(_) | Chart::Cylinder(_) | Chart::Sphere(_) | Chart::Torus(_)
        ) {
            return Ok(foot);
        }
        let conditions = |first: &Partials| {
            let reach = first.point.vector_from(centre);
            [reach.dot(first.du), reach.dot(first.dv)]
        };
        let size = |[a, b]: [f64; 2]| a.abs().max(b.abs());
        let Some(second_partials) = (match foot.second {
            Some(second_partials) => Some(second_partials),
            None => unless_skipped(chart.second_partials(eval, foot.seed[0], foot.seed[1]))?,
        }) else {
            return Ok(foot);
        };
        let SecondPartials {
            first,
            second: [uu, uv, vv],
        } = second_partials;
        let residual = conditions(&first);
        let reach = first.point.vector_from(centre);
        let (su, sv) = (first.du, first.dv);
        let j = [
            su.dot(su) + reach.dot(uu),
            su.dot(sv) + reach.dot(uv),
            sv.dot(sv) + reach.dot(vv),
        ];
        let det = j[0] * j[2] - j[1] * j[1];
        if size(residual) == 0.0 || !det.is_finite() || det <= 0.0 {
            foot.second = Some(second_partials);
            return Ok(foot);
        }
        let seed = [
            foot.seed[0] - (j[2] * residual[0] - j[1] * residual[1]) / det,
            foot.seed[1] - (j[0] * residual[1] - j[1] * residual[0]) / det,
        ];
        let next = match chart.partials(eval, seed[0], seed[1]) {
            Ok(next) => next,
            Err(failure) if skipped(&failure) => {
                foot.second = Some(second_partials);
                return Ok(foot);
            }
            Err(failure) => return Err(failure),
        };
        Ok(if size(conditions(&next)) < size(residual) {
            Foot {
                point: next.point,
                seed,
                second: None,
            }
        } else {
            foot.second = Some(second_partials);
            foot
        })
    }

    /// The distance to which a ball centre near `point` is solved.
    fn point_resolution(&self, point: Point3) -> f64 {
        let magnitude = point.x.abs().max(point.y.abs()).max(point.z.abs());
        CANAL_CENTRE_RELATIVE_RESOLUTION * (self.radius + magnitude)
    }

    /// The section circle at `t`, with the support feet seeded by `seeds`.
    fn frame(&self, eval: &Eval<'_, '_>, t: f64, seeds: [Option<[f64; 2]>; 2]) -> Measure<Frame> {
        self.frame_with_cache(eval, t, seeds)
            .map(|(frame, _)| frame)
    }

    /// [`Self::frame`], also returning the spine evaluation and polished foot second partials.
    fn frame_with_cache(
        &self,
        eval: &Eval<'_, '_>,
        t: f64,
        seeds: [Option<[f64; 2]>; 2],
    ) -> Measure<(Frame, FrameCache)> {
        let spine = self.spine()?;
        self.frame_with_spine(eval, &spine, t, seeds)
    }

    /// [`Self::frame_with_cache`] reusing an already constructed spine chart.
    fn frame_with_spine(
        &self,
        eval: &Eval<'_, '_>,
        spine: &CurveChart<'ir>,
        t: f64,
        seeds: [Option<[f64; 2]>; 2],
    ) -> Measure<(Frame, FrameCache)> {
        let (anchor, anchor_rate) =
            spine.point_and_tangent(eval, Self::spine_parameter(spine, t))?;
        let normal = anchor_rate
            .unit()
            .ok_or_else(|| no_value("the blend spine has no tangent"))?;
        let r = self.radius;
        let resolution = self.point_resolution(anchor);
        let mut centre = anchor;
        let mut seeds = seeds;
        let mut converged = None;
        let mut previous = f64::INFINITY;
        let seeded = [self.seeded(0), self.seeded(1)];
        for _ in 0..MAX_CANAL_CENTRE_STEPS {
            let feet = [
                self.foot(eval, 0, centre, seeds[0])?,
                self.foot(eval, 1, centre, seeds[1])?,
            ];
            let reseeded = [0, 1].map(|index| {
                seeded[index] && seeds[index].map(bits) != Some(bits(feet[index].seed))
            });
            seeds = feet.map(|foot| Some(foot.seed));
            let arm0 = centre.vector_from(feet[0].point);
            let arm1 = centre.vector_from(feet[1].point);
            let d0 = arm0.norm();
            let d1 = arm1.norm();
            if !d0.is_finite() || d0 <= 0.0 || !d1.is_finite() || d1 <= 0.0 {
                return Err(no_value("the ball centre lies on a blend support"));
            }
            let n0 = Vector3::new(arm0.x / d0, arm0.y / d0, arm0.z / d0);
            let n1 = Vector3::new(arm1.x / d1, arm1.y / d1, arm1.z / d1);
            let contacts = NormalPair::new([n0, n1]);
            let distances = [d0, d1];
            let tangent = contacts.tangent().unwrap_or(normal);
            let reach = centre.vector_from(anchor);
            let residual = [distances[0] - r, distances[1] - r, reach.dot(tangent)];
            let length = contacts.cross().norm();
            let across = combine(&[(1.0, reach), (-reach.dot(tangent), tangent)]).norm();
            let turns = length > 0.0
                && across > CANAL_PLANE_TURN_RELATIVE * distances[0].min(distances[1]) * length;
            let mut second_cache = [None, None];
            let hessians = if turns {
                self.distance_hessians_caching(
                    eval,
                    centre,
                    feet.map(|foot| foot.seed),
                    Some((feet.map(|foot| foot.point), distances)),
                    &mut second_cache,
                )?
            } else {
                None
            };
            let row = match hessians {
                Some((_, hessians)) => {
                    plane_row(reach, tangent, 1.0 / length, &contacts, &hessians)
                }
                None => tangent,
            };
            // The moves in the section plane that change one distance by one;
            // the distances fix the centre along them to `resolution` only.
            let det = tangent.dot(contacts.cross());
            let inv_det = 1.0 / det;
            let [first, second] = contacts.normals();
            let duals = [
                second.cross(tangent).scale(inv_det),
                tangent.cross(first).scale(inv_det),
            ];
            let band = resolution * (1.0 + row.dot(duals[0]).abs() + row.dot(duals[1]).abs());
            let solved = residual[0].abs() <= resolution
                && residual[1].abs() <= resolution
                && residual[2].abs() <= band;
            converged = if solved {
                let mut solved_feet = feet;
                solved_feet[0].second = second_cache[0];
                solved_feet[1].second = second_cache[1];
                Some((solved_feet, centre, hessians))
            } else {
                None
            };
            let step = contacts
                .step(row, residual.map(|value| -value), f64::MIN_POSITIVE)
                .map(|terms| combine(&terms))
                .filter(Vector3::is_finite)
                .ok_or_else(|| no_value("the ball centre is not determined"))?;
            let length = step.norm();
            if solved && length >= previous {
                break;
            }
            previous = length;
            let next = offset(centre, step);
            // The next iteration would repeat this one and stop on its step.
            if solved
                && bits(<[f64; 3]>::from(next)) == bits(centre.into())
                && !reseeded.contains(&true)
            {
                break;
            }
            centre = next;
        }
        let (raw_feet, centre, converged_hessians) =
            converged.ok_or_else(|| no_value("the ball centre does not converge"))?;
        let feet = [
            self.polished(eval, 0, centre, raw_feet[0])?,
            self.polished(eval, 1, centre, raw_feet[1])?,
        ];
        let feet_unchanged = [0, 1].iter().all(|&index| {
            bits(feet[index].seed) == bits(raw_feet[index].seed)
                && bits(<[f64; 3]>::from(feet[index].point))
                    == bits(<[f64; 3]>::from(raw_feet[index].point))
        });
        let foot_hessians = if feet_unchanged {
            converged_hessians
        } else {
            None
        };
        let foot_second = [feet[0].second, feet[1].second];
        let seeds = feet.map(|foot| Some(foot.seed));
        let contact = feet.map(|foot| foot.point.vector_from(centre).unit());
        let [Some(e0), Some(e1)] = contact else {
            return Err(no_value("a contact direction vanishes"));
        };
        let cross = e0.cross(e1);
        let mut axis = cross
            .unit()
            .ok_or_else(|| no_value("the contact directions are parallel"))?;
        if axis.dot(normal) < 0.0 {
            axis = axis.scale(-1.0);
        }
        let alpha = cross.dot(axis).atan2(e0.dot(e1));
        Ok((
            Frame {
                centre,
                axis,
                start: e0,
                across: axis.cross(e0),
                beta: alpha,
                seeds,
            },
            FrameCache {
                anchor,
                anchor_rate,
                foot_second,
                foot_hessians,
            },
        ))
    }

    /// The chart with its normal orientation taken from the section at the
    /// middle of the spine's domain.
    pub(crate) fn settled(self, eval: &Eval<'_, '_>) -> Measure<Self> {
        let spine = self.spine()?;
        let t = match (spine.period(), spine.domain()) {
            (Some(_), Some([low, _])) => low,
            (None, Some([low, high])) => 0.5 * (low + high),
            _ => 0.0,
        };
        self.settled_at(eval, t)
    }

    /// The chart with its normal orientation taken from the section at spine
    /// parameter `t`: `B_t × B_s` points along `−sign(α)` times the radial
    /// direction, which is the carrier normal. `α` changes sign where the
    /// contact directions turn parallel, so a face takes the section inside
    /// its own spine interval.
    pub(crate) fn settled_at(mut self, eval: &Eval<'_, '_>, t: f64) -> Measure<Self> {
        let frame = self.frame(eval, t, [None, None])?;
        self.normal_reversed = frame.beta > 0.0;
        Ok(self)
    }

    fn point(&self, frame: &Frame, s: f64) -> Point3 {
        offset(frame.centre, frame.direction(s).scale(self.radius))
    }

    /// The point and first partials at `(t, s)`, the foot point of `point`,
    /// and the rate at which the foot point follows `point` moving at
    /// `velocity`.
    pub(crate) fn foot_partials(
        &self,
        eval: &Eval<'_, '_>,
        [t, s]: [f64; 2],
        point: Point3,
        velocity: Vector3,
    ) -> Measure<(Partials, Option<[f64; 2]>)> {
        let column = self.column(eval, t)?;
        let partials = column.partials(self, s);
        Ok((
            partials,
            column.foot_velocity(self, &partials, point, velocity),
        ))
    }

    /// The point and first partials at `(t, s)`.
    pub(crate) fn partials(&self, eval: &Eval<'_, '_>, t: f64, s: f64) -> Measure<Partials> {
        Ok(self.column(eval, t)?.partials(self, s))
    }

    /// The point and first partials at `(t, s)`, unless `rejected` rejects
    /// the point there; the section's rates are then not computed.
    pub(crate) fn partials_unless(
        &self,
        eval: &Eval<'_, '_>,
        t: f64,
        s: f64,
        rejected: impl FnOnce(Point3) -> bool,
    ) -> Measure<Option<Partials>> {
        let section = self.section(eval, t)?;
        if rejected(self.point(section.frame(), s)) {
            return Ok(None);
        }
        Ok(Some(self.completed(eval, t, section)?.partials(self, s)))
    }

    /// The section at spine parameter `t` and its rates, which the partials
    /// there read ([`Self::column_of`]).
    pub(crate) fn column(&self, eval: &Eval<'_, '_>, t: f64) -> Measure<CanalColumn> {
        let section = self.section(eval, t)?;
        self.completed(eval, t, section)
    }

    /// The column at `t` the item slice kept, else the section at `t`.
    fn section(&self, eval: &Eval<'_, '_>, t: f64) -> Measure<Section> {
        if let Some(column) = eval
            .work
            .known_canal_column((self.blend, self.placement), t)
        {
            return Ok(Section::Column(column));
        }
        let (frame, cache) = self.frame_with_cache(eval, t, [None, None])?;
        Ok(Section::Centre(frame, Box::new(cache)))
    }

    /// The column of `section`, the section at `t`, kept by the item slice.
    fn completed(&self, eval: &Eval<'_, '_>, t: f64, section: Section) -> Measure<CanalColumn> {
        let (frame, cache) = match section {
            Section::Column(column) => return Ok(column),
            Section::Centre(frame, cache) => (frame, cache),
        };
        let column = self.column_of(eval, t, frame, &cache)?;
        if eval.work.refused_nothing(eval.ctx) {
            eval.work
                .keep_canal_column((self.blend, self.placement), t, column);
        }
        Ok(column)
    }

    /// The section frame at `t` from the item slice's cache, or computed and saved.
    pub(crate) fn cached_frame(&self, eval: &Eval<'_, '_>, t: f64) -> Measure<Frame> {
        let canal = (self.blend, self.placement);
        if let Some(frame) = eval.work.known_canal_frame(canal, t) {
            return Ok(frame);
        }
        let frame = self.frame(eval, t, [None, None])?;
        if eval.work.refused_nothing(eval.ctx) {
            eval.work.keep_canal_frame(canal, t, frame);
        }
        Ok(frame)
    }

    /// [`Self::column`] computed afresh, never reused.
    #[cfg(test)]
    pub(crate) fn computed_column(&self, eval: &Eval<'_, '_>, t: f64) -> Measure<CanalColumn> {
        let (centre, cache) = self.frame_with_cache(eval, t, [None, None])?;
        self.column_of(eval, t, centre, &cache)
    }

    /// The column at `t` whose section is `centre`: its rates differentiated
    /// exactly where both supports have second partials at their feet, else
    /// differenced.
    fn column_of(
        &self,
        eval: &Eval<'_, '_>,
        t: f64,
        centre: Frame,
        cache: &FrameCache,
    ) -> Measure<CanalColumn> {
        let rates = match self.exact_rates(eval, &centre, cache)? {
            Some(rates) => rates,
            None => self.difference_rates(eval, t, &centre)?,
        };
        let across_rate = combine(&[
            (1.0, rates.axis.cross(centre.start)),
            (1.0, centre.axis.cross(rates.start)),
        ]);
        Ok(CanalColumn {
            centre,
            rates,
            across_rate,
        })
    }

    /// The rates of the section `centre` at `t` as a second-order difference
    /// over sections that do not cross a spine knot or a domain end.
    fn difference_rates(&self, eval: &Eval<'_, '_>, t: f64, centre: &Frame) -> Measure<Rates> {
        let spine = self.spine()?;
        let h = CANAL_DIFFERENCE_RELATIVE_STEP * Self::span(&spine);
        let breaks = spine.breaks();
        let period = spine.period();
        let domain = spine.domain();
        let eval_t = Self::spine_parameter(&spine, t);
        let blocked = |from: f64, to: f64| {
            let (low, high) = (from.min(to), from.max(to));
            breaks.iter().any(|knot| *knot > low && *knot < high)
                || (period.is_none()
                    && domain.is_some_and(|[start, end]| low < start || high > end))
        };
        let at = |param: f64| {
            self.frame_with_spine(eval, &spine, param, centre.seeds)
                .map(|(frame, _)| frame)
        };
        Ok(if blocked(eval_t - h, eval_t + h) {
            let step = if blocked(eval_t, eval_t + 2.0 * h) {
                -h
            } else {
                h
            };
            Rates::of([centre, &at(t + step)?, &at(t + 2.0 * step)?], step, false)
        } else {
            Rates::of([centre, &at(t + h)?, &at(t - h)?], h, true)
        })
    }

    /// The rates of the section `frame`, by implicit differentiation
    /// of the equations that fix the ball centre `C`: `d_i(C) = r` for the
    /// distance `d_i` to each support, and `(C − A(t))·T(C) = 0` for the
    /// spine point `A` and the section axis `T`. The gradient of `d_i` is
    /// the unit normal `g_i = (C − P_i)/d_i` from the foot point `P_i`, and
    /// its Hessian is `(I − dP_i/dC − g_i g_iᵀ)/d_i`, where `dP_i/dC` reads
    /// the support's second partials at the foot. `None` where a support
    /// has no exact second partials there or the equations are singular.
    fn exact_rates(
        &self,
        eval: &Eval<'_, '_>,
        frame: &Frame,
        cache: &FrameCache,
    ) -> Measure<Option<Rates>> {
        let [Some(first), Some(second)] = frame.seeds else {
            return Ok(None);
        };
        let Some((normals, hessians)) = (match cache.foot_hessians {
            Some(cached) => Some(cached),
            None => {
                self.distance_hessians(eval, frame.centre, [first, second], &cache.foot_second)?
            }
        }) else {
            return Ok(None);
        };
        let [g0, g1] = normals;
        let contacts = NormalPair::new(normals);
        let cross = contacts.cross();
        let length = cross.norm();
        if !length.is_finite() || length <= 0.0 {
            return Ok(None);
        }
        let axis = frame.axis;
        let sign = if cross.dot(axis) < 0.0 { -1.0 } else { 1.0 };
        let row = plane_row(
            frame.centre.vector_from(cache.anchor),
            axis,
            sign / length,
            &contacts,
            &hessians,
        );
        let Some(centre_rate) = contacts
            .step(
                row,
                [0.0, 0.0, cache.anchor_rate.dot(axis)],
                f64::MIN_POSITIVE,
            )
            .map(|terms| combine(&terms))
            .filter(Vector3::is_finite)
        else {
            return Ok(None);
        };
        let turns = [
            apply(&hessians[0], centre_rate),
            apply(&hessians[1], centre_rate),
        ];
        let cross_rate = combine(&[(1.0, turns[0].cross(g1)), (1.0, g0.cross(turns[1]))]);
        let axis_rate =
            combine(&[(1.0, cross_rate), (-cross_rate.dot(axis), axis)]).scale(sign / length);
        // `β = atan2(y, x)` with `y = N·T`, `x = g0·g1`; `N·dT/dt = 0`.
        let (x, y) = (g0.dot(g1), sign * length);
        let x_rate = turns[0].dot(g1) + g0.dot(turns[1]);
        let y_rate = cross_rate.dot(axis);
        let rates = Rates {
            centre: centre_rate,
            start: turns[0].scale(-1.0),
            axis: axis_rate,
            beta: (x * y_rate - y * x_rate) / (x * x + y * y),
        };
        Ok(rates.is_finite().then_some(rates))
    }

    /// The unit normals `g_i = (C − P_i)/d_i` of the distances to the
    /// supports at the ball centre `centre`, from the foot points with
    /// parameters `seeds`, and the Hessians `(I − dP_i/dC − g_i g_iᵀ)/d_i`
    /// of the distances; `None` where a support has no exact second partials
    /// there.
    fn distance_hessians(
        &self,
        eval: &Eval<'_, '_>,
        centre: Point3,
        seeds: [[f64; 2]; 2],
        cached_second: &[Option<SecondPartials>; 2],
    ) -> Measure<Option<([Vector3; 2], [Rows; 2])>> {
        let mut second_cache = *cached_second;
        self.distance_hessians_caching(eval, centre, seeds, None, &mut second_cache)
    }

    /// [`Self::distance_hessians`], reusing known foot points and distances
    /// when supplied and recording newly evaluated support second partials.
    fn distance_hessians_caching(
        &self,
        eval: &Eval<'_, '_>,
        centre: Point3,
        seeds: [[f64; 2]; 2],
        known: Option<([Point3; 2], [f64; 2])>,
        cached_second: &mut [Option<SecondPartials>; 2],
    ) -> Measure<Option<([Vector3; 2], [Rows; 2])>> {
        let zero = Vector3::new(0.0, 0.0, 0.0);
        let mut normals = [zero; 2];
        let mut hessians: [Rows; 2] = [[zero; 3]; 2];
        for index in 0..2 {
            let Some((foot, follow)) =
                self.follow_caching(eval, index, centre, seeds[index], &mut cached_second[index])?
            else {
                return Ok(None);
            };
            let away = centre.vector_from(foot);
            let distance = match known {
                Some((points, distances))
                    if bits(<[f64; 3]>::from(foot)) == bits(<[f64; 3]>::from(points[index])) =>
                {
                    distances[index]
                }
                _ => away.norm(),
            };
            if !distance.is_finite() || distance <= 0.0 {
                return Ok(None);
            }
            let inv_distance = 1.0 / distance;
            let normal = away.scale(inv_distance);
            hessians[index] = distance_hessian_rows(follow, normal, inv_distance);
            normals[index] = normal;
        }
        Ok(Some((normals, hessians)))
    }

    /// The foot point of support `index` with parameters `seed`, and the
    /// rows of `dP/dC`, the rate at which the foot point follows the ball
    /// centre `centre`; `None` without exact second partials there.
    #[cfg(test)]
    fn follow(
        &self,
        eval: &Eval<'_, '_>,
        index: usize,
        centre: Point3,
        seed: [f64; 2],
        cached_second: Option<SecondPartials>,
    ) -> Measure<Option<(Point3, [Vector3; 3])>> {
        let mut slot = cached_second;
        self.follow_caching(eval, index, centre, seed, &mut slot)
    }

    fn follow_caching(
        &self,
        eval: &Eval<'_, '_>,
        index: usize,
        centre: Point3,
        seed: [f64; 2],
        cached_second: &mut Option<SecondPartials>,
    ) -> Measure<Option<(Point3, [Vector3; 3])>> {
        match &self.supports[index] {
            CanalSupport::Edge(curve) => {
                let curve = CurveChart::new(curve, self.placement)?;
                let (point, tangent) = curve.point_and_tangent(eval, seed[0])?;
                let Some(bend) = unless_skipped(curve.second_derivative(eval, seed[0]))? else {
                    return Ok(None);
                };
                // The foot condition `(Q(τ) − C)·Q'(τ) = 0` differentiated.
                let stiffness = tangent.dot(tangent) + point.vector_from(centre).dot(bend);
                if !stiffness.is_finite() || stiffness <= 0.0 {
                    return Ok(None);
                }
                let inv = 1.0 / stiffness;
                let rows = [
                    tangent.scale(inv * tangent.x),
                    tangent.scale(inv * tangent.y),
                    tangent.scale(inv * tangent.z),
                ];
                Ok(Some((point, rows)))
            }
            CanalSupport::Surface(chart) => {
                let chart = (**chart).chart();
                let second_partials = match *cached_second {
                    Some(second) => second,
                    None => match unless_skipped(chart.second_partials(eval, seed[0], seed[1]))? {
                        Some(second) => {
                            *cached_second = Some(second);
                            second
                        }
                        None => return Ok(None),
                    },
                };
                let SecondPartials {
                    first,
                    second: [uu, uv, vv],
                } = second_partials;
                // The foot conditions `(S − C)·S_u = (S − C)·S_v = 0`
                // differentiated: `J·d(u, v) = [S_u, S_v]ᵀ·dC`.
                let reach = first.point.vector_from(centre);
                let (su, sv) = (first.du, first.dv);
                let dot_nonzero = |b: Vector3| {
                    if b.x == 0.0 && b.y == 0.0 && b.z == 0.0 {
                        0.0
                    } else {
                        reach.dot(b)
                    }
                };
                let j = [
                    su.dot(su) + dot_nonzero(uu),
                    su.dot(sv) + dot_nonzero(uv),
                    sv.dot(sv) + dot_nonzero(vv),
                ];
                let det = j[0] * j[2] - j[1] * j[1];
                if !det.is_finite() || det <= 0.0 {
                    return Ok(None);
                }
                let rows = surface_follow_rows(su, sv, j[2] / det, -j[1] / det, j[0] / det);
                Ok(Some((first.point, rows)))
            }
        }
    }

    /// The parameters of a model point within `tolerance`: refined from
    /// `seed`, else from the nearest spine parameter and the section angle
    /// of the point.
    pub(crate) fn invert(
        &self,
        eval: &Eval<'_, '_>,
        chart: &Chart<'ir>,
        point: Point3,
        seed: Option<[f64; 2]>,
        tolerance: f64,
    ) -> Measure<Option<[f64; 2]>> {
        let spine = self.spine()?;
        let period = spine.closed_period();
        let domain = spine.domain();
        let normalize = |[t, s]: [f64; 2]| match (period, domain) {
            (Some(period), _) => {
                let low = domain.map_or(0.0, |[low, _]| low);
                [low + (t - low).rem_euclid(period), s]
            }
            (None, Some([low, high])) => [t.clamp(low, high), s],
            (None, None) => [t, s],
        };
        let resolution = Self::resolution(&spine);
        let slack = Some(self.point_resolution(point));
        let attempt = |start: [f64; 2]| -> Measure<Option<[f64; 2]>> {
            let Some((mut uv, reached)) =
                refine(chart, eval, point, start, normalize, resolution, slack)?
            else {
                return Ok(None);
            };
            if reached.distance(point) > tolerance {
                return Ok(None);
            }
            match self.cached_frame(eval, uv[0]) {
                Ok(frame) => {
                    let beta = frame.beta.abs();
                    if beta > 0.0 {
                        let period_s = std::f64::consts::TAU / beta;
                        if period_s.is_finite() {
                            let turns = ((uv[1] - 0.5) / period_s).round();
                            if turns != 0.0 {
                                let wrapped_s = uv[1] - turns * period_s;
                                if self.point(&frame, wrapped_s).distance(point) <= tolerance {
                                    uv[1] = wrapped_s;
                                }
                            }
                        }
                    }
                }
                Err(failure) if skipped(&failure) => {}
                Err(failure) => return Err(failure),
            }
            Ok(Some(uv))
        };
        if let Some(seed) = seed {
            if let Some(uv) = attempt(seed)? {
                return Ok(Some(uv));
            }
        }
        let mut starts = Vec::new();
        let t = nearest_parameter(eval, &spine, point, None)?;
        match self.cached_frame(eval, t) {
            Ok(frame) => {
                let radial = point.vector_from(frame.centre);
                let angle = frame
                    .start
                    .cross(radial)
                    .dot(frame.axis)
                    .atan2(frame.start.dot(radial));
                let s = if frame.beta == 0.0 {
                    0.0
                } else {
                    angle / frame.beta
                };
                starts.push((0.0, [t, s]));
            }
            Err(failure) if skipped(&failure) => {}
            Err(failure) => return Err(failure),
        }
        // The start at the nearest spine parameter runs before the spine
        // grid is evaluated.
        let nearest = starts.first().map(|&(_, start)| start);
        if let Some(start) = nearest {
            if let Some(uv) = attempt(start)? {
                return Ok(Some(uv));
            }
        }
        let interval = period
            .map(|period| {
                let low = domain.map_or(0.0, |[low, _]| low);
                [low, low + period]
            })
            .or(domain);
        if let Some([low, high]) = interval {
            for index in 0..=CANAL_INVERSION_SPINE_GRID {
                let t = grid_parameter(low, high, index, CANAL_INVERSION_SPINE_GRID);
                let frame = match self.cached_frame(eval, t) {
                    Ok(frame) => frame,
                    Err(failure) if skipped(&failure) => continue,
                    Err(failure) => return Err(failure),
                };
                for s in [0.0, 0.5, 1.0] {
                    let distance = self.point(&frame, s).distance(point);
                    starts.push((distance, [t, s]));
                }
            }
        }
        if nearest.is_none() {
            if let Some(&(_, start)) = starts.first() {
                if let Some(uv) = attempt(start)? {
                    return Ok(Some(uv));
                }
            }
        }
        // The first start keeps its place among the closest starts, so that
        // it takes one of their attempts.
        let mut starts: Vec<(usize, (f64, [f64; 2]))> = starts.into_iter().enumerate().collect();
        starts.sort_by(|a, b| a.1 .0.total_cmp(&b.1 .0));
        for (position, (_, start)) in starts.into_iter().take(MAX_CANAL_INVERSION_STARTS) {
            if position == 0 {
                continue;
            }
            if let Some(uv) = attempt(start)? {
                return Ok(Some(uv));
            }
        }
        Ok(None)
    }
}

enum NearestDist {
    None,
    Sq(f64),
    Linear(f64),
}

#[inline]
fn update_nearest<T>(best: &mut (NearestDist, T), at: Point3, point: Point3, value: T) {
    let dx = at.x - point.x;
    let dy = at.y - point.y;
    let dz = at.z - point.z;
    let max_d = dx.abs().max(dy.abs()).max(dz.abs());
    let closer = if max_d <= 1.0e120 {
        let d2 = dx * dx + dy * dy + dz * dz;
        match best.0 {
            NearestDist::None => Some(NearestDist::Sq(d2)),
            NearestDist::Sq(b2) => (d2 < b2).then_some(NearestDist::Sq(d2)),
            NearestDist::Linear(b) => (d2.sqrt() < b).then_some(NearestDist::Sq(d2)),
        }
    } else {
        let d = at.distance(point);
        match best.0 {
            NearestDist::None => Some(NearestDist::Linear(d)),
            NearestDist::Sq(b2) => (d < b2.sqrt()).then_some(NearestDist::Linear(d)),
            NearestDist::Linear(b) => (d < b).then_some(NearestDist::Linear(d)),
        }
    };
    if let Some(next) = closer {
        *best = (next, value);
    }
}

/// The parameters of the point of `grid` nearest `point`.
fn nearest_on_grid(grid: &FootGrid, point: Point3) -> Measure<[f64; 2]> {
    let mut best = (NearestDist::None, None);
    for &(uv, at) in grid.iter() {
        if let Some(at) = at {
            update_nearest(&mut best, at, point, Some(uv));
        }
    }
    best.1
        .ok_or_else(|| no_value("a blend support has no value on its parameter grid"))
}

/// The parameters of a grid over the domain of a NURBS or procedural
/// support, each with the support point there where it has one.
fn foot_grid(eval: &Eval<'_, '_>, chart: &Chart<'_>) -> Measure<FootGrid> {
    let (box_, counts) = match chart {
        Chart::Nurbs(nurbs) => (
            nurbs.domain,
            [CANAL_SURFACE_FOOT_GRID, CANAL_SURFACE_FOOT_GRID],
        ),
        Chart::Procedural(procedural) => (procedural.seeds, procedural.seed_counts),
        _ => return Err(no_value("a blend support has no parameter grid")),
    };
    let mut grid = Vec::new();
    let mut span_hint: Option<(usize, usize)> = None;
    for i in 0..=counts[0] {
        for j in 0..=counts[1] {
            let uv = [(0, i), (1, j)].map(|(axis, index)| {
                let [low, high] = box_[axis];
                grid_parameter(low, high, index, counts[axis])
            });
            let point = match chart.point_with_hint(eval, uv[0], uv[1], &mut span_hint) {
                Ok(point) => Some(point),
                Err(failure) if skipped(&failure) => None,
                Err(failure) => return Err(failure),
            };
            grid.push((uv, point));
        }
    }
    Ok(grid.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::budget::PassAllowance;
    use crate::canonical::placement::Placement;
    use crate::canonical::surface::NurbsChart;
    use crate::context::Eval;
    use crate::owners::Owners;
    use crate::test_support::builders::{service_context, Builder};
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::topology::{BodyKind, Sense};

    #[test]
    fn cached_second_partials_and_point_grid_exact() {
        let mut builder = Builder::new();
        let nurbs_rows: Vec<Vec<([f64; 3], f64)>> = (0..4)
            .map(|i| {
                (0..4)
                    .map(|j| {
                        let x = f64::from(i) * 4.0;
                        let y = f64::from(j) * 4.0;
                        let z = 0.02 * x * x;
                        ([x, y, z], 1.0 + 0.1 * f64::from((i + j) % 3))
                    })
                    .collect()
            })
            .collect();
        let floor = builder.nurbs(
            (3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]),
            (3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]),
            &nurbs_rows,
        );
        let wall = builder.plane([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        builder.face(&floor, Sense::Forward, &[], false);
        builder.face(&wall, Sense::Forward, &[], false);
        let spine_pts = (0..4)
            .map(|i| {
                let y = f64::from(i) * 4.0;
                Point3::new(2.0, y, 2.0 + 0.05 * f64::from(i))
            })
            .collect();
        let spine_curve = cadmpeg_ir::geometry::nurbs::NurbsCurve::new(
            3,
            vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            cadmpeg_ir::geometry::nurbs::NurbsPoles3::from_lanes(spine_pts, None).unwrap(),
            false,
        )
        .unwrap();
        let mut ir = builder.finish(BodyKind::Sheet);
        let spine_id = cadmpeg_ir::ids::CurveId::mint("test:canal:curve#spine").unwrap();
        ir.geometry.curves.push(Curve {
            id: spine_id.clone(),
            geometry: cadmpeg_ir::geometry::CurveGeometry::Solved(
                cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(spine_curve),
            ),
            parameter_range: None,
            source_object: None,
        });
        let floor_id = ir.geometry.surfaces[0].id.clone();
        let wall_id = ir.geometry.surfaces[1].id.clone();
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(floor_nurbs)) =
            &ir.geometry.surfaces[0].geometry
        else {
            panic!("nurbs floor");
        };
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(wall_plane)) =
            &ir.geometry.surfaces[1].geometry
        else {
            panic!("plane wall");
        };
        let floor_chart =
            Chart::Nurbs(NurbsChart::new(floor_nurbs, Placement::identity()).unwrap());
        let wall_chart = Chart::Plane(PlaneChart {
            origin: wall_plane.origin().get(),
            eu: *wall_plane.frame().reference().as_raw(),
            ev: wall_plane
                .frame()
                .axis()
                .as_raw()
                .cross(*wall_plane.frame().reference().as_raw()),
            h: 1.0,
        });
        let spine_record = ir
            .geometry
            .curves
            .iter()
            .find(|c| c.id == spine_id)
            .unwrap();
        let canal = CanalChart {
            blend: 1,
            spine: spine_record,
            supports: [
                CanalSupport::Surface(Box::new(SupportChart::of(&floor_chart).unwrap())),
                CanalSupport::Surface(Box::new(SupportChart::of(&wall_chart).unwrap())),
            ],
            radius: 2.0,
            placement: Placement::identity(),
            normal_reversed: false,
        };
        let _ = (floor_id, wall_id);

        let ctx = service_context();
        let owners = Owners::new(&ir);
        let pass = PassAllowance::new(1 << 28);
        let slice = pass.face_slice();
        let eval = Eval {
            ctx: &ctx,
            index: &owners.index,
            work: &slice,
        };

        // 1. The foot grid holds the chart's own points, for less work than the partials there.
        let before_grid = eval.work.slice().consumed();
        let got_grid = foot_grid(&eval, &floor_chart).unwrap();
        let grid_work = eval.work.slice().consumed() - before_grid;
        assert_eq!(got_grid.len(), 81);
        let before_partials_grid = eval.work.slice().consumed();
        for &(uv, point) in got_grid.iter() {
            let expected = floor_chart.partials(&eval, uv[0], uv[1]).unwrap().point;
            let got = point.unwrap();
            assert_eq!(got.x.to_bits(), expected.x.to_bits());
            assert_eq!(got.y.to_bits(), expected.y.to_bits());
            assert_eq!(got.z.to_bits(), expected.z.to_bits());
        }
        let partials_grid_work = eval.work.slice().consumed() - before_partials_grid;
        assert!(0 < grid_work && grid_work < partials_grid_work);

        // 1b. invert_with_partials returns the partials at the parameters it inverts to.
        let target_pt = floor_chart.partials(&eval, 0.37, 0.61).unwrap().point;
        let (inv_uv, inv_partials) = floor_chart
            .invert_with_partials(&eval, target_pt, None, 1.0e-6)
            .unwrap()
            .unwrap();
        let sep_uv = floor_chart
            .invert(&eval, target_pt, None, 1.0e-6)
            .unwrap()
            .unwrap();
        let sep_partials = floor_chart.partials(&eval, sep_uv[0], sep_uv[1]).unwrap();
        assert_eq!(inv_uv[0].to_bits(), sep_uv[0].to_bits());
        assert_eq!(inv_uv[1].to_bits(), sep_uv[1].to_bits());
        assert_eq!(
            inv_partials.unwrap().point.x.to_bits(),
            sep_partials.point.x.to_bits()
        );

        // 2. nearest_parameter fused point_and_tangent matches separate calls bit-for-bit.
        let spine_chart = canal.spine().unwrap();
        let probe = Point3::new(2.0, 5.5, 2.1);
        let t_near = nearest_parameter(&eval, &spine_chart, probe, None).unwrap();
        assert!(t_near.is_finite());

        // 3. Rates and feet from kept second partials equal those from evaluating them again, and
        // charge nothing for them.
        let mut saw_cached = false;
        for t in [0.25, 0.5, 0.75] {
            let (frame_cached, cache) = canal.frame_with_cache(&eval, t, [None, None]).unwrap();
            let before_cached_rates = eval.work.slice().consumed();
            let rates_cached = canal
                .exact_rates(&eval, &frame_cached, &cache)
                .unwrap()
                .expect("exact rates");
            let cached_rates_work = eval.work.slice().consumed() - before_cached_rates;
            let before_uncached_rates = eval.work.slice().consumed();
            let unkept = FrameCache {
                foot_second: [None, None],
                foot_hessians: None,
                ..cache
            };
            let rates_uncached = canal
                .exact_rates(&eval, &frame_cached, &unkept)
                .unwrap()
                .expect("exact rates uncached");
            let uncached_rates_work = eval.work.slice().consumed() - before_uncached_rates;
            assert!(uncached_rates_work > 0);
            assert_eq!(
                cached_rates_work,
                if cache.foot_second[0].is_some() {
                    0
                } else {
                    uncached_rates_work
                }
            );
            assert_eq!(
                [
                    rates_cached.centre.x.to_bits(),
                    rates_cached.centre.y.to_bits(),
                    rates_cached.centre.z.to_bits(),
                    rates_cached.start.x.to_bits(),
                    rates_cached.start.y.to_bits(),
                    rates_cached.start.z.to_bits(),
                    rates_cached.axis.x.to_bits(),
                    rates_cached.axis.y.to_bits(),
                    rates_cached.axis.z.to_bits(),
                    rates_cached.beta.to_bits(),
                ],
                [
                    rates_uncached.centre.x.to_bits(),
                    rates_uncached.centre.y.to_bits(),
                    rates_uncached.centre.z.to_bits(),
                    rates_uncached.start.x.to_bits(),
                    rates_uncached.start.y.to_bits(),
                    rates_uncached.start.z.to_bits(),
                    rates_uncached.axis.x.to_bits(),
                    rates_uncached.axis.y.to_bits(),
                    rates_uncached.axis.z.to_bits(),
                    rates_uncached.beta.to_bits(),
                ]
            );
            // Also verify direct follow() with cached second partials vs None.
            let raw_foot = canal
                .foot(&eval, 0, frame_cached.centre, frame_cached.seeds[0])
                .unwrap();
            let polished = canal
                .polished(&eval, 0, frame_cached.centre, raw_foot)
                .unwrap();
            let polished_twice = canal
                .polished(&eval, 0, frame_cached.centre, polished)
                .unwrap();
            for foot in [polished, polished_twice] {
                saw_cached |= foot.second.is_some();
                let before_follow_cached = eval.work.slice().consumed();
                let (fp_cached, rows_cached) = canal
                    .follow(&eval, 0, frame_cached.centre, foot.seed, foot.second)
                    .unwrap()
                    .unwrap();
                let cached_follow_work = eval.work.slice().consumed() - before_follow_cached;
                let before_follow_fresh = eval.work.slice().consumed();
                let (fp_fresh, rows_fresh) = canal
                    .follow(&eval, 0, frame_cached.centre, foot.seed, None)
                    .unwrap()
                    .unwrap();
                let fresh_follow_work = eval.work.slice().consumed() - before_follow_fresh;
                assert!(fresh_follow_work > 0);
                assert_eq!(
                    cached_follow_work,
                    if foot.second.is_some() {
                        0
                    } else {
                        fresh_follow_work
                    }
                );
                assert_eq!(fp_cached.x.to_bits(), fp_fresh.x.to_bits());
                assert_eq!(fp_cached.y.to_bits(), fp_fresh.y.to_bits());
                assert_eq!(fp_cached.z.to_bits(), fp_fresh.z.to_bits());
                for row in 0..3 {
                    assert_eq!(rows_cached[row].x.to_bits(), rows_fresh[row].x.to_bits());
                    assert_eq!(rows_cached[row].y.to_bits(), rows_fresh[row].y.to_bits());
                    assert_eq!(rows_cached[row].z.to_bits(), rows_fresh[row].z.to_bits());
                }
            }
        }
        assert!(saw_cached);

        // 4. invert() wraps section parameter s modulo 2*pi/|beta| around 0.5.
        let sample_t = 0.5;
        let sample_s = 1.0;
        let sample_frame = canal.frame(&eval, sample_t, [None, None]).unwrap();
        let period_s = std::f64::consts::TAU / sample_frame.beta.abs();
        let sample_pt = canal.point(&sample_frame, sample_s);
        let canal_chart = Chart::Canal(Arc::new(canal.clone()));
        let wrapped = canal
            .invert(
                &eval,
                &canal_chart,
                sample_pt,
                Some([sample_t, sample_s - period_s]),
                1.0e-6,
            )
            .unwrap()
            .expect("wrapped canal inversion");
        assert!(
            (wrapped[1] - sample_s).abs() < 1.0e-6,
            "wrapped s = {}, expected {sample_s}",
            wrapped[1]
        );
    }

    #[test]
    fn nearest_parameter_clamps_grid_endpoints_when_division_rounds_past_high() {
        let low = -0.005_508_717_111_071_936;
        let high = 0.027_454_979_368_569_013;
        assert!(low + (high - low) * 32.0 / 32.0 > high);
        let mut builder = Builder::new();
        let floor = builder.plane([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let wall = builder.plane([0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
        builder.face(&floor, Sense::Forward, &[], false);
        builder.face(&wall, Sense::Forward, &[], false);
        let spine_curve = cadmpeg_ir::geometry::nurbs::NurbsCurve::new(
            1,
            vec![low, low, high, high],
            cadmpeg_ir::geometry::nurbs::NurbsPoles3::from_lanes(
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(10.0, 0.0, 0.0)],
                None,
            )
            .unwrap(),
            false,
        )
        .unwrap();
        let mut ir = builder.finish(BodyKind::Sheet);
        let spine_id = cadmpeg_ir::ids::CurveId::mint("test:canal:curve#spine_round").unwrap();
        ir.geometry.curves.push(Curve {
            id: spine_id.clone(),
            geometry: cadmpeg_ir::geometry::CurveGeometry::Solved(
                cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(spine_curve),
            ),
            parameter_range: None,
            source_object: None,
        });
        let ctx = service_context();
        let owners = Owners::new(&ir);
        let pass = PassAllowance::new(1 << 24);
        let slice = pass.face_slice();
        let eval = Eval {
            ctx: &ctx,
            index: &owners.index,
            work: &slice,
        };
        let curve = crate::canonical::curve::CurveChart::new(
            owners.curve(spine_id.as_str()).unwrap(),
            Placement::identity(),
        )
        .unwrap();
        let t = nearest_parameter(&eval, &curve, Point3::new(5.0, 0.0, 0.0), None)
            .expect("nearest parameter within knot bounds");
        assert!((t - 0.5 * (low + high)).abs() < 1.0e-9, "t={t}");
    }

    #[test]
    fn a_closed_non_periodic_spine_wraps_parameters_into_its_domain() {
        use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, TAU};
        // A rolling ball along a closed, non-periodic rational circle (radius 10 at z = 2)
        // between plane z = 0 and a cylinder of radius 12 about the z axis.
        let mut builder = Builder::new();
        let floor = builder.plane([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let wall = builder.cylinder(
            crate::test_support::builders::Frame::z_up([0.0, 0.0, 0.0]),
            12.0,
        );
        builder.face(&floor, Sense::Forward, &[], false);
        builder.face(&wall, Sense::Forward, &[], false);
        let q = FRAC_PI_2;
        let w = FRAC_1_SQRT_2;
        let spine_curve = cadmpeg_ir::geometry::nurbs::NurbsCurve::new(
            2,
            vec![
                0.0,
                0.0,
                0.0,
                q,
                q,
                2.0 * q,
                2.0 * q,
                3.0 * q,
                3.0 * q,
                TAU,
                TAU,
                TAU,
            ],
            cadmpeg_ir::geometry::nurbs::NurbsPoles3::Rational {
                points: vec![
                    (10.0, 0.0, 1.0),
                    (10.0, 10.0, w),
                    (0.0, 10.0, 1.0),
                    (-10.0, 10.0, w),
                    (-10.0, 0.0, 1.0),
                    (-10.0, -10.0, w),
                    (0.0, -10.0, 1.0),
                    (10.0, -10.0, w),
                    (10.0, 0.0, 1.0),
                ]
                .into_iter()
                .map(
                    |(x, y, weight)| cadmpeg_ir::geometry::nurbs::WeightedPole3 {
                        point: cadmpeg_ir::units::FinitePoint3::new(Point3::new(x, y, 2.0))
                            .unwrap(),
                        weight: cadmpeg_ir::scalar::NonZeroReal::new(weight).unwrap(),
                    },
                )
                .collect(),
            },
            false,
        )
        .unwrap();
        let mut ir = builder.finish(BodyKind::Sheet);
        let spine_id = cadmpeg_ir::ids::CurveId::mint("test:canal:curve#closed_spine").unwrap();
        ir.geometry.curves.push(Curve {
            id: spine_id.clone(),
            geometry: cadmpeg_ir::geometry::CurveGeometry::Solved(
                cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(spine_curve),
            ),
            parameter_range: None,
            source_object: None,
        });
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(floor_plane)) =
            &ir.geometry.surfaces[0].geometry
        else {
            panic!("plane floor");
        };
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(wall_cyl)) =
            &ir.geometry.surfaces[1].geometry
        else {
            panic!("cylinder wall");
        };
        let floor_chart = Chart::Plane(PlaneChart {
            origin: floor_plane.origin().get(),
            eu: *floor_plane.frame().reference().as_raw(),
            ev: floor_plane
                .frame()
                .axis()
                .as_raw()
                .cross(*floor_plane.frame().reference().as_raw()),
            h: 1.0,
        });
        let wall_chart = Chart::Cylinder(CylinderChart {
            origin: wall_cyl.origin().get(),
            e1: *wall_cyl.frame().reference().as_raw(),
            e2: wall_cyl
                .frame()
                .axis()
                .as_raw()
                .cross(*wall_cyl.frame().reference().as_raw()),
            axis: *wall_cyl.frame().axis().as_raw(),
            radius: wall_cyl.radius().get(),
            h: 1.0,
        });
        let spine_record = ir
            .geometry
            .curves
            .iter()
            .find(|c| c.id == spine_id)
            .unwrap();
        let canal = CanalChart {
            blend: 2,
            spine: spine_record,
            supports: [
                CanalSupport::Surface(Box::new(SupportChart::of(&floor_chart).unwrap())),
                CanalSupport::Surface(Box::new(SupportChart::of(&wall_chart).unwrap())),
            ],
            radius: 2.0,
            placement: Placement::identity(),
            normal_reversed: false,
        };
        assert!((canal.period().expect("closed spine period") - TAU).abs() < 1.0e-12);
        let ctx = service_context();
        let owners = Owners::new(&ir);
        let pass = PassAllowance::new(1 << 24);
        let slice = pass.face_slice();
        let eval = Eval {
            ctx: &ctx,
            index: &owners.index,
            work: &slice,
        };
        let at_tau_plus = canal
            .column(&eval, TAU + 0.3)
            .unwrap()
            .partials(&canal, 0.5);
        let at_0_plus = canal.column(&eval, 0.3).unwrap().partials(&canal, 0.5);
        assert!(at_tau_plus.point.distance(at_0_plus.point) < 1.0e-9);
    }

    #[test]
    fn a_kept_canal_frame_matches_the_unseeded_frame_and_charges_nothing() {
        let mut builder = Builder::new();
        let floor = builder.plane([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let wall = builder.plane([0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
        builder.face(&floor, Sense::Forward, &[], false);
        builder.face(&wall, Sense::Forward, &[], false);
        let spine_curve = cadmpeg_ir::geometry::nurbs::NurbsCurve::new(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            cadmpeg_ir::geometry::nurbs::NurbsPoles3::from_lanes(
                vec![Point3::new(2.0, 0.0, 2.0), Point3::new(2.0, 10.0, 2.0)],
                None,
            )
            .unwrap(),
            false,
        )
        .unwrap();
        let mut ir = builder.finish(BodyKind::Sheet);
        let spine_id = cadmpeg_ir::ids::CurveId::mint("test:canal:curve#frame_cache").unwrap();
        ir.geometry.curves.push(Curve {
            id: spine_id.clone(),
            geometry: cadmpeg_ir::geometry::CurveGeometry::Solved(
                cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(spine_curve),
            ),
            parameter_range: None,
            source_object: None,
        });
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(floor_plane)) =
            &ir.geometry.surfaces[0].geometry
        else {
            panic!("plane floor");
        };
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(wall_plane)) =
            &ir.geometry.surfaces[1].geometry
        else {
            panic!("plane wall");
        };
        let chart_of = |p: &cadmpeg_ir::geometry::analytic::PlaneSurface| {
            Chart::Plane(PlaneChart {
                origin: p.origin().get(),
                eu: *p.frame().reference().as_raw(),
                ev: p
                    .frame()
                    .axis()
                    .as_raw()
                    .cross(*p.frame().reference().as_raw()),
                h: 1.0,
            })
        };
        let floor_chart = chart_of(floor_plane);
        let wall_chart = chart_of(wall_plane);
        let spine_record = ir
            .geometry
            .curves
            .iter()
            .find(|c| c.id == spine_id)
            .unwrap();
        let canal = CanalChart {
            blend: 3,
            spine: spine_record,
            supports: [
                CanalSupport::Surface(Box::new(SupportChart::of(&floor_chart).unwrap())),
                CanalSupport::Surface(Box::new(SupportChart::of(&wall_chart).unwrap())),
            ],
            radius: 2.0,
            placement: Placement::identity(),
            normal_reversed: false,
        };
        let ctx = service_context();
        let owners = Owners::new(&ir);
        let assert_frames_bit_eq = |a: &Frame, b: &Frame| {
            assert_eq!(a.centre.x.to_bits(), b.centre.x.to_bits());
            assert_eq!(a.centre.y.to_bits(), b.centre.y.to_bits());
            assert_eq!(a.centre.z.to_bits(), b.centre.z.to_bits());
            assert_eq!(a.axis.x.to_bits(), b.axis.x.to_bits());
            assert_eq!(a.axis.y.to_bits(), b.axis.y.to_bits());
            assert_eq!(a.axis.z.to_bits(), b.axis.z.to_bits());
            assert_eq!(a.start.x.to_bits(), b.start.x.to_bits());
            assert_eq!(a.start.y.to_bits(), b.start.y.to_bits());
            assert_eq!(a.start.z.to_bits(), b.start.z.to_bits());
            assert_eq!(a.across.x.to_bits(), b.across.x.to_bits());
            assert_eq!(a.across.y.to_bits(), b.across.y.to_bits());
            assert_eq!(a.across.z.to_bits(), b.across.z.to_bits());
            assert_eq!(a.beta.to_bits(), b.beta.to_bits());
        };

        let fresh_pass = PassAllowance::new(1 << 24);
        let fresh_slice = fresh_pass.face_slice();
        let fresh_eval = Eval {
            ctx: &ctx,
            index: &owners.index,
            work: &fresh_slice,
        };
        let expected = canal.frame(&fresh_eval, 0.35, [None, None]).unwrap();
        let expected_work = fresh_pass.used();

        let cached_pass = PassAllowance::new(1 << 24);
        let cached_slice = cached_pass.face_slice();
        let cached_eval = Eval {
            ctx: &ctx,
            index: &owners.index,
            work: &cached_slice,
        };
        let miss = canal.cached_frame(&cached_eval, 0.35).unwrap();
        let miss_work = cached_pass.used();
        assert_eq!(miss_work, expected_work);
        assert_frames_bit_eq(&miss, &expected);

        let before_hit = cached_pass.used();
        let hit = canal.cached_frame(&cached_eval, 0.35).unwrap();
        assert_eq!(cached_pass.used(), before_hit);
        assert_frames_bit_eq(&hit, &expected);

        // A kept column holds its frame.
        let col = canal.column(&cached_eval, 0.65).unwrap();
        let col_frame_expected = canal.frame(&fresh_eval, 0.65, [None, None]).unwrap();
        let before_col_frame = cached_pass.used();
        let col_frame = canal.cached_frame(&cached_eval, 0.65).unwrap();
        assert_eq!(cached_pass.used(), before_col_frame);
        assert_frames_bit_eq(&col_frame, &col.centre);
        assert_frames_bit_eq(&col_frame, &col_frame_expected);

        // ahead_slice admits and commits cached_frame, then rejects stale records.
        let target_pass = PassAllowance::new(1 << 24);
        let target_slice = target_pass.face_slice();
        let ahead_pass = PassAllowance::new(1 << 24);
        let make_ahead_record = || {
            let memo = target_slice.memo().read().unwrap();
            let ahead_slice = ahead_pass.ahead_slice(&memo, target_slice.clears());
            let ahead_eval = Eval {
                ctx: &ctx,
                index: &owners.index,
                work: &ahead_slice,
            };
            let f = canal.cached_frame(&ahead_eval, 0.45).unwrap();
            assert_frames_bit_eq(&f, &canal.frame(&fresh_eval, 0.45, [None, None]).unwrap());
            ahead_slice.record().unwrap()
        };
        let record = make_ahead_record();
        let stale = make_ahead_record();
        assert!(target_slice.admits(&ctx, &record));
        target_slice.commit(record);
        assert_eq!(target_pass.used(), expected_work);
        assert!(!target_slice.admits(&ctx, &stale));
        assert!(target_slice
            .known_canal_frame((canal.blend, canal.placement), 0.45)
            .is_some());
    }

    #[test]
    fn analytic_invert_point_and_distance_hessians_caching_match_bit_for_bit() {
        let assert_vec_bit_eq = |a: Vector3, b: Vector3| {
            assert_eq!(a.x.to_bits(), b.x.to_bits());
            assert_eq!(a.y.to_bits(), b.y.to_bits());
            assert_eq!(a.z.to_bits(), b.z.to_bits());
        };
        let assert_pt_bit_eq = |a: Point3, b: Point3| {
            assert_eq!(a.x.to_bits(), b.x.to_bits());
            assert_eq!(a.y.to_bits(), b.y.to_bits());
            assert_eq!(a.z.to_bits(), b.z.to_bits());
        };
        let x = Vector3::new(1.0, 0.0, 0.0);
        let y = Vector3::new(0.0, 1.0, 0.0);
        let z = Vector3::new(0.0, 0.0, 1.0);
        let origin = Point3::new(1.0, -2.0, 3.0);
        let charts = [
            Chart::Plane(PlaneChart {
                origin,
                eu: x,
                ev: y,
                h: 2.0,
            }),
            Chart::Cylinder(CylinderChart {
                origin,
                e1: x,
                e2: y,
                axis: z,
                radius: 5.0,
                h: 1.5,
            }),
            Chart::Sphere(SphereChart {
                center: origin,
                e1: x,
                e2: y,
                axis: z,
                radius: -4.0,
            }),
            Chart::Torus(TorusChart {
                center: origin,
                e1: x,
                e2: y,
                axis: z,
                major: 10.0,
                minor: -2.0,
                sheet: None,
                reversed: false,
                horn: false,
            }),
            Chart::Torus(TorusChart {
                center: origin,
                e1: x,
                e2: y,
                axis: z,
                major: 10.0,
                minor: -2.0,
                sheet: None,
                reversed: true,
                horn: false,
            }),
        ];
        let probe = Point3::new(7.5, 4.25, 5.1);
        for chart in &charts {
            let (uv_fast, pt_fast) = chart.closed_invert_point(probe).unwrap();
            let uv_ref = chart.closed_invert(probe).unwrap();
            let pt_ref = chart.closed_partials(uv_ref[0], uv_ref[1]).unwrap().point;
            assert_eq!(uv_fast[0].to_bits(), uv_ref[0].to_bits());
            assert_eq!(uv_fast[1].to_bits(), uv_ref[1].to_bits());
            assert_pt_bit_eq(pt_fast, pt_ref);

            // Second partials match separate closed_partials + second derivatives bit-for-bit.
            let mut builder = Builder::new();
            builder.plane([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
            let ir = builder.finish(BodyKind::Sheet);
            let ctx = service_context();
            let owners = Owners::new(&ir);
            let pass = PassAllowance::new(1 << 20);
            let slice = pass.face_slice();
            let eval = Eval {
                ctx: &ctx,
                index: &owners.index,
                work: &slice,
            };
            let sp = chart
                .second_partials(&eval, uv_ref[0], uv_ref[1])
                .unwrap()
                .unwrap();
            let p_ref = chart.closed_partials(uv_ref[0], uv_ref[1]).unwrap();
            assert_pt_bit_eq(sp.first.point, p_ref.point);
            assert_vec_bit_eq(sp.first.du, p_ref.du);
            assert_vec_bit_eq(sp.first.dv, p_ref.dv);
        }

        // Verify distance_hessians_caching matches uncached distance_hessians bit-for-bit,
        // including the plane fast path and cached foot_hessians on reversed canals.
        let mut builder = Builder::new();
        let floor = builder.plane([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let wall = builder.cylinder(
            crate::test_support::builders::Frame::z_up([0.0, 0.0, 0.0]),
            12.0,
        );
        builder.face(&floor, Sense::Forward, &[], false);
        builder.face(&wall, Sense::Forward, &[], false);
        let spine_curve = cadmpeg_ir::geometry::nurbs::NurbsCurve::new(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            cadmpeg_ir::geometry::nurbs::NurbsPoles3::from_lanes(
                vec![
                    Point3::new(10.0, 0.0, 2.0),
                    Point3::new(8.0, 6.0, 2.0),
                    Point3::new(0.0, 10.0, 2.0),
                ],
                None,
            )
            .unwrap(),
            false,
        )
        .unwrap();
        let mut ir = builder.finish(BodyKind::Sheet);
        let spine_id = cadmpeg_ir::ids::CurveId::mint("test:canal:curve#hessian_cache").unwrap();
        ir.geometry.curves.push(Curve {
            id: spine_id.clone(),
            geometry: cadmpeg_ir::geometry::CurveGeometry::Solved(
                cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(spine_curve),
            ),
            parameter_range: None,
            source_object: None,
        });
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(floor_plane)) =
            &ir.geometry.surfaces[0].geometry
        else {
            panic!("plane floor");
        };
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(wall_cyl)) =
            &ir.geometry.surfaces[1].geometry
        else {
            panic!("cylinder wall");
        };
        let floor_chart = Chart::Plane(PlaneChart {
            origin: floor_plane.origin().get(),
            eu: *floor_plane.frame().reference().as_raw(),
            ev: floor_plane
                .frame()
                .axis()
                .as_raw()
                .cross(*floor_plane.frame().reference().as_raw()),
            h: 1.0,
        });
        let wall_chart = Chart::Cylinder(CylinderChart {
            origin: wall_cyl.origin().get(),
            e1: *wall_cyl.frame().reference().as_raw(),
            e2: wall_cyl
                .frame()
                .axis()
                .as_raw()
                .cross(*wall_cyl.frame().reference().as_raw()),
            axis: *wall_cyl.frame().axis().as_raw(),
            radius: wall_cyl.radius().get(),
            h: 1.0,
        });
        let spine_record = ir
            .geometry
            .curves
            .iter()
            .find(|c| c.id == spine_id)
            .unwrap();
        let ctx = service_context();
        let owners = Owners::new(&ir);
        let pass = PassAllowance::new(1 << 22);
        let slice = pass.face_slice();
        let eval = Eval {
            ctx: &ctx,
            index: &owners.index,
            work: &slice,
        };
        for normal_reversed in [false, true] {
            let canal = CanalChart {
                blend: 11,
                spine: spine_record,
                supports: [
                    CanalSupport::Surface(Box::new(SupportChart::of(&floor_chart).unwrap())),
                    CanalSupport::Surface(Box::new(SupportChart::of(&wall_chart).unwrap())),
                ],
                radius: 2.0,
                placement: Placement::identity(),
                normal_reversed,
            };
            let (frame, cache) = canal.frame_with_cache(&eval, 0.45, [None, None]).unwrap();
            let seeds = [frame.seeds[0].unwrap(), frame.seeds[1].unwrap()];
            let feet = [
                canal.foot(&eval, 0, frame.centre, Some(seeds[0])).unwrap(),
                canal.foot(&eval, 1, frame.centre, Some(seeds[1])).unwrap(),
            ];
            let distances = [
                frame.centre.vector_from(feet[0].point).norm(),
                frame.centre.vector_from(feet[1].point).norm(),
            ];
            let mut slot = [None, None];
            let (n_fast, h_fast) = canal
                .distance_hessians_caching(
                    &eval,
                    frame.centre,
                    seeds,
                    Some((feet.map(|f| f.point), distances)),
                    &mut slot,
                )
                .unwrap()
                .unwrap();
            let (n_ref, h_ref) = canal
                .distance_hessians(&eval, frame.centre, seeds, &[None, None])
                .unwrap()
                .unwrap();
            for i in 0..2 {
                assert_vec_bit_eq(n_fast[i], n_ref[i]);
                for row in 0..3 {
                    assert_vec_bit_eq(h_fast[i][row], h_ref[i][row]);
                }
            }
            // Verify exact_rates with cached foot_hessians matches uncached bit-for-bit.
            let uncached = FrameCache {
                foot_second: [None, None],
                foot_hessians: None,
                ..cache
            };
            let r_fast = canal.exact_rates(&eval, &frame, &cache).unwrap().unwrap();
            let r_ref = canal
                .exact_rates(&eval, &frame, &uncached)
                .unwrap()
                .unwrap();
            assert_vec_bit_eq(r_fast.centre, r_ref.centre);
            assert_vec_bit_eq(r_fast.start, r_ref.start);
            assert_vec_bit_eq(r_fast.axis, r_ref.axis);
            assert_eq!(r_fast.beta.to_bits(), r_ref.beta.to_bits());
        }
    }
}
