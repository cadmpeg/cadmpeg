// SPDX-License-Identifier: Apache-2.0
//! Closed-form pcurves of the analytic carriers, within the Creo limits.

use cadmpeg_ir::geometry::pcurve::image::{CurveImage, Departure};
use cadmpeg_ir::geometry::pcurve::{LinePcurve, PcurveGeometry};
use cadmpeg_ir::geometry::revolved::{RevolvedForm, RevolvedProfile};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::math::Point2;
use std::f64::consts::{PI, TAU};

use super::edges::{nurbs_control_extent, nurbs_intrinsic_parameter_range};

const EPS_AGREE: f64 = 1.0e-9;
const EPS_ORTHO: f64 = 1.0e-10;
const EPS_NEAR_ZERO: f64 = 1.0e-12;

pub(in crate::decode) fn revolved_curve_pcurve(
    surface: &SurfaceGeometry,
    geometry: &CurveGeometry,
    middle: f64,
) -> Option<(PcurveGeometry, &'static str)> {
    let (SurfaceGeometry::Solved(surface), CurveGeometry::Solved(curve)) = (surface, geometry)
    else {
        return None;
    };
    let form = RevolvedForm::of(surface)?;
    let mut image = form.image(curve, 0.0)?;
    if let (SolvedSurfaceGeometry::Sphere(_), PcurveGeometry::Line(line)) = (surface, &image.pcurve)
    {
        if line.direction().as_raw().u == 0.0 {
            image = form.image(curve, middle)?;
        }
    }
    let CurveImage { pcurve, departure } = image;
    let PcurveGeometry::Line(line) = &pcurve else {
        return None;
    };
    let (start, rate) = (line.origin().get(), *line.direction().as_raw());
    let conic_fits = |semiaxes: [f64; 2]| {
        let extent = match form.profile {
            RevolvedProfile::Ruled { .. } => 0.0,
            RevolvedProfile::Circular { offset, radius } => offset.abs().max(radius.abs()),
        };
        let scale = semiaxes.into_iter().fold(extent.max(1.0), f64::max);
        semiaxes
            .into_iter()
            .all(|semiaxis| semiaxis > EPS_NEAR_ZERO * scale)
            && departure.offset <= EPS_AGREE * scale
            && departure.radius <= EPS_AGREE * scale
            && departure.tilt * departure.tilt <= 2.0 * EPS_ORTHO
    };
    let (fits, tag) = match curve {
        SolvedCurveGeometry::Line(_) => {
            let radius = form.radius_at(start.v).abs();
            (
                2.0 * departure.offset <= EPS_AGREE * radius && departure.tilt <= EPS_ORTHO,
                "projected_ruled_generator_pcurve",
            )
        }
        SolvedCurveGeometry::Circle(circle) => {
            let radius = circle.radius().get();
            let tag = if rate.u == 0.0 {
                "projected_meridian_pcurve"
            } else {
                "projected_parallel_conic_pcurve"
            };
            (conic_fits([radius, radius]), tag)
        }
        SolvedCurveGeometry::Ellipse(ellipse) => (
            conic_fits([ellipse.major_radius().get(), ellipse.minor_radius().get()]),
            "projected_parallel_conic_pcurve",
        ),
        _ => return None,
    };
    fits.then_some((pcurve, tag))
}

pub(in crate::decode) fn planar_curve_pcurve(
    surface: &SurfaceGeometry,
    geometry: &CurveGeometry,
    record: &dyn std::fmt::Display,
    refusal: &mut crate::lane_refusal::LaneRefusals,
) -> Option<PcurveGeometry> {
    let (
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)),
        CurveGeometry::Solved(curve),
    ) = (surface, geometry)
    else {
        return None;
    };
    let extent = match curve {
        SolvedCurveGeometry::Circle(circle) => circle.radius().get(),
        SolvedCurveGeometry::Ellipse(ellipse) => ellipse
            .major_radius()
            .get()
            .max(ellipse.minor_radius().get()),
        SolvedCurveGeometry::Parabola(parabola) => parabola.focal_distance().get(),
        SolvedCurveGeometry::Hyperbola(hyperbola) => hyperbola
            .major_radius()
            .get()
            .max(hyperbola.minor_radius().get()),
        SolvedCurveGeometry::Nurbs(nurbs) => {
            nurbs_intrinsic_parameter_range(nurbs)?;
            nurbs_control_extent(nurbs)
        }
        _ => 1.0,
    };
    let image = match plane.image(curve) {
        Ok(image) => image?,
        Err(error) => {
            refusal.note(
                format_args!("creo planar-curve pcurve record for {record}"),
                &error,
            );
            return None;
        }
    };
    let Departure { offset, tilt, .. } = image.departure;
    (offset <= EPS_AGREE * extent.max(1.0) && tilt <= EPS_ORTHO).then_some(image.pcurve)
}

/// The pieces of `pcurve` over `range` that each keep the latitude of a sphere within its poles.
/// Another path has one piece.
pub(in crate::decode) fn pieces_between_poles(
    surface: &SurfaceGeometry,
    pcurve: PcurveGeometry,
    range: Option<[f64; 2]>,
) -> Vec<(PcurveGeometry, Option<[f64; 2]>)> {
    sphere_meridian_pieces(surface, &pcurve, range).unwrap_or_else(|| vec![(pcurve, range)])
}

fn sphere_meridian_pieces(
    surface: &SurfaceGeometry,
    pcurve: &PcurveGeometry,
    range: Option<[f64; 2]>,
) -> Option<Vec<(PcurveGeometry, Option<[f64; 2]>)>> {
    let (
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(_)),
        PcurveGeometry::Line(line),
        Some([start, end]),
    ) = (surface, pcurve, range)
    else {
        return None;
    };
    let (origin, direction) = (line.origin().get(), *line.direction().as_raw());
    if direction.u != 0.0 || end <= start || (end - start) * direction.v.abs() > TAU + EPS_AGREE {
        return None;
    }
    let latitude = |parameter: f64| origin.v + parameter * direction.v;
    let half_turn = |parameter: f64| (latitude(parameter) / PI).round();
    let inset = EPS_AGREE / direction.v.abs();
    let (first, last) = (half_turn(start + inset), half_turn(end - inset));
    let step = direction.v.signum();
    let mut pieces = Vec::new();
    let mut turn = first;
    let mut from = start;
    loop {
        let to = if turn == last {
            end
        } else {
            ((turn + 0.5 * step) * PI - origin.v) / direction.v
        };
        let (origin, direction) = if turn.rem_euclid(2.0) == 0.0 {
            (Point2::new(origin.u, origin.v - turn * PI), direction)
        } else {
            let opposite = if origin.u > 0.0 {
                origin.u - PI
            } else {
                origin.u + PI
            };
            (
                Point2::new(opposite, turn * PI - origin.v),
                Point2::new(0.0, -direction.v),
            )
        };
        let piece = LinePcurve::try_new(origin, direction).ok()?;
        pieces.push((PcurveGeometry::Line(piece), Some([from, to])));
        if turn == last {
            return Some(pieces);
        }
        turn += step;
        from = to;
    }
}
