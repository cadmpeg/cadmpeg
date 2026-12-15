// SPDX-License-Identifier: Apache-2.0

use std::io::Cursor;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::math::Point3;

use crate::loss::IgesLossCode;
use crate::test_support::test_curves_and_surfaces::{
    nonlinear_parametric_spline_curve_file, nonlinear_parametric_spline_surface_file,
    parametric_spline_curve_file, parametric_spline_curve_file_with_parameters,
    parametric_spline_curve_file_with_parameters_and_resolution, parametric_spline_surface_file,
};
use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};
use crate::IgesCodec;

fn type_112_parameters(
    continuity: i64,
    breakpoints: &[f64],
    segments: &[[f64; 12]],
    terminal: [f64; 12],
) -> String {
    let mut values = vec![
        "112".to_owned(),
        "3".to_owned(),
        continuity.to_string(),
        "3".to_owned(),
        segments.len().to_string(),
    ];
    values.extend(breakpoints.iter().map(ToString::to_string));
    values.extend(
        segments
            .iter()
            .flat_map(|segment| segment.iter())
            .map(ToString::to_string),
    );
    values.extend(terminal.into_iter().map(|value| value.to_string()));
    format!("{};", values.join(","))
}

#[test]
fn decode_skips_a_parametric_spline_segment_count_over_its_projection_limit() {
    let decoded = IgesCodec
        .decode(
            &mut Cursor::new(parametric_spline_curve_file_with_parameters(
                b"112,3,1,3,100001;",
            )),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert!(decoded.ir().geometry.curves.is_empty());
    assert!(decoded.report().losses.iter().any(|loss| {
        crate::test_support::reports(loss, IgesLossCode::GeometryNotProjected)
            && loss.message.contains("segment count is outside 1..=100000")
    }));
}

#[test]
fn decode_skips_a_parametric_spline_surface_over_its_pole_limit() {
    let decoded = IgesCodec
        .decode(
            &mut Cursor::new(owned_test_file(&[OwnedTestEntity {
                entity_type: 114,
                form: 0,
                label: "SPLSURF".into(),
                status: "00000000",
                parameters: "114,3,1,1000,1000;".into(),
            }])),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert!(decoded.ir().geometry.surfaces.is_empty());
    assert!(decoded.report().losses.iter().any(|loss| {
        crate::test_support::reports(loss, IgesLossCode::GeometryNotProjected)
            && loss
                .message
                .contains("spline-surface pole count exceeds 1000000")
    }));
}

#[test]
fn spline_surface_patch_projects_a_bicubic_nurbs_carrier() {
    let bytes = parametric_spline_surface_file();
    let scan = crate::card::scan(&bytes).unwrap();
    let (global, _) = crate::test_support::parse_global(&scan).unwrap();
    let (directory, parameters) = crate::test_support::with_service_context(&bytes, |ctx| {
        let (directory, quarantined) = crate::directory::parse(&scan, global.global_table(), ctx)?;
        let parameters = crate::parameter::assemble(&scan, &directory, &quarantined, &global)?;
        Ok::<_, CodecError>((directory, parameters))
    })
    .unwrap();
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let mut ir = cadmpeg_ir::CadIr::empty();
    let result = super::project(
        &mut ir,
        &directory,
        &parameters.records,
        &global.length_context().unwrap(),
        &ctx,
        &mut super::super::geometry::SourceSequences::default(),
    )
    .unwrap();
    assert!(result.decoded.contains(&1));
    assert_eq!(ir.geometry.surfaces.len(), 1);
    let Some(SolvedSurfaceGeometry::Nurbs(surface)) = ir.geometry.surfaces[0].geometry.solved()
    else {
        panic!("expected a bicubic NURBS carrier");
    };
    assert_eq!((surface.u_degree(), surface.v_degree()), (3, 3));
    assert_eq!((surface.u_count(), surface.v_count()), (4, 4));
    let point = cadmpeg_ir::eval::decode::nurbs_surface_point(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        surface,
        0.25,
        0.75,
    )
    .map(cadmpeg_ir::units::FinitePoint3::get)
    .expect("evaluate the patch interior");
    assert!(
        point.distance(Point3::new(0.25, 0.75, 0.0)) < 1.0e-12,
        "{point:?}"
    );
}

#[test]
fn decode_converts_bicubic_power_patches_to_an_exact_nurbs_surface() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(parametric_spline_surface_file()),
            &DecodeOptions::default(),
        )
        .unwrap();

    let Some(SolvedSurfaceGeometry::Nurbs(surface)) =
        result.ir().geometry.surfaces[0].geometry.solved()
    else {
        panic!("expected a bicubic NURBS carrier");
    };
    assert_eq!((surface.u_degree(), surface.v_degree()), (3, 3));
    assert_eq!((surface.u_count(), surface.v_count()), (4, 4));
    let point = cadmpeg_ir::eval::decode::nurbs_surface_point(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        surface,
        0.25,
        0.75,
    )
    .map(cadmpeg_ir::units::FinitePoint3::get)
    .expect("evaluate the patch interior");
    assert!(
        point.distance(cadmpeg_ir::math::Point3::new(0.25, 0.75, 0.0)) < 1.0e-12,
        "{point:?}"
    );
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == IgesLossCode::SplineHeaderNotTransferred.kind()));
    let validation = cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn decode_converts_piecewise_power_splines_to_exact_cubic_nurbs() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(parametric_spline_curve_file()),
            &DecodeOptions::default(),
        )
        .unwrap();

    let Some(SolvedCurveGeometry::Nurbs(nurbs)) = result.ir().geometry.curves[0].geometry.solved()
    else {
        panic!("expected a cubic NURBS carrier");
    };
    assert_eq!(nurbs.degree(), 3);
    assert_eq!(
        nurbs.knots().as_slice(),
        [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 2.0]
    );
    assert_eq!(nurbs.control_points().len(), 7);
    assert_eq!(
        cadmpeg_ir::eval::decode::nurbs_curve_point_at(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            nurbs,
            1.5
        )
        .ok()
        .map(cadmpeg_ir::units::FinitePoint3::get),
        Some(cadmpeg_ir::math::Point3::new(1.5, 0.0, 0.0))
    );
    assert_eq!(
        result.ir().geometry.edges[0]
            .param_range()
            .map(cadmpeg_ir::units::FiniteVector::get),
        Some([0.0, 2.0])
    );
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == IgesLossCode::SplineHeaderNotTransferred.kind()));
    let validation = cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn decode_converts_nonzero_cubic_power_terms_on_a_nonunit_interval() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(nonlinear_parametric_spline_curve_file()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let Some(SolvedCurveGeometry::Nurbs(nurbs)) = result.ir().geometry.curves[0].geometry.solved()
    else {
        panic!("expected a cubic NURBS carrier");
    };
    let point = cadmpeg_ir::eval::decode::nurbs_curve_point_at(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        nurbs,
        3.25,
    )
    .expect("converted curve evaluates");
    let expected = Point3::new(16.0, -1.546_875, 0.164_062_5);
    assert!(point.distance(expected) < 1.0e-12, "{point:?}");
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == IgesLossCode::SplineHeaderNotTransferred.kind()));
}

#[test]
fn decode_converts_nonzero_bicubic_cross_terms_on_nonunit_intervals() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(nonlinear_parametric_spline_surface_file()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let Some(SolvedSurfaceGeometry::Nurbs(surface)) =
        result.ir().geometry.surfaces[0].geometry.solved()
    else {
        panic!("expected a bicubic NURBS carrier");
    };
    assert_eq!(
        cadmpeg_ir::eval::decode::nurbs_surface_point(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            surface,
            1.5,
            -0.75
        )
        .map(cadmpeg_ir::units::FinitePoint3::get),
        Ok(Point3::new(95.496_093_75, 268.464_843_75, -95.496_093_75,))
    );
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == IgesLossCode::SplineHeaderNotTransferred.kind()));
}

#[test]
fn decode_uses_global_resolution_for_spline_position_continuity() {
    for (resolution, second_start, decoded) in [
        ("0.001", 1_000.000_999, true),
        ("0.001", 1_000.001_000_000_000_2, false),
        ("0", 1_000.0, true),
        ("0", 1_000.000_000_000_000_1, false),
    ] {
        let terminal_x = second_start + 1000.0;
        let parameters = type_112_parameters(
            0,
            &[0.0, 1000.0, 2000.0],
            &[
                [0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
                [
                    second_start,
                    1.0,
                    0.0,
                    0.0,
                    0.0,
                    0.0,
                    0.0,
                    0.0,
                    0.0,
                    0.0,
                    0.0,
                    0.0,
                ],
            ],
            [
                terminal_x, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
            ],
        );
        let result = IgesCodec
            .decode(
                &mut Cursor::new(parametric_spline_curve_file_with_parameters_and_resolution(
                    parameters.as_bytes(),
                    resolution,
                )),
                &DecodeOptions::default(),
            )
            .unwrap();

        assert_eq!(result.ir().geometry.curves.len(), usize::from(decoded));
        assert_eq!(
            result
                .report()
                .losses
                .iter()
                .filter(|loss| crate::test_support::reports(
                    loss,
                    IgesLossCode::GeometryNotProjected
                ))
                .count(),
            usize::from(!decoded)
        );
    }
}

#[test]
fn decode_type_112_h1_compares_unit_tangent_not_parameter_speed() {
    let first = [0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
    for (second_slope, decoded) in [(2.0, true), (-2.0, false)] {
        let second = [
            1.0,
            second_slope,
            0.0,
            0.0,
            0.0,
            0.0,
            0.0,
            0.0,
            0.0,
            0.0,
            0.0,
            0.0,
        ];
        let parameters = type_112_parameters(
            1,
            &[0.0, 1.0, 2.0],
            &[first, second],
            [
                1.0 + second_slope,
                second_slope,
                0.0,
                0.0,
                0.0,
                0.0,
                0.0,
                0.0,
                0.0,
                0.0,
                0.0,
                0.0,
            ],
        );
        let result = IgesCodec
            .decode(
                &mut Cursor::new(parametric_spline_curve_file_with_parameters(
                    parameters.as_bytes(),
                )),
                &DecodeOptions::default(),
            )
            .unwrap();

        assert_eq!(result.ir().geometry.curves.len(), 1);
        assert_eq!(
            result
                .report()
                .losses
                .iter()
                .filter(|loss| loss.code == IgesLossCode::SplineClaimRecovered.kind())
                .count(),
            usize::from(!decoded)
        );
    }
}

#[test]
fn decode_type_112_h2_compares_curvature_with_arc_length_parameterization() {
    let first = [0.0, 1.0, 0.0, 0.0, 0.0, -2.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0];
    for (second_curvature_coefficient, decoded) in [(4.0, true), (5.0, false)] {
        let second = [
            1.0,
            2.0,
            0.0,
            0.0,
            -1.0,
            0.0,
            second_curvature_coefficient,
            0.0,
            0.0,
            0.0,
            0.0,
            0.0,
        ];
        let parameters = type_112_parameters(
            2,
            &[0.0, 1.0, 2.0],
            &[first, second],
            [
                3.0,
                2.0,
                0.0,
                0.0,
                -1.0 + second_curvature_coefficient,
                2.0 * second_curvature_coefficient,
                second_curvature_coefficient,
                0.0,
                0.0,
                0.0,
                0.0,
                0.0,
            ],
        );
        let result = IgesCodec
            .decode(
                &mut Cursor::new(parametric_spline_curve_file_with_parameters(
                    parameters.as_bytes(),
                )),
                &DecodeOptions::default(),
            )
            .unwrap();

        assert_eq!(result.ir().geometry.curves.len(), 1);
        assert_eq!(
            result
                .report()
                .losses
                .iter()
                .filter(|loss| loss.code == IgesLossCode::SplineClaimRecovered.kind())
                .count(),
            usize::from(!decoded)
        );
    }
}

#[test]
fn decode_keeps_type_112_curve_when_redundant_terminal_block_disagrees() {
    let parameters = type_112_parameters(
        1,
        &[0.0, 1.0],
        &[[0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]],
        [99.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    );
    let result = IgesCodec
        .decode(
            &mut Cursor::new(parametric_spline_curve_file_with_parameters(
                parameters.as_bytes(),
            )),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert_eq!(result.ir().geometry.curves.len(), 1);
    assert!(result.report().losses.iter().any(|loss| {
        loss.code == IgesLossCode::SplineClaimRecovered.kind()
            && loss
                .message
                .contains("terminal derivative block disagrees with the last polynomial")
    }));
}

#[test]
fn decode_rejects_a_degenerate_type_112_segment() {
    let parameters = type_112_parameters(0, &[0.0, 1.0], &[[0.0; 12]], [0.0; 12]);
    let result = IgesCodec
        .decode(
            &mut Cursor::new(parametric_spline_curve_file_with_parameters(
                parameters.as_bytes(),
            )),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert!(result.ir().geometry.curves.is_empty());
    assert_eq!(
        result
            .report()
            .losses
            .iter()
            .filter(|loss| crate::test_support::reports(loss, IgesLossCode::GeometryNotProjected))
            .count(),
        1
    );
}

#[test]
fn coefficient_curve_survives_missing_terminal_and_invalid_claims() {
    let coefficients = "0,1,0,0,0,0,0,0,0,0,1,0";
    for header in ["3,1,3", "2,2,2", "bad,,1", "1E999,7,2"] {
        let parameters = format!("112,{header},1,0,1,{coefficients};");
        let result = IgesCodec
            .decode(
                &mut Cursor::new(parametric_spline_curve_file_with_parameters(
                    parameters.as_bytes(),
                )),
                &DecodeOptions::default(),
            )
            .unwrap();
        assert_eq!(result.ir().geometry.curves.len(), 1, "{header}");
        let Some(SolvedCurveGeometry::Nurbs(curve)) =
            result.ir().geometry.curves[0].geometry.solved()
        else {
            panic!("exact carrier")
        };
        let point = cadmpeg_ir::eval::decode::nurbs_curve_point_at(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            curve,
            0.5,
        )
        .unwrap();
        assert!(point.distance(Point3::new(0.5, 0.0, 0.25)) < 1.0e-12);
        assert!(result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == IgesLossCode::SplineClaimRecovered.kind()));
        assert!(!result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == IgesLossCode::GeometryNotProjected.kind()));
    }
}

#[test]
fn coefficient_surface_survives_only_missing_unused_trailing_placeholders() {
    use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};
    let mut patch = vec!["0"; 48];
    patch[1] = "1";
    patch[20] = "1";
    for padding in [0, 48, 96, 144] {
        let mut fields = vec!["114", "3", "1", "1", "1", "0", "1", "0", "1"];
        fields.extend(&patch);
        fields.extend(std::iter::repeat_n("0", padding));
        let bytes = owned_test_file(&[OwnedTestEntity {
            entity_type: 114,
            form: 0,
            label: "PATCH".into(),
            status: "00000000",
            parameters: format!("{};", fields.join(",")),
        }]);
        let result = IgesCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .unwrap();
        assert_eq!(result.ir().geometry.surfaces.len(), 1, "padding {padding}");
        let Some(SolvedSurfaceGeometry::Nurbs(surface)) =
            result.ir().geometry.surfaces[0].geometry.solved()
        else {
            panic!("exact patch")
        };
        let point = cadmpeg_ir::eval::decode::nurbs_surface_point(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            surface,
            0.25,
            0.75,
        )
        .map(cadmpeg_ir::units::FinitePoint3::get)
        .expect("evaluate the patch interior");
        assert!(
            point.distance(Point3::new(0.25, 0.75, 0.0)) < 1.0e-12,
            "{point:?}"
        );
    }
}

#[test]
fn coefficient_surface_requires_actual_patches_at_their_declared_grid_positions() {
    use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};
    let mut first = vec!["0"; 48];
    first[1] = "1";
    first[20] = "1";
    let mut second = first.clone();
    second[0] = "1";
    for (interior_padding, last_coefficients, recoverable) in
        [(48, 48, true), (0, 48, false), (48, 47, false)]
    {
        let mut fields = vec!["114", "3", "1", "2", "1", "0", "1", "2", "0", "1"];
        fields.extend(&first);
        fields.extend(std::iter::repeat_n("0", interior_padding));
        fields.extend(&second[..last_coefficients]);
        let bytes = owned_test_file(&[OwnedTestEntity {
            entity_type: 114,
            form: 0,
            label: "GRID".into(),
            status: "00000000",
            parameters: format!("{};", fields.join(",")),
        }]);
        let result = IgesCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .unwrap();
        assert_eq!(
            result.ir().geometry.surfaces.len(),
            usize::from(recoverable)
        );
        if recoverable {
            let Some(SolvedSurfaceGeometry::Nurbs(surface)) =
                result.ir().geometry.surfaces[0].geometry.solved()
            else {
                panic!("exact grid")
            };
            assert_eq!(
                cadmpeg_ir::eval::decode::nurbs_surface_point(
                    cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                    surface,
                    1.5,
                    0.75
                )
                .map(cadmpeg_ir::units::FinitePoint3::get),
                Ok(Point3::new(1.5, 0.75, 0.0))
            );
        } else {
            assert!(result
                .report()
                .losses
                .iter()
                .any(|loss| crate::test_support::reports(
                    loss,
                    IgesLossCode::GeometryNotProjected
                )));
        }
    }
}
