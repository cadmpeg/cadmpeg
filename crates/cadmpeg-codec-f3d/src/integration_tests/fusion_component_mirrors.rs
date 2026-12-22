// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion saves of one component Mirror of two components.

use std::io::Cursor;

use cadmpeg_core::decode::DecodePolicy;
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::refs::{Evaluated, Position};
use cadmpeg_ir::{Codec, DecodeOptions};

use crate::test_support::assembly_fixture::{f3d_without_brep, f3z_archive, XREF_ROLE};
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

/// The number of evaluations of each of the members `a.f3d` and `b.f3d` of
/// `archive` in a decode that admits `entities` entities, or `None` where the
/// decode is refused.
fn member_evaluations(archive: &[u8], entities: u64) -> Option<[usize; 2]> {
    let mut options = DecodeOptions::default();
    options.policy.limits.max_entities = entities;
    let result = F3dCodec.decode(&mut Cursor::new(archive), &options).ok()?;
    Some(["f3d:a.f3d@", "f3d:b.f3d@"].map(|prefix| {
        result
            .ir()
            .design
            .evaluations
            .iter()
            .filter(|evaluation| evaluation.id.as_str().starts_with(prefix))
            .count()
    }))
}

/// The states of the mirrored components of the first member take what the
/// other states of both members leave: a decode that can pay for them has
/// paid for the other states of the second member.
#[test]
fn the_states_of_mirrored_components_take_no_state_of_a_later_archive_member() {
    let document = include_bytes!("../../../../corpus/f3d/mirror_two_components.f3d");
    let alone = F3dCodec
        .decode(&mut Cursor::new(document), &DecodeOptions::default())
        .expect("decode the corpus file")
        .ir()
        .design
        .evaluations
        .len();
    let root = f3d_without_brep(
        "assembly-design",
        "root.f3d",
        &[("a.f3d", XREF_ROLE), ("b.f3d", XREF_ROLE)],
    );
    let archive = f3z_archive(
        "root.f3d",
        &[
            ("root.f3d", &root),
            ("a.f3d", document),
            ("b.f3d", document),
        ],
    );
    let full = DecodePolicy::default().limits.max_entities;
    assert_eq!(member_evaluations(&archive, full), Some([alone, alone]));
    let complete =
        |entities| member_evaluations(&archive, entities).filter(|[first, _]| *first == alone);
    let mut admitted = 1 << 12;
    let mut found = complete(admitted);
    while found.is_none() {
        admitted *= 2;
        assert!(admitted < full);
        found = complete(admitted);
    }
    let mut refused = admitted / 2;
    while (admitted - refused) * 256 > admitted {
        let middle = refused + (admitted - refused) / 2;
        match complete(middle) {
            Some(counts) => (admitted, found) = (middle, Some(counts)),
            None => refused = middle,
        }
    }
    let [_, second] = found.expect("the first member has each of its states");
    assert!(
        second + 1 >= alone,
        "the second member has {second} of {alone} evaluations"
    );
}
