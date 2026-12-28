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

#[test]
fn a_joint_stays_where_only_a_yielding_key_selects_its_linked_member() {
    use super::occurrence::standalone_joint_model;
    use crate::decode::joint_descent::{rebind_joints, JointRebind, JointRows};
    const KEYS: [&str; 2] = ["insertion-key", "another-key"];
    let id = |name: &str| OccurrenceId::mint(format!("f3d:model:occurrence#{name}")).unwrap();
    let complete = std::collections::BTreeSet::from(["f3d:scope#standalone".to_owned()]);
    for settles in [false, true] {
        let (mut model, mut joints, _) = standalone_joint_model(Vec::new());
        let roots = [id("first"), id("second")];
        let (member, local) = (id("first:child"), id("local"));
        for name in roots.iter().chain([&member, &local]) {
            let mut placed = model.occurrences[0].clone();
            placed.id = name.clone();
            model.occurrences.push(placed);
        }
        let mut children = KeyedChildren::new();
        let twin = id("second:child");
        children.insert(roots[0].clone(), CHILD, &member);
        children.insert(roots[1].clone(), CHILD, &twin);
        joints[0].connectors[0].operand = external(vec![CHILD.to_owned()]);
        joints[0].connectors[1].operand =
            Operand::occurrence(local, "local".to_owned(), vec!["unread-key".to_owned()]);
        let all = roots
            .iter()
            .cloned()
            .zip(KEYS.map(str::to_owned))
            .collect::<BTreeMap<_, _>>();
        let keys = RootKeys {
            settled: if settles {
                all.clone()
            } else {
                BTreeMap::new()
            },
            all,
        };
        let assets = roots.map(|root| (root, ASSET.to_owned())).into();
        let mut losses = Vec::new();
        let yields = bind_linked_operand(
            &mut joints[0].connectors[0].operand,
            "synthetic-joint",
            &assets,
            &keys,
            &children,
            &mut losses,
        );
        assert_eq!(yields, !settles);
        assert!(losses.is_empty());
        let yielded = yields.then(|| joints[0].id.clone()).into_iter().collect();
        rebind_joints(
            &mut JointRows {
                occurrences: &model.occurrences,
                groups: &std::collections::BTreeSet::new(),
                inserted: &std::collections::BTreeSet::new(),
                yielded: &yielded,
                joints: &mut joints,
            },
            &children,
            &children,
            &complete,
            JointRebind::All,
            &mut losses,
        );
        let code = if yields {
            let container = &joints[0].connectors[0].operand.container;
            assert!(
                matches!(container, OperandContainer::Occurrence { occurrence, .. } if *occurrence == member)
            );
            crate::loss::F3dLossCode::AssemblyJointSourceBindingAssumed
        } else {
            assert!(joints.is_empty());
            crate::loss::F3dLossCode::AssemblyOperandDescentUnresolved
        };
        assert_eq!(crate::test_support::loss_codes(&losses), [code.kind()]);
    }
}
