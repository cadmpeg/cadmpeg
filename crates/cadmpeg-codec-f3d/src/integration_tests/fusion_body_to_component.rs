// SPDX-License-Identifier: Apache-2.0
//! A CC0 Fusion save that moves each of ten bodies to a component of its own.

use std::collections::BTreeSet;

use cadmpeg_core::decode::ResourceLimits;
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::refs::{Evaluated, Position};

use super::decode;
use crate::loss::F3dLossCode;

/// Items 5 through 14 are the ten body-to-component items.
const LAST_ITEM_BEFORE_MOVES: usize = 4;
const BODIES: usize = 10;

#[test]
fn a_moved_body_keeps_its_owner_before_its_item_and_its_copy_is_current_after_it() {
    let result =
        decode(include_bytes!("../../../../corpus/f3d/joint_record_freedom_lanes.f3d").to_vec());
    let ir = result.ir();
    let Some(Container::Ordered { members, .. }) = ir.design.containers.first() else {
        panic!("no timeline");
    };
    let mut states = Vec::new();
    for evaluation in &ir.design.evaluations {
        let Evaluated::State(Position::After(at)) = &evaluation.of else {
            continue;
        };
        let Some(item) = members.iter().position(|member| member == at) else {
            continue;
        };
        let state = ir
            .resolved_evaluation_state(&evaluation.id, &ResourceLimits::service())
            .unwrap();
        states.push((item + 1, state.owners().clone()));
    }
    states.sort_by_key(|(item, _)| *item);
    let (_, before) = states
        .iter()
        .rfind(|(item, _)| *item <= LAST_ITEM_BEFORE_MOVES)
        .expect("a state before the moves");
    assert_eq!(before.len(), BODIES);
    let sources = before.values().collect::<BTreeSet<_>>();
    assert_eq!(sources.len(), 1, "{sources:?}");
    for (item, owners) in states
        .iter()
        .filter(|(item, _)| *item > LAST_ITEM_BEFORE_MOVES)
    {
        let moved = (item - LAST_ITEM_BEFORE_MOVES).min(BODIES);
        let destinations = owners
            .values()
            .filter(|owner| !sources.contains(owner))
            .collect::<BTreeSet<_>>();
        assert_eq!(
            (owners.len(), destinations.len()),
            (BODIES, moved),
            "after item {item}"
        );
    }
    assert_eq!(ir.geometry.bodies.len(), BODIES);
    assert!(ir
        .geometry
        .bodies
        .iter()
        .all(|body| !before.contains_key(&body.id)));
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::ComponentBodyOwnerFallback.kind()));
}
