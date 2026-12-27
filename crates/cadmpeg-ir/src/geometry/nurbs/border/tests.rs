// SPDX-License-Identifier: Apache-2.0
use crate::eval::admission::EvaluationAdmission::Standard;
use crate::eval::decode::{nurbs_curve_point_at, nurbs_surface_point};
use crate::geometry::nurbs::{
    NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes, SurfaceParameterAxis,
};
use crate::math::Point3;

/// A patch of degree 2 by 1 with the given `u` knots.
fn patch(u_knots: Vec<f64>, u_periodic: bool, rational: bool) -> NurbsSurface {
    let rows = [[0.0, 1.0], [2.0, 5.0], [3.0, -1.0], [7.0, 2.0]];
    NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(2, u_knots, u_periodic),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 4.0, 4.0], false),
        NurbsSurfaceLanes::new(
            rows.iter()
                .zip([0.0, 1.0, 2.0, 3.0])
                .map(|([low, high], x)| vec![Point3::new(x, 0.0, *low), Point3::new(x, 6.0, *high)])
                .collect(),
            rational.then(|| {
                vec![
                    vec![1.0, 2.0],
                    vec![3.0, 0.5],
                    vec![1.0, 1.5],
                    vec![2.0, 1.0],
                ]
            }),
        ),
        false,
    )
    .expect("a patch")
}

#[test]
fn a_border_lies_on_the_edge_of_the_parameter_domain() {
    for rational in [false, true] {
        let surface = patch(vec![0.0, 0.0, 0.0, 1.0, 3.0, 3.0, 3.0], false, rational);
        for (fixed, ends, free) in [
            (SurfaceParameterAxis::U, [0.0, 3.0], [0.0, 1.3, 4.0]),
            (SurfaceParameterAxis::V, [0.0, 4.0], [0.0, 1.3, 3.0]),
        ] {
            for (upper, end) in [false, true].into_iter().zip(ends) {
                let border = surface
                    .clamped_border(fixed, upper)
                    .expect("a clamped border");
                for parameter in free {
                    let (u, v) = match fixed {
                        SurfaceParameterAxis::U => (end, parameter),
                        SurfaceParameterAxis::V => (parameter, end),
                    };
                    let on_curve = nurbs_curve_point_at(Standard, &border, parameter)
                        .expect("a border point")
                        .get();
                    let on_surface = nurbs_surface_point(Standard, &surface, u, v)
                        .expect("a surface point")
                        .get();
                    assert!(on_curve.distance(on_surface) < 1.0e-12);
                }
            }
        }
    }
}

#[test]
fn only_a_clamped_end_of_an_open_axis_has_a_border_row() {
    let half = patch(vec![0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 4.0], false, false);
    assert!(half
        .clamped_border(SurfaceParameterAxis::U, false)
        .is_some());
    assert!(half.clamped_border(SurfaceParameterAxis::U, true).is_none());
    assert!(half.clamped_border(SurfaceParameterAxis::V, true).is_some());

    let closed = patch(vec![0.0, 0.0, 0.0, 1.0, 3.0, 3.0, 3.0], true, false);
    assert!(closed
        .clamped_border(SurfaceParameterAxis::U, false)
        .is_none());
    let along = closed
        .clamped_border(SurfaceParameterAxis::V, false)
        .expect("a border along the closed parameter");
    assert!(along.periodic());
}
