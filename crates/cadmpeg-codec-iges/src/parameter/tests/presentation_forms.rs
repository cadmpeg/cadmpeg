use super::assert_no_groups;
use super::assert_sole_groups;
use super::by_sequence;
use super::generic_starts;
use super::integer_parameter_record;
use super::property_table_entries;
use super::token_parameter_record;
use crate::parameter::TokenValue;

#[test]
fn type406_form32_table_boundary_precedes_generic_candidate() {
    let entries = property_table_entries(32);
    let directory = by_sequence(&entries);
    let record = token_parameter_record(
        1,
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(3),
            TokenValue::String(b"JANE".to_vec().into()),
            TokenValue::String(b"ENG".to_vec().into()),
            TokenValue::Integer(4),
            TokenValue::Integer(3),
            TokenValue::Integer(3),
            TokenValue::Integer(3),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
    );
    let generic = generic_starts(&record);
    assert!(generic.contains(&4));
    assert!(generic.contains(&5));

    assert_sole_groups(&record, &directory, 5, &[3, 3, 3], &[]);
}

#[test]
fn type406_form32_malformed_np_or_span_does_not_enable_generic_recovery() {
    let entries = property_table_entries(32);
    let directory = by_sequence(&entries);
    for values in [
        vec![
            TokenValue::Integer(406),
            TokenValue::real(3.0),
            TokenValue::String(b"JANE".to_vec().into()),
            TokenValue::String(b"ENG".to_vec().into()),
            TokenValue::String(b"20260714.123456".to_vec().into()),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
        vec![
            TokenValue::Integer(406),
            TokenValue::Omitted,
            TokenValue::String(b"JANE".to_vec().into()),
            TokenValue::String(b"ENG".to_vec().into()),
            TokenValue::String(b"20260714.123456".to_vec().into()),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(0),
            TokenValue::String(b"JANE".to_vec().into()),
            TokenValue::String(b"ENG".to_vec().into()),
            TokenValue::String(b"20260714.123456".to_vec().into()),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(2),
            TokenValue::String(b"JANE".to_vec().into()),
            TokenValue::String(b"ENG".to_vec().into()),
            TokenValue::String(b"20260714.123456".to_vec().into()),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(3),
            TokenValue::String(b"JANE".to_vec().into()),
            TokenValue::String(b"ENG".to_vec().into()),
        ],
    ] {
        let record = token_parameter_record(1, values);
        assert_no_groups(&record, &directory);
    }
}

#[test]
fn type406_form33_entity_table_boundary_follows_fixed_values() {
    let entries = property_table_entries(33);
    let directory = by_sequence(&entries);
    for values in [
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(2),
            TokenValue::Integer(2),
            TokenValue::String(b"C".to_vec().into()),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(2),
            TokenValue::String(b"NO".to_vec().into()),
            TokenValue::String(b"C".to_vec().into()),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(2),
            TokenValue::Integer(2),
            TokenValue::Integer(1),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(2),
            TokenValue::Integer(2),
            TokenValue::Omitted,
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
    ] {
        let record = token_parameter_record(1, values);
        assert_sole_groups(&record, &directory, 4, &[3], &[]);
    }
}

#[test]
fn type406_form33_table_boundary_precedes_generic_candidate() {
    let entries = property_table_entries(33);
    let directory = by_sequence(&entries);
    let record = token_parameter_record(
        1,
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(2),
            TokenValue::Integer(2),
            TokenValue::String(b"C".to_vec().into()),
            TokenValue::Integer(5),
            TokenValue::Integer(3),
            TokenValue::Integer(3),
            TokenValue::Integer(3),
            TokenValue::Integer(3),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
    );
    let generic = generic_starts(&record);
    assert!(generic.contains(&4));
    assert!(generic.contains(&6));

    assert_sole_groups(&record, &directory, 4, &[3; 5], &[]);
}

#[test]
fn type406_form33_malformed_np_or_span_does_not_enable_generic_recovery() {
    let entries = property_table_entries(33);
    let directory = by_sequence(&entries);
    for values in [
        vec![
            TokenValue::Integer(406),
            TokenValue::real(2.0),
            TokenValue::Integer(2),
            TokenValue::String(b"C".to_vec().into()),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
        vec![
            TokenValue::Integer(406),
            TokenValue::Omitted,
            TokenValue::Integer(2),
            TokenValue::String(b"C".to_vec().into()),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(0),
            TokenValue::Integer(2),
            TokenValue::String(b"C".to_vec().into()),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(-1),
            TokenValue::Integer(2),
            TokenValue::String(b"C".to_vec().into()),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(3),
            TokenValue::Integer(2),
            TokenValue::String(b"C".to_vec().into()),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(2),
            TokenValue::Integer(2),
        ],
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(2),
            TokenValue::Integer(2),
            TokenValue::String(b"C".to_vec().into()),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
        ],
    ] {
        let record = token_parameter_record(1, values);
        assert_no_groups(&record, &directory);
    }
}

#[test]
fn type406_form2_entity_table_boundary_follows_fixed_values() {
    let entries = property_table_entries(2);
    let directory = by_sequence(&entries);
    let record = integer_parameter_record(1, &[406, 3, 0, 1, 2, 1, 3, 0]);

    assert_sole_groups(&record, &directory, 5, &[3], &[]);
}

#[test]
fn type406_form2_table_boundary_precedes_generic_candidate() {
    let entries = property_table_entries(2);
    let directory = by_sequence(&entries);
    let record = integer_parameter_record(1, &[406, 3, 0, 1, 1, 3, 0]);

    assert_eq!(generic_starts(&record), [4]);

    assert_no_groups(&record, &directory);
}

#[test]
fn type406_form2_malformed_np_or_span_does_not_enable_generic_recovery() {
    let entries = property_table_entries(2);
    let directory = by_sequence(&entries);
    for values in [
        vec![406, 2, 0, 1, 1, 3, 0],
        vec![406, 4, 0, 1, 2, 3, 0],
        vec![406, 3, 0, 1],
    ] {
        let record = integer_parameter_record(1, &values);
        assert_no_groups(&record, &directory);
    }

    let mut record = integer_parameter_record(1, &[406, 3, 0, 1, 2, 1, 3, 0]);
    record.tokens[1].value = TokenValue::real(3.0);
    assert_no_groups(&record, &directory);
}

#[test]
fn type406_form3_entity_table_boundary_follows_fixed_values() {
    let entries = property_table_entries(3);
    let directory = by_sequence(&entries);
    let record = token_parameter_record(
        1,
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(2),
            TokenValue::Integer(17),
            TokenValue::String(b"POWER".to_vec().into()),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
    );

    assert_sole_groups(&record, &directory, 4, &[3], &[]);
}

#[test]
fn type406_form3_table_boundary_precedes_generic_candidate() {
    let entries = property_table_entries(3);
    let directory = by_sequence(&entries);
    let record = integer_parameter_record(1, &[406, 2, 1, 3, 0]);

    let generic = generic_starts(&record);
    assert!(generic.contains(&2));

    assert_no_groups(&record, &directory);
}

#[test]
fn type406_form3_malformed_np_or_span_does_not_enable_generic_recovery() {
    let entries = property_table_entries(3);
    let directory = by_sequence(&entries);
    for values in [
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(1),
            TokenValue::Integer(17),
            TokenValue::String(b"POWER".to_vec().into()),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(2),
            TokenValue::Integer(17),
        ],
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(2),
            TokenValue::Integer(17),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
    ] {
        let record = token_parameter_record(1, values);
        assert_no_groups(&record, &directory);
    }
}

#[test]
fn type406_form8_entity_table_boundary_follows_fixed_values() {
    let entries = property_table_entries(8);
    let directory = by_sequence(&entries);
    for pin_number in [
        TokenValue::String(b"PA7".to_vec().into()),
        TokenValue::Integer(17),
    ] {
        let record = token_parameter_record(
            1,
            vec![
                TokenValue::Integer(406),
                TokenValue::Integer(1),
                pin_number,
                TokenValue::Integer(1),
                TokenValue::Integer(3),
                TokenValue::Integer(0),
            ],
        );

        assert_sole_groups(&record, &directory, 3, &[3], &[]);
    }
}

#[test]
fn type406_form8_table_boundary_precedes_generic_candidate() {
    let entries = property_table_entries(8);
    let directory = by_sequence(&entries);
    let record = integer_parameter_record(1, &[406, 1, 1, 3, 0]);

    let generic = generic_starts(&record);
    assert!(generic.contains(&2));

    assert_no_groups(&record, &directory);
}

#[test]
fn type406_form8_malformed_np_or_span_does_not_enable_generic_recovery() {
    let entries = property_table_entries(8);
    let directory = by_sequence(&entries);
    for values in [
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(2),
            TokenValue::String(b"PA7".to_vec().into()),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
        vec![TokenValue::Integer(406), TokenValue::Integer(1)],
    ] {
        let record = token_parameter_record(1, values);
        assert_no_groups(&record, &directory);
    }
}

#[test]
fn type406_form9_entity_table_boundary_follows_fixed_values() {
    let entries = property_table_entries(9);
    let directory = by_sequence(&entries);
    for first_number in [
        TokenValue::String(b"GENERIC".to_vec().into()),
        TokenValue::Integer(1),
    ] {
        let record = token_parameter_record(
            1,
            vec![
                TokenValue::Integer(406),
                TokenValue::Integer(4),
                first_number,
                TokenValue::String(b"MIL123".to_vec().into()),
                TokenValue::String(b"VEND42".to_vec().into()),
                TokenValue::String(b"INT99".to_vec().into()),
                TokenValue::Integer(1),
                TokenValue::Integer(3),
                TokenValue::Integer(0),
            ],
        );

        assert_sole_groups(&record, &directory, 6, &[3], &[]);
    }
}

#[test]
fn type406_form9_table_boundary_precedes_generic_candidate() {
    let entries = property_table_entries(9);
    let directory = by_sequence(&entries);
    let record = token_parameter_record(
        1,
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(4),
            TokenValue::String(b"GENERIC".to_vec().into()),
            TokenValue::String(b"MIL123".to_vec().into()),
            TokenValue::String(b"VEND42".to_vec().into()),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
    );

    let generic = generic_starts(&record);
    assert!(generic.contains(&5));

    assert_no_groups(&record, &directory);
}

#[test]
fn type406_form9_malformed_np_or_span_does_not_enable_generic_recovery() {
    let entries = property_table_entries(9);
    let directory = by_sequence(&entries);
    for values in [
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(3),
            TokenValue::String(b"GENERIC".to_vec().into()),
            TokenValue::String(b"MIL123".to_vec().into()),
            TokenValue::String(b"VEND42".to_vec().into()),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(4),
            TokenValue::String(b"GENERIC".to_vec().into()),
            TokenValue::String(b"MIL123".to_vec().into()),
            TokenValue::String(b"VEND42".to_vec().into()),
        ],
    ] {
        let record = token_parameter_record(1, values);
        assert_no_groups(&record, &directory);
    }
}

#[test]
fn type406_form10_entity_table_boundary_follows_fixed_values() {
    let entries = property_table_entries(10);
    let directory = by_sequence(&entries);
    for first_value in [
        TokenValue::Integer(1),
        TokenValue::Integer(2),
        TokenValue::String(b"1".to_vec().into()),
    ] {
        let record = token_parameter_record(
            1,
            vec![
                TokenValue::Integer(406),
                TokenValue::Integer(6),
                first_value,
                TokenValue::Integer(0),
                TokenValue::Integer(1),
                TokenValue::Integer(0),
                TokenValue::Integer(1),
                TokenValue::Integer(0),
                TokenValue::Integer(1),
                TokenValue::Integer(3),
                TokenValue::Integer(0),
            ],
        );

        assert_sole_groups(&record, &directory, 8, &[3], &[]);
    }
}

#[test]
fn type406_form10_table_boundary_precedes_generic_candidate() {
    let entries = property_table_entries(10);
    let directory = by_sequence(&entries);
    let record = token_parameter_record(
        1,
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(6),
            TokenValue::Integer(1),
            TokenValue::Integer(0),
            TokenValue::Integer(1),
            TokenValue::Integer(0),
            TokenValue::Integer(1),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
    );

    let generic = generic_starts(&record);
    assert!(generic.contains(&7));

    assert_no_groups(&record, &directory);
}

#[test]
fn type406_form10_malformed_np_or_span_does_not_enable_generic_recovery() {
    let entries = property_table_entries(10);
    let directory = by_sequence(&entries);
    for values in [
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(5),
            TokenValue::Integer(1),
            TokenValue::Integer(0),
            TokenValue::Integer(1),
            TokenValue::Integer(0),
            TokenValue::Integer(1),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(6),
            TokenValue::Integer(1),
            TokenValue::Integer(0),
            TokenValue::Integer(1),
            TokenValue::Integer(0),
            TokenValue::Integer(1),
        ],
    ] {
        let record = token_parameter_record(1, values);
        assert_no_groups(&record, &directory);
    }
}

#[test]
fn type406_form13_entity_table_boundary_follows_conditional_values() {
    let entries = property_table_entries(13);
    let directory = by_sequence(&entries);
    for (np, values, expected_start) in [
        (
            2,
            vec![
                TokenValue::Integer(406),
                TokenValue::Integer(2),
                TokenValue::real(2.5),
                TokenValue::String(b"AWG".to_vec().into()),
                TokenValue::Integer(1),
                TokenValue::Integer(3),
                TokenValue::Integer(0),
            ],
            4,
        ),
        (
            3,
            vec![
                TokenValue::Integer(406),
                TokenValue::Integer(3),
                TokenValue::real(2.5),
                TokenValue::String(b"AWG".to_vec().into()),
                TokenValue::String(b"ANSI123".to_vec().into()),
                TokenValue::Integer(1),
                TokenValue::Integer(3),
                TokenValue::Integer(0),
            ],
            5,
        ),
        (
            2,
            vec![
                TokenValue::Integer(406),
                TokenValue::Integer(2),
                TokenValue::String(b"2HNO".to_vec().into()),
                TokenValue::String(b"AWG".to_vec().into()),
                TokenValue::Integer(1),
                TokenValue::Integer(3),
                TokenValue::Integer(0),
            ],
            4,
        ),
    ] {
        assert_eq!(values[1], TokenValue::Integer(np));
        let record = token_parameter_record(1, values);
        assert_sole_groups(&record, &directory, expected_start, &[3], &[]);
    }
}

#[test]
fn type406_form13_table_boundary_precedes_generic_candidate() {
    let entries = property_table_entries(13);
    let directory = by_sequence(&entries);
    for values in [
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(2),
            TokenValue::real(2.5),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(3),
            TokenValue::real(2.5),
            TokenValue::String(b"AWG".to_vec().into()),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
    ] {
        let generic = generic_starts(&token_parameter_record(1, values.clone()));
        let expected_generic_start = if values[1] == TokenValue::Integer(2) {
            3
        } else {
            4
        };
        assert!(generic.contains(&expected_generic_start));

        let record = token_parameter_record(1, values);
        assert_no_groups(&record, &directory);
    }
}

#[test]
fn type406_form13_malformed_np_or_span_does_not_enable_generic_recovery() {
    let entries = property_table_entries(13);
    let directory = by_sequence(&entries);
    for values in [
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(4),
            TokenValue::real(2.5),
            TokenValue::String(b"AWG".to_vec().into()),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(3),
            TokenValue::real(2.5),
            TokenValue::String(b"AWG".to_vec().into()),
        ],
    ] {
        let record = token_parameter_record(1, values);
        assert_no_groups(&record, &directory);
    }
}
