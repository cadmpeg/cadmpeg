// SPDX-License-Identifier: Apache-2.0
//! Closed-form pcurves of the analytic carriers, within the Creo limits.

use cadmpeg_ir::geometry::pcurve::image::{CurveImage, Departure};
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::revolved::{RevolvedForm, RevolvedProfile};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use std::f64::consts::TAU;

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
/// Another path, and one longer than a turn, has one piece.
pub(in crate::decode) fn pieces_between_poles(
    surface: &SurfaceGeometry,
    pcurve: PcurveGeometry,
    range: Option<[f64; 2]>,
) -> Vec<(PcurveGeometry, Option<[f64; 2]>)> {
    if let (
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(_)),
        PcurveGeometry::Line(line),
        Some([start, end]),
    ) = (surface, &pcurve, range)
    {
        let turn = (end - start) * line.direction().as_raw().v.abs();
        if end > start && turn <= TAU + EPS_AGREE {
            return line
                .pieces_between_poles([start, end], EPS_AGREE)
                .map(|(line, range)| (PcurveGeometry::Line(line), Some(range)))
                .collect();
        }
    }
    vec![(pcurve, range)]
}
