// SPDX-License-Identifier: Apache-2.0
use super::{Container, OrderedKind, Rollback};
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
