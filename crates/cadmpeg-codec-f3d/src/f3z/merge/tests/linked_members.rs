// SPDX-License-Identifier: Apache-2.0
use crate::f3z::merge::{bind_linked_operand, JointChildren};
use crate::records::feature::scope_joint::{Operand, OperandContainer};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::ids::OccurrenceId;
use std::collections::BTreeMap;

const ASSET: &str = "11111111-1111-4111-8111-111111111111";
const CHILD: &str = "22222222-2222-4222-8222-222222222222";

fn external(keys: Vec<String>) -> Operand {
    Operand::external(NonBlankString::new(ASSET), "insertion-key".to_owned(), keys)
}

#[test]
fn direct_linked_member_selects_the_decoded_source_insertion() {
    let root = OccurrenceId::mint("source-insertion").unwrap();
    let assets = BTreeMap::from([(root.clone(), ASSET.to_owned())]);
    let mut operand = external(Vec::new());
    let mut losses = Vec::new();
    bind_linked_operand(
        &mut operand,
        "synthetic-joint",
        &assets,
        &JointChildren::new(),
        &mut losses,
    );
    assert!(
        matches!(operand.container, OperandContainer::Occurrence { occurrence, occurrence_path } if occurrence == root && occurrence_path.is_empty())
    );
    assert!(losses.is_empty());
}

#[test]
fn depth_two_proxy_descends_by_the_source_occurrence_key() {
    let root = OccurrenceId::mint("source-insertion").unwrap();
    let child = OccurrenceId::mint("source-child").unwrap();
    let assets = BTreeMap::from([(root.clone(), ASSET.to_owned())]);
    let children = BTreeMap::from([((root, CHILD.to_owned()), Some(&child))]);
    let mut operand = external(vec![CHILD.to_owned()]);
    let mut losses = Vec::new();
    bind_linked_operand(
        &mut operand,
        "synthetic-joint",
        &assets,
        &children,
        &mut losses,
    );
    assert!(
        matches!(operand.container, OperandContainer::Occurrence { occurrence, occurrence_path } if occurrence == child && occurrence_path.is_empty())
    );
    assert!(operand.subelements.is_empty());
    assert!(losses.is_empty());
}

#[test]
fn missing_source_keeps_the_member_unjoined_with_a_named_loss() {
    let mut operand = external(vec![CHILD.to_owned()]);
    let original = operand.clone();
    let mut losses = Vec::new();
    bind_linked_operand(
        &mut operand,
        "synthetic-joint",
        &BTreeMap::new(),
        &JointChildren::new(),
        &mut losses,
    );
    assert_eq!(operand, original);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code.local_code(),
        "assembly.linked-member-unjoined"
    );
}

#[test]
fn repeated_source_insertions_do_not_select_an_arbitrary_member() {
    let assets = BTreeMap::from([
        (OccurrenceId::mint("first").unwrap(), ASSET.to_owned()),
        (OccurrenceId::mint("second").unwrap(), ASSET.to_owned()),
    ]);
    let mut operand = external(Vec::new());
    let original = operand.clone();
    let mut losses = Vec::new();
    bind_linked_operand(
        &mut operand,
        "synthetic-joint",
        &assets,
        &JointChildren::new(),
        &mut losses,
    );
    assert_eq!(operand, original);
    assert_eq!(losses.len(), 1);
}
