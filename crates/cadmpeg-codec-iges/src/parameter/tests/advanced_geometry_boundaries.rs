// SPDX-License-Identifier: Apache-2.0

use super::assert_case_no_groups;
use super::assert_case_sole_groups;
use super::assert_case_wrong_and_truncated;
use super::by_sequence;
use super::dir_entries;
use super::parsed_record;

#[test]
fn advanced_geometry_boundaries_follow_declared_lists_and_fields() {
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
            "type402_form21_entity_table_boundary_follows_geometry_blocks",
            3,
            &[
                (1, 212, 0),
                (3, 402, 21),
                (5, 216, 0),
                (7, 116, 0),
                (9, 110, 0),
            ],
            &[1],
            &[],
            &[
                ("402, 1, 1, 5, 4, 0.25, 7, 0, 0.0, 1.0, 2.0, 1, 1, 0", 11),
                (
                    "402, 1, 2, 5, 4, 0.25, 7, 0, 0.0, 1.0, 2.0, 9, 0, 1.0, 1.0, 2.0, 1, 1, 0",
                    16,
                ),
            ],
        ),
        (
            "type402_form21_table_boundary_precedes_valid_generic_alternative",
            5,
            &[(1, 212, 0), (3, 216, 0), (5, 402, 21), (7, 116, 0)],
            &[1],
            &[],
            &[("402, 1, 1, 3, 4, 0.25, 7, 0, 0.0, 1.0, 2, 1, 1, 0", 11)],
        ),
        (
            "type408_fixed_primary_boundary_follows_translation_and_scale",
            7,
            &[(3, 212, 0), (7, 408, 0), (9, 308, 0)],
            &[3],
            &[],
            &[("408, 9, 1, 2, 3, 0.5, 1, 3, 0", 6)],
        ),
        (
            "type408_fixed_primary_boundary_precedes_valid_generic_alternative",
            7,
            &[
                (1, 212, 0),
                (3, 212, 0),
                (5, 406, 0),
                (7, 408, 0),
                (9, 308, 0),
            ],
            &[3],
            &[5; 6],
            &[("408, 9, 1, 2, 3, 2, 1, 3, 6, 5, 5, 5, 5, 5, 5", 6)],
        ),
        (
            "type402_form19_entity_table_boundary_follows_segment_blocks",
            11,
            &[(3, 212, 0), (11, 402, 19)],
            &[3],
            &[],
            &[
                ("402, 1, 0, 0, 0, 0, 0, 0, 1, 3, 0", 8),
                ("402, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 3, 0", 14),
            ],
        ),
        (
            "type402_form19_entity_table_boundary_precedes_valid_generic_alternative",
            11,
            &[
                (1, 212, 0),
                (3, 212, 0),
                (5, 406, 0),
                (7, 406, 0),
                (11, 402, 19),
            ],
            &[3],
            &[5, 7],
            &[("402, 1, 9, 0, 0, 0, 0, 2, 1, 3, 2, 5, 7", 8)],
        ),
        (
            "type402_form18_entity_table_boundary_follows_all_class_lists",
            3,
            &[(1, 212, 0), (3, 402, 18)],
            &[1],
            &[],
            &[
                ("402, 2, 0, 0, 0, 0, 0, 0, 1, 2, 1, 1, 0", 10),
                (
                    "402, 2, 1, 1, 1, 1, 1, 1, 1, 2, 0, 0, 0, 0, 0, 0, 1, 1, 0",
                    16,
                ),
                (
                    "402, 2, 2, 1, 1, 1, 1, 1, 1, 2, 0, 0, 0, 0, 0, 0, 0, 1, 1, 0",
                    17,
                ),
            ],
        ),
        (
            "type402_form20_entity_table_boundary_follows_all_class_lists",
            3,
            &[(1, 212, 0), (3, 402, 20)],
            &[1],
            &[],
            &[
                ("402, 1, 0, 0, 0, 0, 0, 0, 1, 1, 1, 0", 9),
                ("402, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 1, 1, 0", 15),
                (
                    "402, 1, 2, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 1, 1, 0",
                    16,
                ),
            ],
        ),
        (
            "type402_form20_entity_table_boundary_beats_target_valid_generic_alternative",
            5,
            &[(1, 212, 0), (3, 212, 0), (5, 402, 20)],
            &[3],
            &[],
            &[("402, 1, 0, 0, 0, 0, 0, 1, 1, 2, 1, 3, 0", 10)],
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
}

#[test]
fn advanced_geometry_malformed_counts_or_spans_do_not_enable_generic_recovery() {
    type Row<'a> = (&'a str, u32, &'a [(u32, i64, i64)], &'a [&'a str]);
    let cases: &[Row<'_>] = &[
        (
            "type402_form21_malformed_count_or_span_does_not_enable_generic_recovery",
            5,
            &[(1, 212, 0), (3, 216, 0), (5, 402, 21), (7, 116, 0)],
            &[
                "402, 0, 1, 3, 4, 0.25, 7, 0, 0.0, 1.0, 2.0, 1, 1, 0",
                "402, 1, 0, 3, 4, 0.25, 7, 0, 0.0, 1.0, 2.0, 1, 1, 0",
                "402, 1, -1, 3, 4, 0.25, 7, 0, 0.0, 1.0, 2.0, 1, 1, 0",
                "402, 1, '1', 3, 4, 0.25, 7, 0, 0.0, 1.0, 2.0, 1, 1, 0",
                "402, 1",
                "402, 1, 1, 3, 4, 0.25",
                "402, 1, 1, 3, 4, 0.25, 7, 0, 0.0",
                "402, 1, 1, 3, 4, 0.25, 7, 0, 0.0, 1.0, 2.0, 1",
            ],
        ),
        (
            "type402_form18_malformed_fields_do_not_enable_generic_recovery",
            3,
            &[(1, 212, 0), (3, 402, 18)],
            &[
                "402, 1, 0, 0, 0, 0, 0, 0, 1, 2, 1, 1, 0",
                "402, 2, -1, 0, 0, 0, 0, 0, 1, 2, 1, 1, 0",
                "402, 2, i64::MAX, 0, 0, 0, 0, 0, 1, 2, 1, 1, 0",
                "402, 2, '1', 0, 0, 0, 0, 0, 1, 2, 1, 1, 0",
                "402, 2",
                "402, 2, 2, 0, 0, 0, 0, 0, 1, 2, 1, 1, 0",
            ],
        ),
        (
            "type402_form20_malformed_fields_do_not_enable_generic_recovery",
            3,
            &[(1, 212, 0), (3, 402, 20)],
            &[
                "402, 2, 0, 0, 0, 0, 0, 0, 1, 1, 1, 0",
                "402, 1, -1, 0, 0, 0, 0, 0, 1, 1, 1, 0",
                "402, 1, i64::MAX, 0, 0, 0, 0, 0, 1, 1, 1, 0",
                "402, 1, '1', 0, 0, 0, 0, 0, 1, 1, 1, 0",
                "402, 1",
                "402, 1, 1, 1, 1, 1, 1, 1, 1",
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

    let entries_408 = dir_entries(&[(1, 212, 0), (3, 212, 0), (7, 408, 0), (9, 308, 0)]);
    let dir_408 = by_sequence(&entries_408);
    assert_case_wrong_and_truncated(
        "type408_complete_wrong_fields_keep_boundary_and_malformed_spans_do_not_recover",
        7,
        &dir_408,
        6,
        &["408, 'bad', 2.0, 'bad', 1, , 1, 3, 0"],
        &["408, 9, 1, 2, 3", "408, 9, 1, 2, 3, 1, 1, 3"],
    );

    let entries_19 = dir_entries(&[(3, 212, 0), (11, 402, 19)]);
    let dir_19 = by_sequence(&entries_19);
    let name_19 = "type402_form19_malformed_count_or_span_does_not_enable_generic_recovery";
    assert_case_sole_groups(
        name_19,
        &parsed_record(11, "402, 1, 'bad', 0.5, 0, , , 2, 1, 3, 0"),
        &dir_19,
        8,
        &[3],
        &[],
    );
    for spec in [
        "402, 0, 9, 0, 0, 0, 0, 0, 1, 3, 0",
        "402, -1, 9, 0, 0, 0, 0, 0, 1, 3, 0",
        "402, i64::MAX, 9, 0, 0, 0, 0, 0, 1, 3, 0",
        "402, 1.0, 9, 0, 0, 0, 0, 0, 1, 3, 0",
        "402, 1, 9, 0, 0, 0, 0",
        "402, 1, 9, 0, 0, 0, 0, 0, 1, 3",
    ] {
        assert_case_no_groups(name_19, &parsed_record(11, spec), &dir_19);
    }
}
