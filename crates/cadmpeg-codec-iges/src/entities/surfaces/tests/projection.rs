// SPDX-License-Identifier: Apache-2.0

use crate::loss::IgesLossCode;
use crate::test_support::{
    assert_lossless, assert_valid_model, decode, first_nurbs_surface, mentions, nurbs_surface_at,
    reports_text,
};
use cadmpeg_test_support::edit;

use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::math::Point3;

use crate::test_support::test_drawing_and_trimming::test_surface_domains::alternate_asymmetric_parameter_domain_surface_file;
use crate::test_support::test_drawing_and_trimming::test_surface_domains::asymmetric_parameter_domain_surface_file;
use crate::test_support::test_drawing_and_trimming::test_surface_domains::subrange_nurbs_surface_file;
use crate::test_support::test_owned::{
    owned_test_file, owned_test_file_with_fields, owned_test_file_with_global,
    owned_test_file_with_global_and_line_fonts, DirectoryFields, OwnedTestEntity, FIXTURE_GLOBAL,
};

use crate::test_support::test_surface_fixtures::degree_zero_nurbs_surface_file;
use crate::test_support::test_surface_fixtures::multispan_degree_zero_nurbs_surface_file;
use crate::test_support::test_surface_fixtures::nurbs_surface_file;
use crate::test_support::test_surface_fixtures::offset_cylinder_file;
use crate::test_support::test_surface_fixtures::offset_plane_file;
use crate::test_support::test_surface_fixtures::offset_plane_file_with_indicator;

use super::super::homogeneous_curve_boundary_matches;
use super::type128_surface_with_closure;

#[test]
fn decode_accepts_asymmetric_nurbs_surface_parameter_domains() {
    let result = decode(asymmetric_parameter_domain_surface_file());
    assert_eq!(result.ir().geometry.surfaces.len(), 1);
    assert_lossless(&result);
}

#[test]
fn decode_rejects_permuted_nurbs_surface_parameter_domains() {
    let result = decode(alternate_asymmetric_parameter_domain_surface_file());
    assert!(result.ir().geometry.surfaces.is_empty());
    assert!(mentions(result.report(), "u parameter range"));
}

#[test]
fn decode_retains_nurbs_surface_parameter_subranges() {
    let result = decode(subrange_nurbs_surface_file());

    let procedural = result
        .ir()
        .geometry
        .procedural_surfaces
        .iter()
        .find(|surface| {
            result
                .ir()
                .geometry
                .procedural_surface_owner(&surface.id)
                .map(SurfaceId::as_str)
                == Some("iges:model:surface#D1")
        })
        .expect("Type 128 parameter-domain record");
    assert_eq!(
        procedural
            .record_bounds()
            .map(cadmpeg_ir::geometry::RecordBounds::get),
        Some([Some(0.2), Some(0.8), Some(-1.0), Some(1.0)])
    );
    let cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Exact(
        definition_payload,
    ) = procedural.definition()
    else {
        panic!("expected exact Type 128 construction")
    };
    let ranges = definition_payload
        .parameter_ranges()
        .expect("expected exact Type 128 construction");

    assert_eq!(
        cadmpeg_ir::scalar::FiniteReal::raw_grid(ranges),
        [[0.2, 0.8], [-1.0, 1.0]]
    );
    assert!(
        result.report().losses.is_empty(),
        "{:#?}",
        result.report().losses
    );
    let validation = cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn decode_solves_signed_analytic_offset_surfaces() {
    for (indicator_z, expected_z) in [(1.0, 2.0), (-1.0, -2.0)] {
        let result = decode(offset_plane_file(indicator_z, 2.0));

        let offset = result
            .ir()
            .geometry
            .surfaces
            .iter()
            .find(|surface| surface.id.as_str() == "iges:model:surface#D3")
            .unwrap();
        let SolvedSurfaceGeometry::Plane(plane_surface) = *offset
            .geometry
            .solved_cache()
            .expect("solved offset carrier")
        else {
            panic!("expected an exact plane offset carrier");
        };
        let origin = plane_surface.origin().get();
        assert_eq!(origin, cadmpeg_ir::math::Point3::new(0.0, 0.0, expected_z));
        assert_eq!(result.ir().geometry.procedural_surfaces.len(), 1);
        let cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Offset(
            definition_payload,
        ) = result.ir().geometry.procedural_surfaces[0].definition()
        else {
            panic!("expected an offset dependency");
        };
        let distance = definition_payload.distance();
        assert_eq!(distance.get(), expected_z);
        assert!(result.report().losses.is_empty());
        let validation =
            cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
        assert!(validation.is_ok(), "{:#?}", validation.findings);
    }
}

#[test]
fn decode_uses_the_cylinder_normal_at_the_designated_parameters() {
    for (indicator_x, expected_radius) in [(1.0, 12.0), (-1.0, 8.0)] {
        let result = decode(offset_cylinder_file(indicator_x));
        let surface = result
            .ir()
            .geometry
            .surfaces
            .iter()
            .find(|surface| surface.id.as_str() == "iges:model:surface#D7")
            .expect("offset cylinder");
        let SolvedSurfaceGeometry::Cylinder(cylinder_surface) = *surface
            .geometry
            .solved_cache()
            .expect("solved offset cylinder")
        else {
            panic!("expected cylindrical offset carrier")
        };
        let radius = cylinder_surface.radius().get();
        assert_eq!(radius, expected_radius);
        assert_lossless(&result);
        assert_valid_model(result.ir());
    }
}

/// The support of the second offset is the first offset, 2 outside a cylinder
/// of radius 10. The second one lies 5 inside it.
#[test]
fn decode_solves_an_offset_of_an_offset_surface() {
    let result = decode(owned_test_file(&[
        OwnedTestEntity::new(116, 0, "ORIGIN", "00010000", "116,0,0,0,0;"),
        OwnedTestEntity::new(123, 0, "AXIS", "00010000", "123,0,0,1;"),
        OwnedTestEntity::new(192, 0, "CYLINDER", "00010000", "192,1,3,10;"),
        OwnedTestEntity::new(140, 0, "OUTER", "00010000", "140,1,0,0,2,5;"),
        OwnedTestEntity::new(140, 0, "INNER", "00000000", "140,-1,0,0,5,7;"),
    ]));
    let geometry = &result.ir().geometry;
    let surface = geometry
        .surfaces
        .iter()
        .find(|surface| surface.id.as_str() == "iges:model:surface#D9")
        .expect("the offset of the offset");
    let Some(SolvedSurfaceGeometry::Cylinder(cylinder)) = surface.geometry.solved_cache() else {
        panic!("{:?}", surface.geometry);
    };
    assert_eq!(cylinder.radius().get(), 7.0);
    let offset = geometry
        .procedural_surfaces
        .iter()
        .find(|row| geometry.procedural_surface_owner(&row.id) == Some(&surface.id))
        .expect("the construction of the offset");
    let ProceduralSurfaceDefinition::Offset(offset) = offset.definition() else {
        panic!("{:?}", offset.definition());
    };
    assert_eq!(offset.support().as_str(), "iges:model:surface#D7");
    assert_eq!(offset.distance().get(), -5.0);
    assert_lossless(&result);
    assert_valid_model(result.ir());
}

#[test]
fn decode_applies_declared_real_significance_to_offset_surface_indicators() {
    for (components, decoded) in [
        (("0", "0", ".9999995"), true),
        (("0", "0", ".99999949"), false),
        (("0", "0", ".9999999D0"), false),
    ] {
        let result = decode(offset_plane_file_with_indicator(
            components.0,
            components.1,
            components.2,
            2.0,
        ));

        let offset = result
            .ir()
            .geometry
            .surfaces
            .iter()
            .any(|surface| surface.id.as_str() == "iges:model:surface#D3");
        assert_eq!(offset, decoded, "{components:?}");
        if !decoded {
            assert!(result.report().losses.iter().any(|loss| {
                loss.message
                    .contains("offset indicator is not a unit vector")
                    || loss.message.contains("not the support normal")
            }));
        }
    }
}

#[test]
fn decode_rejects_a_unit_offset_indicator_that_is_not_the_designated_normal() {
    let result = decode(offset_plane_file_with_indicator(".6", ".8", "0", 2.0));

    assert!(result
        .ir()
        .geometry
        .surfaces
        .iter()
        .all(|surface| surface.id.as_str() != "iges:model:surface#D3"));
    assert!(mentions(result.report(), "not the support normal"));
}

#[test]
fn decode_projects_a_bspline_surface_with_u_major_control_order() {
    let result = decode(nurbs_surface_file());

    let nurbs = first_nurbs_surface(&result);
    assert_eq!((nurbs.u_degree(), nurbs.v_degree()), (1, 1));
    assert_eq!((nurbs.u_count(), nurbs.v_count()), (2, 2));
    assert_eq!(
        nurbs.poles(),
        [
            cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
            cadmpeg_ir::math::Point3::new(0.0, 1.0, 0.0),
            cadmpeg_ir::math::Point3::new(1.0, 0.0, 0.0),
            cadmpeg_ir::math::Point3::new(1.0, 1.0, 0.0),
        ]
    );
    assert_eq!(
        nurbs_surface_at(nurbs, 0.25, 0.75),
        Ok(cadmpeg_ir::math::Point3::new(0.25, 0.75, 0.0))
    );
    assert_lossless(&result);
    assert_valid_model(result.ir());
}

#[test]
fn decode_projects_a_degree_zero_bspline_surface() {
    let result = decode(degree_zero_nurbs_surface_file());

    let surface = first_nurbs_surface(&result);
    assert_eq!((surface.u_degree(), surface.v_degree()), (0, 0));
    assert_eq!((surface.u_count(), surface.v_count()), (1, 1));
    assert_eq!(surface.u_knots().as_slice(), [0.0, 1.0]);
    assert_eq!(surface.v_knots().as_slice(), [0.0, 1.0]);
    assert_eq!(
        nurbs_surface_at(surface, 0.25, 0.75),
        Ok(Point3::new(1.0, 2.0, 3.0))
    );
    assert_lossless(&result);
    assert_valid_model(result.ir());
}

#[test]
fn decode_projects_multispan_degree_zero_bspline_surface() {
    let result = decode(multispan_degree_zero_nurbs_surface_file());

    let surface = first_nurbs_surface(&result);
    assert_eq!((surface.u_degree(), surface.v_degree()), (0, 0));
    assert_eq!((surface.u_count(), surface.v_count()), (2, 1));
    assert_eq!(
        nurbs_surface_at(surface, 0.5, 0.5),
        Ok(Point3::new(1.0, 2.0, 3.0))
    );
    assert_eq!(
        nurbs_surface_at(surface, 1.5, 0.5),
        Ok(Point3::new(4.0, 5.0, 6.0))
    );
    assert_lossless(&result);
    assert_valid_model(result.ir());
}

#[test]
fn decode_recovers_type128_closure_claims_in_iges_4_and_5_0() {
    for global in [
        b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H900101.000000,0.001,1000.0,6Hauthor,3Horg,6,0;".as_slice(),
        b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H900101.000000,0.001,1000.0,6Hauthor,3Horg,8,0,0H;".as_slice(),
    ] {
        let invalid = decode(type128_surface_with_closure(
                    global,
                    1,
                    0,
                    "0,0,0,1,0,0,0,1,0,1,0,0",
                ));
        assert_eq!(invalid.ir().geometry.surfaces.len(), 1);
        assert!(invalid
            .report()
            .losses
            .iter()
            .any(|loss| loss.message.contains("U-closed surface flag")));

        for (closed_u, closed_v, poles) in [
            (1, 0, "0,0,0,0,0,0,0,1,0,0,1,0"),
            (0, 1, "0,0,0,1,0,0,0,0,0,1,0,0"),
        ] {
            let valid = decode(type128_surface_with_closure(
                        global, closed_u, closed_v, poles,
                    ));
            assert_eq!(valid.ir().geometry.surfaces.len(), 1);
            assert!(!valid
                .report()
                .losses
                .iter()
                .any(|loss| loss.message.contains("closed surface")));
        }
    }
}

#[test]
fn rational_boundary_comparison_accepts_projectively_scaled_curves() {
    ({
        let first = NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
            Some(vec![1.0, 1.0]),
            false,
        )
        .expect("valid rational boundary");
        let mut scaled = first.clone();
        let scaled_poles = cadmpeg_ir::geometry::nurbs::NurbsPoles3::from_lanes(
            scaled.pole_rows().raw_points(),
            Some(vec![2.0; scaled.pole_count()]),
        )
        .unwrap();
        {
            let replacement = scaled_poles;
            edit::replace(&mut scaled, |previous| {
                cadmpeg_ir::geometry::nurbs::NurbsCurve::new(
                    previous.degree(),
                    previous.knots().to_vec(),
                    replacement,
                    previous.periodic(),
                )
            })
        }
        .unwrap();
        assert_eq!(
            homogeneous_curve_boundary_matches(&first, &scaled, [0.0, 1.0], 0.0,),
            Some(true)
        );
        scaled
            .try_map_control_points(|index, point| {
                let mut point = point.get();
                if index == 1 {
                    point.x = 1.1;
                }
                cadmpeg_ir::units::FinitePoint3::new(point).ok_or_else(|| {
                    cadmpeg_ir::geometry::nurbs::NurbsError::Structure(
                        "control_points contains a non-finite point".into(),
                    )
                })
            })
            .unwrap();
        assert_eq!(
            homogeneous_curve_boundary_matches(&first, &scaled, [0.0, 1.0], 0.0,),
            Some(false)
        );
    });
}

#[test]
fn decode_applies_rational_surface_weight_declaration_in_iges_4_and_5_0() {
    for global in [
        b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H900101.000000,0.001,1000.0,6Hauthor,3Horg,6,0;".as_slice(),
        b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H900101.000000,0.001,1000.0,6Hauthor,3Horg,8,0,0H;".as_slice(),
    ] {
        for (weights, projected, expected_message) in [
            (
                "1,1,1,1",
                false,
                "rational surface has equal weights but PROP3 declares rational",
            ),
            ("1,0.99,1,1", true, ""),
        ] {
            let parameters = format!(
                "128,1,1,1,1,0,0,0,0,0,0,0,1,1,0,0,1,1,{weights},0,0,0,1,0,0,1,0,1,1,0,1,0,1,0,1;"
            );
            let result = decode(owned_test_file_with_global_and_line_fonts(
                        &[OwnedTestEntity::new(128, 0, "SURFACE", "00000000", parameters)],
                        global,
                        &[(1, 1)],
                    ));

            assert_eq!(result.ir().geometry.surfaces.len(), 1);
            if projected {
                let Some(SolvedSurfaceGeometry::Nurbs(surface)) =
                    result.ir().geometry.surfaces[0].geometry.solved()
                else {
                    panic!("expected a NURBS surface carrier");
                };
                assert_eq!(
                    surface.pole_grid().weights().map(|rows| rows.concat()),
                    Some(vec![1.0, 1.0, 0.99, 1.0])
                );
            } else {
                assert!(result
                    .report()
                    .losses
                    .iter()
                    .any(|loss| loss.message.contains(expected_message)));
            }
        }
    }
}

#[test]
fn a_ruled_weight_lane_shorter_than_its_pole_lane_reaches_the_codec_error() {
    let rail = NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
        None,
        false,
    )
    .expect("valid rail");
    let weight = cadmpeg_ir::scalar::NonZeroReal::try_from(0.5).expect("nonzero weight");
    let error = super::super::same_basis_ruled_surface(&rail, &rail, &[weight])
        .expect_err("a weight lane one shorter than the pole lane is refused");
    let reported = error;
    let CodecError::Malformed(message) = &reported else {
        panic!("expected a malformed refusal, got {reported:?}");
    };
    assert!(
        message.contains("pole(s) against"),
        "the refusal states both lane counts: {message}"
    );
}

#[test]
fn numerical_audit_similarity_orientation_survives_uniform_scale() {
    for scale in [f64::from_bits(1), 1.0e-110, 1.0, 1.0e110, f64::MAX] {
        for orientation in [-1.0, 1.0] {
            let transform = cadmpeg_ir::transform::Transform::affine([
                [scale * orientation, 0.0, 0.0, 0.0],
                [0.0, scale, 0.0, 0.0],
                [0.0, 0.0, scale, 0.0],
            ])
            .unwrap();
            assert_eq!(
                super::super::similarity_orientation(transform),
                Some(orientation)
            );
        }
    }
    let skew = cadmpeg_ir::transform::Transform::affine([
        [1.0e110, 1.0e110, 0.0, 0.0],
        [0.0, 1.0e110, 0.0, 0.0],
        [0.0, 0.0, 1.0e110, 0.0],
    ])
    .unwrap();
    assert_eq!(super::super::similarity_orientation(skew), None);
}

#[test]
fn numerical_followup_closure_uses_every_span_control_and_weight_scale() {
    ({
        let knots = vec![0., 0., 0., 1., 1., 1., 2., 2., 2.];
        let first = (0..6)
            .map(|i| Point3::new(f64::from(i), 0., 0.))
            .collect::<Vec<_>>();
        let mut second = first.clone();
        second[5].y = 4.;
        let a = NurbsCurve::from_lanes(2, knots.clone(), first, None, false).unwrap();
        let b = NurbsCurve::from_lanes(2, knots, second, None, false).unwrap();
        assert_eq!(
            homogeneous_curve_boundary_matches(&a, &b, [0., 2.], 0.,),
            Some(false)
        );
        for weight in [1., 1e-200, 1e200] {
            let a = NurbsCurve::from_lanes(
                1,
                vec![0., 0., 1., 1.],
                vec![Point3::new(0., 0., 0.), Point3::new(1., 0., 0.)],
                Some(vec![weight; 2]),
                false,
            )
            .unwrap();
            let b = NurbsCurve::from_lanes(
                1,
                vec![0., 0., 1., 1.],
                vec![Point3::new(0., 2., 0.), Point3::new(1., 2., 0.)],
                Some(vec![weight; 2]),
                false,
            )
            .unwrap();
            assert_eq!(
                homogeneous_curve_boundary_matches(&a, &b, [0., 1.], 0.001,),
                Some(false)
            );
            assert_eq!(
                homogeneous_curve_boundary_matches(&a, &a, [0., 1.], 0.,),
                Some(true)
            );
        }
    });
}

#[test]
fn numerical_followup_ruled_rails_align_across_overflowing_knot_domains() {
    ({
        use cadmpeg_ir::geometry::nurbs::NurbsCurve;
        use cadmpeg_ir::math::Point3;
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
        let pairs = super::super::aligned_homogeneous_spans(&first, &second).unwrap();
        assert_eq!(pairs.len(), 2);
        for (index, (a, b)) in pairs.into_iter().enumerate() {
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
    });
}

#[test]
fn a_pole_that_overflows_gives_up_only_its_surface() {
    let global = String::from_utf8(FIXTURE_GLOBAL.to_vec())
        .unwrap()
        .replace("1.0,2,2HMM", "1.0,1,4HINCH");
    let result = decode(owned_test_file_with_global(
        &[
            OwnedTestEntity::new(108, 0, "PLANE", "00000000", "108,0,0,1,0,0,0,0,0,0;"),
            OwnedTestEntity::new(
                128,
                0,
                "SURFACE",
                "00000000",
                "128,1,1,1,1,0,0,1,0,0,0,0,1,1,0,0,1,1,1,1,1,1,0,0,0,1D308,0,0,0,1,0,1,1,0,0,1,0,1;",
            ),
        ],
        global.as_bytes(),
    ));

    let surfaces = &result.ir().geometry.surfaces;
    assert_eq!(surfaces.len(), 1);
    assert_eq!(surfaces[0].id.as_str(), "iges:model:surface#D1");
    assert!(reports_text(
        result.report(),
        IgesLossCode::GeometryNotProjected,
        "non-finite surface pole"
    ));
    crate::test_support::assert_gives_up(result.report(), &[("entity", 3)]);
}

/// The placement moves the plane origin, the revolution poles and the
/// revolution axis past the largest finite coordinate.
#[test]
fn a_placement_that_overflows_gives_up_only_its_surface() {
    let result = decode(owned_test_file_with_fields(
        &[
            OwnedTestEntity::new(108, 0, "PLANE", "00000000", "108,1,0,0,1D308,0,0,0,0,0;"),
            OwnedTestEntity::new(120, 0, "LINEREV", "00000000", "120,7,9,0,1;"),
            OwnedTestEntity::new(
                124,
                0,
                "FAR",
                "00010000",
                "124,1,0,0,1.7D308,0,1,0,0,0,0,1,0;",
            ),
            OwnedTestEntity::new(110, 0, "AXIS", "00010000", "110,1D308,0,0,1D308,0,1;"),
            OwnedTestEntity::new(110, 0, "LINE", "00010000", "110,1D308,1,0,1D308,2,0;"),
            OwnedTestEntity::new(
                104,
                2,
                "HYPERBOL",
                "00010000",
                "104,0.25,0,-0.1111111111111111,0,0,-1,0,2,0,3.086161269630487,3.525603580931404;",
            ),
            OwnedTestEntity::new(120, 0, "HYPERREV", "00000000", "120,7,11,0,1;"),
            OwnedTestEntity::new(108, 0, "KEPT", "00000000", "108,0,0,1,0,0,0,0,0,0;"),
        ],
        FIXTURE_GLOBAL,
        DirectoryFields {
            transforms: &[(1, 5), (3, 5), (13, 5)],
            ..DirectoryFields::default()
        },
    ));

    let surfaces = &result.ir().geometry.surfaces;
    assert_eq!(surfaces.len(), 1, "{surfaces:#?}");
    assert_eq!(surfaces[0].id.as_str(), "iges:model:surface#D15");
    crate::test_support::assert_gives_up(
        result.report(),
        &[("entity", 1), ("entity", 3), ("entity", 13)],
    );
}
