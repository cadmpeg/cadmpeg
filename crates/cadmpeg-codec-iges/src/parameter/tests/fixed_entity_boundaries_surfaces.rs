// SPDX-License-Identifier: Apache-2.0

use super::assert_case_no_groups;
use super::assert_case_sole_groups;
use super::assert_case_wrong_and_truncated;
use super::assert_no_groups;
use super::assert_sole_boundary;
use super::assert_sole_groups;
use super::boundary_entries;
use super::by_sequence;
use super::dir_entries;
use super::directory_target_with_form;
use super::integer_parameter_record;
use super::parsed_record;
use super::token_parameter_record;
use super::valid_generic_starts;
use crate::parameter::TokenValue;
use crate::test_support::directory_target;

/// Each analytic surface form as entity type, form, primary fields and the token
/// start of its trailing pointer groups.
const ANALYTIC_SURFACE_FORMS: [(i64, i64, &[i64], usize); 10] = [
    (190, 0, &[190, 5, 7], 3),
    (190, 1, &[190, 5, 7, 9], 4),
    (192, 0, &[192, 5, 7, 2], 4),
    (192, 1, &[192, 5, 7, 2, 9], 5),
    (194, 0, &[194, 5, 7, 2, 30], 5),
    (194, 1, &[194, 5, 7, 2, 30, 9], 6),
    (196, 0, &[196, 5, 2], 3),
    (196, 1, &[196, 5, 2, 7, 9], 5),
    (198, 0, &[198, 5, 7, 4, 1], 5),
    (198, 1, &[198, 5, 7, 4, 1, 9], 6),
];

#[test]
fn analytic_surface_forms_follow_fixed_primary_boundaries() {
    let association = directory_target(1, 212);
    let property = directory_target(3, 406);
    for (entity_type, form, primary, expected_start) in ANALYTIC_SURFACE_FORMS {
        let source = directory_target_with_form(7, entity_type, form);
        let directory = by_sequence([&association, &property, &source]);
        let mut values = primary.to_vec();
        values.extend([1, 1, 1, 3]);
        assert_sole_groups(
            &integer_parameter_record(7, &values),
            &directory,
            expected_start,
            &[1],
            &[3],
        );
    }
}

#[test]
fn analytic_surface_table_boundaries_precede_valid_generic_alternatives() {
    let association_1 = directory_target(1, 212);
    let property = directory_target(3, 406);
    for (entity_type, form, primary, expected_start) in ANALYTIC_SURFACE_FORMS {
        let source = directory_target_with_form(7, entity_type, form);
        let directory = by_sequence([&association_1, &property, &source]);
        let mut values = primary.to_vec();
        values.extend([2, 1, 1, 1, 3]);
        let record = integer_parameter_record(7, &values);
        assert_eq!(
            valid_generic_starts(&record, &directory),
            [expected_start, expected_start + 1]
        );
        assert_sole_groups(&record, &directory, expected_start, &[1, 1], &[3]);
    }
}

#[test]
fn analytic_surface_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover() {
    let association = directory_target(1, 212);
    let property = directory_target(3, 406);
    for (entity_type, form, primary, expected_start) in ANALYTIC_SURFACE_FORMS {
        let source = directory_target_with_form(7, entity_type, form);
        let directory = by_sequence([&association, &property, &source]);

        let mut wrong = primary
            .iter()
            .copied()
            .map(TokenValue::from)
            .collect::<Vec<_>>();
        *wrong.last_mut().expect("primary field") = TokenValue::String(b"bad".to_vec().into());
        wrong.extend([1.into(), 1.into(), 1.into(), 3.into()]);
        let record = token_parameter_record(7, wrong);
        assert_sole_boundary(&record, &directory, expected_start);

        for values in [primary[..primary.len() - 1].to_vec(), {
            let mut incomplete = primary.to_vec();
            incomplete.extend([1, 1, 1]);
            incomplete
        }] {
            assert_no_groups(&integer_parameter_record(7, &values), &directory);
        }
    }
}

#[test]
fn type304_forms_use_fixed_and_counted_boundaries() {
    for (form, spec, expected_start) in [
        (1_i64, "304, 1, 9, 2, 0.5, 1, 1, 0", 5_usize),
        (2, "304, 2, 2, 1, '3', 1, 1, 0", 5),
    ] {
        let entries = dir_entries(&[(1, 212, 0), (3, 406, 0), (5, 304, form)]);
        let directory = by_sequence(&entries);
        assert_case_sole_groups(
            "type304_forms_use_fixed_and_counted_boundaries",
            &parsed_record(5, spec),
            &directory,
            expected_start,
            &[1],
            &[],
        );
    }
}

#[test]
fn type304_table_boundary_precedes_valid_generic_alternative() {
    for (form, spec, expected_generic, expected_start) in [
        (
            1_i64,
            "304, 1, 9, 2, 2, 1, 3, 6, 5, 5, 5, 5, 5, 5",
            &[4_usize, 5][..],
            5_usize,
        ),
        (
            2,
            "304, 5, 2, 1, 2, 1, 2, 2, 1, 3, 6, 5, 5, 5, 5, 5, 5",
            &[7, 8][..],
            8,
        ),
    ] {
        let entries = dir_entries(&[(1, 212, 0), (3, 212, 0), (5, 406, 0), (7, 304, form)]);
        let directory = by_sequence(&entries);
        let record = parsed_record(7, spec);
        assert_eq!(
            valid_generic_starts(&record, &directory),
            expected_generic,
            "Form {form}"
        );
        assert_case_sole_groups(
            "type304_table_boundary_precedes_valid_generic_alternative",
            &record,
            &directory,
            expected_start,
            &[3],
            &[5; 6],
        );
    }
}

#[test]
fn type304_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover() {
    for (form, wrong, truncated, expected_start) in [
        (
            1_i64,
            "304, 1, 9, 2, 'bad-scale', 1, 1, 0",
            &["304, 1, 9, 2", "304, 1, 9, 2, 0.5, 1, 1"][..],
            5_usize,
        ),
        (
            2,
            "304, 5, 'bad-length', 1, 2, 1, 2, '3', 1, 1, 0",
            &["304, 5, 2, 1, 2, 1, 2", "304, 5, 2, 1, 2, 1, 2, '3', 1, 1"][..],
            8,
        ),
    ] {
        let entries = dir_entries(&[(1, 212, 0), (3, 406, 0), (5, 304, form)]);
        let directory = by_sequence(&entries);
        assert_case_wrong_and_truncated(
            "type304_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover",
            5,
            &directory,
            expected_start,
            &[wrong],
            truncated,
        );
    }
}

#[test]
fn type310_nested_boundary_follows_character_and_motion_counts() {
    let entries = dir_entries(&[(1, 212, 0), (5, 310, 0)]);
    let directory = by_sequence(&entries);
    for (spec, expected_start) in [
        ("310, 1, 'A', 0, 10, 1, 65, 0, 0, 0, 1, 1, 0", 10_usize),
        (
            "310, 1, 'A', 0, 10, 1, 65, 0, 0, 2, 0, 1, 2, 1, 3, 4, 1, 1, 0",
            16,
        ),
        (
            "310, 1, 'A', 0, 10, 2, 65, 0, 0, 0, 66, 8, 0, 1, 0, 8, 0, 1, 1, 0",
            17,
        ),
    ] {
        let record = parsed_record(5, spec);
        let groups = assert_sole_boundary(&record, &directory, expected_start);
        assert_eq!(groups.associations().copied().collect::<Vec<_>>(), vec![1]);
    }
}

#[test]
fn type310_nested_boundary_precedes_valid_generic_alternative() {
    let entries = dir_entries(&[(1, 212, 0), (3, 212, 0), (5, 406, 0), (7, 310, 0)]);
    let directory = by_sequence(&entries);
    let record = parsed_record(
        7,
        "310, 101, 'MAIN', -9, 10, 2, 65, 8, 0, 1, , 1, 2, 66, 8, 0, 2, , 0, 0, 1, 8, 2, 1, 3, 6, 5, 5, 5, 5, 5, 5",
    );
    assert_eq!(valid_generic_starts(&record, &directory), [22, 23]);
    assert_case_sole_groups(
        "type310_nested_boundary_precedes_valid_generic_alternative",
        &record,
        &directory,
        23,
        &[3],
        &[5; 6],
    );
}

#[test]
fn type310_complete_wrong_fields_keep_boundary_and_malformed_spans_do_not_recover() {
    let entries = boundary_entries(3, 5, directory_target(7, 310));
    let directory = by_sequence(&entries);
    let wrong = parsed_record(
        7,
        "310, 101, 'MAIN', -9, 'bad-scale', 2, 65, 8, 0, 1, , 1, 2, 66, 8, 0, 2, , 0, 0, 1, 8, 0, 1, 3, 6, 5, 5, 5, 5, 5, 5",
    );
    assert_sole_boundary(&wrong, &directory, 23);

    for spec in [
        "310, 101, 'MAIN', 0, 10, 0, 2, 1, 3, 0",
        "310, 101, 'MAIN', 0, 10, 1, 65, 8, 0, -1, 1, 3, 0",
        "310, 101, 'MAIN', 0, 10, 1, 65, 8, 0, i64::MAX",
        "310, 101, 'MAIN', 0, 10, 2, 65, 8, 0, 1, , 1, 2, 66, 8, 0, 2, , 0, 0",
        "310, 101, 'MAIN', 0, 10, 2, 65, 8, 0, 1, , 1, 2, 66, 8, 0, 2, , 0, 0, 1, 8, 0, 1, 3",
    ] {
        assert_case_no_groups(
            "type310_complete_wrong_fields_keep_boundary_and_malformed_spans_do_not_recover",
            &parsed_record(7, spec),
            &directory,
        );
    }
}
