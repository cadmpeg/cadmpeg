use super::assert_no_groups;
use super::assert_sole_boundary;
use super::assert_sole_groups;
use super::by_sequence;
use super::directory_target_with_form;
use super::integer_parameter_record;
use super::token_parameter_record;
use super::valid_generic_starts;
use crate::parameter::TokenValue;
use crate::test_support::directory_target;

#[test]
fn type404_entity_table_boundary_follows_view_and_annotation_lists() {
    let association = directory_target(1, 212);
    let annotation = directory_target(3, 212);
    let property = directory_target(5, 406);
    let view = directory_target(7, 410);
    for (form, values, expected_start) in [
        (
            0_i64,
            vec![
                404_i64.into(),
                1_i64.into(),
                7_i64.into(),
                10_i64.into(),
                20_i64.into(),
                1_i64.into(),
                3_i64.into(),
                1_i64.into(),
                1_i64.into(),
                1_i64.into(),
                5_i64.into(),
            ],
            7_usize,
        ),
        (
            1_i64,
            vec![
                404_i64.into(),
                1_i64.into(),
                7_i64.into(),
                10_i64.into(),
                20_i64.into(),
                TokenValue::real(0.5),
                1_i64.into(),
                3_i64.into(),
                1_i64.into(),
                1_i64.into(),
                1_i64.into(),
                5_i64.into(),
            ],
            8,
        ),
    ] {
        let source = directory_target_with_form(9, 404, form);
        let directory = by_sequence([&association, &annotation, &property, &view, &source]);
        let record = token_parameter_record(9, values);
        assert_sole_groups(&record, &directory, expected_start, &[1], &[5]);
    }

    let source = directory_target(9, 404);
    let directory = by_sequence([&association, &annotation, &property, &view, &source]);
    assert_sole_groups(
        &token_parameter_record(
            9,
            vec![
                404_i64.into(),
                TokenValue::Omitted,
                1_i64.into(),
                3_i64.into(),
                1_i64.into(),
                1_i64.into(),
                1_i64.into(),
                5_i64.into(),
            ],
        ),
        &directory,
        4,
        &[1],
        &[5],
    );
}

#[test]
fn type404_table_boundary_precedes_valid_generic_alternative() {
    let association_1 = directory_target(1, 212);
    let association_3 = directory_target(3, 212);
    let annotation = directory_target(2, 212);
    let property = directory_target(5, 406);
    let view = directory_target(7, 410);
    let source = directory_target(9, 404);
    let directory = by_sequence([
        &association_1,
        &annotation,
        &association_3,
        &property,
        &view,
        &source,
    ]);
    let record = token_parameter_record(
        9,
        vec![
            404_i64.into(),
            1_i64.into(),
            7_i64.into(),
            10_i64.into(),
            20_i64.into(),
            1_i64.into(),
            2_i64.into(),
            1_i64.into(),
            1_i64.into(),
            1_i64.into(),
            5_i64.into(),
        ],
    );
    assert_eq!(valid_generic_starts(&record, &directory), [6, 7]);

    assert_sole_groups(&record, &directory, 7, &[1], &[5]);
}

#[test]
fn type404_malformed_counts_or_spans_do_not_enable_generic_recovery() {
    let association = directory_target(1, 212);
    let property = directory_target(5, 406);
    let view = directory_target(7, 410);
    let source = directory_target_with_form(9, 404, 1);
    let directory = by_sequence([&association, &property, &view, &source]);
    let malformed: Vec<Vec<TokenValue>> = vec![
        vec![
            404_i64.into(),
            TokenValue::String(b"bad-view-count".to_vec().into()),
            7_i64.into(),
            10_i64.into(),
            20_i64.into(),
            TokenValue::real(0.5),
            1_i64.into(),
            1_i64.into(),
            1_i64.into(),
            5_i64.into(),
        ],
        vec![
            404_i64.into(),
            (-1_i64).into(),
            7_i64.into(),
            10_i64.into(),
            20_i64.into(),
            TokenValue::real(0.5),
            1_i64.into(),
            1_i64.into(),
            1_i64.into(),
            5_i64.into(),
        ],
        vec![404_i64.into(), 1_i64.into(), 7_i64.into(), 10_i64.into()],
        vec![
            404_i64.into(),
            1_i64.into(),
            7_i64.into(),
            10_i64.into(),
            20_i64.into(),
            1_i64.into(),
        ],
        vec![
            404_i64.into(),
            1_i64.into(),
            7_i64.into(),
            10_i64.into(),
            20_i64.into(),
            1_i64.into(),
            TokenValue::String(b"bad-annotation-count".to_vec().into()),
            1_i64.into(),
            1_i64.into(),
            5_i64.into(),
        ],
    ];
    for values in malformed {
        let record = token_parameter_record(9, values);
        assert_no_groups(&record, &directory);
    }
}

#[test]
fn type141_entity_table_boundary_uses_nested_curve_counts() {
    for (counts, expected_start) in [
        (vec![0_i64], 8_usize),
        (vec![2], 10),
        (vec![0, 0], 11),
        (vec![1, 2], 14),
    ] {
        let association = directory_target(1, 212);
        let source = directory_target(3, 141);
        let directory = by_sequence([&association, &source]);
        let mut values = vec![0_i64; expected_start + 3];
        values[0] = 141;
        values[1] = i64::from(counts.iter().any(|count| *count > 0));
        values[2] = 1;
        values[3] = 1;
        values[4] = i64::try_from(counts.len()).expect("test count fits");
        let mut index = 5;
        for count in counts {
            values[index] = 1;
            values[index + 1] = 1;
            values[index + 2] = count;
            for pcurve_index in 0..usize::try_from(count).expect("test count is nonnegative") {
                values[index + 3 + pcurve_index] = 1;
            }
            index += 3 + usize::try_from(count).expect("test count is nonnegative");
        }
        values[expected_start] = 1;
        values[expected_start + 1] = 1;
        values[expected_start + 2] = 0;
        assert_eq!(index, expected_start);
        let record = integer_parameter_record(3, &values);

        assert_sole_groups(&record, &directory, expected_start, &[1], &[]);
    }
}

#[test]
fn type141_entity_table_boundary_precedes_valid_generic_alternative() {
    let target_1 = directory_target(1, 212);
    let target_3 = directory_target(3, 212);
    let source = directory_target(5, 141);
    let directory = by_sequence([&target_1, &target_3, &source]);
    let values = [141, 1, 1, 1, 1, 1, 3, 2, 1, 2, 1, 3, 0];
    let record = integer_parameter_record(5, &values);

    assert_sole_groups(&record, &directory, 10, &[3], &[]);
}

#[test]
fn type141_malformed_boundary_counts_do_not_enable_generic_recovery() {
    let association = directory_target(1, 212);
    let source = directory_target(3, 141);
    let directory = by_sequence([&association, &source]);
    for values in [
        vec![141, 1, 1, 0, 0, 1, 1, 0],
        vec![141, 1, 1, -1, 0, 1, 1, 0],
        vec![141, 1, 1, 100, 0, 1, 1, 0],
        vec![141, 1, 1, 1, 1, 1, 1, 1, 1, 0],
        vec![141, 1, 1, 1, 1, 1, 1, -1, 1, 1, 0],
    ] {
        let record = integer_parameter_record(3, &values);

        assert_no_groups(&record, &directory);
    }
}

#[test]
fn type142_form0_follows_five_primary_fields() {
    let surface = directory_target(3, 108);
    let model_curve = directory_target(5, 106);
    let parameter_curve = directory_target(7, 106);
    let association = directory_target(9, 212);
    let property = directory_target(11, 406);
    let source = directory_target(13, 142);
    let directory = by_sequence([
        &surface,
        &model_curve,
        &parameter_curve,
        &association,
        &property,
        &source,
    ]);
    let record = integer_parameter_record(13, &[142, 1, 3, 7, 5, 1, 1, 9, 1, 11]);

    assert_sole_groups(&record, &directory, 6, &[9], &[11]);
}

#[test]
fn type142_table_boundary_precedes_valid_generic_alternative() {
    let first_association = directory_target(1, 212);
    let surface = directory_target(3, 108);
    let model_curve = directory_target(5, 106);
    let parameter_curve = directory_target(7, 106);
    let second_association = directory_target(9, 212);
    let property = directory_target(11, 406);
    let source = directory_target(13, 142);
    let directory = by_sequence([
        &first_association,
        &surface,
        &model_curve,
        &parameter_curve,
        &second_association,
        &property,
        &source,
    ]);
    let record = integer_parameter_record(13, &[142, 1, 3, 7, 5, 2, 1, 9, 1, 11]);
    assert_eq!(valid_generic_starts(&record, &directory), [5, 6]);

    assert_sole_groups(&record, &directory, 6, &[9], &[11]);
}

#[test]
fn type142_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover() {
    let surface = directory_target(3, 108);
    let model_curve = directory_target(5, 106);
    let parameter_curve = directory_target(7, 106);
    let association = directory_target(9, 212);
    let property = directory_target(11, 406);
    let source = directory_target(13, 142);
    let directory = by_sequence([
        &surface,
        &model_curve,
        &parameter_curve,
        &association,
        &property,
        &source,
    ]);

    for preference in [
        TokenValue::String(b"bad".to_vec().into()),
        TokenValue::real(2.5),
    ] {
        let wrong = token_parameter_record(
            13,
            vec![
                142.into(),
                1.into(),
                3.into(),
                7.into(),
                5.into(),
                preference,
                1.into(),
                9.into(),
                1.into(),
                11.into(),
            ],
        );
        assert_sole_boundary(&wrong, &directory, 6);
    }

    for values in [vec![142, 1, 3, 7, 5], vec![142, 1, 3, 7, 5, 1, 1, 9, 1]] {
        assert_no_groups(&integer_parameter_record(13, &values), &directory);
    }
}

#[test]
fn type208_form0_follows_leader_count() {
    let note = directory_target(3, 212);
    let leader_one = directory_target_with_form(5, 214, 1);
    let leader_two = directory_target_with_form(7, 214, 1);
    let association = directory_target(9, 212);
    let property = directory_target(11, 406);
    let source = directory_target(13, 208);
    let directory = by_sequence([
        &note,
        &leader_one,
        &leader_two,
        &association,
        &property,
        &source,
    ]);

    for (values, expected_start) in [
        (vec![208, 0, 0, 0, 0, 3, 0, 1, 9, 1, 11], 7_usize),
        (vec![208, 0, 0, 0, 0, 3, 2, 5, 7, 1, 9, 1, 11], 9_usize),
    ] {
        let record = integer_parameter_record(13, &values);
        assert_sole_groups(&record, &directory, expected_start, &[9], &[11]);
    }
}

#[test]
fn type208_table_boundary_precedes_valid_generic_alternative() {
    let first_association = directory_target(1, 212);
    let note = directory_target(3, 212);
    let second_association = directory_target(9, 212);
    let property = directory_target(11, 406);
    let source = directory_target(13, 208);
    let directory = by_sequence([
        &first_association,
        &note,
        &second_association,
        &property,
        &source,
    ]);
    let record = integer_parameter_record(13, &[208, 0, 0, 0, 0, 3, 0, 2, 1, 9, 1, 11]);
    assert_eq!(valid_generic_starts(&record, &directory), [7, 8]);

    assert_sole_groups(&record, &directory, 7, &[1, 9], &[11]);
}

#[test]
fn type208_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover() {
    let note = directory_target(3, 212);
    let association = directory_target(9, 212);
    let property = directory_target(11, 406);
    let source = directory_target(13, 208);
    let directory = by_sequence([&note, &association, &property, &source]);

    for preference in [
        TokenValue::String(b"bad".to_vec().into()),
        TokenValue::real(2.5),
    ] {
        let wrong = token_parameter_record(
            13,
            vec![
                208.into(),
                0.into(),
                0.into(),
                0.into(),
                preference,
                3.into(),
                0.into(),
                1.into(),
                9.into(),
                1.into(),
                11.into(),
            ],
        );
        assert_sole_boundary(&wrong, &directory, 7);
    }

    for values in [
        vec![208, 0, 0, 0, 0, 3],
        vec![208, 0, 0, 0, 0, 3, 0, 1, 9, 1],
        vec![208, 0, 0, 0, 0, 3, -1, 1, 9, 1, 11],
    ] {
        assert_no_groups(&integer_parameter_record(13, &values), &directory);
    }
}

#[test]
fn type210_form0_follows_positive_leader_count() {
    let note = directory_target(3, 212);
    let leader_one = directory_target_with_form(5, 214, 1);
    let leader_two = directory_target_with_form(7, 214, 1);
    let association = directory_target(9, 212);
    let property = directory_target(11, 406);
    let source = directory_target(13, 210);
    let directory = by_sequence([
        &note,
        &leader_one,
        &leader_two,
        &association,
        &property,
        &source,
    ]);

    for (values, expected_start) in [
        (vec![210, 3, 1, 5, 1, 9, 1, 11], 4_usize),
        (vec![210, 3, 2, 5, 7, 1, 9, 1, 11], 5_usize),
    ] {
        let record = integer_parameter_record(13, &values);
        assert_sole_groups(&record, &directory, expected_start, &[9], &[11]);
    }
}

#[test]
fn type210_table_boundary_precedes_valid_generic_alternative() {
    let first_association = directory_target(1, 212);
    let note = directory_target(3, 212);
    let second_association = directory_target(9, 212);
    let property = directory_target(11, 406);
    let source = directory_target(13, 210);
    let directory = by_sequence([
        &first_association,
        &note,
        &second_association,
        &property,
        &source,
    ]);
    let record = integer_parameter_record(13, &[210, 3, 1, 2, 1, 9, 1, 11]);
    assert_eq!(valid_generic_starts(&record, &directory), [3, 4]);

    assert_sole_groups(&record, &directory, 4, &[9], &[11]);
}

#[test]
fn type210_complete_wrong_fields_keep_boundary_and_malformed_spans_do_not_recover() {
    let note = directory_target(3, 212);
    let leader = directory_target_with_form(5, 214, 1);
    let association = directory_target(9, 212);
    let property = directory_target(11, 406);
    let source = directory_target(13, 210);
    let directory = by_sequence([&note, &leader, &association, &property, &source]);

    for preference in [
        TokenValue::String(b"bad".to_vec().into()),
        TokenValue::real(3.5),
    ] {
        let wrong = token_parameter_record(
            13,
            vec![
                210.into(),
                preference,
                1.into(),
                5.into(),
                1.into(),
                9.into(),
                1.into(),
                11.into(),
            ],
        );
        assert_sole_boundary(&wrong, &directory, 4);
    }

    let wrong_count = token_parameter_record(
        13,
        vec![
            210.into(),
            3.into(),
            TokenValue::real(1.5),
            5.into(),
            1.into(),
            9.into(),
            1.into(),
            11.into(),
        ],
    );
    assert_no_groups(&wrong_count, &directory);

    for values in [
        vec![210, 3, 1, 5, 1, 9, 1],
        vec![210, 3, 0, 1, 9, 1, 11],
        vec![210, 3, -1, 1, 9, 1, 11],
        vec![210, 3],
    ] {
        assert_no_groups(&integer_parameter_record(13, &values), &directory);
    }
}

#[test]
fn type212_forms_follow_string_count() {
    let text_block = |text: &[u8]| -> Vec<TokenValue> {
        vec![
            TokenValue::Integer(i64::try_from(text.len()).expect("test text length fits i64")),
            TokenValue::Integer(1),
            TokenValue::Integer(1),
            TokenValue::Integer(1),
            TokenValue::Integer(0),
            TokenValue::Integer(0),
            TokenValue::Integer(0),
            TokenValue::Integer(0),
            TokenValue::Integer(0),
            TokenValue::Integer(0),
            TokenValue::Integer(0),
            TokenValue::String(text.to_vec().into()),
        ]
    };
    let cases = [
        (
            {
                let mut values = vec![TokenValue::Integer(212), TokenValue::Integer(1)];
                values.extend(text_block(b"A"));
                values.extend([
                    TokenValue::Integer(1),
                    TokenValue::Integer(3),
                    TokenValue::Integer(1),
                    TokenValue::Integer(5),
                ]);
                values
            },
            14_usize,
        ),
        (
            {
                let mut values = vec![TokenValue::Integer(212), TokenValue::Integer(2)];
                values.extend(text_block(b"A"));
                values.extend(text_block(b"BC"));
                values.extend([
                    TokenValue::Integer(1),
                    TokenValue::Integer(3),
                    TokenValue::Integer(1),
                    TokenValue::Integer(5),
                ]);
                values
            },
            26_usize,
        ),
    ];

    for form in [0, 1, 2, 3, 4, 5, 6, 7, 8, 100, 101, 102, 105] {
        let association = directory_target(3, 212);
        let property = directory_target(5, 406);
        let source = directory_target_with_form(7, 212, form);
        let directory = by_sequence([&association, &property, &source]);
        for (values, expected_start) in &cases {
            let record = token_parameter_record(7, values.clone());
            assert_sole_groups(&record, &directory, *expected_start, &[3], &[5]);
        }
    }
}
