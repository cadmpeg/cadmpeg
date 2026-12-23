// SPDX-License-Identifier: Apache-2.0
//! Synthetic byte-literal tests for the container framing and honest decode.
//!
//! No external CAD file is used; every fixture is a hand-built PSB byte image
//! exercising the `#UGC:2` framing, the `#\n#<name>\n` section-boundary rule, the
//! persistence-layout signals, and the `srf_array`/`crv_array` count headers.

use cadmpeg_test_support::wire;

use crate::test_support::build_prt;
use crate::test_support::push_generated_plane_row;
use crate::test_support::test_design as design;
use crate::test_support::visibgeom_payload;
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ops::dressup::HoleShape;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::options::{BodyForm, Boolean};
use cadmpeg_ir::design::selection::Picks;
use cadmpeg_ir::scalar::Angle;
use cadmpeg_ir::units::FinitePoint3;

use crate::CreoCodec;

#[test]
fn decode_types_class_911_as_unresolved_hole() {
    let mut geometry = visibgeom_payload(1, 0);
    geometry.extend_from_slice(&[7, 0x24, 4, 0x01, 0, 0]);
    let allfeatur = vec![
        4, 0xeb, 0x04, 0, 0x10, 1, 0x80, 0x80, 0, 0xe4, 0xe3, 0xf6, 0x83, 0x8f, 0xe1,
    ];
    let data = build_prt(
        "c",
        &[
            ("VisibGeom", geometry),
            ("AllFeatur", allfeatur),
            ("MdlStatus", b"Hole id 4\0".to_vec()),
        ],
    );

    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode");
    let feature = design::feature(result.ir(), 4);
    {
        let FeatureOperation::Hole(hole) = &feature.definition.operation else {
            panic!("a hole: {:#?}", feature.definition.operation);
        };
        assert_eq!(hole.start, None);
        assert_eq!(hole.direction, None);
        assert_eq!(hole.extent, None);
        let HoleShape::Bore(bore) = &hole.shape else {
            panic!("a bore: {:#?}", hole.shape);
        };
        assert_eq!(bore.diameter, None);
        assert_eq!(bore.head, None);
    }
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_FEATURE_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_TYPED_FEATURE_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_NATIVE_FEATURE_COUNT.as_str()
        ),
        0
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_HOLE_FEATURE_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_INCOMPLETE_HOLE_FEATURE_COUNT.as_str()
        ),
        1
    );
    for key in [
        "transferred_unresolved_hole_location_feature_count",
        "transferred_unresolved_hole_direction_feature_count",
        "transferred_unresolved_hole_kind_feature_count",
        "transferred_unresolved_hole_diameter_feature_count",
        "transferred_incomplete_hole_termination_feature_count",
    ] {
        assert_eq!(
            wire::coverage(result.report())
                .get(key)
                .copied()
                .unwrap_or(0),
            1,
            "{key}"
        );
    }
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_UNRESOLVED_HOLE_PROFILE_FEATURE_COUNT.as_str()
        ),
        0
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_NATIVE_HOLE_PROFILE_FEATURE_COUNT.as_str()
        ),
        0
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_UNRESOLVED_HOLE_FACE_SELECTION_FEATURE_COUNT.as_str()
        ),
        0
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_NATIVE_HOLE_FACE_SELECTION_FEATURE_COUNT.as_str()
        ),
        0
    );
}

#[test]
fn decode_types_class_914_as_unresolved_chamfer() {
    let mut geometry = visibgeom_payload(1, 0);
    geometry.extend_from_slice(&[7, 0x22, 4, 0x01, 0, 0]);
    let allfeatur = vec![
        4, 0xeb, 0x04, 0, 0x10, 1, 0x80, 0x80, 0, 0xe4, 0xe3, 0xf6, 0x83, 0x92, 0xe1,
    ];
    let data = build_prt(
        "c",
        &[
            ("VisibGeom", geometry),
            ("AllFeatur", allfeatur),
            ("MdlStatus", b"Chamfer id 4\0".to_vec()),
        ],
    );

    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode");
    let feature = design::feature(result.ir(), 4);
    let FeatureOperation::Chamfer(chamfer) = &feature.definition.operation else {
        panic!("a chamfer: {:#?}", feature.definition.operation);
    };
    let [set] = chamfer.sets.as_slice() else {
        panic!("one chamfer set: {:#?}", chamfer.sets);
    };
    assert!(matches!(set.edges.picks, Picks::Unread));
    assert_eq!(set.size, None);
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_CHAMFER_FEATURE_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_INCOMPLETE_CHAMFER_FEATURE_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_UNRESOLVED_CHAMFER_EDGE_SELECTION_FEATURE_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_NATIVE_CHAMFER_EDGE_SELECTION_FEATURE_COUNT.as_str()
        ),
        0
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_UNRESOLVED_CHAMFER_SPEC_FEATURE_COUNT.as_str()
        ),
        1
    );
}

#[test]
fn decode_uses_stored_family_when_row_schema_is_not_registered() {
    let allfeatur = vec![
        4, 0xeb, 0x04, 0, 0x10, 1, 0x80, 0x80, 0, 0xe4, 0xe3, 0xf6, 0x84, 0x50, 0xe1,
    ];
    let data = build_prt(
        "c",
        &[
            ("AllFeatur", allfeatur),
            ("MdlStatus", b"Round id 4\0".to_vec()),
        ],
    );

    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode");
    let feature = design::feature(result.ir(), 4);

    design::assert_unread_round(feature);
    let rows = &result.ir().native.namespace_any("creo").unwrap().arenas()["feature_rows"];
    assert_eq!(rows[0].fields().unwrap()["root_schema_class"], 1104);
}

#[test]
fn decode_uses_reference_name_family_when_operation_name_is_generic() {
    let mut geometry = visibgeom_payload(1, 0);
    geometry.extend_from_slice(&[7, 0x22, 4, 0x01, 0, 0]);
    let allfeatur = vec![
        4, 0xeb, 0x04, 0, 0x10, 1, 0x80, 0x80, 0, 0xe4, 0xe3, 0xf6, 0x83, 0xae, 0xe1,
    ];
    let reference_name = b"\xf7\x71\x09\x01\x04Extrude 7\0\x09\x09".to_vec();
    let data = build_prt(
        "c",
        &[
            ("VisibGeom", geometry),
            ("AllFeatur", allfeatur),
            ("MdlRefInfo", reference_name),
            ("MdlStatus", b"Surface id 4\0".to_vec()),
        ],
    );

    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode");
    let feature = design::feature(result.ir(), 4);

    assert_eq!(feature.name.as_deref(), Some("Surface id 4"));
    {
        let extrude = design::extrude(feature);
        design::assert_unread_extrude(extrude);
        assert_eq!(extrude.output.boolean, Some(Boolean::NewBody));
        assert_eq!(extrude.output.body, Some(BodyForm::Sheet));
    }
}

#[test]
fn decode_types_default_part_coordinate_system() {
    let allfeatur = vec![
        7, 0xeb, 0x04, 0, 0x10, 1, 0x80, 0x80, 0, 0xe4, 0xe3, 0xf6, 0x83, 0xd3, 0xe1,
    ];
    let reference_name = b"\xf7\x71\x09\x01\x07PRT_CSYS_DEF\0\x09\x09".to_vec();
    let data = build_prt(
        "c",
        &[("AllFeatur", allfeatur), ("MdlRefInfo", reference_name)],
    );

    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode");
    let feature = design::feature(result.ir(), 7);

    assert_eq!(feature.name.as_deref(), Some("PRT_CSYS_DEF"));
    assert_eq!(design::datum_frame(feature), None);
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_EXPLICITLY_UNRESOLVED_FEATURE_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            (crate::coverage::TRANSFERRED_UNRESOLVED_DATUM_COORDINATE_SYSTEM_FEATURE_COUNT)
                .as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_UNRESOLVED_DATUM_PLANE_FEATURE_COUNT.as_str()
        ),
        0
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_UNRESOLVED_BOUNDARY_SURFACE_FEATURE_COUNT.as_str()
        ),
        0
    );
    assert!(result.report().losses.iter().any(|loss| {
        loss.message
            .contains("1 typed history feature definition(s)")
    }));
}

#[test]
fn decode_types_class_946_as_unresolved_surface_merge() {
    let mut geometry = visibgeom_payload(1, 0);
    geometry.extend_from_slice(&[7, 0x22, 4, 0x01, 0, 0]);
    let allfeatur = vec![
        4, 0xeb, 0x04, 0, 0x10, 1, 0x80, 0x80, 0, 0xe4, 0xe3, 0xf6, 0x83, 0xb2, 0xe1,
    ];
    let data = build_prt("c", &[("VisibGeom", geometry), ("AllFeatur", allfeatur)]);

    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode");
    let feature = design::feature(result.ir(), 4);
    assert_eq!(design::native_kind(feature), "creo:merge");
    assert_eq!(feature.name, None);
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_KNIT_SURFACE_FEATURE_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_INCOMPLETE_KNIT_SURFACE_FEATURE_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_UNRESOLVED_KNIT_SURFACE_FACES_FEATURE_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_UNRESOLVED_KNIT_SURFACE_MERGE_FEATURE_COUNT.as_str()
        ),
        0
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_UNRESOLVED_KNIT_SURFACE_SOLID_FEATURE_COUNT.as_str()
        ),
        0
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_INCOMPLETE_SURFACE_OPERATION_FEATURE_COUNT.as_str()
        ),
        1
    );
    assert!(result.report().losses.iter().any(|loss| loss
        .message
        .contains("surface construction history feature")));
}

#[test]
fn decode_types_row_only_class_927_as_unresolved_draft() {
    let mut geometry = visibgeom_payload(1, 0);
    geometry.extend_from_slice(&[7, 0x22, 4, 0x01, 0, 0]);
    let allfeatur = vec![
        4, 0xeb, 0x04, 0, 0x10, 1, 0x80, 0x80, 0, 0xe4, 0xe3, 0xf6, 0x83, 0x9f, 0xe1,
    ];
    let data = build_prt("c", &[("VisibGeom", geometry), ("AllFeatur", allfeatur)]);

    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode");
    let feature = design::feature(result.ir(), 4);
    assert_eq!(feature.name, None);
    design::assert_unread_draft(feature);
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_DRAFT_FEATURE_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_INCOMPLETE_DRAFT_FEATURE_COUNT.as_str()
        ),
        1
    );
    for key in [
        "transferred_unresolved_draft_face_selection_feature_count",
        "transferred_unresolved_draft_neutral_plane_feature_count",
        "transferred_unresolved_draft_direction_feature_count",
        "transferred_unresolved_draft_angle_feature_count",
        "transferred_unresolved_draft_outward_feature_count",
    ] {
        assert_eq!(
            wire::coverage(result.report())
                .get(key)
                .copied()
                .unwrap_or(0),
            1,
            "{key}"
        );
    }
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_NATIVE_DRAFT_FACE_SELECTION_FEATURE_COUNT.as_str()
        ),
        0
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_NATIVE_DRAFT_NEUTRAL_PLANE_FEATURE_COUNT.as_str()
        ),
        0
    );
}

#[test]
fn decode_types_named_draft_with_unresolved_operands() {
    for name in ["Draft", "Schräge"] {
        let stored_name = format!("{name} id 40\0");
        let data = build_prt("c", &[("MdlStatus", stored_name.into_bytes())]);
        let result = CreoCodec
            .decode(&mut Cursor::new(data), &DecodeOptions::default())
            .expect("decode");
        let feature = design::feature(result.ir(), 40);

        design::assert_unread_draft(feature);
    }
}

#[test]
fn decode_types_named_mirror_with_unresolved_operands() {
    let data = build_prt(
        "c",
        &[(
            "MdlStatus",
            b"\xe2\x27\x26\x08\x04\x0boMirror id 4\0".to_vec(),
        )],
    );
    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode");
    let feature = design::feature(result.ir(), 4);

    assert!(matches!(
        feature.definition.operation,
        FeatureOperation::Unresolved {
            family: OperationFamily::Pattern,
            ..
        }
    ));
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_PATTERN_FEATURE_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_INCOMPLETE_PATTERN_FEATURE_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_UNRESOLVED_PATTERN_SEED_FEATURE_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_UNRESOLVED_PATTERN_TRANSFORM_FEATURE_COUNT.as_str()
        ),
        1
    );
    assert_eq!(feature.name.as_deref(), Some("Mirror id 4"));
}

#[test]
fn decode_types_timestamped_round_with_unresolved_operands() {
    let data = build_prt(
        "c",
        &[(
            "MdlStatus",
            b"\xe2\x27\x26\x08\x04\x0bzRound id 4\0".to_vec(),
        )],
    );
    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode");
    let feature = design::feature(result.ir(), 4);

    design::assert_unread_round(feature);
    assert_eq!(feature.name.as_deref(), Some("Round id 4"));
}

#[test]
fn decode_recovers_schema_feature_that_owns_materialized_surfaces() {
    let mut geometry = visibgeom_payload(1, 0);
    geometry.extend_from_slice(&[7, 0x22, 4, 0x01, 0, 0]);
    let allfeatur = vec![
        4, 0xeb, 0x04, 0, 0x10, 1, 0x80, 0x80, 0, 0xe4, 0xe3, 0xf6, 0x83, 0x95, 0xe1, 0xe3, 9,
        0xeb, 0x04, 0, 0x10, 1, 0, 0xe5, 0xe3, 0xf6, 0x83, 0x91, 0xe1,
    ];
    let data = build_prt("c", &[("VisibGeom", geometry), ("AllFeatur", allfeatur)]);
    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode");

    assert_eq!(result.ir().design.features.len(), 1);
    let feature = &result.ir().design.features[0];
    assert_eq!(feature.id.as_str(), "creo:model:feature#4");
    assert_eq!(feature.name, None);
    assert_eq!(design::native_kind(feature), "creo:917");
    assert!(design::find_feature(result.ir(), 9).is_none());
}

#[test]
fn decode_keeps_row_only_class_916_native_without_a_recipe() {
    let mut geometry = visibgeom_payload(1, 0);
    geometry.extend_from_slice(&[7, 0x22, 4, 0x01, 0, 0]);
    let allfeatur = vec![
        4, 0xeb, 0x04, 0, 0x10, 1, 0x80, 0x80, 0, 0xe4, 0xe3, 0xf6, 0x83, 0x94, 0xe1,
    ];
    let data = build_prt("c", &[("VisibGeom", geometry), ("AllFeatur", allfeatur)]);

    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode");
    let feature = design::feature(result.ir(), 4);

    assert_eq!(feature.name, None);
    assert_eq!(design::native_kind(feature), "creo:916");
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_EXTRUDE_FEATURE_COUNT.as_str()
        ),
        0
    );
}

#[test]
fn decode_types_named_base_protrusion_as_new_body() {
    let data = build_prt("c", &[("MdlStatus", b"Protrusion id 4\0".to_vec())]);
    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode");
    let feature = design::feature(result.ir(), 4);

    assert_eq!(design::native_kind(feature), "creo:Protrusion");
}

#[test]
fn decode_types_named_sweeps_without_recipe_or_operands() {
    let data = build_prt(
        "c",
        &[(
            "MdlStatus",
            b"Extrude id 4\0Revolve id 5\0Cut id 6\0".to_vec(),
        )],
    );
    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode");

    {
        let extrude = design::extrude(design::feature(result.ir(), 4));
        design::assert_unread_extrude(extrude);
        assert_eq!(extrude.output.boolean, None);
    }
    {
        let revolve = design::revolve(design::feature(result.ir(), 5));
        design::assert_unread_revolve(revolve);
        assert_eq!(revolve.output.boolean, None);
    }
    assert_eq!(
        design::native_kind(design::feature(result.ir(), 6)),
        "creo:Cut"
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_REVOLVE_FEATURE_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_UNRESOLVED_REVOLVE_PROFILE_FEATURE_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_NATIVE_REVOLVE_PROFILE_FEATURE_COUNT.as_str()
        ),
        0
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_UNRESOLVED_REVOLVE_AXIS_FEATURE_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_INCOMPLETE_REVOLVE_EXTENT_FEATURE_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            (crate::coverage::TRANSFERRED_UNRESOLVED_REVOLVE_BOOLEAN_OPERATION_FEATURE_COUNT)
                .as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_INCOMPLETE_REVOLVE_FEATURE_COUNT.as_str()
        ),
        1
    );
}

#[test]
fn decode_types_schema_datum_from_its_unique_plane_carrier() {
    let mut geometry = visibgeom_payload(1, 0);
    push_generated_plane_row(
        &mut geometry,
        7,
        false,
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
    );
    let allfeatur = vec![
        4, 0xeb, 0x04, 0, 0x10, 1, 0x80, 0x80, 0, 0xe4, 0xe3, 0xf6, 0x83, 0x9b, 0xe1,
    ];
    let data = build_prt("c", &[("VisibGeom", geometry), ("AllFeatur", allfeatur)]);
    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode");

    assert_eq!(result.ir().design.features.len(), 1);
    let plane = design::datum_plane(&result.ir().design.features[0]).expect("plane");
    assert_eq!(
        plane.origin,
        FinitePoint3::new(cadmpeg_ir::math::Point3::new(0.0, 0.0, 1.0)).unwrap()
    );
    assert_eq!(
        cadmpeg_ir::math::Vector3::from(plane.normal),
        cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0)
    );
}

#[test]
fn decode_types_class_913_without_an_edge_array() {
    let mut geometry = visibgeom_payload(1, 0);
    geometry.extend_from_slice(&[7, 0x22, 4, 0x01, 0, 0]);
    let allfeatur = vec![
        4, 0xeb, 0x04, 0, 0x10, 1, 0x80, 0x80, 0, 0xe4, 0xe3, 0xf6, 0x83, 0x91, 0xe1,
    ];
    let data = build_prt(
        "c",
        &[
            ("VisibGeom", geometry),
            ("AllFeatur", allfeatur),
            ("MdlStatus", b"Round id 4\0".to_vec()),
        ],
    );
    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode");

    design::assert_unread_round(&result.ir().design.features[0]);
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_FILLET_FEATURE_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_INCOMPLETE_FILLET_FEATURE_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_UNRESOLVED_FILLET_EDGE_SELECTION_FEATURE_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_NATIVE_FILLET_EDGE_SELECTION_FEATURE_COUNT.as_str()
        ),
        0
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_UNRESOLVED_FILLET_RADIUS_FEATURE_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(result.report(), crate::coverage::TRANSFERRED_UNRESOLVED_FILLET_RADIUS_WITHOUT_GENERATED_SURFACE_FEATURE_COUNT.as_str()),
        0
    );
    assert_eq!(
        wire::coverage_count(result.report(), crate::coverage::TRANSFERRED_UNRESOLVED_FILLET_RADIUS_WITH_GENERATED_SURFACE_FEATURE_COUNT.as_str()),
        1
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::UNTRANSFERRED_VISIBLE_PLANE_SURFACE_ROW_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::UNTRANSFERRED_VISIBLE_CYLINDER_SURFACE_ROW_COUNT.as_str()
        ),
        0
    );
    assert!(result.report().losses.iter().any(|loss| {
        loss.message.contains(
            "1 unique VisibGeom surface row(s) were not transferred as carriers and remain \
             structural namespace records (plane=1).",
        )
    }));
}

#[test]
fn decode_types_named_german_round_without_a_schema_row() {
    let data = build_prt("c", &[("MdlStatus", b"Rundung id 4\0".to_vec())]);
    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode");

    assert_eq!(
        result.ir().design.features[0].name.as_deref(),
        Some("Rundung id 4")
    );
    design::assert_unread_round(&result.ir().design.features[0]);
    assert_eq!(
        wire::coverage_count(result.report(), crate::coverage::TRANSFERRED_UNRESOLVED_FILLET_RADIUS_WITHOUT_GENERATED_SURFACE_FEATURE_COUNT.as_str()),
        1
    );
    assert_eq!(
        wire::coverage_count(result.report(), crate::coverage::TRANSFERRED_UNRESOLVED_FILLET_RADIUS_WITH_GENERATED_SURFACE_FEATURE_COUNT.as_str()),
        0
    );
}

#[test]
fn decode_types_named_annotation_feature_as_a_tree_node() {
    let data = build_prt("c", &[("MdlStatus", b"Annotation Feature id 4\0".to_vec())]);
    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode");

    assert_eq!(
        design::native_kind(&result.ir().design.features[0]),
        "creo:annotations"
    );
}

#[test]
fn decode_types_localized_cross_section_nodes() {
    let data = build_prt(
        "c",
        &[(
            "MdlStatus",
            b"Cross Section id 4\0Querschnitt id 5\0".to_vec(),
        )],
    );
    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode");

    assert_eq!(result.ir().design.features.len(), 2);
    for feature in &result.ir().design.features {
        assert_eq!(design::native_kind(feature), "creo:cross_sections");
    }
}

#[test]
fn decode_types_body_and_surface_tree_nodes() {
    let data = build_prt(
        "c",
        &[(
            "MdlStatus",
            b"Body id 4\0K\xc3\xb6rper ID 5\0Surface id 6\0".to_vec(),
        )],
    );
    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode");

    assert_eq!(result.ir().design.features.len(), 3);
    assert_eq!(
        design::native_kind(&result.ir().design.features[0]),
        "creo:solid_bodies"
    );
    assert_eq!(
        design::native_kind(&result.ir().design.features[1]),
        "creo:solid_bodies"
    );
    assert_eq!(
        design::native_kind(&result.ir().design.features[2]),
        "creo:surface_bodies"
    );
}

#[test]
fn decode_types_round_with_labeled_edge_selection() {
    let mut geometry = visibgeom_payload(1, 0);
    geometry.extend_from_slice(&[7, 0x22, 4, 0x01, 0, 0]);
    let allfeatur = b"\x04\xeb\x04\x00\x10\x01\x00\xe5\xe3\xf6\x83\x91\xe1\
        \xe0\x21edgs_affected\0\xf8\x02\x2c\x2d"
        .to_vec();
    let data = build_prt(
        "c",
        &[
            ("VisibGeom", geometry),
            ("AllFeatur", allfeatur),
            ("MdlStatus", b"Round id 4\0".to_vec()),
        ],
    );
    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode");
    let feature = design::feature(result.ir(), 4);

    let (_, native, size) = design::round(feature);
    assert_eq!(native, ["creo:allfeatur:edgs_affected#4:44,45"]);
    assert_eq!(size, None);
    let validation = cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{validation:#?}");
}

fn revolution_decode(choices: &[u8], angle: Option<&[u8]>) -> cadmpeg_ir::codec::DecodeResult {
    let mut geometry = visibgeom_payload(1, 0);
    geometry.extend_from_slice(&[7, 0x22, 40, 0x01, 0, 0]);
    let mut allfeatur = b"\x28\xeb\x04\xe3\xf6\x83\x95\xe1\x02\x83\xdf\xf6\xe3".to_vec();
    allfeatur.extend_from_slice(choices);
    let mut sections = vec![
        ("VisibGeom", geometry),
        ("AllFeatur", allfeatur),
        (
            "DEPDB_DATA",
            b"\xe3icon\0protrevolve\0Revolve id 40\0".to_vec(),
        ),
    ];
    if let Some(angle) = angle {
        let mut prototype =
            b"\xe3\xe0\x00dtl_named_item\0\xe2\xe0\x00dtl_item\0\xe2\xe0\x0aname\0\xe1\
            \xe0\x01type\0\x08\xe0\x01dim_type\0\x15\xe0\x01feat_id\0\x28\
            \xe0\x01attr_arr\0\xf8\x02\x81\x81\x20\xe0\x00dim_dat_ptr\0\xe3\xe0\x02value\0"
                .to_vec();
        prototype.extend_from_slice(angle);
        prototype.extend_from_slice(b"\xe0\x02bck_value\0");
        prototype.extend_from_slice(angle);
        let (dimensions, _) = crate::test_support::dim_array(
            b"",
            &[
                crate::test_support::DimSlot::Null,
                crate::test_support::DimSlot::Prototype(&prototype),
            ],
        );
        sections.push(("BasFullData", dimensions));
    }
    let data = build_prt("c", &sections);
    CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode")
}

fn revolve_extent(result: &cadmpeg_ir::codec::DecodeResult) -> Option<&Span<Angle>> {
    design::revolve(design::feature(result.ir(), 40))
        .span
        .as_ref()
}

const TO_ANGLE_CHOICES: &[u8] = b"\x00\x00\xea\x44\x00\x00\xf6\xf6\xf6\x00\x00\x00\x00";
const FULL_TURN_DEGREES: &[u8] = b"\x2f\x76\x80";

#[test]
fn to_angle_revolution_with_a_360_degree_dimension_decodes_a_full_turn() {
    let result = revolution_decode(TO_ANGLE_CHOICES, Some(FULL_TURN_DEGREES));
    assert_eq!(
        revolve_extent(&result),
        Some(&Span::Between {
            start: Box::new(Limit::AtOrigin),
            end: Box::new(Limit::Amount(Dimension::Literal(
                Angle::new(std::f64::consts::TAU).unwrap()
            ))),
        })
    );
    let records =
        &result.ir().native.namespace_any("creo").unwrap().arenas()["feature_revolution_extents"];
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].fields().unwrap()["kind"], "full_turn");
}

#[test]
fn a_to_angle_dimension_below_360_degrees_states_its_magnitude() {
    let result = revolution_decode(TO_ANGLE_CHOICES, Some(b"\x2f\x66\xe0"));
    assert_eq!(
        revolve_extent(&result),
        Some(&Span::Between {
            start: Box::new(Limit::AtOrigin),
            end: Box::new(Limit::Amount(Dimension::Literal(
                Angle::new(183.0_f64.to_radians()).unwrap()
            ))),
        })
    );
    assert!(result
        .ir()
        .native
        .namespace_any("creo")
        .expect("Native namespace")
        .arenas()
        .get("feature_revolution_extents")
        .is_none_or(Vec::is_empty));
}

#[test]
fn revolution_without_a_to_angle_dimension_has_no_extent() {
    let symmetric = b"\x00\x00\xeb\x20\x04\x00\x00\x83\xcf\xf6\xf6\x00\x00\x00\x00";
    for (choices, angle) in [
        (TO_ANGLE_CHOICES, None),
        (symmetric.as_slice(), Some(FULL_TURN_DEGREES)),
    ] {
        let result = revolution_decode(choices, angle);
        assert_eq!(revolve_extent(&result), None);
        assert!(result
            .ir()
            .native
            .namespace_any("creo")
            .expect("Native namespace")
            .arenas()
            .get("feature_revolution_extents")
            .is_none_or(Vec::is_empty));
    }
}

#[test]
fn decode_types_schema_less_datum_plane_names() {
    for name in ["Datum Plane", "Bezugsebene"] {
        let mut payload = b"srf_array\0geom_id\0\x05geom_type\0\x22feat_id\0\x04orient\0\x01boundary_type\0\x01next_geom_ptr\0\0\
            outline\0\xf9\x02\x03"
            .to_vec();
        payload.extend_from_slice(&[0xe4, 0x0f, 0x2f, 0, 0, 0x0d, 0x0f, 0x48, 0, 0]);
        payload.extend_from_slice(b"\xe0\x00srf_prim_ptr(plane)\0\xe3");
        let stored_name = format!("{name} id 4\0");
        let data = build_prt(
            "c",
            &[
                ("VisibGeom", payload),
                ("MdlStatus", stored_name.as_bytes().to_vec()),
            ],
        );

        let result = CreoCodec
            .decode(&mut Cursor::new(data), &DecodeOptions::default())
            .expect("decode");
        let feature = design::feature(result.ir(), 4);
        assert_eq!(
            feature.name.as_deref(),
            Some(format!("{name} id 4").as_str())
        );
        assert!(design::datum_plane(feature).is_some());
    }
}
