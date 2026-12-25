// SPDX-License-Identifier: Apache-2.0

use super::assert_case_no_groups;
use super::assert_case_sole_groups;
use super::assert_sole_boundary;
use super::by_sequence;
use super::dir_entries;
use super::generic_starts;
use super::parsed_record;
use super::valid_generic_starts;
use crate::parameter::entity_primary_end;

#[test]
fn type208_and_210_table_boundaries_precede_valid_generic_alternatives() {
    let entries = dir_entries(&[
        (1, 212, 0),
        (3, 212, 0),
        (5, 406, 0),
        (7, 406, 0),
        (9, 208, 0),
        (11, 210, 0),
    ]);
    let directory = by_sequence(&entries);

    for (seq, spec, expected_start) in [
        (9_u32, "208, 0, 0, 0, 0, 1, 0, 2, 1, 3, 2, 5, 7", 7_usize),
        (11, "210, 1, 1, 3, 2, 1, 3, 2, 5, 7", 4),
    ] {
        let record = parsed_record(seq, spec);
        let valid_starts = valid_generic_starts(&record, &directory);
        assert!(valid_starts.contains(&expected_start), "{valid_starts:?}");
        assert!(
            valid_starts.contains(&(expected_start + 1)),
            "{valid_starts:?}"
        );
        assert_case_sole_groups(
            "type208_and_210_table_boundaries_precede_valid_generic_alternatives",
            &record,
            &directory,
            expected_start,
            &[1, 3],
            &[5, 7],
        );
    }
}

#[test]
fn type208_and_210_malformed_leader_counts_do_not_enable_generic_recovery() {
    let entries = dir_entries(&[(1, 212, 0), (3, 406, 0), (9, 208, 0), (11, 210, 0)]);
    let directory = by_sequence(&entries);

    for (seq, spec) in [
        (9_u32, "208, 0, 0, 0, 0, 1, 0.0, 1, 3, 1, 3"),
        (9, "208, 0, 0, 0, 0, 1, , 1, 3, 1, 3"),
        (9, "208, 0, 0, 0, 0, 1, -1, 1, 3, 1, 3"),
        (11, "210, 1, 1"),
        (11, "210, 1, 0, 3, 1, 1, 3"),
        (11, "210, 1, , 3, 1, 1, 3"),
        (11, "210, 1, -1, 3, 1, 1, 3"),
    ] {
        let record = parsed_record(seq, spec);
        assert_eq!(
            entity_primary_end(&record, &directory),
            Some(record.tokens.len())
        );
        assert_case_no_groups(
            "type208_and_210_malformed_leader_counts_do_not_enable_generic_recovery",
            &record,
            &directory,
        );
    }
}

#[test]
fn type214_forms_share_count_driven_boundary() {
    for form in 1_i64..=12 {
        let entries = dir_entries(&[(1, 214, form), (3, 212, 0)]);
        let directory = by_sequence(&entries);
        for (spec, expected_start) in [
            ("214, 1, 2, 1, 0, 0, 6, 3, 3, 3, 3, 3, 3, 0", 9_usize),
            ("214, 2, 2, 1, 0, 0, 6, 3, 3, 3, 3, 3, 3, 3, 3, 0", 11),
            ("214, 1, 2, 1, 0, 0, 6, '1HX', 3, 3, 3, 3, 3, 0", 9),
        ] {
            assert_case_sole_groups(
                "type214_forms_share_count_driven_boundary",
                &parsed_record(1, spec),
                &directory,
                expected_start,
                &[3, 3, 3],
                &[],
            );
        }
    }
}

#[test]
fn type214_table_boundary_precedes_generic_candidate() {
    let entries = dir_entries(&[(1, 214, 1), (3, 212, 0)]);
    let directory = by_sequence(&entries);
    let record = parsed_record(1, "214, 1, 2, 1, 0, 0, 6, 3, 3, 3, 3, 3, 3, 0");
    assert_eq!(generic_starts(&record), [6, 9]);
    assert_case_sole_groups(
        "type214_table_boundary_precedes_generic_candidate",
        &record,
        &directory,
        9,
        &[3, 3, 3],
        &[],
    );
}

#[test]
fn type214_malformed_count_or_span_does_not_enable_generic_recovery() {
    let entries = dir_entries(&[(1, 214, 1), (3, 212, 0)]);
    let directory = by_sequence(&entries);
    for spec in [
        "214, 1.0, 2, 1, 0, 0, 6, 3, 3, 3, 3, 3, 3, 0",
        "214, , 2, 1, 0, 0, 6, 3, 3, 3, 3, 3, 3, 0",
        "214, 0, 2, 1, 0, 0, 6, 3, 3, 3, 3, 3, 3, 0",
        "214, -1, 2, 1, 0, 0, 6, 3, 3, 3, 3, 3, 3, 0",
        "214, i64::MAX, 2, 1, 0, 0, 6, 3, 3, 3, 3, 3, 3, 0",
        "214, 1, 2, 1, 0, 0, 6, 3, 3",
    ] {
        assert_case_no_groups(
            "type214_malformed_count_or_span_does_not_enable_generic_recovery",
            &parsed_record(1, spec),
            &directory,
        );
    }
}

#[test]
fn type218_forms_share_fixed_primary_boundary() {
    for (form, spec, expected_start, check_props) in [
        (0_i64, "218, 3, 5, 1, 3, 0", 3_usize, true),
        (1, "218, 3, 5, 7, 1, 3, 0", 4, true),
        (0, "218, 3, 5.0, 1, 3, 0", 3, false),
        (0, "218, 3, , 1, 3, 0", 3, false),
        (1, "218, 3, 5, 7.0, 1, 3, 0", 4, false),
        (1, "218, 3, 5, , 1, 3, 0", 4, false),
    ] {
        let entries = dir_entries(&[(1, 218, form), (3, 212, 0)]);
        let directory = by_sequence(&entries);
        let record = parsed_record(1, spec);
        if check_props {
            assert_case_sole_groups(
                "type218_forms_share_fixed_primary_boundary",
                &record,
                &directory,
                expected_start,
                &[3],
                &[],
            );
        } else {
            let groups = assert_sole_boundary(&record, &directory, expected_start);
            assert_eq!(
                groups.associations().copied().collect::<Vec<_>>(),
                vec![3],
                "Form {form}"
            );
        }
    }
}

#[test]
fn type218_table_boundary_precedes_generic_candidates() {
    for (form, spec, expected_start, alternative_start) in [
        (0_i64, "218, 3, 5, 6, 3, 3, 3, 3, 3, 3, 0", 3_usize, 6_usize),
        (1, "218, 3, 5, 7, 6, 3, 3, 3, 3, 3, 3, 0", 4, 7),
    ] {
        let entries = dir_entries(&[(1, 218, form), (3, 212, 0)]);
        let directory = by_sequence(&entries);
        let record = parsed_record(1, spec);
        let generic = generic_starts(&record);
        assert!(generic.contains(&expected_start));
        assert!(generic.contains(&alternative_start));
        assert_case_sole_groups(
            "type218_table_boundary_precedes_generic_candidates",
            &record,
            &directory,
            expected_start,
            &[3; 6],
            &[],
        );
    }
}

#[test]
fn type218_truncated_primary_or_group_does_not_enable_generic_recovery() {
    for (form, spec) in [
        (0_i64, "218, 3"),
        (0, "218, 3, 5, 1, 3"),
        (1, "218, 3, 5"),
        (1, "218, 3, 5, 7, 1, 3"),
    ] {
        let entries = dir_entries(&[(1, 218, form), (3, 212, 0)]);
        let directory = by_sequence(&entries);
        assert_case_no_groups(
            "type218_truncated_primary_or_group_does_not_enable_generic_recovery",
            &parsed_record(1, spec),
            &directory,
        );
    }
}
