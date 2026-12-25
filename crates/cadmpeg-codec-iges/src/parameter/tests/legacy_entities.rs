// SPDX-License-Identifier: Apache-2.0

use super::assert_case_sole_boundary;
use super::assert_case_sole_groups;
use super::assert_case_wrong_and_truncated;
use super::by_sequence;
use super::dir_entries;
use super::directory_target_with_form;
use super::parsed_record;
use super::valid_generic_starts;

#[test]
fn legacy_entity_boundaries_follow_primary_fields() {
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
            "type100_form0_boundary_follows_seven_primary_fields",
            9,
            100,
            &[0],
            &[(1, 212, 0), (5, 406, 0)],
            8,
            &[1],
            &[5],
            &["100, 0, 0, 0, 1, 0, 1, 0, 1, 1, 1, 5"],
        ),
        (
            "type104_forms_share_eleven_field_boundary",
            9,
            104,
            &[0, 1, 2, 3],
            &[(1, 212, 0), (5, 406, 0)],
            12,
            &[1],
            &[5],
            &["104, 1, 0, 1, 0, 0, -1, 0, 2, 0, 0, 1, 1, 1, 1, 5"],
        ),
        (
            "type108_forms_share_nine_field_boundary (form 0)",
            9,
            108,
            &[0],
            &[(1, 212, 0), (5, 406, 0), (7, 100, 0)],
            10,
            &[1],
            &[5],
            &["108, 0, 0, 1, 2, 0, 0, 0, 0, 1, 1, 1, 1, 5"],
        ),
        (
            "type108_forms_share_nine_field_boundary (forms -1, 1)",
            9,
            108,
            &[-1, 1],
            &[(1, 212, 0), (5, 406, 0), (7, 100, 0)],
            10,
            &[1],
            &[5],
            &["108, 0, 0, 1, 2, 7, 0, 0, 0, 1, 1, 1, 1, 5"],
        ),
        (
            "type312_forms_share_ten_field_boundary (form 0)",
            5,
            312,
            &[0],
            &[(1, 212, 0), (3, 406, 0)],
            11,
            &[1],
            &[3],
            &["312, 4, 2, 1, 0, 0, 0, 0, 10, 20, 0, 1, 1, 1, 3"],
        ),
        (
            "type312_forms_share_ten_field_boundary (form 1)",
            5,
            312,
            &[1],
            &[(1, 212, 0), (3, 406, 0)],
            11,
            &[1],
            &[3],
            &["312, 3, 1, 18, 0, 0, 1, 1, 2, -1, 0, 1, 1, 1, 3"],
        ),
        (
            "type314_form0_boundary_follows_optional_color_name_slot",
            5,
            314,
            &[0],
            &[(1, 212, 0), (3, 406, 0)],
            5,
            &[1],
            &[3],
            &[
                "314, 10, 20, 30, 'orange', 1, 1, 1, 3",
                "314, 10, 20, 30, , 1, 1, 1, 3",
            ],
        ),
        (
            "type130_fixed_primary_boundary_follows_fourteen_fields",
            7,
            130,
            &[0],
            &[(1, 212, 0), (3, 406, 0)],
            15,
            &[1],
            &[3],
            &[
                "130, 5, 1, 0, 0, 0, 0.5, 0, 0, 0, 0, 0, 1, 0, 1, 1, 1, 1, 3",
                "130, 5, 2, 0, 0, 1, 0.25, 0.25, 0.75, 0.75, 0, 0, 1, 0, 1, 1, 1, 1, 3",
                "130, 5, 3, 9, 2, 2, 0, 0, 0, 0, 0, 0, 1, 0, 1, 1, 1, 1, 3",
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
fn legacy_entity_table_boundaries_precede_valid_generic_alternatives() {
    type Row<'a> = (
        &'a str,
        u32,
        &'a [(u32, i64, i64)],
        &'a str,
        &'a [usize],
        usize,
        Option<(&'a [u32], &'a [u32])>,
    );
    let cases: &[Row<'_>] = &[
        (
            "type100_table_boundary_precedes_valid_generic_alternative",
            9,
            &[(1, 212, 0), (3, 212, 0), (5, 406, 0), (9, 100, 0)],
            "100, 0, 0, 0, 1, 0, 1, 2, 1, 3, 1, 5",
            &[7, 8],
            8,
            Some((&[3], &[5])),
        ),
        (
            "type104_table_boundary_precedes_valid_generic_alternative",
            9,
            &[(1, 212, 0), (5, 406, 0), (9, 104, 1)],
            "104, 1, 0, 1, 0, 0, -1, 0, 2, 0, 3, 1, 1, 1, 1, 5",
            &[10, 12],
            12,
            None,
        ),
        (
            "type108_table_boundary_precedes_valid_generic_alternative",
            9,
            &[(1, 212, 0), (5, 406, 0), (7, 100, 0), (9, 108, 1)],
            "108, 0, 0, 1, 2, 7, 0, 0, 3, 1, 1, 1, 1, 5",
            &[8, 10],
            10,
            None,
        ),
        (
            "type312_table_boundary_precedes_valid_generic_alternative",
            5,
            &[
                (1, 212, 0),
                (3, 406, 0),
                (5, 312, 0),
                (7, 406, 0),
                (9, 406, 0),
            ],
            "312, 4, 2, 1, 1, 0, 0, 0, 10, 20, 2, 1, 1, 3, 3, 7, 9",
            &[10, 11],
            11,
            Some((&[1], &[3, 7, 9])),
        ),
        (
            "type314_table_boundary_precedes_valid_generic_alternative",
            5,
            &[
                (1, 212, 0),
                (3, 406, 0),
                (5, 314, 0),
                (7, 406, 0),
                (9, 406, 0),
            ],
            "314, 10, 20, 30, 2, 1, 1, 3, 3, 7, 9",
            &[4, 5],
            5,
            Some((&[1], &[3, 7, 9])),
        ),
        (
            "type130_table_boundary_precedes_valid_generic_alternative",
            7,
            &[(1, 212, 0), (3, 406, 0), (7, 130, 0)],
            "130, 5, 1, 0, 0, 0, 0.5, 0, 0, 0, 0, 0, 1, 0, 2, 1, 1, 3, 3, 3, 3",
            &[14, 15],
            15,
            Some((&[1], &[3, 3, 3])),
        ),
    ];

    for &(name, seq, dir, spec, expected_generic, start, groups) in cases {
        let entries = dir_entries(dir);
        let directory = by_sequence(&entries);
        let record = parsed_record(seq, spec);
        assert_eq!(
            valid_generic_starts(&record, &directory),
            expected_generic,
            "{name}"
        );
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
fn legacy_entity_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover() {
    type Row<'a> = (
        &'a str,
        u32,
        &'a [(u32, i64, i64)],
        usize,
        &'a str,
        &'a [&'a str],
    );
    let cases: &[Row<'_>] = &[
        ("type100_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover", 9,
            &[(1, 212, 0), (5, 406, 0), (9, 100, 0)], 8,
            "100, 'bad-z', 0, 0, 1, 0, 1, 0, 1, 1, 1, 5",
            &["100, 0, 0, 0, 1, 0, 1", "100, 0, 0, 0, 1, 0, 1, 0, 1, 1, 1"]),
        ("type104_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover", 9,
            &[(1, 212, 0), (5, 406, 0), (9, 104, 0)], 12,
            "104, 1, 0, 1, 0, 0, -1, 0, 2, 0, 'bad-x', 'bad-y', 1, 1, 1, 5",
            &["104, 1, 0, 1, 0, 0, -1, 0, 2, 0", "104, 1, 0, 1, 0, 0, -1, 0, 2, 0, 0, 1, 1, 1, 1"]),
        ("type108_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover", 9,
            &[(1, 212, 0), (5, 406, 0), (7, 100, 0), (9, 108, 0)], 10,
            "108, 0, 0, 1, 2, 7, 0, 0, 'bad-z', 'bad-size', 1, 1, 1, 5",
            &["108, 0, 0, 1, 2, 7, 0, 0, 0", "108, 0, 0, 1, 2, 7, 0, 0, 0, 1, 1, 1"]),
        ("type312_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover (form 0)", 5,
            &[(1, 212, 0), (3, 406, 0), (5, 312, 0)], 11,
            "312, 4, 2, 1, 'bad-slant', 0, 0, 0, 10, 20, 0, 1, 1, 1, 3",
            &["312, 4, 2, 1, 0, 0, 0, 0, 10, 20", "312, 4, 2, 1, 0, 0, 0, 0, 10, 20, 0, 1, 1, 1"]),
        ("type312_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover (form 1)", 5,
            &[(1, 212, 0), (3, 406, 0), (5, 312, 1)], 11,
            "312, 3, 1, 18, 'bad-slant', 0, 1, 1, 2, -1, 0, 1, 1, 1, 3",
            &["312, 3, 1, 18, 0, 0, 1, 1, 2, -1", "312, 3, 1, 18, 0, 0, 1, 1, 2, -1, 0, 1, 1, 1"]),
        ("type314_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover", 5,
            &[(1, 212, 0), (3, 406, 0), (5, 314, 0)], 5,
            "314, 10, 20, 30, 7, 1, 1, 1, 3",
            &["314, 10, 20, 30", "314, 10, 20, 30, 1, 1, 1"]),
        ("type130_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover", 7,
            &[(1, 212, 0), (3, 406, 0), (7, 130, 0)], 15,
            "130, 5, 1, 0, 0, 0, 'bad-distance', 0, 0, 0, 0, 0, 1, 0, 1, 1, 1, 1, 3",
            &[
                "130, 5, 1, 0, 0, 0, 0.5, 0, 0, 0, 0, 0, 1, 0",
                "130, 5, 1, 0, 0, 0, 0.5, 0, 0, 0, 0, 0, 1, 0, 1, 1, 1, 1",
            ]),
    ];

    for &(name, seq, dir, start, wrong, truncated) in cases {
        let entries = dir_entries(dir);
        let directory = by_sequence(&entries);
        assert_case_wrong_and_truncated(name, seq, &directory, start, &[wrong], truncated);
    }
}
