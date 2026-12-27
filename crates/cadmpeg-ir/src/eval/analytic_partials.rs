// SPDX-License-Identifier: Apache-2.0
//! Exact first and second partials of analytic surfaces.

use super::{offset, vector_sum, PartialOrder, SurfaceSecondPartials};
use crate::geometry::SolvedSurfaceGeometry;
use crate::math::portable::Portable;
use crate::math::Vector3;

pub(super) fn analytic_surface_second_partials(
    geometry: &SolvedSurfaceGeometry,
    u: f64,
    v: f64,
) -> Option<SurfaceSecondPartials> {
    analytic_surface_partials(geometry, u, v, PartialOrder::Second)
}

pub(super) fn analytic_surface_partials(
    geometry: &SolvedSurfaceGeometry,
    u: f64,
    v: f64,
    order: PartialOrder,
) -> Option<SurfaceSecondPartials> {
    let zero = Vector3::new(0.0, 0.0, 0.0);
    match geometry {
        SolvedSurfaceGeometry::Plane(plane_surface) => {
            let origin = plane_surface.origin().get();
            let normal = plane_surface.frame().axis().as_raw();
            let u_axis = plane_surface.frame().reference().as_raw();
            let v_axis = normal.cross(*u_axis);
            Some(SurfaceSecondPartials {
                point: offset(origin, &[(u, *u_axis), (v, v_axis)]),
                du: first(order, || *u_axis),
                dv: first(order, || v_axis),
                duu: zero,
                duv: zero,
                dvv: zero,
            })
        }
        SolvedSurfaceGeometry::Cylinder(cylinder_surface) => {
            let origin = cylinder_surface.origin().get();
            let axis = cylinder_surface.frame().axis().as_raw();
            let ref_direction = cylinder_surface.frame().reference().as_raw();
            let radius = cylinder_surface.radius().get();
            let transverse = axis.cross(*ref_direction);
            let cosine = u.portable_cos();
            let sine = u.portable_sin();
            Some(SurfaceSecondPartials {
                point: offset(
                    origin,
                    &[
                        (radius * cosine, *ref_direction),
                        (radius * sine, transverse),
                        (v, *axis),
                    ],
                ),
                du: first(order, || {
                    vector_sum(&[
                        (-radius * sine, *ref_direction),
                        (radius * cosine, transverse),
                    ])
                }),
                dv: first(order, || *axis),
                duu: second(order, || {
                    vector_sum(&[
                        (-radius * cosine, *ref_direction),
                        (-radius * sine, transverse),
                    ])
                }),
                duv: zero,
                dvv: zero,
            })
        }
        SolvedSurfaceGeometry::Cone(cone_surface) => {
            let origin = cone_surface.origin().get();
            let axis = cone_surface.frame().axis().as_raw();
            let ref_direction = cone_surface.frame().reference().as_raw();
            let radius = cone_surface.radius().get();
            let ratio = cone_surface.ratio().get();
            let half_angle = cone_surface.half_angle().get();
            let transverse = axis.cross(*ref_direction);
            let cosine = u.portable_cos();
            let sine = u.portable_sin();
            let radial_slope = half_angle.portable_tan();
            let local_radius = radius + v * radial_slope;
            Some(SurfaceSecondPartials {
                point: offset(
                    origin,
                    &[
                        (local_radius * cosine, *ref_direction),
                        (local_radius * ratio * sine, transverse),
                        (v, *axis),
                    ],
                ),
                du: first(order, || {
                    vector_sum(&[
                        (-local_radius * sine, *ref_direction),
                        (local_radius * ratio * cosine, transverse),
                    ])
                }),
                dv: first(order, || {
                    vector_sum(&[
                        (radial_slope * cosine, *ref_direction),
                        (radial_slope * ratio * sine, transverse),
                        (1.0, *axis),
                    ])
                }),
                duu: second(order, || {
                    vector_sum(&[
                        (-local_radius * cosine, *ref_direction),
                        (-local_radius * ratio * sine, transverse),
                    ])
                }),
                duv: second(order, || {
                    vector_sum(&[
                        (-radial_slope * sine, *ref_direction),
                        (radial_slope * ratio * cosine, transverse),
                    ])
                }),
                dvv: zero,
            })
        }
        SolvedSurfaceGeometry::Sphere(sphere_surface) => {
            let center = sphere_surface.center().get();
            let axis = sphere_surface.frame().axis().as_raw();
            let ref_direction = sphere_surface.frame().reference().as_raw();
            let radius = sphere_surface.radius().get();
            let transverse = axis.cross(*ref_direction);
            let u_cosine = u.portable_cos();
            let u_sine = u.portable_sin();
            let v_cosine = v.portable_cos();
            let v_sine = v.portable_sin();
            Some(SurfaceSecondPartials {
                point: offset(
                    center,
                    &[
                        (radius * v_cosine * u_cosine, *ref_direction),
                        (radius * v_cosine * u_sine, transverse),
                        (radius * v_sine, *axis),
                    ],
                ),
                du: first(order, || {
                    vector_sum(&[
                        (-radius * v_cosine * u_sine, *ref_direction),
                        (radius * v_cosine * u_cosine, transverse),
                    ])
                }),
                dv: first(order, || {
                    vector_sum(&[
                        (-radius * v_sine * u_cosine, *ref_direction),
                        (-radius * v_sine * u_sine, transverse),
                        (radius * v_cosine, *axis),
                    ])
                }),
                duu: second(order, || {
                    vector_sum(&[
                        (-radius * v_cosine * u_cosine, *ref_direction),
                        (-radius * v_cosine * u_sine, transverse),
                    ])
                }),
                duv: second(order, || {
                    vector_sum(&[
                        (radius * v_sine * u_sine, *ref_direction),
                        (-radius * v_sine * u_cosine, transverse),
                    ])
                }),
                dvv: second(order, || {
                    vector_sum(&[
                        (-radius * v_cosine * u_cosine, *ref_direction),
                        (-radius * v_cosine * u_sine, transverse),
                        (-radius * v_sine, *axis),
                    ])
                }),
            })
        }
        SolvedSurfaceGeometry::Torus(torus_surface) => {
            let reversed = torus_surface.parameter_frame_reversed();
            let (u, v) = if reversed {
                (u + std::f64::consts::PI, std::f64::consts::PI - v)
            } else {
                (u, v)
            };
            let direction = if reversed { -1.0 } else { 1.0 };
            let center = torus_surface.center().get();
            let axis = torus_surface.frame().axis().as_raw();
            let ref_direction = torus_surface.frame().reference().as_raw();
            let major_radius = torus_surface.major_radius().get();
            let minor_radius = torus_surface.minor_radius().get();
            let transverse = axis.cross(*ref_direction);
            let u_cosine = u.portable_cos();
            let u_sine = u.portable_sin();
            let v_cosine = v.portable_cos();
            let v_sine = v.portable_sin();
            let ring = major_radius + minor_radius * v_cosine;
            Some(SurfaceSecondPartials {
                point: offset(
                    center,
                    &[
                        (ring * u_cosine, *ref_direction),
                        (ring * u_sine, transverse),
                        (minor_radius * v_sine, *axis),
                    ],
                ),
                du: first(order, || {
                    vector_sum(&[
                        (-ring * u_sine, *ref_direction),
                        (ring * u_cosine, transverse),
                    ])
                }),
                dv: first(order, || {
                    vector_sum(&[
                        (
                            -direction * minor_radius * v_sine * u_cosine,
                            *ref_direction,
                        ),
                        (-direction * minor_radius * v_sine * u_sine, transverse),
                        (direction * minor_radius * v_cosine, *axis),
                    ])
                }),
                duu: second(order, || {
                    vector_sum(&[
                        (-ring * u_cosine, *ref_direction),
                        (-ring * u_sine, transverse),
                    ])
                }),
                duv: second(order, || {
                    vector_sum(&[
                        (direction * minor_radius * v_sine * u_sine, *ref_direction),
                        (-direction * minor_radius * v_sine * u_cosine, transverse),
                    ])
                }),
                dvv: second(order, || {
                    vector_sum(&[
                        (-minor_radius * v_cosine * u_cosine, *ref_direction),
                        (-minor_radius * v_cosine * u_sine, transverse),
                        (-minor_radius * v_sine, *axis),
                    ])
                }),
            })
        }
        SolvedSurfaceGeometry::Nurbs(_)
        | SolvedSurfaceGeometry::Transformed(_)
        | SolvedSurfaceGeometry::Polygonal(_)
        | SolvedSurfaceGeometry::Unknown { .. } => None,
    }
}

fn first(order: PartialOrder, partial: impl FnOnce() -> Vector3) -> Vector3 {
    match order {
        PartialOrder::Point => Vector3::new(0.0, 0.0, 0.0),
        PartialOrder::First | PartialOrder::Second => partial(),
    }
}

fn second(order: PartialOrder, partial: impl FnOnce() -> Vector3) -> Vector3 {
    match order {
        PartialOrder::Point | PartialOrder::First => Vector3::new(0.0, 0.0, 0.0),
        PartialOrder::Second => partial(),
    }
}

/// Exact third partials `[duuu, duuv, duvv, dvvv]` of an analytic surface.
pub(super) fn analytic_surface_third_partials(
    geometry: &SolvedSurfaceGeometry,
    u: f64,
    v: f64,
) -> Option<[Vector3; 4]> {
    let zero = Vector3::new(0.0, 0.0, 0.0);
    match geometry {
        SolvedSurfaceGeometry::Plane(_) => Some([zero; 4]),
        SolvedSurfaceGeometry::Cylinder(_) => {
            let du = analytic_surface_partials(geometry, u, v, PartialOrder::First)?.du;
            Some([du.scale(-1.0), zero, zero, zero])
        }
        SolvedSurfaceGeometry::Cone(cone_surface) => {
            let axis = cone_surface.frame().axis().as_raw();
            let ref_direction = cone_surface.frame().reference().as_raw();
            let ratio = cone_surface.ratio().get();
            let radial_slope = cone_surface.half_angle().get().portable_tan();
            let transverse = axis.cross(*ref_direction);
            let cosine = u.portable_cos();
            let sine = u.portable_sin();
            let du = analytic_surface_partials(geometry, u, v, PartialOrder::First)?.du;
            Some([
                du.scale(-1.0),
                vector_sum(&[
                    (-radial_slope * cosine, *ref_direction),
                    (-radial_slope * ratio * sine, transverse),
                ]),
                zero,
                zero,
            ])
        }
        SolvedSurfaceGeometry::Sphere(sphere_surface) => {
            let axis = sphere_surface.frame().axis().as_raw();
            let ref_direction = sphere_surface.frame().reference().as_raw();
            let radius = sphere_surface.radius().get();
            let transverse = axis.cross(*ref_direction);
            let u_cosine = u.portable_cos();
            let u_sine = u.portable_sin();
            let v_sine = v.portable_sin();
            let first = analytic_surface_partials(geometry, u, v, PartialOrder::First)?;
            let duuu = first.du.scale(-1.0);
            Some([
                duuu,
                vector_sum(&[
                    (radius * v_sine * u_cosine, *ref_direction),
                    (radius * v_sine * u_sine, transverse),
                ]),
                duuu,
                first.dv.scale(-1.0),
            ])
        }
        SolvedSurfaceGeometry::Torus(torus_surface) => {
            let first = analytic_surface_partials(geometry, u, v, PartialOrder::First)?;
            let reversed = torus_surface.parameter_frame_reversed();
            let (u, v) = if reversed {
                (u + std::f64::consts::PI, std::f64::consts::PI - v)
            } else {
                (u, v)
            };
            let direction = if reversed { -1.0 } else { 1.0 };
            let axis = torus_surface.frame().axis().as_raw();
            let ref_direction = torus_surface.frame().reference().as_raw();
            let minor_radius = torus_surface.minor_radius().get();
            let transverse = axis.cross(*ref_direction);
            let u_cosine = u.portable_cos();
            let u_sine = u.portable_sin();
            let v_cosine = v.portable_cos();
            let v_sine = v.portable_sin();
            Some([
                first.du.scale(-1.0),
                vector_sum(&[
                    (direction * minor_radius * v_sine * u_cosine, *ref_direction),
                    (direction * minor_radius * v_sine * u_sine, transverse),
                ]),
                vector_sum(&[
                    (minor_radius * v_cosine * u_sine, *ref_direction),
                    (-minor_radius * v_cosine * u_cosine, transverse),
                ]),
                first.dv.scale(-1.0),
            ])
        }
        SolvedSurfaceGeometry::Nurbs(_)
        | SolvedSurfaceGeometry::Transformed(_)
        | SolvedSurfaceGeometry::Polygonal(_)
        | SolvedSurfaceGeometry::Unknown { .. } => None,
    }
}
