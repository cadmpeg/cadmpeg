// SPDX-License-Identifier: Apache-2.0
//! The one state that a linear, circular or mirror pattern of bodies stores
//! after its result state, when it is the last item of its history.

use std::collections::BTreeMap;

use cadmpeg_ir::design::feature::FeatureOperation;

use super::super::{attribute_tail, body_pattern, one_later, tails_assumed};
use super::{bound, design, histories, walk, Stored};
use crate::loss::F3dLossCode;

/// The seed body selection of the patterns below.
const SEEDS: &str = r#"{"kind": "bodies", "bodies": {"at": {"kind": "input"}, "picks": {"kind": "named", "value": [{"target": {"kind": "native", "value": {}}, "native": {"codec": "f3d", "value": {"kind": "integers", "value": [281]}}, "resolved": [{"kind": "body", "value": "f3d:brep:entity#1"}]}]}}}"#;

/// The record-id prefix of the history of the patterns below.
const SPACE: &str = "f3d:brep:";

fn operation(text: &str) -> FeatureOperation {
    serde_json::from_str(text).expect("a feature operation")
}

/// A pattern of the seed bodies with `layout`.
fn pattern(layout: &str) -> FeatureOperation {
    operation(&format!(
        r#"{{"kind": "pattern", "value": {{"seeds": {SEEDS}, "layout": {layout}, "instances": {{"kind": "implicit", "value": []}}, "native_options": {{}}, "source_settings": {{}}}}}}"#
    ))
}

const MIRROR: &str =
    r#"{"kind": "mirror", "value": {"plane": {"inputs": [], "after": [], "resolved_in": {}}}}"#;
const CIRCULAR: &str = r#"{"kind": "circular", "value": {"axis": {"inputs": [], "after": [], "resolved_in": {}}, "angular": {"spacing": {"kind": "span", "value": {"count": {"kind": "literal", "value": 4}}}, "sides": {"kind": "one"}, "increments": []}}}"#;
const LINEAR: &str = r#"{"kind": "linear", "value": {"first": {"direction": {"inputs": [], "after": [], "resolved_in": {}}, "run": {"spacing": {"kind": "pitch", "value": {"count": {"kind": "literal", "value": 3}}}, "sides": {"kind": "one"}, "increments": []}}, "seed_only": {"kind": "literal", "value": false}}}"#;

#[test]
fn a_linear_circular_or_mirror_pattern_of_bodies_writes_an_attribute_state() {
    for layout in [LINEAR, CIRCULAR, MIRROR] {
        assert!(body_pattern(&pattern(layout)), "{layout}");
    }
}

#[test]
fn a_pattern_of_another_layout_writes_no_attribute_state() {
    assert!(!body_pattern(&pattern(
        r#"{"kind": "native", "value": "f3d:pattern"}"#
    )));
}

#[test]
fn another_item_writes_no_attribute_state() {
    let split = operation(
        r#"{"kind": "native", "value": {"kind": "f3d:Split", "native_options": {}, "source_settings": {}}}"#,
    );
    assert!(!body_pattern(&split));
}

#[test]
fn a_sweep_writes_no_attribute_state() {
    let sweep = operation(
        r#"{"kind": "sweep", "value": {"section": {"kind": "profile", "at": {"kind": "input"}, "picks": {"kind": "named", "value": []}}, "path": {"at": {"kind": "input"}, "picks": {"kind": "named", "value": []}}, "controls": {"orientation": {"kind": "follow_path"}}, "guides": [], "extent": {}, "limits": {}, "output": {"body": {"kind": "solid"}, "boolean": {"kind": "new_body"}}, "native_options": {}, "source_settings": {}}}"#,
    );
    assert!(!body_pattern(&sweep));
}

fn states(ids: &[i64]) -> BTreeMap<i64, String> {
    ids.iter()
        .map(|id| (*id, format!("history:state#{id}")))
        .collect()
}

#[test]
fn one_state_after_the_item_is_its_tail() {
    assert_eq!(one_later(&states(&[2, 3, 4, 5]), 4), Some(5));
}

#[test]
fn two_states_after_the_item_are_no_attribute_tail() {
    assert_eq!(one_later(&states(&[2, 3, 4, 5, 6]), 4), None);
    assert_eq!(one_later(&states(&[2, 3, 4]), 4), None);
}

#[test]
fn an_attribute_tail_charges_no_assumed_tail() {
    let stored = [Stored {
        name: "BREP.x",
        states: &[2, 3, 4, 5],
    }];
    let design = design(&["extrude", "mirror"], "mirror", Vec::new());
    let histories = histories(&stored);
    let (entries, _) = walk(
        &design,
        vec![bound(0, 3, Some(2)), bound(0, 4, Some(3))],
        &stored,
    );
    let definition = &design.scope.definition;
    assert!(tails_assumed(definition, &entries, &histories, &[true]).is_empty());
    let [loss] = tails_assumed(definition, &entries, &histories, &[false])
        .try_into()
        .expect("one loss");
    assert_eq!(loss.code, F3dLossCode::HistoryStateTailAssumed.kind());
}

/// Whether the one state after state 4 of the history of states 2 to
/// `head` is the attribute state of `operation`, where the boards of that
/// state update the body records `updated`.
fn tail_of(operation: Option<&FeatureOperation>, head: i64, updated: Option<Vec<i64>>) -> bool {
    let mut asked = false;
    let decided = attribute_tail(
        operation,
        &states(&(2..=head).collect::<Vec<_>>()),
        4,
        SPACE,
        |tail| {
            asked = true;
            assert_eq!(tail, 5);
            Ok(updated)
        },
    )
    .expect("no ceiling");
    assert!(!decided || asked);
    decided
}

#[test]
fn the_attribute_state_of_a_seed_body_is_the_tail_of_its_pattern() {
    for layout in [LINEAR, CIRCULAR, MIRROR] {
        assert!(
            tail_of(Some(&pattern(layout)), 5, Some(vec![1])),
            "{layout}"
        );
    }
}

#[test]
fn a_tail_that_updates_another_body_is_not_the_attribute_state_of_the_pattern() {
    assert!(!tail_of(Some(&pattern(MIRROR)), 5, Some(vec![2])));
    assert!(!tail_of(Some(&pattern(MIRROR)), 5, Some(vec![1, 2])));
}

#[test]
fn a_tail_whose_boards_change_more_than_attributes_is_no_attribute_state() {
    assert!(!tail_of(Some(&pattern(MIRROR)), 5, None));
}

#[test]
fn a_tail_after_another_item_is_no_attribute_state() {
    let split = operation(
        r#"{"kind": "native", "value": {"kind": "f3d:Split", "native_options": {}, "source_settings": {}}}"#,
    );
    assert!(!tail_of(Some(&split), 5, Some(vec![1])));
    assert!(!tail_of(None, 5, Some(vec![1])));
}

#[test]
fn two_tails_after_a_pattern_are_no_attribute_state() {
    assert!(!tail_of(Some(&pattern(MIRROR)), 6, Some(vec![1])));
}
