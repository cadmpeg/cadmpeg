// SPDX-License-Identifier: Apache-2.0

use super::assert_case_no_groups;
use super::assert_case_sole_groups;
use super::assert_no_groups;
use super::assert_sole_groups;
use super::assert_unambiguous_association;
use super::association_links;
use super::by_sequence;
use super::dir_entries;
use super::directory_target_with_form;
use super::integer_parameter_record;
use super::parsed_record;
use super::reports_ambiguous_boundary;
use crate::parameter::analyze_trailing_pointer_groups_for_global_table;
use crate::parameter::entity_primary_end;
use crate::test_support::decode;
use crate::test_support::directory_target;
use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};

#[test]
fn type126_entity_table_boundary_uses_k_and_degree() {
    for (form, k, degree) in [(0_i64, 0_i64, 0_i64), (0, 1, 1), (3, 2, 1), (5, 3, 2)] {
        let entries = dir_entries(&[(1, 402, 0), (3, 126, form)]);
        let directory = by_sequence(&entries);
        let expected_start =
            18 + usize::try_from(k).unwrap() * 5 + usize::try_from(degree).unwrap();
        let mut values = vec![0_i64; expected_start + 3];
        values[0] = 126;
        values[1] = k;
        values[2] = degree;
        values[expected_start] = 1;
        values[expected_start + 1] = 1;
        assert_sole_groups(
            &integer_parameter_record(3, &values),
            &directory,
            expected_start,
            &[1],
            &[],
        );
    }
}

#[test]
fn type126_and_112_boundaries_precede_valid_generic_alternatives_and_reject_malformed_counts() {
    const DIR_126: &[(u32, i64, i64)] = &[
        (1, 402, 0),
        (7, 402, 0),
        (21, 402, 0),
        (23, 402, 0),
        (25, 126, 0),
    ];
    let entries_126 = dir_entries(DIR_126);
    let dir_126 = by_sequence(&entries_126);
    let base_126 = [
        126, 1, 1, 0, 0, 1, 0, 18, 21, 23, 23, 21, 21, 21, 21, 21, 23, 21, 21, 21, 23, 1, 1, 1, 1,
        7, 0,
    ];
    assert_case_sole_groups(
        "type126_entity_table_boundary_precedes_valid_generic_alternative",
        &integer_parameter_record(25, &base_126),
        &dir_126,
        24,
        &[7],
        &[],
    );
    for (k, degree) in [(0_i64, 1_i64), (-1, 0), (1, -1)] {
        let mut values = base_126;
        values[1] = k;
        values[2] = degree;
        assert_case_no_groups(
            "type126_malformed_k_or_degree_does_not_enable_generic_recovery",
            &integer_parameter_record(25, &values),
            &dir_126,
        );
    }

    for (segment_count, expected_start) in [(1_i64, 31_usize), (2, 44)] {
        let entries = dir_entries(&[(1, 402, 0), (3, 112, 0)]);
        let directory = by_sequence(&entries);
        let mut values = vec![0_i64; expected_start + 3];
        values[0] = 112;
        values[1] = 3;
        values[3] = 3;
        values[4] = segment_count;
        values[expected_start] = 1;
        values[expected_start + 1] = 1;
        assert_case_sole_groups(
            "type112_entity_table_boundary_uses_segment_count",
            &integer_parameter_record(3, &values),
            &directory,
            expected_start,
            &[1],
            &[],
        );
    }

    const DIR_112: &[(u32, i64, i64)] = &[
        (1, 402, 0),
        (7, 402, 0),
        (15, 402, 0),
        (17, 402, 0),
        (39, 402, 0),
        (41, 112, 0),
    ];
    let entries_112 = dir_entries(DIR_112);
    let dir_112 = by_sequence(&entries_112);
    let base_112 = [
        112, 3, 0, 3, 1, 1, 3, 25, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 39, 17, 7, 1, 15, 17, 7, 1, 15,
        17, 7, 1, 1, 1, 0,
    ];
    assert_case_sole_groups(
        "type112_entity_table_boundary_precedes_valid_generic_alternatives",
        &integer_parameter_record(41, &base_112),
        &dir_112,
        31,
        &[1],
        &[],
    );
    for segment_count in [0_i64, -1] {
        let mut values = base_112;
        values[4] = segment_count;
        assert_case_no_groups(
            "type112_malformed_segment_count_does_not_enable_generic_recovery",
            &integer_parameter_record(41, &values),
            &dir_112,
        );
    }
}

#[test]
fn type106_entity_table_boundary_uses_interpretation_width() {
    let cases = [
        (1_i64, 1_i64, 2_usize, 2_usize),
        (2, 2, 2, 3),
        (3, 3, 2, 6),
        (11, 1, 2, 2),
        (12, 2, 2, 3),
        (13, 3, 2, 6),
        (20, 1, 2, 2),
        (21, 1, 2, 2),
        (31, 1, 2, 2),
        (32, 1, 2, 2),
        (33, 1, 2, 2),
        (34, 1, 2, 2),
        (35, 1, 2, 2),
        (36, 1, 2, 2),
        (37, 1, 2, 2),
        (38, 1, 2, 2),
        (40, 1, 3, 2),
        (63, 1, 2, 2),
    ];

    for (form, interpretation, tuple_count, tuple_width) in cases {
        let mut values = vec![
            106,
            interpretation,
            i64::try_from(tuple_count).expect("test tuple count fits i64"),
        ];
        if interpretation == 1 {
            values.push(0);
        }
        values.extend(std::iter::repeat_n(0, tuple_count * tuple_width));
        values.extend([1, 1, 0]);
        let expected_start = match interpretation {
            1 => 4 + tuple_count * 2,
            2 => 3 + tuple_count * 3,
            3 => 3 + tuple_count * 6,
            _ => panic!("unexpected branch"),
        };
        let association = directory_target(1, 402);
        let copious = directory_target_with_form(3, 106, form);
        let directory = by_sequence([&association, &copious]);
        assert_sole_groups(
            &integer_parameter_record(3, &values),
            &directory,
            expected_start,
            &[1],
            &[],
        );
    }
}

#[test]
fn type106_form_interpretation_mismatch_does_not_enable_generic_recovery() {
    let entries = dir_entries(&[(1, 402, 0), (3, 106, 11)]);
    let directory = by_sequence(&entries);
    assert_no_groups(&parsed_record(3, "106, 2, 1, 1, 1, 0"), &directory);
}

#[test]
fn type106_form63_rejects_nonplanar_interpretation_for_boundary_recovery() {
    let entries = dir_entries(&[(1, 402, 0), (3, 106, 63)]);
    let directory = by_sequence(&entries);
    assert_no_groups(
        &parsed_record(3, "106, 2, 2, 0, 0, 0, 0, 0, 0, 1, 1, 0"),
        &directory,
    );
}

#[test]
fn type116_entity_table_boundary_keeps_defaulted_display_pointer_slot() {
    let entries = dir_entries(&[(1, 402, 0), (3, 116, 0)]);
    let directory = by_sequence(&entries);
    for spec in ["116, 1, 2, 3, 0, 1, 1, 0", "116, 1, 2, 3, , 1, 1, 0"] {
        assert_sole_groups(&parsed_record(3, spec), &directory, 5, &[1], &[]);
    }
}

#[test]
fn multiple_valid_trailing_pointer_group_boundaries_are_ambiguous() {
    let entries = dir_entries(&[(1, 402, 0)]);
    let directory = by_sequence(&entries);
    let record = parsed_record(1, "116, 0, 0, 2, 1, 1, 0");
    let analysis = analyze_trailing_pointer_groups_for_global_table(
        &record,
        &directory,
        crate::global::GlobalTable::V5Later,
    );
    assert_eq!(
        analysis.candidate_count(&record, entity_primary_end(&record, &directory)),
        2
    );
    assert_eq!(analysis.valid_candidate_count(), 2);
    assert!(analysis.groups().is_none());
}

#[test]
fn decode_uses_type116_boundary_without_assigning_malformed_groups() {
    let result = decode(owned_test_file(&[
        OwnedTestEntity::new(116, 0, "BAD", "00000000", "116,4,3,3,3,3,0;"),
        OwnedTestEntity::new(402, 0, "ASSOC", "00000000", "402;"),
    ]));

    assert_eq!(result.ir().geometry.points.len(), 1);
    assert!(!reports_ambiguous_boundary(&result));
    let source = result.ir().native.namespace_any("iges").unwrap().arenas()["entities"]
        .iter()
        .find(|record| record.id() == "iges:entity:directory#1")
        .unwrap();
    assert!(source.fields().unwrap()["association_links"]
        .as_array()
        .unwrap()
        .is_empty());
    assert!(source.fields().unwrap()["property_links"]
        .as_array()
        .unwrap()
        .is_empty());
    assert_eq!(
        crate::test_support::native_parameters(&result, source)
            .as_array()
            .unwrap()
            .len(),
        7
    );
}

#[test]
fn decode_uses_curve_entity_boundaries_for_form7_associations() {
    for (name, entities, source_id, assoc_id) in [
        (
            "decode_uses_type116_entity_boundary_for_explicit_and_omitted_display_pointer (explicit)",
            vec![
                OwnedTestEntity::new(402, 7, "GROUP", "00000000", "402,1,3;"),
                OwnedTestEntity::new(116, 0, "POINT", "00000000", "116,1,2,3,0,1,1,0;"),
            ],
            "iges:entity:directory#3",
            "iges:entity:directory#1",
        ),
        (
            "decode_uses_type116_entity_boundary_for_explicit_and_omitted_display_pointer (omitted)",
            vec![
                OwnedTestEntity::new(402, 7, "GROUP", "00000000", "402,1,3;"),
                OwnedTestEntity::new(116, 0, "POINT", "00000000", "116,1,2,3,,1,1,0;"),
            ],
            "iges:entity:directory#3",
            "iges:entity:directory#1",
        ),
        (
            "decode_uses_type102_entity_boundary_for_form7_association",
            vec![
                OwnedTestEntity::new(402, 7, "GROUP", "00000000", "402,1,7;"),
                OwnedTestEntity::new(110, 0, "LINEA", "00010000", "110,0,0,0,1,0,0;"),
                OwnedTestEntity::new(110, 0, "LINEB", "00010000", "110,1,0,0,2,0,0;"),
                OwnedTestEntity::new(102, 0, "COMPOS", "00000000", "102,2,3,5,1,1,0;"),
            ],
            "iges:entity:directory#7",
            "iges:entity:directory#1",
        ),
        (
            "decode_uses_type106_entity_boundary_for_form7_association",
            vec![
                OwnedTestEntity::new(402, 7, "GROUP", "00000000", "402,1,3;"),
                OwnedTestEntity::new(106, 11, "PATH", "00000000", "106,1,2,0,0,0,1,0,1,1,0;"),
            ],
            "iges:entity:directory#3",
            "iges:entity:directory#1",
        ),
        (
            "decode_uses_type123_entity_boundary_for_form7_association",
            vec![
                OwnedTestEntity::new(402, 7, "GROUP", "00000000", "402,1,3;"),
                OwnedTestEntity::new(123, 0, "DIRECT", "00010000", "123,0,0,2,1,1,0;"),
            ],
            "iges:entity:directory#3",
            "iges:entity:directory#1",
        ),
        (
            "decode_uses_type110_entity_boundary_for_form7_association",
            vec![
                OwnedTestEntity::new(402, 7, "GROUPA", "00000000", "402,1,5;"),
                OwnedTestEntity::new(402, 7, "GROUPB", "00000000", "402,1,5;"),
                OwnedTestEntity::new(110, 0, "LINE", "00010000", "110,7,3,3,1,3,3,1,3,0;"),
            ],
            "iges:entity:directory#5",
            "iges:entity:directory#3",
        ),
    ] {
        let result = decode(owned_test_file(&entities));
        assert!(!reports_ambiguous_boundary(&result), "{name}");
        assert_unambiguous_association(&result, source_id, assoc_id);
    }
}

#[test]
fn decode_uses_type402_entity_boundary_for_group_forms() {
    for form in [1_i64, 7, 14, 15] {
        let result = decode(owned_test_file(&[
            OwnedTestEntity::new(402, form, "GROUP", "00000000", "402,2,3,5,1,7,0;"),
            OwnedTestEntity::new(116, 0, "MEMBER1", "00000000", "116,0,0,0,0,1,1,0;"),
            OwnedTestEntity::new(402, 7, "MEMBER2", "00000000", "402,1,3,1,1,0;"),
            OwnedTestEntity::new(402, 7, "ASSOC", "00000000", "402,1,5;"),
        ]));

        assert!(
            result.report().losses.is_empty(),
            "Form {form}: {:#?}",
            result.report().losses
        );
        let native = result.ir().native.namespace_any("iges").unwrap();
        let source = native.arenas()["entities"]
            .iter()
            .find(|record| record.id() == "iges:entity:directory#1")
            .unwrap();
        assert_eq!(
            source.fields().unwrap()["association_links"]
                .as_array()
                .unwrap(),
            &[cadmpeg_core::json!("iges:entity:directory#7")]
        );
        let group = native.arenas()["groups"]
            .iter()
            .find(|record| record.fields().unwrap()["source_entity"] == "iges:entity:directory#1")
            .unwrap();
        assert_eq!(group.fields().unwrap()["declared_member_count"], 2);
        assert_eq!(
            group.fields().unwrap()["members"].as_array().unwrap(),
            &[
                cadmpeg_core::json!("iges:entity:directory#3"),
                cadmpeg_core::json!("iges:entity:directory#5"),
            ]
        );
        assert_eq!(group.fields().unwrap()["ordered"], matches!(form, 14 | 15));
        assert_eq!(
            group.fields().unwrap()["back_pointers_required"],
            matches!(form, 1 | 14)
        );
    }
}

#[test]
fn decode_uses_type126_entity_boundary_for_form7_association() {
    for form in 0_i64..=5 {
        let result = decode(owned_test_file(&[
            OwnedTestEntity::new(402, 7, "GROUP", "00000000", "402,1,3;"),
            OwnedTestEntity::new(
                126,
                form,
                "NURBS",
                "00010000",
                "126,1,1,1,0,1,0,0,0,1,1,1,1,0,0,0,2,0,0,0,1,0,0,1,1,1,0;",
            ),
        ]));

        assert!(result.report().losses.is_empty(), "Form {form}");
        assert_eq!(result.ir().geometry.curves.len(), 1, "Form {form}");
        assert_eq!(
            association_links(&result, "iges:entity:directory#3"),
            cadmpeg_core::json!(["iges:entity:directory#1"]),
            "Form {form}"
        );
    }
}

#[test]
fn decode_uses_type112_entity_boundary_for_form7_association() {
    let result = decode(owned_test_file(&[
        OwnedTestEntity::new(402, 7, "GROUP", "00000000", "402,1,3;"),
        OwnedTestEntity::new(
            112,
            0,
            "SPLINE",
            "00010000",
            "112,3,0,3,1,1,3,25,1,1,1,1,1,1,1,1,1,1,1,39,17,7,1,15,17,7,1,15,17,7,1,1,1,0;",
        ),
    ]));

    assert!(!reports_ambiguous_boundary(&result));
    assert_eq!(result.ir().geometry.curves.len(), 1);
    assert_eq!(
        association_links(&result, "iges:entity:directory#3"),
        cadmpeg_core::json!(["iges:entity:directory#1"])
    );
}
