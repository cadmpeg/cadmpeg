// SPDX-License-Identifier: Apache-2.0
//! Operand-list `Combine` frames with the length of another prologue.

use super::super::combine::{exact_combine_operation, ListForm};
use super::super::parameter_scope::parameter_scope_payload_length;
use crate::design::decode::meta::StreamTypes;
use crate::design::test_support::{indexed_record_offsets_for_test, parse_scope_record};
use crate::loss::F3dLossCode;
use crate::test_support::combine_lists::{
    CombineLists, COMPACT_FIELDS, COMPACT_LENGTH, EXTENDED_FIELDS, EXTENDED_LENGTH, SCOPE, TARGET,
};
use cadmpeg_f3d_native::records::feature::combine::{
    BooleanKind, DesignCombineForm, DesignCombineOperation,
};
use cadmpeg_ir::report::loss::LossNote;
use std::collections::HashMap;

fn read(
    bytes: &[u8],
    fixture: &CombineLists,
    payload: u64,
) -> (DesignCombineOperation, Vec<LossNote>) {
    let records = indexed_record_offsets_for_test(bytes);
    let class_tag = std::str::from_utf8(&fixture.class_tag).unwrap();
    let scope = parse_scope_record(bytes, SCOPE, class_tag, 0).expect("Combine scope");
    assert_eq!(parameter_scope_payload_length(&scope), Some(payload));
    let mut losses = Vec::new();
    let combine = exact_combine_operation(
        bytes,
        &records,
        &scope,
        (
            &StreamTypes::default(),
            ListForm::of(&scope, &HashMap::new()),
        ),
        &mut losses,
    )
    .unwrap()
    .expect("Combine operation");
    assert_eq!(combine.target_record_index, TARGET);
    assert_eq!(
        combine
            .tools
            .iter()
            .map(|tool| tool.record_index)
            .collect::<Vec<_>>(),
        fixture.tools
    );
    (combine, losses)
}

#[test]
fn an_operand_list_prologue_reads_in_a_frame_of_any_length() {
    for (fixture, payload, operation, keep_tools) in [
        (&EXTENDED_LENGTH, 349, BooleanKind::Join, false),
        (&COMPACT_LENGTH, 314, BooleanKind::Cut, false),
        (&EXTENDED_FIELDS, 349, BooleanKind::Join, true),
        (&COMPACT_FIELDS, 314, BooleanKind::Cut, true),
    ] {
        let (combine, _) = read(&fixture.bytes(), fixture, payload);
        assert_eq!(combine.form, DesignCombineForm::OperandLists);
        assert_eq!(combine.operation, operation);
        assert_eq!(combine.keep_tools, keep_tools);
    }
}

/// The losses of a frame that reads as a cut in the compact prologue.
#[track_caller]
fn compact_losses(bytes: &[u8], fixture: &CombineLists, keep_tools: bool) -> Vec<LossNote> {
    let (combine, losses) = read(bytes, fixture, 314);
    assert_eq!(combine.form, DesignCombineForm::Compact);
    assert_eq!(combine.operation, BooleanKind::Cut);
    assert_eq!(combine.keep_tools, keep_tools);
    losses
}

#[track_caller]
fn assert_compact_is_assumed(bytes: &[u8], fixture: &CombineLists) {
    let losses = compact_losses(bytes, fixture, false);
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}")
    };
    assert_eq!(loss.code, F3dLossCode::FeatureCombinePrologueAssumed.kind());
    assert!(loss.message.contains("compact prologue"), "{loss:?}");
}

#[test]
fn a_compact_frame_with_kept_tools_keeps_its_reading() {
    const KEEP_TOOLS: usize = 25;
    let fixture = CombineLists {
        operation: 2,
        ..COMPACT_FIELDS
    };
    let mut bytes = fixture.bytes();
    bytes[KEEP_TOOLS] = 1;
    compact_losses(&bytes, &fixture, true);
}

#[test]
fn a_compact_frame_whose_lists_do_not_complete_keeps_its_reading_as_an_assumption() {
    const FIRST_TOOL: usize = 59;
    let fixture = CombineLists {
        operation: 2,
        ..COMPACT_FIELDS
    };
    let mut other_record = fixture.bytes();
    assert_eq!(other_record[FIRST_TOOL..FIRST_TOOL + 4], [164, 1, 0, 0]);
    other_record[FIRST_TOOL..FIRST_TOOL + 4].copy_from_slice(&460_u32.to_le_bytes());
    assert_compact_is_assumed(&other_record, &fixture);

    let before_table = CombineLists {
        gap: 9,
        tail: 78,
        ..fixture
    };
    assert_compact_is_assumed(&before_table.bytes(), &before_table);
}
