use super::assert_no_groups;
use super::assert_sole_groups;
use super::integer_parameter_record;
use super::token_parameter_record;
use crate::parameter::{structural_pointer_group_candidates, TokenValue};
use crate::test_support::directory_target;
use std::collections::BTreeMap;
#[test]
fn type123_entity_table_boundary_precedes_a_valid_generic_alternative() {
    let mut association = directory_target(1, 402);
    association.form = 7;
    let direction = directory_target(3, 123);
    let directory = BTreeMap::from([(1, &association), (3, &direction)]);
    let record = integer_parameter_record(3, &[123, 0, 0, 2, 1, 1, 0]);

    assert_sole_groups(&record, &directory, 4, &[1], &[]);
}

#[test]
fn type110_entity_table_boundary_precedes_valid_generic_alternatives() {
    let first_association = directory_target(1, 402);
    let second_association = directory_target(3, 402);
    let line = directory_target(5, 110);
    let directory = BTreeMap::from([
        (1, &first_association),
        (3, &second_association),
        (5, &line),
    ]);
    let record = integer_parameter_record(5, &[110, 7, 3, 3, 1, 3, 3, 1, 3, 0]);

    assert_sole_groups(&record, &directory, 7, &[3], &[]);
}

#[test]
fn type102_entity_table_boundary_follows_declared_child_count() {
    let association = directory_target(1, 402);
    let first_child = directory_target(3, 110);
    let second_child = directory_target(5, 110);
    let composite = directory_target(7, 102);
    let directory = BTreeMap::from([
        (1, &association),
        (3, &first_child),
        (5, &second_child),
        (7, &composite),
    ]);
    let record = integer_parameter_record(7, &[102, 2, 3, 5, 1, 1, 0]);

    assert_sole_groups(&record, &directory, 4, &[1], &[]);
}

#[test]
fn type102_malformed_count_does_not_enable_generic_recovery() {
    let association = directory_target(1, 402);
    let composite = directory_target(3, 102);
    let directory = BTreeMap::from([(1, &association), (3, &composite)]);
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

#[test]
fn type402_group_entity_table_boundary_precedes_valid_generic_alternatives() {
    for form in [1_i64, 7, 14, 15] {
        let mut group = directory_target(1, 402);
        group.form = form;
        let member = directory_target(3, 116);
        let second_member = directory_target(5, 402);
        let trailing_association = directory_target(7, 402);
        let directory = BTreeMap::from([
            (1, &group),
            (3, &member),
            (5, &second_member),
            (7, &trailing_association),
        ]);
        let record = integer_parameter_record(1, &[402, 2, 3, 5, 1, 7, 0]);

        assert_sole_groups(&record, &directory, 4, &[7], &[]);
    }
}

#[test]
fn type402_malformed_member_count_does_not_enable_generic_recovery() {
    let mut group = directory_target(1, 402);
    group.form = 7;
    let member = directory_target(3, 116);
    let second_member = directory_target(5, 402);
    let trailing_association = directory_target(7, 402);
    let directory = BTreeMap::from([
        (1, &group),
        (3, &member),
        (5, &second_member),
        (7, &trailing_association),
    ]);
    let record = token_parameter_record(
        1,
        vec![
            TokenValue::Integer(402),
            TokenValue::Omitted,
            TokenValue::Integer(3),
            TokenValue::Integer(5),
            TokenValue::Integer(1),
            TokenValue::Integer(7),
            TokenValue::Integer(0),
        ],
    );

    assert_no_groups(&record, &directory);
}

#[test]
fn type402_single_parent_boundary_follows_child_count() {
    for (values, expected_start) in [
        (vec![402, 1, 1, 3, 5, 1, 9, 0], 5),
        (vec![402, 1, 2, 3, 5, 7, 1, 9, 0], 6),
    ] {
        let mut source = directory_target(1, 402);
        source.form = 9;
        let parent = directory_target(3, 212);
        let child = directory_target(5, 212);
        let second_child = directory_target(7, 212);
        let trailing_association = directory_target(9, 212);
        let directory = BTreeMap::from([
            (1, &source),
            (3, &parent),
            (5, &child),
            (7, &second_child),
            (9, &trailing_association),
        ]);
        let record = integer_parameter_record(1, &values);

        assert_sole_groups(&record, &directory, expected_start, &[9], &[]);
    }
}

#[test]
fn type402_single_parent_boundary_precedes_valid_generic_alternative() {
    let mut source = directory_target(5, 402);
    source.form = 9;
    let parent = directory_target(1, 212);
    let child = directory_target(3, 212);
    let directory = BTreeMap::from([(1, &parent), (3, &child), (5, &source)]);
    let values = [402, 1, 2, 1, 1, 2, 1, 3, 0];
    let record = integer_parameter_record(5, &values);

    assert_sole_groups(&record, &directory, 6, &[3], &[]);
}

#[test]
fn type402_single_parent_malformed_counts_do_not_enable_generic_recovery() {
    let mut source = directory_target(5, 402);
    source.form = 9;
    let target = directory_target(1, 212);
    let directory = BTreeMap::from([(1, &target), (5, &source)]);
    let cases = [
        vec![402, 0, 1, 1, 1, 1, 1, 0],
        vec![402, 1, 0, 1, 1, 1, 1, 0],
        vec![402, 1, -1, 1, 1, 1, 1, 0],
        vec![402, 1, 100, 1, 1, 1, 1, 0],
        vec![402, 1, 1],
    ];

    for values in cases {
        let record = integer_parameter_record(5, &values);

        assert_no_groups(&record, &directory);
    }
}

#[test]
fn type230_entity_table_boundary_follows_island_count() {
    for (island_count, expected_start) in [(0_i64, 9), (1, 10), (2, 11)] {
        let association = directory_target(1, 212);
        let source = directory_target(3, 230);
        let directory = BTreeMap::from([(1, &association), (3, &source)]);
        let mut values = vec![0_i64; expected_start + 3];
        values[0] = 230;
        values[1] = 1;
        values[2] = 2;
        values[8] = island_count;
        for index in 0..usize::try_from(island_count).unwrap() {
            values[9 + index] = 1;
        }
        values[expected_start] = 1;
        values[expected_start + 1] = 1;
        values[expected_start + 2] = 0;
        let record = integer_parameter_record(3, &values);

        assert_sole_groups(&record, &directory, expected_start, &[1], &[]);
    }
}

#[test]
fn type230_entity_table_boundary_precedes_valid_generic_alternative() {
    let target_1 = directory_target(1, 212);
    let target_3 = directory_target(3, 212);
    let source = directory_target(5, 230);
    let directory = BTreeMap::from([(1, &target_1), (3, &target_3), (5, &source)]);
    let values = [230, 7, 2, 0, 0, 0, 1, 0, 1, 2, 1, 3, 0];
    let record = integer_parameter_record(5, &values);

    assert_sole_groups(&record, &directory, 10, &[3], &[]);
}

#[test]
fn type230_malformed_island_counts_do_not_enable_generic_recovery() {
    let target_1 = directory_target(1, 212);
    let target_5 = directory_target(5, 212);
    let source = directory_target(3, 230);
    let directory = BTreeMap::from([(1, &target_1), (3, &source), (5, &target_5)]);
    let cases = [
        vec![230, 1, 2, 0, 0, 0, 1, 0, -1, 1, 5, 0],
        vec![230, 1, 2, 0, 0, 0, 1, 0, 100, 1, 5, 0],
        vec![230, 1, 2],
        vec![230, 1, 2, 0, 0, 0, 1, 0, 2, 1],
    ];

    for values in cases {
        let record = integer_parameter_record(3, &values);

        assert_no_groups(&record, &directory);
    }
}

#[test]
fn type320_entity_table_boundary_follows_member_and_connect_counts() {
    for (member_count, connect_count, expected_start) in
        [(0_i64, 0_i64, 8), (1, 0, 9), (0, 1, 9), (2, 1, 11)]
    {
        let association = directory_target(1, 212);
        let member = directory_target(3, 132);
        let connect_point = directory_target(5, 132);
        let mut source = directory_target(7, 320);
        source.form = 0;
        let directory = BTreeMap::from([
            (1, &association),
            (3, &member),
            (5, &connect_point),
            (7, &source),
        ]);
        let member_count = usize::try_from(member_count).unwrap();
        let connect_count = usize::try_from(connect_count).unwrap();
        let mut values = vec![0_i64; expected_start + 3];
        values[0] = 320;
        values[3] = i64::try_from(member_count).unwrap();
        for index in 0..member_count {
            values[4 + index] = 3;
        }
        values[4 + member_count] = 0;
        values[5 + member_count] = 0;
        values[6 + member_count] = 0;
        values[7 + member_count] = i64::try_from(connect_count).unwrap();
        for index in 0..connect_count {
            values[8 + member_count + index] = 5;
        }
        values[expected_start] = 1;
        values[expected_start + 1] = 1;
        values[expected_start + 2] = 0;
        let record = integer_parameter_record(7, &values);

        assert_sole_groups(&record, &directory, expected_start, &[1], &[]);
    }
}

#[test]
fn type320_entity_table_boundary_precedes_valid_generic_alternative() {
    let target_1 = directory_target(1, 212);
    let target_3 = directory_target(3, 212);
    let source = directory_target(5, 320);
    let directory = BTreeMap::from([(1, &target_1), (3, &target_3), (5, &source)]);
    let values = [320, 0, 0, 1, 1, 0, 0, 0, 1, 2, 1, 3, 0];
    let record = integer_parameter_record(5, &values);

    assert_sole_groups(&record, &directory, 10, &[3], &[]);
}

#[test]
fn type320_malformed_counts_do_not_enable_generic_recovery() {
    let target_1 = directory_target(1, 212);
    let target_5 = directory_target(5, 212);
    let source = directory_target(3, 320);
    let directory = BTreeMap::from([(1, &target_1), (3, &source), (5, &target_5)]);
    let cases = [
        vec![320, 0, 0, -1, 1, 0, 0, 1, 5, 1, 5, 0],
        vec![320, 0, 0, 100, 1, 0, 0, 1, 5, 1, 5, 0],
        vec![320, 0, 0, 1, 1, 0, 0],
        vec![320, 0, 0, 1, 1, 0, 0, -1, 1, 5, 0],
        vec![320, 0, 0, 1, 1, 0, 0, 2, 5],
    ];

    for values in cases {
        let record = integer_parameter_record(3, &values);

        assert_no_groups(&record, &directory);
    }
}

#[test]
fn type180_forms_share_postorder_boundary() {
    for form in [0_i64, 1] {
        let mut source = directory_target(1, 180);
        source.form = form;
        let operand = directory_target(3, if form == 1 { 186 } else { 158 });
        let association = directory_target(7, 212);
        let directory = BTreeMap::from([(1, &source), (3, &operand), (7, &association)]);
        let record = integer_parameter_record(1, &[180, 3, -3, -5, 1, 1, 7, 0]);

        assert_sole_groups(&record, &directory, 5, &[7], &[]);
    }
}

#[test]
fn type180_table_boundary_precedes_generic_candidate() {
    let source = directory_target(1, 180);
    let association = directory_target(7, 212);
    let directory = BTreeMap::from([(1, &source), (7, &association)]);
    let record = integer_parameter_record(1, &[180, 5, -3, -5, 1, -3, 1, 7, 0]);

    let generic = structural_pointer_group_candidates(&record);
    assert_eq!(generic.len(), 1);
    assert_eq!(generic[0].token_start, 6);

    assert_no_groups(&record, &directory);
}

#[test]
fn type180_malformed_length_or_terms_do_not_enable_generic_recovery() {
    let source = directory_target(1, 180);
    let association = directory_target(7, 212);
    let directory = BTreeMap::from([(1, &source), (7, &association)]);
    for values in [
        vec![180, 2, -3, -5, 1, 7, 0],
        vec![180, 0, -3, -5, 1, 7, 0],
        vec![180, -1, -3, -5, 1, 7, 0],
        vec![180, 5, -3, -5, 1],
    ] {
        let record = integer_parameter_record(1, &values);
        assert_no_groups(&record, &directory);
    }

    let mut record = integer_parameter_record(1, &[180, 5, -3, -5, 1, 7, 0]);
    record.tokens[1].value = TokenValue::real(5.0);
    assert_no_groups(&record, &directory);
}
