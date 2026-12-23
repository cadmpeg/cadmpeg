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
fn type100_form0_boundary_follows_seven_primary_fields() {
    let association = directory_target(1, 212);
    let property = directory_target(5, 406);
    let source = directory_target(9, 100);
    let directory = by_sequence([&association, &property, &source]);
    let record = integer_parameter_record(9, &[100, 0, 0, 0, 1, 0, 1, 0, 1, 1, 1, 5]);

    assert_sole_groups(&record, &directory, 8, &[1], &[5]);
}

#[test]
fn type100_table_boundary_precedes_valid_generic_alternative() {
    let association_1 = directory_target(1, 212);
    let association_3 = directory_target(3, 212);
    let property = directory_target(5, 406);
    let source = directory_target(9, 100);
    let directory = by_sequence([&association_1, &association_3, &property, &source]);
    let record = integer_parameter_record(9, &[100, 0, 0, 0, 1, 0, 1, 2, 1, 3, 1, 5]);
    assert_eq!(valid_generic_starts(&record, &directory), [7, 8]);

    assert_sole_groups(&record, &directory, 8, &[3], &[5]);
}

#[test]
fn type100_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover() {
    let association = directory_target(1, 212);
    let property = directory_target(5, 406);
    let source = directory_target(9, 100);
    let directory = by_sequence([&association, &property, &source]);
    let wrong_field = token_parameter_record(
        9,
        vec![
            100.into(),
            TokenValue::String(b"bad-z".to_vec().into()),
            0.into(),
            0.into(),
            1.into(),
            0.into(),
            1.into(),
            0.into(),
            1.into(),
            1.into(),
            1.into(),
            5.into(),
        ],
    );
    assert_sole_boundary(&wrong_field, &directory, 8);

    for values in [
        vec![100, 0, 0, 0, 1, 0, 1],
        vec![100, 0, 0, 0, 1, 0, 1, 0, 1, 1, 1],
    ] {
        assert_no_groups(&integer_parameter_record(9, &values), &directory);
    }
}

#[test]
fn type104_forms_share_eleven_field_boundary() {
    let association = directory_target(1, 212);
    let property = directory_target(5, 406);
    for form in 0..=3 {
        let source = directory_target_with_form(9, 104, form);
        let directory = by_sequence([&association, &property, &source]);
        let record =
            integer_parameter_record(9, &[104, 1, 0, 1, 0, 0, -1, 0, 2, 0, 0, 1, 1, 1, 1, 5]);

        assert_sole_groups(&record, &directory, 12, &[1], &[5]);
    }
}

#[test]
fn type104_table_boundary_precedes_valid_generic_alternative() {
    let association = directory_target(1, 212);
    let property = directory_target(5, 406);
    let source = directory_target_with_form(9, 104, 1);
    let directory = by_sequence([&association, &property, &source]);
    let record = integer_parameter_record(9, &[104, 1, 0, 1, 0, 0, -1, 0, 2, 0, 3, 1, 1, 1, 1, 5]);

    assert_eq!(valid_generic_starts(&record, &directory), [10, 12]);

    assert_sole_boundary(&record, &directory, 12);
}

#[test]
fn type104_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover() {
    let association = directory_target(1, 212);
    let property = directory_target(5, 406);
    let source = directory_target(9, 104);
    let directory = by_sequence([&association, &property, &source]);
    let wrong_fields = token_parameter_record(
        9,
        vec![
            104.into(),
            1.into(),
            0.into(),
            1.into(),
            0.into(),
            0.into(),
            (-1).into(),
            0.into(),
            2.into(),
            0.into(),
            TokenValue::String(b"bad-x".to_vec().into()),
            TokenValue::String(b"bad-y".to_vec().into()),
            1.into(),
            1.into(),
            1.into(),
            5.into(),
        ],
    );
    assert_sole_boundary(&wrong_fields, &directory, 12);

    for values in [
        vec![104, 1, 0, 1, 0, 0, -1, 0, 2, 0],
        vec![104, 1, 0, 1, 0, 0, -1, 0, 2, 0, 0, 1, 1, 1, 1],
    ] {
        assert_no_groups(&integer_parameter_record(9, &values), &directory);
    }
}

#[test]
fn type108_forms_share_nine_field_boundary() {
    let association = directory_target(1, 212);
    let boundary = directory_target(7, 100);
    let property = directory_target(5, 406);
    for form in [-1, 0, 1] {
        let source = directory_target_with_form(9, 108, form);
        let pointer = if form == 0 { 0 } else { 7 };
        let directory = by_sequence([&association, &property, &boundary, &source]);
        let record =
            integer_parameter_record(9, &[108, 0, 0, 1, 2, pointer, 0, 0, 0, 1, 1, 1, 1, 5]);

        assert_sole_groups(&record, &directory, 10, &[1], &[5]);
    }
}

#[test]
fn type108_table_boundary_precedes_valid_generic_alternative() {
    let association = directory_target(1, 212);
    let boundary = directory_target(7, 100);
    let property = directory_target(5, 406);
    let source = directory_target_with_form(9, 108, 1);
    let directory = by_sequence([&association, &property, &boundary, &source]);
    let record = integer_parameter_record(9, &[108, 0, 0, 1, 2, 7, 0, 0, 3, 1, 1, 1, 1, 5]);

    assert_eq!(valid_generic_starts(&record, &directory), [8, 10]);

    assert_sole_boundary(&record, &directory, 10);
}

#[test]
fn type108_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover() {
    let association = directory_target(1, 212);
    let boundary = directory_target(7, 100);
    let property = directory_target(5, 406);
    let source = directory_target(9, 108);
    let directory = by_sequence([&association, &property, &boundary, &source]);
    let wrong_fields = token_parameter_record(
        9,
        vec![
            108.into(),
            0.into(),
            0.into(),
            1.into(),
            2.into(),
            7.into(),
            0.into(),
            0.into(),
            TokenValue::String(b"bad-z".to_vec().into()),
            TokenValue::String(b"bad-size".to_vec().into()),
            1.into(),
            1.into(),
            1.into(),
            5.into(),
        ],
    );
    assert_sole_boundary(&wrong_fields, &directory, 10);

    for values in [
        vec![108, 0, 0, 1, 2, 7, 0, 0, 0],
        vec![108, 0, 0, 1, 2, 7, 0, 0, 0, 1, 1, 1],
    ] {
        assert_no_groups(&integer_parameter_record(9, &values), &directory);
    }
}

#[test]
fn type312_forms_share_ten_field_boundary() {
    let association = directory_target(1, 212);
    let property = directory_target(3, 406);
    for (form, values) in [
        (0, vec![312, 4, 2, 1, 0, 0, 0, 0, 10, 20, 0, 1, 1, 1, 3]),
        (1, vec![312, 3, 1, 18, 0, 0, 1, 1, 2, -1, 0, 1, 1, 1, 3]),
    ] {
        let source = directory_target_with_form(5, 312, form);
        let directory = by_sequence([&association, &property, &source]);
        let record = integer_parameter_record(5, &values);
        assert_sole_groups(&record, &directory, 11, &[1], &[3]);
    }
}

#[test]
fn type312_table_boundary_precedes_valid_generic_alternative() {
    let association = directory_target(1, 212);
    let property_a = directory_target(3, 406);
    let property_b = directory_target(7, 406);
    let property_c = directory_target(9, 406);
    let source = directory_target(5, 312);
    let directory = by_sequence([&association, &property_a, &source, &property_b, &property_c]);
    let record =
        integer_parameter_record(5, &[312, 4, 2, 1, 1, 0, 0, 0, 10, 20, 2, 1, 1, 3, 3, 7, 9]);

    assert_eq!(valid_generic_starts(&record, &directory), [10, 11]);

    assert_sole_groups(&record, &directory, 11, &[1], &[3, 7, 9]);
}

#[test]
fn type312_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover() {
    let association = directory_target(1, 212);
    let property = directory_target(3, 406);
    for (form, mut values) in [
        (0, vec![312, 4, 2, 1, 0, 0, 0, 0, 10, 20, 0]),
        (1, vec![312, 3, 1, 18, 0, 0, 1, 1, 2, -1, 0]),
    ] {
        let source = directory_target_with_form(5, 312, form);
        let directory = by_sequence([&association, &property, &source]);
        let wrong_fields = token_parameter_record(
            5,
            values
                .iter()
                .enumerate()
                .map(|(index, value)| {
                    if index == 4 {
                        TokenValue::String(b"bad-slant".to_vec().into())
                    } else {
                        TokenValue::Integer(*value)
                    }
                })
                .chain([1, 1, 1, 3].into_iter().map(TokenValue::Integer))
                .collect(),
        );
        assert_sole_boundary(&wrong_fields, &directory, 11);

        values.truncate(10);
        let truncated_primary = integer_parameter_record(5, &values);
        assert_no_groups(&truncated_primary, &directory);

        values.push(0);
        values.extend([1, 1, 1]);
        let truncated_group = integer_parameter_record(5, &values);
        assert_no_groups(&truncated_group, &directory);
    }
}

#[test]
fn type314_form0_boundary_follows_optional_color_name_slot() {
    let association = directory_target(1, 212);
    let property = directory_target(3, 406);
    let source = directory_target(5, 314);
    let directory = by_sequence([&association, &property, &source]);
    for name in [
        TokenValue::String(b"orange".to_vec().into()),
        TokenValue::Omitted,
    ] {
        let record = token_parameter_record(
            5,
            vec![
                314.into(),
                10.into(),
                20.into(),
                30.into(),
                name,
                1.into(),
                1.into(),
                1.into(),
                3.into(),
            ],
        );
        assert_sole_groups(&record, &directory, 5, &[1], &[3]);
    }
}

#[test]
fn type314_table_boundary_precedes_valid_generic_alternative() {
    let association = directory_target(1, 212);
    let property_a = directory_target(3, 406);
    let property_b = directory_target(7, 406);
    let property_c = directory_target(9, 406);
    let source = directory_target(5, 314);
    let directory = by_sequence([&association, &property_a, &source, &property_b, &property_c]);
    let record = integer_parameter_record(5, &[314, 10, 20, 30, 2, 1, 1, 3, 3, 7, 9]);

    assert_eq!(valid_generic_starts(&record, &directory), [4, 5]);

    assert_sole_groups(&record, &directory, 5, &[1], &[3, 7, 9]);
}

#[test]
fn type314_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover() {
    let association = directory_target(1, 212);
    let property = directory_target(3, 406);
    let source = directory_target(5, 314);
    let directory = by_sequence([&association, &property, &source]);
    let wrong_field = token_parameter_record(
        5,
        vec![
            314.into(),
            10.into(),
            20.into(),
            30.into(),
            7.into(),
            1.into(),
            1.into(),
            1.into(),
            3.into(),
        ],
    );
    assert_sole_boundary(&wrong_field, &directory, 5);

    for values in [vec![314, 10, 20, 30], vec![314, 10, 20, 30, 1, 1, 1]] {
        assert_no_groups(&integer_parameter_record(5, &values), &directory);
    }
}

#[test]
fn type130_fixed_primary_boundary_follows_fourteen_fields() {
    let association = directory_target(1, 212);
    let property = directory_target(3, 406);
    let source = directory_target(7, 130);
    let directory = by_sequence([&association, &property, &source]);
    for values in [
        vec![
            130.into(),
            5.into(),
            1.into(),
            0.into(),
            0.into(),
            0.into(),
            TokenValue::real(0.5),
            0.into(),
            0.into(),
            0.into(),
            0.into(),
            0.into(),
            1.into(),
            0.into(),
            1.into(),
            1.into(),
            1.into(),
            1.into(),
            3.into(),
        ],
        vec![
            130.into(),
            5.into(),
            2.into(),
            0.into(),
            0.into(),
            1.into(),
            TokenValue::real(0.25),
            TokenValue::real(0.25),
            TokenValue::real(0.75),
            TokenValue::real(0.75),
            0.into(),
            0.into(),
            1.into(),
            0.into(),
            1.into(),
            1.into(),
            1.into(),
            1.into(),
            3.into(),
        ],
        vec![
            130.into(),
            5.into(),
            3.into(),
            9.into(),
            2.into(),
            2.into(),
            0.into(),
            0.into(),
            0.into(),
            0.into(),
            0.into(),
            0.into(),
            1.into(),
            0.into(),
            1.into(),
            1.into(),
            1.into(),
            1.into(),
            3.into(),
        ],
    ] {
        let record = token_parameter_record(7, values);
        assert_sole_groups(&record, &directory, 15, &[1], &[3]);
    }
}

#[test]
fn type130_table_boundary_precedes_valid_generic_alternative() {
    let association = directory_target(1, 212);
    let property = directory_target(3, 406);
    let source = directory_target(7, 130);
    let directory = by_sequence([&association, &property, &source]);
    let record = token_parameter_record(
        7,
        vec![
            130.into(),
            5.into(),
            1.into(),
            0.into(),
            0.into(),
            0.into(),
            TokenValue::real(0.5),
            0.into(),
            0.into(),
            0.into(),
            0.into(),
            0.into(),
            1.into(),
            0.into(),
            2.into(),
            1.into(),
            1.into(),
            3.into(),
            3.into(),
            3.into(),
            3.into(),
        ],
    );
    assert_eq!(valid_generic_starts(&record, &directory), [14, 15]);

    assert_sole_groups(&record, &directory, 15, &[1], &[3, 3, 3]);
}

#[test]
fn type130_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover() {
    let association = directory_target(1, 212);
    let property = directory_target(3, 406);
    let source = directory_target(7, 130);
    let directory = by_sequence([&association, &property, &source]);
    let wrong_fields = token_parameter_record(
        7,
        vec![
            130.into(),
            5.into(),
            1.into(),
            0.into(),
            0.into(),
            0.into(),
            TokenValue::String(b"bad-distance".to_vec().into()),
            0.into(),
            0.into(),
            0.into(),
            0.into(),
            0.into(),
            1.into(),
            0.into(),
            1.into(),
            1.into(),
            1.into(),
            1.into(),
            3.into(),
        ],
    );
    assert_sole_boundary(&wrong_fields, &directory, 15);

    for values in [
        vec![
            130.into(),
            5.into(),
            1.into(),
            0.into(),
            0.into(),
            0.into(),
            TokenValue::real(0.5),
            0.into(),
            0.into(),
            0.into(),
            0.into(),
            0.into(),
            1.into(),
            0.into(),
        ],
        vec![
            130.into(),
            5.into(),
            1.into(),
            0.into(),
            0.into(),
            0.into(),
            TokenValue::real(0.5),
            0.into(),
            0.into(),
            0.into(),
            0.into(),
            0.into(),
            1.into(),
            0.into(),
            1.into(),
            1.into(),
            1.into(),
            1.into(),
        ],
    ] {
        let record = token_parameter_record(7, values);
        assert_no_groups(&record, &directory);
    }
}

#[test]
fn type124_forms_follow_twelve_primary_fields() {
    for form in [0_i64, 1, 10, 11, 12] {
        let association = directory_target(3, 212);
        let property = directory_target(7, 406);
        let source = directory_target_with_form(9, 124, form);
        let directory = by_sequence([&association, &property, &source]);
        let explicit =
            integer_parameter_record(9, &[124, 1, 0, 0, 1, 0, 1, 0, 2, 0, 0, 1, 3, 1, 3, 1, 7]);
        let omitted = token_parameter_record(
            9,
            vec![
                124.into(),
                TokenValue::Omitted,
                TokenValue::Omitted,
                TokenValue::Omitted,
                TokenValue::Omitted,
                TokenValue::Omitted,
                TokenValue::Omitted,
                TokenValue::Omitted,
                TokenValue::Omitted,
                TokenValue::Omitted,
                TokenValue::Omitted,
                TokenValue::Omitted,
                TokenValue::Omitted,
                1.into(),
                3.into(),
                1.into(),
                7.into(),
            ],
        );

        for record in [explicit, omitted] {
            assert_sole_groups(&record, &directory, 13, &[3], &[7]);
        }
    }
}
