// SPDX-License-Identifier: Apache-2.0

use super::assert_case_no_groups;
use super::assert_case_sole_groups;
use super::by_sequence;
use super::dir_entries;
use super::parsed_record;

#[test]
fn entity_table_boundaries_follow_counted_item_and_pattern_lists() {
    type Row<'a> = (&'a str, u32, &'a [(u32, i64, i64)], &'a [(&'a str, usize)]);
    let cases: &[Row<'_>] = &[
        (
            "type184_entity_table_boundary_follows_item_and_transform_lists (form 0)",
            3,
            &[(1, 212, 0), (3, 184, 0)],
            &[
                ("184, 1, 1, 0, 1, 1, 0", 4),
                ("184, 2, 1, 1, 0, 0, 1, 1, 0", 6),
            ],
        ),
        (
            "type184_entity_table_boundary_follows_item_and_transform_lists (form 1)",
            3,
            &[(1, 212, 0), (3, 184, 1)],
            &[("184, 3, 1, 1, 1, 0, 0, 0, 1, 1, 0", 8)],
        ),
        (
            "type412_entity_table_boundary_follows_do_dont_list",
            3,
            &[(1, 212, 0), (3, 412, 0)],
            &[
                ("412, 1, 1, 0, 0, 0, 2, 2, 1, 1, 0, 0, 0, 1, 1, 0", 13),
                ("412, 1, 1, 0, 0, 0, 2, 2, 1, 1, 0, 1, 0, 1, 1, 1, 0", 14),
                ("412, 1, 1, 0, 0, 0, 2, 2, 1, 1, 0, 2, 0, 1, 2, 1, 1, 0", 15),
            ],
        ),
        (
            "type414_entity_table_boundary_follows_do_dont_list",
            3,
            &[(1, 212, 0), (3, 414, 0)],
            &[
                ("414, 1, 4, 0, 0, 0, 8, 1, 1, 0, 0, 1, 1, 0", 11),
                ("414, 1, 4, 0, 0, 0, 8, 1, 1, 1, 0, 1, 1, 1, 0", 12),
                ("414, 1, 4, 0, 0, 0, 8, 1, 1, 2, 0, 1, 2, 1, 1, 0", 13),
            ],
        ),
        (
            "type402_form5_entity_table_boundary_follows_label_placements",
            3,
            &[(1, 212, 0), (3, 402, 5)],
            &[
                ("402, 1, 1, 0, 0, 0, 1, 0, 1, 1, 1, 0", 9),
                (
                    "402, 2, 1, 0, 0, 0, 1, 0, 1, 1, 0, 0, 0, 1, 0, 1, 1, 1, 0",
                    16,
                ),
            ],
        ),
    ];

    for &(name, seq, dir, records) in cases {
        let entries = dir_entries(dir);
        let directory = by_sequence(&entries);
        for &(spec, start) in records {
            assert_case_sole_groups(
                name,
                &parsed_record(seq, spec),
                &directory,
                start,
                &[1],
                &[],
            );
        }
    }
}

#[test]
fn entity_table_boundaries_precede_valid_generic_alternatives_for_patterns() {
    type Row<'a> = (
        &'a str,
        u32,
        &'a [(u32, i64, i64)],
        &'a str,
        usize,
        &'a [u32],
    );
    let cases: &[Row<'_>] = &[
        (
            "type184_entity_table_boundary_precedes_valid_generic_alternative",
            5,
            &[(1, 212, 0), (3, 212, 0), (5, 184, 0), (7, 212, 0)],
            "184, 2, 1, 3, 0, 2, 1, 7, 0",
            6,
            &[7],
        ),
        (
            "type412_entity_table_boundary_precedes_valid_generic_alternative",
            3,
            &[(1, 212, 0), (3, 412, 0)],
            "412, 1, 1, 0, 0, 0, 2, 2, 1, 1, 0, 1, 0, 2, 1, 1, 0",
            14,
            &[1],
        ),
        (
            "type414_entity_table_boundary_precedes_valid_generic_alternative",
            3,
            &[(1, 212, 0), (3, 414, 0)],
            "414, 1, 4, 0, 0, 0, 8, 1, 1, 1, 0, 2, 1, 1, 0",
            12,
            &[1],
        ),
        (
            "type402_form5_entity_table_boundary_precedes_valid_generic_alternative",
            3,
            &[(1, 402, 7), (3, 402, 5), (9, 212, 0)],
            "402, 1, 5, 0, 0, 0, 7, 0, 2, 1, 9, 0",
            9,
            &[9],
        ),
    ];

    for &(name, seq, dir, spec, start, assocs) in cases {
        let entries = dir_entries(dir);
        let directory = by_sequence(&entries);
        assert_case_sole_groups(
            name,
            &parsed_record(seq, spec),
            &directory,
            start,
            assocs,
            &[],
        );
    }
}

#[test]
fn pattern_and_label_malformed_counts_do_not_enable_generic_recovery() {
    type Row<'a> = (&'a str, u32, &'a [(u32, i64, i64)], &'a [&'a str]);
    let cases: &[Row<'_>] = &[
        (
            "type184_malformed_counts_do_not_enable_generic_recovery",
            3,
            &[(1, 212, 0), (3, 184, 0), (5, 212, 0)],
            &[
                "184, 0, 1, 5, 1, 5, 0",
                "184, -1, 1, 5, 1, 5, 0",
                "184, 100, 1, 5, 1, 5, 0",
                "184",
                "184, 2, 1, 5, 0",
            ],
        ),
        (
            "type412_malformed_counts_do_not_enable_generic_recovery",
            3,
            &[(1, 212, 0), (3, 412, 0), (5, 212, 0)],
            &[
                "412, 1, 1, 0, 0, 0, 2, 2, 1, 1, 0, -1, 0, 1, 5, 0",
                "412, 1, 1, 0, 0, 0, 2, 2, 1, 1, 0, 100, 0, 1, 5, 0",
                "412, 1, 1, 0, 0, 0, 2, 2, 1, 1, 0",
                "412, 1, 1, 0, 0, 0, 2, 2, 1, 1, 0, 2, 0, 1",
                "412, 1, 1, 0, 0, 0, 2, 2, 1, 1, 0, '1', 0, 1, 1, 5",
            ],
        ),
        (
            "type414_malformed_counts_do_not_enable_generic_recovery",
            3,
            &[(1, 212, 0), (3, 414, 0), (5, 212, 0)],
            &[
                "414, 1, 4, 0, 0, 0, 8, 1, 1, -1, 0, 1, 5, 0",
                "414, 1, 4, 0, 0, 0, 8, 1, 1, 100, 0, 1, 5, 0",
                "414, 1, 4, 0, 0, 0, 8, 1, 1",
                "414, 1, 4, 0, 0, 0, 8, 1, 1, 2, 0, 1",
                "414, 1, 4, 0, 0, 0, 8, 1, 1, '1', 0, 1, 1, 5",
            ],
        ),
        (
            "type402_form5_malformed_counts_do_not_enable_generic_recovery",
            3,
            &[(1, 212, 0), (3, 402, 5)],
            &[
                "402, 0, 1, 0, 0, 0, 5, 0, 7, 0, 1, 1, 0",
                "402, -1, 1, 0, 0, 0, 5, 0, 7, 0, 1, 1, 0",
                "402, 1000, 1, 0, 0, 0, 5, 0, 7, 0, 1, 1, 0",
                "402",
                "402, 2, 1, 0, 0, 0, 5, 0, 7, 1, 1, 0",
                "402, '1', 1, 0, 0, 0, 5, 0, 7, 0, 1, 1, 0",
            ],
        ),
    ];

    for &(name, seq, dir, records) in cases {
        let entries = dir_entries(dir);
        let directory = by_sequence(&entries);
        for &spec in records {
            assert_case_no_groups(name, &parsed_record(seq, spec), &directory);
        }
    }
}
