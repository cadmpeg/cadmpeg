// SPDX-License-Identifier: Apache-2.0
//! The neutral geometry of an analytic surface or conic, from its stored fields
//! ([spec §6.2](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/asm.md#62-analytic-surface-byte-layouts)).
//!
//! Positions, vectors, and radii are in the stored length unit. A field that
//! the neutral geometry cannot hold gives none.

use crate::nurbs::reader::{millimetres, LEN_TO_MM};
use cadmpeg_ir::geometry::analytic::{
    CircleCurve, ConeSurface, CylinderSurface, EllipseCurve, PlaneSurface, SphereSurface,
    TorusSurface,
};
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::{Angle, NonNegativeLength, NonZeroLength, PositiveLength, PositiveReal};
use cadmpeg_ir::units::{FinitePoint3, OrthonormalFrame3, UnitVector3};

/// The unit direction of a stored vector, absent when the vector is not
/// finite or its length is within `f64::EPSILON` of zero.
pub(crate) fn direction(value: [f64; 3]) -> Option<UnitVector3> {
    UnitVector3::normalized(Vector3::from(value))
}

/// The frame of two stored directions, absent when either direction is
/// degenerate or the two are not perpendicular.
pub(crate) fn frame(axis: [f64; 3], reference: [f64; 3]) -> Option<OrthonormalFrame3> {
    OrthonormalFrame3::from_units(direction(axis)?, direction(reference)?)
}

/// The curve of an `ellipse`: a circle when the magnitude of `ratio` is one.
///
/// The length of `major` is the major radius and the magnitude of `ratio` is
/// the minor radius over the major one.
pub(crate) fn ellipse(
    center: [f64; 3],
    axis: [f64; 3],
    major: [f64; 3],
    ratio: f64,
) -> Option<SolvedCurveGeometry> {
    let center = FinitePoint3::new(millimetres(center))?;
    let frame = frame(axis, major)?;
    let radius = Vector3::from(major).norm() * LEN_TO_MM;
    let major_radius = PositiveLength::new(radius)?;
    if (ratio.abs() - 1.0).abs() <= f64::EPSILON {
        return Some(SolvedCurveGeometry::Circle(CircleCurve::new(
            center,
            frame,
            major_radius,
        )));
    }
    let minor_radius = PositiveLength::new(radius * ratio.abs())?;
    EllipseCurve::try_from_parts(center, frame, major_radius, minor_radius)
        .ok()
        .map(SolvedCurveGeometry::Ellipse)
}

/// The surface of a `plane` with its u direction along `reference`.
pub(crate) fn plane(
    origin: [f64; 3],
    normal: [f64; 3],
    reference: [f64; 3],
) -> Option<SolvedSurfaceGeometry> {
    Some(SolvedSurfaceGeometry::Plane(PlaneSurface::new(
        FinitePoint3::new(millimetres(origin))?,
        frame(normal, reference)?,
    )))
}

/// Whether a native cone decodes as a circular cylinder.
fn cone_is_circular_cylinder(sine: f64, ratio: f64) -> bool {
    sine.abs() <= f64::EPSILON && ratio == 1.0
}

/// Whether the decoded cone axis opposes the native axis. The neutral cone
/// radius grows along its axis, so a negative native slope `sine / cosine`
/// reverses it; a cylinder keeps the native axis.
pub(crate) fn cone_axis_reversed(sine: f64, cosine: f64, ratio: f64) -> bool {
    !cone_is_circular_cylinder(sine, ratio) && sine * cosine < 0.0
}

/// The surface of a `cone`: a cylinder when its slope is zero and its base is
/// a circle.
///
/// The length of `major` is the base radius and `ratio` is the minor radius
/// over the major one. The trailing u-scale of the record is not a radius: it
/// differs from the length of `major` on an offset-derived surface.
/// `sine / cosine` is the change of the radius per unit distance along the
/// axis; a negative `cosine` points the native normal toward the axis.
pub(crate) fn cone(
    origin: [f64; 3],
    axis: [f64; 3],
    major: [f64; 3],
    ratio: f64,
    [sine, cosine]: [f64; 2],
) -> Option<SolvedSurfaceGeometry> {
    let origin = FinitePoint3::new(millimetres(origin))?;
    let mut frame = frame(axis, major)?;
    let radius = Vector3::from(major).norm() * LEN_TO_MM;
    if cone_is_circular_cylinder(sine, ratio) {
        return Some(SolvedSurfaceGeometry::Cylinder(CylinderSurface::new(
            origin,
            frame,
            PositiveLength::new(radius)?,
        )));
    }
    if cone_axis_reversed(sine, cosine, ratio) {
        frame.reverse_axis();
    }
    Some(SolvedSurfaceGeometry::Cone(ConeSurface::new(
        origin,
        frame,
        NonNegativeLength::new(radius)?,
        PositiveReal::new(ratio)?,
        Angle::new(sine.abs().atan2(cosine.abs()))?,
    )))
}

/// The surface of a `sphere`, which keeps the sign of the radius.
pub(crate) fn sphere(
    center: [f64; 3],
    axis: [f64; 3],
    reference: [f64; 3],
    radius: f64,
) -> Option<SolvedSurfaceGeometry> {
    Some(SolvedSurfaceGeometry::Sphere(SphereSurface::new(
        FinitePoint3::new(millimetres(center))?,
        frame(axis, reference)?,
        NonZeroLength::new(radius * LEN_TO_MM)?,
    )))
}

/// The surface of a `torus`, which keeps the sign of the minor radius. A
/// negative major radius gives the same tube circle as its magnitude.
pub(crate) fn torus(
    center: [f64; 3],
    axis: [f64; 3],
    reference: [f64; 3],
    major_radius: f64,
    minor_radius: f64,
) -> Option<SolvedSurfaceGeometry> {
    Some(SolvedSurfaceGeometry::Torus(TorusSurface::new(
        FinitePoint3::new(millimetres(center))?,
        frame(axis, reference)?,
        PositiveLength::new(major_radius.abs() * LEN_TO_MM)?,
        NonZeroLength::new(minor_radius * LEN_TO_MM)?,
    )))
}
