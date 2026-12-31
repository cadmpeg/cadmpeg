// SPDX-License-Identifier: Apache-2.0
//! Exact first and second partials of analytic surfaces.

use super::{offset, vector_sum, PartialOrder, SurfaceSecondPartials};
use crate::geometry::SolvedSurfaceGeometry;
use crate::math::portable::Portable;
use crate::math::Vector3;

/// Coefficient rows on `(e1, e2, axis)` for an analytic surface and its
/// first and second partial derivatives.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AnalyticRows {
    /// Offset from the frame origin or center.
    pub point: [f64; 3],
    /// First partial with respect to `u`.
    pub du: [f64; 3],
    /// First partial with respect to `v`.
    pub dv: [f64; 3],
    /// Second partial with respect to `u, u`.
    pub duu: [f64; 3],
    /// Second partial with respect to `u, v`.
    pub duv: [f64; 3],
    /// Second partial with respect to `v, v`.
    pub dvv: [f64; 3],
}

/// Coefficient row on `(e1, e2, axis)` for a cylinder point.
#[inline]
#[must_use]
pub fn cylinder_point(radius: f64, (u_sine, u_cosine): (f64, f64), axial: f64) -> [f64; 3] {
    [radius * u_cosine, radius * u_sine, axial]
}

/// Coefficient rows on `(e1, e2, axis)` for a cylinder.
#[inline]
#[must_use]
pub fn cylinder(
    radius: f64,
    u_trig: (f64, f64),
    v_scale: f64,
    axial: f64,
    second_order: bool,
) -> AnalyticRows {
    let (u_sine, u_cosine) = u_trig;
    AnalyticRows {
        point: cylinder_point(radius, u_trig, axial),
        du: [-radius * u_sine, radius * u_cosine, 0.0],
        dv: [0.0, 0.0, v_scale],
        duu: if second_order {
            [-radius * u_cosine, -radius * u_sine, 0.0]
        } else {
            [0.0; 3]
        },
        duv: [0.0; 3],
        dvv: [0.0; 3],
    }
}

/// Coefficient rows on `(e1, e2, axis)` for a cone.
#[inline]
#[must_use]
pub fn cone(
    local_radius: f64,
    radial_slope: f64,
    ratio: f64,
    (u_sine, u_cosine): (f64, f64),
    v_scale: f64,
    axial: f64,
    second_order: bool,
) -> AnalyticRows {
    AnalyticRows {
        point: [
            local_radius * u_cosine,
            local_radius * ratio * u_sine,
            axial,
        ],
        du: [-local_radius * u_sine, local_radius * ratio * u_cosine, 0.0],
        dv: [
            radial_slope * u_cosine,
            radial_slope * ratio * u_sine,
            v_scale,
        ],
        duu: if second_order {
            [
                -local_radius * u_cosine,
                -local_radius * ratio * u_sine,
                0.0,
            ]
        } else {
            [0.0; 3]
        },
        duv: if second_order {
            [-radial_slope * u_sine, radial_slope * ratio * u_cosine, 0.0]
        } else {
            [0.0; 3]
        },
        dvv: [0.0; 3],
    }
}

/// Coefficient row on `(e1, e2, axis)` for a sphere point.
#[inline]
#[must_use]
pub fn sphere_point(
    radius: f64,
    (u_sine, u_cosine): (f64, f64),
    (v_sine, v_cosine): (f64, f64),
) -> [f64; 3] {
    [
        radius * v_cosine * u_cosine,
        radius * v_cosine * u_sine,
        radius * v_sine,
    ]
}

/// Coefficient rows on `(e1, e2, axis)` for a sphere.
#[inline]
#[must_use]
pub fn sphere(
    radius: f64,
    u_trig: (f64, f64),
    v_trig: (f64, f64),
    second_order: bool,
) -> AnalyticRows {
    let (u_sine, u_cosine) = u_trig;
    let (v_sine, v_cosine) = v_trig;
    AnalyticRows {
        point: sphere_point(radius, u_trig, v_trig),
        du: [
            -radius * v_cosine * u_sine,
            radius * v_cosine * u_cosine,
            0.0,
        ],
        dv: [
            -radius * v_sine * u_cosine,
            -radius * v_sine * u_sine,
            radius * v_cosine,
        ],
        duu: if second_order {
            [
                -radius * v_cosine * u_cosine,
                -radius * v_cosine * u_sine,
                0.0,
            ]
        } else {
            [0.0; 3]
        },
        duv: if second_order {
            [radius * v_sine * u_sine, -radius * v_sine * u_cosine, 0.0]
        } else {
            [0.0; 3]
        },
        dvv: if second_order {
            [
                -radius * v_cosine * u_cosine,
                -radius * v_cosine * u_sine,
                -radius * v_sine,
            ]
        } else {
            [0.0; 3]
        },
    }
}

/// Coefficient row on `(e1, e2, axis)` for a torus point.
#[inline]
#[must_use]
pub fn torus_point(
    major: f64,
    minor: f64,
    (u_sine, u_cosine): (f64, f64),
    (v_sine, v_cosine): (f64, f64),
) -> [f64; 3] {
    let ring = major + minor * v_cosine;
    [ring * u_cosine, ring * u_sine, minor * v_sine]
}

/// Coefficient rows on `(e1, e2, axis)` for a torus.
#[inline]
#[must_use]
pub fn torus(
    major: f64,
    minor: f64,
    direction: f64,
    u_trig: (f64, f64),
    v_trig: (f64, f64),
    second_order: bool,
) -> AnalyticRows {
    let (u_sine, u_cosine) = u_trig;
    let (v_sine, v_cosine) = v_trig;
    let ring = major + minor * v_cosine;
    AnalyticRows {
        point: [ring * u_cosine, ring * u_sine, minor * v_sine],
        du: [-ring * u_sine, ring * u_cosine, 0.0],
        dv: [
            -direction * minor * v_sine * u_cosine,
            -direction * minor * v_sine * u_sine,
            direction * minor * v_cosine,
        ],
        duu: if second_order {
            [-ring * u_cosine, -ring * u_sine, 0.0]
        } else {
            [0.0; 3]
        },
        duv: if second_order {
            [
                direction * minor * v_sine * u_sine,
                -direction * minor * v_sine * u_cosine,
                0.0,
            ]
        } else {
            [0.0; 3]
        },
        dvv: if second_order {
            [
                -minor * v_cosine * u_cosine,
                -minor * v_cosine * u_sine,
                -minor * v_sine,
            ]
        } else {
            [0.0; 3]
        },
    }
}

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
    let second_order = matches!(order, PartialOrder::Second);
    let combine = |basis: [Vector3; 3], row: [f64; 3]| {
        vector_sum(&[(row[0], basis[0]), (row[1], basis[1]), (row[2], basis[2])])
    };
    let build = |origin, basis: [Vector3; 3], rows: AnalyticRows| SurfaceSecondPartials {
        point: offset(
            origin,
            &[
                (rows.point[0], basis[0]),
                (rows.point[1], basis[1]),
                (rows.point[2], basis[2]),
            ],
        ),
        du: first(order, || combine(basis, rows.du)),
        dv: first(order, || combine(basis, rows.dv)),
        duu: second(order, || combine(basis, rows.duu)),
        duv: second(order, || combine(basis, rows.duv)),
        dvv: second(order, || combine(basis, rows.dvv)),
    };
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
            let axis = *cylinder_surface.frame().axis().as_raw();
            let ref_direction = *cylinder_surface.frame().reference().as_raw();
            let radius = cylinder_surface.radius().get();
            let transverse = axis.cross(ref_direction);
            let rows = cylinder(
                radius,
                (u.portable_sin(), u.portable_cos()),
                1.0,
                v,
                second_order,
            );
            Some(build(origin, [ref_direction, transverse, axis], rows))
        }
        SolvedSurfaceGeometry::Cone(cone_surface) => {
            let origin = cone_surface.origin().get();
            let axis = *cone_surface.frame().axis().as_raw();
            let ref_direction = *cone_surface.frame().reference().as_raw();
            let radius = cone_surface.radius().get();
            let ratio = cone_surface.ratio().get();
            let half_angle = cone_surface.half_angle().get();
            let transverse = axis.cross(ref_direction);
            let radial_slope = half_angle.portable_tan();
            let local_radius = radius + v * radial_slope;
            let rows = cone(
                local_radius,
                radial_slope,
                ratio,
                (u.portable_sin(), u.portable_cos()),
                1.0,
                v,
                second_order,
            );
            Some(build(origin, [ref_direction, transverse, axis], rows))
        }
        SolvedSurfaceGeometry::Sphere(sphere_surface) => {
            let center = sphere_surface.center().get();
            let axis = *sphere_surface.frame().axis().as_raw();
            let ref_direction = *sphere_surface.frame().reference().as_raw();
            let radius = sphere_surface.radius().get();
            let transverse = axis.cross(ref_direction);
            let rows = sphere(
                radius,
                (u.portable_sin(), u.portable_cos()),
                (v.portable_sin(), v.portable_cos()),
                second_order,
            );
            Some(build(center, [ref_direction, transverse, axis], rows))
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
            let axis = *torus_surface.frame().axis().as_raw();
            let ref_direction = *torus_surface.frame().reference().as_raw();
            let major_radius = torus_surface.major_radius().get();
            let minor_radius = torus_surface.minor_radius().get();
            let transverse = axis.cross(ref_direction);
            let rows = torus(
                major_radius,
                minor_radius,
                direction,
                (u.portable_sin(), u.portable_cos()),
                (v.portable_sin(), v.portable_cos()),
                second_order,
            );
            Some(build(center, [ref_direction, transverse, axis], rows))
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
