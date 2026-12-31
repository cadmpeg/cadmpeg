// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion saves of one component Mirror of two components.

use std::io::Cursor;

use cadmpeg_core::decode::DecodePolicy;
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use cadmpeg_ir::{Codec, DecodeOptions};

use crate::test_support::assembly_fixture::{f3d_without_brep, f3z_archive, XREF_ROLE};
use crate::F3dCodec;

const MIRROR: usize = 11;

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
    states.extend(ir.design.scopes[0].current.iter().filter_map(|state| {
        let Position::After(member) = &state.at else {
            return None;
        };
        let at = members.iter().position(|found| found == member)?;
        Some((at, state.bodies.len()))
    }));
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
fn a_mirror_of_two_components_is_one_feature() {
    let result = F3dCodec
        .decode(
            &mut Cursor::new(include_bytes!(
                "../../../../corpus/f3d/mirror_two_components.f3d"
            )),
            &DecodeOptions::default(),
        )
        .expect("decode the corpus file");
    let design = &result.ir().design;
    let [Container::Ordered { members, .. }] = design.containers.as_slice() else {
        panic!("one timeline")
    };
    assert_eq!(members.len(), MIRROR + 1);
    let mirrors = design
        .features
        .iter()
        .filter_map(|feature| match &feature.definition.operation {
            FeatureOperation::MirrorComponents(mirror) => Some((feature, mirror)),
            _ => None,
        })
        .collect::<Vec<_>>();
    let [(feature, mirror)] = mirrors.as_slice() else {
        panic!("one component mirror")
    };
    assert_eq!(members[MIRROR], Member::Feature(feature.id.clone()));
    assert_eq!(mirror.results.len(), 2);
    assert!(mirror.plane.resolved.is_some());
    assert_eq!(
        feature.component.as_ref(),
        Some(&design.scopes[0].definition)
    );
}

#[test]
fn a_rolled_back_mirror_of_two_components_makes_no_body() {
    let (current, states, unread) = bodies(include_bytes!(
        "../../../../corpus/f3d/mirror_two_components_rolled.f3d"
    ));
    assert_eq!(current, 4);
    assert!(unread.is_empty(), "{unread:#?}");
    assert!(
        states.iter().all(|(at, count)| *at < MIRROR && *count <= 4),
        "{states:?}"
    );
}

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

#[test]
fn the_states_of_mirrored_components_cost_no_other_state_at_a_larger_limit() {
    let document = include_bytes!("../../../../corpus/f3d/mirror_two_components.f3d");
    let (_, states, _) = bodies(document);
    // The state before the mirror comes from the states of the mirrored
    // components.
    assert!(states.contains(&(MIRROR - 1, 4)), "{states:?}");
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
    let mut above = DecodePolicy::default().limits.max_entities;
    let mut counts = member_evaluations(&archive, above).expect("the default limits suffice");
    assert_eq!(counts, [alone, alone]);
    let mut below = 0;
    while above - below > above / 512 {
        let entities = below + (above - below) / 2;
        match member_evaluations(&archive, entities) {
            Some(found) if found.contains(&alone) => (above, counts) = (entities, found),
            _ => below = entities,
        }
    }
    assert!(
        counts.iter().all(|count| count + 1 >= alone),
        "{counts:?} of {alone} states in a decode that admits {above} entities"
    );
}
