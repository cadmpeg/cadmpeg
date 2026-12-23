use super::assert_boundary_without_recovery;
use super::assert_sole_groups;
use super::boundary_entries;
use super::by_sequence;
use super::directory_target_with_form;
use super::integer_parameter_record;
use super::token_parameter_record;
use super::valid_generic_starts;
use crate::parameter::TokenValue;
use crate::test_support::directory_target;

#[test]
fn type150_form0_boundary_follows_twelve_primary_fields_and_defaults() {
    let entries = boundary_entries(1, 3, directory_target(7, 150));
    let directory = by_sequence(&entries);
    let explicit =
        integer_parameter_record(7, &[150, 2, 3, 4, 1, 2, 3, 1, 0, 0, 0, 0, 1, 1, 1, 1, 3]);
    let omitted = token_parameter_record(
        7,
        vec![
            150.into(),
            2.into(),
            3.into(),
            4.into(),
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
            1.into(),
            1.into(),
            3.into(),
        ],
    );

    for record in [explicit, omitted] {
        assert_sole_groups(&record, &directory, 13, &[1], &[3]);
    }
}

#[test]
fn type150_table_boundary_precedes_valid_generic_alternative() {
    let entries = boundary_entries(1, 3, directory_target(7, 150));
    let directory = by_sequence(&entries);
    let record =
        integer_parameter_record(7, &[150, 2, 3, 4, 1, 2, 3, 1, 0, 0, 0, 0, 2, 1, 1, 1, 3]);
    assert_eq!(valid_generic_starts(&record, &directory), [12, 13]);

    assert_sole_groups(&record, &directory, 13, &[1], &[3]);
}

#[test]
fn type150_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover() {
    let entries = boundary_entries(1, 3, directory_target(7, 150));
    let directory = by_sequence(&entries);
    let wrong = token_parameter_record(
        7,
        vec![
            150.into(),
            2.into(),
            3.into(),
            4.into(),
            TokenValue::String(b"bad".to_vec().into()),
            2.into(),
            3.into(),
            1.into(),
            0.into(),
            0.into(),
            0.into(),
            0.into(),
            1.into(),
            1.into(),
            1.into(),
            1.into(),
            3.into(),
        ],
    );
    assert_boundary_without_recovery(
        &wrong,
        &directory,
        13,
        &[
            &[150, 2, 3, 4, 1, 2, 3, 1, 0, 0, 0, 0],
            &[150, 2, 3, 4, 1, 2, 3, 1, 0, 0, 0, 0, 1, 1, 1, 1],
        ],
    );
}

#[test]
fn type152_form0_boundary_follows_thirteen_primary_fields_and_defaults() {
    let entries = boundary_entries(1, 3, directory_target(7, 152));
    let directory = by_sequence(&entries);
    let explicit =
        integer_parameter_record(7, &[152, 4, 3, 2, 1, 0, 0, 0, 1, 0, 0, 0, 0, 1, 1, 1, 1, 3]);
    let omitted = token_parameter_record(
        7,
        vec![
            152.into(),
            4.into(),
            3.into(),
            2.into(),
            1.into(),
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
            1.into(),
            1.into(),
            3.into(),
        ],
    );

    for record in [explicit, omitted] {
        assert_sole_groups(&record, &directory, 14, &[1], &[3]);
    }
}

#[test]
fn type152_table_boundary_precedes_valid_generic_alternative() {
    let entries = boundary_entries(1, 3, directory_target(7, 152));
    let directory = by_sequence(&entries);
    let record =
        integer_parameter_record(7, &[152, 4, 3, 2, 1, 0, 0, 0, 1, 0, 0, 0, 0, 2, 1, 1, 1, 3]);
    assert_eq!(valid_generic_starts(&record, &directory), [13, 14]);

    assert_sole_groups(&record, &directory, 14, &[1], &[3]);
}

#[test]
fn type152_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover() {
    let entries = boundary_entries(1, 3, directory_target(7, 152));
    let directory = by_sequence(&entries);
    let wrong = token_parameter_record(
        7,
        vec![
            152.into(),
            4.into(),
            3.into(),
            2.into(),
            TokenValue::String(b"bad".to_vec().into()),
            0.into(),
            0.into(),
            0.into(),
            1.into(),
            0.into(),
            0.into(),
            0.into(),
            0.into(),
            1.into(),
            1.into(),
            1.into(),
            1.into(),
            3.into(),
        ],
    );
    assert_boundary_without_recovery(
        &wrong,
        &directory,
        14,
        &[
            &[152, 4, 3, 2, 1, 0, 0, 0, 1, 0, 0, 0, 0],
            &[152, 4, 3, 2, 1, 0, 0, 0, 1, 0, 0, 0, 0, 1, 1, 1, 1],
        ],
    );
}

#[test]
fn type154_form0_boundary_follows_eight_primary_fields_and_defaults() {
    let entries = boundary_entries(1, 3, directory_target(7, 154));
    let directory = by_sequence(&entries);
    let explicit = integer_parameter_record(7, &[154, 5, 2, 1, 2, 3, 0, 0, 1, 1, 1, 1, 3]);
    let omitted = token_parameter_record(
        7,
        vec![
            154.into(),
            5.into(),
            2.into(),
            TokenValue::Omitted,
            TokenValue::Omitted,
            TokenValue::Omitted,
            TokenValue::Omitted,
            TokenValue::Omitted,
            TokenValue::Omitted,
            1.into(),
            1.into(),
            1.into(),
            3.into(),
        ],
    );

    for record in [explicit, omitted] {
        assert_sole_groups(&record, &directory, 9, &[1], &[3]);
    }
}

#[test]
fn type154_table_boundary_precedes_valid_generic_alternative() {
    let entries = boundary_entries(1, 3, directory_target(7, 154));
    let directory = by_sequence(&entries);
    let record = integer_parameter_record(7, &[154, 5, 2, 1, 2, 3, 0, 0, 2, 1, 1, 1, 3]);
    assert_eq!(valid_generic_starts(&record, &directory), [8, 9]);

    assert_sole_groups(&record, &directory, 9, &[1], &[3]);
}

#[test]
fn type154_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover() {
    let entries = boundary_entries(1, 3, directory_target(7, 154));
    let directory = by_sequence(&entries);
    let wrong = token_parameter_record(
        7,
        vec![
            154.into(),
            5.into(),
            TokenValue::String(b"bad".to_vec().into()),
            1.into(),
            2.into(),
            3.into(),
            0.into(),
            0.into(),
            1.into(),
            1.into(),
            1.into(),
            1.into(),
            3.into(),
        ],
    );
    assert_boundary_without_recovery(
        &wrong,
        &directory,
        9,
        &[
            &[154, 5, 2, 1, 2, 3, 0, 0],
            &[154, 5, 2, 1, 2, 3, 0, 0, 1, 1, 1, 1],
        ],
    );
}

#[test]
fn type156_form0_boundary_follows_nine_primary_fields_and_defaults() {
    let entries = boundary_entries(1, 3, directory_target(7, 156));
    let directory = by_sequence(&entries);
    let explicit = integer_parameter_record(7, &[156, 5, 3, 1, 1, 2, 3, 0, 0, 1, 1, 1, 1, 3]);
    let omitted = token_parameter_record(
        7,
        vec![
            156.into(),
            5.into(),
            3.into(),
            TokenValue::Omitted,
            TokenValue::Omitted,
            TokenValue::Omitted,
            TokenValue::Omitted,
            TokenValue::Omitted,
            TokenValue::Omitted,
            TokenValue::Omitted,
            1.into(),
            1.into(),
            1.into(),
            3.into(),
        ],
    );

    for record in [explicit, omitted] {
        assert_sole_groups(&record, &directory, 10, &[1], &[3]);
    }
}

#[test]
fn type156_table_boundary_precedes_valid_generic_alternative() {
    let entries = boundary_entries(1, 3, directory_target(7, 156));
    let directory = by_sequence(&entries);
    let record = integer_parameter_record(7, &[156, 5, 3, 1, 1, 2, 3, 0, 0, 2, 1, 1, 1, 3]);
    assert_eq!(valid_generic_starts(&record, &directory), [9, 10]);

    assert_sole_groups(&record, &directory, 10, &[1], &[3]);
}

#[test]
fn type156_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover() {
    let entries = boundary_entries(1, 3, directory_target(7, 156));
    let directory = by_sequence(&entries);
    let wrong = token_parameter_record(
        7,
        vec![
            156.into(),
            5.into(),
            TokenValue::String(b"bad".to_vec().into()),
            1.into(),
            1.into(),
            2.into(),
            3.into(),
            0.into(),
            0.into(),
            1.into(),
            1.into(),
            1.into(),
            1.into(),
            3.into(),
        ],
    );
    assert_boundary_without_recovery(
        &wrong,
        &directory,
        10,
        &[
            &[156, 5, 3, 1, 1, 2, 3, 0, 0],
            &[156, 5, 3, 1, 1, 2, 3, 0, 0, 1, 1, 1, 1],
        ],
    );
}

#[test]
fn type158_form0_boundary_follows_four_primary_fields_and_defaults() {
    let entries = boundary_entries(1, 3, directory_target(7, 158));
    let directory = by_sequence(&entries);
    let explicit = integer_parameter_record(7, &[158, 2, 1, 2, 3, 1, 1, 1, 3]);
    let omitted = token_parameter_record(
        7,
        vec![
            158.into(),
            2.into(),
            TokenValue::Omitted,
            TokenValue::Omitted,
            TokenValue::Omitted,
            1.into(),
            1.into(),
            1.into(),
            3.into(),
        ],
    );

    for record in [explicit, omitted] {
        assert_sole_groups(&record, &directory, 5, &[1], &[3]);
    }
}

#[test]
fn type158_table_boundary_precedes_valid_generic_alternative() {
    let entries = boundary_entries(1, 3, directory_target(7, 158));
    let directory = by_sequence(&entries);
    let record = integer_parameter_record(7, &[158, 2, 1, 2, 2, 1, 1, 1, 3]);
    assert_eq!(valid_generic_starts(&record, &directory), [4, 5]);

    assert_sole_groups(&record, &directory, 5, &[1], &[3]);
}

#[test]
fn type158_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover() {
    let entries = boundary_entries(1, 3, directory_target(7, 158));
    let directory = by_sequence(&entries);
    let wrong = token_parameter_record(
        7,
        vec![
            158.into(),
            TokenValue::String(b"bad".to_vec().into()),
            1.into(),
            2.into(),
            3.into(),
            1.into(),
            1.into(),
            1.into(),
            3.into(),
        ],
    );
    assert_boundary_without_recovery(
        &wrong,
        &directory,
        5,
        &[&[158, 2, 1, 2], &[158, 2, 1, 2, 3, 1, 1, 1]],
    );
}

#[test]
fn type160_form0_boundary_follows_eight_primary_fields_and_defaults() {
    let entries = boundary_entries(1, 3, directory_target(7, 160));
    let directory = by_sequence(&entries);
    let explicit = integer_parameter_record(7, &[160, 4, 1, 1, 2, 3, 0, 0, 1, 1, 1, 1, 3]);
    let omitted = token_parameter_record(
        7,
        vec![
            160.into(),
            4.into(),
            1.into(),
            TokenValue::Omitted,
            TokenValue::Omitted,
            TokenValue::Omitted,
            TokenValue::Omitted,
            TokenValue::Omitted,
            TokenValue::Omitted,
            1.into(),
            1.into(),
            1.into(),
            3.into(),
        ],
    );

    for record in [explicit, omitted] {
        assert_sole_groups(&record, &directory, 9, &[1], &[3]);
    }
}

#[test]
fn type160_table_boundary_precedes_valid_generic_alternative() {
    let entries = boundary_entries(1, 3, directory_target(7, 160));
    let directory = by_sequence(&entries);
    let record = integer_parameter_record(7, &[160, 4, 1, 1, 2, 3, 0, 0, 2, 1, 1, 1, 3]);
    assert_eq!(valid_generic_starts(&record, &directory), [8, 9]);

    assert_sole_groups(&record, &directory, 9, &[1], &[3]);
}

#[test]
fn type160_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover() {
    let entries = boundary_entries(1, 3, directory_target(7, 160));
    let directory = by_sequence(&entries);
    let wrong = token_parameter_record(
        7,
        vec![
            160.into(),
            4.into(),
            TokenValue::String(b"bad".to_vec().into()),
            1.into(),
            1.into(),
            2.into(),
            3.into(),
            0.into(),
            1.into(),
            1.into(),
            1.into(),
            1.into(),
            3.into(),
        ],
    );
    assert_boundary_without_recovery(
        &wrong,
        &directory,
        9,
        &[
            &[160, 4, 1, 1, 2, 3, 0, 0],
            &[160, 4, 1, 1, 2, 3, 0, 0, 1, 1, 1, 1],
        ],
    );
}

#[test]
fn type168_form0_boundary_follows_twelve_primary_fields_and_defaults() {
    let entries = boundary_entries(1, 3, directory_target(7, 168));
    let directory = by_sequence(&entries);
    let explicit =
        integer_parameter_record(7, &[168, 4, 3, 2, 1, 2, 3, 1, 0, 0, 0, 0, 1, 1, 1, 1, 3]);
    let omitted = token_parameter_record(
        7,
        vec![
            168.into(),
            4.into(),
            3.into(),
            2.into(),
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
            1.into(),
            1.into(),
            3.into(),
        ],
    );

    for record in [explicit, omitted] {
        assert_sole_groups(&record, &directory, 13, &[1], &[3]);
    }
}

#[test]
fn type168_table_boundary_precedes_valid_generic_alternative() {
    let entries = boundary_entries(1, 3, directory_target(7, 168));
    let directory = by_sequence(&entries);
    let record =
        integer_parameter_record(7, &[168, 4, 3, 2, 1, 2, 3, 1, 0, 0, 0, 0, 2, 1, 1, 1, 3]);
    assert_eq!(valid_generic_starts(&record, &directory), [12, 13]);

    assert_sole_groups(&record, &directory, 13, &[1], &[3]);
}

#[test]
fn type168_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover() {
    let entries = boundary_entries(1, 3, directory_target(7, 168));
    let directory = by_sequence(&entries);
    let wrong = token_parameter_record(
        7,
        vec![
            168.into(),
            4.into(),
            TokenValue::String(b"bad".to_vec().into()),
            2.into(),
            1.into(),
            2.into(),
            3.into(),
            1.into(),
            0.into(),
            0.into(),
            0.into(),
            0.into(),
            1.into(),
            1.into(),
            1.into(),
            1.into(),
            3.into(),
        ],
    );
    assert_boundary_without_recovery(
        &wrong,
        &directory,
        13,
        &[
            &[168, 4, 3, 2, 1, 2, 3, 1, 0, 0, 0, 0],
            &[168, 4, 3, 2, 1, 2, 3, 1, 0, 0, 0, 0, 1, 1, 1],
        ],
    );
}

#[test]
fn type162_forms_follow_eight_primary_fields_and_defaults() {
    for form in [0, 1] {
        let entries = boundary_entries(3, 7, directory_target_with_form(9, 162, form));
        let directory = by_sequence(&entries);
        let explicit = integer_parameter_record(9, &[162, 5, 1, 1, 2, 3, 0, 0, 1, 1, 3, 1, 7]);
        let omitted = token_parameter_record(
            9,
            vec![
                162.into(),
                5.into(),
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
            assert_sole_groups(&record, &directory, 9, &[3], &[7]);
        }
    }
}

#[test]
fn type162_table_boundary_precedes_valid_generic_alternatives() {
    for form in [0, 1] {
        let first_association = directory_target(1, 212);
        let second_association = directory_target(3, 212);
        let property = directory_target(7, 406);
        let source = directory_target_with_form(9, 162, form);
        let directory = by_sequence([&first_association, &second_association, &property, &source]);
        let record = integer_parameter_record(9, &[162, 5, 1, 1, 2, 3, 0, 0, 2, 1, 3, 1, 7]);
        assert_eq!(valid_generic_starts(&record, &directory), [8, 9]);

        assert_sole_groups(&record, &directory, 9, &[3], &[7]);
    }
}

#[test]
fn type162_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover() {
    for form in [0, 1] {
        let entries = boundary_entries(3, 7, directory_target_with_form(9, 162, form));
        let directory = by_sequence(&entries);
        let wrong = token_parameter_record(
            9,
            vec![
                162.into(),
                5.into(),
                TokenValue::String(b"bad".to_vec().into()),
                1.into(),
                2.into(),
                3.into(),
                0.into(),
                0.into(),
                1.into(),
                1.into(),
                3.into(),
                1.into(),
                7.into(),
            ],
        );
        assert_boundary_without_recovery(
            &wrong,
            &directory,
            9,
            &[
                &[162, 5, 1, 1, 2, 3, 0, 0],
                &[162, 5, 1, 1, 2, 3, 0, 0, 1, 1, 3, 1],
            ],
        );
    }
}

#[test]
fn type164_form0_boundary_follows_five_primary_fields_and_defaults() {
    let entries = boundary_entries(3, 7, directory_target(9, 164));
    let directory = by_sequence(&entries);
    let explicit = integer_parameter_record(9, &[164, 5, 5, 0, 0, 1, 1, 3, 1, 7]);
    let omitted = token_parameter_record(
        9,
        vec![
            164.into(),
            5.into(),
            5.into(),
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
        assert_sole_groups(&record, &directory, 6, &[3], &[7]);
    }
}

#[test]
fn type164_table_boundary_precedes_valid_generic_alternative() {
    let first_association = directory_target(1, 212);
    let second_association = directory_target(3, 212);
    let property = directory_target(7, 406);
    let source = directory_target(9, 164);
    let directory = by_sequence([&first_association, &second_association, &property, &source]);
    let record = integer_parameter_record(9, &[164, 5, 5, 0, 0, 2, 1, 3, 1, 7]);
    assert_eq!(valid_generic_starts(&record, &directory), [5, 6]);

    assert_sole_groups(&record, &directory, 6, &[3], &[7]);
}

#[test]
fn type164_complete_wrong_fields_keep_boundary_and_truncated_spans_do_not_recover() {
    let entries = boundary_entries(3, 7, directory_target(9, 164));
    let directory = by_sequence(&entries);
    let wrong = token_parameter_record(
        9,
        vec![
            164.into(),
            5.into(),
            TokenValue::String(b"bad".to_vec().into()),
            0.into(),
            0.into(),
            1.into(),
            1.into(),
            3.into(),
            1.into(),
            7.into(),
        ],
    );
    assert_boundary_without_recovery(
        &wrong,
        &directory,
        6,
        &[&[164, 5, 5, 0, 0], &[164, 5, 5, 0, 0, 1, 1, 3, 1]],
    );
}
