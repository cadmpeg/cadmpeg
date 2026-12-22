// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion saves whose component occurrences move between features. The
//! expected poses are those that Fusion reports with the timeline marker after
//! each item.

use std::collections::BTreeMap;
use std::io::Cursor;

use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::evaluation::{Evaluation, StateBase, StateContent};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::refs::{Evaluated, Member, Position, RecordRef};
use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
use cadmpeg_ir::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::{CadIr, Codec, DecodeOptions};

use crate::loss::F3dLossCode;
use crate::F3dCodec;

const TOLERANCE_MM: f64 = 1e-6;

/// The origin in millimetres and the X and Y axes of an occurrence frame in
/// the root frame.
type Pose = [[f64; 3]; 3];

const X: [f64; 3] = [1.0, 0.0, 0.0];
const Y: [f64; 3] = [0.0, 1.0, 0.0];
const MINUS_X: [f64; 3] = [-1.0, 0.0, 0.0];
const MINUS_Y: [f64; 3] = [0.0, -1.0, 0.0];

const fn at(origin: [f64; 3]) -> Pose {
    [origin, X, Y]
}

/// The poses of one placed instance, each from the timeline item with this
/// one-based number on. The instance exists from the first of them on.
type Steps<'a> = &'a [(usize, Pose)];

/// A placed instance: the numbers of the items that create the occurrences
/// of its path, outermost first, and its poses.
type Instance<'a> = (&'a [usize], Steps<'a>);

const ALPHA: Steps<'static> = &[
    (1, at([0.0, 0.0, 0.0])),
    (7, at([10.0, 0.0, 0.0])),
    (10, at([10.0, 7.0, 0.0])),
];
const ALPHA_ONE_MOVE: Steps<'static> = &[(1, at([0.0, 0.0, 0.0])), (7, at([10.0, 0.0, 0.0]))];
const BETA: Steps<'static> = &[
    (4, at([50.0, 0.0, 0.0])),
    (12, [[0.0, 50.0, 0.0], Y, MINUS_X]),
];

/// Checks the poses of a save whose states take every pose from its
/// operation tables.
fn check(bytes: &[u8], expected: &[Instance<'_>], marker: usize, evaluated: &[usize]) {
    let result = check_poses(bytes, expected, marker, evaluated);
    assert!(!charges(&result, F3dLossCode::HistoryStatePosesAssumed));
}

fn charges(result: &cadmpeg_ir::DecodeResult, code: F3dLossCode) -> bool {
    result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == code.kind())
}

/// Checks the pose of each occurrence in every evaluation and in the current
/// state against `expected`, and that the evaluations after the items
/// `evaluated` exist.
fn check_poses(
    bytes: &[u8],
    expected: &[Instance<'_>],
    marker: usize,
    evaluated: &[usize],
) -> cadmpeg_ir::DecodeResult {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    let ir = result.ir();
    let Some(Container::Ordered { members, .. }) = ir.design.containers.first() else {
        panic!("no timeline");
    };
    let number = |feature: &str| {
        members
            .iter()
            .position(|member| matches!(member, Member::Feature(id) if id.as_str() == feature))
            .map(|index| index + 1)
    };
    let mut created = BTreeMap::<usize, OccurrenceId>::new();
    for feature in &ir.design.features {
        if let FeatureOperation::Place(place) = &feature.definition.operation {
            created.insert(
                number(feature.id.as_str()).expect("a timeline item"),
                place.occurrence.clone(),
            );
        }
    }
    let verify = |after: usize, poses: &BTreeMap<OccurrencePath, Transform>| {
        for (items, steps) in expected {
            let instance = OccurrencePath(
                items
                    .iter()
                    .map(|item| PathStep {
                        occurrence: StepRef::Occurrence(created[item].clone()),
                        configuration: None,
                    })
                    .collect(),
            );
            let Some((_, pose)) = steps.iter().rev().find(|(from, _)| *from <= after) else {
                assert!(
                    !poses.contains_key(&instance),
                    "a pose of {items:?} after item {after}, before it exists"
                );
                continue;
            };
            let rows = world(ir, poses, &instance).rows();
            let column = |index: usize| [rows[0][index], rows[1][index], rows[2][index]];
            for (found, expected) in [column(3), column(0), column(1)].iter().zip(pose) {
                assert!(
                    found
                        .iter()
                        .zip(expected)
                        .all(|(found, expected)| (found - expected).abs() <= TOLERANCE_MM),
                    "{items:?} after item {after}: {found:?}, expected {expected:?}"
                );
            }
        }
    };
    verify(marker, &BTreeMap::new());
    let mut found = Vec::new();
    for evaluation in &ir.design.evaluations {
        let Evaluated::State(Position::After(Member::Feature(feature))) = &evaluation.of else {
            continue;
        };
        let after = number(feature.as_str()).expect("a timeline item");
        verify(after, &stated_poses(ir, evaluation));
        found.push(after);
    }
    for after in evaluated {
        assert!(
            found.contains(after),
            "no evaluation after item {after}: {found:?}"
        );
    }
    result
}

/// The content of `evaluation` and of each state below it, the base that
/// stands on no evaluation first.
fn chain<'a>(ir: &'a CadIr, evaluation: &'a Evaluation) -> Vec<&'a StateContent> {
    let mut chain = Vec::new();
    let mut next = Some(evaluation);
    while let Some(evaluation) = next {
        assert!(chain.len() < ir.design.evaluations.len(), "a base cycle");
        let content = evaluation.content.as_ref().expect("a stored state");
        chain.push(content);
        next = match &content.base {
            StateBase::Evaluation(base) => Some(
                ir.design
                    .evaluations
                    .iter()
                    .find(|evaluation| evaluation.id == *base)
                    .expect("the base evaluation"),
            ),
            StateBase::Empty | StateBase::Current(_) => None,
        };
    }
    chain.reverse();
    chain
}

/// The poses that the state of `evaluation` holds.
fn stated_poses(ir: &CadIr, evaluation: &Evaluation) -> BTreeMap<OccurrencePath, Transform> {
    let mut poses = BTreeMap::new();
    for content in chain(ir, evaluation) {
        for (path, pose) in &content.delta.poses {
            match pose {
                Some(pose) => {
                    poses.insert(path.clone(), *pose);
                }
                None => {
                    assert!(poses.remove(path).is_some(), "removes no pose of its base");
                }
            }
        }
    }
    poses
}

/// The definition that lists each body of the current state.
fn current_owners(ir: &CadIr) -> BTreeMap<BodyId, ProductDefinitionId> {
    ir.model
        .product_definitions
        .iter()
        .flat_map(|definition| {
            definition
                .bodies
                .iter()
                .map(|body| (body.clone(), definition.id.clone()))
        })
        .collect()
}

/// The owner of each body in the state of `evaluation`. A body that no owner
/// entry names belongs to the scope's definition.
fn stated_owners(ir: &CadIr, evaluation: &Evaluation) -> BTreeMap<BodyId, ProductDefinitionId> {
    let chain = chain(ir, evaluation);
    let mut owners = match chain[0].base {
        StateBase::Current(_) => current_owners(ir),
        StateBase::Empty | StateBase::Evaluation(_) => BTreeMap::new(),
    };
    for content in chain {
        for body in &content.delta.records.bodies {
            owners
                .entry(body.id.clone())
                .or_insert_with(|| evaluation.scope.clone());
        }
        for (body, owner) in &content.delta.owners {
            let owner = owner.as_ref().unwrap_or(&evaluation.scope);
            owners.insert(body.clone(), owner.clone());
        }
        for removed in &content.delta.removed {
            if let RecordRef::Body(body) = removed {
                owners.remove(body);
            }
        }
    }
    owners
}

/// The numbers of the timeline items that have an evaluation, and the
/// losses that name the assumed poses and membership.
fn evaluated(bytes: &[u8]) -> (Vec<usize>, Vec<String>, cadmpeg_ir::DecodeResult) {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let Some(Container::Ordered { members, .. }) = result.ir().design.containers.first() else {
        panic!("no timeline");
    };
    let items = result
        .ir()
        .design
        .evaluations
        .iter()
        .filter_map(|evaluation| match &evaluation.of {
            Evaluated::State(Position::After(at)) => members
                .iter()
                .position(|member| member == at)
                .map(|index| index + 1),
            _ => None,
        })
        .collect();
    let losses = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::HistoryStatePosesAssumed.kind())
        .map(|loss| loss.message.clone())
        .collect();
    (items, losses, result)
}

/// The placement of `instance` in the root frame, with the poses of a state.
fn world(
    ir: &CadIr,
    poses: &BTreeMap<OccurrencePath, Transform>,
    instance: &OccurrencePath,
) -> Transform {
    let mut world = Transform::identity();
    for (depth, step) in instance.0.iter().enumerate() {
        let path = OccurrencePath(instance.0[..=depth].to_vec());
        let local = poses.get(&path).copied().unwrap_or_else(|| {
            ir.model
                .occurrences
                .iter()
                .find(|occurrence| step.occurrence == StepRef::Occurrence(occurrence.id.clone()))
                .expect("an occurrence")
                .transform
                .unwrap_or_default()
        });
        world = world.compose(local).unwrap();
    }
    world
}

macro_rules! save {
    ($name:literal) => {
        &include_bytes!(concat!("../../../../corpus/f3d/", $name, ".f3d"))[..]
    };
}

const BETA_UNMOVED: Steps<'static> = &[(4, at([50.0, 0.0, 0.0]))];

#[test]
fn a_captured_move_changes_the_pose_from_its_item_on() {
    check(
        save!("occurrence_states_moves"),
        &[(&[1], ALPHA), (&[4], BETA)],
        12,
        &[6, 9, 11],
    );
    check(
        save!("occurrence_states_one_move"),
        &[(&[1], ALPHA_ONE_MOVE), (&[4], BETA_UNMOVED)],
        9,
        &[6],
    );
    check(
        save!("occurrence_states_reverted_move"),
        &[(&[1], ALPHA), (&[4], BETA)],
        12,
        &[6, 9, 11],
    );
}

#[test]
fn a_second_instance_has_its_own_poses() {
    check(
        save!("occurrence_states_second_instance"),
        &[
            (&[1], ALPHA),
            (
                &[4],
                &[
                    (4, at([50.0, 0.0, 0.0])),
                    (14, [[0.0, 50.0, 0.0], Y, MINUS_X]),
                ],
            ),
            (
                &[12],
                &[(12, at([0.0, 100.0, 0.0])), (13, at([0.0, 100.0, 3.0]))],
            ),
        ],
        14,
        &[6, 9, 11],
    );
}

#[test]
fn a_nested_occurrence_follows_the_occurrence_that_contains_it() {
    check(
        save!("occurrence_states_nested"),
        &[
            (&[1], ALPHA),
            (
                &[1, 4],
                &[
                    (4, at([50.0, 0.0, 0.0])),
                    (7, at([60.0, 0.0, 0.0])),
                    (10, at([60.0, 7.0, 0.0])),
                    (12, [[-7.0, 60.0, 0.0], Y, MINUS_X]),
                ],
            ),
        ],
        12,
        &[6, 9, 11],
    );
}

/// The frame of an occurrence that a 90 degree turn about Z rotates.
const fn turned(origin: [f64; 3]) -> Pose {
    [origin, Y, MINUS_X]
}

#[test]
fn an_outer_move_moves_two_nested_levels_that_exist_from_their_own_items() {
    check(
        save!("occurrence_states_outer_move"),
        &[
            (
                &[1],
                &[
                    (1, turned([100.0, 0.0, 0.0])),
                    (6, turned([100.0, 11.0, 0.0])),
                ],
            ),
            (
                &[1, 2],
                &[
                    (2, turned([70.0, 0.0, 0.0])),
                    (6, turned([70.0, 11.0, 0.0])),
                ],
            ),
            (
                &[1, 2, 3],
                &[
                    (3, turned([70.0, 0.0, 7.0])),
                    (6, turned([70.0, 11.0, 7.0])),
                ],
            ),
        ],
        6,
        &[5],
    );
}

const OUTER: Instance<'static> = (
    &[1],
    &[
        (1, turned([100.0, 0.0, 0.0])),
        (8, turned([100.0, 11.0, 0.0])),
    ],
);
const MID: Instance<'static> = (
    &[1, 2],
    &[
        (2, turned([70.0, 0.0, 0.0])),
        (8, turned([70.0, 11.0, 0.0])),
    ],
);
const LEAF: Instance<'static> = (
    &[1, 2, 3],
    &[
        (3, turned([70.0, 0.0, 7.0])),
        (6, turned([70.0, 5.0, 7.0])),
        (8, turned([70.0, 16.0, 7.0])),
    ],
);

#[test]
fn a_child_move_before_an_outer_move_keeps_both() {
    check(
        save!("occurrence_states_child_then_outer"),
        &[OUTER, MID, LEAF],
        8,
        &[5, 7],
    );
}

#[test]
fn an_outer_move_before_a_child_move_keeps_both() {
    check(
        save!("occurrence_states_outer_then_child"),
        &[
            (
                &[1],
                &[
                    (1, turned([100.0, 0.0, 0.0])),
                    (6, turned([100.0, 11.0, 0.0])),
                ],
            ),
            (
                &[1, 2],
                &[
                    (2, turned([70.0, 0.0, 0.0])),
                    (6, turned([70.0, 11.0, 0.0])),
                ],
            ),
            (
                &[1, 2, 3],
                &[
                    (3, turned([70.0, 0.0, 7.0])),
                    (6, turned([70.0, 11.0, 7.0])),
                    (8, turned([70.0, 16.0, 7.0])),
                ],
            ),
        ],
        8,
        &[5, 7],
    );
}

#[test]
fn a_nested_occurrence_of_two_instances_has_the_poses_of_each() {
    check(
        save!("occurrence_states_nested_instances"),
        &[
            OUTER,
            MID,
            LEAF,
            (&[9], &[(9, at([0.0, 200.0, 0.0]))]),
            (&[9, 2], &[(9, at([0.0, 230.0, 0.0]))]),
            (&[9, 2, 3], &[(9, at([5.0, 230.0, 7.0]))]),
        ],
        9,
        &[5, 7],
    );
}

#[test]
fn a_rolled_back_timeline_takes_the_current_pose_at_its_marker() {
    check(
        save!("occurrence_states_rolled_back"),
        &[(&[1], ALPHA), (&[4], BETA)],
        9,
        &[6],
    );
}

#[test]
fn a_suppressed_move_changes_no_pose() {
    let result = check_poses(
        save!("occurrence_states_suppressed_move"),
        &[(&[1], ALPHA_ONE_MOVE), (&[4], BETA)],
        12,
        &[6, 9, 11],
    );
    // The suppression of the capture position is not read, so the item counts
    // as one whose move no table states.
    assert!(charges(&result, F3dLossCode::HistoryStatePosesAssumed));
}

#[test]
fn a_joint_moves_an_occurrence_from_its_item_on() {
    const ALPHA_STILL: Instance<'static> = (&[1], &[(1, at([0.0, 0.0, 0.0]))]);
    check(
        save!("occurrence_states_joint"),
        &[
            ALPHA_STILL,
            (
                &[4],
                &[
                    (4, at([50.0, 0.0, 0.0])),
                    (9, [[4.0, 9.0, 5.0], X, MINUS_Y]),
                ],
            ),
        ],
        10,
        &[8],
    );
    check(
        save!("occurrence_states_joint_offset"),
        &[
            ALPHA_STILL,
            (
                &[4],
                &[
                    (4, at([50.0, 0.0, 0.0])),
                    (9, [[4.0, 9.0, 8.0], X, MINUS_Y]),
                ],
            ),
        ],
        10,
        &[8],
    );
}

#[test]
fn a_capture_position_has_an_evaluation_that_a_following_sketch_reads() {
    // Position1 is item 7, Sketch2 item 8, and the cut item 9.
    let (items, losses, _) = evaluated(save!("occurrence_states_moves"));
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(items.iter().filter(|item| **item < 8).max(), Some(&7));
    // `check` reads the pose of the evaluation of item 7: Alpha at 10 mm.
    check(
        save!("occurrence_states_moves"),
        &[(&[1], ALPHA), (&[4], BETA)],
        12,
        &[7, 10],
    );
}

#[test]
fn a_component_created_after_a_body_leaves_the_owner_of_the_body() {
    // The body of item 2 is the root component's; item 4 creates the
    // component, and item 5 makes its body.
    let (items, losses, result) = evaluated(save!("occurrence_states_component_after_body"));
    assert!(losses.is_empty(), "{losses:?}");
    assert!(items.contains(&2), "{items:?}");
    let ir = result.ir();
    let [occurrence] = ir.model.occurrences.as_slice() else {
        panic!("one occurrence");
    };
    let owner = |body: &cadmpeg_ir::ids::BodyId| {
        ir.model
            .product_definitions
            .iter()
            .find(|definition| definition.bodies.contains(body))
            .map(|definition| definition.id.clone())
    };
    let owners = ir
        .geometry
        .bodies
        .iter()
        .filter_map(|body| owner(&body.id))
        .collect::<Vec<_>>();
    assert_eq!(owners.len(), 2);
    assert_eq!(
        owners
            .iter()
            .filter(|definition| **definition == occurrence.prototype)
            .count(),
        1
    );
    for evaluation in &ir.design.evaluations {
        let delta = &evaluation.content.as_ref().expect("a stored state").delta;
        assert!(delta.poses.is_empty() && delta.members.is_empty());
    }
}

#[test]
fn a_body_that_moves_to_a_new_component_changes_its_owner_at_its_item() {
    // Items 2 and 4 make the bodies P1 and P2 in the root component. Item 5
    // gives P1 to a new component. The record of the source body of P1 names
    // the Body container of the root component.
    let (_, losses, result) = evaluated(save!("occurrence_states_body_to_component"));
    assert!(losses.is_empty(), "{losses:?}");
    assert!(!charges(&result, F3dLossCode::ComponentBodyOwnerFallback));
    let ir = result.ir();
    let [occurrence] = ir.model.occurrences.as_slice() else {
        panic!("one occurrence");
    };
    let Some(Container::Ordered { members, .. }) = ir.design.containers.first() else {
        panic!("no timeline");
    };
    let mut counted = BTreeMap::new();
    for evaluation in &ir.design.evaluations {
        let Evaluated::State(Position::After(at)) = &evaluation.of else {
            panic!("a state after an item");
        };
        let after = members.iter().position(|member| member == at).unwrap() + 1;
        let owners = stated_owners(ir, evaluation);
        let moved = owners
            .values()
            .filter(|owner| **owner == occurrence.prototype)
            .count();
        let root = owners
            .values()
            .filter(|owner| **owner == evaluation.scope)
            .count();
        counted.insert(after, (root, moved, owners.len()));
    }
    assert_eq!(
        counted,
        BTreeMap::from([(2, (1, 0, 1)), (4, (2, 0, 2)), (5, (1, 1, 2))])
    );
}

/// The save `bytes` with the offsets of the first two entries of the ACT
/// secondary record index exchanged, so that they do not increase.
fn with_unordered_act_index(bytes: &[u8]) -> Vec<u8> {
    use std::io::{Read, Write};
    const ACT_META: &str = "FusionAssetName[Active]/FusionACTSegmentType1/MetaStream.dat";
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = crate::zip_write::file_options(zip::CompressionMethod::Stored);
    for ordinal in 0..archive.len() {
        let mut entry = archive.by_index(ordinal).unwrap();
        let name = entry.name().unwrap().to_string();
        let mut payload = Vec::new();
        entry.read_to_end(&mut payload).unwrap();
        if name == ACT_META {
            let meta = crate::metastream::parse(&payload, &name).unwrap();
            let [first, second, ..] = meta.secondary_records.as_slice() else {
                panic!("two secondary records");
            };
            let index = |offsets: [u64; 2]| {
                [first.entity_id, offsets[0], second.entity_id, offsets[1]]
                    .map(u64::to_le_bytes)
                    .concat()
            };
            let stored = index([first.bulk_offset, second.bulk_offset]);
            let at = payload
                .windows(stored.len())
                .position(|window| window == stored)
                .expect("the secondary index");
            payload[at..at + stored.len()]
                .copy_from_slice(&index([second.bulk_offset, first.bulk_offset]));
        }
        out.start_file(name.as_str(), options).unwrap();
        out.write_all(&payload).unwrap();
    }
    out.finish().unwrap().into_inner()
}

#[test]
fn a_malformed_act_index_leaves_the_current_poses_and_their_loss() {
    let bytes = with_unordered_act_index(save!("occurrence_states_one_move"));
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("the decode finishes");
    assert!(charges(&result, F3dLossCode::HistoryStatePosesAssumed));
    let evaluations = &result.ir().design.evaluations;
    assert!(!evaluations.is_empty());
    assert!(evaluations
        .iter()
        .filter_map(|evaluation| evaluation.content.as_ref())
        .all(|content| content.delta.poses.is_empty()));
}

/// The decode of `bytes` with at most `entities` entities, and the number that
/// it uses.
fn decoded_within(bytes: &[u8], entities: Option<u64>) -> (cadmpeg_ir::codec::Decoded, u64) {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
    let mut policy = DecodePolicy::default();
    if let Some(entities) = entities {
        policy.limits.max_entities = entities;
    }
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes_at(bytes, &arena, &policy, DecodeDepth::Design)
            .expect("a root");
    let decoded = crate::f3z::decode_input(
        &ctx,
        cadmpeg_ir::codec::Codec::native_token(&F3dCodec),
        root,
    )
    .expect("the decode fits its budget");
    let Err(cadmpeg_core::CodecError::ResourceLimit(limit)) =
        ctx.charge_entities(u64::MAX, "measure charge")
    else {
        panic!("the use of the session is measurable");
    };
    (decoded, limit.used)
}

/// The poses take the budget that everything else leaves: without room for
/// them the decode uses exactly what it uses without tables, and only the
/// poses of the states and their loss differ.
#[test]
fn a_budget_without_room_for_the_tables_gives_up_the_poses_alone() {
    let bytes = save!("occurrence_states_one_move");
    let (full, used) = decoded_within(bytes, None);
    let (_, needed) = decoded_within(bytes, Some(used - 1));
    assert!(needed < used);
    let (bounded, _) = decoded_within(bytes, Some(needed));
    let assumed = F3dLossCode::HistoryStatePosesAssumed.kind();
    assert!(full.body.losses.iter().all(|loss| loss.code != assumed));
    let others = bounded
        .body
        .losses
        .iter()
        .filter(|loss| loss.code != assumed)
        .collect::<Vec<_>>();
    assert_eq!(others.len() + 1, bounded.body.losses.len());
    assert_eq!(others, full.body.losses.iter().collect::<Vec<_>>());
    let unposed = |ir: &CadIr| {
        let mut ir = ir.clone();
        let mut stated = 0;
        for content in ir
            .design
            .evaluations
            .iter_mut()
            .filter_map(|evaluation| evaluation.content.as_mut())
        {
            stated += content.delta.poses.len();
            content.delta.poses.clear();
        }
        (ir, stated)
    };
    let (full, stated) = unposed(&full.ir);
    let (bounded, kept) = unposed(&bounded.ir);
    assert!(stated > 0);
    assert_eq!(kept, 0);
    assert_eq!(bounded, full);
}
