// SPDX-License-Identifier: Apache-2.0
use crate::test_support::{
    assert_lossless, assert_valid_model, decode, first_nurbs_curve, mentions, reported_count,
    reports_text, strict_rejection, GLOBAL_V4_0, GLOBAL_V5_0,
};
use cadmpeg_test_support::wire;

use cadmpeg_ir::codec::DecodeOptions;

use crate::loss::IgesLossCode;
use crate::test_support::test_curves_and_surfaces::copious_data_file;
use crate::test_support::test_owned::{
    owned_test_file, owned_test_file_with_global, owned_test_file_with_global_and_line_fonts,
    OwnedTestEntity,
};

#[test]
fn closed_planar_copious_curve_over_the_pair_budget_is_skipped_with_a_loss() {
    let ring = |count| {
        OwnedTestEntity::new(
            106,
            63,
            "RING",
            "00000000",
            crate::test_support::test_curves_and_surfaces::closed_ring_copious_parameters(count),
        )
    };
    // 9² pairs exceed the pass's 80, and the 5² of the second ring fit.
    let result = crate::reader::decode_with_test_limits(
        &owned_test_file(&[ring(9), ring(5)]),
        &DecodeOptions::default(),
        crate::reader::DecodeLimits::with_projection(crate::entities::geometry::ProjectionLimits {
            planar_point_pairs: 80,
            ..crate::entities::geometry::ProjectionLimits::DEFAULT
        }),
    )
    .unwrap();

    let curve_ids: Vec<_> = result
        .ir()
        .geometry
        .curves
        .iter()
        .map(|curve| curve.id.as_str())
        .collect();
    assert!(!curve_ids.contains(&"iges:model:curve#D1"), "{curve_ids:?}");
    assert!(curve_ids.contains(&"iges:model:curve#D3"), "{curve_ids:?}");
    assert!(result.report().losses.iter().any(|loss| {
        crate::test_support::reports(loss, IgesLossCode::GeometryNotProjected)
            && loss.message.contains("9 points")
            && loss.message.contains("MAX_PLANAR_POINT_PAIRS")
    }));
}

#[test]
fn decode_skips_a_copious_tuple_count_over_its_projection_limit() {
    let decoded = decode(copious_data_file(12, b"106,2,1000001;", "00000000"));

    assert!(decoded.ir().geometry.curves.is_empty());
    assert!(reports_text(
        decoded.report(),
        IgesLossCode::GeometryNotProjected,
        "tuple count exceeds 1000000"
    ));
}

#[test]
fn decode_rejects_presentation_copious_forms_without_annotation_use_flag() {
    let globals = [GLOBAL_V4_0, GLOBAL_V5_0];
    for global in globals {
        let result = decode(owned_test_file_with_global(
            &[OwnedTestEntity::new(
                106,
                40,
                "WITNESS",
                "00000000",
                "106,1,3,0,0,0,1,0,2,0;",
            )],
            global,
        ));

        assert!(result.ir().geometry.curves.is_empty());
        assert!(reports_text(
            result.report(),
            IgesLossCode::EntityNotProjected,
            "Type 106 presentation forms require Entity Use Flag 01"
        ));
    }
}

#[test]
fn v4_one_tuple_linear_path_is_projected_as_its_authored_point() {
    let global_v4 = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,6,0;";
    let result = decode(owned_test_file_with_global_and_line_fonts(
        &[OwnedTestEntity::new(
            106,
            11,
            "V4PATH",
            "00000000",
            "106,1,1,0,3,4;",
        )],
        global_v4,
        &[(1, 1)],
    ));

    assert_eq!(result.ir().geometry.points.len(), 1);
    assert_eq!(result.ir().geometry.vertices.len(), 1);
    assert!(result.ir().geometry.curves.is_empty());
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == IgesLossCode::EntityNotProjected.kind()));
    assert!(
        result
            .report()
            .losses
            .iter()
            .all(|loss| loss.code != IgesLossCode::SourceDialectUnverified.kind()),
        "{:#?}",
        result.report()
    );
}

#[test]
fn v5_one_tuple_linear_path_keeps_the_later_minimum() {
    let result = decode(owned_test_file_with_global(
        &[OwnedTestEntity::new(
            106,
            11,
            "V5PATH",
            "00000000",
            "106,1,1,0,3,4;",
        )],
        GLOBAL_V5_0,
    ));

    assert!(result.ir().geometry.points.is_empty());
    assert!(result.ir().geometry.curves.is_empty());
    assert!(reports_text(
        result.report(),
        IgesLossCode::GeometryNotProjected,
        "linear paths require at least 2 tuple(s)"
    ));
}

#[test]
fn decode_preserves_coincident_segments_in_a_copious_linear_path() {
    let result = decode(copious_data_file(
        12,
        b"106,2,4,0,0,0,0,0,0,1,0,0,1,1,0;",
        "00000000",
    ));

    let path = first_nurbs_curve(&result);
    assert_eq!(path.control_points()[0], path.control_points()[1]);
    assert_lossless(&result);
    assert_valid_model(result.ir());
}

#[test]
fn decode_closes_form_63_with_the_global_minimum_resolution() {
    for (gap, decoded) in [("0.000999", true), ("0.001", false), ("0.001001", false)] {
        let parameters = format!("106,1,4,0,0,0,1,0,0,1,{gap},0;");
        let result = decode(copious_data_file(63, parameters.as_bytes(), "00000000"));

        assert_eq!(
            result.ir().geometry.curves.len(),
            usize::from(decoded),
            "{gap}"
        );
        if decoded {
            assert_eq!(
                result.ir().geometry.edges[0]
                    .tolerance
                    .map(cadmpeg_ir::scalar::PositiveLength::get),
                Some(0.001)
            );
            assert_eq!(
                result.ir().geometry.edges[0].ends.as_ref().unwrap().start,
                result.ir().geometry.edges[0].ends.as_ref().unwrap().end
            );
            assert!(result.report().losses.is_empty());
            let validation =
                cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
            assert!(validation.is_ok(), "{:#?}", validation.findings);
        } else {
            // The file's positive field 19 states the coincidence rule the
            // closure breaks.
            assert!(result.report().losses.iter().any(|loss| {
                loss.code == cadmpeg_ir::unknown::part::Cause::Unreadable.kind()
                    && loss
                        .message
                        .contains("endpoints disagree beyond the minimum resolution")
            }));
        }
    }
}

#[test]
fn a_form_63_gap_under_a_zero_minimum_resolution_is_undecoded() {
    // Field 19 is zero, so the file states no coincidence tolerance for the
    // closure to break.
    let global = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.0,1000.0,6Hauthor,3Horg,8,0,0H;";
    let result = decode(owned_test_file_with_global(
        &[OwnedTestEntity::new(
            106,
            63,
            "PATH",
            "00000000",
            "106,1,4,0,0,0,1,0,0,1,0.001,0;",
        )],
        global,
    ));
    assert!(result.ir().geometry.curves.is_empty());
    assert!(
        result.report().losses.iter().any(|loss| {
            loss.code == cadmpeg_ir::unknown::part::Cause::Undecoded.kind()
                && loss
                    .message
                    .contains("endpoints disagree beyond the minimum resolution")
        }),
        "{:#?}",
        result.report().losses
    );
}

#[test]
fn decode_rejects_a_form_63_non_endpoint_duplicate() {
    let result = decode(copious_data_file(
        63,
        b"106,1,5,0,0,0,1,0,1,1,1,0,0,0;",
        "00000000",
    ));

    assert!(result.ir().geometry.curves.is_empty());
    assert!(mentions(result.report(), "coincident non-endpoint points"));
}

#[test]
fn decode_rejects_form_63_self_intersections_without_duplicate_points() {
    for parameters in [
        b"106,1,5,0,0,0,1,1,0,1,1,0,0,0;".as_slice(),
        b"106,1,4,0,0,0,2,0,1,0,0,0;".as_slice(),
    ] {
        let result = decode(copious_data_file(63, parameters, "00000000"));

        assert!(result.ir().geometry.curves.is_empty());
        assert!(reported_count(result.report(), IgesLossCode::GeometryNotProjected) > 0);
    }
}

#[test]
fn decode_rejects_a_copious_interpretation_that_disagrees_with_its_form() {
    let bytes = copious_data_file(11, b"106,2,2,0,0,0,1,0,0;", "00000000");
    let result = decode(bytes.clone());

    assert!(result.ir().geometry.curves.is_empty());
    let loss = result
        .report()
        .losses
        .iter()
        .find(|loss| {
            loss.message
                .contains("interpretation flag disagrees with the entity form")
        })
        .expect("copious-data projection loss");
    crate::test_support::assert_given_up(loss, ("entity", 1));
    let provenance = loss.provenance.as_ref().expect("Directory provenance");
    assert_eq!(wire::field::<String>(&provenance, "format"), "iges");
    assert_eq!(
        bytes[usize::try_from(provenance.offset).expect("test offset fits memory") + 72],
        b'D'
    );
    let transfer = &result.report().transfer_ledger.entries[0];
    assert_eq!(transfer.source, "D1");
    assert_eq!(
        wire::field_or_default::<Option<String>>(&(transfer.outcome), "note").as_deref(),
        Some("native record retained; semantic projection omitted with an attributed loss")
    );
}

#[test]
fn semantic_copious_projection_uses_entity_boundary_before_generic_candidate() {
    let result = decode(owned_test_file(&[
        OwnedTestEntity::new(106, 11, "COPIOUS", "00000000", "106,1,2,0,0,0,1,9,0;"),
        OwnedTestEntity::new(116, 0, "P0", "00000000", "116,0,0,0,0;"),
        OwnedTestEntity::new(116, 0, "P1", "00000000", "116,1,0,0,0;"),
        OwnedTestEntity::new(116, 0, "P2", "00000000", "116,0,1,0,0;"),
        OwnedTestEntity::new(402, 1, "GROUP", "00000000", "402,1,1;"),
    ]));

    assert_eq!(result.ir().geometry.curves.len(), 1);
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains("tuple array is truncated")));

    let native = result.ir().native.namespace_any("iges").unwrap();
    let copious = &native.arenas()["copious_data"][0];
    assert_eq!(copious.fields().unwrap()["declared_tuple_count"], 2);
    assert_eq!(
        copious.fields().unwrap()["tuples"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let entity = native.arenas()["entities"]
        .iter()
        .find(|record| record.fields().unwrap()["directory_sequence"] == 1)
        .expect("copious entity");
    assert!(entity.fields().unwrap()["association_links"]
        .as_array()
        .unwrap()
        .is_empty());
}

#[test]
fn strict_decode_refuses_an_unusable_required_copious_geometry_record() {
    let bytes = copious_data_file(11, b"106,2,2,0,0,0,1,0,0;", "00000000");

    let result = decode(bytes.clone());
    assert!(result.ir().geometry.curves.is_empty());
    assert_eq!(
        crate::test_support::reported_count(result.report(), IgesLossCode::GeometryNotProjected),
        1
    );
    crate::test_support::assert_gives_up(result.report(), &[("entity", 1)]);

    let mut options = DecodeOptions::default();
    options.strictness.pinned = true;
    let rejection = strict_rejection(bytes, &options);
    crate::test_support::assert_given_up(rejection.loss(), ("entity", 1));
}
