// SPDX-License-Identifier: Apache-2.0

use std::convert::Infallible;

use super::*;
use crate::geometry::pcurve::PcurveNurbs;
use crate::math::Point2;
use cadmpeg_core::decode::test_support::service_decode_context;

fn real(value: f64) -> FiniteReal {
    FiniteReal::new(value).unwrap()
}

fn search<const N: usize>(axes: [FootAxis; N]) -> FootSearch<N> {
    FootSearch {
        axes,
        steps: 32,
        trials: 13,
        reach: 0.0,
    }
}

/// The curve `at` with its tangent `along`.
fn jet(at: [f64; 3], along: [f64; 3]) -> FootJet<1> {
    let [x, y, z] = at;
    let [dx, dy, dz] = along;
    FootJet {
        point: FinitePoint3::new(Point3::new(x, y, z)).unwrap(),
        partials: Some([FiniteVector3::new(Vector3::new(dx, dy, dz)).unwrap()]),
    }
}

fn on_parabola(t: f64) -> FootJet<1> {
    jet([t, t * t, 0.0], [1.0, 2.0 * t, 0.0])
}

/// The foot of `target` on `curve`, which has a value everywhere.
fn foot_on(
    curve: impl Fn(f64) -> FootJet<1>,
    search: &FootSearch<1>,
    target: Point3,
    seed: f64,
) -> Foot<1> {
    curve_foot(search, target, real(seed), |t| {
        Ok::<_, Infallible>(Some(curve(t.get())))
    })
    .unwrap()
    .unwrap()
}

#[test]
fn a_curve_foot_is_perpendicular_to_the_tangent() {
    let target = Point3::new(2.0, 1.0, 0.5);
    let foot = foot_on(on_parabola, &search([FootAxis::Free]), target, 0.0);
    assert!(foot.settled);
    let t = foot.parameters[0].get();
    // The distance alone would leave an error near the root of its rounding.
    let gap = foot.point.get().vector_from(target);
    let along = gap.dot(Vector3::new(1.0, 2.0 * t, 0.0));
    assert!(along.abs() < 1.0e-12, "{t} {along}");
    assert_eq!(foot.distance, foot.point.get().distance(target));
}

#[test]
fn a_bounded_search_stops_at_the_end_of_its_interval() {
    let domain = ParameterInterval::new([0.0, 0.5]).unwrap();
    let foot = foot_on(
        on_parabola,
        &search([FootAxis::Within(domain)]),
        Point3::new(2.0, 4.0, 0.0),
        0.0,
    );
    assert!(foot.settled);
    assert_eq!(foot.parameters, [real(0.5)]);
}

#[test]
fn a_search_around_a_period_crosses_its_seam() {
    use crate::math::portable::Portable;
    let turn = ParameterInterval::new([0.0, std::f64::consts::TAU]).unwrap();
    let angle = std::f64::consts::TAU - 0.1;
    let foot = foot_on(
        |t| {
            let (sine, cosine) = (t.portable_sin(), t.portable_cos());
            jet([cosine, sine, 0.0], [-sine, cosine, 0.0])
        },
        &search([FootAxis::Around(turn)]),
        Point3::new(angle.portable_cos(), angle.portable_sin(), 0.0),
        0.2,
    );
    assert!((foot.parameters[0].get() - angle).abs() < 1.0e-9);
}

#[test]
fn a_search_that_runs_out_of_steps_is_not_settled() {
    let short = FootSearch {
        steps: 1,
        ..search([FootAxis::Free])
    };
    let target = Point3::new(2.0, 1.0, 0.0);
    let foot = foot_on(on_parabola, &short, target, 0.0);
    assert!(!foot.settled);
    assert!(foot.distance < Point3::new(0.0, 0.0, 0.0).distance(target));
}

#[test]
fn a_surface_without_two_independent_partials_keeps_its_seed_unsettled() {
    let foot = surface_foot(
        &search([FootAxis::Free, FootAxis::Free]),
        Point3::new(1.0, 0.0, 0.0),
        [FiniteReal::ZERO; 2],
        |_| {
            let along = FiniteVector3::new(Vector3::new(1.0, 0.0, 0.0)).unwrap();
            Ok::<_, Infallible>(Some(FootJet {
                point: FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
                partials: Some([along, along]),
            }))
        },
    )
    .unwrap()
    .unwrap();
    assert!(!foot.settled);
    assert_eq!(foot.parameters, [FiniteReal::ZERO; 2]);
}

/// The first Newton step from the start of this pcurve lands beyond the
/// target at the distance of the start.
#[test]
fn a_step_to_an_equal_distance_does_not_end_the_search() {
    let pcurve = PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 2.0, 2.0],
            vec![
                Point2::new(0.0, 0.0),
                Point2::new(1.0, 0.0),
                Point2::new(4.0, 0.0),
            ],
            None,
            false,
        )
        .unwrap(),
    };
    let on_plane = |uv: FinitePoint2| Point3::new(uv.u, uv.v, 0.0);
    let unit = |x, y| FiniteVector3::new(Vector3::new(x, y, 0.0)).unwrap();
    let foot = pcurve_foot(
        &service_decode_context(),
        &pcurve,
        Point3::new(2.0, 0.0, 0.0),
        FiniteReal::ZERO,
        1.0e-9,
        |uv| Ok(FinitePoint3::new(on_plane(uv))),
        |uv| {
            Ok(
                FinitePoint3::new(on_plane(uv)).map(|point| SurfacePartials {
                    point,
                    du: unit(1.0, 0.0),
                    dv: unit(0.0, 1.0),
                }),
            )
        },
    )
    .unwrap()
    .unwrap();
    assert!(foot.settled);
    assert!((foot.parameters[0].get() - 4.0 / 3.0).abs() < 1.0e-9);
}

/// The surface is skew, so the foot on its edge is not the end of the way to
/// the foot on the plane beyond the edge.
#[test]
fn a_search_past_an_edge_finds_the_foot_on_that_edge() {
    let unit = ParameterInterval::new([0.0, 1.0]).unwrap();
    let along = |x, y| FiniteVector3::new(Vector3::new(x, y, 0.0)).unwrap();
    for flipped in [false, true] {
        let ordered = |pair: [f64; 2]| if flipped { [pair[1], pair[0]] } else { pair };
        let foot = surface_foot(
            &search([FootAxis::Within(unit), FootAxis::Within(unit)]),
            Point3::new(1.9, 0.3, 0.0),
            [real(0.5); 2],
            |parameters| {
                let [u, v] = ordered(parameters.map(FiniteReal::get));
                let (du, dv) = (along(1.0, 0.0), along(0.8, 0.6));
                Ok::<_, Infallible>(Some(FootJet {
                    point: FinitePoint3::new(Point3::new(u + 0.8 * v, 0.6 * v, 0.0)).unwrap(),
                    partials: Some(if flipped { [dv, du] } else { [du, dv] }),
                }))
            },
        )
        .unwrap()
        .unwrap();
        assert!(foot.settled);
        let [u, v] = ordered(foot.parameters.map(FiniteReal::get));
        assert_eq!(u, 1.0);
        assert!((v - 0.9).abs() < 1.0e-12, "{v}");
    }
}
