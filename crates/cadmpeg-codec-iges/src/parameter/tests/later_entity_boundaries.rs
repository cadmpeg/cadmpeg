use super::assert_no_groups;
use super::assert_sole_groups;
use super::boundary_case;
use super::by_sequence;
use super::directory_target_with_form;
use super::integer_parameter_record;
use super::token_parameter_record;
use super::valid_generic_starts;
use crate::directory::DirectoryEntry;
use crate::parameter::analyze_trailing_pointer_groups_with_records_for_global_table;
use crate::parameter::entity_primary_end_with_records;
use crate::parameter::ParameterRecord;
use crate::parameter::TokenValue;
use crate::parameter::TrailingPointerAnalysis;
use crate::test_support::directory_target;
use std::collections::BTreeMap;

/// The Type 322 definition at sequence 9, whose one attribute ends in `value_count`.
fn attribute_definition_record(value_count: TokenValue) -> ParameterRecord {
    token_parameter_record(
        9,
        vec![
            322_i64.into(),
            TokenValue::String(b"ATTR".to_vec().into()),
            1_i64.into(),
            1_i64.into(),
            10_i64.into(),
            1_i64.into(),
            value_count,
        ],
    )
}

/// Analyzes the Type 422 instance `record` with its definition record under the
/// 5.x entity table, where the candidate count and the valid candidate count
/// must both be `count`.
#[track_caller]
fn analyzed_instance(
    definition: &ParameterRecord,
    record: &ParameterRecord,
    directory: &BTreeMap<u32, &DirectoryEntry>,
    count: usize,
) -> TrailingPointerAnalysis {
    let records = BTreeMap::from([(9, definition), (11, record)]);
    let analysis = analyze_trailing_pointer_groups_with_records_for_global_table(
        record,
        directory,
        &records,
        crate::global::GlobalTable::V5Later,
    );
    assert_eq!(
        analysis.candidate_count(
            record,
            entity_primary_end_with_records(record, directory, &records)
        ),
        count,
        "{}",
        boundary_case(record, directory)
    );
    assert_eq!(
        analysis.valid_candidate_count(),
        count,
        "{}",
        boundary_case(record, directory)
    );
    analysis
}

/// [`assert_sole_groups`] for a Type 422 instance and its definition record.
#[track_caller]
fn assert_sole_instance_groups(
    definition: &ParameterRecord,
    record: &ParameterRecord,
    directory: &BTreeMap<u32, &DirectoryEntry>,
    token_start: usize,
    associations: &[u32],
    properties: &[u32],
) {
    let Some(groups) = analyzed_instance(definition, record, directory, 1).groups() else {
        panic!("no groups: {}", boundary_case(record, directory));
    };
    assert_eq!(
        groups.token_start,
        token_start,
        "{}",
        boundary_case(record, directory)
    );
    assert_eq!(
        groups.associations().copied().collect::<Vec<_>>(),
        associations,
        "{}",
        boundary_case(record, directory)
    );
    assert_eq!(
        groups.properties().copied().collect::<Vec<_>>(),
        properties,
        "{}",
        boundary_case(record, directory)
    );
}

/// [`assert_no_groups`] for a Type 422 instance and its definition record.
#[track_caller]
fn assert_no_instance_groups(
    definition: &ParameterRecord,
    record: &ParameterRecord,
    directory: &BTreeMap<u32, &DirectoryEntry>,
) {
    assert!(
        analyzed_instance(definition, record, directory, 0)
            .groups()
            .is_none(),
        "{}",
        boundary_case(record, directory)
    );
}

#[test]
fn type308_malformed_counts_or_spans_do_not_enable_generic_recovery() {
    let association = directory_target(1, 212);
    let property = directory_target(5, 406);
    let source = directory_target(11, 308);
    let directory = by_sequence([&association, &property, &source]);
    let malformed = [
        vec![
            308.into(),
            0.into(),
            TokenValue::String(b"FIG".to_vec().into()),
            (-1_i64).into(),
            1.into(),
            1.into(),
            1.into(),
            5.into(),
        ],
        vec![
            308.into(),
            0.into(),
            TokenValue::String(b"FIG".to_vec().into()),
            i64::MAX.into(),
            1.into(),
            1.into(),
            1.into(),
            5.into(),
        ],
        vec![
            308.into(),
            0.into(),
            TokenValue::String(b"FIG".to_vec().into()),
            TokenValue::String(b"bad-count".to_vec().into()),
            1.into(),
            1.into(),
            1.into(),
            5.into(),
        ],
        vec![
            308.into(),
            0.into(),
            TokenValue::String(b"FIG".to_vec().into()),
        ],
        vec![
            308.into(),
            0.into(),
            TokenValue::String(b"FIG".to_vec().into()),
            2.into(),
            7.into(),
        ],
    ];
    for values in malformed {
        let record = token_parameter_record(11, values);
        assert_no_groups(&record, &directory);
    }
}

#[test]
fn type302_entity_table_boundary_follows_variable_class_grammar() {
    let association = directory_target(1, 212);
    let property = directory_target(5, 406);

    for item_counts in [vec![1_usize], vec![2], vec![1, 2]] {
        let expected_start = 2 + item_counts
            .iter()
            .map(|item_count| 3 + item_count)
            .sum::<usize>();
        let source = directory_target_with_form(11, 302, 5001);
        let directory = by_sequence([&association, &property, &source]);
        let class_count = i64::try_from(item_counts.len()).expect("test class count fits");
        let mut values: Vec<TokenValue> = vec![302_i64.into(), class_count.into()];
        for item_count in item_counts {
            values.extend([
                1_i64.into(),
                1_i64.into(),
                i64::try_from(item_count)
                    .expect("test item count fits")
                    .into(),
            ]);
            values.extend((0..item_count).map(|_| 1_i64.into()));
        }
        values.extend([1_i64.into(), 1_i64.into(), 1_i64.into(), 5_i64.into()]);

        let record = token_parameter_record(11, values);
        assert_sole_groups(&record, &directory, expected_start, &[1], &[5]);
    }
}

#[test]
fn type302_table_boundary_precedes_valid_generic_alternative() {
    let association_1 = directory_target(1, 212);
    let association_3 = directory_target(3, 212);
    let property = directory_target(5, 406);
    let source = directory_target_with_form(11, 302, 5001);
    let directory = by_sequence([&association_1, &association_3, &property, &source]);
    let record = integer_parameter_record(11, &[302, 1, 1, 1, 2, 1, 2, 1, 3, 1, 5]);
    assert_eq!(valid_generic_starts(&record, &directory), [6, 7]);

    assert_sole_groups(&record, &directory, 7, &[3], &[5]);
}

#[test]
fn type302_malformed_class_counts_or_spans_do_not_enable_generic_recovery() {
    let association = directory_target(1, 212);
    let property = directory_target(5, 406);
    let source = directory_target_with_form(11, 302, 5001);
    let directory = by_sequence([&association, &property, &source]);
    let malformed: Vec<Vec<TokenValue>> = vec![
        vec![
            302_i64.into(),
            0_i64.into(),
            1_i64.into(),
            1_i64.into(),
            1_i64.into(),
            1_i64.into(),
            1_i64.into(),
            5_i64.into(),
        ],
        vec![
            302_i64.into(),
            (-1_i64).into(),
            1_i64.into(),
            1_i64.into(),
            1_i64.into(),
            1_i64.into(),
            1_i64.into(),
            5_i64.into(),
        ],
        vec![
            302_i64.into(),
            i64::MAX.into(),
            1_i64.into(),
            1_i64.into(),
            1_i64.into(),
            1_i64.into(),
            1_i64.into(),
            5_i64.into(),
        ],
        vec![
            302_i64.into(),
            TokenValue::String(b"bad-class-count".to_vec().into()),
            1_i64.into(),
            1_i64.into(),
            1_i64.into(),
            1_i64.into(),
            1_i64.into(),
            5_i64.into(),
        ],
        vec![
            302_i64.into(),
            1_i64.into(),
            1_i64.into(),
            1_i64.into(),
            0_i64.into(),
            1_i64.into(),
            1_i64.into(),
            1_i64.into(),
            5_i64.into(),
        ],
        vec![
            302_i64.into(),
            1_i64.into(),
            1_i64.into(),
            1_i64.into(),
            TokenValue::String(b"bad-item-count".to_vec().into()),
            1_i64.into(),
            1_i64.into(),
            1_i64.into(),
            5_i64.into(),
        ],
        vec![
            302_i64.into(),
            1_i64.into(),
            1_i64.into(),
            1_i64.into(),
            2_i64.into(),
            1_i64.into(),
        ],
    ];
    for values in malformed {
        let record = token_parameter_record(11, values);
        assert_no_groups(&record, &directory);
    }
}

#[test]
fn type316_entity_table_boundary_follows_unit_entry_count() {
    let association = directory_target(1, 212);
    let property = directory_target(5, 406);

    for (count, expected_start) in [(1_usize, 5_usize), (2, 8)] {
        let source = directory_target(9, 316);
        let directory = by_sequence([&association, &property, &source]);
        let mut values: Vec<TokenValue> = vec![
            316_i64.into(),
            (i64::try_from(count).expect("test count fits i64")).into(),
        ];
        for _ in 0..count {
            values.extend([
                TokenValue::String(b"LENGTH".to_vec().into()),
                TokenValue::String(b"M".to_vec().into()),
                1.0_f64.into(),
            ]);
        }
        values.extend([1_i64.into(), 1_i64.into(), 1_i64.into(), 5_i64.into()]);

        let record = token_parameter_record(9, values);
        assert_sole_groups(&record, &directory, expected_start, &[1], &[5]);
    }
}

#[test]
fn type316_table_boundary_precedes_valid_generic_alternative() {
    let association_1 = directory_target(1, 212);
    let association_3 = directory_target(3, 212);
    let property = directory_target(5, 406);
    let source = directory_target(9, 316);
    let directory = by_sequence([&association_1, &association_3, &property, &source]);
    let record = token_parameter_record(
        9,
        vec![
            316_i64.into(),
            1_i64.into(),
            TokenValue::String(b"LENGTH".to_vec().into()),
            TokenValue::String(b"M".to_vec().into()),
            2_i64.into(),
            1_i64.into(),
            3_i64.into(),
            1_i64.into(),
            5_i64.into(),
        ],
    );
    assert_eq!(valid_generic_starts(&record, &directory), [4, 5]);

    assert_sole_groups(&record, &directory, 5, &[3], &[5]);
}

#[test]
fn type316_malformed_count_or_span_does_not_enable_generic_recovery() {
    let association = directory_target(1, 212);
    let property = directory_target(5, 406);
    let source = directory_target(9, 316);
    let directory = by_sequence([&association, &property, &source]);
    let malformed: Vec<Vec<TokenValue>> = vec![
        vec![
            316_i64.into(),
            0_i64.into(),
            1_i64.into(),
            1_i64.into(),
            1_i64.into(),
            5_i64.into(),
        ],
        vec![
            316_i64.into(),
            (-1_i64).into(),
            1_i64.into(),
            1_i64.into(),
            1_i64.into(),
            5_i64.into(),
        ],
        vec![
            316_i64.into(),
            i64::MAX.into(),
            1_i64.into(),
            1_i64.into(),
            1_i64.into(),
            5_i64.into(),
        ],
        vec![
            316_i64.into(),
            TokenValue::String(b"bad-count".to_vec().into()),
            1_i64.into(),
            1_i64.into(),
            1_i64.into(),
            5_i64.into(),
        ],
        vec![
            316_i64.into(),
            1_i64.into(),
            TokenValue::String(b"LENGTH".to_vec().into()),
            TokenValue::String(b"M".to_vec().into()),
        ],
    ];
    for values in malformed {
        let record = token_parameter_record(9, values);
        assert_no_groups(&record, &directory);
    }
}

#[test]
fn type322_entity_table_boundary_follows_form_specific_attribute_values() {
    let association = directory_target(1, 212);
    let property = directory_target(5, 406);

    for (form, value_counts, value_stride) in [
        (0_i64, vec![0_usize, 2], 0_usize),
        (1, vec![0, 2], 1),
        (2, vec![1, 0], 2),
    ] {
        let expected_start = 4 + value_counts
            .iter()
            .map(|count| 3 + count * value_stride)
            .sum::<usize>();
        let source = directory_target_with_form(11, 322, form);
        let directory = by_sequence([&association, &property, &source]);
        let attribute_count = i64::try_from(value_counts.len()).expect("test count fits");
        let mut values: Vec<TokenValue> = vec![
            322_i64.into(),
            TokenValue::String(b"ATTR".to_vec().into()),
            1_i64.into(),
            attribute_count.into(),
        ];
        for (attribute_index, value_count) in value_counts.into_iter().enumerate() {
            values.extend([
                i64::try_from(attribute_index + 1)
                    .expect("test attribute type fits")
                    .into(),
                1_i64.into(),
                i64::try_from(value_count)
                    .expect("test value count fits")
                    .into(),
            ]);
            for value_index in 0..value_count * value_stride {
                values.push(
                    i64::try_from(value_index + 1)
                        .expect("test value fits")
                        .into(),
                );
            }
        }
        values.extend([1_i64.into(), 1_i64.into(), 1_i64.into(), 5_i64.into()]);

        let record = token_parameter_record(11, values);
        assert_sole_groups(&record, &directory, expected_start, &[1], &[5]);
    }
}

#[test]
fn type322_table_boundary_precedes_valid_generic_alternative() {
    let association_1 = directory_target(1, 212);
    let association_3 = directory_target(3, 212);
    let property = directory_target(5, 406);
    let source = directory_target_with_form(11, 322, 1);
    let directory = by_sequence([&association_1, &association_3, &property, &source]);
    let record = token_parameter_record(
        11,
        vec![
            322_i64.into(),
            TokenValue::String(b"ATTR".to_vec().into()),
            1_i64.into(),
            1_i64.into(),
            10_i64.into(),
            1_i64.into(),
            2_i64.into(),
            1_i64.into(),
            2_i64.into(),
            1_i64.into(),
            3_i64.into(),
            1_i64.into(),
            5_i64.into(),
        ],
    );
    assert_eq!(valid_generic_starts(&record, &directory), [8, 9]);

    assert_sole_groups(&record, &directory, 9, &[3], &[5]);
}

#[test]
fn type322_malformed_counts_or_spans_do_not_enable_generic_recovery() {
    let association = directory_target(1, 212);
    let property = directory_target(5, 406);
    let source = directory_target_with_form(11, 322, 1);
    let directory = by_sequence([&association, &property, &source]);
    let malformed: Vec<Vec<TokenValue>> = vec![
        vec![
            322_i64.into(),
            TokenValue::String(b"ATTR".to_vec().into()),
            1_i64.into(),
            0_i64.into(),
            1_i64.into(),
            1_i64.into(),
            1_i64.into(),
            1_i64.into(),
            5_i64.into(),
        ],
        vec![
            322_i64.into(),
            TokenValue::String(b"ATTR".to_vec().into()),
            1_i64.into(),
            (-1_i64).into(),
            1_i64.into(),
            1_i64.into(),
            1_i64.into(),
            1_i64.into(),
            5_i64.into(),
        ],
        vec![
            322_i64.into(),
            TokenValue::String(b"ATTR".to_vec().into()),
            1_i64.into(),
            TokenValue::String(b"bad-count".to_vec().into()),
            1_i64.into(),
            1_i64.into(),
            1_i64.into(),
            1_i64.into(),
            5_i64.into(),
        ],
        vec![
            322_i64.into(),
            TokenValue::String(b"ATTR".to_vec().into()),
            1_i64.into(),
            i64::MAX.into(),
            1_i64.into(),
            1_i64.into(),
            1_i64.into(),
            5_i64.into(),
        ],
        vec![
            322_i64.into(),
            TokenValue::String(b"ATTR".to_vec().into()),
            1_i64.into(),
            1_i64.into(),
            1_i64.into(),
            1_i64.into(),
            (-1_i64).into(),
            1_i64.into(),
            5_i64.into(),
        ],
        vec![
            322_i64.into(),
            TokenValue::String(b"ATTR".to_vec().into()),
            1_i64.into(),
            1_i64.into(),
            1_i64.into(),
            1_i64.into(),
            TokenValue::String(b"bad-value-count".to_vec().into()),
            1_i64.into(),
            5_i64.into(),
        ],
        vec![
            322_i64.into(),
            TokenValue::String(b"ATTR".to_vec().into()),
            1_i64.into(),
            1_i64.into(),
            1_i64.into(),
            1_i64.into(),
        ],
        vec![
            322_i64.into(),
            TokenValue::String(b"ATTR".to_vec().into()),
            1_i64.into(),
            1_i64.into(),
            1_i64.into(),
            1_i64.into(),
            2_i64.into(),
            7_i64.into(),
        ],
    ];
    for values in malformed {
        let record = token_parameter_record(11, values);
        assert_no_groups(&record, &directory);
    }
}

#[test]
fn type422_entity_table_boundary_follows_referenced_definition_shape() {
    let association = directory_target(1, 212);
    let property = directory_target(5, 406);
    let definition = directory_target(9, 322);
    let definition_record = attribute_definition_record(2_i64.into());
    for (form, values, expected_start) in [
        (
            0_i64,
            vec![
                422_i64.into(),
                7_i64.into(),
                8_i64.into(),
                1_i64.into(),
                1_i64.into(),
                1_i64.into(),
                5_i64.into(),
            ],
            3_usize,
        ),
        (
            1_i64,
            vec![
                422_i64.into(),
                2_i64.into(),
                7_i64.into(),
                8_i64.into(),
                9_i64.into(),
                10_i64.into(),
                1_i64.into(),
                1_i64.into(),
                1_i64.into(),
                5_i64.into(),
            ],
            6,
        ),
    ] {
        let mut instance = directory_target(11, 422);
        instance.form = form;
        instance.structure = -9;
        let directory = by_sequence([&association, &property, &definition, &instance]);
        let instance_record = token_parameter_record(11, values);
        assert_sole_instance_groups(
            &definition_record,
            &instance_record,
            &directory,
            expected_start,
            &[1],
            &[5],
        );
    }
}

#[test]
fn type422_table_boundary_precedes_valid_generic_alternative() {
    let association_1 = directory_target(1, 212);
    let association_3 = directory_target(3, 212);
    let property = directory_target(5, 406);
    let definition = directory_target(9, 322);
    let mut instance = directory_target(11, 422);
    instance.form = 1;
    instance.structure = -9;
    let directory = by_sequence([
        &association_1,
        &association_3,
        &property,
        &definition,
        &instance,
    ]);
    let definition_record = attribute_definition_record(2_i64.into());
    let record = integer_parameter_record(11, &[422, 1, 7, 2, 1, 3, 1, 5]);
    assert_eq!(valid_generic_starts(&record, &directory), [3, 4]);

    assert_sole_instance_groups(&definition_record, &record, &directory, 4, &[3], &[5]);
}

#[test]
fn type422_malformed_definition_or_value_span_does_not_enable_generic_recovery() {
    let association = directory_target(1, 212);
    let property = directory_target(5, 406);
    let definition = directory_target(9, 322);
    let mut instance = directory_target(11, 422);
    instance.form = 1;
    instance.structure = -9;
    let directory = by_sequence([&association, &property, &definition, &instance]);
    let definitions = [
        attribute_definition_record(2_i64.into()),
        attribute_definition_record(TokenValue::String(b"bad-count".to_vec().into())),
    ];
    let instances = [
        integer_parameter_record(11, &[422, -1, 7, 2, 1, 1, 1, 5]),
        token_parameter_record(
            11,
            vec![
                422_i64.into(),
                TokenValue::String(b"bad-row-count".to_vec().into()),
                7_i64.into(),
                2_i64.into(),
                1_i64.into(),
                1_i64.into(),
                1_i64.into(),
                5_i64.into(),
            ],
        ),
        integer_parameter_record(11, &[422, 1, 7, 1]),
    ];
    for (definition_record, instance_record) in [
        (&definitions[0], &instances[0]),
        (&definitions[0], &instances[1]),
        (&definitions[0], &instances[2]),
        (&definitions[1], &instances[2]),
    ] {
        assert_no_instance_groups(definition_record, instance_record, &directory);
    }

    let mut unresolved_instance = instance;
    unresolved_instance.structure = 0;
    let unresolved_record = integer_parameter_record(11, &[422, 1, 7, 2, 1, 1, 1, 5]);
    let unresolved_directory =
        by_sequence([&association, &property, &definition, &unresolved_instance]);
    assert_no_instance_groups(&definitions[0], &unresolved_record, &unresolved_directory);
}
