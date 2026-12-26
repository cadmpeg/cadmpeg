// SPDX-License-Identifier: Apache-2.0
//! Placement of a carrier directly in its own coordinates.
//!
//! A placed carrier states the parameterization of the placed form it replaces:
//! an affine map keeps that of a NURBS carrier, a line pcurve, a polyline and a
//! point, a similarity that keeps the sense of a turn keeps that of a conic
//! pcurve, and a proper rigid motion keeps that of every analytic carrier. Any
//! other placement returns `None`, and the caller keeps the placed form or
//! takes the [`image`] with its own parameters.

pub mod image;

use std::borrow::Cow;

use super::analytic::{
    CircleCurve, ConeSurface, CylinderSurface, DegenerateCurve, EllipseCurve, HyperbolaCurve,
    LineCurve, ParabolaCurve, PlaneSurface, SphereSurface, TorusSurface,
};
use super::pcurve::{
    CirclePcurve, EllipsePcurve, HyperbolaPcurve, LinePcurve, ParabolaPcurve, PcurveGeometry,
    TrimmedPcurve,
};
use super::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use crate::math::portable::Portable;
use crate::math::Point2;
use crate::scalar::PositiveReal;
use crate::transform::{Transform, Transform2};
use crate::units::FinitePoint3;
use crate::units::{FinitePoint2, NonzeroPoint2, OrthonormalFrame3, UnitVector3};

const EPS_PROPER_SIMILARITY_2D: f64 = 1.0e-9;

/// The composition of `placements`, outermost first.
#[must_use]
pub fn composed<'a>(placements: impl IntoIterator<Item = &'a Transform>) -> Option<Transform> {
    placements
        .into_iter()
        .try_fold(Transform::identity(), |composed, inner| {
            composed.compose(*inner).ok()
        })
}

impl SolvedCurveGeometry {
    /// The placements over this carrier, outermost first.
    pub fn placements(&self) -> impl Iterator<Item = &Transform> {
        let mut geometry = self;
        std::iter::from_fn(move || {
            let Self::Transformed(placed) = geometry else {
                return None;
            };
            geometry = placed.basis();
            Some(placed.transform())
        })
    }

    /// The carrier under every placement of this one.
    #[must_use]
    pub fn unplaced(&self) -> &Self {
        let mut geometry = self;
        while let Self::Transformed(placed) = geometry {
            geometry = placed.basis();
        }
        geometry
    }

    /// This carrier with its placements applied, as [`placed_curve`] applies
    /// them.
    #[must_use]
    pub fn flattened(&self) -> Option<Cow<'_, Self>> {
        if !matches!(self, Self::Transformed(_)) {
            return Some(Cow::Borrowed(self));
        }
        placed_curve(composed(self.placements())?, self.unplaced()).map(Cow::Owned)
    }
}

impl SolvedSurfaceGeometry {
    /// The placements over this carrier, outermost first.
    pub fn placements(&self) -> impl Iterator<Item = &Transform> {
        let mut geometry = self;
        std::iter::from_fn(move || {
            let Self::Transformed(placed) = geometry else {
                return None;
            };
            geometry = placed.basis();
            Some(placed.transform())
        })
    }

    /// The carrier under every placement of this one.
    #[must_use]
    pub fn unplaced(&self) -> &Self {
        let mut geometry = self;
        while let Self::Transformed(placed) = geometry {
            geometry = placed.basis();
        }
        geometry
    }

    /// This carrier with its placements applied, as [`placed_surface`]
    /// applies them.
    #[must_use]
    pub fn flattened(&self) -> Option<Cow<'_, Self>> {
        if !matches!(self, Self::Transformed(_)) {
            return Some(Cow::Borrowed(self));
        }
        placed_surface(composed(self.placements())?, self.unplaced()).map(Cow::Owned)
    }
}

fn placed_point(transform: Transform, point: FinitePoint3) -> Option<FinitePoint3> {
    transform.apply_point(point.get())
}

fn placed_direction(transform: Transform, direction: UnitVector3) -> Option<UnitVector3> {
    let image = transform.apply_vector(*direction.as_raw())?.get();
    UnitVector3::new(image).or_else(|| UnitVector3::normalized(image))
}

fn placed_frame(transform: Transform, frame: OrthonormalFrame3) -> Option<OrthonormalFrame3> {
    OrthonormalFrame3::from_units(
        placed_direction(transform, *frame.axis())?,
        placed_direction(transform, *frame.reference())?,
    )
}

/// The image of `plane` under any invertible `transform`, and the affine map
/// from the parameters of `plane` to those of the image. The first axis of the
/// image follows that of `plane`, and its normal follows the image of the
/// parameters, so a reflection keeps the sense of the parameters and turns the
/// normal against the image of the normal of `plane`.
#[must_use]
pub fn placed_plane(
    transform: Transform,
    plane: &PlaneSurface,
) -> Option<(PlaneSurface, Transform2)> {
    let origin = placed_point(transform, plane.origin())?;
    let along = transform
        .apply_vector(*plane.frame().reference().as_raw())?
        .get();
    let across = transform
        .apply_vector(*plane.frame().binormal().as_raw())?
        .get();
    let (reference, length) = UnitVector3::normalized_with_length(along)?;
    let shear = across.dot(*reference.as_raw());
    let (binormal, height) =
        UnitVector3::normalized_with_length(across - reference.as_raw().scale(shear))?;
    let axis = UnitVector3::normalized(reference.as_raw().cross(*binormal.as_raw()))?;
    Some((
        PlaneSurface::new(origin, OrthonormalFrame3::from_units(axis, reference)?),
        Transform2::affine([[length.get(), shear, 0.0], [0.0, height.get(), 0.0]])?,
    ))
}

/// `basis` placed by `transform`.
///
/// An affine map keeps the parameterization of a NURBS curve, a polyline and a
/// point, so each is placed under any finite `transform`. An analytic carrier
/// is written from a unit frame and its radii, so it is placed only under a
/// proper rigid motion.
#[must_use]
pub fn placed_curve(
    transform: Transform,
    basis: &SolvedCurveGeometry,
) -> Option<SolvedCurveGeometry> {
    let analytic = matches!(
        basis,
        SolvedCurveGeometry::Line(_)
            | SolvedCurveGeometry::Circle(_)
            | SolvedCurveGeometry::Ellipse(_)
            | SolvedCurveGeometry::Parabola(_)
            | SolvedCurveGeometry::Hyperbola(_)
    );
    if analytic && !transform.is_proper_rigid() {
        return None;
    }
    Some(match basis {
        SolvedCurveGeometry::Line(line) => SolvedCurveGeometry::Line(LineCurve::new(
            placed_point(transform, line.origin())?,
            placed_direction(transform, line.direction())?,
        )),
        SolvedCurveGeometry::Circle(circle) => SolvedCurveGeometry::Circle(CircleCurve::new(
            placed_point(transform, circle.center())?,
            placed_frame(transform, *circle.frame())?,
            circle.radius(),
        )),
        SolvedCurveGeometry::Ellipse(ellipse) => SolvedCurveGeometry::Ellipse(
            EllipseCurve::try_from_parts(
                placed_point(transform, ellipse.center())?,
                placed_frame(transform, *ellipse.frame())?,
                ellipse.major_radius(),
                ellipse.minor_radius(),
            )
            .ok()?,
        ),
        SolvedCurveGeometry::Parabola(parabola) => {
            SolvedCurveGeometry::Parabola(ParabolaCurve::new(
                placed_point(transform, parabola.vertex())?,
                placed_frame(transform, *parabola.frame())?,
                parabola.focal_distance(),
            ))
        }
        SolvedCurveGeometry::Hyperbola(hyperbola) => {
            SolvedCurveGeometry::Hyperbola(HyperbolaCurve::new(
                placed_point(transform, hyperbola.center())?,
                placed_frame(transform, *hyperbola.frame())?,
                hyperbola.major_radius(),
                hyperbola.minor_radius(),
            ))
        }
        SolvedCurveGeometry::Degenerate(degenerate) => SolvedCurveGeometry::Degenerate(
            DegenerateCurve::new(placed_point(transform, degenerate.point())?),
        ),
        SolvedCurveGeometry::Nurbs(nurbs) => {
            let mut nurbs = nurbs.clone();
            nurbs
                .try_map_control_points(|_, point| transform.apply_point(point.get()).ok_or(()))
                .ok()?;
            SolvedCurveGeometry::Nurbs(nurbs)
        }
        SolvedCurveGeometry::Polyline(polyline) => {
            let mut polyline = polyline.clone();
            polyline
                .edit_samples(|samples| {
                    samples.edit_points(|point| {
                        *point = transform
                            .apply_point(*point)
                            .ok_or_else(|| {
                                super::sampled::GeometryLayoutError::EditRefused(
                                    "a placed polyline point is not finite".into(),
                                )
                            })?
                            .get();
                        Ok(())
                    })
                })
                .ok()?;
            SolvedCurveGeometry::Polyline(polyline)
        }
        SolvedCurveGeometry::Transformed(_)
        | SolvedCurveGeometry::Composite { .. }
        | SolvedCurveGeometry::Unknown { .. } => return None,
    })
}

/// `basis` placed by `transform`.
///
/// A NURBS surface is placed under any finite `transform`; an analytic surface
/// only under a proper rigid motion, as [`placed_curve`] places curves.
#[must_use]
pub fn placed_surface(
    transform: Transform,
    basis: &SolvedSurfaceGeometry,
) -> Option<SolvedSurfaceGeometry> {
    if !matches!(basis, SolvedSurfaceGeometry::Nurbs(_)) && !transform.is_proper_rigid() {
        return None;
    }
    Some(match basis {
        SolvedSurfaceGeometry::Plane(plane) => SolvedSurfaceGeometry::Plane(PlaneSurface::new(
            placed_point(transform, plane.origin())?,
            placed_frame(transform, *plane.frame())?,
        )),
        SolvedSurfaceGeometry::Cylinder(cylinder) => {
            SolvedSurfaceGeometry::Cylinder(CylinderSurface::new(
                placed_point(transform, cylinder.origin())?,
                placed_frame(transform, *cylinder.frame())?,
                cylinder.radius(),
            ))
        }
        SolvedSurfaceGeometry::Cone(cone) => SolvedSurfaceGeometry::Cone(ConeSurface::new(
            placed_point(transform, cone.origin())?,
            placed_frame(transform, *cone.frame())?,
            cone.radius(),
            cone.ratio(),
            cone.half_angle(),
        )),
        SolvedSurfaceGeometry::Sphere(sphere) => SolvedSurfaceGeometry::Sphere(SphereSurface::new(
            placed_point(transform, sphere.center())?,
            placed_frame(transform, *sphere.frame())?,
            sphere.radius(),
        )),
        SolvedSurfaceGeometry::Torus(torus) => {
            SolvedSurfaceGeometry::Torus(TorusSurface::with_parameter_frame_reversed(
                placed_point(transform, torus.center())?,
                placed_frame(transform, *torus.frame())?,
                torus.major_radius(),
                torus.minor_radius(),
                torus.parameter_frame_reversed(),
            ))
        }
        SolvedSurfaceGeometry::Nurbs(nurbs) => {
            let mut nurbs = nurbs.clone();
            nurbs
                .try_map_control_points(|_, point| transform.apply_point(point.get()).ok_or(()))
                .ok()?;
            SolvedSurfaceGeometry::Nurbs(nurbs)
        }
        SolvedSurfaceGeometry::Transformed(_)
        | SolvedSurfaceGeometry::Polygonal(_)
        | SolvedSurfaceGeometry::Unknown { .. } => return None,
    })
}

/// The factor by which `transform` scales every length, where it keeps every
/// angle and the sense of a turn.
fn proper_similarity_2d(transform: Transform2) -> Option<PositiveReal> {
    let [[a, b, _], [c, d, _]] = transform.affine_rows();
    let length = a.portable_hypot(c);
    let scale = if (length - 1.0).abs() <= EPS_PROPER_SIMILARITY_2D {
        1.0
    } else {
        length
    };
    let bound = EPS_PROPER_SIMILARITY_2D * scale;
    ((a - d).abs() <= bound && (b + c).abs() <= bound)
        .then(|| PositiveReal::new(scale))
        .flatten()
}

#[must_use]
fn compose_2d(outer: Transform2, inner: Transform2) -> Option<Transform2> {
    let left = outer.rows();
    let right = inner.rows();
    let entry = |row: usize, column: usize| {
        (0..3)
            .map(|inner| left[row][inner] * right[inner][column])
            .sum::<f64>()
    };
    Transform2::affine([
        [entry(0, 0), entry(0, 1), entry(0, 2)],
        [entry(1, 0), entry(1, 1), entry(1, 2)],
    ])
}

fn placed_point_2d(transform: Transform2, point: FinitePoint2) -> Option<FinitePoint2> {
    FinitePoint2::new(transform.apply_point(point.get()))
}

fn placed_axis_2d(
    transform: Transform2,
    scale: PositiveReal,
    axis: FinitePoint2,
) -> Option<FinitePoint2> {
    let image = transform.apply_vector(axis.get());
    FinitePoint2::new(Point2::new(image.u / scale.get(), image.v / scale.get()))
}

/// `geometry` placed by `transform`, with nested placements composed into it.
///
/// An affine map keeps the parameterization of a line and of a NURBS curve, so
/// either is placed under any finite `transform`. A trimmed curve is placed
/// where its basis is. A conic is written from its
/// center, axes and radii, so it is placed only under a similarity that keeps
/// the sense of a turn.
#[must_use]
pub fn placed_pcurve(transform: Transform2, geometry: &PcurveGeometry) -> Option<PcurveGeometry> {
    let center = |point: &FinitePoint2| placed_point_2d(transform, *point);
    let similarity = proper_similarity_2d(transform);
    let axis = |point: &FinitePoint2| placed_axis_2d(transform, similarity?, *point);
    let length = |length: PositiveReal| PositiveReal::new(length.get() * similarity?.get());
    Some(match geometry {
        PcurveGeometry::Transformed(placed) => {
            return placed_pcurve(compose_2d(transform, *placed.transform())?, placed.basis());
        }
        PcurveGeometry::Trimmed(trimmed) => PcurveGeometry::Trimmed(
            TrimmedPcurve::try_new(
                trimmed.parameter_range().endpoints(),
                trimmed.same_sense(),
                Box::new(placed_pcurve(transform, trimmed.basis())?),
            )
            .ok()?,
        ),
        PcurveGeometry::Line(line) => PcurveGeometry::Line(LinePcurve::new(
            center(line.origin())?,
            NonzeroPoint2::new(transform.apply_vector(*line.direction().as_raw()))?,
        )),
        PcurveGeometry::Nurbs { nurbs } => {
            let mut nurbs = nurbs.clone();
            nurbs
                .try_map_control_points(|_, point| placed_point_2d(transform, point).ok_or(()))
                .ok()?;
            PcurveGeometry::Nurbs { nurbs }
        }
        PcurveGeometry::Circle(circle) => PcurveGeometry::Circle(CirclePcurve::from_parts(
            center(circle.center())?,
            axis(circle.x_axis())?,
            axis(circle.y_axis())?,
            length(circle.radius())?,
        )?),
        PcurveGeometry::Ellipse(ellipse) => PcurveGeometry::Ellipse(EllipsePcurve::from_parts(
            center(ellipse.center())?,
            axis(ellipse.x_axis())?,
            axis(ellipse.y_axis())?,
            length(ellipse.major_radius())?,
            length(ellipse.minor_radius())?,
        )?),
        PcurveGeometry::Parabola(parabola) => PcurveGeometry::Parabola(ParabolaPcurve::from_parts(
            center(parabola.vertex())?,
            axis(parabola.x_axis())?,
            axis(parabola.y_axis())?,
            length(parabola.focal_distance())?,
        )?),
        PcurveGeometry::Hyperbola(hyperbola) => {
            PcurveGeometry::Hyperbola(HyperbolaPcurve::from_parts(
                center(hyperbola.center())?,
                axis(hyperbola.x_axis())?,
                axis(hyperbola.y_axis())?,
                length(hyperbola.major_radius())?,
                length(hyperbola.minor_radius())?,
            )?)
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests;
