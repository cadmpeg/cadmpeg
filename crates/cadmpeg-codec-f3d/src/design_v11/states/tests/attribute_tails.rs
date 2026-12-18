// SPDX-License-Identifier: Apache-2.0
//! The one state that a mirror of bodies, or a linear or circular pattern of
//! bodies that does not join its instances, stores after its result state,
//! when it is the last item of its history.

use std::collections::BTreeMap;

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::body::PatternSeeds;

use super::super::{attribute_tail, body_pattern, one_later, pattern_tails, tails_assumed};
use super::{bound, design, feature_id, histories, walk, Stored};
use crate::loss::F3dLossCode;

/// The seed body selection of the patterns below.
const SEEDS: &str = r#"{"kind": "bodies", "bodies": {"at": {"kind": "input"}, "picks": {"kind": "named", "value": [{"target": {"kind": "native", "value": {}}, "native": {"codec": "f3d", "value": {"kind": "integers", "value": [281]}}}]}}}"#;

fn operation(text: &str) -> FeatureOperation {
    serde_json::from_str(text).expect("a feature operation")
}

/// A pattern of the seed bodies with `layout`.
fn pattern(layout: &str) -> FeatureOperation {
    joined(layout, None)
}

/// A pattern of the seed bodies with `layout` and the join option `join`.
fn joined(layout: &str, join: Option<bool>) -> FeatureOperation {
    let mut operation = operation(&format!(
        r#"{{"kind": "pattern", "value": {{"seeds": {SEEDS}, "layout": {layout}, "instances": {{"kind": "implicit", "value": []}}, "native_options": {{}}, "source_settings": {{}}}}}}"#
    ));
    if let FeatureOperation::Pattern(pattern) = &mut operation {
        if let PatternSeeds::Bodies { join: seeds, .. } = &mut pattern.seeds {
            *seeds = join;
        }
    }
    operation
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
/// `head` is the attribute state of an item whose operation is
/// `operation`, where the stored state gives `attribute` for state 4 and
/// that state.
fn tail_of(operation: &FeatureOperation, head: i64, attribute: bool) -> bool {
    let mut asked = false;
    let decided = attribute_tail(
        body_pattern(operation),
        &states(&(2..=head).collect::<Vec<_>>()),
        4,
        |state, tail| {
            asked = true;
            assert_eq!((state, tail), (4, 5));
            Ok(attribute)
        },
    )
    .expect("no ceiling");
    assert!(!decided || asked);
    decided
}

#[test]
fn the_attribute_state_of_a_kept_body_is_the_tail_of_its_pattern() {
    for layout in [LINEAR, CIRCULAR, MIRROR] {
        assert!(tail_of(&pattern(layout), 5, true), "{layout}");
    }
}

#[test]
fn a_tail_that_the_stored_state_does_not_read_as_an_attribute_state_is_no_attribute_state() {
    assert!(!tail_of(&pattern(MIRROR), 5, false));
}

#[test]
fn a_tail_after_another_item_is_no_attribute_state() {
    let split = operation(
        r#"{"kind": "native", "value": {"kind": "f3d:Split", "native_options": {}, "source_settings": {}}}"#,
    );
    assert!(!tail_of(&split, 5, true));
    assert!(!tail_of(
        &pattern(r#"{"kind": "native", "value": "f3d:pattern"}"#),
        5,
        true
    ));
}

#[test]
fn two_tails_after_a_pattern_are_no_attribute_state() {
    assert!(!tail_of(&pattern(MIRROR), 6, true));
}

#[test]
fn a_joined_mirror_writes_an_attribute_state_and_a_joined_pattern_does_not() {
    assert!(body_pattern(&joined(MIRROR, Some(true))));
    for layout in [LINEAR, CIRCULAR] {
        assert!(body_pattern(&joined(layout, Some(false))), "{layout}");
        assert!(!body_pattern(&joined(layout, Some(true))), "{layout}");
    }
}

/// The attribute flags of one history of states 2 to 5 whose items are the
/// features `names`, bound to states 3 and 4, where the feature `mirror` is
/// a mirror of bodies and the stored state reads each later state as an
/// attribute state, with the states it is asked about.
fn flags_of(names: &[&str]) -> (Vec<bool>, Vec<(i64, i64)>) {
    let stored = [Stored {
        name: "BREP.x",
        states: &[2, 3, 4, 5],
    }];
    let mut design = design(names, names[1], Vec::new());
    for feature in &mut design.ir.design.features {
        if feature.id == feature_id("mirror") {
            feature.definition.operation = pattern(MIRROR);
        }
    }
    let histories = histories(&stored);
    let (entries, _) = walk(
        &design,
        vec![bound(0, 3, Some(2)), bound(0, 4, Some(3))],
        &stored,
    );
    let mut asked = Vec::new();
    let flags = pattern_tails(&entries, &histories, |_, state, tail| {
        asked.push((state, tail));
        Ok(true)
    })
    .expect("no ceiling");
    (flags, asked)
}

#[test]
fn the_last_pattern_of_a_history_reads_its_attribute_state() {
    assert_eq!(flags_of(&["extrude", "mirror"]), (vec![true], vec![(4, 5)]));
}

#[test]
fn a_pattern_before_the_last_item_reads_no_attribute_state() {
    assert_eq!(flags_of(&["mirror", "extrude"]), (vec![false], Vec::new()));
}
