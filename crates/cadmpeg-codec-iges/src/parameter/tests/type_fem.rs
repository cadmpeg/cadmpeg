// SPDX-License-Identifier: Apache-2.0
//! FEM Parameter Data boundary tests.

use super::by_sequence;
use super::{directory_target_with_form, integer_parameter_record};

use crate::parameter::{analyze_trailing_pointer_groups_for_global_table, entity_primary_end};

#[test]
fn fixed_and_counted_fem_boundaries_stop_before_pointer_groups() {
    let association = directory_target_with_form(1, 212, 0);
    let node = directory_target_with_form(3, 134, 0);
    let element = directory_target_with_form(5, 136, 0);
    let displacement = directory_target_with_form(7, 138, 0);
    let nodal_results = directory_target_with_form(9, 146, 3);
    let element_results = directory_target_with_form(11, 148, 3);
    let load = directory_target_with_form(13, 418, 0);
    let directory = by_sequence([
        &association,
        &node,
        &element,
        &displacement,
        &nodal_results,
        &element_results,
        &load,
    ]);

    let cases = [
        (
            &node,
            integer_parameter_record(3, &[134, 1, 2, 3, 0, 1, 1, 0]),
            5,
        ),
        (
            &element,
            integer_parameter_record(5, &[136, 1, 1, 3, 0, 1, 1, 0]),
            5,
        ),
        (
            &displacement,
            integer_parameter_record(7, &[138, 1, 1, 1, 3, 1, 1, 2, 3, 4, 5, 6, 1, 1, 0]),
            12,
        ),
        (
            &nodal_results,
            integer_parameter_record(9, &[146, 1, 0, 1, 2, 1, 7, 3, 8, 9, 1, 1, 0]),
            10,
        ),
        (
            &element_results,
            integer_parameter_record(
                11,
                &[148, 1, 0, 1, 1, 1, 1, 9, 3, 1, 1, 1, 1, 4, 1, 2, 1, 1, 0],
            ),
            16,
        ),
        (
            &load,
            integer_parameter_record(13, &[418, 2, 1, 3, 5, 7, 1, 1, 0]),
            6,
        ),
    ];

    for (case_index, (_entry, record, expected_end)) in cases.into_iter().enumerate() {
        assert_eq!(entity_primary_end(&record, &directory), Some(expected_end));
        let groups = analyze_trailing_pointer_groups_for_global_table(
            &record,
            &directory,
            crate::global::GlobalTable::V5Later,
        )
        .pointer_groups()
        .unwrap_or_else(|| panic!("FEM trailing pointer groups case {case_index}"));
        assert_eq!(groups.token_start, expected_end);
        assert_eq!(groups.associations().copied().collect::<Vec<_>>(), vec![1]);
    }
}

#[test]
fn element_results_boundary_rejects_an_incomplete_variable_item() {
    let element_results = directory_target_with_form(1, 148, 3);
    let directory = by_sequence([&element_results]);
    let record = integer_parameter_record(1, &[148, 1, 0, 1, 1, 1, 9, 3, 1, 1, 0, 1, 1, 4, 1, 2]);

    assert_eq!(
        entity_primary_end(&record, &directory),
        Some(record.tokens.len())
    );
    assert!(analyze_trailing_pointer_groups_for_global_table(
        &record,
        &directory,
        crate::global::GlobalTable::V5Later,
    )
    .pointer_groups()
    .is_none());
}
