// SPDX-License-Identifier: Apache-2.0
//! The intersection of two carriers, each component once.

use crate::vecmath::EPS_RADIUS_AGREEMENT;
use crate::vecmath::{normalize, unit_direction};
use cadmpeg_ir::geometry::analytic::EllipseCurve;
use cadmpeg_ir::geometry::section::{plane_sphere, CylinderSection};
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::UnitVector3;

use crate::decode::analytic::equations::{
    CarrierEquation, ConeEquation, CylinderEquation, SphereEquation, TorusEquation,
};
use crate::plane::PlaneEquation;
use crate::vecmath::dot;
use cadmpeg_core::decode::exactly_one;

use super::intersection_candidates::{
    apex_plane_cone_generators, axis_containing_plane_torus_circles, circle_candidate,
    coaxial_sections, line_candidate, parallel_cylinder_generators, Component, FixedCandidates,
};

const EPS_AXIS_ORTHO: f64 = 1.0e-10;
const EPS_TRANSVERSE_RESIDUAL: f64 = 1.0e-9;
const EPS_TANGENT_HALF_WIDTH: f64 = 4.472_135_954_999_579e-5;

fn reference_in_plane(normal: UnitVector3, reference: [f64; 3]) -> [f64; 3] {
    let projected = normal.perpendicular_part(Vector3::from(reference));
    let direction = unit_direction(projected.into())
        .and_then(|direction| normal.perpendicular_direction(*direction.as_raw()))
        .unwrap_or_else(|| normal.derived_reference());
    (*direction.as_raw()).into()
}

/// The curve in which two carriers meet, where they meet in one.
pub(in super::super) fn carrier_intersection_curve(
    first: CarrierEquation,
    second: CarrierEquation,
) -> Option<Component> {
    exactly_one(carrier_intersection_components(first, second).into_iter())
}

/// The curves in which two carriers meet. A tangent component, along which the
/// carriers touch, occurs once.
pub(in super::super) fn carrier_intersection_components(
    first: CarrierEquation,
    second: CarrierEquation,
) -> FixedCandidates<Component> {
    use CarrierEquation::{Cone, Cylinder, Plane, Sphere, Torus};
    let one = |component: Option<Component>| component.into_iter().collect();
    match (first, second) {
        (Plane(first), Plane(second)) => one(first.line_with(second).map(|line| {
            let line = SolvedCurveGeometry::Line(line);
            (CurveGeometry::Solved(line), "plane_intersection_line")
        })),
        (Plane(plane), Cylinder(cylinder)) | (Cylinder(cylinder), Plane(plane)) => {
            plane_cylinder_components(plane, cylinder).unwrap_or_default()
        }
        (Plane(plane), Sphere(sphere)) | (Sphere(sphere), Plane(plane)) => {
            one(plane_sphere_circle(plane, sphere))
        }
        (Plane(plane), Cone(cone)) | (Cone(cone), Plane(plane)) => {
            let generators = apex_plane_cone_generators(plane, cone);
            if generators.is_empty() {
                one(plane_cone_conic(plane, cone))
            } else {
                generators
            }
        }
        (Plane(plane), Torus(torus)) | (Torus(torus), Plane(plane)) => {
            let meridians = axis_containing_plane_torus_circles(plane, torus);
            if meridians.is_empty() {
                coaxial_sections(first, second)
            } else {
                meridians
            }
        }
        (Cylinder(first), Cylinder(second)) => {
            parallel_cylinder_generators(first, second).unwrap_or_default()
        }
        (Cylinder(cylinder), Torus(torus)) | (Torus(torus), Cylinder(cylinder)) => {
            tangent_cylinder_torus_meridian(cylinder, torus).map_or_else(
                || coaxial_sections(first, second),
                |circle| one(Some(circle)),
            )
        }
        _ => coaxial_sections(first, second),
    }
}

fn plane_cylinder_components(
    plane: PlaneEquation,
    cylinder: CylinderEquation,
) -> Option<FixedCandidates<Component>> {
    let (section, axis) = cylinder.section(plane)?;
    let (_, normal) = plane.directed()?;
    let component = match section {
        CylinderSection::Rulings { middle, across } => {
            let touches = across.norm() <= EPS_TANGENT_HALF_WIDTH * cylinder.radius;
            let (sides, tag): (&[f64], _) = if touches {
                (&[0.0], "plane_cylinder_tangent_line")
            } else {
                (&[-1.0, 1.0], "plane_cylinder_secant_generator")
            };
            let rulings = sides.iter().filter_map(|side| {
                let origin = middle.translated(across, *side);
                line_candidate(origin.into(), (*axis.as_raw()).into(), tag)
            });
            return Some(rulings.collect());
        }
        CylinderSection::Circle { center } => circle_candidate(
            center.into(),
            (*normal.as_raw()).into(),
            reference_in_plane(normal, cylinder.ref_direction),
            cylinder.radius,
            "plane_cylinder_circle",
        ),
        CylinderSection::Ellipse {
            center,
            major_direction,
            major_radius,
        } => EllipseCurve::try_new(
            center,
            *normal.as_raw(),
            *major_direction.as_raw(),
            major_radius,
            cylinder.radius,
        )
        .ok()
        .map(|ellipse| {
            (
                CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse)),
                "plane_cylinder_ellipse",
            )
        }),
    };
    Some(component.into_iter().collect())
}

fn plane_sphere_circle(plane: PlaneEquation, sphere: SphereEquation) -> Option<Component> {
    let plane = plane.directed()?;
    let (center, radius) = plane_sphere(plane, sphere.center.into(), sphere.radius)?;
    circle_candidate(
        center.into(),
        (*plane.1.as_raw()).into(),
        reference_in_plane(plane.1, sphere.ref_direction),
        radius,
        "plane_sphere_circle",
    )
}

fn plane_cone_conic(plane: PlaneEquation, cone: ConeEquation) -> Option<Component> {
    let alignment = dot(normalize(plane.normal)?, normalize(cone.axis())?);
    let geometry = cone.section(plane)?;
    let tag = match &geometry {
        SolvedCurveGeometry::Circle(_) => "plane_cone_circle",
        SolvedCurveGeometry::Ellipse(_) if (alignment.abs() - 1.0).abs() <= EPS_AXIS_ORTHO => {
            "plane_cone_parallel_ellipse"
        }
        SolvedCurveGeometry::Ellipse(_) => "plane_cone_ellipse",
        SolvedCurveGeometry::Parabola(_) => "plane_cone_parabola",
        _ => "plane_cone_hyperbola",
    };
    Some((CurveGeometry::Solved(geometry), tag))
}

/// The circle along which a cylinder touches a torus from the inside, across
/// the tube.
fn tangent_cylinder_torus_meridian(
    cylinder: CylinderEquation,
    torus: TorusEquation,
) -> Option<Component> {
    let cylinder_axis = normalize(cylinder.axis)?;
    let torus_axis = normalize(torus.axis)?;
    let scale = torus
        .major_radius
        .max(torus.minor_radius)
        .max(cylinder.radius);
    if dot(cylinder_axis, torus_axis).abs() > EPS_AXIS_ORTHO
        || (cylinder.radius - torus.minor_radius).abs() > EPS_RADIUS_AGREEMENT * scale
    {
        return None;
    }
    let relative: [f64; 3] =
        std::array::from_fn(|index| torus.center[index] - cylinder.origin[index]);
    let axial = dot(relative, cylinder_axis);
    let closest: [f64; 3] =
        std::array::from_fn(|index| cylinder.origin[index] + axial * cylinder_axis[index]);
    let radial: [f64; 3] = std::array::from_fn(|index| closest[index] - torus.center[index]);
    let radial_distance = radial[0].hypot(radial[1]).hypot(radial[2]);
    if dot(radial, torus_axis).abs() > EPS_TRANSVERSE_RESIDUAL * scale
        || (radial_distance - torus.major_radius).abs() > EPS_TRANSVERSE_RESIDUAL * scale
    {
        return None;
    }
    circle_candidate(
        closest,
        cylinder_axis,
        normalize(cylinder.ref_direction)?,
        cylinder.radius,
        "tangent_cylinder_torus_meridian_circle",
    )
}

#[cfg(test)]
mod tests {
    use super::{carrier_intersection_curve, CarrierEquation, CurveGeometry, SolvedCurveGeometry};
    use crate::decode::analytic::equations::{CylinderEquation, SphereEquation, TorusEquation};
    use crate::plane::PlaneEquation;

    fn cylinder(x: f64, radius: f64) -> CarrierEquation {
        CarrierEquation::Cylinder(CylinderEquation {
            origin: [x, 0., 0.],
            axis: [0., 0., 1.],
            ref_direction: [1., 0., 0.],
            radius,
        })
    }
    fn sphere(x: f64, radius: f64) -> CarrierEquation {
        CarrierEquation::Sphere(SphereEquation {
            center: [x, 0., 0.],
            ref_direction: [1., 0., 0.],
            radius,
        })
    }
    #[test]
    fn audit_regression_small_disjoint_carriers_have_no_tangent() {
        let radius = 1e-10;
        assert!(
            carrier_intersection_curve(cylinder(0., radius), cylinder(5. * radius, radius))
                .is_none()
        );
        assert!(
            carrier_intersection_curve(cylinder(0., radius), cylinder(2. * radius, radius))
                .is_some()
        );
        assert!(
            carrier_intersection_curve(cylinder(0., 2. * radius), sphere(0., radius)).is_none()
        );
        assert!(carrier_intersection_curve(cylinder(0., radius), sphere(0., radius)).is_some());
    }
    #[test]
    fn audit_regression_spherical_sections_keep_their_relative_radius() {
        for radius in [1e-200, 5e-10, 1.0, 1e200] {
            let plane = CarrierEquation::Plane(PlaneEquation {
                origin: [0., 0., 0.],
                normal: [0., 0., 1.],
            });
            let (section, _) = carrier_intersection_curve(plane, sphere(0., radius))
                .expect("nondegenerate plane section");
            let CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) = section else {
                panic!("circle section")
            };
            assert_eq!(circle.radius().get(), radius);
            let (section, _) =
                carrier_intersection_curve(sphere(0., radius), sphere(radius, radius))
                    .expect("nondegenerate sphere section");
            let CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) = section else {
                panic!("circle section")
            };
            assert!(
                (circle.radius().get() / radius - 3.0_f64.sqrt() / 2.).abs() <= 8. * f64::EPSILON
            );
        }
    }

    #[test]
    fn tangent_cylinder_torus_meridian_circle_admits_exact_tangency_and_refuses_mismatches() {
        let torus = CarrierEquation::Torus(TorusEquation {
            center: [0.0, 0.0, 0.0],
            axis: [0.0, 0.0, 1.0],
            ref_direction: [1.0, 0.0, 0.0],
            major_radius: 10.0,
            minor_radius: 5.0,
        });
        let tangent_cyl = CarrierEquation::Cylinder(CylinderEquation {
            origin: [10.0, 4.0, 0.0],
            axis: [0.0, 1.0, 0.0],
            ref_direction: [1.0, 0.0, 0.0],
            radius: 5.0,
        });
        let (curve, tag) =
            carrier_intersection_curve(tangent_cyl, torus).expect("tangent meridian circle");
        assert_eq!(tag, "tangent_cylinder_torus_meridian_circle");
        let CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) = curve else {
            panic!("expected circle");
        };
        assert!((circle.center().get().x - 10.0).abs() <= 1.0e-12);
        assert!(circle.center().get().y.abs() <= 1.0e-12);
        assert!(circle.center().get().z.abs() <= 1.0e-12);
        assert!((circle.radius().get() - 5.0).abs() <= 1.0e-12);

        for bad in [
            CylinderEquation {
                origin: [10.0, 4.0, 0.0],
                axis: [0.0, 1.0, 0.0],
                ref_direction: [1.0, 0.0, 0.0],
                radius: 4.5,
            },
            CylinderEquation {
                origin: [10.0, 4.0, 0.5],
                axis: [0.0, 1.0, 0.0],
                ref_direction: [1.0, 0.0, 0.0],
                radius: 5.0,
            },
            CylinderEquation {
                origin: [9.5, 4.0, 0.0],
                axis: [0.0, 1.0, 0.0],
                ref_direction: [1.0, 0.0, 0.0],
                radius: 5.0,
            },
            CylinderEquation {
                origin: [10.0, 4.0, 0.0],
                axis: [0.0, 0.6, 0.8],
                ref_direction: [1.0, 0.0, 0.0],
                radius: 5.0,
            },
        ] {
            assert!(carrier_intersection_curve(CarrierEquation::Cylinder(bad), torus).is_none());
        }
    }
}
