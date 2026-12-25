// SPDX-License-Identifier: Apache-2.0

use super::assert_case_no_groups;
use super::assert_case_sole_groups;
use super::by_sequence;
use super::dir_entries;
use super::directory_target_with_form;
use super::generic_starts;
use super::parsed_record;

#[test]
fn envelope_counted_entity_boundaries_follow_declared_counts() {
    type Row<'a> = (
        &'a str,
        u32,
        &'a [(u32, i64, i64)],
        &'a [u32],
        &'a [(&'a str, usize)],
    );
    let cases: &[Row<'_>] = &[
        (
            "type123_entity_table_boundary_precedes_a_valid_generic_alternative",
            3,
            &[(1, 402, 7), (3, 123, 0)],
            &[1],
            &[("123, 0, 0, 2, 1, 1, 0", 4)],
        ),
        (
            "type110_entity_table_boundary_precedes_valid_generic_alternatives",
            5,
            &[(1, 402, 0), (3, 402, 0), (5, 110, 0)],
            &[3],
            &[("110, 7, 3, 3, 1, 3, 3, 1, 3, 0", 7)],
        ),
        (
            "type102_entity_table_boundary_follows_declared_child_count",
            7,
            &[(1, 402, 0), (3, 110, 0), (5, 110, 0), (7, 102, 0)],
            &[1],
            &[("102, 2, 3, 5, 1, 1, 0", 4)],
        ),
        (
            "type402_single_parent_boundary_follows_child_count",
            1,
            &[
                (1, 402, 9),
                (3, 212, 0),
                (5, 212, 0),
                (7, 212, 0),
                (9, 212, 0),
            ],
            &[9],
            &[
                ("402, 1, 1, 3, 5, 1, 9, 0", 5),
                ("402, 1, 2, 3, 5, 7, 1, 9, 0", 6),
            ],
        ),
        (
            "type402_single_parent_boundary_precedes_valid_generic_alternative",
            5,
            &[(1, 212, 0), (3, 212, 0), (5, 402, 9)],
            &[3],
            &[("402, 1, 2, 1, 1, 2, 1, 3, 0", 6)],
        ),
        (
            "type230_entity_table_boundary_follows_island_count",
            3,
            &[(1, 212, 0), (3, 230, 0)],
            &[1],
            &[
                ("230, 1, 2, 0, 0, 0, 0, 0, 0, 1, 1, 0", 9),
                ("230, 1, 2, 0, 0, 0, 0, 0, 1, 1, 1, 1, 0", 10),
                ("230, 1, 2, 0, 0, 0, 0, 0, 2, 1, 1, 1, 1, 0", 11),
            ],
        ),
        (
            "type230_entity_table_boundary_precedes_valid_generic_alternative",
            5,
            &[(1, 212, 0), (3, 212, 0), (5, 230, 0)],
            &[3],
            &[("230, 7, 2, 0, 0, 0, 1, 0, 1, 2, 1, 3, 0", 10)],
        ),
        (
            "type320_entity_table_boundary_follows_member_and_connect_counts",
            7,
            &[(1, 212, 0), (3, 132, 0), (5, 132, 0), (7, 320, 0)],
            &[1],
            &[
                ("320, 0, 0, 0, 0, 0, 0, 0, 1, 1, 0", 8),
                ("320, 0, 0, 1, 3, 0, 0, 0, 0, 1, 1, 0", 9),
                ("320, 0, 0, 0, 0, 0, 0, 1, 5, 1, 1, 0", 9),
                ("320, 0, 0, 2, 3, 3, 0, 0, 0, 1, 5, 1, 1, 0", 11),
            ],
        ),
        (
            "type320_entity_table_boundary_precedes_valid_generic_alternative",
            5,
            &[(1, 212, 0), (3, 212, 0), (5, 320, 0)],
            &[3],
            &[("320, 0, 0, 1, 1, 0, 0, 0, 1, 2, 1, 3, 0", 10)],
        ),
    ];

    for &(name, seq, dir, assocs, records) in cases {
        let entries = dir_entries(dir);
        let directory = by_sequence(&entries);
        for &(spec, start) in records {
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

    for form in [1_i64, 7, 14, 15] {
        let entries = dir_entries(&[(1, 402, form), (3, 116, 0), (5, 402, 0), (7, 402, 0)]);
        let directory = by_sequence(&entries);
        assert_case_sole_groups(
            "type402_group_entity_table_boundary_precedes_valid_generic_alternatives",
            &parsed_record(1, "402, 2, 3, 5, 1, 7, 0"),
            &directory,
            4,
            &[7],
            &[],
        );
    }

    for form in [0_i64, 1] {
        let entries = [
            directory_target_with_form(1, 180, form),
            directory_target_with_form(3, if form == 1 { 186 } else { 158 }, 0),
            directory_target_with_form(7, 212, 0),
        ];
        let directory = by_sequence(&entries);
        assert_case_sole_groups(
            "type180_forms_share_postorder_boundary",
            &parsed_record(1, "180, 3, -3, -5, 1, 1, 7, 0"),
            &directory,
            5,
            &[7],
            &[],
        );
    }
}

#[test]
fn envelope_counted_entity_malformed_counts_do_not_enable_generic_recovery() {
    type Row<'a> = (&'a str, u32, &'a [(u32, i64, i64)], &'a [&'a str]);
    let cases: &[Row<'_>] = &[
        (
            "type102_malformed_count_does_not_enable_generic_recovery",
            3,
            &[(1, 402, 0), (3, 102, 0)],
            &["102, , 1, 1, 1, 1, 0"],
        ),
        (
            "type402_malformed_member_count_does_not_enable_generic_recovery",
            1,
            &[(1, 402, 7), (3, 116, 0), (5, 402, 0), (7, 402, 0)],
            &["402, , 3, 5, 1, 7, 0"],
        ),
        (
            "type402_single_parent_malformed_counts_do_not_enable_generic_recovery",
            5,
            &[(1, 212, 0), (5, 402, 9)],
            &[
                "402, 0, 1, 1, 1, 1, 1, 0",
                "402, 1, 0, 1, 1, 1, 1, 0",
                "402, 1, -1, 1, 1, 1, 1, 0",
                "402, 1, 100, 1, 1, 1, 1, 0",
                "402, 1, 1",
            ],
        ),
        (
            "type230_malformed_island_counts_do_not_enable_generic_recovery",
            3,
            &[(1, 212, 0), (3, 230, 0), (5, 212, 0)],
            &[
                "230, 1, 2, 0, 0, 0, 1, 0, -1, 1, 5, 0",
                "230, 1, 2, 0, 0, 0, 1, 0, 100, 1, 5, 0",
                "230, 1, 2",
                "230, 1, 2, 0, 0, 0, 1, 0, 2, 1",
            ],
        ),
        (
            "type320_malformed_counts_do_not_enable_generic_recovery",
            3,
            &[(1, 212, 0), (3, 320, 0), (5, 212, 0)],
            &[
                "320, 0, 0, -1, 1, 0, 0, 1, 5, 1, 5, 0",
                "320, 0, 0, 100, 1, 0, 0, 1, 5, 1, 5, 0",
                "320, 0, 0, 1, 1, 0, 0",
                "320, 0, 0, 1, 1, 0, 0, -1, 1, 5, 0",
                "320, 0, 0, 1, 1, 0, 0, 2, 5",
            ],
        ),
        (
            "type180_malformed_length_or_terms_do_not_enable_generic_recovery",
            1,
            &[(1, 180, 0), (7, 212, 0)],
            &[
                "180, 2, -3, -5, 1, 7, 0",
                "180, 0, -3, -5, 1, 7, 0",
                "180, -1, -3, -5, 1, 7, 0",
                "180, 5, -3, -5, 1",
                "180, 5.0, -3, -5, 1, 7, 0",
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

    let entries = dir_entries(&[(1, 180, 0), (7, 212, 0)]);
    let directory = by_sequence(&entries);
    let record = parsed_record(1, "180, 5, -3, -5, 1, -3, 1, 7, 0");
    assert_eq!(generic_starts(&record), [6]);
    assert_case_no_groups(
        "type180_table_boundary_precedes_generic_candidate",
        &record,
        &directory,
    );
}
