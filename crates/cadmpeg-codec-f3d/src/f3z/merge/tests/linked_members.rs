// SPDX-License-Identifier: Apache-2.0
use crate::decode::joint_descent::bind_linked_operand;
use crate::design::assembly::operand_keys::KeyedChildren;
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
    let root = OccurrenceId::mint("f3d:model:occurrence#source-insertion").unwrap();
    let assets = BTreeMap::from([(root.clone(), ASSET.to_owned())]);
    let mut operand = external(Vec::new());
    let mut losses = Vec::new();
    bind_linked_operand(
        &mut operand,
        "synthetic-joint",
        &assets,
        &BTreeMap::new(),
        &KeyedChildren::new(),
        &mut losses,
    );
    assert!(
        matches!(operand.container, OperandContainer::Occurrence { occurrence, occurrence_path } if occurrence == root && occurrence_path.is_empty())
    );
    assert!(losses.is_empty());
}

#[test]
fn depth_two_proxy_descends_by_the_source_occurrence_key() {
    let root = OccurrenceId::mint("f3d:model:occurrence#source-insertion").unwrap();
    let child = OccurrenceId::mint("f3d:model:occurrence#source-child").unwrap();
    let assets = BTreeMap::from([(root.clone(), ASSET.to_owned())]);
    let mut children = KeyedChildren::new();
    children.insert(root, CHILD, &child);
    let mut operand = external(vec![CHILD.to_owned()]);
    let mut losses = Vec::new();
    bind_linked_operand(
        &mut operand,
        "synthetic-joint",
        &assets,
        &BTreeMap::new(),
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
        &BTreeMap::new(),
        &KeyedChildren::new(),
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
        (
            OccurrenceId::mint("f3d:model:occurrence#first").unwrap(),
            ASSET.to_owned(),
        ),
        (
            OccurrenceId::mint("f3d:model:occurrence#second").unwrap(),
            ASSET.to_owned(),
        ),
    ]);
    let mut operand = external(Vec::new());
    let original = operand.clone();
    let mut losses = Vec::new();
    bind_linked_operand(
        &mut operand,
        "synthetic-joint",
        &assets,
        &BTreeMap::new(),
        &KeyedChildren::new(),
        &mut losses,
    );
    assert_eq!(operand, original);
    assert_eq!(losses.len(), 1);
}

#[test]
fn repeated_proxy_members_select_insertions_by_the_first_occurrence_key() {
    let first = OccurrenceId::mint("f3d:model:occurrence#first-insertion").unwrap();
    let second = OccurrenceId::mint("f3d:model:occurrence#second-insertion").unwrap();
    let first_child = OccurrenceId::mint("f3d:model:occurrence#first-source-child").unwrap();
    let second_child = OccurrenceId::mint("f3d:model:occurrence#second-source-child").unwrap();
    let assets = BTreeMap::from([
        (first.clone(), ASSET.to_owned()),
        (second.clone(), ASSET.to_owned()),
    ]);
    let root_keys = BTreeMap::from([
        (
            first.clone(),
            "33333333-3333-4333-8333-333333333333".to_owned(),
        ),
        (
            second.clone(),
            "44444444-4444-4444-8444-444444444444".to_owned(),
        ),
    ]);
    let mut children = KeyedChildren::new();
    children.insert(first.clone(), CHILD, &first_child);
    children.insert(second.clone(), CHILD, &second_child);
    for (root, expected) in [(&first, &first_child), (&second, &second_child)] {
        let mut operand = external(vec![CHILD.to_owned()]);
        operand.object = root_keys[root].clone();
        let mut losses = Vec::new();
        bind_linked_operand(
            &mut operand,
            "synthetic-joint",
            &assets,
            &root_keys,
            &children,
            &mut losses,
        );
        assert!(
            matches!(operand.container, OperandContainer::Occurrence { ref occurrence, ref occurrence_path } if occurrence == expected && occurrence_path.is_empty())
        );
        assert!(operand.subelements.is_empty());
        assert!(losses.is_empty());
    }
    let mut unmatched = external(vec![CHILD.to_owned()]);
    let original = unmatched.clone();
    let mut losses = Vec::new();
    bind_linked_operand(
        &mut unmatched,
        "synthetic-joint",
        &assets,
        &root_keys,
        &children,
        &mut losses,
    );
    assert_eq!(unmatched, original);
    assert_eq!(losses.len(), 1);
}

#[test]
fn a_recreated_local_two_key_member_is_not_rebound_as_a_source_member() {
    let root = OccurrenceId::mint("f3d:model:occurrence#copied-local-insertion").unwrap();
    let mut operand =
        Operand::occurrence(root, "local-parent-key".to_owned(), vec![CHILD.to_owned()]);
    let original = operand.clone();
    let mut losses = Vec::new();
    bind_linked_operand(
        &mut operand,
        "synthetic-joint",
        &BTreeMap::new(),
        &BTreeMap::new(),
        &KeyedChildren::new(),
        &mut losses,
    );
    assert_eq!(operand, original);
    assert!(losses.is_empty());
}
