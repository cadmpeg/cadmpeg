// SPDX-License-Identifier: Apache-2.0
//! `Fillet` scopes that list no fillet set.

use super::super::parameter_scope::parse_parameter_scope;
use crate::test_support::{indexed_header, lp_utf16, push_marked_reference};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::references::DesignClassTag;

const SCOPE: u32 = 60;

/// A `kind` scope with zero fillet sets, edge groups and ordered references,
/// and the history state `state`.
fn frame(kind: &str, state: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"256", SCOPE);
    bytes.extend_from_slice(&[0; 9]);
    bytes.push(1);
    bytes.extend_from_slice(&[0; 12]);
    bytes.extend_from_slice(&[1, 1]);
    bytes.extend_from_slice(&[0; 9]);
    bytes.extend_from_slice(&[0; 4]);
    lp_utf16(&mut bytes, "11111111-2222-4333-8444-555555555555");
    bytes.extend_from_slice(&[0; 3]);
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&state.to_le_bytes());
    lp_utf16(&mut bytes, kind);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 12]);
    bytes.extend_from_slice(&[0, 0, 1]);
    push_marked_reference(&mut bytes, SCOPE + 3);
    bytes.push(0);
    bytes.extend_from_slice(&state.to_le_bytes());
    bytes.extend_from_slice(&5_u32.to_le_bytes());
    bytes.extend_from_slice(&0.25_f64.to_le_bytes());
    bytes.extend_from_slice(&5_u32.to_le_bytes());
    push_marked_reference(&mut bytes, SCOPE + 2);
    bytes.extend_from_slice(&[1, 0]);
    push_marked_reference(&mut bytes, SCOPE + 1);
    bytes.extend_from_slice(&[0; 2]);
    indexed_header(&mut bytes, *b"262", SCOPE);
    bytes
}

fn parse(bytes: &[u8]) -> Option<DesignParameterScope> {
    let records = crate::design::test_support::indexed_record_offsets_for_test(bytes);
    let class_tag = DesignClassTag::try_from("256".to_owned()).unwrap();
    parse_parameter_scope(bytes, &records, SCOPE, &class_tag, 0).unwrap()
}

#[test]
fn a_fillet_without_a_set_keeps_its_scope_and_the_state_of_its_tail() {
    let scope = parse(&frame("Fillet", u32::MAX)).expect("a fillet scope");
    assert_eq!(scope.kind(), DesignFeatureKind::Fillet);
    assert!(scope.reference_members().is_empty());
    assert_eq!(scope.history_state_id(), None);
    assert_eq!(scope.previous_history_state_id(), None);
    let flags = scope.tail_flags.expect("the tail flags");
    assert!(flags.no_result && flags.unevaluated && !flags.rolled_back && !flags.suppressed());
}

#[test]
fn only_a_fillet_that_commits_no_state_can_have_an_empty_reference_table() {
    assert!(parse(&frame("Fillet", 4)).is_none());
    assert!(parse(&frame("Shell", u32::MAX)).is_none());
    let mut bytes = frame("Fillet", u32::MAX);
    bytes[125] = 1;
    assert!(parse(&bytes).is_none());
}
