use super::assert_no_groups;
use super::assert_sole_groups;
use super::by_sequence;
use super::generic_starts;
use super::property_table_entries;
use super::token_parameter_record;
use crate::parameter::TokenValue;

#[test]
fn type406_form14_entity_table_boundary_follows_string_list() {
    let entries = property_table_entries(14);
    let directory = by_sequence(&entries);
    for (values, expected_start) in [
        (
            vec![
                TokenValue::Integer(406),
                TokenValue::Integer(1),
                TokenValue::String(b"FLOW".to_vec().into()),
                TokenValue::Integer(1),
                TokenValue::Integer(3),
                TokenValue::Integer(0),
            ],
            3,
        ),
        (
            vec![
                TokenValue::Integer(406),
                TokenValue::Integer(2),
                TokenValue::String(b"FLOW".to_vec().into()),
                TokenValue::String(b"MOD".to_vec().into()),
                TokenValue::Integer(1),
                TokenValue::Integer(3),
                TokenValue::Integer(0),
            ],
            4,
        ),
        (
            vec![
                TokenValue::Integer(406),
                TokenValue::Integer(2),
                TokenValue::String(b"FLOW".to_vec().into()),
                TokenValue::Omitted,
                TokenValue::Integer(1),
                TokenValue::Integer(3),
                TokenValue::Integer(0),
            ],
            4,
        ),
        (
            vec![
                TokenValue::Integer(406),
                TokenValue::Integer(1),
                TokenValue::Integer(7),
                TokenValue::Integer(1),
                TokenValue::Integer(3),
                TokenValue::Integer(0),
            ],
            3,
        ),
    ] {
        let record = token_parameter_record(1, values);
        assert_sole_groups(&record, &directory, expected_start, &[3], &[]);
    }
}

#[test]
fn type406_form14_table_boundary_precedes_generic_candidate() {
    let entries = property_table_entries(14);
    let directory = by_sequence(&entries);
    let values = vec![
        TokenValue::Integer(406),
        TokenValue::Integer(2),
        TokenValue::String(b"FLOW".to_vec().into()),
        TokenValue::String(b"MOD".to_vec().into()),
        TokenValue::Integer(5),
        TokenValue::Integer(3),
        TokenValue::Integer(3),
        TokenValue::Integer(3),
        TokenValue::Integer(3),
        TokenValue::Integer(3),
        TokenValue::Integer(0),
    ];
    let record = token_parameter_record(1, values);
    let generic = generic_starts(&record);
    assert!(generic.contains(&4));
    assert!(generic.contains(&6));

    assert_sole_groups(&record, &directory, 4, &[3; 5], &[]);
}

#[test]
fn type406_form14_malformed_count_or_span_does_not_enable_generic_recovery() {
    let entries = property_table_entries(14);
    let directory = by_sequence(&entries);
    for values in [
        vec![
            TokenValue::Integer(406),
            TokenValue::real(1.0),
            TokenValue::String(b"FLOW".to_vec().into()),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
        vec![
            TokenValue::Integer(406),
            TokenValue::Omitted,
            TokenValue::String(b"FLOW".to_vec().into()),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(0),
            TokenValue::String(b"FLOW".to_vec().into()),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(-1),
            TokenValue::String(b"FLOW".to_vec().into()),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(3),
            TokenValue::String(b"FLOW".to_vec().into()),
            TokenValue::String(b"MOD".to_vec().into()),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(2),
            TokenValue::String(b"FLOW".to_vec().into()),
        ],
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(1),
            TokenValue::String(b"FLOW".to_vec().into()),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
        ],
    ] {
        let record = token_parameter_record(1, values);
        assert_no_groups(&record, &directory);
    }
}

#[test]
fn type406_form15_entity_table_boundary_follows_fixed_values() {
    let entries = property_table_entries(15);
    let directory = by_sequence(&entries);
    for name in [
        TokenValue::String(b"USERNM".to_vec().into()),
        TokenValue::Integer(1),
    ] {
        let record = token_parameter_record(
            1,
            vec![
                TokenValue::Integer(406),
                TokenValue::Integer(1),
                name,
                TokenValue::Integer(1),
                TokenValue::Integer(3),
                TokenValue::Integer(0),
            ],
        );

        assert_sole_groups(&record, &directory, 3, &[3], &[]);
    }
}

#[test]
fn type406_form15_table_boundary_precedes_generic_candidate() {
    let entries = property_table_entries(15);
    let directory = by_sequence(&entries);
    let values = vec![
        TokenValue::Integer(406),
        TokenValue::Integer(1),
        TokenValue::Integer(1),
        TokenValue::Integer(3),
        TokenValue::Integer(0),
    ];
    let generic = generic_starts(&token_parameter_record(1, values.clone()));
    assert!(generic.contains(&2));

    let record = token_parameter_record(1, values);
    assert_no_groups(&record, &directory);
}

#[test]
fn type406_form15_malformed_np_or_span_does_not_enable_generic_recovery() {
    let entries = property_table_entries(15);
    let directory = by_sequence(&entries);
    for values in [
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(2),
            TokenValue::String(b"USERNM".to_vec().into()),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(1),
            TokenValue::String(b"USERNM".to_vec().into()),
        ],
        vec![TokenValue::Integer(406), TokenValue::Integer(1)],
    ] {
        let record = token_parameter_record(1, values);
        assert_no_groups(&record, &directory);
    }
}

#[test]
fn type406_form24_entity_table_boundary_follows_definition_lists() {
    let entries = property_table_entries(24);
    let directory = by_sequence(&entries);
    for (values, expected_start) in [
        (
            vec![
                TokenValue::Integer(406),
                TokenValue::Integer(5),
                TokenValue::Integer(1),
                TokenValue::Integer(1),
                TokenValue::String(b"TOP1".to_vec().into()),
                TokenValue::Integer(1),
                TokenValue::String(b"SIGNAL_T".to_vec().into()),
                TokenValue::Integer(1),
                TokenValue::Integer(3),
                TokenValue::Integer(0),
            ],
            7,
        ),
        (
            vec![
                TokenValue::Integer(406),
                TokenValue::Integer(9),
                TokenValue::Integer(2),
                TokenValue::Integer(10),
                TokenValue::String(b"TOP1".to_vec().into()),
                TokenValue::Integer(1),
                TokenValue::String(b"SIGNAL_T".to_vec().into()),
                TokenValue::Integer(20),
                TokenValue::String(b"CORE".to_vec().into()),
                TokenValue::Integer(0),
                TokenValue::String(b"UNDEFINED".to_vec().into()),
                TokenValue::Integer(1),
                TokenValue::Integer(3),
                TokenValue::Integer(0),
            ],
            11,
        ),
        (
            vec![
                TokenValue::Integer(406),
                TokenValue::Integer(5),
                TokenValue::Integer(1),
                TokenValue::Integer(1),
                TokenValue::String(b"TOP1".to_vec().into()),
                TokenValue::Integer(1),
                TokenValue::Integer(1),
                TokenValue::Integer(1),
                TokenValue::Integer(3),
                TokenValue::Integer(0),
            ],
            7,
        ),
    ] {
        let record = token_parameter_record(1, values);
        assert_sole_groups(&record, &directory, expected_start, &[3], &[]);
    }
}

#[test]
fn type406_form24_table_boundary_precedes_generic_candidate() {
    let entries = property_table_entries(24);
    let directory = by_sequence(&entries);
    let values = vec![
        TokenValue::Integer(406),
        TokenValue::Integer(5),
        TokenValue::Integer(1),
        TokenValue::Integer(1),
        TokenValue::String(b"TOP1".to_vec().into()),
        TokenValue::Integer(1),
        TokenValue::Integer(1),
        TokenValue::Integer(3),
        TokenValue::Integer(0),
    ];
    let generic = generic_starts(&token_parameter_record(1, values.clone()));
    assert!(generic.contains(&6));

    let record = token_parameter_record(1, values);
    assert_no_groups(&record, &directory);
}

#[test]
fn type406_form24_malformed_np_or_span_does_not_enable_generic_recovery() {
    let entries = property_table_entries(24);
    let directory = by_sequence(&entries);
    for values in [
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(6),
            TokenValue::Integer(1),
            TokenValue::Integer(1),
            TokenValue::String(b"TOP1".to_vec().into()),
            TokenValue::Integer(1),
            TokenValue::String(b"SIGNAL_T".to_vec().into()),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(5),
            TokenValue::Integer(0),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(5),
            TokenValue::Integer(1),
            TokenValue::Integer(1),
            TokenValue::String(b"TOP1".to_vec().into()),
            TokenValue::Integer(1),
        ],
    ] {
        let record = token_parameter_record(1, values);
        assert_no_groups(&record, &directory);
    }
}

#[test]
fn type406_form25_entity_table_boundary_follows_level_lists() {
    let entries = property_table_entries(25);
    let directory = by_sequence(&entries);
    for (values, expected_start) in [
        (
            vec![
                TokenValue::Integer(406),
                TokenValue::Integer(3),
                TokenValue::String(b"BOARD".to_vec().into()),
                TokenValue::Integer(1),
                TokenValue::Integer(10),
                TokenValue::Integer(1),
                TokenValue::Integer(3),
                TokenValue::Integer(0),
            ],
            5,
        ),
        (
            vec![
                TokenValue::Integer(406),
                TokenValue::Integer(5),
                TokenValue::String(b"BOARD".to_vec().into()),
                TokenValue::Integer(3),
                TokenValue::Integer(10),
                TokenValue::Integer(20),
                TokenValue::Integer(30),
                TokenValue::Integer(1),
                TokenValue::Integer(3),
                TokenValue::Integer(0),
            ],
            7,
        ),
        (
            vec![
                TokenValue::Integer(406),
                TokenValue::Integer(3),
                TokenValue::String(b"BOARD".to_vec().into()),
                TokenValue::Integer(1),
                TokenValue::String(b"1HX".to_vec().into()),
                TokenValue::Integer(1),
                TokenValue::Integer(3),
                TokenValue::Integer(0),
            ],
            5,
        ),
    ] {
        let record = token_parameter_record(1, values);
        assert_sole_groups(&record, &directory, expected_start, &[3], &[]);
    }
}

#[test]
fn type406_form25_table_boundary_precedes_generic_candidate() {
    let entries = property_table_entries(25);
    let directory = by_sequence(&entries);
    let values = vec![
        TokenValue::Integer(406),
        TokenValue::Integer(3),
        TokenValue::String(b"BOARD".to_vec().into()),
        TokenValue::Integer(1),
        TokenValue::Integer(1),
        TokenValue::Integer(3),
        TokenValue::Integer(0),
    ];
    let generic = generic_starts(&token_parameter_record(1, values.clone()));
    assert!(generic.contains(&4));

    let record = token_parameter_record(1, values);
    assert_no_groups(&record, &directory);
}

#[test]
fn type406_form25_malformed_np_or_span_does_not_enable_generic_recovery() {
    let entries = property_table_entries(25);
    let directory = by_sequence(&entries);
    for values in [
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(4),
            TokenValue::String(b"BOARD".to_vec().into()),
            TokenValue::Integer(1),
            TokenValue::Integer(10),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(2),
            TokenValue::String(b"BOARD".to_vec().into()),
            TokenValue::Integer(0),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(3),
            TokenValue::String(b"BOARD".to_vec().into()),
            TokenValue::Integer(1),
        ],
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(3),
            TokenValue::String(b"BOARD".to_vec().into()),
            TokenValue::Integer(1),
            TokenValue::Integer(10),
        ],
    ] {
        let record = token_parameter_record(1, values);
        assert_no_groups(&record, &directory);
    }
}

#[test]
fn type406_form26_entity_table_boundary_follows_fixed_values() {
    let entries = property_table_entries(26);
    let directory = by_sequence(&entries);
    for values in [
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(3),
            TokenValue::real(0.8),
            TokenValue::real(0.7),
            TokenValue::Integer(5),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(3),
            TokenValue::String(b"BAD".to_vec().into()),
            TokenValue::real(0.7),
            TokenValue::Integer(6),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
    ] {
        let record = token_parameter_record(1, values);
        assert_sole_groups(&record, &directory, 5, &[3], &[]);
    }
}

#[test]
fn type406_form26_table_boundary_precedes_generic_candidate() {
    let entries = property_table_entries(26);
    let directory = by_sequence(&entries);
    let values = vec![
        TokenValue::Integer(406),
        TokenValue::Integer(3),
        TokenValue::real(0.8),
        TokenValue::real(0.7),
        TokenValue::Integer(1),
        TokenValue::Integer(3),
        TokenValue::Integer(0),
    ];
    let generic = generic_starts(&token_parameter_record(1, values.clone()));
    assert!(generic.contains(&4));

    let record = token_parameter_record(1, values);
    assert_no_groups(&record, &directory);
}

#[test]
fn type406_form26_malformed_np_or_span_does_not_enable_generic_recovery() {
    let entries = property_table_entries(26);
    let directory = by_sequence(&entries);
    for values in [
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(4),
            TokenValue::real(0.8),
            TokenValue::real(0.7),
            TokenValue::Integer(5),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
        vec![
            TokenValue::Integer(406),
            TokenValue::Omitted,
            TokenValue::real(0.8),
            TokenValue::real(0.7),
            TokenValue::Integer(5),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(3),
            TokenValue::real(0.8),
            TokenValue::real(0.7),
        ],
    ] {
        let record = token_parameter_record(1, values);
        assert_no_groups(&record, &directory);
    }
}

#[test]
fn type406_form28_entity_table_boundary_follows_fixed_values() {
    let entries = property_table_entries(28);
    let directory = by_sequence(&entries);
    for values in [
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(6),
            TokenValue::Integer(0),
            TokenValue::Integer(2),
            TokenValue::Integer(1),
            TokenValue::String(b"MM".to_vec().into()),
            TokenValue::Integer(0),
            TokenValue::Integer(3),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(6),
            TokenValue::Integer(0),
            TokenValue::Integer(2),
            TokenValue::Omitted,
            TokenValue::String(b"MM".to_vec().into()),
            TokenValue::Integer(0),
            TokenValue::Integer(3),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(6),
            TokenValue::Integer(9),
            TokenValue::Integer(2),
            TokenValue::Integer(1),
            TokenValue::String(b"MM".to_vec().into()),
            TokenValue::Integer(2),
            TokenValue::Integer(3),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
    ] {
        let record = token_parameter_record(1, values);
        assert_sole_groups(&record, &directory, 8, &[3], &[]);
    }
}

#[test]
fn type406_form28_table_boundary_precedes_generic_candidate() {
    let entries = property_table_entries(28);
    let directory = by_sequence(&entries);
    let values = vec![
        TokenValue::Integer(406),
        TokenValue::Integer(6),
        TokenValue::Integer(0),
        TokenValue::Integer(2),
        TokenValue::Integer(1),
        TokenValue::String(b"MM".to_vec().into()),
        TokenValue::Integer(0),
        TokenValue::Integer(1),
        TokenValue::Integer(3),
        TokenValue::Integer(0),
    ];
    let generic = generic_starts(&token_parameter_record(1, values.clone()));
    assert!(generic.contains(&7));

    let record = token_parameter_record(1, values);
    assert_no_groups(&record, &directory);
}

#[test]
fn type406_form28_malformed_np_or_span_does_not_enable_generic_recovery() {
    let entries = property_table_entries(28);
    let directory = by_sequence(&entries);
    for values in [
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(7),
            TokenValue::Integer(0),
            TokenValue::Integer(2),
            TokenValue::Integer(1),
            TokenValue::String(b"MM".to_vec().into()),
            TokenValue::Integer(0),
            TokenValue::Integer(3),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
        vec![
            TokenValue::Integer(406),
            TokenValue::Omitted,
            TokenValue::Integer(0),
            TokenValue::Integer(2),
            TokenValue::Integer(1),
            TokenValue::String(b"MM".to_vec().into()),
            TokenValue::Integer(0),
            TokenValue::Integer(3),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(6),
            TokenValue::Integer(0),
            TokenValue::Integer(2),
            TokenValue::Integer(1),
            TokenValue::String(b"MM".to_vec().into()),
            TokenValue::Integer(0),
        ],
    ] {
        let record = token_parameter_record(1, values);
        assert_no_groups(&record, &directory);
    }
}

#[test]
fn type406_form29_entity_table_boundary_follows_fixed_values() {
    let entries = property_table_entries(29);
    let directory = by_sequence(&entries);
    for values in [
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(8),
            TokenValue::Integer(0),
            TokenValue::Integer(2),
            TokenValue::Integer(2),
            TokenValue::real(0.1),
            TokenValue::real(-0.1),
            TokenValue::Integer(0),
            TokenValue::Integer(0),
            TokenValue::Integer(3),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(8),
            TokenValue::Integer(0),
            TokenValue::Integer(2),
            TokenValue::Omitted,
            TokenValue::real(0.1),
            TokenValue::real(-0.1),
            TokenValue::Integer(0),
            TokenValue::Integer(0),
            TokenValue::Integer(3),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
        vec![
            TokenValue::Integer(406),
            TokenValue::Integer(8),
            TokenValue::Integer(0),
            TokenValue::String(b"2".to_vec().into()),
            TokenValue::Integer(2),
            TokenValue::real(0.1),
            TokenValue::real(-0.1),
            TokenValue::Integer(0),
            TokenValue::Integer(0),
            TokenValue::Integer(3),
            TokenValue::Integer(1),
            TokenValue::Integer(3),
            TokenValue::Integer(0),
        ],
    ] {
        let record = token_parameter_record(1, values);
        assert_sole_groups(&record, &directory, 10, &[3], &[]);
    }
}
