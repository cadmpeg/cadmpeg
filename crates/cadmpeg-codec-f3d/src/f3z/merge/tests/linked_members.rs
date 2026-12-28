// SPDX-License-Identifier: Apache-2.0
use crate::decode::joint_descent::{bind_linked_operand, RootKeys};
use crate::tree::operand_keys::KeyedChildren;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_f3d_native::records::feature::scope_joint::{Operand, OperandContainer};
use cadmpeg_ir::ids::OccurrenceId;
use std::collections::BTreeMap;

const ASSET: &str = "11111111-1111-4111-8111-111111111111";
const CHILD: &str = "22222222-2222-4222-8222-222222222222";

fn external(keys: Vec<String>) -> Operand {
    Operand::external(NonBlankString::new(ASSET), "insertion-key".to_owned(), keys)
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
        &RootKeys::default(),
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
    let selecting = RootKeys {
        settled: root_keys.clone(),
        all: root_keys.clone(),
    };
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
            &selecting,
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
        &selecting,
        &children,
        &mut losses,
    );
    assert_eq!(unmatched, original);
    assert_eq!(losses.len(), 1);
}

#[test]
fn a_yielding_key_selects_a_member_only_where_the_settled_keys_select_none() {
    let member = |name: &str| OccurrenceId::mint(format!("f3d:model:occurrence#{name}")).unwrap();
    let (first, second) = (member("first"), member("second"));
    let keys = |rows: &[(&OccurrenceId, &str)]| {
        rows.iter()
            .map(|(id, key)| ((*id).clone(), (*key).to_owned()))
            .collect::<BTreeMap<_, _>>()
    };
    let both = [(&first, "insertion-key"), (&second, "another-key")];
    for (members, settled, all, expected) in [
        (&[&first][..], keys(&[]), keys(&both[1..]), Some(&first)),
        (
            &[&first][..],
            keys(&[]),
            keys(&[(&first, "another-key")]),
            Some(&first),
        ),
        (&[&first, &second][..], keys(&[]), keys(&both), Some(&first)),
        (&[&first, &second][..], keys(&[]), keys(&[]), None),
    ] {
        let assets = members
            .iter()
            .map(|id| ((*id).clone(), ASSET.to_owned()))
            .collect();
        let mut operand = external(Vec::new());
        let mut losses = Vec::new();
        bind_linked_operand(
            &mut operand,
            "synthetic-joint",
            &assets,
            &RootKeys { settled, all },
            &KeyedChildren::new(),
            &mut losses,
        );
        let bound = match &operand.container {
            OperandContainer::Occurrence { occurrence, .. } => Some(occurrence),
            _ => None,
        };
        assert_eq!(bound, expected);
        assert_eq!(losses.len(), usize::from(expected.is_none()));
    }
}
