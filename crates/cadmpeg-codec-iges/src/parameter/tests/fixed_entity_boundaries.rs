use super::assert_no_groups;
use super::assert_sole_boundary;
use super::assert_sole_groups;
use super::by_sequence;
use super::directory_target_with_form;
use super::integer_parameter_record;
use super::token_parameter_record;
use super::valid_generic_starts;
use crate::parameter::entity_primary_end;
use crate::parameter::TokenValue;
use crate::test_support::directory_target;

#[test]
fn type124_table_boundary_precedes_valid_generic_alternative() {
    for form in [0_i64, 1, 10, 11, 12] {
        let first_association = directory_target(1, 212);
        let second_association = directory_target(3, 212);
        let property = directory_target(7, 406);
        let source = directory_target_with_form(9, 124, form);
        let directory = by_sequence([&first_association, &second_association, &property, &source]);
        let record =
            integer_parameter_record(9, &[124, 1, 0, 0, 1, 0, 1, 0, 2, 0, 0, 1, 2, 1, 3, 1, 7]);
        assert_eq!(
            valid_generic_starts(&record, &directory),
            [12, 13],
            "Form {form}"
        );

        assert_sole_groups(&record, &directory, 13, &[3], &[7]);
    }
}

#[test]
fn type124_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover() {
    for form in [0_i64, 1, 10, 11, 12] {
        let association = directory_target(3, 212);
        let property = directory_target(7, 406);
        let source = directory_target_with_form(9, 124, form);
        let directory = by_sequence([&association, &property, &source]);
        let wrong = token_parameter_record(
            9,
            vec![
                124.into(),
                1.into(),
                0.into(),
                0.into(),
                1.into(),
                0.into(),
                1.into(),
                TokenValue::String(b"bad".to_vec().into()),
                2.into(),
                0.into(),
                0.into(),
                1.into(),
                3.into(),
                1.into(),
                3.into(),
                1.into(),
                7.into(),
            ],
        );
        assert_sole_boundary(&wrong, &directory, 13);

        for values in [
            vec![124, 1, 0, 0, 1, 0, 1, 0, 2, 0, 0, 1],
            vec![124, 1, 0, 0, 1, 0, 1, 0, 2, 0, 0, 1, 3, 1, 3, 1],
        ] {
            assert_no_groups(&integer_parameter_record(9, &values), &directory);
        }
    }
}

#[test]
fn type125_forms_follow_six_primary_fields() {
    for form in 0..=4 {
        let association = directory_target(5, 212);
        let property = directory_target(9, 406);
        let source = directory_target_with_form(11, 125, form);
        let directory = by_sequence([&association, &property, &source]);
        let record = integer_parameter_record(11, &[125, 10, 20, 3, 4, 0, 0, 1, 5, 1, 9]);

        assert_sole_groups(&record, &directory, 7, &[5], &[9]);
    }
}

#[test]
fn type118_forms_follow_four_primary_fields() {
    for form in [0_i64, 1] {
        let association = directory_target(5, 212);
        let property = directory_target(9, 406);
        let source = directory_target_with_form(11, 118, form);
        let directory = by_sequence([&association, &property, &source]);
        let explicit = integer_parameter_record(11, &[118, 3, 7, 0, 0, 1, 5, 1, 9]);
        let omitted = token_parameter_record(
            11,
            vec![
                118.into(),
                3.into(),
                7.into(),
                TokenValue::Omitted,
                TokenValue::Omitted,
                1.into(),
                5.into(),
                1.into(),
                9.into(),
            ],
        );

        for record in [explicit, omitted] {
            assert_sole_groups(&record, &directory, 5, &[5], &[9]);
        }
    }
}

#[test]
fn type118_table_boundary_precedes_valid_generic_alternative() {
    for form in [0_i64, 1] {
        let first_association = directory_target(1, 212);
        let second_association = directory_target(5, 212);
        let property = directory_target(9, 406);
        let source = directory_target_with_form(11, 118, form);
        let directory = by_sequence([&first_association, &second_association, &property, &source]);
        let record = integer_parameter_record(11, &[118, 3, 7, 0, 2, 1, 5, 1, 9]);
        assert_eq!(
            valid_generic_starts(&record, &directory),
            [4, 5],
            "Form {form}"
        );

        assert_sole_groups(&record, &directory, 5, &[5], &[9]);
    }
}

#[test]
fn type118_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover() {
    for form in [0_i64, 1] {
        let association = directory_target(5, 212);
        let property = directory_target(9, 406);
        let source = directory_target_with_form(11, 118, form);
        let directory = by_sequence([&association, &property, &source]);
        let wrong = token_parameter_record(
            11,
            vec![
                118.into(),
                3.into(),
                7.into(),
                TokenValue::String(b"bad".to_vec().into()),
                0.into(),
                1.into(),
                5.into(),
                1.into(),
                9.into(),
            ],
        );
        assert_sole_boundary(&wrong, &directory, 5);

        for values in [vec![118, 3, 7, 0], vec![118, 3, 7, 0, 0, 1, 5, 1]] {
            assert_no_groups(&integer_parameter_record(11, &values), &directory);
        }
    }
}

#[test]
fn type120_form0_follows_four_primary_fields() {
    let association = directory_target(5, 212);
    let property = directory_target(9, 406);
    let source = directory_target(11, 120);
    let directory = by_sequence([&association, &property, &source]);
    let record = integer_parameter_record(11, &[120, 3, 7, 0, 1, 1, 5, 1, 9]);

    assert_sole_groups(&record, &directory, 5, &[5], &[9]);
}

#[test]
fn type120_table_boundary_precedes_valid_generic_alternative() {
    let first_association = directory_target(1, 212);
    let axis = directory_target(3, 110);
    let second_association = directory_target(5, 212);
    let generatrix = directory_target(7, 110);
    let property = directory_target(9, 406);
    let source = directory_target(11, 120);
    let directory = by_sequence([
        &first_association,
        &axis,
        &second_association,
        &generatrix,
        &property,
        &source,
    ]);
    let record = integer_parameter_record(11, &[120, 3, 7, 0, 2, 1, 5, 1, 9]);
    assert_eq!(valid_generic_starts(&record, &directory), [4, 5]);

    assert_sole_groups(&record, &directory, 5, &[5], &[9]);
}

#[test]
fn type120_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover() {
    let association = directory_target(5, 212);
    let property = directory_target(9, 406);
    let source = directory_target(11, 120);
    let directory = by_sequence([&association, &property, &source]);
    let wrong = token_parameter_record(
        11,
        vec![
            120.into(),
            3.into(),
            7.into(),
            0.into(),
            TokenValue::String(b"bad".to_vec().into()),
            1.into(),
            5.into(),
            1.into(),
            9.into(),
        ],
    );
    assert_sole_boundary(&wrong, &directory, 5);

    for values in [vec![120, 3, 7, 0], vec![120, 3, 7, 0, 1, 1, 5, 1]] {
        assert_no_groups(&integer_parameter_record(11, &values), &directory);
    }
}

#[test]
fn type122_form0_follows_four_primary_fields() {
    let association = directory_target(5, 212);
    let property = directory_target(9, 406);
    let source = directory_target(11, 122);
    let directory = by_sequence([&association, &property, &source]);
    let record = integer_parameter_record(11, &[122, 3, 0, 1, 1, 1, 5, 1, 9]);

    assert_sole_groups(&record, &directory, 5, &[5], &[9]);
}

#[test]
fn type122_table_boundary_precedes_valid_generic_alternative() {
    let first_association = directory_target(1, 212);
    let directrix = directory_target(3, 110);
    let second_association = directory_target(5, 212);
    let property = directory_target(9, 406);
    let source = directory_target(11, 122);
    let directory = by_sequence([
        &first_association,
        &directrix,
        &second_association,
        &property,
        &source,
    ]);
    let record = integer_parameter_record(11, &[122, 3, 0, 1, 2, 1, 5, 1, 9]);
    assert_eq!(valid_generic_starts(&record, &directory), [4, 5]);

    assert_sole_groups(&record, &directory, 5, &[5], &[9]);
}

#[test]
fn type122_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover() {
    let association = directory_target(5, 212);
    let property = directory_target(9, 406);
    let source = directory_target(11, 122);
    let directory = by_sequence([&association, &property, &source]);
    let wrong = token_parameter_record(
        11,
        vec![
            122.into(),
            3.into(),
            0.into(),
            1.into(),
            TokenValue::String(b"bad".to_vec().into()),
            1.into(),
            5.into(),
            1.into(),
            9.into(),
        ],
    );
    assert_sole_boundary(&wrong, &directory, 5);

    for values in [vec![122, 3, 0, 1], vec![122, 3, 0, 1, 1, 1, 5, 1]] {
        assert_no_groups(&integer_parameter_record(11, &values), &directory);
    }
}

#[test]
fn type182_form0_follows_four_primary_fields() {
    let tree = directory_target(7, 180);
    let association = directory_target(9, 212);
    let property = directory_target(11, 406);
    let source = directory_target(13, 182);
    let directory = by_sequence([&tree, &association, &property, &source]);
    let record = integer_parameter_record(13, &[182, 7, 1, 2, 3, 1, 9, 1, 11]);

    assert_sole_groups(&record, &directory, 5, &[9], &[11]);
}

#[test]
fn type182_table_boundary_precedes_valid_generic_alternative() {
    let first_association = directory_target(1, 212);
    let tree = directory_target(7, 180);
    let second_association = directory_target(9, 212);
    let property = directory_target(11, 406);
    let source = directory_target(13, 182);
    let directory = by_sequence([
        &first_association,
        &tree,
        &second_association,
        &property,
        &source,
    ]);
    let record = integer_parameter_record(13, &[182, 7, 1, 2, 2, 1, 9, 1, 11]);
    assert_eq!(valid_generic_starts(&record, &directory), [4, 5]);

    assert_sole_groups(&record, &directory, 5, &[9], &[11]);
}

#[test]
fn type182_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover() {
    let tree = directory_target(7, 180);
    let association = directory_target(9, 212);
    let property = directory_target(11, 406);
    let source = directory_target(13, 182);
    let directory = by_sequence([&tree, &association, &property, &source]);
    let wrong = token_parameter_record(
        13,
        vec![
            182.into(),
            7.into(),
            1.into(),
            2.into(),
            TokenValue::String(b"bad".to_vec().into()),
            1.into(),
            9.into(),
            1.into(),
            11.into(),
        ],
    );
    assert_sole_boundary(&wrong, &directory, 5);

    for values in [vec![182, 7, 1, 2], vec![182, 7, 1, 2, 3, 1, 9, 1]] {
        assert_no_groups(&integer_parameter_record(13, &values), &directory);
    }
}

#[test]
fn type186_form0_follows_void_shell_pairs() {
    let first_association = directory_target(1, 212);
    let second_association = directory_target(3, 212);
    let shell = directory_target(57, 514);
    let property = directory_target(59, 406);
    let source = directory_target(61, 186);
    let directory = by_sequence([
        &first_association,
        &second_association,
        &shell,
        &property,
        &source,
    ]);
    let record = integer_parameter_record(61, &[186, 57, 1, 0, 1, 3, 1, 59]);

    assert_sole_groups(&record, &directory, 4, &[3], &[59]);
}

#[test]
fn type186_table_boundary_precedes_valid_generic_alternative() {
    let first_association = directory_target(1, 212);
    let second_association = directory_target(3, 212);
    let shell = directory_target(57, 514);
    let void_shell = directory_target(111, 514);
    let property = directory_target(113, 406);
    let source = directory_target(115, 186);
    let directory = by_sequence([
        &first_association,
        &second_association,
        &shell,
        &void_shell,
        &property,
        &source,
    ]);
    let record = integer_parameter_record(115, &[186, 57, 1, 1, 111, 2, 1, 3, 1, 113]);
    assert_eq!(valid_generic_starts(&record, &directory), [5, 6]);

    assert_sole_groups(&record, &directory, 6, &[3], &[113]);
}

#[test]
fn type186_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover() {
    let first_association = directory_target(1, 212);
    let second_association = directory_target(3, 212);
    let shell = directory_target(57, 514);
    let void_shell = directory_target(111, 514);
    let property = directory_target(113, 406);
    let source = directory_target(115, 186);
    let directory = by_sequence([
        &first_association,
        &second_association,
        &shell,
        &void_shell,
        &property,
        &source,
    ]);
    for wrong_field in [
        TokenValue::String(b"bad".to_vec().into()),
        TokenValue::real(2.5),
    ] {
        let wrong = token_parameter_record(
            115,
            vec![
                186.into(),
                57.into(),
                1.into(),
                1.into(),
                111.into(),
                wrong_field,
                1.into(),
                3.into(),
                1.into(),
                113.into(),
            ],
        );
        assert_sole_boundary(&wrong, &directory, 6);
    }

    for record in [
        integer_parameter_record(115, &[186, 57, 1, 1]),
        integer_parameter_record(115, &[186, 57, 1, 1, 111, 0, 1, 3, 1]),
        integer_parameter_record(115, &[186, 57, 1, -1, 1, 3, 1, 113]),
    ] {
        assert_no_groups(&record, &directory);
    }
}

#[test]
fn type_brep_entity_table_boundaries_follow_counted_and_nested_lists() {
    let association = directory_target(1, 212);
    let property = directory_target(3, 406);
    for (entity_type, form, values, expected_start) in [
        (
            502_i64,
            1_i64,
            vec![
                502.into(),
                1.into(),
                0.into(),
                0.into(),
                0.into(),
                1.into(),
                1.into(),
                1.into(),
                3.into(),
            ],
            5_usize,
        ),
        (
            504,
            1,
            vec![
                504.into(),
                1.into(),
                1.into(),
                5.into(),
                1.into(),
                7.into(),
                1.into(),
                1.into(),
                1.into(),
                1.into(),
                3.into(),
            ],
            7,
        ),
        (
            508,
            1,
            vec![
                508.into(),
                1.into(),
                0.into(),
                5.into(),
                1.into(),
                1.into(),
                0.into(),
                1.into(),
                1.into(),
                1.into(),
                3.into(),
            ],
            7,
        ),
        (
            508,
            1,
            vec![
                508.into(),
                1.into(),
                0.into(),
                5.into(),
                1.into(),
                1.into(),
                1.into(),
                0.into(),
                7.into(),
                1.into(),
                1.into(),
                1.into(),
                3.into(),
            ],
            9,
        ),
        (
            508,
            1,
            vec![
                508.into(),
                2.into(),
                0.into(),
                5.into(),
                1.into(),
                1.into(),
                1.into(),
                0.into(),
                7.into(),
                0.into(),
                5.into(),
                1.into(),
                1.into(),
                0.into(),
                1.into(),
                1.into(),
                1.into(),
                3.into(),
            ],
            14,
        ),
        (
            510,
            1,
            vec![
                510.into(),
                5.into(),
                1.into(),
                1.into(),
                1.into(),
                1.into(),
                1.into(),
                1.into(),
                3.into(),
            ],
            5,
        ),
        (
            514,
            1,
            vec![
                514.into(),
                1.into(),
                5.into(),
                1.into(),
                1.into(),
                1.into(),
                1.into(),
                3.into(),
            ],
            4,
        ),
        (
            514,
            2,
            vec![
                514.into(),
                1.into(),
                5.into(),
                1.into(),
                1.into(),
                1.into(),
                1.into(),
                3.into(),
            ],
            4,
        ),
    ] {
        let source = directory_target_with_form(9, entity_type, form);
        let directory = by_sequence([&association, &property, &source]);
        let record = token_parameter_record(9, values);
        assert_sole_groups(&record, &directory, expected_start, &[1], &[3]);
    }
}

#[test]
fn type_brep_table_boundaries_precede_valid_generic_alternatives() {
    let association = directory_target(1, 212);
    let property = directory_target(3, 406);
    for (entity_type, form, values, expected_start) in [
        (
            502_i64,
            1_i64,
            vec![
                502.into(),
                1.into(),
                0.into(),
                0.into(),
                2.into(),
                1.into(),
                1.into(),
                1.into(),
                3.into(),
            ],
            5_usize,
        ),
        (
            504,
            1,
            vec![
                504.into(),
                1.into(),
                1.into(),
                5.into(),
                1.into(),
                7.into(),
                2.into(),
                1.into(),
                1.into(),
                1.into(),
                3.into(),
            ],
            7,
        ),
        (
            508,
            1,
            vec![
                508.into(),
                1.into(),
                0.into(),
                5.into(),
                1.into(),
                1.into(),
                1.into(),
                0.into(),
                2.into(),
                1.into(),
                1.into(),
                1.into(),
                3.into(),
            ],
            9,
        ),
        (
            510,
            1,
            vec![
                510.into(),
                5.into(),
                1.into(),
                2.into(),
                2.into(),
                1.into(),
                1.into(),
                1.into(),
                3.into(),
            ],
            5,
        ),
        (
            514,
            1,
            vec![
                514.into(),
                1.into(),
                5.into(),
                2.into(),
                1.into(),
                1.into(),
                1.into(),
                3.into(),
            ],
            4,
        ),
    ] {
        let source = directory_target_with_form(9, entity_type, form);
        let directory = by_sequence([&association, &property, &source]);
        let record = token_parameter_record(9, values);
        let starts = valid_generic_starts(&record, &directory);
        assert!(
            starts.contains(&(expected_start - 1)),
            "Type {entity_type} Form {form}: generic starts {starts:?}"
        );

        assert_sole_boundary(&record, &directory, expected_start);
    }
}

#[test]
fn type_brep_malformed_count_or_nested_span_does_not_enable_generic_recovery() {
    let association = directory_target(1, 212);
    let property = directory_target(3, 406);
    let cases = [
        (
            502_i64,
            1_i64,
            vec![
                502.into(),
                0.into(),
                1.into(),
                1.into(),
                1.into(),
                1.into(),
                1.into(),
                1.into(),
                3.into(),
            ],
        ),
        (
            504,
            1,
            vec![
                504.into(),
                (-1_i64).into(),
                1.into(),
                1.into(),
                1.into(),
                1.into(),
                1.into(),
                1.into(),
                1.into(),
                1.into(),
                3.into(),
            ],
        ),
        (
            508,
            1,
            vec![
                508.into(),
                1.into(),
                0.into(),
                5.into(),
                1.into(),
                1.into(),
                i64::MAX.into(),
                1.into(),
                1.into(),
                1.into(),
                3.into(),
            ],
        ),
        (
            510,
            1,
            vec![
                510.into(),
                5.into(),
                TokenValue::String(b"bad".to_vec().into()),
                1.into(),
                1.into(),
                1.into(),
                1.into(),
                3.into(),
            ],
        ),
        (
            514,
            2,
            vec![
                514.into(),
                0.into(),
                5.into(),
                1.into(),
                1.into(),
                1.into(),
                1.into(),
                3.into(),
            ],
        ),
    ];
    for (entity_type, form, values) in cases {
        let source = directory_target_with_form(9, entity_type, form);
        let directory = by_sequence([&association, &property, &source]);
        let record = token_parameter_record(9, values);
        assert_eq!(
            entity_primary_end(&record, &directory),
            Some(record.tokens.len()),
            "Type {entity_type} Form {form}"
        );
        assert_no_groups(&record, &directory);
    }
}
