// SPDX-License-Identifier: Apache-2.0
use crate::decode::{
    nested_visibility_loss, occurrence_without_block_loss, suppression_assumed_loss,
};
use crate::loss::InventorLossCode;

#[test]
fn hidden_occurrences_below_the_root_report_the_nested_visibility_loss() {
    let note = nested_visibility_loss(2).expect("two nested hides are reported");
    assert_eq!(
        note.code,
        InventorLossCode::AssemblyVisibilityNestedNative.kind()
    );
    assert_eq!(note.code.local_code(), "assembly.visibility-nested-native");
    assert!(note.message.contains('2'));
}

#[test]
fn no_nested_hide_reports_no_loss() {
    assert!(nested_visibility_loss(0).is_none());
}

#[test]
fn flagged_suppression_reports_the_assumed_loss() {
    let note = suppression_assumed_loss(3).expect("three flagged occurrences are reported");
    assert_eq!(
        note.code,
        InventorLossCode::AssemblySuppressionAssumed.kind()
    );
    assert_eq!(note.code.local_code(), "assembly.suppression-assumed");
    assert!(note.message.contains('3'));
}

#[test]
fn no_flagged_suppression_reports_no_loss() {
    assert!(suppression_assumed_loss(0).is_none());
}

#[test]
fn occurrence_identities_without_a_block_report_the_native_loss() {
    let note = occurrence_without_block_loss(4).expect("four unblocked occurrences are reported");
    assert_eq!(
        note.code,
        InventorLossCode::AssemblyOccurrenceWithoutBlock.kind()
    );
    assert_eq!(note.code.local_code(), "assembly.occurrence-without-block");
    assert!(note.message.contains('4'));
}

#[test]
fn no_unblocked_occurrence_reports_no_loss() {
    assert!(occurrence_without_block_loss(0).is_none());
}
