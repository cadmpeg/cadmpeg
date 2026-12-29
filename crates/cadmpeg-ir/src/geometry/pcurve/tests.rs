// SPDX-License-Identifier: Apache-2.0

use crate::{
    examples::unit_cube,
    geometry::pcurve::{LinePcurve, OffsetPcurve, PcurveGeometry, PcurveNurbs},
    math::Point2,
    test_support::nurbs::pcurve,
};
use cadmpeg_core::serde_erase::json;

#[test]
fn admitted_pcurve_point_replacement_preserves_weights_and_rejects_short_lanes() {
    use crate::scalar::FinitePoint2;

    let mut curve = pcurve();
    let prior = curve.clone();
    assert!(!curve.replace_admitted_control_points(&[]));
    assert_eq!(curve, prior);
    let mut positions = Vec::new();
    let mut index = 0;
    while curve.pole_rows().point_at(index).is_some() {
        positions.push(
            FinitePoint2::new(Point2::new(
                cadmpeg_core::convert::f64_from_index(index)
                    .expect("test index is exactly representable"),
                2.0,
            ))
            .unwrap(),
        );
        index += 1;
    }
    let weights = curve.weights();
    assert!(curve.replace_admitted_control_points(&positions));
    assert_eq!(curve.control_points(), positions);
    assert_eq!(curve.weights(), weights);
}

#[track_caller]
fn assert_second_pole_refusal_changes_nothing(curve: &mut PcurveNurbs) {
    use crate::scalar::FinitePoint2;

    let original = curve.clone();
    let refusal = curve.try_map_control_points(|index, point| {
        if index == 1 {
            Err("last pole")
        } else {
            FinitePoint2::new(Point2::new(point.get().u + 5.0, point.get().v))
                .ok_or("non-finite point")
        }
    });
    assert_eq!(refusal, Err("last pole"));
    assert_eq!(*curve, original);
}

#[test]
fn polynomial_pcurve_map_updates_all_poles_and_refuses_last_atomically() {
    use crate::scalar::FinitePoint2;

    let mut curve = PcurveNurbs::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point2::new(1.0, 2.0), Point2::new(3.0, 4.0)],
        None,
        false,
    )
    .unwrap();
    assert_second_pole_refusal_changes_nothing(&mut curve);
    curve
        .try_map_control_points(|index, point| {
            FinitePoint2::new(Point2::new(
                point.get().u + if index == 0 { 0.0 } else { 1.0 },
                point.get().v * 2.0,
            ))
            .ok_or("non-finite point")
        })
        .unwrap();
    assert_eq!(
        curve.control_points(),
        vec![Point2::new(1.0, 4.0), Point2::new(4.0, 8.0)]
    );
    assert_eq!(curve.weights(), None);
}

#[test]
fn rational_pcurve_map_updates_all_poles_keeps_weights_and_refuses_last_atomically() {
    use crate::scalar::FinitePoint2;

    let mut curve = pcurve();
    let weights = curve.weights();
    assert_second_pole_refusal_changes_nothing(&mut curve);
    curve
        .try_map_control_points(|index, point| {
            FinitePoint2::new(Point2::new(
                point.get().u + if index == 0 { 0.0 } else { 1.0 },
                point.get().v * 2.0,
            ))
            .ok_or("non-finite point")
        })
        .unwrap();
    assert_eq!(
        curve.control_points(),
        vec![Point2::new(1.0, 4.0), Point2::new(4.0, 8.0)]
    );
    assert_eq!(curve.weights(), weights);
}

#[test]
fn a_refused_nurbs_pcurve_scale_keeps_the_prior_poles() {
    let mut geometry = PcurveGeometry::Nurbs { nurbs: pcurve() };
    let original = geometry.clone();
    assert!(geometry.try_scale_coordinates([1e308, 1e308]).is_err());
    assert_eq!(geometry, original);
}

#[test]
fn nurbs_pcurve_scaling_scales_the_poles_and_keeps_the_knot_lane() {
    let mut geometry = PcurveGeometry::Nurbs { nurbs: pcurve() };
    assert!(geometry.try_scale_coordinates([2.0, 3.0]).is_ok());
    let expected = PcurveNurbs::from_lanes(
        pcurve().degree(),
        pcurve().knots().to_vec(),
        vec![Point2::new(2.0, 6.0), Point2::new(6.0, 12.0)],
        pcurve().pole_rows().weights(),
        pcurve().periodic(),
    )
    .unwrap();
    assert_eq!(geometry, PcurveGeometry::Nurbs { nurbs: expected });
}

mod metadata;
mod parameter_domain;

#[test]
fn pcurve_lift_rejects_non_finite_model_poles() {
    let curve = crate::geometry::pcurve::PcurveNurbs::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![
            crate::math::Point2::new(0.0, 0.0),
            crate::math::Point2::new(1.0, 1.0),
        ],
        None,
        false,
    )
    .unwrap();
    assert!(curve
        .lift(|point| crate::math::Point3::new(point.u, point.v, f64::NAN))
        .is_err());
}

#[test]
fn asm_inline_pcurve_metadata_lives_under_its_own_nested_key() {
    let pcurve = crate::geometry::pcurve::Pcurve {
        id: crate::ids::PcurveId::mint("test:model:pcurve#inline").expect("valid identity"),
        geometry: crate::geometry::pcurve::PcurveGeometry::Line(
            crate::geometry::pcurve::LinePcurve::try_new(
                crate::math::Point2::new(1.0, 2.0),
                crate::math::Point2::new(3.0, 4.0),
            )
            .unwrap(),
        ),
        metadata: crate::geometry::pcurve::PcurveMetadata::AsmInline {
            form: crate::geometry::pcurve::PcurveInlineForm::try_new(
                false,
                [true, false, true, false],
                [-1.0, 2.0],
                0.001,
            )
            .unwrap(),
        },
    };
    let value = json::to_value(&pcurve).unwrap();
    assert_eq!(
        value,
        cadmpeg_core::json!({
            "id": "test:model:pcurve#inline",
            "geometry": {
                "kind": "line",
                "origin": {"u": 1.0, "v": 2.0},
                "direction": {"u": 3.0, "v": 4.0}
            },
            "metadata": {
                "kind": "asm_inline", "form": {
                    "wrapper_reversed": false,
                    "native_tail_flags": [true, false, true, false],
                    "uv_offset": [-1.0, 2.0],
                    "fit_tolerance": 0.001
                }
            }
        })
    );
    assert_eq!(
        json::from_value::<crate::geometry::pcurve::Pcurve>(value).unwrap(),
        pcurve
    );
}

#[test]
fn pcurve_coordinate_scaling_keeps_the_original_when_a_nested_result_overflows() {
    let mut geometry = PcurveGeometry::Offset(
        OffsetPcurve::try_new(1e300, Box::new(PcurveGeometry::Line(LinePcurve::U_AXIS))).unwrap(),
    );
    let original = geometry.clone();
    assert!(geometry.try_scale_coordinates([1e300, 1e300]).is_err());
    assert_eq!(geometry, original);
}

#[test]
fn line_pcurve_direction_uses_the_shared_nonzero_vector_contract() {
    let origin = Point2::new(0.0, 0.0);
    let below = f64::EPSILON.sqrt() / 2.0;
    let above = f64::EPSILON.sqrt() * 2.0;
    for u in [0.0, 1e-300, below] {
        assert!(LinePcurve::try_new(origin, Point2::new(u, 0.0)).is_err());
        let wire =
            cadmpeg_core::json!({"origin": {"u": 0.0, "v": 0.0}, "direction": {"u": u, "v": 0.0}});
        assert!(json::from_value::<LinePcurve>(wire).is_err());
    }
    let wire =
        cadmpeg_core::json!({"origin": {"u": 0.0, "v": 0.0}, "direction": {"u": above, "v": 0.0}});
    let line = LinePcurve::try_new(origin, Point2::new(above, 0.0)).unwrap();
    assert_eq!(json::to_value(line).unwrap(), wire);
    assert_eq!(json::from_value::<LinePcurve>(wire).unwrap(), line);
}

fn document_with_pcurve(geometry: &serde_json::Value) -> serde_json::Value {
    let mut document = json::to_value(unit_cube().expect("valid unit cube fixture")).unwrap();
    document["geometry"]["pcurves"] = cadmpeg_core::json!([{
        "id": "synthetic:cube:pcurve#0",
        "geometry": geometry.clone(),
        "metadata": json::to_value(super::PcurveMetadata::default()).unwrap(),
    }]);
    document
}

#[test]
fn every_pcurve_carrier_refuses_an_unknown_key_on_the_document_route() {
    let line = cadmpeg_core::json!({
        "kind": "line",
        "origin": {"u": 0.0, "v": 0.0},
        "direction": {"u": 1.0, "v": 0.0},
    });
    let cases: [(&str, serde_json::Value); 11] = [
        ("line", line.clone()),
        (
            "polar_harmonic",
            cadmpeg_core::json!({
                "kind": "polar_harmonic",
                "radial_center": {"u": 0.0, "v": 0.0},
                "radial_cos": {"u": 1.0, "v": 0.0},
                "radial_sin": {"u": 0.0, "v": 1.0},
                "axial_origin": 0.0,
                "axial_cos": 1.0,
                "axial_sin": 0.0,
            }),
        ),
        (
            "spherical_great_circle",
            cadmpeg_core::json!({
                "kind": "spherical_great_circle",
                "azimuth_origin": 0.0,
                "azimuth_rate": 1.0,
                "plane_phase": 0.0,
                "plane_slope": 1.0,
            }),
        ),
        (
            "circle",
            cadmpeg_core::json!({
                "kind": "circle",
                "center": {"u": 0.0, "v": 0.0},
                "x_axis": {"u": 1.0, "v": 0.0},
                "y_axis": {"u": 0.0, "v": 1.0},
                "radius": 1.0,
            }),
        ),
        (
            "ellipse",
            cadmpeg_core::json!({
                "kind": "ellipse",
                "center": {"u": 0.0, "v": 0.0},
                "x_axis": {"u": 1.0, "v": 0.0},
                "y_axis": {"u": 0.0, "v": 1.0},
                "major_radius": 2.0,
                "minor_radius": 1.0,
            }),
        ),
        (
            "harmonic",
            cadmpeg_core::json!({
                "kind": "harmonic",
                "center": {"u": 0.0, "v": 0.0},
                "cosine": {"u": 1.0, "v": 0.0},
                "sine": {"u": 0.0, "v": 1.0},
            }),
        ),
        (
            "parabola",
            cadmpeg_core::json!({
                "kind": "parabola",
                "vertex": {"u": 0.0, "v": 0.0},
                "x_axis": {"u": 1.0, "v": 0.0},
                "y_axis": {"u": 0.0, "v": 1.0},
                "focal_distance": 1.0,
            }),
        ),
        (
            "hyperbola",
            cadmpeg_core::json!({
                "kind": "hyperbola",
                "center": {"u": 0.0, "v": 0.0},
                "x_axis": {"u": 1.0, "v": 0.0},
                "y_axis": {"u": 0.0, "v": 1.0},
                "major_radius": 2.0,
                "minor_radius": 1.0,
            }),
        ),
        (
            "hyperbolic",
            cadmpeg_core::json!({
                "kind": "hyperbolic",
                "center": {"u": 0.0, "v": 0.0},
                "cosine": {"u": 1.0, "v": 0.0},
                "sine": {"u": 0.0, "v": 1.0},
            }),
        ),
        (
            "trimmed",
            cadmpeg_core::json!({
                "kind": "trimmed",
                "parameter_range": [0.0, 1.0],
                "same_sense": true,
                "basis": line.clone(),
            }),
        ),
        (
            "offset",
            cadmpeg_core::json!({
                "kind": "offset",
                "distance": 1.0,
                "basis": line,
            }),
        ),
    ];
    for (kind, geometry) in cases {
        let document = document_with_pcurve(&geometry);
        json::from_value::<crate::CadIr>(document)
            .unwrap_or_else(|error| panic!("{kind} is a legal carrier: {error}"));

        let mut stray = geometry.as_object().unwrap().clone();
        stray.insert("zz_bogus".into(), cadmpeg_core::json!(1));
        let document = document_with_pcurve(&serde_json::Value::Object(stray));
        let error = json::from_value::<crate::CadIr>(document)
            .unwrap_err()
            .to_string();
        assert!(error.contains("zz_bogus"), "{kind}: {error}");
    }
}

#[test]
fn parabola_coordinate_scaling_preserves_parameterization() {
    use crate::geometry::pcurve::ParabolaPcurve;
    let original = PcurveGeometry::Parabola(
        ParabolaPcurve::try_new(
            Point2::new(1.0, -2.0),
            Point2::new(1.0, 0.0),
            Point2::new(0.0, 1.0),
            2.0,
        )
        .unwrap(),
    );
    for scales in [[3.0, 3.0], [2.0, 5.0]] {
        let mut scaled = original.clone();
        scaled.try_scale_coordinates(scales).unwrap();
        for t in [-2.0, 0.0, 1.0, 3.0] {
            let before = crate::eval::decode::pcurve_uv(
                crate::eval::admission::EvaluationAdmission::Standard,
                &original,
                t,
            )
            .unwrap();
            let after = crate::eval::decode::pcurve_uv(
                crate::eval::admission::EvaluationAdmission::Standard,
                &scaled,
                t,
            )
            .unwrap();
            assert_eq!(
                after,
                Point2::new(before.u * scales[0], before.v * scales[1])
            );
        }
    }
}

#[test]
fn isotropic_conics_scale_lengths_and_carry_their_admitted_axes() {
    use crate::geometry::pcurve::{CirclePcurve, EllipsePcurve, HyperbolaPcurve};

    let axes = [Point2::new(2.0, 0.0), Point2::new(0.0, -3.0)];
    let mut cases = [
        PcurveGeometry::Circle(
            CirclePcurve::try_new(Point2::new(1.0, -2.0), axes[0], axes[1], 4.0).unwrap(),
        ),
        PcurveGeometry::Ellipse(
            EllipsePcurve::try_new(Point2::new(1.0, -2.0), axes[0], axes[1], 4.0, 2.0).unwrap(),
        ),
        PcurveGeometry::Hyperbola(
            HyperbolaPcurve::try_new(Point2::new(1.0, -2.0), axes[0], axes[1], 4.0, 2.0).unwrap(),
        ),
    ];
    for geometry in &mut cases {
        geometry.try_scale_coordinates([2.0, 2.0]).unwrap();
        match geometry {
            PcurveGeometry::Circle(curve) => {
                assert_eq!(curve.center().get(), Point2::new(2.0, -4.0));
                assert_eq!(curve.radius().get(), 8.0);
                assert_eq!([curve.x_axis().get(), curve.y_axis().get()], axes);
            }
            PcurveGeometry::Ellipse(curve) => {
                assert_eq!(curve.center().get(), Point2::new(2.0, -4.0));
                assert_eq!(
                    [curve.major_radius().get(), curve.minor_radius().get()],
                    [8.0, 4.0]
                );
                assert_eq!([curve.x_axis().get(), curve.y_axis().get()], axes);
            }
            PcurveGeometry::Hyperbola(curve) => {
                assert_eq!(curve.center().get(), Point2::new(2.0, -4.0));
                assert_eq!(
                    [curve.major_radius().get(), curve.minor_radius().get()],
                    [8.0, 4.0]
                );
                assert_eq!([curve.x_axis().get(), curve.y_axis().get()], axes);
            }
            _ => panic!("unexpected branch"),
        }
    }
}

#[test]
fn a_reflected_great_circle_moves_its_origin_and_negates_its_rate() {
    use crate::geometry::pcurve::SphericalGreatCirclePcurve;

    let pcurve = SphericalGreatCirclePcurve::try_new(0.25, -1.5, 0.5, 2.0).unwrap();
    let reflected = pcurve.reflected(3.0).unwrap();
    assert_eq!(reflected.azimuth_origin().get(), 0.25 + -1.5 * 3.0);
    assert_eq!(reflected.azimuth_rate().get().to_bits(), 1.5_f64.to_bits());
    assert_eq!(reflected.plane_phase().get(), 0.5);
    assert_eq!(reflected.plane_slope().get(), 2.0);
    assert_eq!(
        Some(reflected),
        SphericalGreatCirclePcurve::try_new(0.25 + -1.5 * 3.0, 1.5, 0.5, 2.0).ok()
    );
    assert!(pcurve.reflected(f64::MAX).is_none());
    assert!(pcurve.reflected(f64::NAN).is_none());
}

#[test]
fn harmonic_and_hyperbolic_report_non_finite_before_zero_variation() {
    use crate::geometry::pcurve::{HarmonicPcurve, HyperbolicPcurve, PolarHarmonicPcurve};

    let origin = Point2::new(0.0, 0.0);
    let nan = Point2::new(f64::NAN, 0.0);
    assert_eq!(
        HarmonicPcurve::try_new(origin, nan, origin).unwrap_err(),
        "HarmonicPcurve.cosine must be finite"
    );
    assert_eq!(
        HyperbolicPcurve::try_new(origin, nan, origin).unwrap_err(),
        "HyperbolicPcurve.cosine must be finite"
    );
    assert_eq!(
        PolarHarmonicPcurve::try_new(origin, nan, origin, 0.0, 0.0, 0.0).unwrap_err(),
        "PolarHarmonicPcurve.radial_cos must be finite"
    );
}

mod line_parameters;
mod trim_range;
