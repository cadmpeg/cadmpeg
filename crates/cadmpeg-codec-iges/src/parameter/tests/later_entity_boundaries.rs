// SPDX-License-Identifier: Apache-2.0

use super::assert_candidate_counts;
use super::assert_case_no_groups;
use super::assert_case_sole_groups;
use super::boundary_case;
use super::by_sequence;
use super::dir_entries;
use super::parsed_record;
use super::valid_generic_starts;
use crate::directory::DirectoryEntry;
use crate::parameter::analyze_trailing_pointer_groups_with_records_for_global_table;
use crate::parameter::entity_primary_end_with_records;
use crate::parameter::ParameterRecord;
use crate::parameter::TrailingPointerAnalysis;
use std::collections::BTreeMap;

#[track_caller]
fn analyzed_instance(
    definition: &ParameterRecord,
    record: &ParameterRecord,
    directory: &BTreeMap<u32, &DirectoryEntry>,
    count: usize,
) -> TrailingPointerAnalysis {
    let records = BTreeMap::from([(9, definition), (11, record)]);
    let analysis = analyze_trailing_pointer_groups_with_records_for_global_table(
        record,
        directory,
        &records,
        crate::global::GlobalTable::V5Later,
    );
    let primary_end = entity_primary_end_with_records(record, directory, &records);
    assert_candidate_counts(&analysis, record, directory, primary_end, count);
    analysis
}

/// [`assert_case_sole_groups`] for a Type 422 instance and its definition record.
#[track_caller]
fn assert_sole_instance_groups(
    definition: &ParameterRecord,
    record: &ParameterRecord,
    directory: &BTreeMap<u32, &DirectoryEntry>,
    token_start: usize,
    associations: &[u32],
    properties: &[u32],
) {
    let Some(groups) = analyzed_instance(definition, record, directory, 1).groups() else {
        panic!("no groups: {}", boundary_case(record, directory));
    };
    assert_eq!(
        groups.token_start,
        token_start,
        "{}",
        boundary_case(record, directory)
    );
    assert_eq!(
        groups.associations().copied().collect::<Vec<_>>(),
        associations,
        "{}",
        boundary_case(record, directory)
    );
    assert_eq!(
        groups.properties().copied().collect::<Vec<_>>(),
        properties,
        "{}",
        boundary_case(record, directory)
    );
}

/// [`assert_case_no_groups`] for a Type 422 instance and its definition record.
#[track_caller]
fn assert_no_instance_groups(
    definition: &ParameterRecord,
    record: &ParameterRecord,
    directory: &BTreeMap<u32, &DirectoryEntry>,
) {
    assert!(
        analyzed_instance(definition, record, directory, 0)
            .groups()
            .is_none(),
        "{}",
        boundary_case(record, directory)
    );
}

#[test]
fn later_entity_boundaries_follow_declared_counts_and_precede_generic_alternatives() {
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
            "type302_entity_table_boundary_follows_variable_class_grammar",
            11,
            &[(1, 212, 0), (5, 406, 0), (11, 302, 5001)],
            &[1],
            &[5],
            &[
                ("302, 1, 1, 1, 1, 1, 1, 1, 1, 5", 6),
                ("302, 1, 1, 1, 2, 1, 1, 1, 1, 1, 5", 7),
                ("302, 2, 1, 1, 1, 1, 1, 1, 2, 1, 1, 1, 1, 1, 5", 11),
            ],
        ),
        (
            "type316_entity_table_boundary_follows_unit_entry_count",
            9,
            &[(1, 212, 0), (5, 406, 0), (9, 316, 0)],
            &[1],
            &[5],
            &[
                ("316, 1, 'LENGTH', 'M', 1.0, 1, 1, 1, 5", 5),
                (
                    "316, 2, 'LENGTH', 'M', 1.0, 'LENGTH', 'M', 1.0, 1, 1, 1, 5",
                    8,
                ),
            ],
        ),
        (
            "type322_entity_table_boundary_follows_form_specific_attribute_values (0)",
            11,
            &[(1, 212, 0), (5, 406, 0), (11, 322, 0)],
            &[1],
            &[5],
            &[("322, 'ATTR', 1, 2, 1, 1, 0, 2, 1, 2, 1, 1, 1, 5", 10)],
        ),
        (
            "type322_entity_table_boundary_follows_form_specific_attribute_values (1)",
            11,
            &[(1, 212, 0), (5, 406, 0), (11, 322, 1)],
            &[1],
            &[5],
            &[("322, 'ATTR', 1, 2, 1, 1, 0, 2, 1, 2, 1, 2, 1, 1, 1, 5", 12)],
        ),
        (
            "type322_entity_table_boundary_follows_form_specific_attribute_values (2)",
            11,
            &[(1, 212, 0), (5, 406, 0), (11, 322, 2)],
            &[1],
            &[5],
            &[("322, 'ATTR', 1, 2, 1, 1, 1, 1, 2, 2, 1, 0, 1, 1, 1, 5", 12)],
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

    {
        type GenericRow<'a> = (
            &'a str,
            u32,
            &'a [(u32, i64, i64)],
            &'a str,
            &'a [usize],
            usize,
        );
        let generic_cases: &[GenericRow<'_>] = &[
            (
                "type302_table_boundary_precedes_valid_generic_alternative",
                11,
                &[(1, 212, 0), (3, 212, 0), (5, 406, 0), (11, 302, 5001)],
                "302, 1, 1, 1, 2, 1, 2, 1, 3, 1, 5",
                &[6, 7],
                7,
            ),
            (
                "type316_table_boundary_precedes_valid_generic_alternative",
                9,
                &[(1, 212, 0), (3, 212, 0), (5, 406, 0), (9, 316, 0)],
                "316, 1, 'LENGTH', 'M', 2, 1, 3, 1, 5",
                &[4, 5],
                5,
            ),
            (
                "type322_table_boundary_precedes_valid_generic_alternative",
                11,
                &[(1, 212, 0), (3, 212, 0), (5, 406, 0), (11, 322, 1)],
                "322, 'ATTR', 1, 1, 10, 1, 2, 1, 2, 1, 3, 1, 5",
                &[8, 9],
                9,
            ),
        ];

        for &(name, seq, dir, spec, expected_generic, start) in generic_cases {
            let entries = dir_entries(dir);
            let directory = by_sequence(&entries);
            let record = parsed_record(seq, spec);
            assert_eq!(
                valid_generic_starts(&record, &directory),
                expected_generic,
                "{name}"
            );
            assert_case_sole_groups(name, &record, &directory, start, &[3], &[5]);
        }
    }
}

#[test]
fn later_entity_malformed_counts_or_spans_do_not_enable_generic_recovery() {
    type Row<'a> = (&'a str, u32, &'a [(u32, i64, i64)], &'a [&'a str]);
    let cases: &[Row<'_>] = &[
        (
            "type308_malformed_counts_or_spans_do_not_enable_generic_recovery",
            11,
            &[(1, 212, 0), (5, 406, 0), (11, 308, 0)],
            &[
                "308, 0, 'FIG', -1, 1, 1, 1, 5",
                "308, 0, 'FIG', i64::MAX, 1, 1, 1, 5",
                "308, 0, 'FIG', 'bad-count', 1, 1, 1, 5",
                "308, 0, 'FIG'",
                "308, 0, 'FIG', 2, 7",
            ],
        ),
        (
            "type302_malformed_class_counts_or_spans_do_not_enable_generic_recovery",
            11,
            &[(1, 212, 0), (5, 406, 0), (11, 302, 5001)],
            &[
                "302, 0, 1, 1, 1, 1, 1, 5",
                "302, -1, 1, 1, 1, 1, 1, 5",
                "302, i64::MAX, 1, 1, 1, 1, 1, 5",
                "302, 'bad-class-count', 1, 1, 1, 1, 1, 5",
                "302, 1, 1, 1, 0, 1, 1, 1, 5",
                "302, 1, 1, 1, 'bad-item-count', 1, 1, 1, 5",
                "302, 1, 1, 1, 2, 1",
            ],
        ),
        (
            "type316_malformed_count_or_span_does_not_enable_generic_recovery",
            9,
            &[(1, 212, 0), (5, 406, 0), (9, 316, 0)],
            &[
                "316, 0, 1, 1, 1, 5",
                "316, -1, 1, 1, 1, 5",
                "316, i64::MAX, 1, 1, 1, 5",
                "316, 'bad-count', 1, 1, 1, 5",
                "316, 1, 'LENGTH', 'M'",
            ],
        ),
        (
            "type322_malformed_counts_or_spans_do_not_enable_generic_recovery",
            11,
            &[(1, 212, 0), (5, 406, 0), (11, 322, 1)],
            &[
                "322, 'ATTR', 1, 0, 1, 1, 1, 1, 5",
                "322, 'ATTR', 1, -1, 1, 1, 1, 1, 5",
                "322, 'ATTR', 1, 'bad-count', 1, 1, 1, 1, 5",
                "322, 'ATTR', 1, i64::MAX, 1, 1, 1, 5",
                "322, 'ATTR', 1, 1, 1, 1, -1, 1, 5",
                "322, 'ATTR', 1, 1, 1, 1, 'bad-value-count', 1, 5",
                "322, 'ATTR', 1, 1, 1, 1",
                "322, 'ATTR', 1, 1, 1, 1, 2, 7",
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

#[test]
fn type422_entity_table_boundary_follows_referenced_definition_shape() {
    let definition_record = parsed_record(9, "322, 'ATTR', 1, 1, 10, 1, 2");
    for (form, spec, expected_start) in [
        (0_i64, "422, 7, 8, 1, 1, 1, 5", 3_usize),
        (1, "422, 2, 7, 8, 9, 10, 1, 1, 1, 5", 6),
    ] {
        let mut entries = dir_entries(&[(1, 212, 0), (5, 406, 0), (9, 322, 0), (11, 422, form)]);
        entries[3].structure = -9;
        let directory = by_sequence(&entries);
        assert_sole_instance_groups(
            &definition_record,
            &parsed_record(11, spec),
            &directory,
            expected_start,
            &[1],
            &[5],
        );
    }
}

#[test]
fn type422_table_boundary_precedes_valid_generic_alternative() {
    let mut entries = dir_entries(&[
        (1, 212, 0),
        (3, 212, 0),
        (5, 406, 0),
        (9, 322, 0),
        (11, 422, 1),
    ]);
    entries[4].structure = -9;
    let directory = by_sequence(&entries);
    let definition_record = parsed_record(9, "322, 'ATTR', 1, 1, 10, 1, 2");
    let record = parsed_record(11, "422, 1, 7, 2, 1, 3, 1, 5");
    assert_eq!(valid_generic_starts(&record, &directory), [3, 4]);
    assert_sole_instance_groups(&definition_record, &record, &directory, 4, &[3], &[5]);
}

#[test]
fn type422_malformed_definition_or_value_span_does_not_enable_generic_recovery() {
    let mut entries = dir_entries(&[(1, 212, 0), (5, 406, 0), (9, 322, 0), (11, 422, 1)]);
    entries[3].structure = -9;
    let directory = by_sequence(&entries);
    let good_def = parsed_record(9, "322, 'ATTR', 1, 1, 10, 1, 2");
    let bad_def = parsed_record(9, "322, 'ATTR', 1, 1, 10, 1, 'bad-count'");
    for (def, inst) in [
        (&good_def, "422, -1, 7, 2, 1, 1, 1, 5"),
        (&good_def, "422, 'bad-row-count', 7, 2, 1, 1, 1, 5"),
        (&good_def, "422, 1, 7, 1"),
        (&bad_def, "422, 1, 7, 1"),
    ] {
        assert_no_instance_groups(def, &parsed_record(11, inst), &directory);
    }

    entries[3].structure = 0;
    let unresolved_dir = by_sequence(&entries);
    assert_no_instance_groups(
        &good_def,
        &parsed_record(11, "422, 1, 7, 2, 1, 1, 1, 5"),
        &unresolved_dir,
    );
}
