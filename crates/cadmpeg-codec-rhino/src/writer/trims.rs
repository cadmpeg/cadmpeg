// SPDX-License-Identifier: Apache-2.0
//! Whether a trim runs along its edge: the image of its parameter curve
//! through the surface of its face, sampled against the edge curve and the
//! vertices of its coedge.

use std::cell::OnceCell;

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::point_uses::{departure_from_point, span_samples, Departure};
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode::{nurbs_surface_point, pcurve_uv};
use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::math::minimum::{narrowed, Minimum};
use cadmpeg_ir::math::{parameter_in_domain, Point2, Point3};
use cadmpeg_ir::scalar::{FiniteReal, PositiveLength};

use super::model::{WritableEdge, WritableEdgeCurve, WritableFaceSurface, WritablePcurve};
use super::EPS_WRITE_DEGENERATE;

const CLOSEST_POINT_STEPS: u32 = 48;

/// A vertex of a trim and how far from it the trim may end.
#[derive(Clone, Copy)]
pub(super) struct TrimEnd {
    pub(super) point: Point3,
    pub(super) reach: f64,
}

struct Trim<'a> {
    pcurve: &'a PcurveGeometry,
    interval: [f64; 2],
    ends: [TrimEnd; 2],
    tolerance: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum TrimFault {
    NoEdgePoint,
    NoParameters,
    OutsideDomain,
    NoImage,
    OffEdge(f64),
    OffStart(f64),
    OffEnd(f64),
}

impl TrimFault {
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

fn trim_tolerance(face: f64, edge: Option<PositiveLength>, fit: Option<FitTolerance>) -> f64 {
    face.max(edge.map_or(0.0, PositiveLength::get))
        .max(fit.map_or(0.0, FitTolerance::get))
}

pub(super) struct EdgeSamples {
    parameters: Vec<f64>,
    points: Vec<Point3>,
    finite: bool,
}

impl EdgeSamples {
    fn of(
        domain: [f64; 2],
        knots: &[f64],
        along: impl Fn(f64) -> Result<Option<Point3>, CodecError>,
    ) -> Result<Option<Self>, CodecError> {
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

fn trim_fault(
    ctx: &DecodeContext<'_>,
    trim: &Trim<'_>,
    edge: &EdgeSamples,
    along: impl Fn(f64) -> Result<Option<Point3>, CodecError>,
    image: impl Fn(Point2) -> Result<Result<Point3, TrimFault>, CodecError>,
) -> Result<Option<TrimFault>, CodecError> {
    let within = |distance: f64| distance.is_finite() && distance <= trim.tolerance;
    let off_end = |point: Point3, end: TrimEnd| {
        let distance = point.distance(end.point);
        (!distance.is_finite() || distance > trim.tolerance.max(end.reach)).then_some(distance)
    };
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
            if let Some(distance) = off_end(point, trim.ends[0]) {
                return Ok(Some(TrimFault::OffStart(distance)));
            }
        }
        if index == last {
            if let Some(distance) = off_end(point, trim.ends[1]) {
                return Ok(Some(TrimFault::OffEnd(distance)));
            }
        }
    }
    Ok(None)
}

pub(super) fn validate_trim(
    ctx: &DecodeContext<'_>,
    surface: WritableFaceSurface<'_>,
    face_tolerance: f64,
    edge: &WritableEdge<'_>,
    edge_samples: &OnceCell<Option<EdgeSamples>>,
    ends: [TrimEnd; 2],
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
        if !inside(uv) {
            return Ok(Err(TrimFault::OutsideDomain));
        }
        Ok(surface_image(ctx, surface, uv)?.ok_or(TrimFault::NoImage))
    })?;
    Ok(fault.map(finding))
}

pub(super) fn validate_singular_trim(
    ctx: &DecodeContext<'_>,
    surface: WritableFaceSurface<'_>,
    vertex: TrimEnd,
    explicit: &WritablePcurve<'_>,
) -> Result<Option<String>, CodecError> {
    let pcurve = explicit.source;
    let departure = departure_from_point(
        EvaluationAdmission::Write(ctx),
        &pcurve.geometry,
        Some(explicit.domain),
        vertex.point,
        trim_tolerance(vertex.reach, None, pcurve.fit_tolerance()),
        |uv| surface_image(ctx, surface, uv),
    )?;
    let id = pcurve.id.as_str();
    Ok(departure.map(|departure| match departure {
        Departure::NoParameters => no_parameters(id),
        Departure::NoImage => no_image(id),
        Departure::Apart(distance) => {
            format!("pcurve {id} of a singular trim leaves its vertex by {distance}")
        }
    }))
}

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

fn parameters_at(
    ctx: &DecodeContext<'_>,
    pcurve: &PcurveGeometry,
    parameter: f64,
) -> Result<Option<Point2>, ResourceLimit> {
    pcurve_uv(EvaluationAdmission::Write(ctx), pcurve, parameter)
        .map(|uv| Some(uv.get()))
        .or_else(cadmpeg_ir::eval::EvaluationFailure::non_finite)
}

pub(super) fn pcurve_knots(pcurve: &PcurveGeometry) -> &[f64] {
    match pcurve {
        PcurveGeometry::Nurbs { nurbs } => nurbs.knots(),
        _ => &[],
    }
}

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

fn closest_edge_distance(
    samples: &EdgeSamples,
    along: impl Fn(f64) -> Result<Option<Point3>, CodecError>,
    point: Point3,
    tolerance: f64,
    hint: &mut usize,
    distances: &mut Vec<f64>,
) -> Result<f64, CodecError> {
    let count = samples.points.len();
    distances.resize(count, f64::NAN);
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
        Ok::<_, CodecError>(
            along(parameter)?.map_or(f64::INFINITY, |sample| sample.distance(point)),
        )
    })?;
    Ok(closest.map_or(f64::INFINITY, |closest| closest.value))
}

pub(super) fn refine_closest<E>(
    parameters: &[f64],
    distances: &[f64],
    enough: f64,
    mut distance: impl FnMut(f64) -> Result<f64, E>,
) -> Result<Option<Minimum>, E> {
    let Some((closest, least)) = distances
        .iter()
        .copied()
        .enumerate()
        .min_by(|left, right| left.1.total_cmp(&right.1))
    else {
        return Ok(None);
    };
    let beside = |index: Option<usize>| {
        index
            .and_then(|index| parameters.get(index))
            .copied()
            .unwrap_or(parameters[closest])
    };
    let start = Minimum {
        parameter: parameters[closest],
        value: least,
    };
    let bracket = [
        beside(closest.checked_sub(1)),
        beside(closest.checked_add(1)),
    ];
    let least = narrowed(bracket, start, CLOSEST_POINT_STEPS, enough, &mut distance)?;
    // On a closed curve the first and the last sample are one point, and the
    // closest point may lie beside the other of the two.
    let last = distances.len() - 1;
    let far_side = match closest {
        0 if last > 1 && distances[last] < distances[1] => [last - 1, last],
        _ if closest == last && last > 1 && distances[0] < distances[last - 1] => [0, 1],
        _ => return Ok(Some(least)),
    };
    let bracket = far_side.map(|index| beside(Some(index)));
    narrowed(bracket, least, CLOSEST_POINT_STEPS, enough, distance).map(Some)
}

#[cfg(test)]
mod tests {
    use super::refine_closest;
    use std::convert::Infallible;
    use std::f64::consts::TAU;

    #[test]
    fn the_closest_point_beside_the_seam_of_a_closed_edge_is_found_from_either_end() {
        let samples = (0..=16)
            .map(|index| TAU * f64::from(index) / 16.0)
            .collect::<Vec<_>>();
        for (nearest, seam_values) in [(0.02, [0.02, 0.01]), (TAU - 0.02, [0.01, 0.02])] {
            let distance = |at: f64| (0.5 * (at - nearest)).sin().abs();
            let mut distances = samples.iter().map(|at| distance(*at)).collect::<Vec<_>>();
            // Rounding decides which of the two equal samples is the least.
            distances[0] = seam_values[0];
            distances[16] = seam_values[1];
            let found = refine_closest(&samples, &distances, 1.0e-9, |at| {
                Ok::<_, Infallible>(distance(at))
            })
            .unwrap()
            .expect("a closest point");
            assert!(found.value <= 1.0e-9, "{nearest}: {found:?}");
        }
    }
}
