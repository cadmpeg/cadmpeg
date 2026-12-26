// SPDX-License-Identifier: Apache-2.0
//! Operand-list `Combine` frames with the length of another prologue.

use super::super::combine::{exact_combine_operation, ListForm};
use super::super::parameter_scope::parameter_scope_payload_length;
use crate::design::decode::meta::StreamTypes;
use crate::design::test_support::{indexed_record_offsets_for_test, parse_scope_record};
use crate::test_support::combine_lists::{COMPACT_LENGTH, EXTENDED_LENGTH, SCOPE, TARGET};
use cadmpeg_f3d_native::records::feature::combine::{BooleanKind, DesignCombineForm};
use std::collections::HashMap;

#[test]
fn an_operand_list_prologue_reads_in_a_frame_of_any_length() {
    for (fixture, payload, operation) in [
        (&EXTENDED_LENGTH, 349, BooleanKind::Join),
        (&COMPACT_LENGTH, 314, BooleanKind::Cut),
    ] {
        let bytes = fixture.bytes();
        let records = indexed_record_offsets_for_test(&bytes);
        let class_tag = std::str::from_utf8(&fixture.class_tag).unwrap();
        let scope = parse_scope_record(&bytes, SCOPE, class_tag, 0).expect("Combine scope");
        assert_eq!(parameter_scope_payload_length(&scope), Some(payload));
        let combine = exact_combine_operation(
            &bytes,
            &records,
            &scope,
            (
                &StreamTypes::default(),
                ListForm::of(&scope, &HashMap::new()),
            ),
            &mut Vec::new(),
        )
        .unwrap()
        .expect("Combine operation");
        assert_eq!(combine.form, DesignCombineForm::OperandLists);
        assert_eq!(combine.operation, operation);
        assert!(!combine.keep_tools);
        assert_eq!(combine.target_record_index, TARGET);
        assert_eq!(
            combine
                .tools
                .iter()
                .map(|tool| tool.record_index)
                .collect::<Vec<_>>(),
            fixture.tools
        );
    }
}
