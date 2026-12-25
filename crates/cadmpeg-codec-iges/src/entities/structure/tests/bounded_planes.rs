// SPDX-License-Identifier: Apache-2.0

use crate::loss::IgesLossCode;
use crate::test_support::decode;
use crate::test_support::test_lookups::{face_by_id, first_coedge, first_loop, loop_role};
use crate::test_support::test_owned::{
    owned_test_file_with_global_and_line_fonts, OwnedTestEntity,
};
use crate::test_support::test_surface_fixtures::bounded_plane_entity_file;

const GLOBAL_V4: &[u8] = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,7Hproduct,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,6,0;";
const GLOBAL_V5_0: &[u8] = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,8,0,0H;";

fn has_entity_projection_loss(result: &cadmpeg_ir::codec::DecodeResult) -> bool {
    result.report().losses.iter().any(|loss| {
        crate::test_support::reports(loss, IgesLossCode::EntityNotProjected)
            || crate::test_support::reports(loss, IgesLossCode::GeometryNotProjected)
    })
}

#[test]
fn bounded_plane_builds_a_sheet_face_in_v4_and_v5() {
    for (expected_version, global) in [("4.0", GLOBAL_V4), ("5.0", GLOBAL_V5_0)] {
        let result = decode(bounded_plane_entity_file(global, 100, "100,0,0,0,1,0,1,0;"));

        assert_eq!(
            result.report().dialects().unwrap().primary().declared()["effective_version"],
            expected_version
        );
        let face = face_by_id(result.ir(), "iges:model:face#bounded-plane-D1");
        assert_eq!(face.surface.as_str(), "iges:model:surface#D1");
        assert_eq!(face.loops.stated().count(), 1);
        let loop_ = first_loop(result.ir(), face);
        assert_eq!(
            loop_role(result.ir(), loop_),
            cadmpeg_ir::topology::LoopBoundaryRole::Outer
        );
        assert_eq!(loop_.coedges().len(), 1);
        let coedge = first_coedge(result.ir(), loop_);
        assert_eq!(coedge.edge.as_str(), "iges:model:edge#bounded-plane-D1");
        assert!(!has_entity_projection_loss(&result), "{expected_version}");
        let validation =
            cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
        assert!(
            validation.is_ok(),
            "{expected_version}: {:#?}",
            validation.findings
        );
    }
}

#[test]
fn bounded_plane_requires_a_closed_boundary_curve() {
    let result = decode(bounded_plane_entity_file(
        GLOBAL_V5_0,
        110,
        "110,0,0,0,1,0,0;",
    ));

    assert!(result
        .ir()
        .geometry
        .surfaces
        .iter()
        .any(|surface| surface.id.as_str() == "iges:model:surface#D1"));
    assert!(result.ir().geometry.faces.is_empty());
    assert!(has_entity_projection_loss(&result));
}

#[test]
fn a_rejected_bounded_plane_face_gives_up_no_decoded_plane() {
    // The surface pass decodes the plane carrier; the structure pass rejects
    // its face.
    let result = decode(bounded_plane_entity_file(
        GLOBAL_V5_0,
        110,
        "110,0,0,0,1,0,0;",
    ));

    assert!(result
        .ir()
        .geometry
        .surfaces
        .iter()
        .any(|surface| surface.id.as_str() == "iges:model:surface#D1"));
    assert!(result.report().losses.iter().any(|loss| {
        crate::test_support::reports(loss, IgesLossCode::EntityNotProjected)
            && loss
                .message
                .starts_with("record iges:model:face#bounded-plane-D1 ")
    }));
    assert!(
        !result.report().losses.iter().any(|loss| {
            cadmpeg_ir::unknown::part::gives_up(&loss.code)
                && loss.message.starts_with("part entity \"D1\" ")
        }),
        "{:#?}",
        result.report().losses
    );
}

#[test]
fn bounded_plane_requires_the_boundary_curve_to_lie_in_the_plane() {
    let result = decode(bounded_plane_entity_file(
        GLOBAL_V5_0,
        100,
        "100,1,0,0,1,0,1,0;",
    ));

    assert!(result.ir().geometry.faces.is_empty());
    assert!(has_entity_projection_loss(&result));
}

#[test]
fn bounded_plane_accepts_a_simple_piecewise_linear_nurbs_boundary() {
    let result = decode(bounded_plane_entity_file(
        GLOBAL_V5_0,
        126,
        "126,4,1,1,1,1,0,0,0,1,2,3,4,4,1,1,1,1,1,0,0,0,1,0,0,1,1,0,0,1,0,0,0,0,0,4,0,0,1;",
    ));

    let face = result
        .ir()
        .geometry
        .faces
        .iter()
        .find(|face| face.id.as_str() == "iges:model:face#bounded-plane-D1")
        .expect("piecewise-linear NURBS boundary face");
    assert_eq!(face.loops.stated().count(), 1);
    assert!(
        !has_entity_projection_loss(&result),
        "{:#?}",
        result.report().losses
    );
    let validation = cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn bounded_plane_rejects_a_self_intersecting_piecewise_linear_nurbs_boundary() {
    let result = decode(bounded_plane_entity_file(
        GLOBAL_V5_0,
        126,
        "126,4,1,1,1,1,0,0,0,1,2,3,4,4,1,1,1,1,1,0,0,0,1,1,0,0,1,0,1,0,0,0,0,0,0,4,0,0,1;",
    ));

    assert!(result.ir().geometry.faces.is_empty());
    assert!(has_entity_projection_loss(&result));
}

#[test]
fn bounded_plane_over_the_pair_budget_is_skipped_with_a_loss() {
    // The 9 ring points need 9² pairs, over the pass's 80.
    let result = crate::reader::decode_with_test_limits(
        &bounded_plane_entity_file(
            GLOBAL_V5_0,
            126,
            &crate::test_support::test_curves_and_surfaces::closed_ring_linear_nurbs_parameters(9),
        ),
        &cadmpeg_ir::codec::DecodeOptions::default(),
        crate::reader::DecodeLimits::with_projection(crate::entities::geometry::ProjectionLimits {
            planar_point_pairs: 80,
            ..crate::entities::geometry::ProjectionLimits::DEFAULT
        }),
    )
    .unwrap();

    assert!(result.ir().geometry.faces.is_empty());
    assert!(
        result.report().losses.iter().any(|loss| {
            crate::test_support::reports(loss, IgesLossCode::EntityNotProjected)
                && loss.message.contains("MAX_PLANAR_POINT_PAIRS")
        }),
        "{:#?}",
        result.report().losses
    );
}

#[test]
fn bounded_plane_rejects_a_discontinuous_piecewise_linear_nurbs_boundary() {
    let result = decode(bounded_plane_entity_file(
        GLOBAL_V5_0,
        126,
        "126,4,1,1,1,1,0,0,0,1,1,1,2,2,1,1,1,1,1,0,0,0,1,0,0,1,1,0,0,1,0,0,0,0,0,2,0,0,1;",
    ));

    assert!(result.ir().geometry.faces.is_empty());
    assert!(has_entity_projection_loss(&result));
}

#[test]
fn bounded_plane_accepts_a_simple_composite_line_boundary() {
    let result = decode(owned_test_file_with_global_and_line_fonts(
        &[
            OwnedTestEntity::new(108, 1, "PLANE", "00010000", "108,0,0,1,0,3,0,0,0,0;"),
            OwnedTestEntity::new(102, 0, "BOUNDARY", "00010000", "102,4,5,7,9,11;"),
            OwnedTestEntity::new(110, 0, "EDGE0", "00010000", "110,0,0,0,1,0,0;"),
            OwnedTestEntity::new(110, 0, "EDGE1", "00010000", "110,1,0,0,1,1,0;"),
            OwnedTestEntity::new(110, 0, "EDGE2", "00010000", "110,1,1,0,0,1,0;"),
            OwnedTestEntity::new(110, 0, "EDGE3", "00010000", "110,0,1,0,0,0,0;"),
        ],
        GLOBAL_V5_0,
        &[(1, 1), (3, 1), (5, 1), (7, 1), (9, 1), (11, 1)],
    ));

    let face = result
        .ir()
        .geometry
        .faces
        .iter()
        .find(|face| face.id.as_str() == "iges:model:face#bounded-plane-D1")
        .expect("composite line boundary face");
    assert_eq!(face.loops.stated().count(), 1);
    assert!(
        !has_entity_projection_loss(&result),
        "{:#?}",
        result.report().losses
    );
    let validation = cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn bounded_plane_requires_a_resolvable_boundary_pointer() {
    let result = decode(
        crate::test_support::test_owned::owned_test_file_with_global_and_line_fonts(
            &[OwnedTestEntity::new(
                108,
                1,
                "PLANE",
                "00010000",
                "108,0,0,1,0,99,0,0,0,0;",
            )],
            GLOBAL_V5_0,
            &[(1, 1)],
        ),
    );

    assert!(result.ir().geometry.surfaces.is_empty());
    assert!(result.ir().geometry.faces.is_empty());
    assert!(has_entity_projection_loss(&result));
}

#[test]
fn negative_bounded_plane_without_an_owner_is_not_invented_as_a_face() {
    let result = decode(
        crate::test_support::test_owned::owned_test_file_with_global_and_line_fonts(
            &[
                OwnedTestEntity::new(108, -1, "NEGPLANE", "00010000", "108,0,0,1,0,3,0,0,0,0;"),
                OwnedTestEntity::new(100, 0, "BOUNDARY", "00010000", "100,0,0,0,1,0,1,0;"),
            ],
            GLOBAL_V5_0,
            &[(1, 1), (3, 1)],
        ),
    );

    assert!(result
        .ir()
        .geometry
        .surfaces
        .iter()
        .any(|surface| surface.id.as_str() == "iges:model:surface#D1"));
    assert!(result.ir().geometry.faces.is_empty());
    assert!(has_entity_projection_loss(&result));
}

#[test]
fn linear_nurbs_boundary_points_close_a_square_loop() {
    use cadmpeg_ir::geometry::nurbs::NurbsCurve;
    use cadmpeg_ir::math::Point3;

    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let nurbs = NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0],
        vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(1.0, 1.0, 0.0),
            Point3::new(0.0, 1.0, 0.0),
            Point3::new(0.0, 0.0, 0.0),
        ],
        None,
        false,
    )
    .unwrap();
    let points =
        super::super::linear_nurbs_points(&nurbs, [0.0, 4.0], |weight| weight <= 0.0, &ctx)
            .unwrap()
            .unwrap();
    assert_eq!(points.len(), 5);
    assert_eq!(points[0], points[4]);
}

#[test]
fn a_rejected_bounded_plane_face_is_given_up_by_its_face_id() {
    // The boundary line is open, so the plane has no face.
    let result = decode(bounded_plane_entity_file(
        GLOBAL_V5_0,
        110,
        "110,0,0,0,1,0,0;",
    ));

    assert!(result.ir().geometry.faces.is_empty());
    let given_up = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == cadmpeg_ir::unknown::part::record_undecoded_kind())
        .collect::<Vec<_>>();
    assert_eq!(given_up.len(), 1, "{given_up:#?}");
    assert!(
        given_up[0]
            .message
            .starts_with("record iges:model:face#bounded-plane-D1 "),
        "{}",
        given_up[0].message
    );
}

#[test]
fn a_bounded_plane_face_is_dropped_with_its_given_up_boundary() {
    let result = decode(bounded_plane_entity_file(GLOBAL_V5_0, 110, "110,0;"));

    assert!(result
        .ir()
        .geometry
        .surfaces
        .iter()
        .any(|surface| surface.id.as_str() == "iges:model:surface#D1"));
    assert!(result.ir().geometry.faces.is_empty());
    crate::test_support::assert_gives_up(result.report(), &[("entity", 3)]);
    let given_up = result
        .report()
        .losses
        .iter()
        .find(|loss| loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind())
        .unwrap();
    assert!(
        given_up
            .message
            .ends_with("; dropped=[iges:model:face#bounded-plane-D1]"),
        "{}",
        given_up.message
    );
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| cadmpeg_ir::unknown::part::needs(loss).is_some()));
}

/// The sense of the one coedge of each loop of the face `face_id`, outer loop
/// first.
fn loop_senses(
    result: &cadmpeg_ir::codec::DecodeResult,
    face_id: &str,
) -> Vec<cadmpeg_ir::topology::Sense> {
    let geometry = &result.ir().geometry;
    face_by_id(result.ir(), face_id)
        .loops
        .stated()
        .map(|id| {
            let loop_ = geometry.loops.iter().find(|loop_| loop_.id == *id).unwrap();
            first_coedge(result.ir(), loop_).sense
        })
        .collect()
}

#[test]
fn a_bounded_plane_runs_its_boundary_counterclockwise_about_its_normal() {
    use cadmpeg_ir::topology::Sense::{Forward, Reversed};

    let counterclockwise =
        "126,4,1,1,1,1,0,0,0,1,2,3,4,4,1,1,1,1,1,0,0,0,1,0,0,1,1,0,0,1,0,0,0,0,0,4,0,0,1;";
    let clockwise =
        "126,4,1,1,1,1,0,0,0,1,2,3,4,4,1,1,1,1,1,0,0,0,0,1,0,1,1,0,1,0,0,0,0,0,0,4,0,0,1;";
    for (normal, form, boundary, sense) in [
        ("1", 100, "100,0,0,0,1,0,1,0;", Forward),
        ("-1", 100, "100,0,0,0,1,0,1,0;", Reversed),
        ("1", 126, counterclockwise, Forward),
        ("1", 126, clockwise, Reversed),
        ("-1", 126, clockwise, Forward),
    ] {
        let result = decode(owned_test_file_with_global_and_line_fonts(
            &[
                OwnedTestEntity::new(
                    108,
                    1,
                    "PLANE",
                    "00000000",
                    format!("108,0,0,{normal},0,3,0,0,0,0;"),
                ),
                OwnedTestEntity::new(form, 0, "BOUNDARY", "00010000", boundary),
            ],
            GLOBAL_V5_0,
            &[(1, 1), (3, 1)],
        ));

        assert_eq!(
            loop_senses(&result, "iges:model:face#bounded-plane-D1"),
            [sense],
            "{normal} {boundary}"
        );
        crate::test_support::assert_valid_model(result.ir());
    }
}

/// The plane of the hole faces against the plane of its parent. The hole
/// runs clockwise about the normal of the face, which is the parent's.
#[test]
fn a_legacy_hole_runs_clockwise_about_the_normal_of_its_face() {
    use cadmpeg_ir::topology::Sense::{Forward, Reversed};

    let forward_hole = "106,1,5,0,2,2,4,2,4,4,2,4,2,2;";
    let clockwise_hole = "106,1,5,0,2,2,2,4,4,4,4,2,2,2;";
    for (hole_normal, hole, sense) in [
        ("1", forward_hole, Reversed),
        ("-1", forward_hole, Reversed),
        ("1", clockwise_hole, Forward),
    ] {
        let result = decode(owned_test_file_with_global_and_line_fonts(
            &[
                OwnedTestEntity::new(108, 1, "PPLANE", "00000000", "108,0,0,1,0,5,0,0,0,0,1,9,0;"),
                OwnedTestEntity::new(
                    108,
                    -1,
                    "CPLANE",
                    "00010000",
                    format!("108,0,0,{hole_normal},0,7,0,0,0,0,1,9,0;"),
                ),
                OwnedTestEntity::new(
                    106,
                    63,
                    "OUTER",
                    "00010000",
                    "106,1,5,0,0,0,10,0,10,10,0,10,0,0;",
                ),
                OwnedTestEntity::new(106, 63, "INNER", "00010000", hole),
                OwnedTestEntity::new(402, 9, "PERFOR8", "00000200", "402,1,1,1,3;"),
            ],
            GLOBAL_V5_0,
            &[(1, 1), (3, 1), (5, 1), (7, 1)],
        ));

        assert_eq!(
            loop_senses(&result, "iges:model:face#legacy-single-parent-D9"),
            [Forward, sense],
            "{hole_normal} {hole}"
        );
        crate::test_support::assert_valid_model(result.ir());
    }
}
