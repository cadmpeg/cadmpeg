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
fn analytic_surface_forms_follow_fixed_primary_boundaries() {
    let association = directory_target(1, 212);
    let property = directory_target(3, 406);
    for (entity_type, form, primary, expected_start) in [
        (190_i64, 0_i64, vec![190, 5, 7], 3_usize),
        (190, 1, vec![190, 5, 7, 9], 4),
        (192, 0, vec![192, 5, 7, 2], 4),
        (192, 1, vec![192, 5, 7, 2, 9], 5),
        (194, 0, vec![194, 5, 7, 2, 30], 5),
        (194, 1, vec![194, 5, 7, 2, 30, 9], 6),
        (196, 0, vec![196, 5, 2], 3),
        (196, 1, vec![196, 5, 2, 7, 9], 5),
        (198, 0, vec![198, 5, 7, 4, 1], 5),
        (198, 1, vec![198, 5, 7, 4, 1, 9], 6),
    ] {
        let source = directory_target_with_form(7, entity_type, form);
        let directory = by_sequence([&association, &property, &source]);
        let mut values = primary;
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
    for (entity_type, form, primary, expected_start) in [
        (190_i64, 0_i64, vec![190, 5, 7], 3_usize),
        (190, 1, vec![190, 5, 7, 9], 4),
        (192, 0, vec![192, 5, 7, 2], 4),
        (192, 1, vec![192, 5, 7, 2, 9], 5),
        (194, 0, vec![194, 5, 7, 2, 30], 5),
        (194, 1, vec![194, 5, 7, 2, 30, 9], 6),
        (196, 0, vec![196, 5, 2], 3),
        (196, 1, vec![196, 5, 2, 7, 9], 5),
        (198, 0, vec![198, 5, 7, 4, 1], 5),
        (198, 1, vec![198, 5, 7, 4, 1, 9], 6),
    ] {
        let source = directory_target_with_form(7, entity_type, form);
        let directory = by_sequence([&association_1, &property, &source]);
        let mut values = primary;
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
    for (entity_type, form, primary, expected_start) in [
        (190_i64, 0_i64, vec![190, 5, 7], 3_usize),
        (190, 1, vec![190, 5, 7, 9], 4),
        (192, 0, vec![192, 5, 7, 2], 4),
        (192, 1, vec![192, 5, 7, 2, 9], 5),
        (194, 0, vec![194, 5, 7, 2, 30], 5),
        (194, 1, vec![194, 5, 7, 2, 30, 9], 6),
        (196, 0, vec![196, 5, 2], 3),
        (196, 1, vec![196, 5, 2, 7, 9], 5),
        (198, 0, vec![198, 5, 7, 4, 1], 5),
        (198, 1, vec![198, 5, 7, 4, 1, 9], 6),
    ] {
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
            let mut incomplete = primary;
            incomplete.extend([1, 1, 1]);
            incomplete
        }] {
            assert_no_groups(&integer_parameter_record(7, &values), &directory);
        }
    }
}

#[test]
fn type304_forms_use_fixed_and_counted_boundaries() {
    let association = directory_target(1, 212);
    let property = directory_target(3, 406);
    for (form, values, expected_start) in [
        (
            1_i64,
            vec![
                304.into(),
                1.into(),
                9.into(),
                2.into(),
                TokenValue::real(0.5),
                1.into(),
                1.into(),
                0.into(),
            ],
            5_usize,
        ),
        (
            2,
            vec![
                304.into(),
                2.into(),
                2.into(),
                1.into(),
                TokenValue::String(b"3".to_vec().into()),
                1.into(),
                1.into(),
                0.into(),
            ],
            5,
        ),
    ] {
        let source = directory_target_with_form(5, 304, form);
        let directory = by_sequence([&association, &property, &source]);
        let record = token_parameter_record(5, values);
        assert_sole_groups(&record, &directory, expected_start, &[1], &[]);
    }
}

#[test]
fn type304_table_boundary_precedes_valid_generic_alternative() {
    let association_1 = directory_target(1, 212);
    let association_3 = directory_target(3, 212);
    let property_5 = directory_target(5, 406);
    let source = directory_target(7, 304);
    let directory = by_sequence([&association_1, &association_3, &property_5, &source]);

    for (form, values, expected_start) in [
        (
            1_i64,
            vec![
                304.into(),
                1.into(),
                9.into(),
                2.into(),
                2.into(),
                1.into(),
                3.into(),
                6.into(),
                5.into(),
                5.into(),
                5.into(),
                5.into(),
                5.into(),
                5.into(),
            ],
            5_usize,
        ),
        (
            2,
            vec![
                304.into(),
                5.into(),
                2.into(),
                1.into(),
                2.into(),
                1.into(),
                2.into(),
                2.into(),
                1.into(),
                3.into(),
                6.into(),
                5.into(),
                5.into(),
                5.into(),
                5.into(),
                5.into(),
                5.into(),
            ],
            8,
        ),
    ] {
        let form_source = directory_target_with_form(7, 304, form);
        let mut form_directory = directory.clone();
        form_directory.insert(7, &form_source);
        let record = integer_parameter_record(7, &values);
        assert_eq!(
            valid_generic_starts(&record, &form_directory),
            if form == 1 { vec![4, 5] } else { vec![7, 8] },
            "Form {form}"
        );

        assert_sole_groups(
            &record,
            &form_directory,
            expected_start,
            &[3],
            &[5, 5, 5, 5, 5, 5],
        );
    }
}

#[test]
fn type304_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover() {
    let association = directory_target(1, 212);
    let property = directory_target(3, 406);
    for (form, wrong_fields, truncated_primary, truncated_group, expected_start) in [
        (
            1_i64,
            vec![
                304.into(),
                1.into(),
                9.into(),
                2.into(),
                TokenValue::String(b"bad-scale".to_vec().into()),
                1.into(),
                1.into(),
                0.into(),
            ],
            vec![304.into(), 1.into(), 9.into(), 2.into()],
            vec![
                304.into(),
                1.into(),
                9.into(),
                2.into(),
                TokenValue::real(0.5),
                1.into(),
                1.into(),
            ],
            5_usize,
        ),
        (
            2,
            vec![
                304.into(),
                5.into(),
                TokenValue::String(b"bad-length".to_vec().into()),
                1.into(),
                2.into(),
                1.into(),
                2.into(),
                TokenValue::String(b"3".to_vec().into()),
                1.into(),
                1.into(),
                0.into(),
            ],
            vec![
                304.into(),
                5.into(),
                2.into(),
                1.into(),
                2.into(),
                1.into(),
                2.into(),
            ],
            vec![
                304.into(),
                5.into(),
                2.into(),
                1.into(),
                2.into(),
                1.into(),
                2.into(),
                TokenValue::String(b"3".to_vec().into()),
                1.into(),
                1.into(),
            ],
            8,
        ),
    ] {
        let source = directory_target_with_form(5, 304, form);
        let directory = by_sequence([&association, &property, &source]);
        let record = token_parameter_record(5, wrong_fields);
        assert_sole_boundary(&record, &directory, expected_start);

        for values in [truncated_primary, truncated_group] {
            let record = token_parameter_record(5, values);
            assert_no_groups(&record, &directory);
        }
    }
}

#[test]
fn type310_nested_boundary_follows_character_and_motion_counts() {
    let association = directory_target(1, 212);
    let source = directory_target(5, 310);
    let directory = by_sequence([&association, &source]);
    for (values, expected_start) in [
        (
            vec![
                310.into(),
                1.into(),
                TokenValue::String(b"A".to_vec().into()),
                0.into(),
                10.into(),
                1.into(),
                65.into(),
                0.into(),
                0.into(),
                0.into(),
                1.into(),
                1.into(),
                0.into(),
            ],
            10_usize,
        ),
        (
            vec![
                310.into(),
                1.into(),
                TokenValue::String(b"A".to_vec().into()),
                0.into(),
                10.into(),
                1.into(),
                65.into(),
                0.into(),
                0.into(),
                2.into(),
                0.into(),
                1.into(),
                2.into(),
                1.into(),
                3.into(),
                4.into(),
                1.into(),
                1.into(),
                0.into(),
            ],
            16,
        ),
        (
            vec![
                310.into(),
                1.into(),
                TokenValue::String(b"A".to_vec().into()),
                0.into(),
                10.into(),
                2.into(),
                65.into(),
                0.into(),
                0.into(),
                0.into(),
                66.into(),
                8.into(),
                0.into(),
                1.into(),
                0.into(),
                8.into(),
                0.into(),
                1.into(),
                1.into(),
                0.into(),
            ],
            17,
        ),
    ] {
        let record = token_parameter_record(5, values);
        let groups = assert_sole_boundary(&record, &directory, expected_start);
        assert_eq!(groups.associations().copied().collect::<Vec<_>>(), vec![1]);
    }
}

#[test]
fn type310_nested_boundary_precedes_valid_generic_alternative() {
    let association_1 = directory_target(1, 212);
    let association_3 = directory_target(3, 212);
    let property_5 = directory_target(5, 406);
    let source = directory_target(7, 310);
    let directory = by_sequence([&association_1, &association_3, &property_5, &source]);
    let record = token_parameter_record(
        7,
        vec![
            310.into(),
            101.into(),
            TokenValue::String(b"MAIN".to_vec().into()),
            (-9).into(),
            10.into(),
            2.into(),
            65.into(),
            8.into(),
            0.into(),
            1.into(),
            TokenValue::Omitted,
            1.into(),
            2.into(),
            66.into(),
            8.into(),
            0.into(),
            2.into(),
            TokenValue::Omitted,
            0.into(),
            0.into(),
            1.into(),
            8.into(),
            2.into(),
            1.into(),
            3.into(),
            6.into(),
            5.into(),
            5.into(),
            5.into(),
            5.into(),
            5.into(),
            5.into(),
        ],
    );
    assert_eq!(valid_generic_starts(&record, &directory), [22, 23]);

    assert_sole_groups(&record, &directory, 23, &[3], &[5, 5, 5, 5, 5, 5]);
}

#[test]
fn type310_complete_wrong_fields_keep_boundary_and_malformed_spans_do_not_recover() {
    let association = directory_target(3, 212);
    let property = directory_target(5, 406);
    let source = directory_target(7, 310);
    let directory = by_sequence([&association, &property, &source]);
    let wrong_fields = token_parameter_record(
        7,
        vec![
            310.into(),
            101.into(),
            TokenValue::String(b"MAIN".to_vec().into()),
            (-9).into(),
            TokenValue::String(b"bad-scale".to_vec().into()),
            2.into(),
            65.into(),
            8.into(),
            0.into(),
            1.into(),
            TokenValue::Omitted,
            1.into(),
            2.into(),
            66.into(),
            8.into(),
            0.into(),
            2.into(),
            TokenValue::Omitted,
            0.into(),
            0.into(),
            1.into(),
            8.into(),
            0.into(),
            1.into(),
            3.into(),
            6.into(),
            5.into(),
            5.into(),
            5.into(),
            5.into(),
            5.into(),
            5.into(),
        ],
    );
    assert_sole_boundary(&wrong_fields, &directory, 23);

    let malformed = [
        token_parameter_record(
            7,
            vec![
                310.into(),
                101.into(),
                TokenValue::String(b"MAIN".to_vec().into()),
                0.into(),
                10.into(),
                0.into(),
                2.into(),
                1.into(),
                3.into(),
                0.into(),
            ],
        ),
        token_parameter_record(
            7,
            vec![
                310.into(),
                101.into(),
                TokenValue::String(b"MAIN".to_vec().into()),
                0.into(),
                10.into(),
                1.into(),
                65.into(),
                8.into(),
                0.into(),
                (-1).into(),
                1.into(),
                3.into(),
                0.into(),
            ],
        ),
        token_parameter_record(
            7,
            vec![
                310.into(),
                101.into(),
                TokenValue::String(b"MAIN".to_vec().into()),
                0.into(),
                10.into(),
                1.into(),
                65.into(),
                8.into(),
                0.into(),
                i64::MAX.into(),
            ],
        ),
        token_parameter_record(
            7,
            vec![
                310.into(),
                101.into(),
                TokenValue::String(b"MAIN".to_vec().into()),
                0.into(),
                10.into(),
                2.into(),
                65.into(),
                8.into(),
                0.into(),
                1.into(),
                TokenValue::Omitted,
                1.into(),
                2.into(),
                66.into(),
                8.into(),
                0.into(),
                2.into(),
                TokenValue::Omitted,
                0.into(),
                0.into(),
            ],
        ),
        token_parameter_record(
            7,
            vec![
                310.into(),
                101.into(),
                TokenValue::String(b"MAIN".to_vec().into()),
                0.into(),
                10.into(),
                2.into(),
                65.into(),
                8.into(),
                0.into(),
                1.into(),
                TokenValue::Omitted,
                1.into(),
                2.into(),
                66.into(),
                8.into(),
                0.into(),
                2.into(),
                TokenValue::Omitted,
                0.into(),
                0.into(),
                1.into(),
                8.into(),
                0.into(),
                1.into(),
                3.into(),
            ],
        ),
    ];
    for record in malformed {
        assert_no_groups(&record, &directory);
    }
}
