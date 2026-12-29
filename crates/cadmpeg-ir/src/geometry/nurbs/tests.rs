// SPDX-License-Identifier: Apache-2.0
use crate::{
    geometry::nurbs::NurbsSurface,
    math::Point3,
    test_support::nurbs::{curve, surface},
};
use cadmpeg_core::serde_erase::json;

#[test]
fn curve_map_updates_every_polynomial_and_rational_pole_atomically() {
    use crate::geometry::nurbs::NurbsCurve;
    use crate::scalar::FinitePoint3;

    let polynomial = NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point3::new(1.0, 2.0, 3.0), Point3::new(4.0, 5.0, 6.0)],
        None,
        false,
    )
    .unwrap();
    for mut curve in [polynomial, curve()] {
        let original = curve.clone();
        let weights = curve.weights();
        let last = curve.pole_count() - 1;
        assert_eq!(
            curve.try_map_control_points(|index, point| {
                if index == last {
                    Err("last pole")
                } else {
                    FinitePoint3::new(Point3::new(
                        point.get().x + 1.0,
                        point.get().y,
                        point.get().z,
                    ))
                    .ok_or("non-finite point")
                }
            }),
            Err("last pole")
        );
        assert_eq!(curve, original);
        curve
            .try_map_control_points(|index, point| {
                FinitePoint3::new(Point3::new(
                    point.get().x + f64::from(u32::try_from(index).unwrap()) + 1.0,
                    point.get().y,
                    point.get().z,
                ))
                .ok_or("non-finite point")
            })
            .unwrap();
        for (index, (mapped, prior)) in curve
            .control_points()
            .iter()
            .zip(original.control_points())
            .enumerate()
        {
            assert_eq!(
                mapped.get().x,
                prior.get().x + f64::from(u32::try_from(index).unwrap()) + 1.0
            );
        }
        assert_eq!(curve.weights(), weights);
    }
}

#[test]
fn surface_map_updates_every_polynomial_and_rational_pole_atomically() {
    use crate::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
    use crate::scalar::FinitePoint3;

    let rational = surface();
    let polynomial = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(1, rational.u_knots().to_vec(), rational.u_periodic()),
        NurbsSurfaceAxis::new(1, rational.v_knots().to_vec(), rational.v_periodic()),
        NurbsSurfaceLanes::new(
            rational
                .control_grid()
                .into_iter()
                .map(|row| row.into_iter().map(FinitePoint3::get).collect())
                .collect(),
            None::<Vec<Vec<f64>>>,
        ),
        rational.normal_reversed(),
    )
    .unwrap();
    for mut surface in [polynomial, rational] {
        let original = surface.clone();
        let weights = surface.weights();
        let last = surface.poles().len() - 1;
        assert_eq!(
            surface.try_map_control_points(|index, point| {
                if index == last {
                    Err("last pole")
                } else {
                    FinitePoint3::new(Point3::new(
                        point.get().x + 1.0,
                        point.get().y,
                        point.get().z,
                    ))
                    .ok_or("non-finite point")
                }
            }),
            Err("last pole")
        );
        assert_eq!(surface, original);
        surface
            .try_map_control_points(|index, point| {
                FinitePoint3::new(Point3::new(
                    point.get().x + f64::from(u32::try_from(index).unwrap()) + 1.0,
                    point.get().y,
                    point.get().z,
                ))
                .ok_or("non-finite point")
            })
            .unwrap();
        for (index, (mapped, prior)) in surface.poles().iter().zip(original.poles()).enumerate() {
            assert_eq!(
                mapped.get().x,
                prior.get().x + f64::from(u32::try_from(index).unwrap()) + 1.0
            );
        }
        assert_eq!(surface.weights(), weights);
    }
}

#[test]
fn a_nurbs_surface_states_its_pole_counts_in_its_control_grid() {
    let surface = surface();
    let wire = json::to_value(&surface).expect("serializes");
    assert!(wire.get("u_count").is_none());
    assert!(wire.get("v_count").is_none());
    assert_eq!(wire["poles"]["rows"].as_array().expect("rows").len(), 2);
    assert_eq!(surface.u_count(), 2);
    assert_eq!(surface.v_count(), 2);
    assert_eq!(
        json::from_value::<NurbsSurface>(wire.clone()).expect("round trip"),
        surface
    );

    let mut restated = wire.clone();
    restated["u_count"] = cadmpeg_core::json!(2);
    let error = json::from_value::<NurbsSurface>(restated)
        .unwrap_err()
        .to_string();
    assert!(error.contains("u_count"), "{error}");

    let mut ragged = wire;
    ragged["poles"]["rows"][1] =
        cadmpeg_core::json!([{"point": {"x": 0.0, "y": 0.0, "z": 0.0}, "weight": 1.0}]);
    let error = json::from_value::<NurbsSurface>(ragged)
        .unwrap_err()
        .to_string();
    assert!(error.contains("control_points row"), "{error}");
}

#[test]
fn surface_transposition_preserves_every_pole_and_weight() {
    let points = vec![
        vec![Point3::new(1.0, 2.0, 3.0), Point3::new(4.0, 5.0, 6.0)],
        vec![Point3::new(7.0, 8.0, 9.0), Point3::new(10.0, 11.0, 12.0)],
        vec![Point3::new(13.0, 14.0, 15.0), Point3::new(16.0, 17.0, 18.0)],
    ];
    for weights in [
        None,
        Some(vec![vec![-1.0, 2.0], vec![3.0, -4.0], vec![5.0, 6.0]]),
    ] {
        let mut surface = NurbsSurface::from_lanes(
            crate::geometry::nurbs::NurbsSurfaceAxis::new(
                2,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                true,
            ),
            crate::geometry::nurbs::NurbsSurfaceAxis::new(1, vec![2.0, 2.0, 5.0, 5.0], false),
            crate::geometry::nurbs::NurbsSurfaceLanes::new(points.clone(), weights),
            true,
        )
        .unwrap();
        let original = surface.clone();
        surface.transpose_parameter_axes();
        assert_eq!((surface.u_count(), surface.v_count()), (2, 3));
        assert_eq!((surface.u_degree(), surface.v_degree()), (1, 2));
        assert_eq!(surface.u_knots(), original.v_knots());
        assert_eq!(surface.v_knots(), original.u_knots());
        assert_eq!((surface.u_periodic(), surface.v_periodic()), (false, true));
        assert!(surface.normal_reversed());
        for u in 0..3 {
            for v in 0..2 {
                assert_eq!(surface.pole(v, u), original.pole(u, v));
                assert_eq!(surface.weight(v, u), original.weight(u, v));
            }
        }
        surface.transpose_parameter_axes();
        assert_eq!(surface, original);
    }
}

#[test]
fn a_surface_reversed_in_v_keeps_its_points_and_its_oriented_normal() {
    let points = vec![
        vec![
            Point3::new(1.0, 2.0, 3.0),
            Point3::new(4.0, 5.0, 6.0),
            Point3::new(7.0, 8.0, 9.0),
        ],
        vec![
            Point3::new(10.0, 11.0, 12.0),
            Point3::new(13.0, 14.0, 15.0),
            Point3::new(16.0, 17.0, 18.0),
        ],
    ];
    for weights in [None, Some(vec![vec![1.0, 2.0, 3.0], vec![4.0, 5.0, 6.0]])] {
        let mut surface = NurbsSurface::from_lanes(
            crate::geometry::nurbs::NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            crate::geometry::nurbs::NurbsSurfaceAxis::new(1, vec![2.0, 2.0, 3.0, 6.0, 6.0], false),
            crate::geometry::nurbs::NurbsSurfaceLanes::new(points.clone(), weights),
            false,
        )
        .unwrap();
        let original = surface.clone();
        surface.reverse_v_parameterization().unwrap();
        assert_eq!(surface.u_knots(), original.u_knots());
        assert_eq!(surface.v_knots().as_slice(), [2.0, 2.0, 5.0, 6.0, 6.0]);
        assert!(surface.normal_reversed());
        for u in 0..2 {
            for v in 0..3 {
                assert_eq!(surface.pole(u, 2 - v), original.pole(u, v));
                assert_eq!(surface.weight(u, 2 - v), original.weight(u, v));
            }
        }
        surface.reverse_v_parameterization().unwrap();
        assert_eq!(surface, original);
    }
}

#[test]
fn bspline_surface_numeric_admission_and_transactional_edit() {
    use crate::geometry::nurbs::BsplineSurface;
    use crate::math::Point3;
    let points = vec![vec![Point3::new(0.0, 0.0, 0.0); 2]; 2];
    let knots = vec![0.0, 0.0, 1.0, 1.0];
    assert!(BsplineSurface::new(
        1,
        1,
        vec![0.0, 1.0, 0.0, 1.0],
        knots.clone(),
        points.clone(),
    )
    .is_err());
    let mut surface = BsplineSurface::new(1, 1, knots.clone(), knots, points).unwrap();
    let original = surface.clone();
    assert!(surface
        .try_map_control_points(|_, point| {
            let mut moved = point.get();
            moved.x = f64::NAN;
            crate::scalar::FinitePoint3::new(moved).ok_or(())
        })
        .is_err());
    assert_eq!(surface, original);
    let mut wire = json::to_value(&surface).unwrap();
    wire["u_knots"] = cadmpeg_core::json!([0.0, 1.0, 0.0, 1.0]);
    assert!(json::from_value::<BsplineSurface>(wire).is_err());
    surface
        .try_map_control_points(|_, point| {
            let mut moved = point.get();
            moved.z = 2.0;
            crate::scalar::FinitePoint3::new(moved).ok_or(())
        })
        .unwrap();
    assert!(surface
        .control_points
        .iter()
        .flatten()
        .all(|point| point.z == 2.0));
}

mod knot_edits;

mod reflected_reversal;

mod knot_order;

#[test]
fn surface_cache_fit_round_trips_and_rejects_invalid_values() {
    let mut surface = surface();
    assert_eq!(surface.cache_fit_tolerance(), None);
    let fit = crate::geometry::legacy_cache::FitTolerance::try_new(0.125).expect("fit");
    surface.set_cache_fit_tolerance(Some(fit));
    let wire = json::to_value(&surface).expect("wire");
    assert_eq!(wire["cache_fit_tolerance"], 0.125);
    assert_eq!(
        json::from_value::<NurbsSurface>(wire.clone()).expect("surface"),
        surface
    );
    for invalid in [serde_json::Value::Null, cadmpeg_core::json!(-1.0)] {
        let mut wire = wire.clone();
        wire["cache_fit_tolerance"] = invalid;
        assert!(json::from_value::<NurbsSurface>(wire).is_err());
    }
}

#[test]
fn knot_spans_read_finite_intervals_between_knots() {
    let knots = crate::geometry::nurbs::KnotVector::new(vec![0.0, 0.0, 1.0, 1.0, 2.5, 4.0])
        .expect("non-decreasing knots");
    assert_eq!(
        knots
            .span(1, 4)
            .map(crate::scalar::ParameterInterval::endpoints),
        Some([0.0, 2.5])
    );
    assert!(knots.span(4, 1).is_none());
    assert!(knots.span(1, 6).is_none());
    assert_eq!(
        knots.active_spans(0, 5).map(|spans| spans
            .iter()
            .copied()
            .map(crate::scalar::IncreasingParameterInterval::endpoints)
            .collect::<Vec<_>>()),
        Some(vec![[0.0, 1.0], [1.0, 2.5], [2.5, 4.0]])
    );
    assert_eq!(knots.active_spans(2, 3), Some(Vec::new()));
    assert!(knots.active_spans(0, 6).is_none());
    assert_eq!(
        knots.finite_knot(4).map(crate::scalar::FiniteReal::get),
        Some(2.5)
    );
    assert!(knots.finite_knot(6).is_none());
}
