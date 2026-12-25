// SPDX-License-Identifier: Apache-2.0

use super::assert_sole_groups;
use super::by_sequence;
use super::directory_target_with_form;

use super::super::entity_primary_end;
use super::integer_parameter_record;
use crate::test_support::directory_target;

#[test]
fn type406_implementor_defined_forms_use_common_count_boundary() {
    let association = directory_target(3, 212);
    let property = directory_target(5, 406);
    for (form, values, expected_start, expected_associations, expected_properties) in [
        (5557_i64, vec![406, 1, 42, 1, 3, 1, 5], 3, vec![3], vec![5]),
        (
            6007_i64,
            vec![406, 2, 10, 20, 1, 3, 1, 5],
            4,
            vec![3],
            vec![5],
        ),
        (
            9999_i64,
            vec![406, 2, 10, 20, 1, 3, 0],
            4,
            vec![3],
            Vec::new(),
        ),
    ] {
        let source = directory_target_with_form(1, 406, form);
        let directory = by_sequence([&source, &association, &property]);
        let record = integer_parameter_record(1, &values);
        assert_eq!(
            entity_primary_end(&record, &directory),
            Some(expected_start)
        );

        assert_sole_groups(
            &record,
            &directory,
            expected_start,
            &expected_associations,
            &expected_properties,
        );
    }
}
