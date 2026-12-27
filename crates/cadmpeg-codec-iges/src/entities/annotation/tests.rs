// SPDX-License-Identifier: Apache-2.0

use crate::directory::{DirectoryEntry, SourceStatus};
use crate::test_support::{assert_lossless, code_count, decode, directory_target, iges_arena};
use cadmpeg_core::decode::{DecodePolicy, ResourceDimension};
use cadmpeg_core::CodecError;
use std::collections::BTreeMap;
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeFailure, DecodeOptions};
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use crate::loss::IgesLossCode;
use crate::parameter::{ParameterRecord, Token, TokenValue};
use crate::test_support::test_drawing_and_trimming::{
    dimension_forms_file_with_note_form, inverted_sectioned_area_file,
    out_of_table_sectioned_area_pattern_file, symbol_and_sectioned_area_file,
};
use crate::test_support::test_owned::{
    owned_test_file, owned_test_file_with_global, OwnedTestEntity,
};
use crate::test_support::test_solids_and_structure::test_annotation_variants::out_of_table_annotation_font_values_file;
use crate::test_support::test_solids_and_structure::{
    defaulted_new_general_note_file, malformed_general_note_parameter_types_file,
    negative_text_box_dimensions_file, new_general_note_character_set_file,
    new_general_note_even_character_set_pointer_file,
    new_general_note_wrong_type_character_set_pointer_file, text_annotation_file,
    zero_character_metrics_new_general_note_file,
};
use crate::IgesCodec;

use crate::global::GlobalTable;

use super::{flag_or_label_valid, sectioned_area_curves_coplanar, sectioned_area_valid};

fn assert_section_recursion_refusal(bytes: &[u8], operation: &str) {
    let mut cap = 0_u64;
    for _ in 0..4096 {
        let mut policy = DecodePolicy::service();
        policy.limits.max_recursion_depth = cap;
        match IgesCodec.decode(
            &mut Cursor::new(bytes),
            &DecodeOptions {
                policy,
                ..DecodeOptions::default()
            },
        ) {
            Err(DecodeFailure::Codec(CodecError::ResourceLimit(limit))) => {
                assert_eq!(limit.dimension, ResourceDimension::RecursionDepth);
                if limit.operation == operation {
                    return;
                }
                let next = limit.used.checked_add(limit.additional).unwrap();
                assert!(next > cap, "limit did not advance from {cap}: {limit:?}");
                cap = next;
            }
            other => panic!("did not reach {operation} at cap {cap}: {other:?}"),
        }
    }
    panic!("did not reach {operation} within 4096 admission boundaries");
}

#[test]
fn sectioned_area_coplanarity_refuses_recursion() {
    let bytes = symbol_and_sectioned_area_file();
    assert_section_recursion_refusal(&bytes, "iges coplanar curve recursion");
}

#[test]
fn malformed_flag_note_width_sum_refuses_without_overflow() {
    let mut flag = leader_entry(0);
    flag.entity_type = 208;
    let mut note_entry = leader_entry(0);
    note_entry.sequence = 3;
    note_entry.entity_type = 212;
    let entries = BTreeMap::from([(3, &note_entry)]);
    let record = |sequence, values: Vec<TokenValue>| {
        ParameterRecord::from_test_tokens(
            sequence,
            1..2,
            Vec::new(),
            values.len(),
            values
                .into_iter()
                .map(|value| Token::from_test(value, 0..0))
                .collect(),
            Vec::new(),
        )
    };
    let flag_record = record(
        1,
        vec![
            TokenValue::Integer(208),
            TokenValue::real(0.0),
            TokenValue::real(0.0),
            TokenValue::real(0.0),
            TokenValue::real(0.0),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
    );
    let mut note_values = vec![TokenValue::Omitted; 15];
    note_values[0] = TokenValue::Integer(212);
    note_values[1] = TokenValue::Integer(2);
    note_values[2] = TokenValue::Integer(i64::MAX);
    note_values[14] = TokenValue::Integer(i64::MAX);
    let note_record = record(3, note_values);
    let records = BTreeMap::from([(3, &note_record)]);
    assert!(!flag_or_label_valid(
        &flag,
        &flag_record,
        &entries,
        &records,
        GlobalTable::V5_0,
    ));
}

#[test]
fn decode_preserves_general_note_text_runs_and_new_note_control_codes() {
    let result = decode(text_annotation_file());
    let annotations = &result.ir().native.namespace_any("iges").unwrap().arenas()["annotations"];
    assert_eq!(annotations.len(), 2);
    assert_eq!(annotations[0].fields().unwrap()["kind"], "general_note");
    assert_eq!(
        annotations[0].fields().unwrap()["strings"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        u64::from(
            crate::test_support::native_bytes(
                &annotations[0].fields().unwrap()["strings"][0]["text"]
            )[0]
        ),
        65
    );
    assert_eq!(annotations[0].fields().unwrap()["strings"][1]["mirror"], 1);
    assert_eq!(
        annotations[0].fields().unwrap()["strings"][1]["vertical"],
        1
    );
    assert_eq!(annotations[1].fields().unwrap()["kind"], "new_general_note");
    assert_eq!(annotations[1].fields().unwrap()["justification"], 2);
    assert_eq!(
        u64::from(
            crate::test_support::native_bytes(
                &annotations[1].fields().unwrap()["strings"][0]["control_codes"]
            )[0]
        ),
        84
    );
    assert_eq!(
        u64::from(
            crate::test_support::native_bytes(
                &annotations[1].fields().unwrap()["strings"][0]["text"]["text"]
            )[3]
        ),
        33
    );
    assert_eq!(
        result
            .report()
            .losses
            .iter()
            .map(|loss| loss.code.clone())
            .filter(|code| *code != IgesLossCode::NoteWidthNotStated.kind())
            .collect::<Vec<_>>(),
        [
            IgesLossCode::NoteMirrorNotStated.kind(),
            IgesLossCode::NoteVerticalTextNotStated.kind(),
        ]
    );
}

#[test]
fn decode_accepts_and_retains_v5_0_kanji_general_note() {
    let result = decode(v5_0_kanji_general_note_file("34413B7A"));
    let annotations = &result.ir().native.namespace_any("iges").unwrap().arenas()["annotations"];
    assert_eq!(
        cadmpeg_core::json!(crate::test_support::native_bytes(
            &annotations[0].fields().unwrap()["strings"][0]["text"]
        )),
        cadmpeg_core::json!([51, 52, 52, 49, 51, 66, 55, 65])
    );
    assert!(
        result
            .report()
            .losses
            .iter()
            .all(|loss| loss.code != IgesLossCode::EntityNotProjected.kind()),
        "{:#?}",
        result.report().losses
    );
}

#[test]
fn decode_rejects_malformed_v5_0_kanji_general_note_text() {
    for text in ["34413B7", "34413B7G", "20413B7A"] {
        let result = decode(v5_0_kanji_general_note_file(text));
        assert!(
            code_count(result.report(), IgesLossCode::EntityNotProjected) > 0,
            "text {text:?}: {:#?}",
            result.report().losses
        );
        let annotations = iges_arena(&result, "annotations");
        assert_eq!(
            crate::test_support::native_bytes(
                &annotations[0].fields().unwrap()["strings"][0]["text"]
            ),
            text.as_bytes()
        );
    }
}

fn v5_0_kanji_general_note_file(text: &str) -> Vec<u8> {
    let parameters = format!(
        "212,1,{length},20,4,2001,1.5707963267948966,0,0,0,0,0,0,{length}H{text};",
        length = text.len()
    );
    owned_test_file_with_global(
        &[OwnedTestEntity::new(212, 0, "KANJI", "00000100", parameters)],
        b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,8,0,0H;",
    )
}

#[test]
fn decode_applies_new_general_note_defaults_with_positive_metrics() {
    let result = decode(defaulted_new_general_note_file());
    let annotation = &iges_arena(&result, "annotations")[0];
    assert_eq!(annotation.fields().unwrap()["kind"], "new_general_note");
    assert_eq!(
        annotation.fields().unwrap()["strings"][0]["fixed_or_variable"],
        0
    );
    assert!(annotation.fields().unwrap()["strings"][0]["control_codes"].is_null());
    assert_lossless(&result);
}

#[test]
fn decode_does_not_default_wrong_typed_general_note_fields() {
    let result = decode(malformed_general_note_parameter_types_file());
    let losses = code_count(result.report(), IgesLossCode::EntityNotProjected);
    assert_eq!(losses, 2, "{:#?}", result.report().losses);
}

#[test]
fn decode_rejects_zero_new_general_note_character_metrics() {
    let result = decode(zero_character_metrics_new_general_note_file());

    assert!(code_count(result.report(), IgesLossCode::EntityNotProjected) > 0);
}

#[test]
fn decode_rejects_new_general_note_character_set_outside_table() {
    for character_set in ["0", "4", "1000", "3002"] {
        let result = decode(new_general_note_character_set_file(character_set));
        assert!(
            code_count(result.report(), IgesLossCode::EntityNotProjected) > 0,
            "character set {character_set}: {:#?}",
            result.report().losses
        );
        assert_eq!(iges_arena(&result, "annotations").len(), 1);
    }
}

#[test]
fn decode_rejects_new_general_note_even_or_wrong_type_character_set_pointer() {
    for bytes in [
        new_general_note_even_character_set_pointer_file(),
        new_general_note_wrong_type_character_set_pointer_file(),
    ] {
        let result = decode(bytes);
        assert!(result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == IgesLossCode::EntityNotProjected.kind()));
    }
}

#[test]
fn decode_rejects_out_of_table_annotation_font_values() {
    let result = decode(out_of_table_annotation_font_values_file());

    let losses = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == IgesLossCode::EntityNotProjected.kind())
        .collect::<Vec<_>>();
    assert_eq!(losses.len(), 2, "{:#?}", result.report().losses);
}

#[test]
fn decode_rejects_out_of_table_sectioned_area_pattern() {
    let result = decode(out_of_table_sectioned_area_pattern_file());

    assert!(code_count(result.report(), IgesLossCode::EntityNotProjected) > 0);
}

#[test]
fn decode_rejects_negative_text_box_dimensions_at_cadir_boundary() {
    let result = decode(negative_text_box_dimensions_file());

    let annotations = iges_arena(&result, "annotations");
    assert_eq!(annotations.len(), 2);
    assert!(code_count(result.report(), IgesLossCode::EntityNotProjected) >= 2);
}

#[test]
fn sectioned_area_curve_coplanarity_uses_model_space_geometry() {
    crate::test_support::with_service_context(&[], |decode_ctx| {
        let mut ir = CadIr::empty();
        for (sequence, z) in [(1, 0.0), (3, 0.0)] {
            ir.geometry.curves.push(Curve::new(
                CurveId::mint(format!("iges:model:curve#D{sequence}")).expect("identity grammar"),
                CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                    cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                        Point3::new(0.0, 0.0, z),
                        Vector3::new(0.0, 0.0, 1.0),
                        Vector3::new(1.0, 0.0, 0.0),
                        1.0,
                    )
                    .unwrap(),
                )),
            ));
        }
        let pattern_plane = (Point3::new(0.0, 0.0, 0.0), Vector3::new(0.0, 0.0, 1.0));
        assert!(sectioned_area_curves_coplanar(
            &cadmpeg_ir::index::ModelIndex::new_model_only(&ir),
            [1, 3].into_iter(),
            pattern_plane,
            0.001,
            decode_ctx
        )
        .unwrap());
        if let CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve)) =
            &mut ir.geometry.curves[1].geometry
        {
            let center = circle_curve.center().get();
            let axis = circle_curve.frame().axis().as_raw();
            let ref_direction = circle_curve.frame().reference().as_raw();
            let radius = circle_curve.radius().get();
            let mut center = center;
            center.z = 0.01;
            *circle_curve = cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                center,
                *axis,
                *ref_direction,
                radius,
            )
            .unwrap();
        }
        assert!(!sectioned_area_curves_coplanar(
            &cadmpeg_ir::index::ModelIndex::new_model_only(&ir),
            [1, 3].into_iter(),
            pattern_plane,
            0.001,
            decode_ctx
        )
        .unwrap());

        let entry = |sequence, entity_type| DirectoryEntry {
            source_offset: 0,
            source_length: Some(160),
            sequence,
            entity_type,
            parameter_start: 0,
            structure: 0,
            line_font: Some(0),
            level: Some(0),
            view: Some(0),
            transform: 0,
            label_display: Some(0),
            status_padding_recovered: false,
            status: SourceStatus::from_codes([0, 0, 0, 0]),
            line_weight: Some(0),
            color: Some(0),
            parameter_line_count: 1,
            form: 0,
            reserved: [[b' '; 8]; 2],
            label: [b' '; 8],
            subscript: Some(0),
        };
        let boundary = entry(1, 100);
        let island = entry(3, 100);
        let entries = BTreeMap::from([(1, &boundary), (3, &island)]);
        let record_values = [
            TokenValue::Integer(230),
            TokenValue::Integer(1),
            TokenValue::Integer(2),
            TokenValue::real(0.0),
            TokenValue::real(0.0),
            TokenValue::real(0.0),
            TokenValue::real(std::f64::consts::FRAC_PI_4),
            TokenValue::real(0.0),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
        ];
        let record = ParameterRecord::from_test_tokens(
            5,
            1..2,
            Vec::new(),
            record_values.len(),
            record_values
                .into_iter()
                .map(|value| Token::from_test(value, 0..0))
                .collect(),
            Vec::new(),
        );
        assert!(sectioned_area_valid(
            &cadmpeg_ir::index::ModelIndex::new_model_only(&ir),
            &record,
            &entries,
            0,
            super::SectionedAreaContext {
                global_table: GlobalTable::V4_0,
                transform: Transform::identity(),
                length_factor: 1.0,
                resolution: 0.001
            },
            decode_ctx
        )
        .unwrap());
        assert!(!sectioned_area_valid(
            &cadmpeg_ir::index::ModelIndex::new_model_only(&ir),
            &record,
            &entries,
            0,
            super::SectionedAreaContext {
                global_table: GlobalTable::V5_0,
                transform: Transform::identity(),
                length_factor: 1.0,
                resolution: 0.001
            },
            decode_ctx
        )
        .unwrap());
        if let CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve)) =
            &mut ir.geometry.curves[0].geometry
        {
            let center = circle_curve.center().get();
            let axis = circle_curve.frame().axis().as_raw();
            let ref_direction = circle_curve.frame().reference().as_raw();
            let radius = circle_curve.radius().get();
            let mut center = center;
            center.z = 0.01;
            *circle_curve = cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                center,
                *axis,
                *ref_direction,
                radius,
            )
            .unwrap();
        }
        let translated_pattern_plane = Transform::affine([
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.01],
        ])
        .expect("affine transform");
        assert!(sectioned_area_valid(
            &cadmpeg_ir::index::ModelIndex::new_model_only(&ir),
            &record,
            &entries,
            0,
            super::SectionedAreaContext {
                global_table: GlobalTable::V5_0,
                transform: translated_pattern_plane,
                length_factor: 1.0,
                resolution: 0.001
            },
            decode_ctx
        )
        .unwrap());
    });
}

fn leader_entry(form: i64) -> DirectoryEntry {
    DirectoryEntry {
        parameter_start: 0,
        status: SourceStatus::from_codes([0, 0, 1, 0]),
        form,
        ..directory_target(1, 214)
    }
}

#[test]
fn a_dimension_record_links_a_note_of_each_admitted_form() {
    for form in [0, 6, 7, 8] {
        let result = decode(dimension_forms_file_with_note_form(form));
        let annotations =
            &result.ir().native.namespace_any("iges").unwrap().arenas()["annotations"];
        let mut dimensions = 0;
        for annotation in annotations {
            let fields = annotation.fields().unwrap();
            if fields["kind"].as_str().unwrap().ends_with("_dimension") {
                assert_eq!(fields["note"], "iges:presentation:annotation#D1", "{form}");
                dimensions += 1;
            }
        }
        assert_eq!(dimensions, 8);
    }
}

#[test]
fn decode_type230_form1_preserves_inverted_crosshatching() {
    let result = decode(inverted_sectioned_area_file());
    let annotations = iges_arena(&result, "annotations");
    assert_eq!(annotations.len(), 1);
    let section = &annotations[0];
    assert_eq!(section.fields().unwrap()["kind"], "sectioned_area");
    assert_eq!(section.fields().unwrap()["form"], 1);
    assert!(section.fields().unwrap()["boundary"].is_null());
    assert_eq!(
        section.fields().unwrap()["islands"][0],
        "iges:entity:directory#1"
    );
    assert_lossless(&result);
}

#[test]
fn type212_with_valid_noncanonical_use_flag_retains_note_and_refuses_undefined_flag() {
    for status in ["00000000", "00000200"] {
        let bytes = owned_test_file(&[OwnedTestEntity::new(
            212,
            0,
            "NOTE",
            status,
            "212,1,4,20.0,4.0,1,1.5707963267948966,0.0,0,0,0.0,0.0,0.0,4HTEST;",
        )]);
        let result = decode(bytes);
        assert_eq!(
            code_count(result.report(), IgesLossCode::EntityNotProjected),
            0,
            "status={status}: {:#?}",
            result.report().losses
        );
        assert_eq!(
            code_count(result.report(), IgesLossCode::DirectoryMetadataNoncanonical),
            1,
            "status={status}: {:#?}",
            result.report().losses
        );
        assert_eq!(iges_arena(&result, "annotations").len(), 1);
        assert_eq!(result.ir().model.pmi.len(), 1);
    }

    // Undefined use flag (06 in IGES 4.0) remains refused
    let global_v4 = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,7Hproduct,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,6,0;";
    let invalid = decode(owned_test_file_with_global(
        &[OwnedTestEntity::new(
            212,
            0,
            "NOTE",
            "00000600",
            "212,1,4,20.0,4.0,1,1.5707963267948966,0.0,0,0,0.0,0.0,0.0,4HTEST;",
        )],
        global_v4,
    ));
    assert!(
        invalid.report().losses.iter().any(|loss| {
            loss.message
                .contains("Entity Use Flag 06 is outside the effective specification family")
        }),
        "{:#?}",
        invalid.report().losses
    );
    assert!(invalid.ir().model.pmi.is_empty());
}

#[test]
fn iges_4_0_point_dimension_rejects_type_106_form_63_enclosure() {
    let global_v4 = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,7Hproduct,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,6,0;";
    let result = decode(owned_test_file_with_global(
        &[
            OwnedTestEntity::new(
                212,
                0,
                "NOTE",
                "00010100",
                "212,1,4,20.0,4.0,1,1.5707963267948966,0.0,0,0,0.0,0.0,0.0,4HTEST;",
            ),
            OwnedTestEntity::new(
                214,
                1,
                "LEAD",
                "00010100",
                "214,3,0.1,0.1,0.0,0.0,0.0,1.0,1.0,2.0,2.0;",
            ),
            OwnedTestEntity::new(
                106,
                63,
                "ENCL",
                "00010100",
                "106,1,4,0.0,0.0,0.0,1.0,0.0,1.0,1.0,0.0,0.0,0.0;",
            ),
            OwnedTestEntity::new(220, 0, "PTDIM", "00000100", "220,1,3,5;"),
        ],
        global_v4,
    ));
    let annotations = iges_arena(&result, "annotations");
    let ptdim = annotations
        .iter()
        .find(|item| item.id() == "iges:presentation:annotation#D7")
        .expect("point dimension native record");
    assert!(
        ptdim.fields().unwrap()["enclosure"].is_null(),
        "expected enclosure to be rejected in IGES 4.0: {:#?}",
        ptdim.fields().unwrap()
    );
}
