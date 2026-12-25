// SPDX-License-Identifier: Apache-2.0

use super::assert_case_sole_boundary;
use super::assert_case_sole_groups;
use super::assert_case_wrong_and_truncated;
use super::by_sequence;
use super::dir_entries;
use super::directory_target_with_form;
use super::generic_starts;
use super::parsed_record;
use super::valid_generic_starts;

#[test]
fn envelope_fixed_field_boundaries_follow_primary_fields() {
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
            "type132_fixed_primary_boundary_follows_fourteen_fields",
            7,
            132,
            &[0],
            &[(3, 212, 0)],
            15,
            &[3],
            &[],
            &["132, 1.0, 2.0, 3.0, 0, 101, 1, 'C1', 0, 'PORT', 0, 42, 1, 0, 0, 1, 3, 0"],
        ),
        (
            "type202_form0_boundary_follows_eight_primary_fields",
            9,
            202,
            &[0],
            &[(1, 212, 0), (5, 406, 0)],
            9,
            &[1],
            &[5],
            &["202, 1, 0, 0, 0, 0, 2, 3, 5, 1, 1, 1, 5"],
        ),
        (
            "type204_form0_follows_seven_fixed_primary_fields",
            13,
            204,
            &[0],
            &[(3, 212, 0), (11, 406, 0)],
            8,
            &[3],
            &[11],
            &["204, 1, 5, 0, 7, 9, 0, 0, 1, 3, 1, 11"],
        ),
        (
            "type206_form0_follows_five_fixed_primary_fields",
            11,
            206,
            &[0],
            &[(3, 212, 0), (9, 406, 0)],
            6,
            &[3],
            &[9],
            &["206, 1, 5, 0, 10, 20, 1, 3, 1, 9"],
        ),
        (
            "type216_forms_share_five_fixed_primary_field_boundary",
            11,
            216,
            &[0, 1, 2],
            &[(7, 212, 0), (9, 406, 0)],
            6,
            &[7],
            &[9],
            &["216, 1, 3, 5, 0, 0, 1, 7, 1, 9"],
        ),
        (
            "type220_form0_follows_three_fixed_primary_fields",
            13,
            220,
            &[0],
            &[(9, 212, 0), (11, 406, 0)],
            4,
            &[9],
            &[11],
            &["220, 1, 3, 0, 1, 9, 1, 11"],
        ),
        (
            "type222_forms_follow_fixed_primary_fields (form 0)",
            11,
            222,
            &[0],
            &[(7, 212, 0), (9, 406, 0)],
            5,
            &[7],
            &[9],
            &["222, 1, 3, 10, 20, 1, 7, 1, 9"],
        ),
        (
            "type222_forms_follow_fixed_primary_fields (form 1)",
            11,
            222,
            &[1],
            &[(7, 212, 0), (9, 406, 0)],
            6,
            &[7],
            &[9],
            &[
                "222, 1, 3, 10, 20, 0, 1, 7, 1, 9",
                "222, 1, 3, 10, 20, 5, 1, 7, 1, 9",
            ],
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
fn envelope_fixed_field_table_boundaries_precede_valid_generic_alternatives() {
    type Row<'a> = (
        &'a str,
        u32,
        &'a [(u32, i64, i64)],
        &'a str,
        bool,
        &'a [usize],
        usize,
        Option<(&'a [u32], &'a [u32])>,
    );
    let cases: &[Row<'_>] = &[
        (
            "type132_table_boundary_precedes_valid_generic_alternative",
            9,
            &[
                (1, 212, 0),
                (3, 212, 0),
                (5, 406, 0),
                (7, 406, 0),
                (9, 132, 0),
            ],
            "132, 1.0, 2.0, 3.0, 0, 101, 1, 'C1', 0, 'PORT', 0, 42, 1, 0, 2, 1, 3, 2, 5, 7",
            false,
            &[14, 15],
            15,
            Some((&[3], &[5, 7])),
        ),
        (
            "type202_form0_boundary_precedes_generic_candidate",
            9,
            &[(1, 212, 0), (5, 406, 0), (9, 202, 0)],
            "202, 1, 0, 0, 0, 0, 2, 3, 2, 1, 1, 1, 5",
            true,
            &[8, 9],
            9,
            None,
        ),
        (
            "type204_table_boundary_precedes_valid_generic_alternative",
            13,
            &[(1, 212, 0), (3, 212, 0), (11, 406, 0), (13, 204, 0)],
            "204, 1, 5, 0, 7, 9, 0, 2, 1, 3, 1, 11",
            true,
            &[7, 8],
            8,
            Some((&[3], &[11])),
        ),
        (
            "type206_table_boundary_precedes_valid_generic_alternative",
            11,
            &[(1, 212, 0), (3, 212, 0), (9, 406, 0), (11, 206, 0)],
            "206, 1, 5, 0, 10, 2, 1, 3, 1, 9",
            true,
            &[5, 6],
            6,
            Some((&[3], &[9])),
        ),
        (
            "type216_table_boundary_precedes_valid_generic_alternative",
            11,
            &[(1, 212, 0), (7, 212, 0), (9, 406, 0), (11, 216, 2)],
            "216, 1, 3, 5, 0, 2, 1, 7, 1, 9",
            true,
            &[5, 6],
            6,
            Some((&[7], &[9])),
        ),
        (
            "type220_table_boundary_precedes_valid_generic_alternative",
            13,
            &[(1, 212, 0), (9, 212, 0), (11, 406, 0), (13, 220, 0)],
            "220, 1, 3, 2, 1, 9, 1, 11",
            true,
            &[3, 4],
            4,
            Some((&[9], &[11])),
        ),
        (
            "type222_form0_table_boundary_precedes_valid_generic_alternative",
            11,
            &[(1, 212, 0), (7, 212, 0), (9, 406, 0), (11, 222, 0)],
            "222, 1, 3, 10, 2, 1, 7, 1, 9",
            true,
            &[4, 5],
            5,
            Some((&[7], &[9])),
        ),
    ];

    for &(name, seq, dir, spec, use_valid_starts, expected_generic, start, groups) in cases {
        let entries = dir_entries(dir);
        let directory = by_sequence(&entries);
        let record = parsed_record(seq, spec);
        let starts = if use_valid_starts {
            valid_generic_starts(&record, &directory)
        } else {
            generic_starts(&record)
        };
        assert_eq!(starts, expected_generic, "{name}");
        match groups {
            Some((assocs, props)) => {
                assert_case_sole_groups(name, &record, &directory, start, assocs, props);
            }
            None => {
                assert_case_sole_boundary(name, &record, &directory, start);
            }
        }
    }
}

#[test]
fn envelope_fixed_field_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover() {
    type Row<'a> = (
        &'a str,
        u32,
        &'a [(u32, i64, i64)],
        usize,
        &'a [&'a str],
        &'a [&'a str],
    );
    let cases: &[Row<'_>] = &[
        ("type132_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover", 7,
            &[(3, 212, 0), (7, 132, 0)], 15,
            &["132, 'bad', 2, 3, 0, 999, 1, 'C1', 0, 'PORT', 0, 42, 1, 0, 0, 1, 3, 0"],
            &["132, 1, 2, 3, 0, 101, 1, 0, 0, 0, 0, 42, 1, 0", "132, 1, 2, 3, 0, 101, 1, 0, 0, 0, 0, 42, 1, 0, 0, 1, 3"]),
        ("type202_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover", 9,
            &[(1, 212, 0), (5, 406, 0), (9, 202, 0)], 9,
            &["202, 1, 0, 0, 'bad-x', , 2, 'bad-leader', 5, 1, 1, 1, 5"],
            &["202, 1, 0, 0, 0, 0, 2, 3", "202, 1, 0, 0, 0, 0, 2, 3, 5, 1, 1"]),
        ("type204_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover", 13,
            &[(3, 212, 0), (11, 406, 0), (13, 204, 0)], 8,
            &["204, 1.5, 5, , 7, 9, 0, 0, 1, 3, 1, 11"],
            &["204, 1, 5, 0, 7, 9, 0", "204, 1, 5, 0, 7, 9, 0, 0, 1, 3, 1"]),
        ("type206_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover", 11,
            &[(3, 212, 0), (9, 406, 0), (11, 206, 0)], 6,
            &["206, 1.5, 5, 0, 10, 20, 1, 3, 1, 9"],
            &["206, 1, 5, 0, 10", "206, 1, 5, 0, 10, 20, 1, 3, 1"]),
        ("type216_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover", 11,
            &[(7, 212, 0), (9, 406, 0), (11, 216, 1)], 6,
            &["216, 1.5, 3, 5, 0, , 1, 7, 1, 9"],
            &["216, 1, 3, 5, 0", "216, 1, 3, 5, 0, 0, 1, 7, 1"]),
        ("type220_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover", 13,
            &[(9, 212, 0), (11, 406, 0), (13, 220, 0)], 4,
            &["220, 1.5, 3, 5, 1, 9, 1, 11", "220, 1, 3, 99, 1, 9, 1, 11"],
            &["220, 1, 3", "220, 1, 3, 5, 1, 9, 1"]),
        ("type222_complete_wrong_fields_keep_boundaries_and_truncated_spans_do_not_recover (form 0)", 11,
            &[(7, 212, 0), (9, 406, 0), (11, 222, 0)], 5,
            &["222, 1.5, 3, 10, 20, 1, 7, 1, 9", "222, 1, 99, 10, 20, 1, 7, 1, 9"],
            &["222, 1, 3", "222, 1, 3, 10, 20, 1, 7, 1"]),
        ("type222_complete_wrong_fields_keep_boundaries_and_truncated_spans_do_not_recover (form 1)", 11,
            &[(7, 212, 0), (9, 406, 0), (11, 222, 1)], 6,
            &["222, 1, 3, 10, 20, 5.5, 1, 7, 1, 9", "222, 1, 3, 10, 20, 99, 1, 7, 1, 9"],
            &["222, 1, 3, 10, 20", "222, 1, 3, 10, 20, 0, 1, 7, 1"]),
    ];

    for &(name, seq, dir, start, wrong, truncated) in cases {
        let entries = dir_entries(dir);
        let directory = by_sequence(&entries);
        assert_case_wrong_and_truncated(name, seq, &directory, start, wrong, truncated);
    }
}
