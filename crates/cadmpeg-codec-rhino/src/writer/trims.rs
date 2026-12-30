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
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::numeric::minimum::{narrowed, Minimum};
use cadmpeg_ir::scalar::parameter_in_domain;
use cadmpeg_ir::scalar::{FiniteReal, PositiveLength};
use cadmpeg_lower::point_uses::{departure_from_point, span_samples, Departure};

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
        let allowed = if index == 0 {
            trim.tolerance.max(trim.ends[0].reach)
        } else if index == last {
            trim.tolerance.max(trim.ends[1].reach)
        } else {
            trim.tolerance
        };
        if !distance.is_finite() || distance > allowed {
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
    let (u, v) = super::convert::nurbs_surface_domain(surface).ok_or_else(|| {
        CodecError::NotImplemented("NURBS surface has no active knot domain".into())
    })?;
    Ok([u, v])
}

pub(super) struct RecomputedTrim {
    pub(super) payload: ([u8; 16], Vec<u8>),
    pub(super) domain: [f64; 2],
    pub(super) uv_samples: Option<Vec<Point2>>,
}

pub(super) struct RecomputeTarget<'a, 'b> {
    pub(super) ctx: &'a DecodeContext<'a>,
    pub(super) face_tolerance: f64,
    pub(super) edge: &'a WritableEdge<'b>,
    pub(super) edge_samples: &'a OnceCell<Option<EdgeSamples>>,
    pub(super) ends: [TrimEnd; 2],
    pub(super) reversed: bool,
    pub(super) pcurve_id: &'a cadmpeg_ir::ids::PcurveId,
    pub(super) need_uv: bool,
}

#[derive(Clone, Copy)]
pub(super) struct PlaneFrame {
    pub(super) origin: Point3,
    pub(super) normal: cadmpeg_ir::math::Vector3,
    pub(super) u_axis: cadmpeg_ir::math::Vector3,
    pub(super) allowance: f64,
}

const PULLBACK_MIN_SAMPLES: usize = 17;
// resource-cap: MAX_PULLBACK_SAMPLES = N
const MAX_PULLBACK_SAMPLES: usize = 257;

pub(super) fn recompute_plane_trim(
    target: &RecomputeTarget<'_, '_>,
    vertices: &[super::model::WritableVertex<'_>],
    plane: PlaneFrame,
) -> Result<Option<RecomputedTrim>, CodecError> {
    let RecomputeTarget {
        ctx,
        face_tolerance,
        edge,
        edge_samples,
        ends,
        reversed,
        pcurve_id,
        need_uv,
    } = *target;
    let PlaneFrame {
        origin,
        normal,
        u_axis,
        allowance: plane_allowance,
    } = plane;
    let Ok(payload) = super::generated_projected_brep_c2_curve(
        vertices,
        edge,
        reversed,
        origin,
        normal,
        u_axis,
        plane_allowance,
    ) else {
        return Ok(None);
    };
    let domain = FiniteReal::raw_array(edge.domain);
    let geometry = match edge.curve {
        WritableEdgeCurve::Line(_) => {
            let (from, to) = if reversed {
                (edge.end, edge.start)
            } else {
                (edge.start, edge.end)
            };
            let [u0, v0, _] = super::plane_uv(vertices[from].point, origin, normal, u_axis);
            let [u1, v1, _] = super::plane_uv(vertices[to].point, origin, normal, u_axis);
            let span = domain[1] - domain[0];
            if !(span > 0.0 && span.is_finite()) {
                return Ok(None);
            }
            let dir = Point2::new((u1 - u0) / span, (v1 - v0) / span);
            let line_origin = Point2::new(u0 - dir.u * domain[0], v0 - dir.v * domain[0]);
            let Ok(line) = cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(line_origin, dir)
            else {
                return Ok(None);
            };
            PcurveGeometry::Line(line)
        }
        WritableEdgeCurve::Nurbs(nurbs) => {
            let mut projected = nurbs.clone();
            let mapped = projected.try_map_control_points(|_, point| {
                let uv = super::plane_uv(point.get(), origin, normal, u_axis);
                cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(uv[0], uv[1], 0.0)).ok_or_else(
                    || {
                        cadmpeg_ir::geometry::nurbs::NurbsError::Structure(
                            "non-finite projected point".into(),
                        )
                    },
                )
            });
            if mapped.is_err() {
                return Ok(None);
            }
            if reversed {
                let Ok(degree) = usize::try_from(projected.degree()) else {
                    return Ok(None);
                };
                let sum = projected.knots()[degree] + projected.knots()[projected.pole_count()];
                projected.reverse_parameterization();
                if projected
                    .edit_knots(|knots| {
                        for knot in knots {
                            *knot += sum;
                        }
                    })
                    .is_err()
                {
                    return Ok(None);
                }
            }
            let Ok(pcurve_nurbs) = cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
                projected.degree(),
                projected.knots().to_vec(),
                projected
                    .pole_rows()
                    .raw_points()
                    .into_iter()
                    .map(|point| Point2::new(point.x, point.y))
                    .collect::<Vec<_>>(),
                projected.weights().map(|weights| {
                    weights
                        .into_iter()
                        .map(cadmpeg_ir::scalar::NonZeroReal::get)
                        .collect::<Vec<_>>()
                }),
                projected.periodic(),
            ) else {
                return Ok(None);
            };
            PcurveGeometry::Nurbs {
                nurbs: pcurve_nurbs,
            }
        }
    };
    let candidate = cadmpeg_ir::geometry::pcurve::Pcurve {
        id: pcurve_id.clone(),
        geometry,
        metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::default(),
    };
    let check = WritablePcurve {
        source: &candidate,
        payload: payload.clone(),
        domain_extent_points: Vec::new(),
        domain,
        reversed: false,
    };
    let surface = WritableFaceSurface::Plane {
        origin,
        normal,
        u_axis,
    };
    if validate_trim(
        ctx,
        surface,
        face_tolerance,
        edge,
        edge_samples,
        ends,
        &check,
    )?
    .is_some()
    {
        return Ok(None);
    }
    let uv_samples = if need_uv {
        super::model::sample_plane_edge_uv(ctx, edge, reversed, origin, normal, u_axis)?
    } else {
        None
    };
    Ok(Some(RecomputedTrim {
        payload,
        domain,
        uv_samples,
    }))
}

pub(super) fn recompute_nurbs_trim(
    target: &RecomputeTarget<'_, '_>,
    surface: &NurbsSurface,
    pole_count: i32,
) -> Result<Option<RecomputedTrim>, CodecError> {
    let RecomputeTarget {
        ctx,
        face_tolerance,
        edge,
        edge_samples,
        ends,
        reversed,
        pcurve_id,
        need_uv,
    } = *target;
    let domain = FiniteReal::raw_array(edge.domain);
    if !(domain[1] > domain[0] && domain[0].is_finite() && domain[1].is_finite()) {
        return Ok(None);
    }
    let knots = match edge.curve {
        WritableEdgeCurve::Nurbs(nurbs) => nurbs.knots().as_slice(),
        WritableEdgeCurve::Line(_) => &[],
    };
    let mut parameters = span_samples(domain, knots);
    if parameters.len() < PULLBACK_MIN_SAMPLES {
        let steps = PULLBACK_MIN_SAMPLES - 1;
        for index in 0..=steps {
            let fraction = f64::from(u32::try_from(index).unwrap_or(0))
                / f64::from(u32::try_from(steps).unwrap_or(1));
            parameters.push(domain[0] + (domain[1] - domain[0]) * fraction);
        }
        parameters.sort_by(f64::total_cmp);
        parameters.dedup_by(|right, left| (*right - *left).abs() <= EPS_WRITE_DEGENERATE);
    }
    if parameters.len() < 2 || parameters.len() > MAX_PULLBACK_SAMPLES {
        return Ok(None);
    }
    let mut uvs = Vec::with_capacity(parameters.len());
    let mut seed: Option<Point2> = None;
    for &parameter in &parameters {
        let Some(point) = edge_curve_point(ctx, edge, parameter)? else {
            return Ok(None);
        };
        let Some((uv, _)) = cadmpeg_ir::eval::nurbs_surface_parameter_and_point_near_point(
            EvaluationAdmission::Write(ctx),
            surface,
            point,
            seed,
        )?
        else {
            return Ok(None);
        };
        let uv = uv.get();
        if !uv.u.is_finite() || !uv.v.is_finite() {
            return Ok(None);
        }
        seed = Some(uv);
        uvs.push(uv);
    }
    cadmpeg_ir::geometry::periods::unwrap_lane(surface.parameter_periods(), &mut uvs);
    if reversed {
        uvs.reverse();
        let sum = domain[0] + domain[1];
        parameters = parameters.into_iter().rev().map(|t| sum - t).collect();
        parameters[0] = domain[0];
        if let Some(last) = parameters.last_mut() {
            *last = domain[1];
        }
    }
    let mut curve_knots = Vec::with_capacity(parameters.len() + 2);
    curve_knots.push(parameters[0]);
    curve_knots.extend_from_slice(&parameters);
    if let Some(&last) = parameters.last() {
        curve_knots.push(last);
    }
    let poles: Vec<Point3> = uvs.iter().map(|uv| Point3::new(uv.u, uv.v, 0.0)).collect();
    let Ok(pcurve_nurbs) = cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
        1,
        curve_knots.clone(),
        uvs.clone(),
        None,
        false,
    ) else {
        return Ok(None);
    };
    let Ok(nurbs) =
        cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(1, curve_knots, poles, None, false)
    else {
        return Ok(None);
    };
    let payload = (
        super::NURBS_CURVE_CLASS,
        super::nurbs_curve_payload_dimension(&nurbs, 2)?,
    );
    let candidate = cadmpeg_ir::geometry::pcurve::Pcurve {
        id: pcurve_id.clone(),
        geometry: PcurveGeometry::Nurbs {
            nurbs: pcurve_nurbs,
        },
        metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::default(),
    };
    let check = WritablePcurve {
        source: &candidate,
        payload: payload.clone(),
        domain_extent_points: Vec::new(),
        domain,
        reversed: false,
    };
    let surface_ref = WritableFaceSurface::Nurbs {
        surface,
        pole_count,
    };
    if validate_trim(
        ctx,
        surface_ref,
        face_tolerance,
        edge,
        edge_samples,
        ends,
        &check,
    )?
    .is_some()
    {
        return Ok(None);
    }
    let uv_samples = need_uv.then_some(uvs);
    Ok(Some(RecomputedTrim {
        payload,
        domain,
        uv_samples,
    }))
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

    #[test]
    fn vertex_tolerance_covers_pcurve_endpoint_gap_before_off_edge_check() {
        use super::{trim_fault, EdgeSamples, Trim, TrimEnd};
        use cadmpeg_ir::geometry::pcurve::{LinePcurve, PcurveGeometry};
        use cadmpeg_ir::math::{Point2, Point3};

        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let line = PcurveGeometry::Line(
            LinePcurve::try_new(Point2::new(0.0, 0.015), Point2::new(1.0, 0.0)).expect("line"),
        );
        let along = |t: f64| Ok(Some(Point3::new(t, 0.0, 0.0)));
        let edge = EdgeSamples::of([0.0, 1.0], &[], along)
            .expect("edge")
            .expect("samples");
        let trim = Trim {
            pcurve: &line,
            interval: [0.0, 1.0],
            ends: [
                TrimEnd {
                    point: Point3::new(0.0, 0.0, 0.0),
                    reach: 0.02,
                },
                TrimEnd {
                    point: Point3::new(1.0, 0.0, 0.0),
                    reach: 0.02,
                },
            ],
            tolerance: 0.001,
        };
        let image = |uv: Point2| Ok(Ok(Point3::new(uv.u, uv.v, 0.0)));
        // The interior still misses the edge at 0.015 > 0.001, so check a line
        // that leaves the edge only at its start end (0.015 at u=0, 0 at u=1).
        let fault = trim_fault(&ctx, &trim, &edge, along, image).expect("run");
        assert!(matches!(fault, Some(super::TrimFault::OffEdge(_))));
        let sloped = PcurveGeometry::Line(
            LinePcurve::try_new(Point2::new(0.0, 0.015), Point2::new(1.0, -0.015)).expect("line"),
        );
        let start_only = Trim {
            pcurve: &sloped,
            ends: [
                TrimEnd {
                    point: Point3::new(0.0, 0.0, 0.0),
                    reach: 0.02,
                },
                TrimEnd {
                    point: Point3::new(1.0, 0.0, 0.0),
                    reach: 0.001,
                },
            ],
            ..trim
        };
        // Only the end-point check should allow 0.015 within reach 0.02.
        let seen = std::cell::RefCell::new(Vec::new());
        let res = trim_fault(&ctx, &start_only, &edge, along, |uv| {
            seen.borrow_mut().push(uv.u);
            Ok(Ok(Point3::new(uv.u, uv.v, 0.0)))
        })
        .expect("run");
        assert!(matches!(res, Some(super::TrimFault::OffEdge(_))));
        assert!(
            seen.borrow().len() >= 2,
            "start sample must pass within vertex reach: {:?}",
            seen.borrow()
        );
    }
}
