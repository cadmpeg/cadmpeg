// SPDX-License-Identifier: Apache-2.0
//! Whether a trim runs along its edge: the image of its parameter curve
//! through the surface of its face, sampled against the edge curve and the
//! vertices of its coedge.

use std::cell::OnceCell;

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode::{nurbs_surface_point, pcurve_uv};
use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::math::{interpolate, parameter_in_domain, Point2, Point3};
use cadmpeg_ir::scalar::{FiniteReal, PositiveLength};

use super::model::{WritableEdge, WritableEdgeCurve, WritableFaceSurface, WritablePcurve};
use super::EPS_WRITE_DEGENERATE;

/// Samples per knot span of a trim or of its edge curve.
const TRIM_SAMPLES_PER_SPAN: u32 = 16;
/// Golden-section steps that refine the closest edge parameter to a trim
/// sample.
const CLOSEST_POINT_STEPS: usize = 48;

/// A parameter curve over the interval a trim runs, and what its image has to
/// meet.
pub(super) struct Trim<'a> {
    pub(super) pcurve: &'a PcurveGeometry,
    pub(super) interval: [f64; 2],
    /// The vertices at the start and at the end of `interval`.
    pub(super) ends: [Point3; 2],
    /// See [`trim_tolerance`].
    pub(super) tolerance: f64,
}

/// Why a trim does not run along its edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum TrimFault {
    /// The edge curve has no point at a sample of its domain.
    NoEdgePoint,
    /// The pcurve has no parameters at a sample of its interval.
    NoParameters,
    /// The pcurve leaves the parameter domain of the surface.
    OutsideDomain,
    /// The surface has no point at the parameters of a sample.
    NoImage,
    /// The image of a sample lies this far off the edge curve.
    OffEdge(f64),
    /// The image of the first sample lies this far off the start vertex.
    OffStart(f64),
    /// The image of the last sample lies this far off the end vertex.
    OffEnd(f64),
}

impl TrimFault {
    /// The finding for the pcurve record `pcurve` along the curve record
    /// `edge_curve`.
    fn finding(self, pcurve: &str, edge_curve: &str) -> String {
        match self {
            Self::NoEdgePoint => {
                format!("edge curve {edge_curve} cannot be evaluated over its edge domain")
            }
            Self::NoParameters => no_parameters(pcurve),
            Self::OutsideDomain => {
                format!("pcurve {pcurve} leaves its NURBS surface parameter domain")
            }
            Self::NoImage => no_image(pcurve),
            Self::OffEdge(distance) => {
                format!("pcurve {pcurve} misses edge curve {edge_curve} by {distance}")
            }
            Self::OffStart(distance) => {
                format!("pcurve {pcurve} misses the start vertex of its coedge by {distance}")
            }
            Self::OffEnd(distance) => {
                format!("pcurve {pcurve} misses the end vertex of its coedge by {distance}")
            }
        }
    }
}

fn no_parameters(pcurve: &str) -> String {
    format!("pcurve {pcurve} cannot be evaluated over its parameter interval")
}

fn no_image(pcurve: &str) -> String {
    format!("pcurve {pcurve} cannot be evaluated through its NURBS surface")
}

/// The tolerance a trim is checked with: the largest of the face tolerance,
/// the edge tolerance and the fit tolerance of the pcurve record written.
pub(super) fn trim_tolerance(
    face: f64,
    edge: Option<PositiveLength>,
    fit: Option<FitTolerance>,
) -> f64 {
    face.max(edge.map_or(0.0, PositiveLength::get))
        .max(fit.map_or(0.0, FitTolerance::get))
}

/// An edge curve sampled at `parameters`, and whether every point is
/// finite.
pub(super) struct EdgeSamples {
    parameters: Vec<f64>,
    points: Vec<Point3>,
    finite: bool,
}

impl EdgeSamples {
    /// The samples of the edge curve `along` over the spans of `domain`
    /// between `knots`, `None` where the curve has no point at one of them.
    pub(super) fn of<E>(
        domain: [f64; 2],
        knots: &[f64],
        along: impl Fn(f64) -> Result<Option<Point3>, E>,
    ) -> Result<Option<Self>, E> {
        let parameters = span_samples(domain, knots);
        let mut points = Vec::with_capacity(parameters.len());
        for parameter in &parameters {
            match along(*parameter)? {
                Some(point) => points.push(point),
                None => return Ok(None),
            }
        }
        Ok(Some(Self {
            finite: points.iter().all(Point3::is_finite),
            parameters,
            points,
        }))
    }
}

/// Why `trim` does not run along the edge curve `along`, from its start
/// vertex to its end vertex, and `None` where it does. `image` takes the
/// surface parameters of a sample to space. The pcurve and the edge are
/// parameterized independently: each sample is measured against the closest
/// point of the edge curve.
pub(super) fn trim_fault<E: From<ResourceLimit>>(
    ctx: &DecodeContext<'_>,
    trim: &Trim<'_>,
    edge: &EdgeSamples,
    along: impl Fn(f64) -> Result<Option<Point3>, E>,
    image: impl Fn(Point2) -> Result<Result<Point3, TrimFault>, E>,
) -> Result<Option<TrimFault>, E> {
    let within = |distance: f64| distance.is_finite() && distance <= trim.tolerance;
    let samples = span_samples(trim.interval, pcurve_knots(trim.pcurve));
    let last = samples.len() - 1;
    let mut closest_sample = 0;
    let mut sample_distances = Vec::new();
    for (index, parameter) in samples.into_iter().enumerate() {
        let Some(uv) = parameters_at(ctx, trim.pcurve, parameter)? else {
            return Ok(Some(TrimFault::NoParameters));
        };
        let point = match image(uv)? {
            Ok(point) => point,
            Err(fault) => return Ok(Some(fault)),
        };
        let distance = closest_edge_distance(
            edge,
            &along,
            point,
            trim.tolerance,
            &mut closest_sample,
            &mut sample_distances,
        )?;
        if !within(distance) {
            return Ok(Some(TrimFault::OffEdge(distance)));
        }
        if index == 0 {
            let distance = point.distance(trim.ends[0]);
            if !within(distance) {
                return Ok(Some(TrimFault::OffStart(distance)));
            }
        }
        if index == last {
            let distance = point.distance(trim.ends[1]);
            if !within(distance) {
                return Ok(Some(TrimFault::OffEnd(distance)));
            }
        }
    }
    Ok(None)
}

/// Checks that `explicit`, mapped through the surface of its face, runs along
/// `edge` between the coedge's start and end vertices `ends`, and returns the
/// finding where it does not.
///
/// `face_tolerance` is the IR-stated tolerance `stated_write_tolerance`
/// gives. `edge_samples` holds the samples of `edge` once a trim along it
/// computed them.
pub(super) fn validate_trim(
    ctx: &DecodeContext<'_>,
    surface: WritableFaceSurface<'_>,
    face_tolerance: f64,
    edge: &WritableEdge<'_>,
    edge_samples: &OnceCell<Option<EdgeSamples>>,
    ends: [Point3; 2],
    explicit: &WritablePcurve<'_>,
) -> Result<Option<String>, CodecError> {
    let domain = match surface {
        WritableFaceSurface::Plane { .. } => None,
        WritableFaceSurface::Nurbs { surface, .. } => Some(surface_domain(surface)?),
    };
    let inside = |uv: Point2| {
        domain.is_none_or(|[u, v]| {
            parameter_in_domain(uv.u, u, EPS_WRITE_DEGENERATE)
                && parameter_in_domain(uv.v, v, EPS_WRITE_DEGENERATE)
        })
    };
    let pcurve = explicit.source;
    let finding = |fault: TrimFault| fault.finding(pcurve.id.as_str(), edge.curve_id);
    if !explicit.domain_extent_points.iter().all(|uv| inside(*uv)) {
        return Ok(Some(finding(TrimFault::OutsideDomain)));
    }
    let along = |parameter: f64| edge_curve_point(ctx, edge, parameter);
    let samples = match edge_samples.get() {
        Some(samples) => samples,
        None => {
            let knots = match edge.curve {
                WritableEdgeCurve::Nurbs(nurbs) => nurbs.knots().as_slice(),
                WritableEdgeCurve::Line(_) => &[],
            };
            let samples = EdgeSamples::of(FiniteReal::raw_array(edge.domain), knots, along)?;
            edge_samples.get_or_init(|| samples)
        }
    };
    let Some(samples) = samples else {
        return Ok(Some(finding(TrimFault::NoEdgePoint)));
    };
    let trim = Trim {
        pcurve: &pcurve.geometry,
        interval: explicit.domain,
        ends: if explicit.reversed {
            [ends[1], ends[0]]
        } else {
            ends
        },
        tolerance: trim_tolerance(
            face_tolerance,
            edge.source.tolerance,
            pcurve.fit_tolerance(),
        ),
    };
    let fault = trim_fault(ctx, &trim, samples, along, |uv| {
        // A non-finite pcurve point fails the domain test.
        if !inside(uv) {
            return Ok(Err(TrimFault::OutsideDomain));
        }
        Ok::<_, CodecError>(surface_image(ctx, surface, uv)?.ok_or(TrimFault::NoImage))
    })?;
    Ok(fault.map(finding))
}

/// Checks that the image of a singular trim's pcurve through its face's
/// surface stays at the trim's vertex, and returns the finding where it does
/// not. `tolerance` is the larger of the face and edge tolerances.
pub(super) fn validate_singular_trim(
    ctx: &DecodeContext<'_>,
    surface: WritableFaceSurface<'_>,
    tolerance: f64,
    vertex: Point3,
    explicit: &WritablePcurve<'_>,
) -> Result<Option<String>, CodecError> {
    let pcurve = explicit.source;
    let tolerance = trim_tolerance(tolerance, None, pcurve.fit_tolerance());
    for parameter in span_samples(explicit.domain, pcurve_knots(&pcurve.geometry)) {
        let Some(uv) = parameters_at(ctx, &pcurve.geometry, parameter)? else {
            return Ok(Some(no_parameters(pcurve.id.as_str())));
        };
        let Some(point) = surface_image(ctx, surface, uv)? else {
            return Ok(Some(no_image(pcurve.id.as_str())));
        };
        let distance = point.distance(vertex);
        if !distance.is_finite() || distance > tolerance {
            return Ok(Some(format!(
                "pcurve {} of a singular trim leaves its vertex by {distance}",
                pcurve.id.as_str()
            )));
        }
    }
    Ok(None)
}

/// The parameter domain of `surface`, u then v.
fn surface_domain(surface: &NurbsSurface) -> Result<[[f64; 2]; 2], CodecError> {
    let degree = |degree: u32| {
        usize::try_from(degree)
            .map_err(|_| CodecError::Malformed("Rhino count exceeds address space".into()))
    };
    Ok([
        [
            surface.u_knots()[degree(surface.u_degree())?],
            surface.u_knots()[surface.u_count()],
        ],
        [
            surface.v_knots()[degree(surface.v_degree())?],
            surface.v_knots()[surface.v_count()],
        ],
    ])
}

/// The point of `surface` at `uv`: a non-finite point as it is, `None` where
/// the surface has no point there.
fn surface_image(
    ctx: &DecodeContext<'_>,
    surface: WritableFaceSurface<'_>,
    uv: Point2,
) -> Result<Option<Point3>, ResourceLimit> {
    match surface {
        WritableFaceSurface::Plane {
            origin,
            normal,
            u_axis,
        } => Ok(Some(
            origin
                .translated(u_axis, uv.u)
                .translated(normal.cross(u_axis), uv.v),
        )),
        WritableFaceSurface::Nurbs { surface, .. } => {
            nurbs_surface_point(EvaluationAdmission::Write(ctx), surface, uv.u, uv.v)
                .map(|point| Some(point.get()))
                .or_else(cadmpeg_ir::eval::EvaluationFailure::non_finite)
        }
    }
}

/// The surface parameters of `pcurve` at `parameter`: a non-finite pair as it
/// is, `None` where the pcurve has no parameters there.
fn parameters_at(
    ctx: &DecodeContext<'_>,
    pcurve: &PcurveGeometry,
    parameter: f64,
) -> Result<Option<Point2>, ResourceLimit> {
    pcurve_uv(EvaluationAdmission::Write(ctx), pcurve, parameter)
        .map(|uv| Some(uv.get()))
        .or_else(cadmpeg_ir::eval::EvaluationFailure::non_finite)
}

/// The knots of a spline pcurve, none for the other kinds.
pub(super) fn pcurve_knots(pcurve: &PcurveGeometry) -> &[f64] {
    match pcurve {
        PcurveGeometry::Nurbs { nurbs } => nurbs.knots(),
        _ => &[],
    }
}

/// The point of `edge`'s curve at `parameter`: a non-finite point as it is,
/// `None` where the curve has no point there.
fn edge_curve_point(
    ctx: &DecodeContext<'_>,
    edge: &WritableEdge<'_>,
    parameter: f64,
) -> Result<Option<Point3>, CodecError> {
    let parameter = FiniteReal::new(parameter)
        .ok_or_else(|| CodecError::malformed("non-finite edge sample parameter"))?;
    match edge.curve.point(ctx, parameter) {
        Ok(point) => Ok(Some(point.get())),
        Err(failure) => Ok(failure.non_finite()?),
    }
}

/// Parameters that split `domain` at `knots` into spans, each sampled
/// `TRIM_SAMPLES_PER_SPAN` times.
pub(super) fn span_samples(domain: [f64; 2], knots: &[f64]) -> Vec<f64> {
    let mut breaks = vec![domain[0], domain[1]];
    breaks.extend(
        knots
            .iter()
            .copied()
            .filter(|value| *value > domain[0] && *value < domain[1]),
    );
    breaks.sort_by(f64::total_cmp);
    breaks.dedup();
    let mut samples = Vec::new();
    for span in breaks.windows(2) {
        for step in 0..TRIM_SAMPLES_PER_SPAN {
            let fraction = f64::from(step) / f64::from(TRIM_SAMPLES_PER_SPAN);
            if let Some(sample) = interpolate(span[0], span[1], fraction) {
                samples.push(sample.get());
            }
        }
    }
    samples.push(domain[1]);
    samples
}

/// The distance from `point` to the edge curve `along`: the closest of the
/// edge's samples, refined by golden-section search over the sample spans on
/// either side of it. A distance within `tolerance` is returned as soon as
/// one is found, since refinement only lowers it. The scan runs outward
/// from sample `hint` and stores in `hint` the sample it found closest.
/// `distances` is scratch space for the sample distances.
fn closest_edge_distance<E>(
    samples: &EdgeSamples,
    along: impl Fn(f64) -> Result<Option<Point3>, E>,
    point: Point3,
    tolerance: f64,
    hint: &mut usize,
    distances: &mut Vec<f64>,
) -> Result<f64, E> {
    let count = samples.points.len();
    distances.resize(count, f64::NAN);
    // A NaN distance can order first under `total_cmp`, so only finite
    // distances end the scan early.
    let early = samples.finite && point.is_finite() && tolerance.is_finite();
    let start = *hint;
    let outward = (0..count)
        .flat_map(|step| {
            [
                start.checked_add(step).filter(|index| *index < count),
                start.checked_sub(step).filter(|_| step > 0),
            ]
        })
        .flatten();
    for index in outward {
        let distance = samples.points[index].distance(point);
        if early && distance <= tolerance {
            *hint = index;
            return Ok(distance);
        }
        distances[index] = distance;
    }
    if let Some((closest, least)) = distances
        .iter()
        .copied()
        .enumerate()
        .min_by(|left, right| left.1.total_cmp(&right.1))
    {
        *hint = closest;
        if least <= tolerance {
            return Ok(least);
        }
    }
    let closest = refine_closest(&samples.parameters, distances, tolerance, |parameter| {
        Ok::<_, E>(along(parameter)?.map_or(f64::INFINITY, |sample| sample.distance(point)))
    })?;
    Ok(closest.map_or(f64::INFINITY, |(_, distance)| distance))
}

/// The parameter where `distance` is least and that distance: the sample of
/// `parameters` with the least of `distances`, refined by golden-section
/// search over the sample spans on either side of it. The search stops at
/// the first distance within `enough`. `None` where there are no samples.
pub(super) fn refine_closest<E>(
    parameters: &[f64],
    distances: &[f64],
    enough: f64,
    mut distance: impl FnMut(f64) -> Result<f64, E>,
) -> Result<Option<(f64, f64)>, E> {
    let Some((closest, least)) = distances
        .iter()
        .copied()
        .enumerate()
        .min_by(|left, right| left.1.total_cmp(&right.1))
    else {
        return Ok(None);
    };
    let mut best = (parameters[closest], least);
    let mut measure = |parameter: Option<FiniteReal>| -> Result<f64, E> {
        let Some(parameter) = parameter else {
            return Ok(f64::INFINITY);
        };
        let measured = distance(parameter.get())?;
        if measured < best.1 {
            best = (parameter.get(), measured);
        }
        Ok(measured)
    };
    let ratio = (5.0_f64.sqrt() - 1.0) / 2.0;
    let at = |a: f64, b: f64, fraction: f64| interpolate(a, b, fraction);
    let mut a = closest
        .checked_sub(1)
        .map_or(parameters[closest], |index| parameters[index]);
    let mut b = parameters
        .get(closest + 1)
        .copied()
        .unwrap_or(parameters[closest]);
    let mut fc = measure(at(a, b, 1.0 - ratio))?;
    let mut fd = measure(at(a, b, ratio))?;
    for _ in 0..CLOSEST_POINT_STEPS {
        if fc.min(fd) <= enough {
            break;
        }
        if fc < fd {
            b = at(a, b, ratio).map_or(b, FiniteReal::get);
            fd = fc;
            fc = measure(at(a, b, 1.0 - ratio))?;
        } else {
            a = at(a, b, 1.0 - ratio).map_or(a, FiniteReal::get);
            fc = fd;
            fd = measure(at(a, b, ratio))?;
        }
    }
    Ok(Some(best))
}
