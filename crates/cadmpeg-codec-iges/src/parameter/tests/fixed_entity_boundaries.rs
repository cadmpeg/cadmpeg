// SPDX-License-Identifier: Apache-2.0

use super::assert_case_no_groups;
use super::assert_case_sole_groups;
use super::assert_case_wrong_and_truncated;
use super::assert_sole_boundary;
use super::by_sequence;
use super::dir_entries;
use super::directory_target_with_form;
use super::parsed_record;
use super::valid_generic_starts;
use crate::parameter::entity_primary_end;

#[test]
fn fixed_entity_boundaries_follow_primary_fields() {
    type Row<'a> = (
        &'a str,
        u32,
        i64,
        &'a [i64],
        &'a [(u32, i64, i64)],
        usize,
        &'a [u32],
        &'a [u32],
        &'a [&'a str],
    );
    let cases: &[Row<'_>] = &[
        (
            "type124_forms_follow_twelve_primary_fields",
            9,
            124,
            &[0, 1, 10, 11, 12],
            &[(3, 212, 0), (7, 406, 0)],
            13,
            &[3],
            &[7],
            &[
                "124, 1, 0, 0, 1, 0, 1, 0, 2, 0, 0, 1, 3, 1, 3, 1, 7",
                "124, , , , , , , , , , , , , 1, 3, 1, 7",
            ],
        ),
        (
            "type125_forms_follow_six_primary_fields",
            11,
            125,
            &[0, 1, 2, 3, 4],
            &[(5, 212, 0), (9, 406, 0)],
            7,
            &[5],
            &[9],
            &["125, 10, 20, 3, 4, 0, 0, 1, 5, 1, 9"],
        ),
        (
            "type118_forms_follow_four_primary_fields",
            11,
            118,
            &[0, 1],
            &[(5, 212, 0), (9, 406, 0)],
            5,
            &[5],
            &[9],
            &["118, 3, 7, 0, 0, 1, 5, 1, 9", "118, 3, 7, , , 1, 5, 1, 9"],
        ),
        (
            "type120_form0_follows_four_primary_fields",
            11,
            120,
            &[0],
            &[(5, 212, 0), (9, 406, 0)],
            5,
            &[5],
            &[9],
            &["120, 3, 7, 0, 1, 1, 5, 1, 9"],
        ),
        (
            "type122_form0_follows_four_primary_fields",
            11,
            122,
            &[0],
            &[(5, 212, 0), (9, 406, 0)],
            5,
            &[5],
            &[9],
            &["122, 3, 0, 1, 1, 1, 5, 1, 9"],
        ),
        (
            "type182_form0_follows_four_primary_fields",
            13,
            182,
            &[0],
            &[(7, 180, 0), (9, 212, 0), (11, 406, 0)],
            5,
            &[9],
            &[11],
            &["182, 7, 1, 2, 3, 1, 9, 1, 11"],
        ),
        (
            "type186_form0_follows_void_shell_pairs",
            61,
            186,
            &[0],
            &[(1, 212, 0), (3, 212, 0), (57, 514, 0), (59, 406, 0)],
            4,
            &[3],
            &[59],
            &["186, 57, 1, 0, 1, 3, 1, 59"],
        ),
    ];

    for &(name, seq, entity_type, forms, base_dir, start, assocs, props, records) in cases {
        for &form in forms {
            let mut entries = dir_entries(base_dir);
            entries.push(directory_target_with_form(seq, entity_type, form));
            let directory = by_sequence(&entries);
            for &spec in records {
                assert_case_sole_groups(
                    name,
                    &parsed_record(seq, spec),
                    &directory,
                    start,
                    assocs,
                    props,
                );
            }
        }
    }
}

#[test]
fn fixed_entity_table_boundaries_precede_valid_generic_alternatives() {
    type Row<'a> = (
        &'a str,
        u32,
        i64,
        &'a [i64],
        &'a [(u32, i64, i64)],
        &'a str,
        &'a [usize],
        usize,
        &'a [u32],
        &'a [u32],
    );
    let cases: &[Row<'_>] = &[
        (
            "type124_table_boundary_precedes_valid_generic_alternative",
            9,
            124,
            &[0, 1, 10, 11, 12],
            &[(1, 212, 0), (3, 212, 0), (7, 406, 0)],
            "124, 1, 0, 0, 1, 0, 1, 0, 2, 0, 0, 1, 2, 1, 3, 1, 7",
            &[12, 13],
            13,
            &[3],
            &[7],
        ),
        (
            "type118_table_boundary_precedes_valid_generic_alternative",
            11,
            118,
            &[0, 1],
            &[(1, 212, 0), (5, 212, 0), (9, 406, 0)],
            "118, 3, 7, 0, 2, 1, 5, 1, 9",
            &[4, 5],
            5,
            &[5],
            &[9],
        ),
        (
            "type120_table_boundary_precedes_valid_generic_alternative",
            11,
            120,
            &[0],
            &[
                (1, 212, 0),
                (3, 110, 0),
                (5, 212, 0),
                (7, 110, 0),
                (9, 406, 0),
            ],
            "120, 3, 7, 0, 2, 1, 5, 1, 9",
            &[4, 5],
            5,
            &[5],
            &[9],
        ),
        (
            "type122_table_boundary_precedes_valid_generic_alternative",
            11,
            122,
            &[0],
            &[(1, 212, 0), (3, 110, 0), (5, 212, 0), (9, 406, 0)],
            "122, 3, 0, 1, 2, 1, 5, 1, 9",
            &[4, 5],
            5,
            &[5],
            &[9],
        ),
        (
            "type182_table_boundary_precedes_valid_generic_alternative",
            13,
            182,
            &[0],
            &[(1, 212, 0), (7, 180, 0), (9, 212, 0), (11, 406, 0)],
            "182, 7, 1, 2, 2, 1, 9, 1, 11",
            &[4, 5],
            5,
            &[9],
            &[11],
        ),
        (
            "type186_table_boundary_precedes_valid_generic_alternative",
            115,
            186,
            &[0],
            &[
                (1, 212, 0),
                (3, 212, 0),
                (57, 514, 0),
                (111, 514, 0),
                (113, 406, 0),
            ],
            "186, 57, 1, 1, 111, 2, 1, 3, 1, 113",
            &[5, 6],
            6,
            &[3],
            &[113],
        ),
    ];

    for &(name, seq, entity_type, forms, base_dir, spec, expected_generic, start, assocs, props) in
        cases
    {
        for &form in forms {
            let mut entries = dir_entries(base_dir);
            entries.push(directory_target_with_form(seq, entity_type, form));
            let directory = by_sequence(&entries);
            let record = parsed_record(seq, spec);
            assert_eq!(
                valid_generic_starts(&record, &directory),
                expected_generic,
                "{name} Form {form}"
            );
            assert_case_sole_groups(name, &record, &directory, start, assocs, props);
        }
    }
}

#[test]
fn fixed_entity_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover() {
    type Row<'a> = (
        &'a str,
        u32,
        i64,
        &'a [i64],
        &'a [(u32, i64, i64)],
        usize,
        &'a [&'a str],
        &'a [&'a str],
    );
    let cases: &[Row<'_>] = &[
        (
            "type124_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover",
            9,
            124,
            &[0, 1, 10, 11, 12],
            &[(3, 212, 0), (7, 406, 0)],
            13,
            &["124, 1, 0, 0, 1, 0, 1, 'bad', 2, 0, 0, 1, 3, 1, 3, 1, 7"],
            &[
                "124, 1, 0, 0, 1, 0, 1, 0, 2, 0, 0, 1",
                "124, 1, 0, 0, 1, 0, 1, 0, 2, 0, 0, 1, 3, 1, 3, 1",
            ],
        ),
        (
            "type118_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover",
            11,
            118,
            &[0, 1],
            &[(5, 212, 0), (9, 406, 0)],
            5,
            &["118, 3, 7, 'bad', 0, 1, 5, 1, 9"],
            &["118, 3, 7, 0", "118, 3, 7, 0, 0, 1, 5, 1"],
        ),
        (
            "type120_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover",
            11,
            120,
            &[0],
            &[(5, 212, 0), (9, 406, 0)],
            5,
            &["120, 3, 7, 0, 'bad', 1, 5, 1, 9"],
            &["120, 3, 7, 0", "120, 3, 7, 0, 1, 1, 5, 1"],
        ),
        (
            "type122_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover",
            11,
            122,
            &[0],
            &[(5, 212, 0), (9, 406, 0)],
            5,
            &["122, 3, 0, 1, 'bad', 1, 5, 1, 9"],
            &["122, 3, 0, 1", "122, 3, 0, 1, 1, 1, 5, 1"],
        ),
        (
            "type182_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover",
            13,
            182,
            &[0],
            &[(7, 180, 0), (9, 212, 0), (11, 406, 0)],
            5,
            &["182, 7, 1, 2, 'bad', 1, 9, 1, 11"],
            &["182, 7, 1, 2", "182, 7, 1, 2, 3, 1, 9, 1"],
        ),
        (
            "type186_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover",
            115,
            186,
            &[0],
            &[
                (1, 212, 0),
                (3, 212, 0),
                (57, 514, 0),
                (111, 514, 0),
                (113, 406, 0),
            ],
            6,
            &[
                "186, 57, 1, 1, 111, 'bad', 1, 3, 1, 113",
                "186, 57, 1, 1, 111, 2.5, 1, 3, 1, 113",
            ],
            &[
                "186, 57, 1, 1",
                "186, 57, 1, 1, 111, 0, 1, 3, 1",
                "186, 57, 1, -1, 1, 3, 1, 113",
            ],
        ),
    ];

    for &(name, seq, entity_type, forms, base_dir, start, wrong, truncated) in cases {
        for &form in forms {
            let mut entries = dir_entries(base_dir);
            entries.push(directory_target_with_form(seq, entity_type, form));
            let directory = by_sequence(&entries);
            assert_case_wrong_and_truncated(name, seq, &directory, start, wrong, truncated);
        }
    }
}

#[test]
fn type_brep_entity_table_boundaries_follow_counted_and_nested_lists() {
    for (entity_type, form, spec, expected_start) in [
        (502_i64, 1_i64, "502, 1, 0, 0, 0, 1, 1, 1, 3", 5_usize),
        (504, 1, "504, 1, 1, 5, 1, 7, 1, 1, 1, 1, 3", 7),
        (508, 1, "508, 1, 0, 5, 1, 1, 0, 1, 1, 1, 3", 7),
        (508, 1, "508, 1, 0, 5, 1, 1, 1, 0, 7, 1, 1, 1, 3", 9),
        (
            508,
            1,
            "508, 2, 0, 5, 1, 1, 1, 0, 7, 0, 5, 1, 1, 0, 1, 1, 1, 3",
            14,
        ),
        (510, 1, "510, 5, 1, 1, 1, 1, 1, 1, 3", 5),
        (514, 1, "514, 1, 5, 1, 1, 1, 1, 3", 4),
        (514, 2, "514, 1, 5, 1, 1, 1, 1, 3", 4),
    ] {
        let entries = dir_entries(&[(1, 212, 0), (3, 406, 0), (9, entity_type, form)]);
        let directory = by_sequence(&entries);
        assert_case_sole_groups(
            "type_brep_entity_table_boundaries_follow_counted_and_nested_lists",
            &parsed_record(9, spec),
            &directory,
            expected_start,
            &[1],
            &[3],
        );
    }
}

#[test]
fn type_brep_table_boundaries_precede_valid_generic_alternatives() {
    for (entity_type, form, spec, expected_start) in [
        (502_i64, 1_i64, "502, 1, 0, 0, 2, 1, 1, 1, 3", 5_usize),
        (504, 1, "504, 1, 1, 5, 1, 7, 2, 1, 1, 1, 3", 7),
        (508, 1, "508, 1, 0, 5, 1, 1, 1, 0, 2, 1, 1, 1, 3", 9),
        (510, 1, "510, 5, 1, 2, 2, 1, 1, 1, 3", 5),
        (514, 1, "514, 1, 5, 2, 1, 1, 1, 3", 4),
    ] {
        let entries = dir_entries(&[(1, 212, 0), (3, 406, 0), (9, entity_type, form)]);
        let directory = by_sequence(&entries);
        let record = parsed_record(9, spec);
        let starts = valid_generic_starts(&record, &directory);
        assert!(
            starts.contains(&(expected_start - 1)),
            "Type {entity_type} Form {form}: generic starts {starts:?}"
        );
        assert_sole_boundary(&record, &directory, expected_start);
    }
}

#[test]
fn type_brep_malformed_count_or_nested_span_does_not_enable_generic_recovery() {
    for (entity_type, form, spec) in [
        (502_i64, 1_i64, "502, 0, 1, 1, 1, 1, 1, 1, 3"),
        (504, 1, "504, -1, 1, 1, 1, 1, 1, 1, 1, 1, 3"),
        (508, 1, "508, 1, 0, 5, 1, 1, i64::MAX, 1, 1, 1, 3"),
        (510, 1, "510, 5, 'bad', 1, 1, 1, 1, 3"),
        (514, 2, "514, 0, 5, 1, 1, 1, 1, 3"),
    ] {
        let entries = dir_entries(&[(1, 212, 0), (3, 406, 0), (9, entity_type, form)]);
        let directory = by_sequence(&entries);
        let record = parsed_record(9, spec);
        assert_eq!(
            entity_primary_end(&record, &directory),
            Some(record.tokens.len()),
            "Type {entity_type} Form {form}"
        );
        assert_case_no_groups(
            "type_brep_malformed_count_or_nested_span_does_not_enable_generic_recovery",
            &record,
            &directory,
        );
    }
}
