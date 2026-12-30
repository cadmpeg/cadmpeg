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

use self::image::{snapped, SIMILARITY_TOLERANCE};
use super::analytic::{
    CircleCurve, ConeSurface, CylinderSurface, DegenerateCurve, EllipseCurve, HyperbolaCurve,
    LineCurve, ParabolaCurve, PlaneSurface, SphereSurface, TorusSurface,
};
use super::pcurve::{
    CirclePcurve, EllipsePcurve, HyperbolaPcurve, LinePcurve, ParabolaPcurve, PcurveGeometry,
    TrimmedPcurve,
};
use super::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use crate::math::Point2;
use crate::scalar::FinitePoint3;
use crate::scalar::PositiveReal;
use crate::scalar::{FinitePoint2, NonzeroPoint2, OrthonormalFrame3, UnitVector3};
use crate::transform::{Transform, Transform2};

/// The composition of `placements`, outermost first.
#[must_use]
pub fn composed<'a>(placements: impl IntoIterator<Item = &'a Transform>) -> Option<Transform> {
    placements
        .into_iter()
        .try_fold(Transform::identity(), |composed, inner| {
            composed.compose(*inner).ok()
        })
}

trait PlacedCarrier: Sized {
    fn split_placed(&self) -> Option<(&Self, &Transform)>;
    fn apply_placement(transform: Transform, basis: &Self) -> Option<Self>;
}

fn carrier_placements<T: PlacedCarrier>(mut geometry: &T) -> impl Iterator<Item = &Transform> {
    std::iter::from_fn(move || {
        let (basis, transform) = geometry.split_placed()?;
        geometry = basis;
        Some(transform)
    })
}

fn carrier_unplaced<T: PlacedCarrier>(mut geometry: &T) -> &T {
    while let Some((basis, _)) = geometry.split_placed() {
        geometry = basis;
    }
    geometry
}

fn carrier_unplaced_with_placements<T: PlacedCarrier>(mut geometry: &T) -> (&T, Vec<Transform>) {
    let mut transforms = Vec::new();
    while let Some((basis, transform)) = geometry.split_placed() {
        transforms.push(*transform);
        geometry = basis;
    }
    (geometry, transforms)
}

fn carrier_flattened<T: PlacedCarrier + Clone>(geometry: &T) -> Option<Cow<'_, T>> {
    if geometry.split_placed().is_none() {
        return Some(Cow::Borrowed(geometry));
    }
    T::apply_placement(
        composed(carrier_placements(geometry))?,
        carrier_unplaced(geometry),
    )
    .map(Cow::Owned)
}

macro_rules! impl_placed_carrier {
    ($ty:ty, $apply:ident) => {
        impl PlacedCarrier for $ty {
            fn split_placed(&self) -> Option<(&Self, &Transform)> {
                match self {
                    Self::Transformed(placed) => Some((placed.basis(), placed.transform())),
                    _ => None,
                }
            }
            fn apply_placement(transform: Transform, basis: &Self) -> Option<Self> {
                $apply(transform, basis)
            }
        }
    };
}

impl_placed_carrier!(SolvedCurveGeometry, placed_curve);
impl_placed_carrier!(SolvedSurfaceGeometry, placed_surface);

impl SolvedCurveGeometry {
    /// The placements over this carrier, outermost first.
    pub fn placements(&self) -> impl Iterator<Item = &Transform> {
        carrier_placements(self)
    }

    /// The carrier under every placement of this one.
    #[must_use]
    pub fn unplaced(&self) -> &Self {
        carrier_unplaced(self)
    }

    /// The carrier under every placement of this one, together with those
    /// placements outermost first.
    #[must_use]
    pub fn unplaced_with_placements(&self) -> (&Self, Vec<Transform>) {
        carrier_unplaced_with_placements(self)
    }

    /// `Some(true)` when the carrier under every placement is a line,
    /// `Some(false)` when it is a circle, ellipse, parabola or hyperbola,
    /// and `None` for every other kind, a NURBS curve among them.
    #[must_use]
    pub fn stated_line(&self) -> Option<bool> {
        match self.unplaced() {
            Self::Line(_) => Some(true),
            Self::Circle(_) | Self::Ellipse(_) | Self::Parabola(_) | Self::Hyperbola(_) => {
                Some(false)
            }
            _ => None,
        }
    }

    /// This carrier with its placements applied, as [`placed_curve`] applies
    /// them.
    #[must_use]
    pub fn flattened(&self) -> Option<Cow<'_, Self>> {
        carrier_flattened(self)
    }
}

impl SolvedSurfaceGeometry {
    /// The placements over this carrier, outermost first.
    pub fn placements(&self) -> impl Iterator<Item = &Transform> {
        carrier_placements(self)
    }

    /// The carrier under every placement of this one.
    #[must_use]
    pub fn unplaced(&self) -> &Self {
        carrier_unplaced(self)
    }

    /// The carrier under every placement of this one, together with those
    /// placements outermost first.
    #[must_use]
    pub fn unplaced_with_placements(&self) -> (&Self, Vec<Transform>) {
        carrier_unplaced_with_placements(self)
    }

    /// This carrier with its placements applied, as [`placed_surface`]
    /// applies them.
    #[must_use]
    pub fn flattened(&self) -> Option<Cow<'_, Self>> {
        carrier_flattened(self)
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
    let similarity = transform
        .similarity(SIMILARITY_TOLERANCE)
        .filter(|similarity| !similarity.mirrored)
        .and_then(|similarity| PositiveReal::new(snapped(similarity.scale.get(), 1.0)));
    let axis = |point: &FinitePoint2| placed_axis_2d(transform, similarity?, *point);
    let length = |length: PositiveReal| PositiveReal::new(length.get() * similarity?.get());
    Some(match geometry {
        PcurveGeometry::Transformed(placed) => {
            return placed_pcurve(transform.compose(*placed.transform()).ok()?, placed.basis());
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
