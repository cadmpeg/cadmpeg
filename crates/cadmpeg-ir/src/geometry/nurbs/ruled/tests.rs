// SPDX-License-Identifier: Apache-2.0
use super::RuledError;
use crate::eval::admission::EvaluationAdmission::Standard;
use crate::eval::decode::{nurbs_curve_point_at, nurbs_surface_point};
use crate::geometry::nurbs::{NurbsCurve, NurbsSurface};
use crate::math::Point3;
use cadmpeg_core::decode::index_from_u32;
use std::f64::consts::FRAC_1_SQRT_2;

const AGREEMENT: f64 = 1.0e-12;

fn assert_ruled_between<const N: usize>(
    surface: &NurbsSurface,
    rails: [&NurbsCurve; 2],
    second_rate: f64,
    samples: [(f64, f64); N],
) {
    for (u, v) in samples {
        let at = |rail, parameter| {
            nurbs_curve_point_at(Standard, rail, parameter)
                .expect("a rail point")
                .get()
        };
        let (start, end) = (at(rails[0], u), at(rails[1], second_rate * u));
        let expected = start.translated(end.vector_from(start), v);
        let actual = nurbs_surface_point(Standard, surface, u, v)
            .expect("a surface point")
            .get();
        assert!(actual.distance(expected) <= AGREEMENT, "({u}, {v})");
    }
}

const SAMPLES: [(f64, f64); 4] = [(0.0, 0.3), (0.2, 0.75), (0.6, 0.5), (1.0, 1.0)];

fn parabola(y: f64, weights: Option<Vec<f64>>, periodic: bool) -> NurbsCurve {
    let points = [[0.0, 0.0], [1.0, 2.0], [3.0, 1.0]];
    let points = points.map(|[x, z]| Point3::new(x, y, z)).to_vec();
    let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    NurbsCurve::from_lanes(2, knots, points, weights, periodic).expect("a rail")
}

#[test]
fn a_ruled_surface_is_linear_over_the_stated_range() {
    let rails = [parabola(0.0, None, true), parabola(5.0, None, false)];
    let surface = NurbsSurface::ruled(&rails[0], &rails[1], [2.0, 4.0]).expect("a surface");
    assert_eq!((surface.u_degree(), surface.u_count()), (2, 3));
    assert!(!surface.u_periodic());
    let start = nurbs_curve_point_at(Standard, &rails[0], 0.4)
        .expect("a point")
        .get();
    let end = nurbs_curve_point_at(Standard, &rails[1], 0.4)
        .expect("a point")
        .get();
    let found = nurbs_surface_point(Standard, &surface, 0.4, 2.5)
        .expect("a point")
        .get();
    assert!(found.distance(start.translated(end.vector_from(start), 0.25)) <= AGREEMENT);
    assert!(matches!(
        NurbsSurface::ruled(&rails[0], &rails[1], [4.0, 4.0]),
        Err(RuledError::Nurbs(_))
    ));
}

#[test]
fn rails_whose_weights_differ_by_a_factor_keep_their_basis() {
    let first = parabola(0.0, Some(vec![1.0, FRAC_1_SQRT_2, 1.0]), false);
    let second = parabola(5.0, Some(vec![2.0, 2.0 * FRAC_1_SQRT_2, 2.0]), false);
    let surface = NurbsSurface::ruled(&first, &second, [0.0, 1.0]).expect("a surface");
    assert_eq!((surface.u_degree(), surface.u_count()), (2, 3));
    assert_ruled_between(&surface, [&first, &second], 1.0, SAMPLES);
}

#[test]
fn rails_with_other_weights_or_degrees_have_an_exact_ruled_surface() {
    let first = parabola(0.0, None, false);
    let weighted = parabola(5.0, Some(vec![1.0, 2.0, 1.0]), false);
    let surface = NurbsSurface::ruled(&first, &weighted, [0.0, 1.0]).expect("a surface");
    assert_eq!((surface.u_degree(), surface.u_count()), (4, 5));
    assert_ruled_between(&surface, [&first, &weighted], 1.0, SAMPLES);

    let line = NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point3::new(1.0, 0.0, 3.0), Point3::new(0.0, 1.0, 3.0)],
        None,
        false,
    )
    .expect("a line");
    let points = [[1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    let arc = NurbsCurve::from_lanes(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        points.map(|[x, y]| Point3::new(x, y, 0.0)).to_vec(),
        Some(vec![1.0, FRAC_1_SQRT_2, 1.0]),
        false,
    )
    .expect("a quarter circle");
    let surface = NurbsSurface::ruled(&line, &arc, [0.0, 1.0]).expect("a surface");
    assert_ruled_between(&surface, [&line, &arc], 1.0, SAMPLES);
}

#[test]
fn a_weight_of_no_sign_refuses_rails_on_two_bases() {
    let first = parabola(0.0, None, false);
    let second = parabola(5.0, Some(vec![1.0, -2.0, 1.0]), false);
    assert_eq!(
        NurbsSurface::ruled(&first, &second, [0.0, 1.0]),
        Err(RuledError::NotFinite)
    );
}

fn ruled_rail(degree: u32, boundaries: &[f64], y: f64) -> NurbsCurve {
    let degree_index = cadmpeg_core::decode::index_from_u32(degree);
    let last = *boundaries.last().unwrap();
    let mut knots = vec![0.0; degree_index + 1];
    knots.extend(&boundaries[..boundaries.len() - 1]);
    knots.extend(vec![last; degree_index + 1]);
    let count = knots.len() - degree_index - 1;
    let points = (0..count)
        .map(|index| {
            let x = f64::from(u32::try_from(index).unwrap());
            Point3::new(x, y, f64::from(u32::try_from(index % 3).unwrap()))
        })
        .collect();
    NurbsCurve::from_lanes(degree, knots, points, None, false).unwrap()
}

#[test]
fn ruled_carrier_of_long_interleaved_rails_partitions_by_search() {
    let spans = 1_u32 << 14;
    let first_boundaries: Vec<f64> = (1..=spans).map(f64::from).collect();
    let mut second_boundaries: Vec<f64> = (1..spans).map(|knot| f64::from(knot) - 0.5).collect();
    second_boundaries.push(f64::from(spans));
    let first = ruled_rail(1, &first_boundaries, 0.0);
    let second = ruled_rail(2, &second_boundaries, 1.0);

    let surface =
        NurbsSurface::ruled(&first, &second, [0.0, 1.0]).expect("partition-aligned ruled carrier");
    let aligned = 2 * index_from_u32(spans) - 1;
    assert_eq!((surface.u_degree(), surface.v_degree()), (3, 1));
    assert_eq!(surface.u_count(), 3 * aligned + 1);
}

#[test]
fn homogeneous_ruled_carrier_splits_mismatched_knot_partitions() {
    let first = NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 0.5, 1.0, 1.0],
        vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(0.5, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
        ],
        None,
        false,
    )
    .expect("valid first rail");
    let second = NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point3::new(0.0, 1.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
        Some(vec![1.0, 0.5]),
        false,
    )
    .expect("valid second rail");
    let surface = NurbsSurface::ruled(&first, &second, [0.0, 1.0])
        .expect("partition-aligned rational ruled carrier");
    assert_eq!((surface.u_degree(), surface.v_degree()), (2, 1));
    assert_eq!((surface.u_count(), surface.v_count()), (5, 2));
    assert_eq!(
        surface.u_knots().as_slice(),
        [0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0]
    );
    assert_ruled_between(&surface, [&first, &second], 1.0, [(0.25, 0.4), (0.75, 0.6)]);
}

#[test]
fn homogeneous_ruled_carrier_aligns_relative_parameter_partitions() {
    let first = NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
        None,
        false,
    )
    .expect("valid first rail");
    let second = NurbsCurve::from_lanes(
        2,
        vec![0.0, 0.0, 0.0, 2.0, 2.0, 2.0],
        vec![
            Point3::new(0.0, 1.0, 0.0),
            Point3::new(1.0, 2.0, 0.0),
            Point3::new(2.0, 1.0, 0.0),
        ],
        Some(vec![1.0, 0.5, 1.0]),
        false,
    )
    .expect("valid second rail");
    let surface = NurbsSurface::ruled(&first, &second, [0.0, 1.0])
        .expect("relative-parameter rational ruled carrier");
    assert_eq!((surface.u_degree(), surface.v_degree()), (3, 1));
    assert_eq!((surface.u_count(), surface.v_count()), (4, 2));
    assert_ruled_between(
        &surface,
        [&first, &second],
        2.0,
        [(0.2, 0.25), (0.6, 0.75), (0.9, 0.5)],
    );
}

#[test]
fn numerical_followup_ruled_rails_align_across_overflowing_knot_domains() {
    let line = |domain: [f64; 2], y| {
        NurbsCurve::from_lanes(
            1,
            vec![domain[0], domain[0], domain[1], domain[1]],
            vec![Point3::new(0., y, 0.), Point3::new(1., y, 0.)],
            None,
            false,
        )
        .unwrap()
    };
    let first = line([-1e308, 1e308], 0.);
    let second = NurbsCurve::from_lanes(
        1,
        vec![0., 0., 0.5, 1., 1.],
        vec![
            Point3::new(0., 1., 0.),
            Point3::new(0.5, 1., 0.),
            Point3::new(1., 1., 0.),
        ],
        None,
        false,
    )
    .unwrap();
    let pairs = super::aligned_spans(&first, &second).unwrap();
    assert_eq!(pairs.len(), 2);
    for (index, [a, b]) in pairs.into_iter().enumerate() {
        assert_eq!(a.controls.len(), 2);
        assert_eq!(b.controls.len(), 2);
        for (pole, expected) in a.controls.iter().zip([
            0.5 * cadmpeg_core::convert::f64_from_index(index).expect("test index is exact"),
            0.5 * cadmpeg_core::convert::f64_from_index(index + 1)
                .expect("test next index is exact"),
        ]) {
            assert!((pole[0] / pole[3] - expected).abs() < 16. * f64::EPSILON);
        }
    }
}
