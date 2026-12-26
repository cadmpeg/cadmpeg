// SPDX-License-Identifier: Apache-2.0
//! Exact rational B-spline forms of the carriers 3DM does not hold.
//!
//! 3DM holds rational NURBS curves and surfaces. A conic curve, an analytic
//! surface, and the clamped piece of a periodic or partly used NURBS carrier
//! each have a rational B-spline that equals it, which this module builds.
//! A conic's rational form is not parameterized by angle: [`RationalArc`] maps
//! between the analytic parameter and the NURBS one, and a pcurve on an
//! analytic surface is carried through that map ([`composed_pcurve`]), exactly
//! where the image has a NURBS form and as a fit where it has none.

use std::cmp::Ordering;

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::arc_chart::{ArcChart, CoordinateArcs};
use cadmpeg_ir::geometry::nurbs::arc::RationalArc;
use cadmpeg_ir::geometry::nurbs::homogeneous::HomogeneousSpline;
use cadmpeg_ir::geometry::nurbs::solved::SplineFormError;
use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::revolved::{RevolvedForm, RevolvedProfile};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::units::FinitePoint2;

pub(super) const DOMAIN_END_SLACK: f64 = 1e-12;
const CONSTANT_COORDINATE_SPREAD: f64 = 1e-12;
pub(super) const JOIN_GAP: f64 = 1e-9;
/// The part of the tolerance of a face that the fit of a trim may use. The rest
/// is for the distance that the source has between the trim and its edge.
const TRIM_FIT_SHARE: f64 = 0.1;
// resource-cap: MAX_ARCS = N
pub(super) const MAX_ARCS: u32 = 4096;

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

pub(super) fn exceeds_one_period(width: f64, period: f64) -> bool {
    width > period * (1.0 + DOMAIN_END_SLACK)
}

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

    fn arcs(&self) -> CoordinateArcs {
        match self {
            Self::Identity => None,
            Self::Arc(arcs) => Some(*arcs),
        }
        .into()
    }
}

/// The maps from the parameters of an analytic surface to those of its patch.
#[derive(Clone, Copy, Debug)]
pub(super) struct PatchChart {
    pub(super) u: ParameterMap,
    pub(super) v: ParameterMap,
    /// The most that a point of the surface moves per unit of each parameter.
    pub(super) speeds: [f64; 2],
}

pub(super) struct AnalyticPatch {
    pub(super) surface: NurbsSurface,
    pub(super) chart: PatchChart,
}

pub(super) fn analytic_patch(
    form: &RevolvedForm,
    u: [f64; 2],
    v: [f64; 2],
) -> Result<AnalyticPatch, String> {
    let turn = conic_arcs(u, false)?;
    if matches!(form.profile, RevolvedProfile::Circular { .. }) {
        conic_arcs(v, false)?;
    }
    let patch = form
        .patch(turn, false, v, false)
        .map_err(|error| error.to_string())?;
    let speeds = match form.profile {
        RevolvedProfile::Ruled { slope, ratio, .. } => {
            let [low, high] = v.map(|v| form.radius_at(v).abs());
            let ratio = ratio.max(1.0);
            [low.max(high) * ratio, (slope * ratio).hypot(1.0)]
        }
        RevolvedProfile::Circular { offset, radius } => [offset.abs() + radius.abs(), radius.abs()],
    };
    Ok(AnalyticPatch {
        surface: patch.surface,
        chart: PatchChart {
            u: ParameterMap::Arc(turn),
            v: patch
                .profile
                .map_or(ParameterMap::Identity, ParameterMap::Arc),
            speeds,
        },
    })
}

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

pub(super) fn pcurve_spline(
    geometry: &PcurveGeometry,
    range: [f64; 2],
) -> Result<HomogeneousSpline, String> {
    let forward = [range[0].min(range[1]), range[0].max(range[1])];
    if forward[0].partial_cmp(&forward[1]) != Some(Ordering::Less) {
        return Err("the pcurve's parameter interval is empty".into());
    }
    if geometry.harmonic_axes().is_some() {
        conic_arcs(forward, false)?;
    }
    let nurbs = geometry
        .to_nurbs(forward, MAX_ARCS)
        .map_err(|error| match error {
            SplineFormError::Kind => {
                "the pcurve kind has no rational form the writer builds".into()
            }
            error => error.to_string(),
        })?;
    let spline = HomogeneousSpline::from(&nurbs);
    Ok(if range[0] > range[1] {
        spline.reversed()
    } else {
        spline
    })
}

/// The image of `spline` in the parameters of the patch of `chart`. An image
/// without an exact NURBS form is a fit that keeps the trim on its edge within
/// a share of `tolerance`, and inside the part of the patch that `spline` spans.
pub(super) fn composed_pcurve(
    ctx: &DecodeContext<'_>,
    mut spline: HomogeneousSpline,
    chart: &PatchChart,
    tolerance: f64,
) -> Result<Result<PcurveGeometry, String>, ResourceLimit> {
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
    let maps = [&chart.u, &chart.v];
    let constants = [constant(0), constant(1)];
    let varying_arcs = (0..2)
        .filter(|axis| matches!(maps[*axis], ParameterMap::Arc(_)) && constants[*axis].is_none())
        .collect::<Vec<_>>();
    // Whether the values along `axis` rise or fall all the way.
    let monotone = |axis: usize| {
        let mut steps = points
            .windows(2)
            .map(|pair| (lane(&pair[0], axis), lane(&pair[1], axis)));
        steps.clone().all(|(from, to)| to >= from) || steps.all(|(from, to)| to <= from)
    };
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
        [axis] if constants[1 - axis].is_some() && monotone(*axis) => {
            let (first, last) = (points[0], points[points.len() - 1]);
            let map =
                |point: Point3| Point3::new(maps[0].apply(point.x), maps[1].apply(point.y), 0.0);
            spline = HomogeneousSpline::line(map(first), map(last), spline.domain());
        }
        _ => {
            let domain = spline.domain();
            let source = match spline.into_pcurve() {
                Ok(source) => source,
                Err(error) => return Ok(Err(error.to_string())),
            };
            let restated = ArcChart::new(chart.u.arcs(), chart.v.arcs()).restate_within(
                EvaluationAdmission::Write(ctx),
                source,
                domain,
                chart.speeds.map(|speed| TRIM_FIT_SHARE * tolerance / speed),
            )?;
            // The fit may pass the bounds of the poles by its error, and a trim
            // may not leave the patch.
            let [bounds_u, bounds_v] = [0, 1].map(|axis| {
                let [low, high] = points
                    .iter()
                    .map(|point| lane(point, axis))
                    .fold([f64::INFINITY, f64::NEG_INFINITY], |[low, high], value| {
                        [low.min(value), high.max(value)]
                    });
                [maps[axis].apply(low), maps[axis].apply(high)]
            });
            let inside = restated.and_then(|mut nurbs| {
                nurbs
                    .try_map_control_points(|_, pole| {
                        let pole = pole.get();
                        FinitePoint2::new(Point2::new(
                            pole.u.max(bounds_u[0]).min(bounds_u[1]),
                            pole.v.max(bounds_v[0]).min(bounds_v[1]),
                        ))
                        .ok_or(())
                    })
                    .is_ok()
                    .then_some(nurbs)
            });
            return Ok(inside
                .map(|nurbs| PcurveGeometry::Nurbs { nurbs })
                .ok_or_else(|| "the pcurve has no image in the NURBS parameters".into()));
        }
    }
    Ok(pcurve_geometry(spline))
}

pub(super) fn pcurve_geometry(spline: HomogeneousSpline) -> Result<PcurveGeometry, String> {
    let nurbs = spline.into_pcurve().map_err(|error| error.to_string())?;
    Ok(PcurveGeometry::Nurbs { nurbs })
}

pub(super) mod projected;

#[cfg(test)]
mod tests;
