// SPDX-License-Identifier: Apache-2.0

use super::assert_case_no_groups;
use super::assert_case_sole_groups;
use super::assert_case_wrong_and_truncated;
use super::boundary_entries;
use super::by_sequence;
use super::dir_entries;
use super::directory_target_with_form;
use super::parsed_record;
use super::valid_generic_starts;

#[test]
fn later_drawing_boundaries_follow_declared_fields_and_counts() {
    type Row<'a> = (
        &'a str,
        u32,
        &'a [(u32, i64, i64)],
        &'a [u32],
        &'a [u32],
        &'a [(&'a str, usize)],
    );
    let cases: &[Row<'_>] = &[
        (
            "type404_entity_table_boundary_follows_view_and_annotation_lists (form 0)",
            9,
            &[
                (1, 212, 0),
                (3, 212, 0),
                (5, 406, 0),
                (7, 410, 0),
                (9, 404, 0),
            ],
            &[1],
            &[5],
            &[
                ("404, 1, 7, 10, 20, 1, 3, 1, 1, 1, 5", 7),
                ("404, , 1, 3, 1, 1, 1, 5", 4),
            ],
        ),
        (
            "type404_entity_table_boundary_follows_view_and_annotation_lists (form 1)",
            9,
            &[
                (1, 212, 0),
                (3, 212, 0),
                (5, 406, 0),
                (7, 410, 0),
                (9, 404, 1),
            ],
            &[1],
            &[5],
            &[("404, 1, 7, 10, 20, 0.5, 1, 3, 1, 1, 1, 5", 8)],
        ),
        (
            "type141_entity_table_boundary_uses_nested_curve_counts",
            3,
            &[(1, 212, 0), (3, 141, 0)],
            &[1],
            &[],
            &[
                ("141, 0, 1, 1, 1, 1, 1, 0, 1, 1, 0", 8),
                ("141, 1, 1, 1, 1, 1, 1, 2, 1, 1, 1, 1, 0", 10),
                ("141, 0, 1, 1, 2, 1, 1, 0, 1, 1, 0, 1, 1, 0", 11),
                ("141, 1, 1, 1, 2, 1, 1, 1, 1, 1, 1, 2, 1, 1, 1, 1, 0", 14),
            ],
        ),
        (
            "type141_entity_table_boundary_precedes_valid_generic_alternative",
            5,
            &[(1, 212, 0), (3, 212, 0), (5, 141, 0)],
            &[3],
            &[],
            &[("141, 1, 1, 1, 1, 1, 3, 2, 1, 2, 1, 3, 0", 10)],
        ),
        (
            "type142_form0_follows_five_primary_fields",
            13,
            &[
                (3, 108, 0),
                (5, 106, 0),
                (7, 106, 0),
                (9, 212, 0),
                (11, 406, 0),
                (13, 142, 0),
            ],
            &[9],
            &[11],
            &[("142, 1, 3, 7, 5, 1, 1, 9, 1, 11", 6)],
        ),
        (
            "type208_form0_follows_leader_count",
            13,
            &[
                (3, 212, 0),
                (5, 214, 1),
                (7, 214, 1),
                (9, 212, 0),
                (11, 406, 0),
                (13, 208, 0),
            ],
            &[9],
            &[11],
            &[
                ("208, 0, 0, 0, 0, 3, 0, 1, 9, 1, 11", 7),
                ("208, 0, 0, 0, 0, 3, 2, 5, 7, 1, 9, 1, 11", 9),
            ],
        ),
        (
            "type210_form0_follows_positive_leader_count",
            13,
            &[
                (3, 212, 0),
                (5, 214, 1),
                (7, 214, 1),
                (9, 212, 0),
                (11, 406, 0),
                (13, 210, 0),
            ],
            &[9],
            &[11],
            &[
                ("210, 3, 1, 5, 1, 9, 1, 11", 4),
                ("210, 3, 2, 5, 7, 1, 9, 1, 11", 5),
            ],
        ),
    ];

    for &(name, seq, dir, assocs, props, records) in cases {
        let entries = dir_entries(dir);
        let directory = by_sequence(&entries);
        for &(spec, start) in records {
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

    // type212_forms_follow_string_count
    let one = parsed_record(
        7,
        "212, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 'A', 1, 3, 1, 5",
    );
    let two = parsed_record(
        7,
        "212, 2, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 'A', 2, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 'BC', 1, 3, 1, 5",
    );
    for form in [0, 1, 2, 3, 4, 5, 6, 7, 8, 100, 101, 102, 105] {
        let entries = boundary_entries(3, 5, directory_target_with_form(7, 212, form));
        let directory = by_sequence(&entries);
        assert_case_sole_groups(
            "type212_forms_follow_string_count",
            &one,
            &directory,
            14,
            &[3],
            &[5],
        );
        assert_case_sole_groups(
            "type212_forms_follow_string_count",
            &two,
            &directory,
            26,
            &[3],
            &[5],
        );
    }
}

#[test]
fn later_drawing_table_boundaries_precede_valid_generic_alternatives() {
    type Row<'a> = (
        &'a str,
        u32,
        &'a [(u32, i64, i64)],
        &'a str,
        &'a [usize],
        usize,
        &'a [u32],
        &'a [u32],
    );
    let cases: &[Row<'_>] = &[
        (
            "type404_table_boundary_precedes_valid_generic_alternative",
            9,
            &[
                (1, 212, 0),
                (2, 212, 0),
                (3, 212, 0),
                (5, 406, 0),
                (7, 410, 0),
                (9, 404, 0),
            ],
            "404, 1, 7, 10, 20, 1, 2, 1, 1, 1, 5",
            &[6, 7],
            7,
            &[1],
            &[5],
        ),
        (
            "type142_table_boundary_precedes_valid_generic_alternative",
            13,
            &[
                (1, 212, 0),
                (3, 108, 0),
                (5, 106, 0),
                (7, 106, 0),
                (9, 212, 0),
                (11, 406, 0),
                (13, 142, 0),
            ],
            "142, 1, 3, 7, 5, 2, 1, 9, 1, 11",
            &[5, 6],
            6,
            &[9],
            &[11],
        ),
        (
            "type208_table_boundary_precedes_valid_generic_alternative",
            13,
            &[
                (1, 212, 0),
                (3, 212, 0),
                (9, 212, 0),
                (11, 406, 0),
                (13, 208, 0),
            ],
            "208, 0, 0, 0, 0, 3, 0, 2, 1, 9, 1, 11",
            &[7, 8],
            7,
            &[1, 9],
            &[11],
        ),
        (
            "type210_table_boundary_precedes_valid_generic_alternative",
            13,
            &[
                (1, 212, 0),
                (3, 212, 0),
                (9, 212, 0),
                (11, 406, 0),
                (13, 210, 0),
            ],
            "210, 3, 1, 2, 1, 9, 1, 11",
            &[3, 4],
            4,
            &[9],
            &[11],
        ),
    ];

    for &(name, seq, dir, spec, expected_generic, start, assocs, props) in cases {
        let entries = dir_entries(dir);
        let directory = by_sequence(&entries);
        let record = parsed_record(seq, spec);
        assert_eq!(
            valid_generic_starts(&record, &directory),
            expected_generic,
            "{name}"
        );
        assert_case_sole_groups(name, &record, &directory, start, assocs, props);
    }
}

#[test]
fn later_drawing_wrong_fields_keep_boundary_and_malformed_spans_do_not_recover() {
    type MalformedRow<'a> = (&'a str, u32, &'a [(u32, i64, i64)], &'a [&'a str]);
    let malformed: &[MalformedRow<'_>] = &[
        (
            "type404_malformed_counts_or_spans_do_not_enable_generic_recovery",
            9,
            &[(1, 212, 0), (5, 406, 0), (7, 410, 0), (9, 404, 1)],
            &[
                "404, 'bad-view-count', 7, 10, 20, 0.5, 1, 1, 1, 5",
                "404, -1, 7, 10, 20, 0.5, 1, 1, 1, 5",
                "404, 1, 7, 10",
                "404, 1, 7, 10, 20, 1",
                "404, 1, 7, 10, 20, 1, 'bad-annotation-count', 1, 1, 5",
            ],
        ),
        (
            "type141_malformed_boundary_counts_do_not_enable_generic_recovery",
            3,
            &[(1, 212, 0), (3, 141, 0)],
            &[
                "141, 1, 1, 0, 0, 1, 1, 0",
                "141, 1, 1, -1, 0, 1, 1, 0",
                "141, 1, 1, 100, 0, 1, 1, 0",
                "141, 1, 1, 1, 1, 1, 1, 1, 1, 0",
                "141, 1, 1, 1, 1, 1, 1, -1, 1, 1, 0",
            ],
        ),
    ];

    for &(name, seq, dir, records) in malformed {
        let entries = dir_entries(dir);
        let directory = by_sequence(&entries);
        for &spec in records {
            assert_case_no_groups(name, &parsed_record(seq, spec), &directory);
        }
    }

    {
        type WrongRow<'a> = (
            &'a str,
            u32,
            &'a [(u32, i64, i64)],
            usize,
            &'a [&'a str],
            &'a [&'a str],
        );
        let wrong_cases: &[WrongRow<'_>] = &[
            (
                "type142_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover",
                13,
                &[
                    (3, 108, 0),
                    (5, 106, 0),
                    (7, 106, 0),
                    (9, 212, 0),
                    (11, 406, 0),
                    (13, 142, 0),
                ],
                6,
                &[
                    "142, 1, 3, 7, 5, 'bad', 1, 9, 1, 11",
                    "142, 1, 3, 7, 5, 2.5, 1, 9, 1, 11",
                ],
                &["142, 1, 3, 7, 5", "142, 1, 3, 7, 5, 1, 1, 9, 1"],
            ),
            (
                "type208_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover",
                13,
                &[(3, 212, 0), (9, 212, 0), (11, 406, 0), (13, 208, 0)],
                7,
                &[
                    "208, 0, 0, 0, 'bad', 3, 0, 1, 9, 1, 11",
                    "208, 0, 0, 0, 2.5, 3, 0, 1, 9, 1, 11",
                ],
                &[
                    "208, 0, 0, 0, 0, 3",
                    "208, 0, 0, 0, 0, 3, 0, 1, 9, 1",
                    "208, 0, 0, 0, 0, 3, -1, 1, 9, 1, 11",
                ],
            ),
            (
                "type210_complete_wrong_fields_keep_boundary_and_malformed_spans_do_not_recover",
                13,
                &[
                    (3, 212, 0),
                    (5, 214, 1),
                    (9, 212, 0),
                    (11, 406, 0),
                    (13, 210, 0),
                ],
                4,
                &[
                    "210, 'bad', 1, 5, 1, 9, 1, 11",
                    "210, 3.5, 1, 5, 1, 9, 1, 11",
                ],
                &[
                    "210, 3, 1.5, 5, 1, 9, 1, 11",
                    "210, 3, 1, 5, 1, 9, 1",
                    "210, 3, 0, 1, 9, 1, 11",
                    "210, 3, -1, 1, 9, 1, 11",
                    "210, 3",
                ],
            ),
        ];

        for &(name, seq, dir, start, wrong, truncated) in wrong_cases {
            let entries = dir_entries(dir);
            let directory = by_sequence(&entries);
            assert_case_wrong_and_truncated(name, seq, &directory, start, wrong, truncated);
        }
    }
}
