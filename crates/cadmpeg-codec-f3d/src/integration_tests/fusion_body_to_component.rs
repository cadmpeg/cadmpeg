// SPDX-License-Identifier: Apache-2.0
//! A CC0 Fusion save that moves each of ten bodies to a component of its own.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::ResourceLimits;
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::refs::{Evaluated, Position};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, ProductDefinitionId};

use super::decode;
use crate::loss::F3dLossCode;
use crate::test_support::zip_fixture::with_member;

const MOVES: &[u8] = include_bytes!("../../../../corpus/f3d/joint_record_freedom_lanes.f3d");

/// The ten body-to-component items follow the third item.
const LAST_ITEM_BEFORE_MOVES: usize = 3;
const BODIES: usize = 10;

/// The bodies with their owners in the state after each timeline item that
/// has an evaluation, by one-based item.
fn item_states(ir: &CadIr) -> Vec<(usize, BTreeMap<BodyId, ProductDefinitionId>)> {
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
    states
}

#[test]
fn a_moved_body_keeps_its_owner_before_its_item_and_its_copy_is_current_after_it() {
    let result = decode(MOVES.to_vec());
    let ir = result.ir();
    let states = item_states(ir);
    assert!(states.len() > BODIES, "{} states", states.len());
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
}

/// The last body-to-component object names the removal scope of the object
/// before it in place of its own: two items name the one scope, and no item
/// names the other.
#[test]
fn a_body_whose_removal_scope_has_no_one_owner_stays_in_the_states_and_a_loss_names_both() {
    const SHARED: u64 = 1648;
    const UNNAMED: u64 = 1750;
    let reference = |record: u64| {
        let mut bytes = vec![1];
        bytes.extend_from_slice(&record.to_le_bytes());
        bytes.extend_from_slice(&[0, 0]);
        bytes
    };
    let edited = with_member(
        MOVES,
        "FusionAssetName[Active]/FusionDesignSegmentType1/BulkStream.dat",
        |payload| {
            let mut payload = payload.to_vec();
            for (gap, next) in [(&[1, 0, 0, 0][..], 1739), (&[0, 0, 0][..], 1763)] {
                let field = |record| [reference(record), gap.to_vec(), reference(next)].concat();
                let stored = field(UNNAMED);
                let found = payload
                    .windows(stored.len())
                    .enumerate()
                    .filter(|(_, window)| *window == stored)
                    .map(|(at, _)| at)
                    .collect::<Vec<_>>();
                let [at] = found[..] else {
                    panic!("one reference before record {next}: {found:?}");
                };
                payload[at..at + stored.len()].copy_from_slice(&field(SHARED));
            }
            payload
        },
    );
    let result = decode(edited);
    let states = item_states(result.ir());
    let last_item = LAST_ITEM_BEFORE_MOVES + BODIES;
    for (item, owners) in states
        .iter()
        .filter(|(item, _)| *item >= LAST_ITEM_BEFORE_MOVES)
    {
        let kept = (item + 2).saturating_sub(last_item).min(2);
        assert_eq!(owners.len(), BODIES + kept, "after item {item}");
    }
    let (_, before) = states
        .iter()
        .rfind(|(item, _)| *item <= LAST_ITEM_BEFORE_MOVES)
        .expect("a state before the moves");
    let (_, after) = states
        .iter()
        .rfind(|(item, _)| *item >= last_item)
        .expect("a state after the moves");
    let mut kept = after
        .keys()
        .filter(|body| before.contains_key(*body))
        .collect::<BTreeSet<_>>();
    assert_eq!(kept.len(), 2);
    let losses = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::HistoryStateBodyConsumerUnresolved.kind())
        .collect::<Vec<_>>();
    assert_eq!(losses.len(), 2, "{losses:#?}");
    for scope in [SHARED, UNNAMED] {
        let loss = losses
            .iter()
            .find(|loss| loss.message.contains(&format!("record {scope} of f3d:")))
            .unwrap_or_else(|| panic!("no loss names {scope}: {losses:#?}"));
        let named = kept
            .iter()
            .copied()
            .filter(|body| {
                loss.message.contains(&format!(
                    ": the states after its timeline items keep the bodies {} whose removal has no one known timeline item: ",
                    body.as_str()
                ))
            })
            .collect::<Vec<_>>();
        let [body] = named[..] else {
            panic!("one body: {}", loss.message);
        };
        kept.remove(body);
    }
}
