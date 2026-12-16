// SPDX-License-Identifier: Apache-2.0
//! The NURBS edge-pcurve inverse: strict and extended isocurve candidates,
//! endpoint and deviation sampling, degree-one caches, and the ruled-line
//! inverse.

use cadmpeg_core::convert::f64_from_index;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_ir::eval::{nurbs_curve_parameter_domain, nurbs_pcurve_uv, nurbs_surface_isocurve};
use cadmpeg_ir::geometry::nurbs::SurfaceParameterAxis;
use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::units::FinitePoint3;

use super::super::{resolve_axis_candidates, InverseResolution};
use super::nurbs_strict_isocurve_pcurve;
use crate::xt::emitted::evaluate;

/// Endpoint tolerance, in millimetres, of a NURBS edge curve's inverse.
const NURBS_ENDPOINT_TOLERANCE_MM: f64 = 1.0e-6;

#[cfg(test)]
mod tests;

#[derive(Debug)]
pub(crate) enum NurbsPcurveFailure {
    Carrier(cadmpeg_ir::geometry::nurbs::NurbsError),
    Resource(cadmpeg_core::CodecError),
}

impl From<cadmpeg_ir::geometry::nurbs::NurbsError> for NurbsPcurveFailure {
    fn from(error: cadmpeg_ir::geometry::nurbs::NurbsError) -> Self {
        Self::Carrier(error)
    }
}

impl From<cadmpeg_core::decode::ResourceLimit> for NurbsPcurveFailure {
    fn from(limit: cadmpeg_core::decode::ResourceLimit) -> Self {
        Self::Resource(limit.into())
    }
}

impl From<cadmpeg_core::CodecError> for NurbsPcurveFailure {
    fn from(error: cadmpeg_core::CodecError) -> Self {
        Self::Resource(error)
    }
}

fn extended_nurbs_isocurve_axis_candidate(
    ctx: &DecodeContext<'_>,
    surface: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
    curve: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    fixed_axis: SurfaceParameterAxis,
) -> Result<InverseResolution<PcurveGeometry>, NurbsPcurveFailure> {
    let (fixed_degree, fixed_count, fixed_knots, fixed_periodic) = match fixed_axis {
        SurfaceParameterAxis::U => (
            surface.u_degree(),
            surface.u_count(),
            surface.u_knots(),
            surface.u_periodic(),
        ),
        SurfaceParameterAxis::V => (
            surface.v_degree(),
            surface.v_count(),
            surface.v_knots(),
            surface.v_periodic(),
        ),
    };
    let (varying_degree, varying_count, varying_knots, varying_periodic) = match fixed_axis {
        SurfaceParameterAxis::U => (
            surface.v_degree(),
            surface.v_count(),
            surface.v_knots(),
            surface.v_periodic(),
        ),
        SurfaceParameterAxis::V => (
            surface.u_degree(),
            surface.u_count(),
            surface.u_knots(),
            surface.u_periodic(),
        ),
    };
    if fixed_periodic || varying_periodic || curve.periodic() || curve.degree() != varying_degree {
        return Ok(InverseResolution::NoMatch);
    }
    let Some(fixed_domain) = super::nurbs_active_domain(fixed_knots, fixed_degree, fixed_count)
    else {
        return Ok(InverseResolution::NoMatch);
    };
    let Some(varying_domain) =
        super::nurbs_active_domain(varying_knots, varying_degree, varying_count)
    else {
        return Ok(InverseResolution::NoMatch);
    };
    let Some(curve_domain) = nurbs_curve_parameter_domain(curve)
        .map(cadmpeg_ir::topology::IncreasingParameterInterval::endpoints)
    else {
        return Ok(InverseResolution::NoMatch);
    };
    if curve_domain[0] > varying_domain[0] || curve_domain[1] < varying_domain[1] {
        return Ok(InverseResolution::NoMatch);
    }

    let mut fixed_values = vec![fixed_domain[0], fixed_domain[1]];
    let overlap = [
        curve_domain[0].max(varying_domain[0]),
        curve_domain[1].min(varying_domain[1]),
    ];
    if overlap[0] < overlap[1] {
        let parameter = overlap[0].midpoint(overlap[1]);
        let point = evaluate::nurbs_curve_point(ctx, curve, parameter)?;
        if let Some(point) = point {
            let tolerance = super::super::inverse_coordinate_tolerance(
                super::admitted_surface_poles(surface)
                    .map(FinitePoint3::get)
                    .chain(std::iter::once(point.get())),
            );
            if let Some(parameters) =
                evaluate::nurbs_surface_parameter_near_point(ctx, surface, point.get(), None)?
            {
                let mapped =
                    evaluate::nurbs_surface_point(ctx, surface, parameters.u, parameters.v)?;
                if mapped
                    .is_some_and(|mapped| Point3::distance(point.get(), mapped.get()) <= tolerance)
                {
                    fixed_values.push(match fixed_axis {
                        SurfaceParameterAxis::U => parameters.u,
                        SurfaceParameterAxis::V => parameters.v,
                    });
                }
            }
        }
    }
    let parameter_tolerance = (super::super::INVERSE_PARAMETER_TOLERANCE * fixed_domain[1]
        - super::super::INVERSE_PARAMETER_TOLERANCE * fixed_domain[0])
        .abs();
    let mut unique_fixed_values = Vec::new();
    for value in fixed_values {
        if value.is_finite()
            && value >= fixed_domain[0] - parameter_tolerance
            && value <= fixed_domain[1] + parameter_tolerance
            && !unique_fixed_values
                .iter()
                .any(|known: &f64| (value - *known).abs() <= parameter_tolerance)
        {
            unique_fixed_values.push(value.clamp(fixed_domain[0], fixed_domain[1]));
        }
    }
    // The clamp does not vary with the candidate value, and the first candidate
    // already reaches it, so it is minted once here.
    let clamped = if unique_fixed_values.is_empty() {
        None
    } else {
        super::clamp_nurbs_curve_to_domain(curve, varying_domain)?
    };
    let Some(clamped) = clamped else {
        return Ok(InverseResolution::NoMatch);
    };
    let mut matched = None;
    for fixed in unique_fixed_values {
        if nurbs_surface_isocurve(ctx, surface, fixed_axis, fixed)?
            .is_some_and(|expected| super::nurbs_representation_matches(&expected, &clamped))
        {
            if matched.is_some() {
                return Ok(InverseResolution::Ambiguous);
            }
            matched = Some(fixed);
        }
    }
    let Some(fixed) = matched else {
        return Ok(InverseResolution::NoMatch);
    };
    Ok(super::isoparametric_line_pcurve(fixed_axis, fixed))
}

fn extended_nurbs_isocurve_pcurve(
    ctx: &DecodeContext<'_>,
    surface: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
    curve: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
) -> Result<InverseResolution<PcurveGeometry>, NurbsPcurveFailure> {
    Ok(resolve_axis_candidates([
        extended_nurbs_isocurve_axis_candidate(ctx, surface, curve, SurfaceParameterAxis::U)?,
        extended_nurbs_isocurve_axis_candidate(ctx, surface, curve, SurfaceParameterAxis::V)?,
    ]))
}

pub(crate) fn nurbs_isocurve_pcurve(
    ctx: &DecodeContext<'_>,
    surface: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
    curve: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
) -> Result<InverseResolution<PcurveGeometry>, NurbsPcurveFailure> {
    match nurbs_strict_isocurve_pcurve(ctx, surface, curve)? {
        InverseResolution::NoMatch => extended_nurbs_isocurve_pcurve(ctx, surface, curve),
        other => Ok(other),
    }
}

#[derive(Clone)]
pub(crate) enum NurbsPcurveResolution {
    Exact(PcurveGeometry),
    Cache {
        geometry: PcurveGeometry,
        fit_tolerance: f64,
    },
    OffSurface,
    NoMatch,
    Ambiguous,
}

fn nurbs_curve_sample_parameters(
    curve: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    range: [f64; 2],
) -> Option<Vec<f64>> {
    let domain = nurbs_curve_parameter_domain(curve)?.endpoints();
    if !range[0].is_finite()
        || !range[1].is_finite()
        || range[0] >= range[1]
        || range[0] < domain[0]
        || range[1] > domain[1]
    {
        return None;
    }
    let mut parameters = vec![range[0], range[1]];
    for span in curve.knots().windows(2) {
        let start = span[0].max(range[0]);
        let end = span[1].min(range[1]);
        if !span[0].is_finite() || !span[1].is_finite() || start >= end {
            continue;
        }
        for index in 0..=super::super::NURBS_CACHE_SAMPLES_PER_SPAN {
            let (Some(position), Some(span_count)) = (
                f64_from_index(index),
                f64_from_index(super::super::NURBS_CACHE_SAMPLES_PER_SPAN),
            ) else {
                return None;
            };
            let fraction = position / span_count;
            let parameter = cadmpeg_ir::math::interpolate(start, end, fraction)?;
            parameters.push(parameter.get());
        }
    }
    parameters.sort_by(f64::total_cmp);
    // Every distinct sample participates in the fit bound, including tiny spans.
    parameters.dedup();
    (!parameters.is_empty()).then_some(parameters)
}

/// The edge points at the two ends of an edge parameter range, and the
/// distance within which a surface point reproduces them.
struct EdgeEndpoints {
    samples: [(f64, Point3); 2],
    tolerance: f64,
}

impl EdgeEndpoints {
    fn new(
        surface: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
        samples: [(f64, Point3); 2],
    ) -> Self {
        // The inverse-projection tolerance of this surface's coordinates
        // against the NURBS endpoint tolerance.
        let tolerance = super::super::looser_tolerance(
            super::super::inverse_coordinate_tolerance(
                super::admitted_surface_poles(surface)
                    .map(FinitePoint3::get)
                    .chain(samples.map(|(_, point)| point)),
            ),
            NURBS_ENDPOINT_TOLERANCE_MM,
        );
        Self { samples, tolerance }
    }

    /// Whether the surface image of `pcurve` at each sample parameter
    /// reproduces the sample point.
    fn reproduced_by(
        &self,
        ctx: &DecodeContext<'_>,
        surface: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
        pcurve: &PcurveGeometry,
    ) -> Result<bool, cadmpeg_core::CodecError> {
        for (parameter, point) in self.samples {
            let Some(uv) = evaluate::pcurve_uv(ctx, pcurve, parameter)? else {
                return Ok(false);
            };
            let uv = uv.get();
            let Some(mapped) = evaluate::nurbs_surface_point(ctx, surface, uv.u, uv.v)? else {
                return Ok(false);
            };
            if Point3::distance(point, mapped.get()) > self.tolerance {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// Whether the surface image of a line edge's pcurve reproduces the line at
/// the line parameters of the edge's two vertices.
///
/// # Errors
///
/// Propagates the evaluator's resource refusal.
pub(crate) fn line_pcurve_reproduces_vertices(
    ctx: &DecodeContext<'_>,
    surface: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
    pcurve: &PcurveGeometry,
    line_origin: Point3,
    line_direction: cadmpeg_ir::math::Vector3,
    vertices: [Point3; 2],
) -> Result<bool, cadmpeg_core::CodecError> {
    let direction_squared = line_direction.x * line_direction.x
        + line_direction.y * line_direction.y
        + line_direction.z * line_direction.z;
    if !direction_squared.is_finite() || direction_squared <= f64::EPSILON {
        return Ok(false);
    }
    let samples = vertices.map(|vertex| {
        let parameter = ((vertex.x - line_origin.x) * line_direction.x
            + (vertex.y - line_origin.y) * line_direction.y
            + (vertex.z - line_origin.z) * line_direction.z)
            / direction_squared;
        (
            parameter,
            Point3::new(
                line_origin.x + parameter * line_direction.x,
                line_origin.y + parameter * line_direction.y,
                line_origin.z + parameter * line_direction.z,
            ),
        )
    });
    EdgeEndpoints::new(surface, samples).reproduced_by(ctx, surface, pcurve)
}

/// The distance, in millimetres, of the surface image of `pcurve` at the ends
/// of `range` from the edge vertices, with the ends paired to the vertex
/// order that gives the smaller distance. `None` when an end does not
/// evaluate.
///
/// # Errors
///
/// Propagates the evaluator's resource refusal.
pub(crate) fn pcurve_vertex_miss(
    ctx: &DecodeContext<'_>,
    surface: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
    pcurve: &PcurveGeometry,
    range: [f64; 2],
    vertices: [Point3; 2],
) -> Result<Option<f64>, cadmpeg_core::CodecError> {
    let mut ends = [Point3::new(0.0, 0.0, 0.0); 2];
    for (end, parameter) in ends.iter_mut().zip(range) {
        let Some(uv) = evaluate::pcurve_uv(ctx, pcurve, parameter)? else {
            return Ok(None);
        };
        let uv = uv.get();
        let Some(mapped) = evaluate::nurbs_surface_point(ctx, surface, uv.u, uv.v)? else {
            return Ok(None);
        };
        *end = mapped.get();
    }
    let direct = Point3::distance(ends[0], vertices[0]).max(Point3::distance(ends[1], vertices[1]));
    let crossed =
        Point3::distance(ends[0], vertices[1]).max(Point3::distance(ends[1], vertices[0]));
    Ok(Some(direct.min(crossed)))
}

fn nurbs_edge_endpoints_on_surface(
    ctx: &DecodeContext<'_>,
    surface: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
    curve: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    range: [f64; 2],
) -> Result<Option<EdgeEndpoints>, cadmpeg_core::CodecError> {
    let Some(first) = evaluate::nurbs_curve_point(ctx, curve, range[0])? else {
        return Ok(None);
    };
    let Some(last) = evaluate::nurbs_curve_point(ctx, curve, range[1])? else {
        return Ok(None);
    };
    let endpoints = EdgeEndpoints::new(surface, [(range[0], first.get()), (range[1], last.get())]);
    let tolerance = endpoints.tolerance;
    let project = |point| -> Result<bool, cadmpeg_core::CodecError> {
        let Some(parameters) =
            evaluate::nurbs_surface_parameter_near_point(ctx, surface, point, None)?
        else {
            return Ok(false);
        };
        let Some(mapped) = evaluate::nurbs_surface_point(ctx, surface, parameters.u, parameters.v)?
        else {
            return Ok(false);
        };
        Ok(Point3::distance(point, mapped.get()) <= tolerance)
    };
    if !project(first.get())? || !project(last.get())? {
        return Ok(None);
    }
    Ok(Some(endpoints))
}

fn nurbs_curve_surface_deviation(
    ctx: &DecodeContext<'_>,
    surface: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
    curve: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    range: [f64; 2],
) -> Result<Option<f64>, NurbsPcurveFailure> {
    let Some(parameters) = nurbs_curve_sample_parameters(curve, range) else {
        return Ok(None);
    };
    let mut seed = None;
    let mut maximum = 0.0_f64;
    for parameter in parameters {
        let Some(point) = evaluate::nurbs_curve_point(ctx, curve, parameter)? else {
            return Ok(None);
        };
        let projected = match seed {
            Some(seed) => {
                evaluate::nurbs_surface_parameter_near_point(ctx, surface, point.get(), Some(seed))?
            }
            None => None,
        };
        let parameters = match projected {
            Some(parameters) => Some(parameters),
            None => evaluate::nurbs_surface_parameter_near_point(ctx, surface, point.get(), None)?,
        };
        let Some(parameters) = parameters else {
            return Ok(None);
        };
        let parameters = parameters.get();
        let Some(surface_point) =
            evaluate::nurbs_surface_point(ctx, surface, parameters.u, parameters.v)?
        else {
            return Ok(None);
        };
        seed = Some(parameters);
        maximum = maximum.max(Point3::distance(point.get(), surface_point.get()));
    }
    Ok(maximum.is_finite().then_some(maximum))
}

/// `parameter` moved by whole periods to the value nearest `seed`, on a
/// periodic axis.
fn parameter_nearest_seed(
    parameter: f64,
    seed: f64,
    knots: &[f64],
    degree: u32,
    count: usize,
    periodic: bool,
) -> f64 {
    let bounds = usize::try_from(degree)
        .ok()
        .and_then(|degree| knots.get(degree))
        .zip(knots.get(count));
    match bounds {
        Some((start, end)) if periodic && start < end => {
            let period = end - start;
            parameter + ((seed - parameter) / period).round() * period
        }
        _ => parameter,
    }
}

/// The surface parameters of one pole of a degree-one curve, on the branch of
/// the preceding pole.
///
/// A seeded inverse stops at a parameter bound, so a pole past a periodic seam
/// stays at the seam. The unseeded inverse reaches that pole, and the period
/// nearest the seed continues the branch across the seam.
fn nurbs_pole_parameters(
    ctx: &DecodeContext<'_>,
    surface: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
    point: cadmpeg_ir::math::Point3,
    seed: Option<cadmpeg_ir::math::Point2>,
) -> Result<Option<cadmpeg_ir::math::Point2>, cadmpeg_core::CodecError> {
    let unseeded = |ctx| {
        evaluate::nurbs_surface_parameter_near_point(ctx, surface, point, None)
            .map(|parameters| parameters.map(cadmpeg_ir::units::FinitePoint2::get))
    };
    let Some(seed) = seed else {
        return unseeded(ctx);
    };
    let miss = |parameters: cadmpeg_ir::math::Point2| {
        evaluate::nurbs_surface_point(ctx, surface, parameters.u, parameters.v)
            .map(|mapped| mapped.map(|mapped| Point3::distance(point, mapped.get())))
    };
    let tolerance = super::super::looser_tolerance(
        super::super::inverse_coordinate_tolerance(
            super::admitted_surface_poles(surface)
                .map(FinitePoint3::get)
                .chain([point]),
        ),
        NURBS_ENDPOINT_TOLERANCE_MM,
    );
    let nearest = |parameters: cadmpeg_ir::math::Point2| {
        cadmpeg_ir::math::Point2::new(
            parameter_nearest_seed(
                parameters.u,
                seed.u,
                surface.u_knots(),
                surface.u_degree(),
                surface.u_count(),
                surface.u_periodic(),
            ),
            parameter_nearest_seed(
                parameters.v,
                seed.v,
                surface.v_knots(),
                surface.v_degree(),
                surface.v_count(),
                surface.v_periodic(),
            ),
        )
    };
    let seeded = evaluate::nurbs_surface_parameter_near_point(ctx, surface, point, Some(seed))?
        .map(cadmpeg_ir::units::FinitePoint2::get)
        .map(nearest);
    let seeded_miss = match seeded {
        Some(parameters) => miss(parameters)?,
        None => None,
    };
    if seeded_miss.is_some_and(|miss| miss <= tolerance) {
        return Ok(seeded);
    }
    let Some(found) = unseeded(ctx)? else {
        return Ok(seeded);
    };
    match (seeded_miss, miss(found)?) {
        (Some(seeded_miss), Some(found_miss)) if seeded_miss <= found_miss => return Ok(seeded),
        (Some(_), None) => return Ok(seeded),
        _ => {}
    }
    Ok(Some(nearest(found)))
}

/// The degree-one pcurve lanes a cached projection states, and the fit
/// tolerance they reach. `None` when the curve is not a degree-one cache
/// candidate or a projection does not land on the surface.
fn nurbs_degree_one_cache_lanes(
    ctx: &DecodeContext<'_>,
    surface: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
    curve: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    range: [f64; 2],
) -> Result<Option<(Vec<cadmpeg_ir::math::Point2>, f64)>, NurbsPcurveFailure> {
    if curve.degree() != 1 || curve.pole_rows().weight_at(0).is_some() || curve.periodic() {
        return Ok(None);
    }
    let mut control_points = Vec::new();
    let mut seed = None;
    for index in 0..curve.pole_count() {
        let Some(point) = curve.pole_rows().point_at(index) else {
            return Ok(None);
        };
        let Some(parameters) = nurbs_pole_parameters(ctx, surface, point.get(), seed)? else {
            return Ok(None);
        };
        seed = Some(parameters);
        control_points.push(parameters);
    }
    let Some(parameters) = nurbs_curve_sample_parameters(curve, range) else {
        return Ok(None);
    };
    let mut fit_tolerance = 0.0_f64;
    for parameter in parameters {
        let Some(model_point) = evaluate::nurbs_curve_point(ctx, curve, parameter)? else {
            return Ok(None);
        };
        let Some(uv) = cadmpeg_ir::eval::finite_or_refusal(nurbs_pcurve_uv(
            ctx,
            1,
            curve.knots(),
            &control_points,
            None,
            parameter,
        ))?
        else {
            return Ok(None);
        };
        let Some(mapped_point) = evaluate::nurbs_surface_point(ctx, surface, uv.u, uv.v)? else {
            return Ok(None);
        };
        fit_tolerance = fit_tolerance.max(Point3::distance(model_point.get(), mapped_point.get()));
    }
    if !fit_tolerance.is_finite() {
        return Ok(None);
    }
    Ok(Some((control_points, fit_tolerance)))
}

fn nurbs_degree_one_cache_pcurve(
    ctx: &DecodeContext<'_>,
    surface: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
    curve: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    range: [f64; 2],
) -> Result<Option<(PcurveGeometry, f64)>, NurbsPcurveFailure> {
    let Some((control_points, fit_tolerance)) =
        nurbs_degree_one_cache_lanes(ctx, surface, curve, range)?
    else {
        return Ok(None);
    };
    let mut knots = Vec::new();
    knots.extend_from_slice(curve.knots());
    let nurbs = PcurveNurbs::from_lanes(1, knots, control_points, None, false)?;
    Ok(Some((PcurveGeometry::Nurbs { nurbs }, fit_tolerance)))
}

pub(crate) fn derive_nurbs_edge_pcurve(
    ctx: &DecodeContext<'_>,
    surface: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
    curve: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    range: [f64; 2],
) -> Result<NurbsPcurveResolution, NurbsPcurveFailure> {
    let Some(endpoints) = nurbs_edge_endpoints_on_surface(ctx, surface, curve, range)? else {
        return Ok(NurbsPcurveResolution::OffSurface);
    };
    if nurbs_curve_surface_deviation(ctx, surface, curve, range)?.is_none() {
        return Ok(NurbsPcurveResolution::NoMatch);
    }
    let isocurve = match nurbs_isocurve_pcurve(ctx, surface, curve)? {
        InverseResolution::Unique(geometry) => {
            if endpoints.reproduced_by(ctx, surface, &geometry)? {
                InverseResolution::Unique(geometry)
            } else {
                InverseResolution::NoMatch
            }
        }
        other => other,
    };
    Ok(match isocurve {
        InverseResolution::Unique(geometry) => NurbsPcurveResolution::Exact(geometry),
        InverseResolution::Ambiguous => NurbsPcurveResolution::Ambiguous,
        InverseResolution::NoMatch => {
            match nurbs_degree_one_cache_pcurve(ctx, surface, curve, range)? {
                Some((geometry, fit_tolerance)) => NurbsPcurveResolution::Cache {
                    geometry,
                    fit_tolerance,
                },
                None => NurbsPcurveResolution::NoMatch,
            }
        }
    })
}

pub(crate) fn ruled_surface_line_pcurve(
    ctx: &DecodeContext<'_>,
    surface: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
    fixed_axis: SurfaceParameterAxis,
    line_origin: cadmpeg_ir::math::Point3,
    line_direction: cadmpeg_ir::math::Vector3,
) -> Result<InverseResolution<PcurveGeometry>, cadmpeg_core::CodecError> {
    let (uc, vc) = (surface.u_count(), surface.v_count());
    let (varying_degree, varying_count, varying_knots, varying_periodic) = match fixed_axis {
        SurfaceParameterAxis::U => (
            surface.v_degree(),
            vc,
            surface.v_knots(),
            surface.v_periodic(),
        ),
        SurfaceParameterAxis::V => (
            surface.u_degree(),
            uc,
            surface.u_knots(),
            surface.u_periodic(),
        ),
    };
    let (fixed_degree, fixed_count, fixed_knots) = match fixed_axis {
        SurfaceParameterAxis::U => (surface.u_degree(), uc, surface.u_knots()),
        SurfaceParameterAxis::V => (surface.v_degree(), vc, surface.v_knots()),
    };
    let (Some(&varying_min), Some(&varying_max)) = (varying_knots.get(1), varying_knots.get(2))
    else {
        return Ok(InverseResolution::NoMatch);
    };
    if varying_degree != 1
        || varying_count != 2
        || varying_periodic
        || varying_knots.as_slice() != [varying_min, varying_min, varying_max, varying_max]
        || varying_min >= varying_max
    {
        return Ok(InverseResolution::NoMatch);
    }
    if matches!(
        surface.pole_grid(),
        cadmpeg_ir::geometry::nurbs::NurbsPoleGrid::Rational { .. }
    ) && (0..fixed_count).any(|fixed| {
        let ((a_u, a_v), (b_u, b_v)) = match fixed_axis {
            SurfaceParameterAxis::U => ((fixed, 0), (fixed, 1)),
            SurfaceParameterAxis::V => ((0, fixed), (1, fixed)),
        };
        match (surface.weight(a_u, a_v), surface.weight(b_u, b_v)) {
            (Some(a), Some(b)) => (a.get() - b.get()).abs() > super::EPS_NURBS_WEIGHT,
            _ => true,
        }
    }) {
        return Ok(InverseResolution::NoMatch);
    }
    let Some(fixed_degree) = usize::try_from(fixed_degree).ok() else {
        return Ok(InverseResolution::NoMatch);
    };
    let (Some(&fixed_min), Some(&fixed_max)) =
        (fixed_knots.get(fixed_degree), fixed_knots.get(fixed_count))
    else {
        return Ok(InverseResolution::NoMatch);
    };
    if !fixed_min.is_finite() || !fixed_max.is_finite() || fixed_min >= fixed_max {
        return Ok(InverseResolution::NoMatch);
    }
    let evaluate_ruling =
        |fixed: f64| -> Result<Option<(FinitePoint3, FinitePoint3)>, cadmpeg_core::CodecError> {
            let parameters = |varying| match fixed_axis {
                SurfaceParameterAxis::U => (fixed, varying),
                SurfaceParameterAxis::V => (varying, fixed),
            };
            let (u0, v0) = parameters(varying_min);
            let (u1, v1) = parameters(varying_max);
            let Some(first) = evaluate::nurbs_surface_point(ctx, surface, u0, v0)? else {
                return Ok(None);
            };
            let Some(second) = evaluate::nurbs_surface_point(ctx, surface, u1, v1)? else {
                return Ok(None);
            };
            Ok(Some((first, second)))
        };
    let direction_squared = line_direction.x * line_direction.x
        + line_direction.y * line_direction.y
        + line_direction.z * line_direction.z;
    if direction_squared <= f64::EPSILON {
        return Ok(InverseResolution::NoMatch);
    }
    let perpendicular_squared = |point: cadmpeg_ir::math::Point3| {
        let relative = [
            point.x - line_origin.x,
            point.y - line_origin.y,
            point.z - line_origin.z,
        ];
        let along = (relative[0] * line_direction.x
            + relative[1] * line_direction.y
            + relative[2] * line_direction.z)
            / direction_squared;
        (relative[0] - along * line_direction.x).powi(2)
            + (relative[1] - along * line_direction.y).powi(2)
            + (relative[2] - along * line_direction.z).powi(2)
    };
    let objective = |parameter: f64| {
        let Some((a, b)) = evaluate_ruling(parameter)? else {
            return Ok(None);
        };
        Ok(Some(
            perpendicular_squared(a.get()).max(perpendicular_squared(b.get())),
        ))
    };
    let Some(candidates) =
        super::super::sampled_parameter_minima(fixed_knots, [fixed_min, fixed_max], objective)?
    else {
        return Ok(InverseResolution::NoMatch);
    };
    let resolution = super::super::unique_inverse_parameter(
        candidates,
        super::super::inverse_coordinate_tolerance(
            super::admitted_surface_poles(surface)
                .map(FinitePoint3::get)
                .chain(std::iter::once(line_origin)),
        ),
        [fixed_min, fixed_max],
    );
    let fixed = match resolution {
        InverseResolution::Unique(fixed) => fixed,
        InverseResolution::NoMatch => return Ok(InverseResolution::NoMatch),
        InverseResolution::Ambiguous => return Ok(InverseResolution::Ambiguous),
    };
    let Some((a, b)) = evaluate_ruling(fixed)? else {
        return Ok(InverseResolution::NoMatch);
    };
    let delta = [b.x - a.x, b.y - a.y, b.z - a.z];
    let delta_squared = delta[0] * delta[0] + delta[1] * delta[1] + delta[2] * delta[2];
    if delta_squared <= f64::EPSILON {
        return Ok(InverseResolution::NoMatch);
    }
    let project = |value: [f64; 3]| {
        (value[0] * delta[0] + value[1] * delta[1] + value[2] * delta[2]) / delta_squared
    };
    let offset = project([
        line_origin.x - a.x,
        line_origin.y - a.y,
        line_origin.z - a.z,
    ]);
    let rate = project([line_direction.x, line_direction.y, line_direction.z]);
    if rate == 0.0 {
        return Ok(InverseResolution::NoMatch);
    }
    let domain = varying_max - varying_min;
    Ok(InverseResolution::Unique(match fixed_axis {
        SurfaceParameterAxis::U => PcurveGeometry::Line(
            match cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                cadmpeg_ir::math::Point2::new(fixed, varying_min + offset * domain),
                cadmpeg_ir::math::Point2::new(0.0, rate * domain),
            ) {
                Ok(payload) => payload,
                Err(_) => return Ok(InverseResolution::NoMatch),
            },
        ),
        SurfaceParameterAxis::V => PcurveGeometry::Line(
            match cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                cadmpeg_ir::math::Point2::new(varying_min + offset * domain, fixed),
                cadmpeg_ir::math::Point2::new(rate * domain, 0.0),
            ) {
                Ok(payload) => payload,
                Err(_) => return Ok(InverseResolution::NoMatch),
            },
        ),
    }))
}
