// SPDX-License-Identifier: Apache-2.0
use super::{Container, Folder, OrderedKind, Remapped, Rollback};
use crate::design::ids::{ContainerId, FeatureId};
use crate::design::refs::{Member, Position};

fn container_id(name: &str) -> ContainerId {
    ContainerId::mint(format!("test:model:container#{name}")).unwrap()
}

fn feature(name: &str) -> Member {
    Member::Feature(FeatureId::mint(format!("test:model:feature#{name}")).unwrap())
}

/// A timeline of a nested container, the feature `a`, a second nested
/// container, and the feature `b`.
fn timeline(rollback: Option<Rollback>) -> Container {
    Container::Ordered {
        id: container_id("timeline"),
        name: None,
        kind: OrderedKind::Timeline,
        members: vec![
            Member::Container(container_id("first")),
            feature("a"),
            Member::Container(container_id("second")),
            feature("b"),
        ],
        folders: Vec::new(),
        rollback,
        placement: None,
    }
}

#[test]
fn a_rollback_position_is_after_the_last_feature_built() {
    let at = |rollback| timeline(Some(rollback)).rollback_position();
    assert_eq!(at(Rollback::End), Some(Position::After(feature("b"))));
    assert_eq!(
        at(Rollback::Before(feature("b"))),
        Some(Position::After(feature("a")))
    );
    assert_eq!(
        at(Rollback::Before(feature("a"))),
        Some(Position::Start(container_id("timeline")))
    );
}

#[test]
fn a_rollback_that_names_no_member_has_no_position() {
    assert_eq!(
        timeline(Some(Rollback::Before(feature("elsewhere")))).rollback_position(),
        None
    );
    assert_eq!(timeline(None).rollback_position(), None);
}

#[test]
fn a_rollback_stands_before_the_first_member_not_built() {
    let id = container_id("timeline");
    let members = [feature("a"), feature("b"), feature("c")];
    let at = |built| Rollback::built_through(&id, &members, built);
    assert_eq!(
        at(Some(0)),
        (
            Some(Rollback::Before(feature("a"))),
            Position::Start(id.clone())
        )
    );
    assert_eq!(
        at(Some(2)),
        (
            Some(Rollback::Before(feature("c"))),
            Position::After(feature("b"))
        )
    );
    assert_eq!(
        at(Some(3)),
        (Some(Rollback::End), Position::After(feature("c")))
    );
}

#[test]
fn a_rollback_that_is_not_read_leaves_the_state_after_the_container() {
    let id = container_id("timeline");
    assert_eq!(
        Rollback::built_through(&id, &[feature("a")], None),
        (None, Position::After(Member::Container(id.clone())))
    );
}

#[test]
fn a_folder_follows_its_members_or_reports_that_they_form_no_run() {
    let folder = |first, last| Folder {
        name: Some("group".to_owned()),
        first,
        last,
    };
    let at = |positions: [Option<u32>; 4]| {
        folder(1, 3).remap(|index| positions[usize::try_from(index).unwrap()])
    };
    assert_eq!(
        at([Some(3), Some(2), Some(0), Some(1)]),
        Remapped::Run(folder(0, 2))
    );
    assert_eq!(
        at([Some(0), Some(1), None, Some(2)]),
        Remapped::Run(folder(1, 2))
    );
    assert_eq!(at([Some(1), Some(0), Some(2), Some(3)]), Remapped::Split);
    assert_eq!(at([Some(0), None, None, None]), Remapped::Empty);
}

#[test]
fn a_folder_keeps_the_members_that_stay_and_is_named_when_none_does() {
    let folder = |name: &str, first, last| Folder {
        name: Some(name.to_owned()),
        first,
        last,
    };
    let folders = [
        folder("part", 1, 3),
        folder("gone", 2, 2),
        folder("later", 4, 4),
    ];
    let (kept, emptied) = Folder::keep_members(&folders, [true, true, false, true, true]);
    assert_eq!(kept, [folder("part", 1, 2), folder("later", 3, 3)]);
    assert_eq!(emptied, ["gone"]);
}

#[test]
fn a_folder_follows_an_inserted_member() {
    let after = |at| {
        let mut folder = Folder {
            name: None,
            first: 1,
            last: 2,
        };
        folder.insert_member(at);
        (folder.first, folder.last)
    };
    assert_eq!(
        [after(0), after(1), after(2), after(3)],
        [(2, 3), (2, 3), (1, 3), (1, 2)]
    );
}
