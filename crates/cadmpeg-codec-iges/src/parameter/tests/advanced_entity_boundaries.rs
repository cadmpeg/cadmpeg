use super::by_sequence;
use super::directory_target_with_form;
use super::token_parameter_record;
use crate::global::GlobalTable;
use crate::parameter::analyze_trailing_pointer_groups_for_global_table;
use crate::parameter::entity_primary_end_for_global_table;
use crate::parameter::TokenValue;
use crate::test_support::directory_target;

#[test]
fn type402_view_visibility_entity_count_requirement_follows_dialect() {
    let association = directory_target(1, 212);
    let view = directory_target(3, 410);
    let source = directory_target_with_form(9, 402, 3);
    let directory = by_sequence([&association, &view, &source]);
    let omitted_count = token_parameter_record(
        9,
        vec![
            402.into(),
            1.into(),
            TokenValue::Omitted,
            3.into(),
            1.into(),
            1.into(),
            0.into(),
        ],
    );

    assert_eq!(
        entity_primary_end_for_global_table(&omitted_count, &directory, GlobalTable::V4_0),
        Some(omitted_count.tokens.len())
    );
    let v4_analysis = analyze_trailing_pointer_groups_for_global_table(
        &omitted_count,
        &directory,
        GlobalTable::V4_0,
    );
    assert!(v4_analysis.pointer_groups().is_none());

    for global_table in [GlobalTable::V5_0, GlobalTable::V5Later] {
        assert_eq!(
            entity_primary_end_for_global_table(&omitted_count, &directory, global_table),
            Some(4),
            "global_table={global_table:?}"
        );
        let analysis = analyze_trailing_pointer_groups_for_global_table(
            &omitted_count,
            &directory,
            global_table,
        );
        let groups = analysis
            .pointer_groups()
            .expect("optional Type 402 visible-entity list");
        assert_eq!(groups.token_start, 4, "global_table={global_table:?}");
        assert_eq!(
            groups.associations().copied().collect::<Vec<_>>(),
            vec![1],
            "global_table={global_table:?}"
        );
    }

    let explicit_zero = token_parameter_record(
        9,
        vec![
            402.into(),
            1.into(),
            0.into(),
            3.into(),
            1.into(),
            1.into(),
            0.into(),
        ],
    );
    assert_eq!(
        entity_primary_end_for_global_table(&explicit_zero, &directory, GlobalTable::V4_0),
        Some(4)
    );
    let analysis = analyze_trailing_pointer_groups_for_global_table(
        &explicit_zero,
        &directory,
        GlobalTable::V4_0,
    );
    let groups = analysis
        .pointer_groups()
        .expect("explicit V4 Type 402 entity count");
    assert_eq!(groups.token_start, 4);
    assert_eq!(groups.associations().copied().collect::<Vec<_>>(), vec![1]);
}
