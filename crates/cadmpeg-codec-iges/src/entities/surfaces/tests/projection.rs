// SPDX-License-Identifier: Apache-2.0

use crate::loss::IgesLossCode;
use crate::test_support::{
    assert_lossless, assert_valid_model, decode, first_nurbs_surface, mentions, nurbs_surface_at,
    reports_text,
};
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::math::Point3;

use crate::test_support::test_drawing_and_trimming::test_surface_domains::alternate_asymmetric_parameter_domain_surface_file;
use crate::test_support::test_drawing_and_trimming::test_surface_domains::subrange_nurbs_surface_file;
use crate::test_support::test_owned::{
    owned_test_file, owned_test_file_with_fields, owned_test_file_with_global,
    owned_test_file_with_global_and_line_fonts, DirectoryFields, OwnedTestEntity, FIXTURE_GLOBAL,
};
use crate::test_support::test_surface_fixtures::multispan_degree_zero_nurbs_surface_file;
use crate::test_support::test_surface_fixtures::offset_cylinder_file;
use crate::test_support::test_surface_fixtures::offset_plane_file_with_indicator;

use super::super::homogeneous_curve_boundary_matches;
use super::type128_surface_with_closure;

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
    let validation =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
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
    for (component, assumed) in [
        (".9999995", false),
        (".99999949", true),
        (".9999999D0", true),
    ] {
        let result = decode(offset_plane_file_with_indicator("0", "0", component, 2.0));

        assert!(result
            .ir()
            .geometry
            .surfaces
            .iter()
            .any(|surface| surface.id.as_str() == "iges:model:surface#D3"));
        assert_eq!(
            result
                .report()
                .losses
                .iter()
                .any(|loss| loss.code == IgesLossCode::OffsetSideAssumed.kind()),
            assumed,
            "{component}"
        );
    }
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

#[test]
fn transformed_line_revolution_and_extrusion_keep_placed_nurbs_parameter_bounds() {
    // Transformed Type 120 with a Line generatrix of length 7.75 and Type 144 pcurve on u in [0, 1]
    let rev_bytes = owned_test_file_with_fields(
        &[
            // D1: Transform (90 deg rotation around X + translation)
            OwnedTestEntity::new(
                124,
                0,
                "XFORM",
                "00010000",
                "124,1,0,0,10,0,0,-1,20,0,1,0,30;",
            ),
            // D3: Axis along +Z
            OwnedTestEntity::new(110, 0, "AXIS", "00010000", "110,0,0,0,0,0,1;"),
            // D5: Generatrix line of length 7.75 at x=5
            OwnedTestEntity::new(110, 0, "GEN", "00010000", "110,5,0,0,5,0,7.75;"),
            // D7: Transformed Type 120 from v=0 to v=1
            OwnedTestEntity::new(120, 0, "REV", "00010000", "120,3,5,0,1;"),
            // D9..D15: Closed pcurve box on [0, 1] x [0, 1]
            OwnedTestEntity::new(110, 0, "P1", "00010500", "110,0,0,0,1,0,0;"),
            OwnedTestEntity::new(110, 0, "P2", "00010500", "110,1,0,0,1,1,0;"),
            OwnedTestEntity::new(110, 0, "P3", "00010500", "110,1,1,0,0,1,0;"),
            OwnedTestEntity::new(110, 0, "P4", "00010500", "110,0,1,0,0,0,0;"),
            OwnedTestEntity::new(102, 0, "PC", "00010500", "102,4,9,11,13,15;"),
            OwnedTestEntity::new(142, 0, "ONS", "00010000", "142,1,7,17,0,1;"),
            OwnedTestEntity::new(144, 0, "TRM", "00000000", "144,7,1,0,19;"),
        ],
        FIXTURE_GLOBAL,
        DirectoryFields {
            transforms: &[(7, 1)],
            ..DirectoryFields::default()
        },
    );
    let rev = decode(rev_bytes);
    assert_eq!(
        rev.ir().geometry.faces.len(),
        1,
        "losses={:#?}",
        rev.report().losses
    );
    assert!(
        rev.report().losses.is_empty(),
        "losses={:#?}",
        rev.report().losses
    );
    let validation =
        cadmpeg_check::validate::validate_neutral(rev.ir()).expect("validate neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);

    // Transformed Type 122 with a Line directrix of length 7.75 and Type 144 pcurve on u in [0, 1]
    let ext_bytes = owned_test_file_with_fields(
        &[
            OwnedTestEntity::new(
                124,
                0,
                "XFORM",
                "00010000",
                "124,1,0,0,10,0,0,-1,20,0,1,0,30;",
            ),
            OwnedTestEntity::new(110, 0, "DIR", "00010000", "110,0,0,0,7.75,0,0;"),
            OwnedTestEntity::new(122, 0, "EXT", "00010000", "122,3,0,5,0;"),
            OwnedTestEntity::new(110, 0, "P1", "00010500", "110,0,0,0,1,0,0;"),
            OwnedTestEntity::new(110, 0, "P2", "00010500", "110,1,0,0,1,1,0;"),
            OwnedTestEntity::new(110, 0, "P3", "00010500", "110,1,1,0,0,1,0;"),
            OwnedTestEntity::new(110, 0, "P4", "00010500", "110,0,1,0,0,0,0;"),
            OwnedTestEntity::new(102, 0, "PC", "00010500", "102,4,7,9,11,13;"),
            OwnedTestEntity::new(142, 0, "ONS", "00010000", "142,1,5,15,0,1;"),
            OwnedTestEntity::new(144, 0, "TRM", "00000000", "144,5,1,0,17;"),
        ],
        FIXTURE_GLOBAL,
        DirectoryFields {
            transforms: &[(5, 1)],
            ..DirectoryFields::default()
        },
    );
    let ext = decode(ext_bytes);
    assert_eq!(
        ext.ir().geometry.faces.len(),
        1,
        "losses={:#?}",
        ext.report().losses
    );
    assert!(
        ext.report().losses.is_empty(),
        "losses={:#?}",
        ext.report().losses
    );
    let validation =
        cadmpeg_check::validate::validate_neutral(ext.ir()).expect("validate neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn ruled_surface_joins_reversed_composite_rail_within_file_resolution() {
    let build = |gap: &str| {
        owned_test_file_with_global(
            &[
                OwnedTestEntity::new(110, 0, "A1", "00010000", "110,0,0,0,1,0,0;"),
                OwnedTestEntity::new(110, 0, "A2", "00010000", format!("110,2,{gap},0,1,{gap},0;")),
                OwnedTestEntity::new(102, 0, "RAIL1", "00010000", "102,2,1,3;"),
                OwnedTestEntity::new(110, 0, "RAIL2", "00010000", "110,0,0,1,2,0,1;"),
                OwnedTestEntity::new(118, 1, "RULED", "00000000", "118,5,7,0,0;"),
            ],
            b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,7Hproduct,1.0,2,2HMM,1,1.0,13H260714.000000,0.0001,1000.0,6Hauthor,3Horg,11,0;",
        )
    };
    let exact = decode(build("0"));
    assert_eq!(
        exact.ir().geometry.surfaces.len(),
        1,
        "losses={:#?}",
        exact.report().losses
    );

    let within = decode(build("0.000001"));
    assert_eq!(
        within.ir().geometry.surfaces.len(),
        1,
        "losses={:#?}",
        within.report().losses
    );
}

#[test]
fn decode_clamps_type128_parameter_range_by_combined_uncertainty() {
    let global = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,7Hproduct,1.0,2,2HMM,1,1.0,15H20260714.000000,0.00000001,1000.0,6Hauthor,3Horg,11,0,15H20260714.000000;";
    for (u_start, expect_extended) in [("0.1234562", false), ("0.1234555", true)] {
        let parameters = format!(
            "128,1,1,1,1,0,0,1,0,0,0.123457,0.123457,1,1,0,0,1,1,1,1,1,1,0,0,0,1,0,0,0,1,0,1,1,0,{u_start},1,0,1;"
        );
        let result = decode(owned_test_file_with_global(
            &[OwnedTestEntity::new(128, 0, "SURF", "00000000", parameters)],
            global,
        ));
        assert_eq!(
            result.ir().geometry.surfaces.len(),
            1,
            "{u_start}: losses={:#?}",
            result.report().losses
        );
        let extended = result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == IgesLossCode::SplineDomainExtended.kind());
        assert_eq!(
            extended,
            expect_extended,
            "{u_start}: losses={:#?}",
            result.report().losses
        );
    }
}

#[test]
fn decode_recognizes_high_precision_type128_rational_weight_claim() {
    let global = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,7Hproduct,1.0,2,2HMM,1,1.0,15H20260714.000000,0.001,1000.0,6Hauthor,3Horg,11,0,15H20260714.000000;";
    for (weights, expect_loss) in [
        ("1.00000339027301,0.999998869909,1.,1.", false),
        ("1.,0.999999999999998,1.,1.", true),
    ] {
        let parameters = format!(
            "128,1,1,1,1,0,0,0,0,0,0,0,1,1,0,0,1,1,{weights},0,0,0,1,0,0,1,0,1,1,0,1,0,1,0,1;"
        );
        let result = decode(owned_test_file_with_global(
            &[OwnedTestEntity::new(128, 0, "SURF", "00000000", parameters)],
            global,
        ));
        assert_eq!(result.ir().geometry.surfaces.len(), 1, "{weights}");
        let claimed = result.report().losses.iter().any(|loss| {
            loss.code == IgesLossCode::SplineClaimRecovered.kind() && loss.message.contains("PROP3")
        });
        assert_eq!(
            claimed,
            expect_loss,
            "{weights}: losses={:#?}",
            result.report().losses
        );
    }
}
