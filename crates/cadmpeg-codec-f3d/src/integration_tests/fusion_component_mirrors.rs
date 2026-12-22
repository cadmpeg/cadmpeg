// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion saves of one component Mirror of two components.

use std::io::Cursor;

use cadmpeg_core::decode::DecodePolicy;
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::refs::{Evaluated, Position};
use cadmpeg_ir::{Codec, DecodeOptions};

use crate::F3dCodec;

/// The timeline index of the component Mirror.
const MIRROR: usize = 11;

/// The number of current bodies, the number of bodies in the state after
/// each timeline item with a state, by item index, and the messages of the
/// losses that leave a state unread.
fn bodies(bytes: &[u8]) -> (usize, Vec<(usize, usize)>, Vec<String>) {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let ir = result.ir();
    let members = ir
        .design
        .containers
        .iter()
        .find_map(|container| match container {
            Container::Ordered { members, .. } => Some(members),
            _ => None,
        })
        .expect("a timeline");
    let limits = DecodePolicy::default().limits;
    let mut states = ir
        .design
        .evaluations
        .iter()
        .filter_map(|evaluation| {
            let Evaluated::State(Position::After(member)) = &evaluation.of else {
                return None;
            };
            let at = members.iter().position(|found| found == member)?;
            let state = ir
                .resolved_evaluation_state(&evaluation.id, &limits)
                .expect("the state resolves");
            Some((at, state.records().bodies.len()))
        })
        .collect::<Vec<_>>();
    states.sort_unstable();
    let unread = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == "history.state-unread")
        .map(|loss| loss.message.clone())
        .collect();
    (ir.geometry.bodies.len(), states, unread)
}

#[test]
fn the_bodies_of_two_mirrored_components_stand_from_their_mirror_item_on() {
    let (current, states, unread) = bodies(include_bytes!(
        "../../../../corpus/f3d/mirror_two_components.f3d"
    ));
    assert_eq!(current, 6);
    assert!(unread.is_empty(), "{unread:#?}");
    assert!(states.contains(&(MIRROR - 1, 4)), "{states:?}");
    assert!(states.contains(&(MIRROR, 6)), "{states:?}");
    for (at, count) in &states {
        assert!(
            if *at < MIRROR {
                *count <= 4
            } else {
                *count == 6
            },
            "{states:?}"
        );
    }
}

#[test]
fn a_rolled_back_mirror_of_two_components_makes_no_body() {
    let (current, states, _) = bodies(include_bytes!(
        "../../../../corpus/f3d/mirror_two_components_rolled.f3d"
    ));
    assert_eq!(current, 4);
    assert!(states.iter().all(|(_, count)| *count <= 4), "{states:?}");
}
