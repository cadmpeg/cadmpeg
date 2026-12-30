// SPDX-License-Identifier: Apache-2.0
//! Edits of an ordered container whose rollback is unstated, and removal of
//! a container member (§4, §5.3).

use super::{feature, id, timeline};
use crate::design::container::{Container, OrderedKind};
use crate::design::refs::{Member, Position};
use std::collections::BTreeSet;

#[test]
fn an_unstated_nested_rollback_depends_on_its_members() {
    let mut document = timeline();
    let Container::Ordered { members, .. } = &mut document.design.containers[0] else {
        panic!("unexpected branch")
    };
    members.push(Member::Container(id("container", 2)));
    document.design.containers.push(Container::Ordered {
        name: None,
        id: id("container", 2),
        kind: OrderedKind::Body,
        members: vec![Member::Feature(feature(4))],
        folders: Vec::new(),
        rollback: None,
        placement: None,
    });
    let history = crate::queries::history::History::new(&document.design);
    assert!(history.state_depends(
        &Position::After(Member::Container(id("container", 2))),
        &BTreeSet::from([feature(4)])
    ));
}
