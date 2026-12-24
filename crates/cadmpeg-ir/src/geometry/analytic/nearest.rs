// SPDX-License-Identifier: Apache-2.0
//! The distance from a point to an analytic surface, the nearest point, and the
//! normal there.
//!
//! The surface is the complete one: a cone has both nappes, and a torus whose
//! tube reaches over its axis has both sheets.

use crate::geometry::revolved::{RevolvedForm, RevolvedProfile};
use crate::geometry::SolvedSurfaceGeometry;
use crate::math::portable::Portable;
use crate::math::{Point3, Vector3};
use crate::units::{FinitePoint3, UnitVector3};

/// The share of the radius of a cone up to which the radius of a section is
/// rounding of the slope, so that the section is the apex.
const EPS_APEX: f64 = 2.0 * f64::EPSILON;

/// The share of the largest coordinate up to which the distance from an axis is
/// rounding of the coordinates, so that the point is on the axis.
const EPS_ON_AXIS: f64 = 8.0 * f64::EPSILON;

/// One of the two halves of a cone, which meet at its apex.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Nappe {
    /// The half on which the signed radius is positive.
    Positive,
    /// The half past the apex, on which the signed radius is negative.
    Negative,
}

impl Nappe {
    /// The nappe with a section of the signed radius `section`.
    fn of(section: f64) -> Self {
        if section < 0.0 {
            Self::Negative
        } else {
            Self::Positive
        }
    }
}

impl SolvedSurfaceGeometry {
    /// The distance from `point` to a plane, a cylinder, a cone, a sphere or a
    /// torus, also where a rigid motion places it.
    ///
    /// The distance has a sign: it is positive on the side of a plane to which
    /// the normal points, and outside of the other surfaces. On a torus whose
    /// tube reaches over its axis, the sign is that of the nearer sheet. `None`
    /// for the other kinds of surface and where the distance is not finite.
    #[must_use]
    pub fn signed_distance(&self, point: Point3) -> Option<f64> {
        match self {
            Self::Plane(plane) => {
                let height = point
                    .vector_from(plane.origin().get())
                    .dot(*plane.frame().axis().as_raw());
                height.is_finite().then_some(height)
            }
            Self::Transformed(placed) if placed.transform().is_proper_rigid() => {
                let inverse = placed.transform().try_inverse_affine().ok()?;
                placed
                    .basis()
                    .signed_distance(inverse.apply_point(point)?.get())
            }
            _ => RevolvedForm::of(self)?.signed_distance(point),
        }
    }

    /// The point nearest to `point` on a surface of which
    /// [`Self::signed_distance`] gives the distance.
    ///
    /// `None` where a complete circle of points is nearest: on the axis of a
    /// cylinder, a circular cone or a torus, within the rounding of the
    /// coordinates, and at the center of a sphere or of the tube of a torus.
    /// Where two points are equally near, it is one of them.
    #[must_use]
    pub fn nearest_point(&self, point: Point3) -> Option<FinitePoint3> {
        self.foot(point, None)
    }

    /// The nappe of a cone that is nearest to `point`: the one on the same side
    /// of the apex. `None` for another surface.
    pub(crate) fn nappe_at(&self, point: Point3) -> Option<Nappe> {
        match self {
            Self::Cone(cone) => {
                let form = RevolvedForm::from(cone);
                let height = point.vector_from(form.origin).dot(form.z);
                Some(Nappe::of(form.radius_at(height)))
            }
            Self::Transformed(placed) if placed.transform().is_proper_rigid() => {
                let inverse = placed.transform().try_inverse_affine().ok()?;
                placed.basis().nappe_at(inverse.apply_point(point)?.get())
            }
            _ => None,
        }
    }

    /// The point nearest to `point`, on a cone the one on `nappe` where that is
    /// given.
    ///
    /// On a circular cone it is the foot on the ruling of the nappe in the half
    /// plane that the axis and the point bound. That ruling continues past the
    /// apex, and [`Self::nappe_at`] tells whether the foot does. On an elliptic
    /// cone, only the nearest nappe has a foot.
    pub(crate) fn foot(&self, point: Point3, nappe: Option<Nappe>) -> Option<FinitePoint3> {
        match self {
            Self::Plane(plane) => {
                let normal = *plane.frame().axis().as_raw();
                let height = point.vector_from(plane.origin().get()).dot(normal);
                FinitePoint3::new(point.translated(normal, -height))
            }
            Self::Transformed(placed) if placed.transform().is_proper_rigid() => {
                let inverse = placed.transform().try_inverse_affine().ok()?;
                let foot = placed
                    .basis()
                    .foot(inverse.apply_point(point)?.get(), nappe)?;
                placed.transform().apply_point(foot.get())
            }
            _ => RevolvedForm::of(self)?.foot(point, nappe),
        }
    }

    /// The unit normal at a point of a surface of which
    /// [`Self::signed_distance`] gives the distance, to the side on which the
    /// distance is positive.
    ///
    /// For a point beside the surface it is the normal at the nearest point,
    /// except on an elliptic cone. `None` where the surface has no normal: at
    /// the apex of a cone and on the axis of a surface of revolution.
    #[must_use]
    pub fn normal_at(&self, point: Point3) -> Option<UnitVector3> {
        match self {
            Self::Plane(plane) => Some(*plane.frame().axis()),
            Self::Transformed(placed) if placed.transform().is_proper_rigid() => {
                let inverse = placed.transform().try_inverse_affine().ok()?;
                let normal = placed
                    .basis()
                    .normal_at(inverse.apply_point(point)?.get())?;
                UnitVector3::normalized(placed.transform().apply_vector(*normal.as_raw())?.get())
            }
            _ => RevolvedForm::of(self)?.normal_at(point),
        }
    }
}

/// The nearest point in the half plane that the axis and the point bound.
struct MeridianFoot {
    distance: f64,
    /// The distance of the nearest point from the axis.
    across: f64,
    height: f64,
}

impl RevolvedForm {
    /// The distance from `point` to this surface, positive outside of it, as
    /// [`SolvedSurfaceGeometry::signed_distance`] states it.
    #[must_use]
    pub fn signed_distance(&self, point: Point3) -> Option<f64> {
        let (height, radial) = self.height_and_radial(point);
        let distance = match self.profile {
            RevolvedProfile::Ruled {
                radius,
                slope,
                ratio,
            } if ratio != 1.0 => self.elliptic_foot(point, height, [radius, slope, ratio])?.0,
            _ => self.meridian_foot(height, radial.norm(), None).distance,
        };
        distance.is_finite().then_some(distance)
    }

    /// The point of this surface nearest to `point`, as
    /// [`SolvedSurfaceGeometry::nearest_point`] states it.
    #[must_use]
    pub fn nearest_point(&self, point: Point3) -> Option<FinitePoint3> {
        self.foot(point, None)
    }

    /// The point nearest to `point`, as [`SolvedSurfaceGeometry::foot`] states
    /// it.
    fn foot(&self, point: Point3, nappe: Option<Nappe>) -> Option<FinitePoint3> {
        let (height, radial) = self.height_and_radial(point);
        if let RevolvedProfile::Ruled {
            radius,
            slope,
            ratio,
        } = self.profile
        {
            if ratio != 1.0 {
                if nappe.is_some_and(|nappe| nappe != Nappe::of(self.radius_at(height))) {
                    return None;
                }
                let (_, [x, y, height]) =
                    self.elliptic_foot(point, height, [radius, slope, ratio])?;
                return FinitePoint3::new(
                    self.origin
                        .translated(self.z, height)
                        .translated(self.x, x)
                        .translated(self.y, y),
                );
            }
        }
        // Near the axis, the difference that gives the radial part keeps a part
        // along the axis from rounding, which the radius would then enlarge.
        let radial = radial - self.z.scale(radial.dot(self.z));
        let largest = [point, self.origin]
            .iter()
            .flat_map(|at| [at.x, at.y, at.z])
            .fold(0.0_f64, |largest, value| largest.max(value.abs()));
        let across = match radial.norm() {
            across if across <= EPS_ON_AXIS * largest => 0.0,
            across => across,
        };
        let foot = self.meridian_foot(height, across, nappe);
        let center = self.origin.translated(self.z, foot.height);
        FinitePoint3::new(if across > 0.0 {
            center.translated(radial, foot.across / across)
        } else if foot.across == 0.0 {
            center
        } else {
            return None;
        })
    }

    /// The unit normal at `point`, as [`SolvedSurfaceGeometry::normal_at`]
    /// states it.
    fn normal_at(&self, point: Point3) -> Option<UnitVector3> {
        let (height, radial) = self.height_and_radial(point);
        let across = radial.norm();
        UnitVector3::normalized(match self.profile {
            // The gradient of the size of the section through the point less
            // the size of the section at its height.
            RevolvedProfile::Ruled { slope, ratio, .. } => {
                let (outward, size) = if ratio == 1.0 {
                    (radial, across)
                } else {
                    let (x, y) = (radial.dot(self.x), radial.dot(self.y) / ratio);
                    (
                        self.x.scale(x) + self.y.scale(y / ratio),
                        x.portable_hypot(y),
                    )
                };
                let rise = slope * self.radius_at(height).signum();
                outward.scale(1.0 / size) - self.z.scale(rise)
            }
            RevolvedProfile::Circular { offset, radius } => {
                let center = sheet_center(offset, radius, height, across);
                let from_center = if center == 0.0 {
                    radial
                } else {
                    radial.scale(1.0 - center / across)
                };
                from_center + self.z.scale(height)
            }
        })
    }

    /// The height of `point` along the axis and its displacement from there.
    fn height_and_radial(&self, point: Point3) -> (f64, Vector3) {
        let delta = point.vector_from(self.origin);
        let height = delta.dot(self.z);
        (height, delta - self.z.scale(height))
    }

    /// The foot of the point at `height` and at the distance `across` from the
    /// axis, on a surface with circular sections. It is on the ruling of
    /// `nappe` where that is given.
    fn meridian_foot(&self, height: f64, across: f64, nappe: Option<Nappe>) -> MeridianFoot {
        match self.profile {
            RevolvedProfile::Ruled { radius, slope, .. } => {
                let section = match slope.mul_add(height, radius) {
                    section if section.abs() <= EPS_APEX * radius.abs() => 0.0,
                    section => section,
                };
                let (section, slope) = match nappe.unwrap_or_else(|| Nappe::of(section)) {
                    Nappe::Positive => (section, slope),
                    Nappe::Negative => (-section, -slope),
                };
                let gap = across - section;
                let step = gap / slope.mul_add(slope, 1.0);
                MeridianFoot {
                    distance: gap / 1.0_f64.portable_hypot(slope),
                    across: across - step,
                    height: slope.mul_add(step, height),
                }
            }
            RevolvedProfile::Circular { offset, radius } => {
                let center = sheet_center(offset, radius, height, across);
                let reach = (across - center).portable_hypot(height);
                let share = radius.abs() / reach;
                MeridianFoot {
                    distance: reach - radius.abs(),
                    across: (across - center).mul_add(share, center),
                    height: height * share,
                }
            }
        }
    }

    /// The signed distance of `point` from a cone with elliptic sections, and
    /// the foot along the axes of the frame.
    ///
    /// Let a section have the semiaxes `long·ρ` and `short·ρ`, with
    /// `ρ = radius + slope·height`. For one `λ` the foot of the point
    /// `(p, q, h)` is `(p/(1 + λ/long²), q/(1 + λ/short²), h + λ·slope·ρ)`,
    /// and there `ρ` is `ρ(h)/(1 − λ·slope²)`. No denominator is negative at
    /// the nearest foot. Between those limits, the size of the section through
    /// the foot falls and `|ρ|` rises, so a bisection finds where the two are
    /// equal.
    fn elliptic_foot(
        &self,
        point: Point3,
        height: f64,
        [radius, slope, ratio]: [f64; 3],
    ) -> Option<(f64, [f64; 3])> {
        let delta = point.vector_from(self.origin);
        let (x, y) = (delta.dot(self.x), delta.dot(self.y));
        let section = slope.mul_add(height, radius);
        if ![x, y, section].iter().all(|value| value.is_finite()) {
            return None;
        }
        let ([long, short], [p, q]) = if ratio < 1.0 {
            ([1.0, ratio], [x, y])
        } else {
            ([ratio, 1.0], [y, x])
        };
        let size = |p: f64, q: f64| (p / long).portable_hypot(q / short);
        // The unknown is the denominator `1 + λ/short²`, which keeps its
        // relative precision where it comes near to zero.
        let multiplier = |share: f64| short * short * (share - 1.0);
        let along_long = |share: f64| p / (1.0 + multiplier(share) / (long * long));
        let section_at = |share: f64| section / (1.0 - multiplier(share) * slope * slope);
        let foot = |share: f64, foot_q: f64| {
            let foot_p = along_long(share);
            let rho = size(foot_p, foot_q).copysign(section);
            let rise = multiplier(share) * slope * rho;
            let distance = (foot_p - p)
                .portable_hypot(foot_q - q)
                .portable_hypot(rise)
                .copysign(size(p, q) - section.abs());
            let (foot_x, foot_y) = if ratio < 1.0 {
                (foot_p, foot_q)
            } else {
                (foot_q, foot_p)
            };
            distance
                .is_finite()
                .then_some((distance, [foot_x, foot_y, height + rise]))
        };

        // The foot of a point on the plane of the long semiaxis can leave that
        // plane, on either side. The section then gives its place.
        if q == 0.0 {
            let (rho, kept) = (section_at(0.0).abs(), along_long(0.0).abs() / long);
            if rho >= kept {
                return foot(0.0, short * ((rho - kept) * (rho + kept)).sqrt());
            }
        }

        // `|ρ|` has no limit at the first bound, and the section through the
        // foot is not larger than the one through the point at the second.
        let bound =
            (1.0 / (slope * slope)).min((p * long).portable_hypot(q * short) / section.abs());
        let (mut low, mut high) = (0.0, 1.0 + bound / (short * short));
        if !high.is_finite() {
            return None;
        }
        loop {
            let middle = 0.5 * (low + high);
            if middle <= low || middle >= high {
                return foot(high, q / high);
            }
            if size(along_long(middle), q / middle) > section_at(middle).abs() {
                low = middle;
            } else {
                high = middle;
            }
        }
    }
}

/// The place across the axis of the center of the profile circle nearest to the
/// point at `height` and at the distance `across` from the axis.
///
/// The half plane cuts the tube of a torus in two circles, the second one about
/// a center past the axis. The mean distance from the two centers is not less
/// than `offset`, so the second circle is nearer only where the tube reaches
/// over the axis.
fn sheet_center(offset: f64, radius: f64, height: f64, across: f64) -> f64 {
    let (offset, radius) = (offset.abs(), radius.abs());
    if offset == 0.0 || radius <= offset {
        return offset;
    }
    let reach = |center: f64| (across - center).portable_hypot(height);
    if reach(offset) + reach(-offset) < 2.0 * radius {
        -offset
    } else {
        offset
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_4, TAU};

    use super::Nappe;
    use crate::geometry::analytic::{
        ConeSurface, CylinderSurface, PlaneSurface, SphereSurface, TorusSurface,
    };
    use crate::geometry::revolved::{RevolvedForm, RevolvedProfile};
    use crate::geometry::{PlacedSurface, SolvedSurfaceGeometry};
    use crate::math::{Point3, Vector3};
    use crate::transform::Transform;
    use crate::units::{FinitePoint3, UnitVector3};

    const X: Vector3 = Vector3 {
        x: 1.0,
        y: 0.0,
        z: 0.0,
    };
    const Z: Vector3 = Vector3 {
        x: 0.0,
        y: 0.0,
        z: 1.0,
    };

    fn origin() -> Point3 {
        Point3::new(0.0, 0.0, 0.0)
    }

    fn cone(radius: f64, ratio: f64, half_angle: f64) -> SolvedSurfaceGeometry {
        SolvedSurfaceGeometry::Cone(
            ConeSurface::try_new(origin(), Z, X, radius, ratio, half_angle).expect("cone"),
        )
    }

    fn sphere(radius: f64) -> SolvedSurfaceGeometry {
        SolvedSurfaceGeometry::Sphere(
            SphereSurface::try_new(origin(), Z, X, radius).expect("sphere"),
        )
    }

    fn torus(major: f64, minor: f64) -> SolvedSurfaceGeometry {
        SolvedSurfaceGeometry::Torus(
            TorusSurface::try_new(origin(), Z, X, major, minor).expect("torus"),
        )
    }

    fn cylinder(radius: f64) -> SolvedSurfaceGeometry {
        SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(origin(), Z, X, radius).expect("cylinder"),
        )
    }

    fn assert_distances(surface: &SolvedSurfaceGeometry, expected: &[([f64; 3], f64)]) {
        for (point, expected) in expected {
            let distance = surface
                .signed_distance(Point3::from(*point))
                .expect("distance");
            assert!(
                (distance - expected).abs() <= 1.0e-12,
                "{point:?}: {distance}"
            );
        }
    }

    #[test]
    fn a_cone_measures_points_at_and_behind_its_apex() {
        assert_distances(
            &cone(1.0, 1.0, FRAC_PI_4),
            &[
                ([0.0, 0.0, -1.0], 0.0),
                ([0.0, 0.0, 0.0], -FRAC_1_SQRT_2),
                ([2.0, 0.0, 1.0], 0.0),
                ([1.0, 0.0, -2.0], 0.0),
                ([3.0, 0.0, 0.0], 2.0_f64.sqrt()),
            ],
        );
    }

    #[test]
    fn a_torus_wider_than_its_ring_measures_both_sheets() {
        assert_distances(
            &torus(2.0, 5.0),
            &[
                ([7.0, 0.0, 0.0], 0.0),
                ([3.0, 0.0, 0.0], 0.0),
                ([1.0, 0.0, 4.0], 0.0),
                ([3.5, 0.0, 0.0], 0.5),
            ],
        );
    }

    #[test]
    fn a_plane_measures_along_its_normal() {
        let plane = SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(Point3::new(0.0, 0.0, 2.0), Z, X).expect("plane"),
        );
        assert_distances(&plane, &[([5.0, 6.0, 7.0], 5.0), ([5.0, 6.0, 0.0], -2.0)]);
        assert_eq!(
            plane.nearest_point(Point3::new(5.0, 6.0, 7.0)).unwrap(),
            Point3::new(5.0, 6.0, 2.0)
        );
    }

    #[test]
    fn the_sign_of_a_radius_does_not_move_the_nearest_point() {
        let point = Point3::new(0.0, 3.0, 4.0);
        for radius in [2.0, -2.0] {
            let nearest = sphere(radius).nearest_point(point).expect("nearest").get();
            assert!(nearest.distance(Point3::new(0.0, 1.2, 1.6)) <= 1.0e-12);
        }
        for minor in [1.0, -1.0] {
            let nearest = torus(6.0, minor)
                .nearest_point(Point3::new(0.0, 9.0, 0.0))
                .expect("nearest")
                .get();
            assert!(nearest.distance(Point3::new(0.0, 7.0, 0.0)) <= 1.0e-12);
        }
    }

    #[test]
    fn a_circle_of_nearest_points_gives_no_nearest_point() {
        let on_axis = Point3::new(0.0, 0.0, 0.5);
        for surface in [cylinder(1.0), cone(1.0, 1.0, FRAC_PI_4), torus(3.0, 1.0)] {
            assert_eq!(surface.nearest_point(on_axis), None);
            assert!(surface.signed_distance(on_axis).is_some());
        }
        assert_eq!(sphere(1.0).nearest_point(origin()), None);
        assert_eq!(
            torus(3.0, 1.0).nearest_point(Point3::new(3.0, 0.0, 0.0)),
            None
        );
        let apex = cone(1.0, 1.0, FRAC_PI_4).nearest_point(Point3::new(0.0, 0.0, -1.0));
        assert_eq!(apex.unwrap(), Point3::new(0.0, 0.0, -1.0));
        let pole = sphere(1.0).nearest_point(Point3::new(0.0, 0.0, 9.0));
        assert_eq!(pole.unwrap(), Point3::new(0.0, 0.0, 1.0));
    }

    #[test]
    fn a_tilted_axis_has_no_nearest_point_and_the_points_beside_it_do() {
        let origin = Point3::new(12.0, -7.0, 31.0);
        for tilt in [
            Vector3::new(1.0, 2.0, -0.7),
            Vector3::new(-0.3, 0.1, 5.0),
            Vector3::new(1.0, 1.0, 1.0),
        ] {
            let axis = UnitVector3::normalized(tilt).expect("axis");
            let across = *axis.derived_reference().as_raw();
            let axis = *axis.as_raw();
            let cone = |ratio| ConeSurface::try_new(origin, axis, across, 5.0, ratio, 0.4);
            let surfaces = [
                SolvedSurfaceGeometry::Cylinder(
                    CylinderSurface::try_new(origin, axis, across, 5.0).expect("cylinder"),
                ),
                SolvedSurfaceGeometry::Cone(cone(1.0).expect("cone")),
                SolvedSurfaceGeometry::Torus(
                    TorusSurface::try_new(origin, axis, across, 5.0, 2.0).expect("torus"),
                ),
            ];
            for surface in &surfaces {
                for height in [-3.3, 0.1, 0.7, 19.0] {
                    let on_axis = origin.translated(axis, height);
                    assert_eq!(surface.nearest_point(on_axis), None, "{surface:?}");
                    for beside in [1.0e-12, 1.0e-9, 1.0e-3] {
                        let point = on_axis.translated(across, beside);
                        let nearest = surface.nearest_point(point).expect("nearest").get();
                        let left = surface.signed_distance(nearest).expect("distance");
                        assert!(left.abs() <= 1.0e-12, "{surface:?} {point:?}: {left}");
                        let distance = surface.signed_distance(point).expect("distance");
                        assert!((nearest.distance(point) - distance.abs()).abs() <= 1.0e-12);
                    }
                }
            }
            let sphere = SolvedSurfaceGeometry::Sphere(
                SphereSurface::try_new(origin, axis, across, 5.0).expect("sphere"),
            );
            let pole = sphere.nearest_point(origin.translated(axis, 9.0));
            assert!(pole.unwrap().distance(origin.translated(axis, 5.0)) <= 1.0e-12);
        }
    }

    #[test]
    fn each_nappe_has_its_own_foot() {
        // The rulings in the half plane of the point leave the apex at 45° up
        // and down, so the feet are at the middle of the coordinates.
        let cone = cone(0.0, 1.0, FRAC_PI_4);
        let past_apex = Point3::new(3.0, 0.0, -1.0);
        assert_eq!(cone.nappe_at(past_apex), Some(Nappe::Negative));
        let foot = |nappe| cone.foot(past_apex, nappe).expect("foot").get();
        let (near, far) = (Point3::new(2.0, 0.0, -2.0), Point3::new(1.0, 0.0, 1.0));
        assert!(foot(None).distance(near) <= 1.0e-12);
        assert!(foot(Some(Nappe::Negative)).distance(near) <= 1.0e-12);
        assert!(foot(Some(Nappe::Positive)).distance(far) <= 1.0e-12);
        assert_eq!(cylinder(1.0).nappe_at(past_apex), None);
    }

    #[test]
    fn the_normal_is_the_gradient_of_the_distance() {
        let turned = Transform::affine([
            [0.0, -1.0, 0.0, 10.0],
            [1.0, 0.0, 0.0, 20.0],
            [0.0, 0.0, 1.0, 30.0],
        ])
        .expect("transform");
        let placed = |basis| {
            SolvedSurfaceGeometry::Transformed(
                PlacedSurface::try_new(Box::new(basis), turned).expect("placed"),
            )
        };
        let step = 1.0e-5;
        for surface in [
            cylinder(2.0),
            cone(2.0, 1.0, -0.3),
            cone(2.0, 0.4, 0.3),
            cone(1.0, 2.5, -0.7),
            sphere(-3.0),
            torus(3.0, 1.0),
            torus(2.0, 3.0),
            placed(cone(2.0, 0.5, 0.3)),
        ] {
            let around = match surface {
                SolvedSurfaceGeometry::Transformed(_) => Point3::new(10.0, 20.0, 30.0),
                _ => origin(),
            };
            for x in [-3.1, 0.4, 1.7] {
                for y in [-2.2, 0.9] {
                    for z in [-13.0, -1.0, 0.7, 4.3] {
                        let near = around.translated(Vector3::new(x, y, z), 1.0);
                        let on_surface = surface.nearest_point(near).expect("nearest").get();
                        let normal = surface.normal_at(on_surface).expect("normal");
                        let distance = |along, step| {
                            surface
                                .signed_distance(on_surface.translated(along, step))
                                .expect("distance")
                        };
                        let slope =
                            |along| (distance(along, step) - distance(along, -step)) / (2.0 * step);
                        let gradient = Vector3::new(slope(X), slope(Z.cross(X)), slope(Z));
                        assert!(
                            (gradient - *normal.as_raw()).norm() <= 1.0e-8,
                            "{surface:?} {on_surface:?}: {normal:?} against {gradient:?}"
                        );
                    }
                }
            }
        }
        let apex = Point3::new(0.0, 0.0, -1.0);
        assert_eq!(cone(1.0, 1.0, FRAC_PI_4).normal_at(apex), None);
    }

    #[test]
    fn a_placed_surface_measures_in_its_own_coordinates() {
        let quarter_turn = Transform::affine([
            [0.0, -1.0, 0.0, 10.0],
            [1.0, 0.0, 0.0, 20.0],
            [0.0, 0.0, 1.0, 30.0],
        ])
        .expect("transform");
        let placed = SolvedSurfaceGeometry::Transformed(
            PlacedSurface::try_new(Box::new(sphere(2.0)), quarter_turn).expect("placed"),
        );
        let point = Point3::new(15.0, 20.0, 30.0);
        assert_eq!(placed.signed_distance(point), Some(3.0));
        assert_eq!(
            placed.nearest_point(point).unwrap(),
            Point3::new(12.0, 20.0, 30.0)
        );
    }

    #[test]
    fn analytic_normal_projections() {
        let close = |actual: Option<FinitePoint3>, expected: Point3| {
            assert!(actual.unwrap().get().distance(expected) < 1.0e-12);
        };
        let origin = Point3::new(0.0, 0.0, 0.0);
        let axis = Vector3::new(0.0, 0.0, 1.0);
        let reference = Vector3::new(1.0, 0.0, 0.0);
        let plane =
            SolvedSurfaceGeometry::Plane(PlaneSurface::try_new(origin, axis, reference).unwrap());
        let cylinder = SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(origin, axis, reference, 2.0).unwrap(),
        );
        let sphere = SolvedSurfaceGeometry::Sphere(
            SphereSurface::try_new(origin, axis, reference, 2.0).unwrap(),
        );
        let cone = SolvedSurfaceGeometry::Cone(
            ConeSurface::try_new(origin, axis, reference, 0.0, 1.0, FRAC_PI_4).unwrap(),
        );
        for t in [0.0_f64, 0.25, 1.0, 2.0] {
            let point = Point3::new(3.0 * t.cos(), 3.0 * t.sin(), 1.0);
            close(
                plane.nearest_point(point),
                Point3::new(point.x, point.y, 0.0),
            );
            close(
                cylinder.nearest_point(point),
                Point3::new(2.0 * t.cos(), 2.0 * t.sin(), 1.0),
            );
            let scale = 2.0 / 10.0_f64.sqrt();
            close(
                sphere.nearest_point(point),
                Point3::new(point.x * scale, point.y * scale, scale),
            );
            close(
                cone.nearest_point(point),
                Point3::new(2.0 * t.cos(), 2.0 * t.sin(), 2.0),
            );
        }
        assert!(sphere.nearest_point(origin).is_none());
        assert!(cylinder.nearest_point(origin).is_none());
    }

    #[test]
    fn a_displaced_point_is_at_the_length_of_the_displacement() {
        for (surface, on_surface) in [
            (cylinder(3.0), Point3::new(3.0, 0.0, 7.0)),
            (sphere(4.0), Point3::new(4.0, 0.0, 0.0)),
            (torus(5.0, 2.0), Point3::new(7.0, 0.0, 0.0)),
        ] {
            assert_eq!(surface.signed_distance(on_surface), Some(0.0));
            let displaced = on_surface.translated(X, 0.5);
            assert_eq!(surface.signed_distance(displaced), Some(0.5));
        }
        // The normal of the cone lies at a right angle to its generator.
        let cone = cone(3.0, 0.5, FRAC_PI_4);
        let on_surface = Point3::new(5.0, 0.0, 2.0);
        let distance = |point| cone.signed_distance(point).expect("distance");
        assert!(distance(on_surface).abs() <= 1.0e-12);
        assert!(distance(on_surface.translated(X, 0.5)) > 0.0);
        assert!(distance(on_surface.translated(X, -0.5)) < 0.0);
    }

    #[test]
    fn a_surface_without_a_closed_form_has_no_distance() {
        let unknown = SolvedSurfaceGeometry::Unknown { record: None };
        assert_eq!(unknown.signed_distance(origin()), None);
        assert_eq!(unknown.nearest_point(origin()), None);
    }

    /// The points of `form` on a grid of its parameters.
    fn samples(form: &RevolvedForm) -> Vec<Point3> {
        let step = |index: u32, count: u32| f64::from(index) / f64::from(count);
        let mut samples = Vec::new();
        for along in 0..=120 {
            let (v, height, ratio) = match form.profile {
                RevolvedProfile::Ruled { ratio, .. } => {
                    let v = 24.0 * (step(along, 120) - 0.5);
                    (v, v, ratio)
                }
                RevolvedProfile::Circular { radius, .. } => {
                    let v = TAU * step(along, 120);
                    (v, radius * v.sin(), 1.0)
                }
            };
            let rho = form.radius_at(v);
            for around in 0..96 {
                let (sine, cosine) = (TAU * step(around, 96)).sin_cos();
                samples.push(
                    form.origin
                        .translated(form.z, height)
                        .translated(form.x, rho * cosine)
                        .translated(form.y, rho * ratio * sine),
                );
            }
        }
        samples
    }

    #[test]
    fn no_point_of_a_surface_is_nearer_than_the_nearest_point() {
        let surfaces = [
            cylinder(2.0),
            cone(0.0, 1.0, FRAC_PI_4),
            cone(2.0, 1.0, -0.3),
            cone(2.0, 0.4, 0.3),
            cone(1.0, 0.5, 1.1),
            cone(1.0, 2.5, -0.7),
            cone(3.0, 0.6, 0.0),
            sphere(3.0),
            sphere(-3.0),
            torus(3.0, 1.0),
            torus(3.0, -1.0),
            torus(2.0, 3.0),
        ];
        let across = [-3.1, -0.2, 0.0, 1.0e-9, 2.0];
        let heights = [-3.0, -1.0, 0.0, 0.7, 4.3];
        for surface in &surfaces {
            let form = RevolvedForm::of(surface).expect("form");
            let samples = samples(&form);
            for x in across {
                for y in across {
                    for z in heights {
                        let point = Point3::new(x, y, z);
                        let distance = surface.signed_distance(point).expect("distance");
                        let nearest_sample = samples
                            .iter()
                            .map(|sample| sample.distance(point))
                            .fold(f64::INFINITY, f64::min);
                        assert!(
                            (distance.abs() - 1.0e-9..=distance.abs() + 0.5)
                                .contains(&nearest_sample),
                            "{surface:?} {point:?}: {distance} against {nearest_sample}"
                        );
                        let Some(nearest) = surface.nearest_point(point) else {
                            continue;
                        };
                        let nearest = nearest.get();
                        assert!(
                            (nearest.distance(point) - distance.abs()).abs() <= 1.0e-9,
                            "{surface:?} {point:?}"
                        );
                        let left = surface.signed_distance(nearest).expect("distance");
                        assert!(left.abs() <= 1.0e-9, "{surface:?} {point:?}: {left}");
                    }
                }
            }
        }
    }
}
