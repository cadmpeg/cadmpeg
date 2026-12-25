use super::assert_no_groups;
use super::assert_sole_groups;
use super::by_sequence;
use super::integer_parameter_record;
use super::token_parameter_record;
use crate::parameter::TokenValue;
use crate::test_support::directory_target;
#[test]
fn type110_entity_table_boundary_precedes_valid_generic_alternatives() {
    let first_association = directory_target(1, 402);
    let second_association = directory_target(3, 402);
    let line = directory_target(5, 110);
    let directory = by_sequence([&first_association, &second_association, &line]);
    let record = integer_parameter_record(5, &[110, 7, 3, 3, 1, 3, 3, 1, 3, 0]);

    assert_sole_groups(&record, &directory, 7, &[3], &[]);
}

#[test]
fn type102_malformed_count_does_not_enable_generic_recovery() {
    let association = directory_target(1, 402);
    let composite = directory_target(3, 102);
    let directory = by_sequence([&association, &composite]);
    let record = token_parameter_record(
        3,
        vec![
            TokenValue::Integer(102),
            TokenValue::Omitted,
            TokenValue::Integer(1),
            TokenValue::Integer(1),
            TokenValue::Integer(1),
            TokenValue::Integer(1),
            TokenValue::Integer(0),
        ],
    );

    assert_no_groups(&record, &directory);
}
