// SPDX-License-Identifier: Apache-2.0

use super::{extended_curve, extended_surface, RangeOutsideDomain};
use crate::loss::IgesLossCode;
use crate::test_support::test_curves_and_surfaces::polynomial_nurbs_curve_file;
use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};
use crate::test_support::{assert_single_loss, assert_valid_model, decode, nurbs_curve_at};
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::unknown::part::Cause;

const EPS: f64 = 1.0e-9;

fn point(x: f64, y: f64, z: f64) -> Point3 {
    Point3::new(x, y, z)
}

fn curve(degree: u32, knots: &[f64], points: Vec<Point3>, weights: Option<Vec<f64>>) -> NurbsCurve {
    NurbsCurve::from_lanes(degree, knots.to_vec(), points, weights, false).expect("a spline")
}

fn extended(curve: &NurbsCurve, range: [f64; 2]) -> NurbsCurve {
    extended_curve(curve, range)
        .ok()
        .flatten()
        .expect("an extended spline")
}

fn at(curve: &NurbsCurve, parameter: f64) -> Point3 {
    nurbs_curve_at(curve, parameter).expect("a point")
}

fn surface_at(surface: &NurbsSurface, u: f64, v: f64) -> Point3 {
    cadmpeg_ir::eval::decode::nurbs_surface_point(EvaluationAdmission::Standard, surface, u, v)
        .expect("a point")
        .get()
}

/// The value at `parameter` of the cubic through `sample` over `[low, high]`.
fn cubic_through(sample: impl Fn(f64) -> Point3, [low, high]: [f64; 2], parameter: f64) -> Point3 {
    let nodes = [0.0, 1.0, 2.0, 3.0].map(|index| low + (high - low) * index / 3.0);
    let mut sum = [0.0; 3];
    for (index, node) in nodes.into_iter().enumerate() {
        let factor = nodes
            .into_iter()
            .enumerate()
            .filter(|(other, _)| *other != index)
            .map(|(_, other)| (parameter - other) / (node - other))
            .product::<f64>();
        let value = sample(node);
        sum[0] += factor * value.x;
        sum[1] += factor * value.y;
        sum[2] += factor * value.z;
    }
    point(sum[0], sum[1], sum[2])
}

fn wavy_poles() -> Vec<Point3> {
    vec![
        point(0.0, 0.0, 0.0),
        point(1.0, 2.0, 0.0),
        point(3.0, 2.0, 1.0),
        point(4.0, -1.0, 2.0),
        point(6.0, 0.0, 1.0),
        point(7.0, 3.0, 0.0),
    ]
}

#[test]
fn an_extended_curve_continues_the_polynomials_of_its_end_spans() {
    for knots in [
        [0.0, 0.0, 0.0, 0.0, 1.0, 2.5, 4.0, 4.0, 4.0, 4.0],
        [-0.7, -0.5, -0.1, 0.0, 1.0, 2.5, 4.0, 4.5, 4.75, 6.0],
    ] {
        let stated = curve(3, &knots, wavy_poles(), None);
        let extended = extended(&stated, [-0.4, 4.6]);

        for parameter in [0.0, 0.3, 1.0, 1.7, 3.1, 4.0] {
            assert!(at(&extended, parameter).distance(at(&stated, parameter)) < EPS);
        }
        for (span, parameters) in [([0.0, 1.0], [-0.4, -0.1]), ([2.5, 4.0], [4.2, 4.6])] {
            for parameter in parameters {
                let expected = cubic_through(|t| at(&stated, t), span, parameter);
                assert!(
                    at(&extended, parameter).distance(expected) < EPS,
                    "{parameter}"
                );
            }
        }
    }
}

#[test]
fn an_extended_rational_arc_stays_on_its_circle() {
    let stated = curve(
        2,
        &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        vec![
            point(5.0, 0.0, 0.0),
            point(5.0, 5.0, 0.0),
            point(0.0, 5.0, 0.0),
        ],
        Some(vec![1.0, std::f64::consts::FRAC_1_SQRT_2, 1.0]),
    );
    let extended = extended(&stated, [-0.2, 1.0]);

    for parameter in [-0.2, -0.1, 0.0, 0.5, 1.0] {
        let point = at(&extended, parameter);
        assert!((point.x.hypot(point.y) - 5.0).abs() < EPS, "{parameter}");
    }
    assert!(at(&extended, -0.2).y < -1.0);
}

#[test]
fn a_range_in_the_knot_domain_extends_nothing() {
    let stated = curve(
        1,
        &[0.0, 0.0, 1.0, 1.0],
        vec![point(0.0, 0.0, 0.0), point(1.0, 0.0, 0.0)],
        None,
    );
    assert!(matches!(extended_curve(&stated, [0.0, 1.0]), Ok(None)));
    assert!(matches!(extended_curve(&stated, [0.2, 0.8]), Ok(None)));
}

#[test]
fn a_range_that_the_end_spans_do_not_support_is_refused() {
    let line = |weights| {
        curve(
            1,
            &[0.0, 0.0, 1.0, 1.0],
            vec![point(0.0, 0.0, 0.0), point(1.0, 0.0, 0.0)],
            weights,
        )
    };
    for (range, weights) in [
        ([1.0, 1.5], None),
        ([-0.5, 0.0], None),
        ([-1.01, 1.0], None),
        ([0.0, 2.01], None),
        ([0.0, 1.5], Some(vec![1.0, 0.2])),
    ] {
        assert!(
            matches!(
                extended_curve(&line(weights), range),
                Err(RangeOutsideDomain)
            ),
            "{range:?}"
        );
    }
    assert!(matches!(
        extended_curve(&line(None), [-0.99, 1.0]),
        Ok(Some(_))
    ));
}

fn stated_surface(weights: Option<Vec<Vec<f64>>>) -> NurbsSurface {
    let points = (0..2)
        .map(|row| {
            wavy_poles()
                .into_iter()
                .map(|pole| {
                    point(
                        pole.x,
                        pole.y + 0.3 * f64::from(row) * pole.x,
                        pole.z + 8.0 * f64::from(row),
                    )
                })
                .collect()
        })
        .collect::<Vec<Vec<_>>>();
    NurbsSurface::new(
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 2.0, 2.0], false),
        NurbsSurfaceAxis::new(
            3,
            vec![0.0, 0.0, 0.0, 0.0, 1.0, 2.5, 4.0, 4.0, 4.0, 4.0],
            false,
        ),
        NurbsPoleGrid::from_lanes(points, weights).expect("a pole grid"),
        false,
    )
    .expect("a surface")
}

#[test]
fn an_extended_surface_continues_the_polynomials_of_its_end_spans() {
    let stated = stated_surface(None);
    let extended = extended_surface(&stated, [[-0.2, 2.3], [-0.4, 4.6]])
        .ok()
        .flatten()
        .expect("an extended surface");

    for u in [0.0, 0.7, 2.0] {
        for v in [0.0, 1.7, 4.0] {
            assert!(surface_at(&extended, u, v).distance(surface_at(&stated, u, v)) < EPS);
        }
    }
    for u in [-0.2, 2.3] {
        for (span, v) in [([0.0, 1.0], -0.4), ([2.5, 4.0], 4.6)] {
            let ruled = |v: f64| {
                let [low, high] = [0.0, 2.0].map(|u| surface_at(&stated, u, v));
                let fraction = u / 2.0;
                point(
                    low.x + fraction * (high.x - low.x),
                    low.y + fraction * (high.y - low.y),
                    low.z + fraction * (high.z - low.z),
                )
            };
            let expected = cubic_through(ruled, span, v);
            assert!(surface_at(&extended, u, v).distance(expected) < EPS);
        }
    }
}

#[test]
fn a_surface_range_that_the_end_spans_do_not_support_names_its_axis() {
    let stated = stated_surface(None);
    for (ranges, axis) in [
        ([[2.0, 3.0], [0.0, 4.0]], "u"),
        ([[0.0, 9.0], [0.0, 4.0]], "u"),
        ([[0.0, 2.0], [4.0, 5.0]], "v"),
        ([[0.0, 2.0], [0.0, 40.0]], "v"),
    ] {
        assert_eq!(extended_surface(&stated, ranges).err(), Some(axis));
    }
    assert!(matches!(
        extended_surface(&stated, [[0.0, 2.0], [0.5, 4.0]]),
        Ok(None)
    ));
}

#[test]
fn an_active_range_past_the_curve_knots_decodes_with_its_loss() {
    let file = |end: &str| {
        polynomial_nurbs_curve_file(
            format!("126,1,1,1,0,1,0,0,0,1,1,1,1,0,0,0,2,0,0,0,{end},0,0,1;").as_bytes(),
        )
    };

    let result = decode(file("1.25"));
    assert_single_loss(&result, IgesLossCode::SplineDomainExtended);
    assert_valid_model(result.ir());
    let edge = &result.ir().geometry.edges[0];
    assert_eq!(
        edge.param_range()
            .map(cadmpeg_ir::scalar::FiniteVector::get),
        Some([0.0, 1.25])
    );
    let end = result
        .ir()
        .geometry
        .vertices
        .iter()
        .find(|vertex| edge.end() == Some(&vertex.id))
        .and_then(|vertex| {
            let points = &result.ir().geometry.points;
            points.iter().find(|point| point.id == vertex.point)
        })
        .expect("the end point");
    assert!(end.position().get().distance(point(2.5, 0.0, 0.0)) < EPS);

    let result = decode(file("2.25"));
    assert!(result.ir().geometry.curves.is_empty());
    assert_single_loss_cause(&result);
}

#[track_caller]
fn assert_single_loss_cause(result: &cadmpeg_ir::codec::DecodeResult) {
    let codes = result
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.clone())
        .collect::<Vec<_>>();
    assert_eq!(codes, [Cause::Unreadable.kind()]);
}

#[test]
fn an_active_range_past_the_surface_knots_decodes_with_its_loss() {
    let file = |v_end: &str| {
        owned_test_file(&[OwnedTestEntity::new(
            128,
            0,
            "SURFACE",
            "00000000",
            format!(
                "128,1,1,1,1,0,0,1,0,0,0,0,1,1,0,0,1,1,1,1,1,1,\
                 0,0,0,1,0,0,0,1,0,1,1,0,0,1,0,{v_end};"
            ),
        )])
    };

    let result = decode(file("1.1"));
    assert_single_loss(&result, IgesLossCode::SplineDomainExtended);
    assert_valid_model(result.ir());
    assert_eq!(result.ir().geometry.surfaces.len(), 1);

    let result = decode(file("4"));
    assert!(result.ir().geometry.surfaces.is_empty());
    assert_single_loss_cause(&result);
}
