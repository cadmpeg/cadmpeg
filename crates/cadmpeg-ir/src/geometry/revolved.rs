// SPDX-License-Identifier: Apache-2.0
//! The form that the analytic surfaces of revolution share.

use std::f64::consts::FRAC_PI_2;

use super::analytic::{ConeSurface, CylinderSurface, SphereSurface, TorusSurface};
use super::nurbs::arc::{ArcPole, RationalArc};
use super::nurbs::{
    admit_weight, NurbsError, NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis, WeightedPole3,
};
use super::SolvedSurfaceGeometry;
use crate::math::portable::Portable;
use crate::math::{Point3, Vector3};
use crate::scalar::{FinitePoint3, OrthonormalFrame3, UnitVector3};
use crate::scalar::{NonZeroReal, PositiveLength};

/// A cylinder, a cone, a sphere or a torus as the points
/// `origin + ρ(v)·(cos u·x + ratio·sin u·y) + h(v)·z`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RevolvedForm {
    /// The origin of the frame, on the axis.
    pub origin: Point3,
    /// The direction at the angle zero.
    pub x: Vector3,
    /// The direction at a quarter turn.
    pub y: Vector3,
    /// The direction of the axis.
    pub z: Vector3,
    /// The signed radius `ρ` and the height `h` over `v`.
    pub profile: RevolvedProfile,
}

/// The curve that a [`RevolvedForm`] turns about its axis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RevolvedProfile {
    /// `ρ(v) = radius + slope·v` and `h(v) = v`: a cylinder or a cone. Past
    /// the apex of a cone `ρ` is negative.
    Ruled {
        /// The radius at the origin.
        radius: f64,
        /// The change of the radius with the height.
        slope: f64,
        /// The length of the second semiaxis of a section for a first
        /// semiaxis of one.
        ratio: f64,
    },
    /// `ρ(v) = offset + radius·cos v` and `h(v) = radius·sin v`, with a ratio
    /// of one: a sphere or a torus.
    Circular {
        /// The signed distance from the axis to the center of the profile:
        /// zero on a sphere, negative on a torus with a reversed parameter
        /// frame.
        offset: f64,
        /// The signed radius of the profile.
        radius: f64,
    },
}

/// The height at which a ruled profile of `radius` and `slope` meets the axis.
#[must_use]
pub fn apex_height(radius: f64, slope: f64) -> Option<f64> {
    (slope != 0.0).then(|| -radius / slope)
}

impl RevolvedProfile {
    /// The second parameter of the pole on the side of smaller values and of
    /// the pole on the side of larger values.
    #[must_use]
    pub fn poles(&self) -> [Option<f64>; 2] {
        match *self {
            Self::Circular { offset: 0.0, .. } => [Some(-FRAC_PI_2), Some(FRAC_PI_2)],
            Self::Ruled { radius, slope, .. } => match apex_height(radius, slope) {
                Some(apex) if slope < 0.0 => [None, Some(apex)],
                apex => [apex, None],
            },
            Self::Circular { .. } => [None, None],
        }
    }
}

impl RevolvedForm {
    /// The form about the axis of `frame`, with the angle zero at its reference
    /// direction.
    #[must_use]
    pub fn new(origin: FinitePoint3, frame: &OrthonormalFrame3, profile: RevolvedProfile) -> Self {
        let z = *frame.axis().as_raw();
        let x = *frame.reference().as_raw();
        Self {
            origin: origin.get(),
            x,
            y: z.cross(x),
            z,
            profile,
        }
    }

    /// The form of `geometry`, or `None` for another kind of surface.
    #[must_use]
    pub fn of(geometry: &SolvedSurfaceGeometry) -> Option<Self> {
        match geometry {
            SolvedSurfaceGeometry::Cylinder(cylinder) => Some(cylinder.into()),
            SolvedSurfaceGeometry::Cone(cone) => Some(cone.into()),
            SolvedSurfaceGeometry::Sphere(sphere) => Some(sphere.into()),
            SolvedSurfaceGeometry::Torus(torus) => Some(torus.into()),
            SolvedSurfaceGeometry::Plane(_)
            | SolvedSurfaceGeometry::Nurbs(_)
            | SolvedSurfaceGeometry::Polygonal(_)
            | SolvedSurfaceGeometry::Transformed(_)
            | SolvedSurfaceGeometry::Unknown { .. } => None,
        }
    }

    /// The signed radius `ρ` at the second parameter `v`.
    #[must_use]
    pub fn radius_at(&self, v: f64) -> f64 {
        match self.profile {
            RevolvedProfile::Ruled { radius, slope, .. } => slope.mul_add(v, radius),
            RevolvedProfile::Circular { offset, radius } => {
                radius.mul_add(v.portable_cos(), offset)
            }
        }
    }

    /// The height `h` at the second parameter `v`.
    #[must_use]
    pub fn height_at(&self, v: f64) -> f64 {
        match self.profile {
            RevolvedProfile::Ruled { .. } => v,
            RevolvedProfile::Circular { radius, .. } => radius * v.portable_sin(),
        }
    }
}

/// The spline surface that equals a [`RevolvedForm`] over a parameter box.
#[derive(Debug, Clone, cadmpeg_derive::New)]
pub struct RevolvedPatch {
    /// The surface. Its `u` is the spline parameter of the turn.
    pub surface: NurbsSurface,
    /// The arc of a circular profile, whose spline parameter is the `v` of the
    /// surface. A ruled profile keeps its parameter.
    pub profile: Option<RationalArc>,
}

impl RevolvedForm {
    /// The exact spline surface over the angles of `turn` and the profile
    /// parameters from `v[0]` to `v[1]`, on knots that are the profile
    /// parameters.
    ///
    /// A ruled profile that passes the apex of a cone gives a surface that
    /// passes it too, and one that ends there ([`Self::end_radius`]) gives a row
    /// of equal poles. `turn_periodic` states the periodic flag of `u`, and
    /// `normal_reversed` the flag of the surface.
    ///
    /// # Errors
    ///
    /// Refuses a profile range that does not increase and a pole that is not
    /// finite.
    pub fn patch(
        &self,
        turn: RationalArc,
        turn_periodic: bool,
        v: [f64; 2],
        normal_reversed: bool,
    ) -> Result<RevolvedPatch, NurbsError> {
        let [start, end] = v;
        let empty = || {
            NurbsError::Structure(format!(
                "the profile parameters from {start} to {end} do not increase"
            ))
        };
        if start.partial_cmp(&end) != Some(std::cmp::Ordering::Less) {
            return Err(empty());
        }
        // The signed radius, the height and the weight of each profile pole.
        let (profile, ratio, along) = match self.profile {
            RevolvedProfile::Ruled { ratio, .. } => {
                let along = v.map(|v| (self.end_radius(v), self.height_at(v), NonZeroReal::ONE));
                (None, ratio, along.to_vec())
            }
            RevolvedProfile::Circular { offset, radius } => {
                let arc = RationalArc::circular(v, v).ok_or_else(empty)?;
                let along = arc
                    .poles()
                    .map(|ArcPole { x, y, weight }| (radius.mul_add(x, offset), radius * y, weight))
                    .collect();
                (Some(arc), 1.0, along)
            }
        };
        let row = |turned: ArcPole| {
            along
                .iter()
                .enumerate()
                .map(|(index, (radius, height, weight))| {
                    let center = self.origin.translated(self.z, *height);
                    let center = [center.x, center.y, center.z];
                    let [x, y] =
                        [self.x.scale(*radius), self.y.scale(ratio * radius)].map(<[f64; 3]>::from);
                    Ok(WeightedPole3 {
                        point: Point3::from(turned.on(center, x, y)),
                        weight: admit_weight("poles", index, turned.weight.get() * weight.get())?,
                    })
                })
                .collect::<Result<Vec<_>, NurbsError>>()
        };
        let rows = turn.poles().map(row).collect::<Result<Vec<_>, _>>()?;
        let v_axis = match &profile {
            Some(arc) => NurbsSurfaceAxis::new(2, arc.knots(), false),
            None => NurbsSurfaceAxis::new(1, vec![start, start, end, end], false),
        };
        let surface = NurbsSurface::new(
            NurbsSurfaceAxis::new(2, turn.knots(), turn_periodic),
            v_axis,
            NurbsPoleGrid::Rational { rows },
            normal_reversed,
        )?;
        Ok(RevolvedPatch {
            profile,
            ..RevolvedPatch::new(surface)
        })
    }
}

/// Largest signed radius, per unit of the radius at the origin and at least per
/// millimetre, at which the end of a ruled profile is the apex of its cone.
const EPS_APEX: f64 = 6.3e-12;

/// Largest signed radius, per unit of the lengths that make it up and at least
/// per millimetre, at which a section of a [`RevolvedForm`] counts as a point.
/// The latitude of a point near a pole of a sphere is known to about the square
/// root of the rounding error.
const EPS_POLE: f64 = 1.0e-7;

impl RevolvedForm {
    /// The radius threshold within which a ruled cone end is treated as the
    /// apex, matching [`Self::end_radius`]. `None` for non-conical forms.
    #[must_use]
    pub fn apex_tolerance(&self) -> Option<f64> {
        match self.profile {
            RevolvedProfile::Ruled { radius, slope, .. } if slope != 0.0 => {
                Some(EPS_APEX * radius.abs().max(1.0))
            }
            RevolvedProfile::Ruled { .. } | RevolvedProfile::Circular { .. } => None,
        }
    }

    /// The signed radius at `v` where a patch ends there: [`Self::radius_at`],
    /// and zero at the apex of a cone, whose parameter is known to rounding
    /// only. The residue there would turn the tip over.
    #[must_use]
    pub fn end_radius(&self, v: f64) -> f64 {
        let end = self.radius_at(v);
        if self
            .apex_tolerance()
            .is_some_and(|tolerance| end.abs() <= tolerance)
        {
            0.0
        } else {
            end
        }
    }

    /// The most that a point with a second parameter in `v` moves per unit of
    /// each parameter.
    #[must_use]
    pub fn speeds(&self, v: [f64; 2]) -> [f64; 2] {
        match self.profile {
            RevolvedProfile::Ruled { slope, ratio, .. } => {
                let [low, high] = v.map(|v| self.radius_at(v).abs());
                let ratio = ratio.max(1.0);
                [low.max(high) * ratio, (slope * ratio).portable_hypot(1.0)]
            }
            RevolvedProfile::Circular { offset, radius } => {
                [offset.abs() + radius.abs(), radius.abs()]
            }
        }
    }

    /// Whether two points of the parameters that are `gap` apart at the second
    /// parameter `v` are one point within the distance `tolerance`. A radius
    /// below one counts as one: a step of the angle at a pole or at an apex
    /// moves no point, and joins nothing.
    #[must_use]
    pub fn meets(&self, gap: [f64; 2], v: f64, tolerance: f64) -> bool {
        let climb = match self.profile {
            RevolvedProfile::Ruled { .. } => 1.0,
            RevolvedProfile::Circular { radius, .. } => radius.abs().max(1.0),
        };
        gap[0].abs() * self.radius_at(v).abs().max(1.0) <= tolerance
            && gap[1].abs() * climb <= tolerance
    }

    /// Whether the section at the second parameter `v` is a point on the axis:
    /// a pole of a sphere or a torus, or the apex of a cone. The angle has no
    /// value there.
    #[must_use]
    pub fn is_pole(&self, v: f64) -> bool {
        let scale = match self.profile {
            RevolvedProfile::Ruled { slope: 0.0, .. } => return false,
            RevolvedProfile::Ruled { radius, .. } => radius.abs(),
            RevolvedProfile::Circular { offset, radius } => offset.abs().max(radius.abs()),
        };
        self.radius_at(v).abs() <= EPS_POLE * scale.max(1.0)
    }
}

impl From<&CylinderSurface> for RevolvedForm {
    fn from(cylinder: &CylinderSurface) -> Self {
        let profile = RevolvedProfile::Ruled {
            radius: cylinder.radius().get(),
            slope: 0.0,
            ratio: 1.0,
        };
        Self::new(cylinder.origin(), cylinder.frame(), profile)
    }
}

impl From<&ConeSurface> for RevolvedForm {
    fn from(cone: &ConeSurface) -> Self {
        let profile = RevolvedProfile::Ruled {
            radius: cone.radius().get(),
            slope: cone.half_angle().get().portable_tan(),
            ratio: cone.ratio().get(),
        };
        Self::new(cone.origin(), cone.frame(), profile)
    }
}

impl From<&SphereSurface> for RevolvedForm {
    fn from(sphere: &SphereSurface) -> Self {
        let profile = RevolvedProfile::Circular {
            offset: 0.0,
            radius: sphere.radius().get(),
        };
        Self::new(sphere.center(), sphere.frame(), profile)
    }
}

impl From<&TorusSurface> for RevolvedForm {
    fn from(torus: &TorusSurface) -> Self {
        // A reversed parameter frame has at `(u, v)` the point that the
        // standard frame has at `(u + π, π − v)`. That is the point at
        // `(u, v)` of the profile at the negated distance.
        let major = torus.major_radius().get();
        let profile = RevolvedProfile::Circular {
            offset: if torus.parameter_frame_reversed() {
                -major
            } else {
                major
            },
            radius: torus.minor_radius().get(),
        };
        Self::new(torus.center(), torus.frame(), profile)
    }
}

/// The surface that a circle in a plane through an axis sweeps about that axis:
/// a sphere when the center is on the axis to `tolerance`, a torus beside it.
///
/// The angle zero is at `side` on a sphere and at the center of the circle on a
/// torus. `None` when rounding tilts the direction to the center off the
/// perpendicular of the axis.
#[must_use]
pub fn revolved_circle(
    center: FinitePoint3,
    radius: PositiveLength,
    (origin, axis): (Point3, UnitVector3),
    side: UnitVector3,
    tolerance: f64,
) -> Option<SolvedSurfaceGeometry> {
    let from_origin = center.get().vector_from(origin);
    let axial = from_origin.dot(*axis.as_raw());
    let on_axis = origin.translated(*axis.as_raw(), axial);
    let radial = center.get().vector_from(on_axis);
    if radial.norm() <= tolerance {
        let frame = OrthonormalFrame3::from_units(axis, side)?;
        return Some(SolvedSurfaceGeometry::Sphere(SphereSurface::new(
            center,
            frame,
            radius.into(),
        )));
    }
    let major_radius = PositiveLength::new(radial.norm())?;
    let (reference, _) = UnitVector3::normalized_with_length(radial)?;
    Some(SolvedSurfaceGeometry::Torus(TorusSurface::new(
        FinitePoint3::new(on_axis)?,
        OrthonormalFrame3::from_units(axis, reference)?,
        major_radius,
        radius.into(),
    )))
}

#[cfg(test)]
mod tests {
    use std::f64::consts::{FRAC_PI_2, PI};

    use super::RevolvedForm;
    use crate::eval::admission::EvaluationAdmission;
    use crate::eval::decode::{nurbs_surface_point, surface_point};
    use crate::geometry::analytic::{ConeSurface, CylinderSurface, SphereSurface, TorusSurface};
    use crate::geometry::nurbs::arc::RationalArc;
    use crate::geometry::SolvedSurfaceGeometry;
    use crate::math::{Point3, Vector3};

    #[test]
    fn a_pole_is_where_the_section_lies_on_the_axis() {
        let origin = Point3::new(0.0, 0.0, 0.0);
        let axis = Vector3::new(0.0, 0.0, 1.0);
        let reference = Vector3::new(1.0, 0.0, 0.0);

        let sphere = SphereSurface::try_new(origin, axis, reference, 2.0).expect("sphere");
        let sphere = RevolvedForm::from(&sphere);
        assert!(sphere.is_pole(FRAC_PI_2) && sphere.is_pole(-FRAC_PI_2));
        assert!(sphere.is_pole(FRAC_PI_2 - 1.0e-8));
        assert!(!sphere.is_pole(FRAC_PI_2 - 1.0e-3) && !sphere.is_pole(0.0));

        let cone =
            ConeSurface::try_new(origin, axis, reference, 3.0, 1.0, 0.25 * PI).expect("cone");
        let cone = RevolvedForm::from(&cone);
        assert!(cone.is_pole(-3.0) && !cone.is_pole(0.0));

        let cylinder = CylinderSurface::try_new(origin, axis, reference, 1.0e-9).expect("cylinder");
        assert!(!RevolvedForm::from(&cylinder).is_pole(0.0));

        let ring = TorusSurface::try_new(origin, axis, reference, 5.0, 2.0).expect("torus");
        assert!(!RevolvedForm::from(&ring).is_pole(PI));
        let horn = TorusSurface::try_new(origin, axis, reference, 2.0, 2.0).expect("torus");
        assert!(RevolvedForm::from(&horn).is_pole(PI));
    }

    #[test]
    fn a_step_of_the_angle_counts_as_its_length_on_the_section() {
        let cylinder = |radius| {
            let origin = Point3::new(0.0, 0.0, 0.0);
            let (axis, reference) = (Vector3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0));
            let cylinder = CylinderSurface::try_new(origin, axis, reference, radius);
            RevolvedForm::from(&cylinder.expect("cylinder"))
        };
        let meets = |radius, gap| cylinder(radius).meets(gap, 0.0, 1.0e-3);
        assert!(meets(1.0e4, [5.0e-8, 0.0]) && !meets(1.0e4, [5.0e-7, 0.0]));
        assert!(meets(1.0e-2, [5.0e-4, 0.0]) && !meets(1.0e-2, [5.0e-3, 0.0]));
        assert!(meets(1.0e4, [0.0, 5.0e-4]) && !meets(1.0e4, [0.0, 5.0e-3]));
    }

    #[test]
    fn a_patch_that_ends_at_the_apex_has_one_point_there() {
        let origin = Point3::new(1.0, -2.0, 0.5);
        let axis = Vector3::new(0.0, 0.0, 1.0);
        let reference = Vector3::new(1.0, 0.0, 0.0);
        let cone = ConeSurface::try_new(origin, axis, reference, 3.0, 1.0, 0.7).expect("cone");
        let form = RevolvedForm::from(&cone);
        let apex = -3.0 / 0.7_f64.tan();
        // The rounded parameter of the apex lies past it.
        assert!(form.radius_at(apex) < 0.0);
        let turn = RationalArc::circular([0.0, PI], [0.0, PI]).expect("turn");
        for v in [apex, apex - 1.0e-12] {
            let patch = form.patch(turn, false, [v, 1.0], false).expect("patch");
            let tip = Point3::new(origin.x, origin.y, origin.z + v);
            let poles = patch.surface.poles();
            assert!(poles.iter().step_by(2).all(|pole| pole.get() == tip));
        }
        assert!(form.end_radius(apex - 1.0e-3) < 0.0);
    }

    #[test]
    fn a_patch_equals_its_surface_over_the_box() {
        let origin = Point3::new(1.0, -2.0, 0.5);
        let axis = Vector3::new(0.0, 0.6, 0.8);
        let reference = Vector3::new(1.0, 0.0, 0.0);
        // The band of the cone holds the apex at -5.
        let cone = ConeSurface::try_new(origin, axis, reference, 5.0, 0.6, 0.25 * PI);
        let ring = TorusSurface::try_new(origin, axis, reference, 5.0, 2.0).expect("torus");
        let reversed = TorusSurface::with_parameter_frame_reversed(
            ring.center(),
            *ring.frame(),
            ring.major_radius(),
            ring.minor_radius(),
            true,
        );
        let sphere = SphereSurface::try_new(origin, axis, reference, 3.0).expect("sphere");
        for (surface, u, v) in [
            (
                SolvedSurfaceGeometry::Cone(cone.expect("cone")),
                [0.3, 5.9],
                [-7.0, 2.0],
            ),
            (
                SolvedSurfaceGeometry::Sphere(sphere),
                [-1.0, 4.0],
                [-FRAC_PI_2, 1.4],
            ),
            (
                SolvedSurfaceGeometry::Torus(ring),
                [0.0, 2.0 * PI],
                [0.2, 4.0],
            ),
            (
                SolvedSurfaceGeometry::Torus(reversed),
                [-0.5, 2.5],
                [0.2, 4.0],
            ),
        ] {
            let turn = RationalArc::circular(u, u).expect("turn");
            let patch = RevolvedForm::of(&surface)
                .expect("a surface of revolution")
                .patch(turn, false, v, false)
                .expect("patch");
            for step in 0..=20 {
                let part = f64::from(step) / 20.0;
                for (a, b) in [(part, 0.3), (part, part), (0.7, part)] {
                    let at = [u[0] + a * (u[1] - u[0]), v[0] + b * (v[1] - v[0])];
                    let expected =
                        surface_point(EvaluationAdmission::Standard, &surface, at[0], at[1])
                            .expect("a point of the surface")
                            .get();
                    let found = nurbs_surface_point(
                        EvaluationAdmission::Standard,
                        &patch.surface,
                        turn.parameter(at[0]),
                        patch.profile.map_or(at[1], |arc| arc.parameter(at[1])),
                    )
                    .expect("a point of the patch")
                    .get();
                    assert!(found.distance(expected) <= 1.0e-12, "{surface:?} at {at:?}");
                }
            }
            let form = RevolvedForm::of(&surface).expect("a surface of revolution");
            assert!(form.patch(turn, false, [v[1], v[0]], false).is_err());
        }
    }
}
