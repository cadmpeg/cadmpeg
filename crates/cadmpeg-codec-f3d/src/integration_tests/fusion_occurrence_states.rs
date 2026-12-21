// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion saves whose component occurrences move between features. The
//! expected poses are those that Fusion reports with the timeline marker after
//! each item.

use std::collections::BTreeMap;
use std::io::Cursor;

use cadmpeg_ir::design::evaluation::StateBase;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use cadmpeg_ir::design::selection::{OccurrencePath, StepRef};
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::ids::OccurrenceId;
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

/// The poses of one occurrence, each from the timeline item with this
/// one-based number on. The first item creates the occurrence.
type Steps = &'static [(usize, Pose)];

const ALPHA: Steps = &[
    (1, at([0.0, 0.0, 0.0])),
    (7, at([10.0, 0.0, 0.0])),
    (10, at([10.0, 7.0, 0.0])),
];
const ALPHA_ONE_MOVE: Steps = &[(1, at([0.0, 0.0, 0.0])), (7, at([10.0, 0.0, 0.0]))];
const BETA: Steps = &[
    (4, at([50.0, 0.0, 0.0])),
    (12, [[0.0, 50.0, 0.0], Y, MINUS_X]),
];

/// Checks the pose of each occurrence in every evaluation and in the current
/// state against `expected`, and that the evaluations after the items
/// `evaluated` exist.
fn check(bytes: &[u8], expected: &[Steps], marker: usize, evaluated: &[usize]) {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    assert!(result
        .report()
        .losses
        .iter()
        .all(|loss| loss.code != F3dLossCode::HistoryStatePosesAssumed.kind()));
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
    let parents = crate::tree::parent_ids(&ir.model.product_definitions, &ir.model.occurrences);
    let verify = |after: usize, poses: &BTreeMap<OccurrencePath, Transform>| {
        for steps in expected {
            let occurrence = &created[&steps[0].0];
            let Some((_, pose)) = steps.iter().rev().find(|(from, _)| *from <= after) else {
                assert!(
                    poses.keys().all(|path| path.0.iter().all(|step| {
                        step.occurrence != StepRef::Occurrence(occurrence.clone())
                    })),
                    "a pose of {occurrence} after item {after}, before it exists"
                );
                continue;
            };
            let rows = world(ir, &parents, poses, occurrence).rows();
            let column = |index: usize| [rows[0][index], rows[1][index], rows[2][index]];
            for (found, expected) in [column(3), column(0), column(1)].iter().zip(pose) {
                assert!(
                    found
                        .iter()
                        .zip(expected)
                        .all(|(found, expected)| (found - expected).abs() <= TOLERANCE_MM),
                    "{occurrence} after item {after}: {found:?}, expected {expected:?}"
                );
            }
        }
    };
    verify(marker, &BTreeMap::new());
    let mut stated = BTreeMap::<&str, BTreeMap<OccurrencePath, Transform>>::new();
    let mut found = Vec::new();
    for evaluation in &ir.design.evaluations {
        let Evaluated::State(Position::After(Member::Feature(feature))) = &evaluation.of else {
            continue;
        };
        let content = evaluation.content.as_ref().expect("a stored state");
        let mut poses = match &content.base {
            StateBase::Evaluation(base) => stated[base.as_str()].clone(),
            StateBase::Empty | StateBase::Current(_) => BTreeMap::new(),
        };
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
        let after = number(feature.as_str()).expect("a timeline item");
        verify(after, &poses);
        found.push(after);
        stated.insert(evaluation.id.as_str(), poses);
    }
    for after in evaluated {
        assert!(
            found.contains(after),
            "no evaluation after item {after}: {found:?}"
        );
    }
}

fn world(
    ir: &CadIr,
    parents: &BTreeMap<OccurrenceId, OccurrenceId>,
    poses: &BTreeMap<OccurrencePath, Transform>,
    occurrence: &OccurrenceId,
) -> Transform {
    let local = poses
        .iter()
        .find(|(path, _)| {
            path.0.last().map(|step| &step.occurrence)
                == Some(&StepRef::Occurrence(occurrence.clone()))
        })
        .map(|(_, pose)| *pose)
        .or_else(|| {
            ir.model
                .occurrences
                .iter()
                .find(|candidate| candidate.id == *occurrence)
                .expect("an occurrence")
                .transform
        })
        .unwrap_or_default();
    match parents.get(occurrence) {
        Some(parent) => world(ir, parents, poses, parent).compose(local).unwrap(),
        None => local,
    }
}

macro_rules! save {
    ($name:literal) => {
        &include_bytes!(concat!("../../../../corpus/f3d/", $name, ".f3d"))[..]
    };
}

#[test]
fn a_captured_move_changes_the_pose_from_its_item_on() {
    check(
        save!("occurrence_states_moves"),
        &[ALPHA, BETA],
        12,
        &[6, 9, 11],
    );
    check(
        save!("occurrence_states_one_move"),
        &[ALPHA_ONE_MOVE, &[(4, at([50.0, 0.0, 0.0]))]],
        9,
        &[6],
    );
    check(
        save!("occurrence_states_reverted_move"),
        &[ALPHA, BETA],
        12,
        &[6, 9, 11],
    );
}

#[test]
fn a_second_instance_has_its_own_poses() {
    check(
        save!("occurrence_states_second_instance"),
        &[
            ALPHA,
            &[
                (4, at([50.0, 0.0, 0.0])),
                (14, [[0.0, 50.0, 0.0], Y, MINUS_X]),
            ],
            &[(12, at([0.0, 100.0, 0.0])), (13, at([0.0, 100.0, 3.0]))],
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
            ALPHA,
            &[
                (4, at([50.0, 0.0, 0.0])),
                (7, at([60.0, 0.0, 0.0])),
                (10, at([60.0, 7.0, 0.0])),
                (12, [[-7.0, 60.0, 0.0], Y, MINUS_X]),
            ],
        ],
        12,
        &[6, 9, 11],
    );
}

#[test]
fn a_rolled_back_timeline_takes_the_current_pose_at_its_marker() {
    check(
        save!("occurrence_states_rolled_back"),
        &[ALPHA, BETA],
        9,
        &[6],
    );
}

#[test]
fn a_suppressed_move_changes_no_pose() {
    check(
        save!("occurrence_states_suppressed_move"),
        &[ALPHA_ONE_MOVE, BETA],
        12,
        &[6, 9, 11],
    );
}

#[test]
fn a_joint_moves_an_occurrence_from_its_item_on() {
    for (bytes, height) in [
        (save!("occurrence_states_joint"), 5.0),
        (save!("occurrence_states_joint_offset"), 8.0),
    ] {
        let beta: Steps = if height > 6.0 {
            &[
                (4, at([50.0, 0.0, 0.0])),
                (9, [[4.0, 9.0, 8.0], X, MINUS_Y]),
            ]
        } else {
            &[
                (4, at([50.0, 0.0, 0.0])),
                (9, [[4.0, 9.0, 5.0], X, MINUS_Y]),
            ]
        };
        check(bytes, &[&[(1, at([0.0, 0.0, 0.0]))], beta], 10, &[8]);
    }
}
