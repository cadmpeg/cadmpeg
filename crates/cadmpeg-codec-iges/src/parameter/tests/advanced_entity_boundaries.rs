// SPDX-License-Identifier: Apache-2.0

use super::assert_case_no_groups;
use super::assert_case_sole_groups;
use super::by_sequence;
use super::dir_entries;
use super::generic_starts;
use super::parsed_record;
use crate::global::GlobalTable;
use crate::parameter::analyze_trailing_pointer_groups_for_global_table;
use crate::parameter::entity_primary_end;
use crate::parameter::entity_primary_end_for_global_table;

#[test]
fn type402_associativity_boundaries_follow_declared_lists() {
    type Row<'a> = (
        &'a str,
        u32,
        &'a [(u32, i64, i64)],
        &'a [u32],
        &'a [(&'a str, usize)],
    );
    let cases: &[Row<'_>] = &[
        (
            "type402_form6_entity_table_boundary_follows_view_list",
            5,
            &[
                (1, 212, 0),
                (3, 410, 0),
                (5, 402, 6),
                (7, 212, 0),
                (9, 212, 0),
            ],
            &[1],
            &[
                ("402, 1, 0, 3, 1, 1, 0", 4),
                ("402, 1, 1, 3, 7, 1, 1, 0", 5),
                ("402, 1, 2, 3, 7, 9, 1, 1, 0", 6),
            ],
        ),
        (
            "type402_form6_entity_table_boundary_precedes_valid_generic_alternative",
            5,
            &[(1, 212, 0), (3, 410, 0), (5, 402, 6)],
            &[1],
            &[("402, 1, 1, 3, 2, 1, 1, 0", 5)],
        ),
        (
            "type402_form16_entity_table_boundary_follows_entity_count",
            5,
            &[
                (1, 212, 0),
                (3, 124, 0),
                (5, 402, 16),
                (7, 116, 0),
                (9, 116, 0),
            ],
            &[1],
            &[
                ("402, 1, 1, 3, 7, 1, 1, 0", 5),
                ("402, 1, 2, 3, 7, 9, 1, 1, 0", 6),
            ],
        ),
        (
            "type402_form16_accepts_explicit_empty_pointer_groups",
            5,
            &[(3, 124, 0), (5, 402, 16), (341, 124, 0)],
            &[],
            &[("402, 1, 1, 3, 341, 0, 0", 5)],
        ),
        (
            "type402_external_reference_index_entity_table_boundary_follows_entry_pairs (form 2)",
            3,
            &[(1, 116, 0), (3, 402, 2), (5, 110, 0), (7, 212, 0)],
            &[7],
            &[
                ("402, 1, 'REF1', 1, 1, 7, 0", 4),
                ("402, 2, 'REF1', 1, 'REF2', 5, 1, 7, 0", 6),
            ],
        ),
        (
            "type402_external_reference_index_entity_table_boundary_follows_entry_pairs (form 12)",
            3,
            &[(1, 116, 0), (3, 402, 12), (5, 110, 0), (7, 212, 0)],
            &[7],
            &[
                ("402, 1, 'REF1', 1, 1, 7, 0", 4),
                ("402, 2, 'REF1', 1, 'REF2', 5, 1, 7, 0", 6),
            ],
        ),
        (
            "type402_form13_entity_table_boundary_follows_geometry_list",
            3,
            &[
                (1, 216, 0),
                (3, 402, 13),
                (5, 116, 0),
                (7, 110, 0),
                (9, 212, 0),
            ],
            &[9],
            &[
                ("402, 1, 1, 1, 5, 1, 9, 0", 5),
                ("402, 1, 2, 1, 5, 7, 1, 9, 0", 6),
            ],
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

    let entries = dir_entries(&[(1, 212, 0), (3, 124, 0), (5, 402, 16)]);
    let directory = by_sequence(&entries);
    let record = parsed_record(5, "402, 1, 1, 3, 2, 1, 1, 0");
    let generic = generic_starts(&record);
    assert!(generic.contains(&4));
    assert!(generic.contains(&5));
    assert_case_sole_groups(
        "type402_form16_table_boundary_precedes_valid_generic_alternative",
        &record,
        &directory,
        5,
        &[1],
        &[],
    );
}

#[test]
fn type402_associativity_malformed_fields_do_not_enable_generic_recovery() {
    type Row<'a> = (&'a str, u32, &'a [(u32, i64, i64)], &'a [&'a str]);
    let cases: &[Row<'_>] = &[
        ("type402_form6_malformed_fields_do_not_enable_generic_recovery", 5,
            &[(1, 212, 0), (3, 410, 0), (5, 402, 6), (7, 212, 0)], &[
                "402, 0, 1, 3, 7, 1, 1, 0",
                "402, 1, -1, 3, 7, 1, 1, 0",
                "402, 1, 1000, 3, 7, 1, 1, 0",
                "402, 1",
                "402, 1, 2, 3, 7",
                "402, 1, '1', 3, 7, 1, 1, 0",
            ]),
        ("type402_form16_malformed_count_or_span_does_not_enable_generic_recovery", 5,
            &[(1, 212, 0), (3, 124, 0), (5, 402, 16)], &[
                "402, 0, 1, 3, 7, 1, 1, 0",
                "402, 1, 0, 3, 7, 1, 1, 0",
                "402, -1, 1, 3, 7, 1, 1, 0",
                "402, 1, -1, 3, 7, 1, 1, 0",
                "402, 1, i64::MAX, 3, 7, 1, 1, 0",
                "402, 1, 1.0, 3, 7, 1, 1, 0",
                "402, 1",
                "402, 1, 1, 3",
                "402, 1, 1, 3, 7, 1",
            ]),
        ("type402_external_reference_index_malformed_counts_or_pairs_do_not_enable_generic_recovery (form 2)", 3,
            &[(1, 116, 0), (3, 402, 2), (7, 212, 0)], &[
                "402, 0, 'REF', 1, 1, 7, 0",
                "402, -1, 'REF', 1, 1, 7, 0",
                "402, i64::MAX, 'REF', 1, 1, 7, 0",
                "402",
                "402, 2, 'REF', 1",
                "402, '1', 'REF', 1, 1, 7, 0",
            ]),
        ("type402_external_reference_index_malformed_counts_or_pairs_do_not_enable_generic_recovery (form 12)", 3,
            &[(1, 116, 0), (3, 402, 12), (7, 212, 0)], &[
                "402, 0, 'REF', 1, 1, 7, 0",
                "402, -1, 'REF', 1, 1, 7, 0",
                "402, i64::MAX, 'REF', 1, 1, 7, 0",
                "402",
                "402, 2, 'REF', 1",
                "402, '1', 'REF', 1, 1, 7, 0",
            ]),
        ("type402_form13_malformed_fields_do_not_enable_generic_recovery", 3,
            &[(1, 216, 0), (3, 402, 13), (5, 116, 0), (9, 212, 0)], &[
                "402, 1, 0, 1, 1, 9, 0",
                "402, 1, -1, 1, 1, 9, 0",
                "402, 1, i64::MAX, 1, 1, 9, 0",
                "402, 1, '1', 1, 1, 9, 0",
                "402, 1",
                "402, 1, 2, 1, 5",
                "402, 2, 1, 1, 5, 1, 9, 0",
            ]),
    ];

    for &(name, seq, dir, records) in cases {
        let entries = dir_entries(dir);
        let directory = by_sequence(&entries);
        for &spec in records {
            assert_case_no_groups(name, &parsed_record(seq, spec), &directory);
        }
    }
}

#[test]
fn type402_view_visibility_forms_follow_counted_view_blocks() {
    for (form, spec, expected_end) in [
        (3_i64, "402, 1, 0, 3", 4_usize),
        (3, "402, 1, , 3", 4),
        (3, "402, 1, 2, 3, 5, 7", 6),
        (4, "402, 1, 0, 3, 0, 1, 0, 1, 0, 1, 0", 8),
        (4, "402, 1, , 3, 0, 1, 0, 1", 8),
        (4, "402, 2, 1, 3, 0, 1, 0, 1, 0, 5, 7, 1, 0, 7", 14),
    ] {
        let entries = dir_entries(&[(9, 402, form)]);
        let directory = by_sequence(&entries);
        let record = parsed_record(9, spec);
        assert_eq!(entity_primary_end(&record, &directory), Some(expected_end));
    }
}

#[test]
fn type402_view_visibility_entity_count_requirement_follows_dialect() {
    let entries = dir_entries(&[(1, 212, 0), (3, 410, 0), (9, 402, 3)]);
    let directory = by_sequence(&entries);
    let omitted_count = parsed_record(9, "402, 1, , 3, 1, 1, 0");

    assert_eq!(
        entity_primary_end_for_global_table(&omitted_count, &directory, GlobalTable::V4_0),
        Some(omitted_count.tokens.len())
    );
    assert!(analyze_trailing_pointer_groups_for_global_table(
        &omitted_count,
        &directory,
        GlobalTable::V4_0
    )
    .groups()
    .is_none());

    for global_table in [GlobalTable::V5_0, GlobalTable::V5Later] {
        assert_eq!(
            entity_primary_end_for_global_table(&omitted_count, &directory, global_table),
            Some(4),
            "global_table={global_table:?}"
        );
        let groups = analyze_trailing_pointer_groups_for_global_table(
            &omitted_count,
            &directory,
            global_table,
        )
        .groups()
        .expect("optional Type 402 visible-entity list");
        assert_eq!(groups.token_start, 4, "global_table={global_table:?}");
        assert_eq!(
            groups.associations().copied().collect::<Vec<_>>(),
            vec![1],
            "global_table={global_table:?}"
        );
    }

    let explicit_zero = parsed_record(9, "402, 1, 0, 3, 1, 1, 0");
    assert_eq!(
        entity_primary_end_for_global_table(&explicit_zero, &directory, GlobalTable::V4_0),
        Some(4)
    );
    let groups = analyze_trailing_pointer_groups_for_global_table(
        &explicit_zero,
        &directory,
        GlobalTable::V4_0,
    )
    .groups()
    .expect("explicit V4 Type 402 entity count");
    assert_eq!(groups.token_start, 4);
    assert_eq!(groups.associations().copied().collect::<Vec<_>>(), vec![1]);
}

#[test]
fn type402_view_visibility_malformed_counts_do_not_enable_generic_recovery() {
    let entries = dir_entries(&[(9, 402, 4)]);
    let directory = by_sequence(&entries);
    for spec in [
        "402, 0, 0, 1, 1, 1, 1",
        "402, 1, -1, 1, 1, 1, 1",
        "402, 1, 1, 1, 1",
    ] {
        let record = parsed_record(9, spec);
        assert!(analyze_trailing_pointer_groups_for_global_table(
            &record,
            &directory,
            GlobalTable::V5Later
        )
        .groups()
        .is_none());
    }
}
